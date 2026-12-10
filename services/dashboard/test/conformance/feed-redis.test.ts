import { test } from "node:test";
import assert from "node:assert/strict";
import { Bus } from "@cohost/bus";
import { SELECTION, TOKEN } from "./daemon.js";
import { openFeed, type FeedClient } from "./feed-client.js";
import { request, type Json, type Reply } from "./http.js";
import { REDIS, clean, dropFrames, made, publishFrames, redisRun, uploadKey, xadd, xaddFrame } from "./redis.js";
import { join, type Page } from "./relay-client.js";
import { breakProjections, projections } from "./projections.js";
import { conformance } from "./suite.js";

const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
const chat = (text: string) => ({ platform: "twitch", user: "a", text });
/**
 * Resolves once the server's events tail runs: an event published before it starts (it reads from the end of the stream) reaches no
 * live client, and neither server announces that it is tailing, so probes are published until one arrives live.
 */
async function tailing(feed: FeedClient): Promise<void> {
  for (let i = 0; i < 100; i++) {
    await xadd("cohost:events", "chat.message", "test", chat(`probe-${i}`));
    try {
      await feed.waitFor((m) => m.type === "chat.message" && !m.replay && String(m.data.text).startsWith("probe-"), 200);
      return;
    } catch { /* not tailing yet */ }
  }
  throw new Error("the events tail never delivered a live event");
}

const TOOL = { id: "c1", tool: "search", arguments: { q: "secret" }, origin: "chat", round: 1, listed: true };

// These cases need the Redis of COHOST_CONFORMANCE_REDIS_URL (redis.ts) and are skipped without it.
conformance("the /ws feed over a Redis", { needsRedis: true }, (server) => {
  // @spec DASH-SRV-FEED-001, DASH-SRV-FEED-007, DASH-SRV-FEED-008
  test("a client gets services, then stack, then the 60 most recent entries oldest first marked replay, the viewer-notes events left out", async () => {
    await clean();
    for (let i = 0; i < 10; i++) await xadd("cohost:events", "chat.message", "test", chat(`m${i}`));
    await xadd("cohost:events", "memory.notes.request", "test", { id: "n", viewers: [{ user: "a" }] });
    for (let i = 10; i < 60; i++) await xadd("cohost:events", "chat.message", "test", chat(`m${i}`));
    const feed = await openFeed(server().port);
    await feed.waitFor((m) => m.replay && m.data.text === "m59");
    assert.deepEqual(feed.messages.slice(0, 2).map((m) => m.type), ["services", "stack"]);
    // Live `services` and `stack` pushes may come between the replayed events; the replay is what carries the marker.
    const replayed = feed.messages.filter((m) => m.replay);
    // The 60 newest entries are m1 to m9, the notes request and m10 to m59: the request is not sent, so 59 are.
    assert.deepEqual(replayed.map((m) => m.data.text), Array.from({ length: 59 }, (_, i) => `m${i + 1}`));
    assert.ok(replayed.every((m) => m.type === "chat.message" && m.replay === true));
    feed.close();
  });

  // @spec DASH-SRV-FEED-001, DASH-SRV-FEED-002
  test("an event published after the replay arrives once, with no replay marker", async () => {
    await clean();
    await xadd("cohost:events", "chat.message", "test", chat("old"));
    const feed = await openFeed(server().port);
    await feed.waitFor((m) => m.replay && m.data.text === "old");
    await tailing(feed);
    await xadd("cohost:events", "chat.message", "test", chat("live"));
    await feed.waitFor((m) => m.type === "chat.message" && m.data.text === "live");
    await sleep(500);
    const live = feed.messages.filter((m) => m.type === "chat.message" && m.data.text === "live");
    assert.equal(live.length, 1);
    assert.equal(live[0]!.replay, undefined);
    feed.close();
  });

  // @spec DASH-SET-FEED-011, DASH-SET-FEED-012, DASH-HOST-001
  test("a socket of the LAN listener is sent a tool call without its arguments and the full surface is sent it whole, live and in the replay", async () => {
    await clean();
    await xadd("cohost:events", "tool.request", "test", TOOL);
    const s = server();
    const lan = await openFeed(s.lanPort);
    const full = await openFeed(s.port);
    for (const feed of [lan, full]) await feed.waitFor((m) => m.type === "tool.request" && m.replay);
    await tailing(lan);
    await tailing(full);
    await xadd("cohost:events", "tool.request", "test", { ...TOOL, id: "c2" });
    for (const feed of [lan, full]) await feed.waitFor((m) => m.type === "tool.request" && m.data.id === "c2");
    for (const m of lan.messages.filter((x) => x.type === "tool.request")) {
      assert.deepEqual(m.data.arguments, {});
      assert.equal(m.data.redacted, true);
    }
    for (const m of full.messages.filter((x) => x.type === "tool.request")) {
      assert.deepEqual(m.data.arguments, { q: "secret" });
      assert.equal(m.data.redacted, undefined);
    }
    lan.close();
    full.close();
  });

  // @spec DASH-SRV-FEED-003, DASH-SRV-FEED-004, DASH-SRV-FEED-002
  test("a heartbeat on the health stream makes a services push, and no heartbeat reaches the event feed", async () => {
    await clean();
    const feed = await openFeed(server().port);
    await feed.waitFor((m) => m.type === "stack");
    const hb = { service: "brain", instance: "i-1", pid: 7, version: "1.0.0", startedAt: Date.now() - 1000, state: "ready", deps: {}, mode: "live", intervalMs: 5000 };
    // The health tail reads from the last heartbeat it was seeded with, or from the end of an empty stream: publish again until it shows.
    let pushed: Record<string, any> | undefined;
    for (let i = 0; i < 40 && !pushed; i++) {
      await xadd("cohost:health", "service.heartbeat", "brain", { ...hb, startedAt: Date.now() - 1000 });
      pushed = await feed.waitFor((m) => m.type === "services" && m.services.some((e: { service: string; state: string }) => e.service === "brain" && e.state === "up"), 500).catch(() => undefined);
    }
    assert.ok(pushed, "no services push showed the brain as up");
    assert.ok(!feed.messages.some((m) => m.type === "service.heartbeat"));
    feed.close();
  });

  // @spec DASH-SRV-HEALTH-001, DSRV-HB-001, DSRV-HB-002
  test("the dashboard's own heartbeat reaches the page's services as up", async () => {
    const feed = await openFeed(server().port);
    const up = await feed.waitFor((m) => m.type === "services" && m.services.some((e: { service: string; state: string }) => e.service === "dashboard" && e.state === "up"), 20_000);
    const dashboard = up.services.find((e: { service: string }) => e.service === "dashboard");
    assert.equal(dashboard.heartbeat.mode, "live");
    assert.deepEqual(dashboard.heartbeat.deps, {});
    assert.equal(dashboard.heartbeat.intervalMs, 5000);
    assert.equal(dashboard.heartbeat.state, "ready");
    feed.close();
  });
});

/** `GET /services` as the page's list reads it. */
type Listed = { service: string; state: string; heartbeat?: Record<string, unknown> };
const listed = async (port: number): Promise<Listed[]> => {
  const r = await request(port, "/services");
  assert.equal(JSON.stringify(JSON.parse(r.text)), r.text, "the body is not the canonical JSON text of its value");
  return (JSON.parse(r.text) as { services: Listed[] }).services;
};

// @spec DASH-SRV-FEED-006, DASH-SRV-FEED-003
conformance("GET /services over a Redis", { needsRedis: true }, (server) => {
  test("a heartbeat on the health stream shows its state in the list", async () => {
    await clean();
    const hb = { service: "brain", instance: "i-1", pid: 7, version: "1.0.0", startedAt: Date.now() - 1000, state: "ready", deps: {}, mode: "live", intervalMs: 5000 };
    // The health tail reads from the last heartbeat it was seeded with, or from the end of an empty stream: publish again until it shows.
    let entry: Listed | undefined;
    for (let i = 0; i < 40 && !entry; i++) {
      await xadd("cohost:health", "service.heartbeat", "brain", { ...hb, startedAt: Date.now() - 1000 });
      await sleep(250);
      entry = (await listed(server().port)).find((e) => e.service === "brain" && e.state === "up");
    }
    assert.ok(entry, "no list showed the brain as up");
    assert.equal(entry.heartbeat?.state, "ready");
    assert.equal(entry.heartbeat?.instance, "i-1");
    assert.deepEqual(Object.keys(entry).filter((k) => k !== "needs"), ["service", "state", "heartbeat", "lastSeenAgeMs", "restarts"]);
  });
});

/** An entry of a stream: its id and its `{field: value}`. */
interface Row { id: string; fields: Record<string, string> }

/** The stream's entries oldest first, none when it does not exist. */
const entries = async (stream: string): Promise<Row[]> => {
  if (!("url" in REDIS)) throw new Error("no Redis");
  const rows = (await redisRun(REDIS.url, ["XRANGE", stream, "-", "+"])) as [string, string[]][];
  return rows.map(([id, f]) => ({ id, fields: Object.fromEntries(Array.from({ length: f.length / 2 }, (_, i) => [f[2 * i]!, f[2 * i + 1]!])) }));
};

/** The latest heartbeat entry on the health stream that carries the process id `pid`, waiting up to `ms` (the dashboard beats at once and every 5 s). */
const heartbeatOf = async (pid: number, ms = 15_000): Promise<Row> => {
  const end = Date.now() + ms;
  for (;;) {
    const mine = (await entries("cohost:health")).filter((e) => e.fields.type === "service.heartbeat" && (JSON.parse(e.fields.data ?? "null") as { pid?: number } | null)?.pid === pid);
    if (mine.length > 0) return mine.at(-1)!;
    if (Date.now() > end) throw new Error(`no heartbeat of process ${pid} reached the suite's Redis within ${ms} ms`);
    await sleep(100);
  }
};

const UNRELATED_KEY = "cohost:conformance:unrelated-key";
const UNRELATED_STREAM = "cohost:conformance:unrelated-stream";
/** Left on the two streams by the cases of a run, and planted on them before the next one. */
const LEFT_BEHIND = "left-behind";
const STALE = "stale";
const exists = async (...keys: string[]): Promise<number> => {
  if (!("url" in REDIS)) throw new Error("no Redis");
  return (await redisRun(REDIS.url, ["EXISTS", ...keys])) as number;
};
const get = async (key: string): Promise<unknown> => {
  if (!("url" in REDIS)) throw new Error("no Redis");
  return redisRun(REDIS.url, ["GET", key]);
};

// These cases hold the suite's own rules for the Redis it gives each server (DSRV-PAR-006, DSRV-PAR-009) and the dashboard's own
// heartbeat entry (DSRV-EVT-021); they run in this file, so no other file's server shares the streams they read.
conformance("the Redis the suite gives each server", {
  needsRedis: true,
  // Before the clean that precedes a run: stale entries on both streams, an unrelated key and an unrelated stream.
  async beforeClean() {
    if (!("url" in REDIS)) return;
    await xadd("cohost:events", "chat.message", STALE, chat("stale"));
    await xadd("cohost:health", "service.heartbeat", STALE, { stale: true });
    await redisRun(REDIS.url, ["SET", UNRELATED_KEY, "keep"], ["XADD", UNRELATED_STREAM, "*", "k", "keep"]);
  },
  // After the clean that follows a run: what the run left on the streams is gone and nothing else is.
  async afterClean(kind) {
    if (!("url" in REDIS)) return;
    try {
      assert.equal(await exists("cohost:events", "cohost:health"), 0, `after the ${kind} server's run both streams are deleted`);
      assert.equal(await get(UNRELATED_KEY), "keep", `the clean-up after the ${kind} server's run deleted a key that is no stream of the suite`);
      assert.equal(await redisRun(REDIS.url, ["XLEN", UNRELATED_STREAM]), 1, `the clean-up after the ${kind} server's run deleted another stream`);
    } finally {
      await redisRun(REDIS.url, ["DEL", UNRELATED_KEY, UNRELATED_STREAM]);
    }
  },
}, (server) => {
  // @spec DSRV-PAR-006
  test("the server is given the Redis the suite names, on its logical database, and writes there", async () => {
    assert.ok("url" in REDIS);
    const s = server();
    assert.equal(s.env.REDIS_URL, REDIS.url, "the server's REDIS_URL is the suite's URL");
    assert.match(new URL(REDIS.url).pathname, /^\/[1-9][0-9]*$/, "a logical database other than 0");
    if (process.env.REDIS_URL !== undefined) assert.notEqual(s.env.REDIS_URL, process.env.REDIS_URL, "never the Redis that REDIS_URL names");
    // The server's own heartbeat, found by its process id, is on the suite's Redis: this server wrote to the server and database the URL names.
    const beat = await heartbeatOf(s.pid);
    assert.equal(beat.fields.source, "dashboard");
  });

  // @spec DSRV-EVT-021
  test("the server's heartbeat entry has the fields the real Bus reads", async () => {
    assert.ok("url" in REDIS);
    const s = server();
    const raw = await heartbeatOf(s.pid);
    assert.equal(raw.fields.type, "service.heartbeat");
    assert.equal(raw.fields.source, "dashboard");
    assert.match(raw.fields.ts!, /^[1-9][0-9]{12,}$/, "the wall clock in milliseconds as a decimal string");
    assert.ok(Math.abs(Date.now() - Number(raw.fields.ts)) < 60_000, "the entry's ts is the wall clock");
    const data = JSON.parse(raw.fields.data!) as Record<string, unknown>;
    assert.equal(data.service, "dashboard");
    assert.equal(data.pid, s.pid);
    assert.equal(JSON.stringify(data), raw.fields.data, "data is the JSON text of the payload");
    // The same entry as the real `Bus` reads it.
    const bus = new Bus("conformance-reader", undefined, REDIS.url);
    try {
      const read = (await bus.recentHealth(100)).find((e) => e.id === raw.id);
      assert.ok(read, "the real Bus did not read the entry");
      assert.equal(read.type, "service.heartbeat");
      assert.equal(read.source, "dashboard");
      assert.equal(read.ts, Number(raw.fields.ts));
      assert.deepEqual(read.data, data);
    } finally {
      await bus.stop();
    }
  });

  // @spec DSRV-PAR-009
  test("a run begins with the two streams deleted and nothing else deleted, and leaves what the next clean-up removes", async () => {
    assert.ok("url" in REDIS);
    // Before the run: what beforeClean planted on the two streams is gone, and the key and the stream that are no stream of the suite stand.
    assert.equal((await entries("cohost:events")).length, 0, "an entry planted on the events stream survived the clean-up before the run");
    assert.ok(!(await entries("cohost:health")).some((e) => e.fields.source === STALE), "an entry planted on the health stream survived the clean-up before the run");
    assert.equal(await get(UNRELATED_KEY), "keep", "the clean-up before the run deleted a key that is no stream of the suite");
    assert.equal(await redisRun(REDIS.url, ["XLEN", UNRELATED_STREAM]), 1, "the clean-up before the run deleted another stream");
    // Leave an entry on each stream for the clean-up after the run, which afterClean checks.
    await xadd("cohost:events", "chat.message", LEFT_BEHIND, chat(LEFT_BEHIND));
    await xadd("cohost:health", "service.heartbeat", LEFT_BEHIND, { left: true });
    assert.equal(await redisRun(REDIS.url, ["XLEN", "cohost:events"]), 1);
  });
});

/** Answers each `memory.viewers.request` of the events stream through `answer`, as memory does; no answer (undefined) stays silent. */
function memory(answer: (req: Record<string, any>) => Record<string, unknown> | undefined): { stop(): Promise<void> } {
  const state = { stopped: false };
  const seen = new Set<string>();
  const loop = (async () => {
    while (!state.stopped) {
      for (const e of await entries("cohost:events")) {
        if (e.fields.type !== "memory.viewers.request" || seen.has(e.id)) continue;
        seen.add(e.id);
        const req = JSON.parse(e.fields.data!) as Record<string, any>;
        const rep = answer(req);
        if (rep) await xadd("cohost:events", "memory.viewers.reply", "memory", { id: req.id, ...rep });
      }
      await sleep(25);
    }
  })();
  return { async stop() { state.stopped = true; await loop; } };
}

/** The `memory.viewers.request` entries of the events stream, oldest first. */
const requests = async (): Promise<Row[]> => (await entries("cohost:events")).filter((e) => e.fields.type === "memory.viewers.request");

const bearer = { authorization: `Bearer ${TOKEN}` };
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
/** The headers an answer carries, less the connection's and the framing's (the parsers' to choose, DSRV-HTTP-006). */
const headersOf = (r: Reply): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const [k, v] of r.headers) if (!["date", "connection", "keep-alive", "content-length", "transfer-encoding"].includes(k)) out[k] = v.join(", ");
  return out;
};
const json = (port: number, path: string, body: Json, headers: Record<string, string> = bearer) => request(port, path, { method: "POST", headers, body: JSON.stringify(body) });
const post = (port: number, path: string, body: Json) => request(port, path, { method: "POST", headers: bearer, body: JSON.stringify(body) });

// The /viewers routes that reach memory. They run in this file, so no other file's server shares the streams a fake memory reads and
// writes, and a feed client first makes sure the server's events tail is running before a reply is written.
conformance("the /viewers routes over a Redis, with a fake memory", { needsRedis: true }, (server) => {
  // @spec DASH-VIEWERS-008
  test("the reply maps to the answer: ok to 200 with its data (or {}), not_found to 404, any other failure to 500, with the detail each defaults to", async () => {
    await clean();
    const feed = await openFeed(server().port);
    await tailing(feed);
    const m = memory((req) => {
      switch (`${req.op} ${req.key ?? ""}`) {
        case "get zed": return { ok: false, error: "not_found", detail: "no viewer zed" };
        case "get bare": return { ok: false, error: "not_found" };
        case "get empty": return { ok: false, error: "not_found", detail: "" };
        case "get nulldata": return { ok: true, data: null };
        case "get nodata": return { ok: true };
        case "get found": return { ok: true, data: { key: "found", n: 1.5, s: "é\u2028" } };
        case "list ": return { ok: false, error: "failed", detail: "Error: db down" };
        case "restore ": return { ok: false, detail: "odd" };
        default: return { ok: false };
      }
    });
    try {
      const port = server().port;
      const cases: [string, string, number, string][] = [
        ["GET", "/viewers/zed", 404, '{"ok":false,"error":"not_found","detail":"no viewer zed"}'],
        ["GET", "/viewers/bare", 404, '{"ok":false,"error":"not_found","detail":"not found"}'],
        ["GET", "/viewers/empty", 404, '{"ok":false,"error":"not_found","detail":""}'],
        ["GET", "/viewers/nulldata", 200, "{}"],
        ["GET", "/viewers/nodata", 200, "{}"],
        ["GET", "/viewers/found", 200, '{"key":"found","n":1.5,"s":"é\u2028"}'],
        ["GET", "/viewers", 500, '{"ok":false,"error":"failed","detail":"Error: db down"}'],
        ["POST", "/viewers/deletions/1/restore", 500, '{"ok":false,"error":"failed","detail":"odd"}'],
        ["POST", "/viewers/k/clear", 500, '{"ok":false,"error":"failed","detail":"memory failed"}'],
      ];
      for (const [method, path, status, text] of cases) {
        const r = await request(port, path, { method, headers: bearer, body: method === "POST" ? "{}" : undefined });
        assert.deepEqual([r.status, r.text], [status, text], `${method} ${path}`);
        assert.deepEqual([r.header("content-type"), r.header("cache-control")], ["application/json", "no-store"], path);
      }
    } finally {
      await m.stop();
      feed.close();
    }
  });

  // @spec DASH-VIEWERS-001, DASH-VIEWERS-002, DASH-VIEWERS-003, DASH-VIEWERS-004, DASH-VIEWERS-005, DASH-VIEWERS-006, DASH-VIEWERS-018, DASH-VIEWERS-019, DASH-VIEWERS-026
  test("each route publishes the request its spec names, as the schema writes it, from the source `dashboard`, with a version 4 UUID for an id", async () => {
    await clean();
    const feed = await openFeed(server().port);
    await tailing(feed);
    const m = memory(() => ({ ok: true, data: {} }));
    try {
      const port = server().port;
      const sent: [string, string, Json | undefined, Record<string, unknown>][] = [
        ["GET", "/viewers?q=a%20b+c", undefined, { op: "list", query: "a b c" }],
        ["GET", "/viewers/", undefined, { op: "list" }],
        ["GET", "/viewers?q=", undefined, { op: "list" }],
        ["GET", "/viewers/Al%20ice%2F2", undefined, { op: "get", key: "Al ice/2" }],
        ["POST", "/viewers/Al%20ice/notes/7/delete", { reason: "too personal" }, { op: "delete_note", noteId: "7", reason: "too personal" }],
        ["POST", "/viewers/k/notes/8/delete", {}, { op: "delete_note", noteId: "8" }],
        ["POST", "/viewers/deletions/a%20b/restore", undefined, { op: "restore", deletionId: "a b" }],
        ["POST", "/viewers/deletions//restore", undefined, { op: "restore", deletionId: "" }],
        ["POST", "/viewers/bob/clear", { reason: "reset" }, { op: "clear", key: "bob", reason: "reset" }],
        ["POST", "/viewers/regular", { key: "k1", regular: true }, { op: "set_regular", regular: true, key: "k1" }],
        ["POST", "/viewers/regular", { name: "Pat", regular: false }, { op: "set_regular", regular: false, name: "Pat" }],
        ["POST", "/viewers/links", { discordId: "123", name: "Pat" }, { op: "link_discord", discordId: "123", name: "Pat" }],
        ["POST", "/viewers/links/12%2034/delete", undefined, { op: "unlink_discord", discordId: "12 34" }],
      ];
      for (const [method, path, body] of sent) {
        const r = method === "GET" ? await request(port, path, { headers: bearer }) : await post(port, path, body ?? {});
        assert.equal(r.status, 200, `${method} ${path}: ${r.text}`);
      }
      // A route that is refused, or has no such viewer, publishes nothing.
      assert.equal((await post(port, "/viewers/deletions/%E0%A4%A/restore", {})).status, 404);
      assert.equal((await post(port, "/viewers/regular", { regular: true })).status, 400);
      const rows = await requests();
      assert.equal(rows.length, sent.length);
      const before = Date.now();
      rows.forEach((row, i) => {
        const data = JSON.parse(row.fields.data!) as { id: string };
        assert.equal(row.fields.source, "dashboard");
        assert.match(row.fields.ts!, /^[1-9][0-9]{12,}$/);
        assert.ok(Math.abs(before - Number(row.fields.ts)) < 60_000);
        assert.match(data.id, UUID);
        assert.equal(row.fields.data, JSON.stringify({ id: data.id, ...sent[i]![3] }), `${sent[i]![0]} ${sent[i]![1]}`);
      });
      assert.equal(new Set(rows.map((r) => (JSON.parse(r.fields.data!) as { id: string }).id)).size, rows.length, "every request has its own id");
    } finally {
      await m.stop();
      feed.close();
    }
  });

  // @spec DASH-VIEWERS-008
  test("no reply within 3000 ms answers 504 `memory did not answer`; a reply that comes late changes nothing and the next request is answered", async () => {
    await clean();
    const feed = await openFeed(server().port);
    await tailing(feed);
    const port = server().port;
    const began = Date.now();
    const r = await request(port, "/viewers", { headers: bearer });
    const took = Date.now() - began;
    assert.deepEqual([r.status, r.text, r.header("content-type"), r.header("cache-control")], [504, '{"ok":false,"detail":"memory did not answer"}', "application/json", "no-store"]);
    assert.ok(took >= 2900 && took < 9000, `the 504 came after ${took} ms`);
    const [late] = await requests();
    assert.ok(late);
    await xadd("cohost:events", "memory.viewers.reply", "memory", { id: (JSON.parse(late.fields.data!) as { id: string }).id, ok: true, data: { late: true } });
    await sleep(300);
    const reachedPage = (): boolean => feed.messages.some((msg) => msg.type === "memory.viewers.reply" || JSON.stringify(msg).includes('"late"'));
    assert.equal(reachedPage(), false, "the late reply did not reach the page's socket");
    const m = memory(() => ({ ok: true, data: { fine: true } }));
    try {
      const next = await request(port, "/viewers", { headers: bearer });
      assert.deepEqual([next.status, next.text], [200, '{"fine":true}'], "the late reply did not answer a later request");
      assert.equal(reachedPage(), false, "nor did it reach the page's socket afterwards");
    } finally {
      await m.stop();
      feed.close();
    }
  });
});

const ID = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/** What a request left on the events stream, as `[type, data]` in order, after checking each entry's other fields. */
const published = async (): Promise<[string, string][]> => {
  const rows = (await entries("cohost:events")).filter((e) => e.fields.source === "dashboard");
  for (const e of rows) {
    assert.deepEqual(Object.keys(e.fields).toSorted(), ["data", "source", "ts", "type"], "the entry's fields");
    assert.match(e.fields.ts!, /^[1-9][0-9]{12,}$/, "the wall clock in milliseconds as a decimal string");
    assert.ok(Math.abs(Date.now() - Number(e.fields.ts)) < 60_000, "the entry's ts is the wall clock");
  }
  // The same entries as the real `Bus` reads them (DSRV-EVT-002).
  if (!("url" in REDIS)) throw new Error("no Redis");
  const bus = new Bus("conformance-reader", undefined, REDIS.url);
  try {
    const read = (await bus.recent(100)).filter((e) => e.source === "dashboard");
    assert.equal(read.length, rows.length, "the real Bus read a different number of entries");
    for (const [i, row] of rows.entries()) {
      assert.deepEqual([read[i]?.id, read[i]?.type, read[i]?.ts], [row.id, row.fields.type, Number(row.fields.ts)]);
      assert.deepEqual(read[i]?.data, JSON.parse(row.fields.data!));
    }
  } finally {
    await bus.stop();
  }
  return rows.map((e) => [e.fields.type!, e.fields.data!]);
};

// What each accepted request of the four write routes leaves on the stream, field by field with the exact `data` text, held to the same
// constants on both servers (so the two servers agree). They run in this file, so no other file's server shares the stream they read.
conformance("the sink, control, mouth routing and tool answer routes over a Redis", { needsRedis: true }, (server) => {
  // @spec DASH-SRV-SINK-002, DASH-SAY-SINK-006, DASH-SAY-SINK-007, DASH-SAY-SINK-008, DSRV-EVT-002
  test("a sink report is published as voice.playing or voice.done with the data text the schema writes, on either listener", async () => {
    await clean();
    const s = server();
    const sink = (port: number, body: unknown) => request(port, "/sink", { method: "POST", body: JSON.stringify(body) });
    for (const r of [
      await sink(s.port, { event: "playing", id: "a1", seq: 0, extra: 1 }),
      await sink(s.lanPort, { event: "done", id: "a1", seq: 2 }),
      await sink(s.port, { seq: 1, id: "a2", spokenText: "one two", interrupted: true, unsaidText: "three", event: "done" }),
      await sink(s.port, { event: "done", id: "a3", seq: 3, final: true }),
      await sink(s.lanPort, { event: "playing", id: "p1", seq: 0, preview: true }),
      await sink(s.port, { event: "done", id: "p1", seq: 0, preview: true, final: true }),
    ]) assert.deepEqual([r.status, r.text, r.header("content-type")], [204, "", undefined]);
    assert.deepEqual(await published(), [
      ["voice.playing", '{"id":"a1","seq":0,"sink":"dashboard"}'],
      ["voice.done", '{"id":"a1","seq":2,"sink":"dashboard"}'],
      ["voice.done", '{"id":"a2","seq":1,"sink":"dashboard","interrupted":true,"spokenText":"one two","unsaidText":"three"}'],
      ["voice.done", '{"id":"a3","seq":3,"sink":"dashboard","final":true}'],
      ["voice.playing", '{"id":"p1","seq":0,"sink":"dashboard","preview":true}'],
      ["voice.done", '{"id":"p1","seq":0,"sink":"dashboard","preview":true,"final":true}'],
    ]);
  });

  // @spec DASH-SRV-HTTP-007, DASH-SRV-HTTP-008, DASH-SRV-HTTP-017, DASH-SAY-001, DASH-SAY-007, DASH-SAY-008, DASH-SAY-024, DSRV-EVT-002
  test("a say is published with its id, its preview route and its members in the schema's order and answered 202 {id}; another cmd is published and answered 204", async () => {
    await clean();
    const port = server().port;
    const say = await json(port, "/control", { preview: true, speed: 1.5, voice: "am_adam", id: ID, text: "hi", cmd: "say" });
    assert.deepEqual([say.status, say.text, headersOf(say)], [202, JSON.stringify({ id: ID }), { "content-type": "application/json" }]);
    const upper = await json(port, "/control", { cmd: "say", id: ID.toUpperCase(), text: "hello", route: ["discord"], target: "cortex" });
    assert.deepEqual([upper.status, upper.text], [202, JSON.stringify({ id: ID.toUpperCase() })]);
    for (const b of [{ cmd: "pause", target: "cortex" }, { cmd: "mute", ignored: 1 }]) {
      const r = await json(port, "/control", b);
      assert.deepEqual([r.status, r.text, headersOf(r)], [204, "", {}]);
    }
    assert.deepEqual(await published(), [
      ["control", `{"cmd":"say","text":"hi","route":["dashboard"],"id":"${ID}","voice":"am_adam","speed":1.5,"preview":true}`],
      ["control", `{"cmd":"say","text":"hello","target":"cortex","route":["discord"],"id":"${ID.toUpperCase()}"}`],
      ["control", '{"cmd":"pause","target":"cortex"}'],
      ["control", '{"cmd":"mute"}'],
    ]);
  });

  // @spec DASH-SRV-ROUTE-001, DSRV-EVT-002
  test("a routing change is published as set_routing addressed to mouth, the outputs in JavaScript's key order and each entry in the schema's", async () => {
    await clean();
    const r = await json(server().port, "/mouth/routing", { outputs: { discord: { gain_db: -6, enabled: false }, 2: {}, dryrun: { enabled: true } } });
    assert.deepEqual([r.status, r.text, headersOf(r)], [204, "", {}]);
    assert.deepEqual(await published(), [["control", '{"cmd":"set_routing","target":"mouth","routing":{"2":{},"discord":{"enabled":false,"gain_db":-6},"dryrun":{"enabled":true}}}']]);
  });

  // @spec DASH-SET-TOOL-001, DSRV-EVT-002
  test("a tool answer is published with its id and allow alone and answered 202 with no body", async () => {
    await clean();
    const port = server().port;
    for (const b of [{ id: "call-1", allow: true }, { allow: false, id: "call-2", injected: true }, { id: "a".repeat(256), allow: true }]) {
      const r = await json(port, "/tools/answer", b);
      assert.deepEqual([r.status, r.text, headersOf(r)], [202, "", {}]);
    }
    assert.deepEqual(await published(), [
      ["tool.answer", '{"id":"call-1","allow":true}'],
      ["tool.answer", '{"id":"call-2","allow":false}'],
      ["tool.answer", `{"id":"${"a".repeat(256)}","allow":true}`],
    ]);
  });

  // @spec DASH-SAY-009, DASH-SRV-SINK-003, DASH-SAY-SINK-005, DASH-SRV-ROUTE-002, DASH-SET-TOOL-001
  test("a request that is refused, by a check of the route or by the event schema, leaves nothing on the stream", async () => {
    await clean();
    const port = server().port;
    await json(port, "/sink", { event: "x" }, {});
    await json(port, "/sink", { event: "playing", id: "a", seq: 0, preview: false }, {});
    await json(port, "/control", { cmd: "say", text: "hi" });
    await json(port, "/control", { cmd: "shout" });
    await json(port, "/mouth/routing", { outputs: {} });
    await json(port, "/mouth/routing", { outputs: { discord: { gain_db: 99 } } });
    await json(port, "/tools/answer", { id: "", allow: true });
    assert.deepEqual(await published(), []);
  });
});

// ----------------------------------------------------------------------------------------------------------------- injection

/** One start time for every heartbeat a run publishes: a unit that shows three distinct start times within a minute is crash-looping. */
const STARTED_AT = Date.now() - 1000;
const BEAT = (service: string, state: string) => ({ service, instance: "i-1", pid: 7, version: "1.0.0", startedAt: STARTED_AT, state, deps: {}, mode: "live", intervalMs: 5000 });

/** The derived state of each unit in the server's `GET /services`. */
const stateOf = async (port: number): Promise<Record<string, string>> => {
  const r = await request(port, "/services", { method: "GET" });
  return Object.fromEntries((JSON.parse(r.text) as { services: { service: string; state: string }[] }).services.map((s) => [s.service, s.state]));
};

/**
 * Publishes a heartbeat of each unit in `beats` (unit to heartbeat state) until the server's services list shows each unit in the state
 * `want` names: the health tail reads from the last heartbeat it was seeded with, or from the end of an empty stream, so the first ones
 * may be missed. A unit's state stays in the server's tracker after the streams are deleted, so each case seeds the units it uses.
 */
const seed = async (port: number, beats: Record<string, string>, want: Record<string, string>): Promise<void> => {
  for (let i = 0; i < 40; i++) {
    for (const [unit, state] of Object.entries(beats)) await xadd("cohost:health", "service.heartbeat", unit, BEAT(unit, state));
    await sleep(250);
    const now = await stateOf(port);
    if (Object.entries(want).every(([unit, state]) => now[unit] === state)) return;
  }
  throw new Error(`the services list never showed ${JSON.stringify(want)}`);
};
const UP = (...units: string[]): [Record<string, string>, Record<string, string>] => [Object.fromEntries(units.map((u) => [u, "ready"])), Object.fromEntries(units.map((u) => [u, "up"]))];

/** A request's `id` answer, as `{id}` and nothing else. */
const idOf = (r: Reply): string => {
  assert.equal(r.status, 202, r.text);
  assert.deepEqual(headersOf(r), { "content-type": "application/json" });
  const j = JSON.parse(r.text) as Record<string, unknown>;
  assert.deepEqual(Object.keys(j), ["id"]);
  return j.id as string;
};
/** The ids the events stream gave the entries the dashboard published, in order. */
const dashboardIds = async (): Promise<string[]> => (await entries("cohost:events")).filter((e) => e.fields.source === "dashboard").map((e) => e.id);

/**
 * What the Node server published for a case, kept for the Rust server's run of it while the Node server runs: the two must publish the same
 * entries. Nothing is recorded in a file (a file could only be written where a Redis runs): every case states the entries it expects as fixed
 * texts and holds each server to them (`fixed`), so the binary alone runs and asserts them too; this live comparison is the extra check
 * that both servers agree while both run.
 */
const node = new Map<string, unknown>();
const agree = (kind: string, name: string, value: unknown): void => {
  if (kind === "node") { node.set(name, value); return; }
  if (SELECTION.mode === "rust") return;
  assert.ok(node.has(name), `the node server's run of ${name} did not leave its entries to compare`);
  assert.deepEqual(value, node.get(name), name);
};
/** `actual` is `expected` on the `kind` server: the message names the case and the server, so a failure in a log says which one differs. */
const fixed = (kind: string, name: string, actual: unknown, expected: unknown): void => { assert.deepEqual(actual, expected, `${name}: the entries or answers differ from the fixed ones on the ${kind} server`); };
/** The `data` text of an `inject.request` entry as each server writes it (BUS-EVT: the members in the schema's order, `meta` and `remember` as given). */
const requestRow = (target: string, kind: "image" | "audio", contentType: string, meta?: { user?: string; source?: string }, remember = false): [string, string] =>
  ["inject.request", `{"id":"<id>","target":"${target}","kind":"${kind}","uploadId":"<upload>","contentType":"${contentType}"${meta === undefined ? "" : `,"meta":${JSON.stringify(meta)}`},"remember":${remember}}`];
/** The service-level request ids are random: the entries are compared with each id written as `<id>`, after each answer's id was found in its entry. */
const withoutIds = (rows: [string, string][], ids: string[]): [string, string][] => rows.map(([t, d]) => [t, ids.reduce((s, id) => s.replaceAll(id, "<id>"), d)]);

/** What the text injections leave on the stream, in the order the cases send them, each request id written as `<id>`. */
const TEXT_ROWS: [string, string][] = [
  ["chat.message", '{"platform":"twitch","user":"bob","text":"hi there","isMod":true,"isSub":false,"mentionsCohost":false,"injected":true,"remember":false}'],
  ["chat.message", '{"platform":"twitch","user":"injected_viewer","text":"yo","isMod":false,"isSub":false,"mentionsCohost":false,"injected":true,"remember":false}'],
  ["chat.message", '{"platform":"youtube","user":"u","text":"a b \u0085c d","isMod":false,"isSub":true,"mentionsCohost":false,"injected":true,"remember":true}'],
  ["chat.message", '{"platform":"twitch","user":"injected_viewer","text":"plain","isMod":false,"isSub":false,"mentionsCohost":false,"injected":true,"remember":false}'],
  ["chat.message", '{"platform":"twitch","user":"injected_viewer","text":"a \\ud800 b","isMod":false,"isSub":false,"mentionsCohost":false,"injected":true,"remember":false}'],
  ["speech.heard", '{"speaker":"al","text":"hello","durationMs":0,"injected":true,"remember":true}'],
  ["speech.heard", '{"speaker":"injected","text":"anon y","durationMs":0,"injected":true,"remember":false}'],
  ["speech.heard", '{"speaker":"injected","text":"src","durationMs":0,"source":"desktop","injected":true,"remember":false}'],
  ["vision.summary", '{"text":"a boss fight","changed":true,"injected":true,"remember":true}'],
  ["vision.summary", '{"text":"calm","changed":true,"injected":true,"remember":false}'],
  ["inject.request", '{"id":"<id>","target":"chat","kind":"text","text":" hello  there ","meta":{"user":"bob","platform":"youtube","isSub":true},"remember":false}'],
  ["inject.request", '{"id":"<id>","target":"chat","kind":"text","text":"plain","meta":{"isMod":false},"remember":true}'],
  ["inject.request", '{"id":"<id>","target":"tools","kind":"text","text":" stream_info ","remember":false}'],
];
/** What the event injections leave on the stream, in the order the cases send them. */
const EVENT_ROWS: [string, string][] = [
  ["chat.message", '{"platform":"twitch","user":"bob","text":"hi","isMod":false,"isSub":false,"mentionsCohost":false,"injected":true}'],
  ["vision.summary", '{"text":"boss","changed":true,"injected":true}'],
  ["speech.heard", '{"speaker":"al","text":"hi","durationMs":5,"injected":true,"remember":true}'],
  ["affect.state", '{"valence":0.2,"arousal":0.3,"mood":"neutral"}'],
  ["memory.recall.request", '{"id":"r1","query":"q"}'],
  ["brain.say", '{"id":"s1","text":"testing","emotion":"happy","injected":true}'],
  ["brain.say", '{"id":"s1","text":"testing","emotion":"happy","route":["file"],"injected":true}'],
  ["attention.focus", '{"reason":"r","score":0.5,"injected":true}'],
];
/** What the accepted requests of the not-running case leave on the stream: the tool request, the cortex event and the bus-level chat line. */
const NOT_RUNNING_ROWS: [string, string][] = [
  ["inject.request", '{"id":"<id>","target":"tools","kind":"text","text":"stream_info","remember":false}'],
  ["attention.focus", '{"reason":"r","score":0.5,"injected":true}'],
  ["chat.message", '{"platform":"twitch","user":"injected_viewer","text":"bus level is not refused for chat","isMod":false,"isSub":false,"mentionsCohost":false,"injected":true,"remember":false}'],
];

// What each accepted injection leaves on the stream, field by field with the exact `data` text; the node and the rust server must leave the same.
conformance("the injection routes over a Redis", { needsRedis: true }, (server, kind) => {
  // @spec DASH-SRV-INJ-002, DASH-SRV-INJ-003, DASH-SRV-INJ-004, DASH-SRV-INJ-011, DASH-SRV-INJ-012, DSRV-RTE-019, DSRV-EVT-002
  test("each text injection is published as the schema writes it, as chat with and without remember and user and as each other `as`, and answered 202 {id}", async () => {
    await clean();
    const port = server().port;
    await seed(port, ...UP("chat", "tools"));
    const bodies: (Json | string)[] = [
      { level: "bus", text: "  hi   there ", user: "bob", isMod: true },
      { level: "bus", as: null, text: "yo", user: "" },
      { level: "bus", as: "chat", text: " a  b﻿\u0085c\t\n d ", platform: "youtube", isSub: true, remember: true, user: "u" },
      { level: "bus", as: "chat", text: "plain", remember: false, isMod: false },
      '{"level":"bus","text":" a \\ud800  b "}',
      { level: "bus", as: "speech", text: "hello", user: "al", remember: true },
      { level: "bus", as: "speech", text: " anon  y ", user: "" },
      { level: "bus", as: "speech", text: "src", source: "desktop", remember: false },
      { level: "bus", as: "vision", text: "a  boss fight", remember: true },
      { level: "bus", as: "vision", text: "calm", user: "ignored" },
      { level: "service", text: " hello  there ", user: "bob", platform: "youtube", isSub: true },
      { level: "service", as: null, text: "plain", user: "", isMod: false, remember: true },
      { level: "service", as: "tool", text: " stream_info ", remember: true, user: "bob", platform: "twitch", isMod: true, isSub: true },
    ];
    const ids: string[] = [];
    for (const body of bodies) ids.push(idOf(typeof body === "string" ? await request(port, "/inject/text", { method: "POST", headers: bearer, body }) : await json(port, "/inject/text", body)));
    const rows = await published();
    assert.equal(rows.length, bodies.length);
    assert.deepEqual(ids.slice(0, 10), (await dashboardIds()).slice(0, 10), "a bus-level answer carries the bus id of its entry");
    for (const id of ids.slice(10)) {
      assert.match(id, UUID);
      assert.ok(rows.some(([, d]) => d.includes(`"id":"${id}"`)), `the request id ${id} is in an inject.request`);
    }
    assert.deepEqual(rows[0], ["chat.message", '{"platform":"twitch","user":"bob","text":"hi there","isMod":true,"isSub":false,"mentionsCohost":false,"injected":true,"remember":false}']);
    assert.deepEqual(rows.slice(5, 8).map(([t]) => t), ["speech.heard", "speech.heard", "speech.heard"]);
    assert.deepEqual(rows.slice(8, 10).map(([t]) => t), ["vision.summary", "vision.summary"]);
    assert.deepEqual(rows.slice(10).map(([t]) => t), ["inject.request", "inject.request", "inject.request"]);
    const shown = withoutIds(rows, ids.slice(10));
    fixed(kind, "text injections", shown, TEXT_ROWS);
    agree(kind, "text injections", shown);
  });

  // @spec MOD-TEST-002, MOD-TEST-003, MOD-TEST-006, DASH-SRV-HTTP-017, DSRV-RTE-019, DSRV-EVT-002
  test("an injected event is published with injected: true where its schema has the member and without it where it has none, and answered 202 with the bus id", async () => {
    await clean();
    const port = server().port;
    await seed(port, ...UP("salience", "avatar", "memory", "voice", "cortex"));
    const say = { id: "s1", text: "testing", emotion: "happy" };
    const bodies = [
      { unit: "salience", type: "chat.message", data: { platform: "twitch", user: "bob", text: "hi" } },
      { unit: "salience", type: "vision.summary", data: { text: "boss", injected: false, extra: 1 } },
      { unit: "salience", type: "speech.heard", data: { speaker: "al", text: "hi", durationMs: 5, remember: true } },
      { unit: "avatar", type: "affect.state", data: { valence: 0.2, arousal: 0.3, mood: "neutral" } },
      { unit: "memory", type: "memory.recall.request", data: { id: "r1", query: "q", injected: true } },
      { unit: "voice", type: "brain.say", data: say },
      { unit: "voice", type: "brain.say", data: { ...say, route: ["file"], injected: false } },
      { unit: "cortex", type: "attention.focus", data: { reason: "r", score: 0.5 } },
    ];
    const ids: string[] = [];
    for (const body of bodies) ids.push(idOf(await json(port, "/inject/event", body)));
    const rows = await published();
    assert.deepEqual(ids, await dashboardIds(), "each answer carries the bus id of its entry");
    assert.deepEqual(rows.map(([t]) => t), bodies.map((b) => b.type));
    assert.deepEqual(rows[0], ["chat.message", '{"platform":"twitch","user":"bob","text":"hi","isMod":false,"isSub":false,"mentionsCohost":false,"injected":true}']);
    assert.deepEqual(rows[1], ["vision.summary", '{"text":"boss","changed":true,"injected":true}']);
    assert.ok(!rows[3]![1].includes("injected") && !rows[4]![1].includes("injected"), "no injected member where the schema has none");
    assert.ok(rows[5]![1].includes('"injected":true') && rows[6]![1].includes('"injected":true'));
    assert.equal(rows.filter(([t]) => t === "control").length, 0, "an injected brain.say is no control say");
    fixed(kind, "event injections", rows, EVENT_ROWS);
    agree(kind, "event injections", rows);
  });

  // @spec DSRV-RTE-020
  test("an injection for a unit whose latest heartbeat is stopping is 409 and publishes nothing, and one for a degraded unit is accepted", async () => {
    await clean();
    const port = server().port;
    await seed(port, { affect: "stopping", chat: "stopping", cortex: "degraded", tools: "ready" }, { affect: "down", chat: "down", cortex: "degraded", tools: "up" });
    const refused = async (path: string, body: Json, unit: string) => {
      const r = await json(port, path, body);
      assert.deepEqual([r.status, r.text, headersOf(r)], [409, JSON.stringify({ ok: false, detail: `service not running: ${unit}` }), { "content-type": "application/json" }], JSON.stringify(body));
    };
    await refused("/inject/event", { unit: "affect", type: "chat.message", data: chat("hi") }, "affect");
    await refused("/inject/text", { level: "service", text: "hi" }, "chat");
    assert.deepEqual(await published(), []);
    // the other units' states do not matter: chat is down and tools is up
    idOf(await json(port, "/inject/text", { level: "service", as: "tool", text: "stream_info" }));
    idOf(await json(port, "/inject/event", { unit: "cortex", type: "attention.focus", data: { reason: "r", score: 0.5 } }));
    idOf(await json(port, "/inject/text", { level: "bus", text: "bus level is not refused for chat" }));
    const rows = await published();
    assert.deepEqual(rows.map(([t]) => t), ["inject.request", "attention.focus", "chat.message"]);
    const shown = withoutIds(rows, [(JSON.parse(rows[0]![1]) as { id: string }).id]);
    fixed(kind, "not running", shown, NOT_RUNNING_ROWS);
    agree(kind, "not running", shown);
  });

  // @spec DSRV-EVT-003, MOD-TEST-002
  test("data the schema refuses is 400 with the paths of its issues and leaves nothing on the stream", async () => {
    await clean();
    const port = server().port;
    await seed(port, ...UP("salience", "voice"));
    const bad = async (body: Json, paths: string[]) => {
      const r = await json(port, "/inject/event", body);
      assert.deepEqual([r.status, headersOf(r)], [400, { "content-type": "application/json" }], JSON.stringify(body));
      const j = JSON.parse(r.text) as { ok: boolean; issues: { path: string; message: string }[] };
      assert.deepEqual([j.ok, j.issues.map((i) => i.path)], [false, paths], JSON.stringify(body));
      assert.ok(j.issues.every((i) => i.message.length > 0));
    };
    await bad({ unit: "salience", type: "chat.message", data: { platform: "irc", user: 7 } }, ["platform", "user", "text"]);
    await bad({ unit: "salience", type: "chat.message" }, [""]);
    await bad({ unit: "voice", type: "brain.say", data: { id: "s", text: "hi", emotion: "neutral", route: ["file", 5] } }, ["route.1"]);
    assert.deepEqual(await published(), []);
  });
});

// ------------------------------------------------------------------------------------------------------ the binary injection routes

const redisUrl = (): string => {
  if (!("url" in REDIS)) throw new Error("no Redis");
  return REDIS.url;
};
/** The bytes of the upload `id` as ASCII text and the time it has left (the helper reads a reply as UTF-8, so the cases send ASCII). */
const stored = async (id: string): Promise<{ bytes: string | null; pttl: number }> => ({
  bytes: (await redisRun(redisUrl(), ["GET", uploadKey(id)])) as string | null,
  pttl: (await redisRun(redisUrl(), ["PTTL", uploadKey(id)])) as number,
});
/** Every upload key the suite's database holds: the run's requests made them all, so this is what they stored. */
const uploadKeys = async (): Promise<string[]> => ((await redisRun(redisUrl(), ["KEYS", uploadKey("*")])) as string[]).toSorted();
const bin = (port: number, path: string, body: string | Buffer, type?: string): Promise<Reply> =>
  request(port, path, { method: "POST", headers: { ...(type === undefined ? {} : { "content-type": type }), ...bearer }, body });
type InjectRequest = { id: string; target: string; kind: string; uploadId: string; contentType: string; meta?: { user?: string; source?: string }; remember: boolean };
/** The `inject.request` entries a run published, each upload recorded for the clean-up, and the rows with the ids written as `<id>` and `<upload>` for the servers to be compared. */
const injectRequests = async (): Promise<{ parsed: InjectRequest[]; rows: [string, string][] }> => {
  const rows = await published();
  const parsed = rows.map(([type, data]) => {
    const d = JSON.parse(data) as InjectRequest;
    // Recorded before anything is asserted on it, so a case that fails after this still has the key deleted by the next clean.
    made(d.uploadId);
    assert.equal(type, "inject.request");
    assert.match(d.uploadId, /^[0-9a-f]{32}$/);
    return d;
  });
  const blind = rows.map(([t, data], i): [string, string] => [t, data.replaceAll(parsed[i]!.id, "<id>").replaceAll(parsed[i]!.uploadId, "<upload>")]);
  return { parsed, rows: blind };
};

// What each accepted clip leaves in Redis and on the stream: the key, the bytes, the expiry and the entry's exact `data` text; the node and the rust server must leave the same.
conformance("the binary injection routes over a Redis", { needsRedis: true }, (server, kind) => {
  // @spec DASH-SRV-INJ-005, DASH-SRV-INJ-009, DASH-SRV-INJ-010, DASH-SRV-UPL-002, DSRV-RTE-022, DSRV-RTE-023
  test("an accepted image and accepted audio are stored under cohost:upload:<id> with the default expiry, answered 202 {id}, and published as inject.request with the exact data", async () => {
    await clean();
    const port = server().port;
    await seed(port, ...UP("eyes", "ears", "connector-discord"));
    const sent = [
      ["/inject/image?user=bob&remember=1", "PNG-1", "image/png"],
      ["/inject/audio?user=al&source=desktop", "RIFF-2", "audio/ogg; codecs=opus"],
      ["/inject/audio", "RIFF-3", "audio/wav"],
      ["/inject/audio?target=connector-discord&user=cy", "RIFF-4", "AUDIO/MP4"],
      ["/inject/audio?target=ears&source=a-1", "RIFF-5", "audio/x-wav"],
    ] as const;
    const ids: string[] = [];
    for (const [path, body, type] of sent) ids.push(idOf(await bin(port, path, body, type)));
    const { parsed, rows } = await injectRequests();
    assert.deepEqual(parsed.map((d) => d.id), ids, "each answer carries the id of its inject.request");
    for (const [i, d] of parsed.entries()) {
      const { bytes, pttl } = await stored(d.uploadId);
      assert.equal(bytes, sent[i]![1], `the bytes of ${d.uploadId}`);
      assert.ok(pttl > 290_000 && pttl <= 300_000, `the upload expires within the default 300000 ms, not ${pttl}`);
    }
    assert.deepEqual(await uploadKeys(), parsed.map((d) => uploadKey(d.uploadId)).toSorted(), "nothing else was stored");
    assert.deepEqual(rows.map(([, d]) => d), [
      '{"id":"<id>","target":"eyes","kind":"image","uploadId":"<upload>","contentType":"image/png","meta":{"user":"bob"},"remember":true}',
      '{"id":"<id>","target":"ears","kind":"audio","uploadId":"<upload>","contentType":"audio/ogg","meta":{"user":"al","source":"desktop"},"remember":false}',
      '{"id":"<id>","target":"ears","kind":"audio","uploadId":"<upload>","contentType":"audio/wav","remember":false}',
      '{"id":"<id>","target":"connector-discord","kind":"audio","uploadId":"<upload>","contentType":"audio/mp4","meta":{"user":"cy"},"remember":false}',
      '{"id":"<id>","target":"ears","kind":"audio","uploadId":"<upload>","contentType":"audio/x-wav","meta":{"source":"a-1"},"remember":false}',
    ]);
    assert.equal(new Set(parsed.map((d) => d.uploadId)).size, parsed.length, "each upload has its own id");
  });

  // Every byte value, so a decoding that alters bytes above 0x7f (UTF-8 replacement characters, a latin-1 round trip) is caught.
  // @spec DASH-SRV-UPL-002, DSRV-RTE-022, DSRV-RTE-023
  test("an image and a clip of all 256 byte values are stored as a Redis string under cohost:upload:<id> with the default expiry and read back byte for byte", async () => {
    await clean();
    const port = server().port;
    await seed(port, ...UP("eyes", "ears"));
    const everyByte = Buffer.from(Array.from({ length: 256 }, (_, i) => i));
    idOf(await bin(port, "/inject/image", everyByte, "image/png"));
    idOf(await bin(port, "/inject/audio", everyByte, "audio/wav"));
    const { parsed } = await injectRequests();
    assert.equal(parsed.length, 2);
    for (const d of parsed) {
      assert.equal(await redisRun(redisUrl(), ["TYPE", uploadKey(d.uploadId)]), "string", `the type of ${d.uploadId}`);
      const pttl = (await redisRun(redisUrl(), ["PTTL", uploadKey(d.uploadId)])) as number;
      assert.ok(pttl > 290_000 && pttl <= 300_000, `the upload expires within the default 300000 ms, not ${pttl}`);
    }
    // The key listing comes before the takes, which delete the keys.
    assert.deepEqual(await uploadKeys(), parsed.map((d) => uploadKey(d.uploadId)).toSorted(), "nothing else was stored");
    const bus = new Bus("conformance-reader", undefined, redisUrl());
    try {
      for (const d of parsed) {
        const got = await bus.takeUpload(d.uploadId);
        assert.ok(Buffer.isBuffer(got), `the upload ${d.uploadId} was not stored`);
        assert.equal(got.length, 256, `the length of ${d.uploadId}`);
        assert.ok(got.equals(everyByte), `the bytes of ${d.uploadId} are the bytes sent`);
      }
    } finally {
      await bus.stop();
    }
  });

  // @spec DASH-SRV-INJ-005, DSRV-RTE-022
  test("the query is read as URLSearchParams reads it: an empty user is none, the first of a repeated parameter counts, and remember is true for 1 and true alone", async () => {
    await clean();
    const port = server().port;
    await seed(port, ...UP("ears"));
    const queries = ["user=", "user=&user=a", "user=a&user=b", "user=a+b%20c%C3%A9", "x=1&user=%zz", "remember=TRUE", "remember=true", "remember=1&remember=0", "remember=0&remember=1", "remember=yes", "remember=", "level=service&level=bus"];
    for (const q of queries) idOf(await bin(port, `/inject/audio?${q}`, "RIFF", "audio/wav"));
    const { parsed, rows } = await injectRequests();
    assert.deepEqual(parsed.map((d) => [d.meta?.user, d.remember]), [
      [undefined, false], [undefined, false], ["a", false], ["a b cé", false], ["%zz", false], [undefined, false], [undefined, true], [undefined, true], [undefined, false], [undefined, false], [undefined, false], [undefined, false],
    ], JSON.stringify(queries));
    // The entry's `meta` is stated here, not rebuilt from what the server wrote: `"meta":{}` and no `meta` are different texts, and an empty or
    // absent `user` leaves none.
    const expected: [{ user: string } | undefined, boolean][] = [
      [undefined, false], [undefined, false], [{ user: "a" }, false], [{ user: "a b c\u00e9" }, false], [{ user: "%zz" }, false], [undefined, false],
      [undefined, true], [undefined, true], [undefined, false], [undefined, false], [undefined, false], [undefined, false],
    ];
    fixed(kind, "the query's entries", rows, expected.map(([meta, remember]) => requestRow("ears", "audio", "audio/wav", meta, remember)));
  });

  // @spec DASH-SRV-INJ-008, DASH-SRV-INJ-010, DSRV-RTE-020, DSRV-RTE-022
  test("a clip for a unit whose latest heartbeat is stopping is 409 and stores and publishes nothing, whatever state the other units are in, and a degraded unit is accepted", async () => {
    await clean();
    const port = server().port;
    await seed(port, { eyes: "stopping", ears: "ready", "connector-discord": "stopping" }, { eyes: "down", ears: "up", "connector-discord": "down" });
    const refused = async (path: string, type: string, unit: string) => {
      const r = await bin(port, path, "RIFF", type);
      assert.deepEqual([r.status, r.text, headersOf(r)], [409, JSON.stringify({ ok: false, detail: `service not running: ${unit}` }), { "content-type": "application/json" }], path);
    };
    await refused("/inject/image", "image/png", "eyes");
    await refused("/inject/audio?target=connector-discord", "audio/wav", "connector-discord");
    assert.deepEqual(await published(), []);
    assert.deepEqual(await uploadKeys(), [], "nothing was stored");
    idOf(await bin(port, "/inject/audio", "RIFF", "audio/wav"));
    await seed(port, { eyes: "degraded" }, { eyes: "degraded" });
    idOf(await bin(port, "/inject/image", "PNG", "image/png"));
    const { parsed, rows } = await injectRequests();
    assert.deepEqual(parsed.map((d) => d.target), ["ears", "eyes"]);
    assert.deepEqual(rows, [requestRow("ears", "audio", "audio/wav"), requestRow("eyes", "image", "image/png")], "each entry's exact text");
  });
});

// The caps and the expiry are the settings' (DSRV-RTE-025), on both servers.
conformance("the binary injection routes' limits over a Redis", {
  needsRedis: true,
  seed: (s) => { for (const [k, v] of [["dashboard.inject.max_image_bytes", 1024], ["dashboard.inject.max_audio_bytes", 2048], ["dashboard.inject.ttl_ms", 90_000]] as const) assert.equal(s.setKey(k, v).ok, true, k); },
}, (server) => {
  // @spec DASH-SRV-INJ-006, DASH-SRV-UPL-001, DASH-SRV-UPL-002, DSRV-RTE-025
  test("a body at the cap of its kind is stored whole with the configured expiry and one over it is 413 and stores nothing", async () => {
    await clean();
    const port = server().port;
    await seed(port, ...UP("eyes", "ears"));
    idOf(await bin(port, "/inject/image", "a".repeat(1024), "image/png"));
    idOf(await bin(port, "/inject/audio", "b".repeat(2048), "audio/wav"));
    const { parsed, rows } = await injectRequests();
    for (const [i, want] of ["a".repeat(1024), "b".repeat(2048)].entries()) {
      const { bytes, pttl } = await stored(parsed[i]!.uploadId);
      assert.equal(bytes, want);
      assert.ok(pttl > 80_000 && pttl <= 90_000, `the upload expires within ttl_ms 90000, not ${pttl}`);
    }
    const keys = await uploadKeys();
    assert.equal(keys.length, 2);
    const over = await bin(port, "/inject/image", "a".repeat(1025), "image/png");
    assert.deepEqual([over.status, over.text, over.header("content-type")], [413, "image exceeds 1024 bytes", "text/plain; charset=utf-8"]);
    const overAudio = await bin(port, "/inject/audio", "b".repeat(2049), "audio/wav");
    assert.deepEqual([overAudio.status, overAudio.text], [413, "audio exceeds 2048 bytes"]);
    assert.deepEqual(await uploadKeys(), keys, "the refused bodies were not stored");
    assert.equal((await published()).length, 2, "and not published");
    assert.deepEqual(rows, [requestRow("eyes", "image", "image/png"), requestRow("ears", "audio", "audio/wav")], "each entry's exact text");
  });
});

// The personality write publishes the reload after it saves and projects (DSRV-RTE-035); the entry it leaves, the projections it writes and
// the warning header of a projection that cannot be written are the same on both servers.
conformance("PUT /personality over a Redis", { needsRedis: true }, (server, kind) => {
  const put = (port: number, body: string) => request(port, "/personality", { method: "PUT", headers: bearer, body });
  const seen = (r: Reply): [number, Record<string, string>, string] => [r.status, headersOf(r), r.text];

  // @spec DASH-SRV-HTTP-006, STORE-PROJ-006, DSRV-RTE-035, DSRV-EVT-002
  test("a save is stored, projected for every unit that declares the personality, published as control reload_personality and answered 204 with no header", async () => {
    await clean();
    const s = server();
    const r = await put(s.port, "# Coco v2\n\u00e9 \ud83d\ude00\n");
    assert.deepEqual(seen(r), [204, {}, ""]);
    assert.deepEqual(await published(), [["control", '{"cmd":"reload_personality"}']]);
    assert.equal((await request(s.port, "/personality")).text, "# Coco v2\n\u00e9 \ud83d\ude00\n");
    const files = projections(s);
    assert.ok(Object.keys(files).length > 0);
    for (const [name, text] of Object.entries(files)) assert.equal((JSON.parse(text) as { documents: { personality?: string } }).documents.personality, "# Coco v2\n\u00e9 \ud83d\ude00\n", name);
    // The units that declare the personality document (STORE-PROJ-006) are each projected with that document alone, under their own name.
    fixed(kind, "personality save", Object.keys(files), ["cortex", "memory"]);
    fixed(kind, "personality save", Object.entries(files).map(([name, text]) => { const j = JSON.parse(text) as { format: number; unit: string; documents: object }; return [name, j.format, j.unit, j.documents]; }),
      ["cortex", "memory"].map((name) => [name, 1, name, { personality: "# Coco v2\n\u00e9 \ud83d\ude00\n" }]));
    agree(kind, "personality save", [seen(r), files]);
  });

  // @spec DASH-SRV-HTTP-006, DSRV-RTE-036
  test("a save whose projections cannot be written is still stored and published and answered 204 with the warning in x-cohost-warning", async () => {
    await clean();
    const s = server();
    const undo = breakProjections(s);
    try {
      const r = await put(s.port, "# Coco v3 \u00e9\n");
      assert.equal(r.status, 204);
      const warning = r.header("x-cohost-warning")!;
      assert.match(warning, /^the personality is saved, but its projections could not be rewritten: .*; units that start now read the previous text$/);
      assert.match(warning, /^[\x20-\x7e]{1,500}$/);
      assert.deepEqual(await published(), [["control", '{"cmd":"reload_personality"}']]);
      assert.equal((await request(s.port, "/personality")).text, "# Coco v3 \u00e9\n");
      const shown = warning.replaceAll(s.root, "<root>");
      fixed(kind, "personality projection failure", [r.status, shown], [204, "the personality is saved, but its projections could not be rewritten: cannot write the projections: <root>/data is a symbolic link; units that start now read the previous text"]);
      agree(kind, "personality projection failure", [r.status, shown]);
    } finally { undo(); }
  });
});

// The avatar-frame stream `<prefix>:avatar.frames` (BUS-AVF-001) read by the renderer relay as `Bus.tailAvatarFrames` reads it (BUS-AVF-007,
// BUS-AVF-008), through what a page on `/avatar/ws` is sent. The crate's own tests hold the read's loop (crates/cohost-dashboard/tests/avatar_frames.rs);
// these cases hold what only a Redis shows: that the same entries reach a page as the same text on both servers. The batching of a burst is not
// asserted, since entries that reach the reader in separate reads are sent separately.
conformance("the avatar relay's frames over a Redis", { needsRedis: true }, (server) => {
  /** A frame in the order of `AvatarFrameSchema` (BUS-AVF-002). */
  const BASE = { mouthOpen: 0.5, mouthSmile: 0.25, headX: 1.5, headY: -2, headZ: 3, eyeX: 0.1, eyeY: -0.1, blink: 0, emotion: "neutral", intensity: 0.5, expression: "" };
  const frame = (o: Record<string, unknown> = {}): Record<string, unknown> => ({ ...BASE, ...o });
  const frameMessages = (page: Page): { text: string; frame: Record<string, unknown> }[] =>
    page.messages.map((text) => ({ text, msg: JSON.parse(text) as { type: string; frame: Record<string, unknown> } })).filter((m) => m.msg.type === "frame").map((m) => ({ text: m.text, frame: m.msg.frame }));
  /** Polls for a message of the page that `pred` accepts: the wait is for a network hop, not for the order of two tasks. */
  async function arrives(page: Page, pred: (m: string) => boolean, ms = 10_000): Promise<string> {
    const end = Date.now() + ms;
    while (Date.now() < end) {
      const m = page.messages.find(pred);
      if (m !== undefined) return m;
      await sleep(25);
    }
    throw new Error(`no such message arrived: ${JSON.stringify(page.messages.slice(-5))}`);
  }
  /**
   * Resolves once the server's frame read runs: a frame published before it starts (it reads from the end of the stream) reaches no page, and
   * neither server announces that it is reading, so probe frames are published until one reaches the page.
   */
  async function reading(page: Page): Promise<void> {
    for (let i = 0; i < 100; i++) {
      await publishFrames(JSON.stringify(frame({ expression: "probe" })));
      await arrives(page, (m) => m.includes('"type":"frame"'), 200).then(() => undefined, () => undefined);
      if (frameMessages(page).length > 0) return;
    }
    throw new Error("the frame read never delivered a frame");
  }
  const isProbe = (f: Record<string, unknown>): boolean => f.expression === "probe";
  const withStream = async (run: () => Promise<void>): Promise<void> => {
    await dropFrames();
    try { await run(); } finally { await dropFrames(); }
  };

  // First of the frame cases on purpose: the state stays live for a while after a frame, so the state before any frame can be seen only here.
  // @spec DASH-AV-AVR-008, DASH-AV-AVR-009, DSRV-WS-013
  test("a frame makes the state live: a page is sent the status message with state live, as the same text on both servers", () => withStream(async () => {
    const page = await join(server().port);
    assert.notEqual(JSON.parse(page.messages[1]!).state, "live", "no frame has been read yet");
    await reading(page);
    const live = await arrives(page, (m) => m.includes('"type":"status"') && m.includes('"state":"live"'));
    assert.deepEqual([page.messages[1], live], ['{"type":"status","state":"waiting","driver":null}', '{"type":"status","state":"live","driver":null}']);
    page.ws.close();
  }));

  // @spec DSRV-WS-013, DSRV-WS-022, DASH-AV-AVR-010, DASH-AV-AVR-011, BUS-AVF-007
  test("a frame published to the avatar-frame stream reaches a connected page as the same frame message on both servers, its members in the schema's order whatever order the entry wrote them", () => withStream(async () => {
    const page = await join(server().port);
    await reading(page);
    const sent = frame({ mouthOpen: 0.77, expression: "wave" });
    // The entry writes the members in reverse, with whitespace; the page is sent the schema's order, compact.
    await publishFrames(JSON.stringify(Object.fromEntries(Object.entries(sent).toReversed()), null, 1));
    const text = await arrives(page, (m) => m.includes('"mouthOpen":0.77'));
    assert.equal(text, JSON.stringify({ type: "frame", frame: sent }));
    page.ws.close();
  }));

  // @spec DSRV-WS-020, BUS-AVF-008, DASH-AV-AVR-034
  test("an entry that does not decode is dropped on both servers: a missing data field, text that is not JSON, a value out of range, an unknown member, an unknown emotion and an expression over 64 characters reach no page", () => withStream(async () => {
    const page = await join(server().port);
    await reading(page);
    await xaddFrame("ts", String(Date.now()));
    await xaddFrame("ts", String(Date.now()), "data", "not json");
    await xaddFrame("ts", String(Date.now()), "data", JSON.stringify(frame({ mouthOpen: 2 })));
    await xaddFrame("ts", String(Date.now()), "data", JSON.stringify({ ...frame(), extra: 1 }));
    await xaddFrame("ts", String(Date.now()), "data", JSON.stringify(frame({ emotion: "furious" })));
    await xaddFrame("ts", String(Date.now()), "data", JSON.stringify(frame({ expression: "x".repeat(65) })));
    // The newest valid frame of the burst is the one that must arrive, and nothing malformed arrives before it or after it.
    await publishFrames(JSON.stringify(frame({ mouthOpen: 0.33, expression: "after" })));
    const text = await arrives(page, (m) => m.includes('"expression":"after"'));
    await page.barrier();
    const seen = frameMessages(page).filter((m) => !isProbe(m.frame));
    assert.deepEqual(seen.map((m) => m.text), [text]);
    assert.equal(text, JSON.stringify({ type: "frame", frame: frame({ mouthOpen: 0.33, expression: "after" }) }));
    page.ws.close();
  }));

  // @spec DSRV-WS-013, DASH-AV-AVR-012, BUS-AVF-007
  test("the newest frame of a burst is the one a page is last sent, on both servers", () => withStream(async () => {
    const page = await join(server().port);
    await reading(page);
    await publishFrames(...[0.11, 0.12, 0.13, 0.14, 0.15].map((m) => JSON.stringify(frame({ mouthOpen: m, expression: "burst" }))));
    const text = await arrives(page, (m) => m.includes('"mouthOpen":0.15'));
    await page.barrier();
    const burst = frameMessages(page).filter((m) => m.frame.expression === "burst");
    assert.equal(burst.at(-1)!.text, text, "the newest frame is the last one sent");
    assert.equal(burst.every((m) => (m.frame.mouthOpen as number) >= 0.11), true);
    assert.equal(text, JSON.stringify({ type: "frame", frame: frame({ mouthOpen: 0.15, expression: "burst" }) }));
    page.ws.close();
  }));
});
