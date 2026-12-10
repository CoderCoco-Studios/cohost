import { test } from "node:test";
import assert from "node:assert/strict";
import { once } from "node:events";
import { WebSocket } from "ws";
import { TOKEN } from "./daemon.js";
import { exchange, request, type Reply } from "./http.js";
import { conformance, sameAsNode } from "./suite.js";

// The renderer relay (`/avatar/ws` on both listeners and `GET /avatar/renderer`) held to the Node server's observable behavior: the
// connect pair as text, every refusal's raw answer (the `date` the HTTP library adds aside), the caps, the close codes of the message
// cap and rate, the model report in the snapshot and an applied-view change pushed to a socket. Frames need a frame on the bus: the
// Rust server's source delivers none until the bus crate can read the avatar-frame stream (DSRV-WS-013), so frame fan-out is held by
// the crate's own tests with a source they drive (crates/cohost-dashboard/tests/relay.rs and relay_socket.rs); the rate window, the
// ping and the send limit are held there on an injected clock.

const bearer = { authorization: `Bearer ${TOKEN}` };

/** A relay client: every text message it receives, in order, and how it closed. */
interface Page {
  ws: WebSocket;
  messages: string[];
  closeCode: () => number | undefined;
  /** Resolves when `n` messages have arrived. */
  until(n: number): Promise<void>;
  /** Resolves once the server has handled everything this client sent before. */
  barrier(): Promise<void>;
  closed: Promise<number>;
}

const open: WebSocket[] = [];
process.on("exit", () => { for (const w of open) w.terminate(); });

function connect(port: number, o: { preview?: boolean; headers?: Record<string, string> } = {}): Promise<Page> {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(`ws://127.0.0.1:${port}/avatar/ws${o.preview ? "?preview=1" : ""}`, { headers: o.headers });
    open.push(ws);
    const messages: string[] = [];
    const waiters = new Set<() => void>();
    let code: number | undefined;
    const closed = new Promise<number>((res) => ws.on("close", (c) => { code = c; for (const w of waiters) w(); res(c); }));
    ws.on("message", (d, binary) => { if (!binary) messages.push(String(d)); for (const w of waiters) w(); });
    ws.on("unexpected-response", (_q, res) => { res.resume(); reject(new Error(`refused with ${res.statusCode}`)); });
    ws.on("error", (e) => { if (!/Unexpected server response/.test(String(e))) reject(e); });
    ws.on("open", () => resolve({
      ws, messages, closed, closeCode: () => code,
      until: (n) => new Promise((res) => { const check = (): void => { if (messages.length >= n || code !== undefined) { waiters.delete(check); res(); } }; waiters.add(check); check(); }),
      barrier: async () => { const p = once(ws, "pong"); ws.ping(); await p; },
    }));
  });
}

/** A page that has read its connect pair. */
async function join(port: number, preview = false): Promise<Page> {
  const p = await connect(port, { preview });
  await p.until(2);
  return p;
}

/** The raw upgrade request of a client that sends what a browser does (a key and version 13). */
const upgrade = (port: number, headers: string[] = [], path = "/avatar/ws"): Promise<Reply> =>
  exchange(port, `GET ${path} HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\n${headers.map((h) => `${h}\r\n`).join("")}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n`);

/** A refusal as both servers must agree on it: the status line, the header lines without the `date` the library adds, and the body. */
const refusal = (r: Reply): unknown => ({ head: r.head.split("\r\n").filter((l) => !/^date:/i.test(l)), body: r.text });

/** The snapshot's text with each page's `since` (the time its socket connected) masked. */
const snapshot = async (port: number): Promise<string> => (await request(port, "/avatar/renderer")).text.replace(/"since":[0-9.e+]+/g, '"since":0');

/** Saves `renderer` values through the config route, which sets the applied view before it answers. */
async function save(port: number, values: Record<string, unknown>): Promise<void> {
  const etag = (JSON.parse((await request(port, "/config/renderer")).text) as { etag: string }).etag;
  const r = await request(port, "/config/renderer", { method: "PUT", headers: bearer, body: JSON.stringify({ etag, values }) });
  assert.equal(r.status, 200, r.text);
}

conformance("the avatar relay", {}, (server, kind) => {
  // @spec DASH-AV-AVR-001, DASH-AV-AVR-005, DASH-AV-AVR-006, DASH-AV-AVR-007, DSRV-RTE-109
  test("a page on either listener gets its view then its status, as the same text on both servers, and a preview sees the same view on the LAN listener", async () => {
    const s = server();
    const out: string[][] = [];
    for (const port of [s.port, s.lanPort]) {
      const p = await join(port);
      out.push(p.messages.slice(0, 2));
      assert.equal(JSON.parse(p.messages[0]!).type, "view");
      assert.equal(JSON.parse(p.messages[1]!).type, "status");
      await p.barrier();
      assert.equal(p.messages.length, 2, "no feed message follows the connect pair");
      p.ws.close();
    }
    const lanPreview = await join(s.lanPort, true);
    out.push(lanPreview.messages.slice(0, 2));
    lanPreview.ws.close();
    sameAsNode(kind, "relay hello", out);
  });

  // @spec DASH-AV-AVR-002, DSRV-WS-003
  test("an upgrade with a cross-site, null or unparsable Origin or a foreign Host is the same raw 403 on both listeners and completes no socket", async () => {
    const s = server();
    const out: unknown[] = [];
    for (const port of [s.port, s.lanPort]) {
      for (const origin of ["http://evil.example", "null", "not a url"]) {
        const r = await upgrade(port, [`Origin: ${origin}`]);
        assert.equal(r.status, 403, `${port} ${origin}`);
        out.push(refusal(r));
      }
      const host = await exchange(port, `GET /avatar/ws HTTP/1.1\r\nHost: rebind.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n`);
      assert.equal(host.status, 403);
      out.push(refusal(host));
    }
    assert.equal(JSON.parse(await snapshot(s.port)).pages.length, 0);
    sameAsNode(kind, "relay refusals", out);
  });

  // @spec DASH-AV-AVR-003, DSRV-WS-003
  test("a fifth page on a listener and a third preview are the same raw 503 with retry-after 5; the listeners count apart and preview=1 on the LAN listener is a page", async () => {
    const s = server();
    const out: unknown[] = [];
    const held: Page[] = [];
    for (const port of [s.port, s.lanPort]) {
      for (let i = 0; i < 4; i++) held.push(await join(port));
      const r = await upgrade(port);
      assert.equal(r.status, 503, `fifth page on ${port}`);
      out.push(refusal(r));
    }
    for (const p of held) p.ws.close();
    await Promise.all(held.map((p) => p.closed));
    const previews = [await join(s.port, true), await join(s.port, true)];
    const third = await upgrade(s.port, [], "/avatar/ws?preview=1");
    assert.equal(third.status, 503);
    out.push(refusal(third));
    const four = [];
    for (let i = 0; i < 4; i++) four.push(await join(s.lanPort, true));
    assert.equal((await upgrade(s.lanPort, [], "/avatar/ws?preview=1")).status, 503, "on the LAN listener the query is ignored");
    const snap = JSON.parse(await snapshot(s.port));
    out.push([snap.previews, snap.pages.length]);
    for (const p of [...previews, ...four]) p.ws.close();
    sameAsNode(kind, "relay caps", out);
  });

  // @spec DASH-AV-AVR-030, DASH-AV-AVR-033
  test("a message over 4096 bytes closes the socket with 1009 and more than 20 messages in a second with 1008, on both servers", async () => {
    const s = server();
    const out: unknown[] = [];
    for (const port of [s.port, s.lanPort]) {
      const ok = await join(port);
      ok.ws.send("x".repeat(4096));
      await ok.barrier();
      assert.equal(ok.closeCode(), undefined, "4096 bytes is within the cap");
      ok.ws.close();
      const big = await join(port);
      big.ws.send("x".repeat(4097));
      out.push(await big.closed);
      const fast = await join(port);
      for (let i = 0; i < 25; i++) fast.ws.send("x");
      out.push(await fast.closed);
    }
    sameAsNode(kind, "relay close codes", out);
  });

  // @spec DSRV-WS-016
  test("a text message that is not UTF-8 closes the socket with 1007 and no reason, on both servers", async () => {
    const s = server();
    const out: unknown[] = [];
    for (const port of [s.port, s.lanPort]) {
      const page = await join(port);
      // A masked text frame (zero key) holding two bytes that no UTF-8 text contains.
      (page.ws as unknown as { _socket: { write(b: Buffer): void } })._socket.write(Buffer.from([0x81, 0x82, 0, 0, 0, 0, 0xff, 0xfe]));
      out.push(await page.closed);
    }
    sameAsNode(kind, "relay invalid UTF-8 close codes", out);
  });

  // @spec DASH-AV-AVR-016, DASH-AV-AVR-018, DASH-AV-AVR-019, DSRV-RTE-108
  test("a loopback page's model report reaches the snapshot as the same text; other messages do not, and the route is ungated, no-store and a 404 on the LAN listener", async () => {
    const s = server();
    const page = await join(s.port);
    const idle = await request(s.port, "/avatar/renderer");
    assert.equal(idle.status, 200);
    assert.equal(idle.header("content-type"), "application/json");
    assert.equal(idle.header("cache-control"), "no-store");
    page.ws.send(JSON.stringify({ type: "model", version: "v1", state: "loading", detail: "d".repeat(300) }));
    page.ws.send("not json");
    page.ws.send(Buffer.from(JSON.stringify({ type: "model", version: "v2", state: "failed", detail: "bin" })), { binary: true });
    page.ws.send(JSON.stringify({ type: "model", version: "v3", state: "bogus", detail: "bad" }));
    await page.barrier();
    const text = await snapshot(s.port);
    assert.equal(JSON.parse(text).pages[0].model.detail.length, 200);
    assert.equal((await request(s.lanPort, "/avatar/renderer")).status, 404);
    assert.equal((await request(s.port, "/avatar/renderer", { method: "HEAD" })).status, 404);
    page.ws.close();
    // The framing of the body (a length or chunks) is the HTTP library's (DSRV-HTTP-006); the headers the route sets are compared.
    sameAsNode(kind, "relay snapshot", [text, idle.head.split("\r\n").slice(0, 3)]);
  });

  // @spec DASH-AV-AVR-021, DASH-AV-AVR-024
  test("a saved renderer section is pushed to every open socket as the same view text, with no restart", async () => {
    const s = server();
    const a = await join(s.port), b = await join(s.lanPort);
    await save(s.port, { zoom: 2.5, offset_y: -0.25, turn: 30 });
    await Promise.all([a.until(3), b.until(3)]);
    sameAsNode(kind, "relay view push", [a.messages[2], b.messages[2]]);
    a.ws.close(); b.ws.close();
    await save(s.port, { zoom: 1, offset_y: 0, turn: 0 });
  });
});
