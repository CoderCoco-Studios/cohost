import { test } from "node:test";
import assert from "node:assert/strict";
import { Bus } from "@cohost/bus";
import { openFeed, type FeedClient } from "./feed-client.js";
import { request } from "./http.js";
import { REDIS, clean, redisRun, xadd } from "./redis.js";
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
