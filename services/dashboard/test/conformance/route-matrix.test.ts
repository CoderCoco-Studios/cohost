import { test } from "node:test";
import assert from "node:assert/strict";
import { exchange, request } from "./http.js";
import { sameAsRecorded, recordedAnswer, blessing, conformance, referenceOf } from "./suite.js";
import { TOKEN } from "./daemon.js";

// The route sweep (dashboard-server DSRV-PAR-001): every request the server answers specially and the near misses of each, in every method,
// on both listeners, sent without a credential, so a gated route answers its refusal and no request changes anything; then again with the
// control token for the methods that change nothing (a route that is not matched answers the same with or without it). The server is held to
// the recorded answers on the status, the headers a client acts on and the body, except the text after `SyntaxError: ` of a 500, which is the
// crate's own (DSRV-RTE-012). `etag` is compared with its modification time masked (the server serves its own copy of the built files, so the
// time differs and the size does not), `connection` by value, and `content-length` where the recorded answer has one: the HTTP library frames
// an answer written after `writeHead` as chunked and sends no length on a HEAD where the recorded answer sent none (DSRV-HTTP-006), and the
// length the server sends must be the length of the body it sent. A HEAD answer carries no body.
// Not here: `POST` and `PUT` with the control token (they would change what the server holds), and the accepted answers of `POST /stack/<action>`,
// `POST /services/<id>/<action>` (200 and the 409 busy) and `GET /stack/log` with a log, which need a Docker that answers as a running daemon;
// the suite's fake `docker` answers as a stopped one. The crate's own tests cover them (design doc, test plan). `GET /latency` itself is in
// `reads.test.ts`: its answer over the suite's unreachable Redis carries the operating system's words for a refused connection.
const PATHS = [
  "/", "/index.html", "/assets/", "/assets/app.abc123.js", "/assets/nope.js", "/favicon.svg", "/favicon.svg/",
  "/avatar", "/avatar/", "/avatar/renderer", "/avatar/ws", "/avatar/model", "/avatar/model/", "/avatar/models", "/avatar/models/", "/avatar/models/x.vrm",
  "/avatar/expressions", "/cohost", "/cohost/", "/cohost/x", "/cohost/assets/app.abc123.js",
  "/unlock", "/unlock/link", "/unlock/forget", "/unlock/x",
  "/audio", "/audio/", "/audio/x.wav", "/viewers", "/viewers/", "/viewers/x", "/viewers/regular", "/viewers/x/y",
  "/tools/answer", "/tools/answer/", "/inject", "/inject/text", "/inject/image", "/inject/audio", "/inject/event", "/inject/x",
  "/mouth/routing", "/mouth/routing/", "/secrets", "/secrets/", "/secrets/tools.servers.x.token", "/options/voices", "/options/models", "/options/x",
  "/egress", "/egress/", "/latency/", "/latency?count=abc", "/recovery", "/recovery/", "/recovery/key-confirmed", "/recovery/key-confirmed/", "/recovery/set", "/recovery/x/y",
  "/config", "/config/", "/config/schema", "/config/llm", "/config/nope", "/config/llm/x",
  "/services", "/services/", "/services/manifest", "/services/control", "/services/x/start", "/services/x/stop", "/services/x/restart", "/services/x/bad", "/services/x",
  "/stack", "/stack/", "/stack/log", "/stack/launch", "/stack/rebuild", "/stack/stop", "/stack/restart", "/stack/consolidate", "/stack/reembed", "/stack/reflect", "/stack/x",
  "/helpers", "/helpers/", "/helpers/desktop-audio", "/helpers/desktop-audio/start", "/helpers/desktop-audio/stop", "/helpers/desktop-audio/bad", "/helpers/x/start", "/helpers/x/stop",
  "/personality", "/personality/", "/control", "/control/", "/sink", "/sink/", "/health", "/health/", "/health/x", "/ws", "/nope", "/x/../health", "/audio/../health",
  // A query string, which no route reads (a write's `dryRun` is read by its own route), a `%2F` and a `%2e` that no server decodes into a route,
  // a `//` prefix, and capitals.
  "/?sink=1", "/unlock?n=x", "/health?x=1", "/config/voice?dryRun=1", "/personality?dryRun=1", "/stack/launch?dryRun=1", "/services/x/start?dryRun=1",
  "/avatar%2Fws", "/stack%2Flog", "/health%2F", "/%2e/health", "/%2e%2e/health", "/assets/%2e%2e/health", "/assets%2Fapp.abc123.js", "/%68ealth",
  "//", "//health", "//evil.com/health", "//stack",
  "/HEALTH", "/Health", "/Stack", "/STACK/LOG", "/CONFIG", "/Avatar/ws", "/WS",
];
/** `W/"<size>-<mtime>"` with the time masked: the size is the content's, the time is the copy's. */
const maskEtag = (values: string[]): string[] => values.map((v) => v.replace(/^(W\/)?"([0-9a-f]+)-[0-9a-f]+"$/, '$1"$2-*"'));
/** The page's policy (DASH-SRV-HTTP-025) with the run's own port and the built page's script hashes masked, so a rebuilt UI or another port records the same answer. */
const maskPolicy = (values: string[]): string[] => values.map((v) => v.replace(/ws:\/\/127\.0\.0\.1:\d+/g, "ws://127.0.0.1:*").replace(/'sha256-[A-Za-z0-9+/=]+'/g, "'sha256-*'"));
/** What a GET sent as `content-length` and what was recorded for it, by listener, credentials and path: a HEAD's length is that of the GET's body. */
const getLengths = new Map<string, { sent: string; shown: string }>();
/**
 * The length the recorded answer had, when it had one (recorded as `null` when it had none); the server must send the same for it. The length
 * of a body that is a source's text (the built page) is recorded as that source's token, as the body is: the bytes change with a build, the
 * length with them. A HEAD's length is recorded as its GET's when the two agree.
 */
function lengthOk(key: string, r: { all(n: string): string[]; body: Buffer; text: string }, method: string, getKey: string): void {
  const sent = r.all("content-length");
  if (method !== "HEAD" && sent.length > 0) assert.equal(sent[0], String(r.body.length), `${key}: the length sent is the length of the body`);
  let shown: string | null = sent[0] ?? null;
  if (sent[0] !== undefined) {
    const own = method === "HEAD" ? undefined : referenceOf(r.text);
    if (own !== undefined) shown = `length of ${own}`;
    if (method === "GET") getLengths.set(getKey, { sent: sent[0], shown: shown ?? sent[0] });
    const get = method === "HEAD" ? getLengths.get(getKey) : undefined;
    if (get !== undefined && get.sent === sent[0]) shown = get.shown;
  }
  const recorded = `length ${key}`;
  if (blessing()) { sameAsRecorded(recorded, shown); return; }
  const was = recordedAnswer(recorded);
  if (was !== null) assert.deepEqual(shown, was, `${key}: the server sends the length the recorded answer has`);
}
const METHODS = ["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"];
const HEADERS = ["content-type", "cache-control", "www-authenticate", "location", "content-security-policy", "x-content-type-options", "retry-after", "content-disposition", "allow", "set-cookie", "etag", "connection"];

conformance("the route matrix", {}, (server) => {
  // @spec DSRV-PAR-001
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
            // `GET /helpers` names where the helper's program would be, under the run's own checkout root.
            const text = method === "HEAD" ? "" : r.status === 500 && r.text.startsWith("SyntaxError: ") ? "SyntaxError: ..." : r.text.split(s.root).join("<workspace root>");
            if (method === "HEAD") assert.equal(r.body.length, 0, `${listener} HEAD ${path}: a HEAD answer carries no body`);
            const key = `${listener} ${auth ? "token" : "none"} ${method} ${path}`;
            lengthOk(key, r, method, `${listener} ${auth} ${path}`);
            const seen = [r.status, ...HEADERS.map((h) => (h === "etag" ? maskEtag(r.all(h)) : h === "content-security-policy" ? maskPolicy(r.all(h)) : r.all(h))), text];
            try { sameAsRecorded(key, seen); } catch (e) { different.push(`${key}: ${(e as Error).message.split("\n").slice(0, 40).join(" | ")}`); }
          }
        }
      }
      assert.deepEqual(different, []);
    });
  }

  // @spec DSRV-PAR-001, DSRV-WS-003
  for (const listener of ["full", "lan"] as const) {
    test(`an upgrade request for any path but the two sockets' is answered the same on the ${listener} listener`, async () => {
      const s = server();
      const port = listener === "full" ? s.port : s.lanPort;
      const host = listener === "full" ? `127.0.0.1:${port}` : "127.0.0.1";
      const different: string[] = [];
      for (const path of PATHS.filter((p) => p !== "/ws" && p !== "/avatar/ws")) {
        const r = await exchange(port, `GET ${path} HTTP/1.1\r\nHost: ${host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n`);
        const key = `upgrade ${listener} ${path}`;
        try { sameAsRecorded(key, [r.status, r.all("content-length"), r.text]); } catch (e) { different.push(`${key}: ${(e as Error).message.split("\n").slice(0, 40).join(" | ")}`); }
      }
      assert.deepEqual(different, []);
    });
  }
});

// Config recovery mode's handler (DASH-HOST-RCV-003, DASH-HOST-RCV-010): the same paths and methods over a store that needs mending, on the one
// listener it has. Unauthenticated, and with the token for GET, HEAD, DELETE, PATCH and OPTIONS, which write nothing.
conformance("the route matrix in config recovery mode", { recovery: "invalid-settings" }, (server) => {
  // @spec DSRV-PAR-001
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
          if (method === "HEAD") assert.equal(r.body.length, 0, `recovery HEAD ${path}: a HEAD answer carries no body`);
          const key = `recovery ${auth ? "token" : "none"} ${method} ${path}`;
          lengthOk(key, r, method, `recovery ${auth} ${path}`);
          try { sameAsRecorded(key, [r.status, ...HEADERS.map((h) => (h === "etag" ? maskEtag(r.all(h)) : h === "content-security-policy" ? maskPolicy(r.all(h)) : r.all(h))), text]); } catch (e) { different.push(`${key}: ${(e as Error).message.split("\n").slice(0, 40).join(" | ")}`); }
        }
      }
    }
    assert.deepEqual(different, []);
  });
});
