import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { Conn, request } from "./http.js";
import { conformance } from "./suite.js";

const bearer = { authorization: `Bearer ${TOKEN}` };

conformance("the body reader", {}, (server, kind) => {
  // @spec DASH-SRV-HTTP-015
  test("a body that no route reads is drained and does not make the answer a 413", async () => {
    const r = await request(server().port, "/unlock/link", { method: "POST", headers: bearer, body: "x".repeat(200 * 1024) });
    assert.equal(r.status, 200, r.text);
  });

  // @spec DASH-SRV-HTTP-011, DASH-SRV-HTTP-015
  test("a body over 64 KiB on a route that reads one is 413 body too large", async () => {
    const big = await request(server().port, "/control", { method: "POST", headers: { ...bearer, "content-type": "application/json" }, body: "x".repeat(64 * 1024 + 1) });
    assert.deepEqual([big.status, big.text], [413, "body too large"]);
    assert.equal(big.header("content-type"), undefined);
  });

  // DSRV-HTTP-008 is the one place the two servers differ in what our own code decides, by the owner's ruling: past the cap the Rust
  // server answers at once with `connection: close` and closes, where the Node server reads and discards the rest of the body and keeps
  // the connection (its answer carries no `connection` header of its own).
  // @spec DSRV-HTTP-008, DASH-SRV-HTTP-015
  test("a body over the cap is answered 413 with connection: close and the connection closed by the Rust server, and kept by the Node server", async () => {
    const port = server().port;
    const body = "x".repeat(64 * 1024 + 1);
    const c = await Conn.open(port);
    c.write(`POST /control HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nauthorization: Bearer ${TOKEN}\r\nContent-Length: ${body.length}\r\n\r\n${body}`);
    const r = await c.read();
    assert.deepEqual([r.status, r.text], [413, "body too large"]);
    if (kind === "rust") {
      assert.equal(r.header("connection"), "close");
      await Promise.race([c.closed, new Promise((_, no) => setTimeout(() => no(new Error("the connection stayed open after the 413")), 5000))]);
    } else {
      c.write(`GET /health HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\n\r\n`);
      const h = await c.read();
      assert.deepEqual([h.status, h.text], [200, "ok"], "the Node server kept the connection");
    }
    c.destroy();
  });

  // DSRV-HTTP-009 is the second place the two servers differ, for the same reason: the gate refuses a request without reading its body,
  // and the Rust server then closes the connection and says so, where the Node server drains the body and keeps the connection. The
  // `connection` and `keep-alive` headers are read here, which `headersOf` of the other files strips.
  // @spec DSRV-HTTP-009, DSRV-HTTP-007
  test("the gate's refusal of a request whose body is unread carries connection: close on the Rust server and keep-alive: timeout=5 on the Node server; a request with no body keeps the connection on both", async () => {
    const port = server().port;
    const unread = await Conn.open(port);
    unread.write(`POST /control HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nContent-Length: ${1024 * 1024}\r\n\r\n${"x".repeat(100 * 1024)}`);
    const r = await unread.read();
    assert.equal(r.status, 401);
    if (kind === "rust") {
      assert.deepEqual([r.header("connection"), r.header("keep-alive")], ["close", undefined]);
    } else {
      assert.deepEqual([r.header("connection") === "close", r.header("keep-alive")], [false, "timeout=5"]);
    }
    unread.destroy();
    const empty = await Conn.open(port);
    for (let round = 0; round < 2; round++) {
      empty.write(`POST /control HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nContent-Length: 0\r\n\r\n`);
      const e = await empty.read();
      assert.deepEqual([e.status, e.header("connection") === "close", e.header("keep-alive")], [401, false, "timeout=5"], `round ${round}`);
    }
    empty.destroy();
  });

  // DSRV-HTTP-009 covers any answer written before the body has arrived whole, so a binary route's 415 is closed the same way as the
  // gate's refusal: the body is still in flight when the answer is written, and arrives after the answer is read.
  // @spec DSRV-HTTP-009, DSRV-HTTP-007
  test("a 415 written while the request's body is still in flight carries connection: close on the Rust server and keep-alive: timeout=5 on the Node server; with the body in it keeps the connection on both", async () => {
    const port = server().port;
    const head = (length: number) => `POST /inject/audio HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nauthorization: Bearer ${TOKEN}\r\ncontent-type: image/png\r\nContent-Length: ${length}\r\n\r\n`;
    const inflight = await Conn.open(port);
    inflight.write(head(1024 * 1024));
    const r = await inflight.read();
    assert.equal(r.status, 415);
    if (kind === "rust") {
      assert.deepEqual([r.header("connection"), r.header("keep-alive")], ["close", undefined]);
      inflight.write("x".repeat(64 * 1024));
      await Promise.race([inflight.closed, new Promise((_, no) => setTimeout(() => no(new Error("the connection stayed open after the 415")), 5000))]);
    } else {
      assert.deepEqual([r.header("connection") === "close", r.header("keep-alive")], [false, "timeout=5"]);
    }
    inflight.destroy();
    const whole = await Conn.open(port);
    for (let round = 0; round < 2; round++) {
      whole.write(`${head(3)}abc`);
      const e = await whole.read();
      assert.deepEqual([e.status, e.header("connection") === "close", e.header("keep-alive")], [415, false, "timeout=5"], `round ${round}`);
    }
    whole.destroy();
  });

  // @spec DASH-SRV-HTTP-018
  test("a body that is not valid UTF-8 is 400 with the issue and nothing is published", async () => {
    const s = server();
    for (const bad of [[0x80], [0xc3], [0xc0, 0xaf], [0xed, 0xa0, 0xbd]]) {
      const r = await request(s.port, "/control", { method: "POST", headers: { ...bearer, "content-type": "application/json" }, body: Buffer.concat([Buffer.from('{"cmd":"mute","text":"'), Buffer.from(bad)]) });
      assert.equal(r.status, 400, JSON.stringify(bad));
      assert.equal(r.header("content-type"), "application/json");
      assert.equal(r.header("cache-control"), "no-store");
      assert.deepEqual(JSON.parse(r.text), { ok: false, issues: [{ path: "", message: "the body is not valid UTF-8" }] });
    }
  });
});
