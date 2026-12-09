import { test } from "node:test";
import assert from "node:assert/strict";
import { exchange } from "./http.js";
import { openFeed } from "./feed-client.js";
import { conformance } from "./suite.js";

const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));

/** An upgrade request as a browser sends it, the headers given in place of the defaults named. */
const upgrade = (path: string, headers: Record<string, string>): string =>
  `GET ${path} HTTP/1.1\r\n${Object.entries(headers).map(([k, v]) => `${k}: ${v}\r\n`).join("")}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n`;

// Redis is absent: both servers start without one, and the feed is all they are asked for here.
conformance("the /ws upgrade and the feed without a Redis", {}, (server) => {
  // @spec DSRV-WS-003, DASH-HOST-004, DASH-HOST-009
  test("an upgrade with a foreign Host is answered 403 with no body and `connection: close` before the upgrade, on both listeners", async () => {
    const s = server();
    for (const port of [s.port, s.lanPort]) {
      const r = await exchange(port, upgrade("/ws", { Host: "evil.example" }));
      assert.deepEqual([r.status, r.header("content-length"), r.header("connection"), r.body.length], [403, "0", "close", 0], `port ${port}`);
    }
  });

  // @spec DSRV-WS-003, DASH-HOST-008
  test("an upgrade with a foreign, null or unparsable Origin is answered 403 with no body on both listeners", async () => {
    const s = server();
    for (const port of [s.port, s.lanPort]) {
      for (const origin of ["http://evil.example", "null", "not a url", "file://"]) {
        const r = await exchange(port, upgrade("/ws", { Host: `127.0.0.1:${port}`, Origin: origin }));
        assert.deepEqual([r.status, r.header("content-length"), r.header("connection"), r.body.length], [403, "0", "close", 0], `${port} ${origin}`);
      }
    }
  });

  // @spec DSRV-WS-003, DASH-HOST-002
  test("an upgrade for any other path is answered 400 with no body, and the guards come first", async () => {
    const s = server();
    for (const port of [s.port, s.lanPort]) {
      const r = await exchange(port, upgrade("/nope", { Host: `127.0.0.1:${port}` }));
      assert.deepEqual([r.status, r.header("content-length"), r.header("connection"), r.body.length], [400, "0", "close", 0], `port ${port}`);
      const guarded = await exchange(port, upgrade("/nope", { Host: `127.0.0.1:${port}`, Origin: "http://evil.example" }));
      assert.equal(guarded.status, 403, `port ${port}: the Origin is refused before the path is looked at`);
    }
  });

  // @spec DASH-HOST-008, DASH-HOST-001
  test("an upgrade with no Origin, or an Origin equal to its Host, is accepted on both listeners", async () => {
    const s = server();
    for (const port of [s.port, s.lanPort]) {
      const bare = await openFeed(port);
      const same = await openFeed(port, { Origin: `http://127.0.0.1:${port}` });
      bare.close();
      same.close();
    }
  });

  // @spec DASH-SRV-FEED-001, DASH-SRV-FEED-008, DASH-SRV-FEED-010
  test("a client is sent the services snapshot, then the stack snapshot, with Docker unavailable", async () => {
    const s = server();
    for (const port of [s.port, s.lanPort]) {
      const feed = await openFeed(port);
      const stack = await feed.waitFor((m) => m.type === "stack");
      assert.deepEqual(feed.messages.slice(0, 2).map((m) => m.type), ["services", "stack"], `port ${port}`);
      assert.ok(Array.isArray(feed.messages[0]!.services) && feed.messages[0]!.services.length > 0);
      for (const entry of feed.messages[0]!.services) assert.deepEqual([typeof entry.service, entry.state], ["string", "unknown"]);
      assert.equal(stack.state, "docker-unavailable");
      assert.equal(stack.action, null);
      assert.equal(stack.last, null);
      assert.deepEqual(stack.services, []);
      feed.close();
    }
  });

  // @spec DASH-SRV-HTTP-012, DASH-SRV-FEED-009, DASH-SRV-FEED-008
  test("with no Redis the client still gets both snapshots and is told the bus is unreachable", async () => {
    const s = server();
    const feed = await openFeed(s.port);
    const unreachable = await feed.waitFor((m) => m.type === "stack" && m.bus === "unreachable");
    assert.equal(unreachable.state, "docker-unavailable");
    assert.ok(!feed.messages.some((m) => m.replay), "no replay could be read");
    feed.close();
  });

  // @spec DSRV-WS-006
  test("what a client sends is ignored, whatever its size, and the socket stays open", async () => {
    const s = server();
    const feed = await openFeed(s.lanPort);
    feed.ws.send("x".repeat(100_000));
    feed.ws.send(Buffer.alloc(70_000, 1));
    feed.ws.send(JSON.stringify({ type: "anything" }));
    await sleep(500);
    assert.equal(feed.ws.readyState, feed.ws.OPEN);
    const other = await openFeed(s.lanPort);
    await other.waitFor((m) => m.type === "stack");
    other.close();
    feed.close();
  });
});
