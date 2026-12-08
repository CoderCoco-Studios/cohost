import { test } from "node:test";
import assert from "node:assert/strict";
import { openFeed } from "./feed-client.js";
import { clean, xadd } from "./redis.js";
import { conformance } from "./suite.js";

const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
const chat = (text: string) => ({ platform: "twitch", user: "a", text });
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
    const replayed = feed.messages.slice(2);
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
    await xadd("cohost:health", "service.heartbeat", "brain", hb);
    const pushed = await feed.waitFor((m) => m.type === "services" && m.services.some((e: { service: string; state: string }) => e.service === "brain" && e.state === "up"));
    assert.ok(pushed);
    assert.ok(!feed.messages.some((m) => m.type === "service.heartbeat"));
    feed.close();
  });

  // @spec DASH-SRV-HEALTH-001, DSRV-EVT-021, DSRV-HB-001, DSRV-HB-002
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
