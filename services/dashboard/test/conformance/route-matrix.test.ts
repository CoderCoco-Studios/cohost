import { test } from "node:test";
import assert from "node:assert/strict";
import { exchange, request } from "./http.js";
import { sameAsNode, conformance } from "./suite.js";
import { TOKEN } from "./daemon.js";

// The route-parity sweep (dashboard-server DSRV-RTE-112): every request the Node server answers specially and the near misses of each, in
// every method, on both listeners, sent without a credential, so a gated route answers its refusal and no request changes anything; then
// again with the control token for the methods that change nothing (a route that is not matched answers the same with or without it).
// The Rust server is held to the Node server on the status, the headers a client acts on, and the body, except the text after `SyntaxError: `
// of a 500, which is the crate's own (DSRV-RTE-012).
const PATHS = [
  "/", "/index.html", "/assets/", "/assets/app.abc123.js", "/assets/nope.js", "/favicon.svg", "/favicon.svg/",
  "/avatar", "/avatar/", "/avatar/renderer", "/avatar/ws", "/avatar/model", "/avatar/model/", "/avatar/models", "/avatar/models/", "/avatar/models/x.vrm",
  "/avatar/expressions", "/cohost", "/cohost/", "/cohost/x", "/cohost/assets/app.abc123.js",
  "/unlock", "/unlock/link", "/unlock/forget", "/unlock/x",
  "/audio", "/audio/", "/audio/x.wav", "/viewers", "/viewers/", "/viewers/x", "/viewers/regular", "/viewers/x/y",
  "/tools/answer", "/tools/answer/", "/inject", "/inject/text", "/inject/image", "/inject/audio", "/inject/event", "/inject/x",
  "/mouth/routing", "/mouth/routing/", "/secrets", "/secrets/", "/secrets/tools.servers.x.token", "/options/voices", "/options/models", "/options/x",
  "/egress", "/egress/", "/recovery", "/recovery/", "/recovery/key-confirmed", "/recovery/key-confirmed/", "/recovery/set", "/recovery/x/y",
  "/config", "/config/", "/config/schema", "/config/llm", "/config/nope", "/config/llm/x",
  "/services", "/services/", "/services/manifest", "/services/control", "/services/x/start", "/services/x/stop", "/services/x/restart", "/services/x/bad", "/services/x",
  "/stack", "/stack/", "/stack/log", "/stack/launch", "/stack/rebuild", "/stack/stop", "/stack/restart", "/stack/consolidate", "/stack/x",
  "/personality", "/personality/", "/control", "/control/", "/sink", "/sink/", "/health", "/health/", "/health/x", "/ws", "/nope", "/x/../health", "/audio/../health",
];
const METHODS = ["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"];
const HEADERS = ["content-type", "cache-control", "www-authenticate", "location", "content-security-policy", "x-content-type-options", "retry-after", "content-disposition", "allow", "set-cookie"];

conformance("the route matrix", {}, (server, kind) => {
  // @spec DSRV-RTE-112
  for (const listener of ["full", "lan"] as const) {
    test(`every method on every route's path answers the same on the ${listener} listener`, async () => {
      const s = server();
      const port = listener === "full" ? s.port : s.lanPort;
      const hosts = listener === "full" ? undefined : ["127.0.0.1"];
      const different: string[] = [];
      for (const auth of [false, true]) {
        for (const path of PATHS) {
          for (const method of METHODS) {
            if (auth && (method === "POST" || method === "PUT")) continue; // with the token these would act
            const headers = auth ? { authorization: `Bearer ${TOKEN}` } : undefined;
            const r = await request(port, path, { method, ...(hosts ? { hosts } : {}), ...(headers ? { headers } : {}) });
            const text = method === "HEAD" ? "" : r.status === 500 && r.text.startsWith("SyntaxError: ") ? "SyntaxError: ..." : r.text;
            const seen = [r.status, ...HEADERS.map((h) => r.all(h)), text];
            const key = `${listener} ${auth ? "token" : "none"} ${method} ${path}`;
            try { sameAsNode(kind, key, seen); } catch (e) { different.push(`${key}: ${(e as Error).message.split("\n").slice(0, 12).join(" | ")}`); }
          }
        }
      }
      assert.deepEqual(different, []);
    });
  }

  // @spec DSRV-RTE-112
  for (const listener of ["full", "lan"] as const) {
    test(`an upgrade request for any path but the two sockets' is answered the same on the ${listener} listener`, async () => {
      const s = server();
      const port = listener === "full" ? s.port : s.lanPort;
      const host = listener === "full" ? `127.0.0.1:${port}` : "127.0.0.1";
      const different: string[] = [];
      for (const path of PATHS.filter((p) => p !== "/ws" && p !== "/avatar/ws")) {
        const r = await exchange(port, `GET ${path} HTTP/1.1\r\nHost: ${host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n`);
        const key = `upgrade ${listener} ${path}`;
        try { sameAsNode(kind, key, [r.status, r.all("content-length"), r.text]); } catch (e) { different.push(`${key}: ${(e as Error).message.split("\n").slice(0, 12).join(" | ")}`); }
      }
      assert.deepEqual(different, []);
    });
  }
});

// Config recovery mode's handler (DASH-HOST-RCV-003, DASH-HOST-RCV-010): the same paths and methods over a store that needs mending, on the one
// listener it has. Unauthenticated, and with the token for GET, HEAD, DELETE, PATCH and OPTIONS, which write nothing.
conformance("the route matrix in config recovery mode", { recovery: "invalid-settings" }, (server, kind) => {
  // @spec DSRV-RTE-112
  test("every method on every route's path answers the same in recovery mode", async () => {
    const s = server();
    const different: string[] = [];
    for (const auth of [false, true]) {
      for (const path of PATHS) {
        for (const method of METHODS) {
          if (auth && (method === "POST" || method === "PUT")) continue;
          const headers = auth ? { authorization: `Bearer ${TOKEN}` } : undefined;
          const r = await request(s.port, path, { method, ...(headers ? { headers } : {}) });
          const text = method === "HEAD" ? "" : r.status === 500 && r.text.startsWith("SyntaxError: ") ? "SyntaxError: ..." : r.text;
          const key = `recovery ${auth ? "token" : "none"} ${method} ${path}`;
          try { sameAsNode(kind, key, [r.status, ...HEADERS.map((h) => r.all(h)), text]); } catch (e) { different.push(`${key}: ${(e as Error).message.split("\n").slice(0, 12).join(" | ")}`); }
        }
      }
    }
    assert.deepEqual(different, []);
  });
});
