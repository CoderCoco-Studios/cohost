import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN } from "./daemon.js";
import { request, type Reply } from "./http.js";
import { conformance, sameAsNode } from "./suite.js";

/**
 * The stack action routes and the lifecycle routes, over the daemon's fake `docker` (a script that prints "Cannot connect to the Docker
 * daemon" and exits 1: nothing in it does any work), compared on both servers. Every case here is one that runs no program on either
 * server: the gate, the route matching, the lifecycle checks that come before the controller's, the controller's own refusals (an
 * unknown service, an infrastructure service without `--advanced`, which return before any command is built), and a stack action's 503
 * while Docker is unavailable. The lifecycle verbs that would run a command, and the actions the 503 and 409 checks let through, are
 * covered by the Rust tests over scripted executors.
 */
const DAEMON_STOPPED = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?";
const bearer = { authorization: `Bearer ${TOKEN}` };
const STACK = ["launch", "rebuild", "stop", "restart", "consolidate"];
const LIFE = ["start", "stop", "restart"];

/** What the two servers must agree on: the status, the headers that state the content and the challenge, and the text. */
const shape = (r: Reply): unknown => {
  const keep: Record<string, string> = {};
  for (const [k, v] of r.headers) if (["content-type", "cache-control", "www-authenticate"].includes(k)) keep[k] = v.join(", ");
  return { status: r.status, headers: keep, text: r.text };
};

const post = (port: number, path: string, o: { body?: string; token?: boolean } = {}): Promise<Reply> =>
  request(port, path, { method: "POST", ...(o.body !== undefined ? { body: o.body } : {}), headers: o.token === false ? {} : bearer });

conformance("stack and lifecycle POSTs against the daemon's fake docker", {}, (server, kind) => {
  // @spec DASH-HOST-STACK-002, DASH-SRV-CTRL-001, DASH-SRV-CTRL-004, DASH-SRV-SVC-001
  test("every stack and lifecycle POST without the token is the plain 401 with its challenge, and a token in the query does not count", async () => {
    for (const k of STACK) {
      const r = await post(server().port, `/stack/${k}`, { token: false });
      assert.equal(r.status, 401, k);
      assert.equal(r.header("www-authenticate"), "Bearer");
      sameAsNode(kind, `401 stack ${k}`, shape(r));
    }
    for (const a of LIFE) sameAsNode(kind, `401 life ${a}`, shape(await post(server().port, `/services/cortex/${a}`, { token: false })));
    const q = await post(server().port, `/stack/launch?token=${TOKEN}`, { token: false });
    assert.equal(q.status, 401);
    sameAsNode(kind, "401 query token", shape(q));
  });

  // @spec DASH-HOST-STACK-002, DASH-SRV-CTRL-001
  test("an unknown stack action and a GET of a stack action fall through to the 404", async () => {
    sameAsNode(kind, "404 explode", shape(await post(server().port, "/stack/explode")));
    sameAsNode(kind, "404 GET launch", shape(await request(server().port, "/stack/launch")));
    sameAsNode(kind, "404 trailing slash", shape(await post(server().port, "/stack/launch/")));
    sameAsNode(kind, "404 pause", shape(await post(server().port, "/services/cortex/pause")));
  });

  // @spec DASH-SRV-SVC-002, DASH-SRV-SVC-003, DASH-SRV-HTTP-013, DASH-SRV-HTTP-011
  test("a lifecycle POST that the id, the body or the controller's guard refuses answers the same and runs no command", async () => {
    const port = server().port;
    const unknown = await post(port, "/services/nope/start");
    assert.equal(unknown.status, 404);
    assert.equal(unknown.text, '{"ok":false,"detail":"unknown service"}');
    sameAsNode(kind, "life unknown", shape(unknown));
    for (const id of ["%E0%A4%A", "%", "cortex%zz", "dashboard"]) sameAsNode(kind, `life id ${id}`, shape(await post(port, `/services/${id}/stop`)));
    const infra = await post(port, "/services/redis/stop");
    assert.equal(infra.status, 403);
    sameAsNode(kind, "life infra", shape(infra));
    for (const body of ["{nope", '{"mode":"sideways"}', '{"isolated":"yes"}', "[1]"]) {
      const r = await post(port, "/services/cortex/start", { body });
      assert.equal(r.status, 400, body);
      sameAsNode(kind, `life body ${body}`, shape(r));
    }
    const big = await post(port, "/services/cortex/stop", { body: JSON.stringify({ mode: "resume", pad: "x".repeat(64 * 1024) }) });
    assert.equal(big.status, 413);
    assert.equal(big.text, "body too large");
  });

  // @spec DASH-HOST-STACK-004, DASH-HOST-STACK-002
  test("while Docker is unavailable a stack POST is the 503 with the probe's detail, whatever the action, and runs nothing", async () => {
    const port = server().port;
    const deadline = Date.now() + 30_000;
    let r = await post(port, "/stack/launch");
    while (!r.text.includes(DAEMON_STOPPED)) {
      if (Date.now() > deadline) assert.fail(`the server never reported the probe: ${r.text}`);
      await new Promise((done) => setTimeout(done, 50));
      r = await post(port, "/stack/launch");
    }
    assert.equal(r.status, 503);
    assert.equal(r.text, JSON.stringify({ ok: false, detail: DAEMON_STOPPED }));
    sameAsNode(kind, "503 launch", shape(r));
    for (const k of STACK.slice(1)) sameAsNode(kind, `503 ${k}`, shape(await post(port, `/stack/${k}`)));
  });

  // @spec DASH-HOST-STACK-021, DASH-HOST-STACK-022, DSRV-STK-024
  test("GET /stack/log with no build is the gated 404 `no build log` on both servers, and the LAN listener answers it 404", async () => {
    const port = server().port;
    const bare = await request(port, "/stack/log");
    assert.equal(bare.status, 401);
    assert.equal(bare.header("www-authenticate"), "Bearer");
    sameAsNode(kind, "401 stack log", shape(bare));
    const none = await request(port, "/stack/log", { headers: bearer });
    assert.equal(none.status, 404);
    assert.equal(none.text, '{"ok":false,"detail":"no build log"}');
    assert.equal(none.header("cache-control"), "no-store");
    sameAsNode(kind, "404 stack log", shape(none));
    sameAsNode(kind, "lan stack log", shape(await request(server().lanPort, "/stack/log", { headers: bearer })));
  });
});
