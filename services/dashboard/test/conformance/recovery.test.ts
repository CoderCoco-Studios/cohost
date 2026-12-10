import { test } from "node:test";
import assert from "node:assert/strict";
import { connect } from "node:net";
import { request } from "./http.js";
import { sameAsNode, conformance } from "./suite.js";
import { TOKEN } from "./daemon.js";

const bearer = { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };

const accepts = (port: number): Promise<boolean> => new Promise((resolve) => {
  const c = connect(port, "127.0.0.1");
  c.once("connect", () => { c.destroy(); resolve(true); });
  c.once("error", () => resolve(false));
});

// Both servers start over a store whose `llm` section is invalid, in a temporary directory of their own (the daemon's `recovery` option):
// recovery mode listens on the stored port and nothing else does. The last case mends the store and finds normal mode on both.
conformance("config recovery mode", { recovery: "invalid-settings" }, (server, kind) => {
  // @spec DASH-HOST-RCV-001, DASH-HOST-RCV-004, DSRV-START-004, DSRV-START-007, DSRV-START-008
  test("GET /recovery names the cause and the problems, the unlock line is on standard output and the log's line is the recovery one", async () => {
    const s = server();
    const r = await request(s.port, "/recovery");
    assert.equal(r.status, 200);
    const body = JSON.parse(r.text) as { active: boolean; cause: string; problems: { path: string; message: string }[]; etag: string };
    assert.equal(body.active, true);
    assert.equal(body.cause, "invalid-settings");
    sameAsNode(kind, "recovery state", { cause: body.cause, problems: body.problems.map((p) => [p.path, p.message]), type: r.header("content-type"), cache: r.header("cache-control") });
    assert.match(s.unlockLine, /^Unlock this browser: http:\/\/127\.0\.0\.1:\d+\//);
    assert.ok(s.stdout.some((l) => l.includes(`config recovery mode: invalid settings, ${body.problems.length} problems; fix them at http://127.0.0.1:${s.port}`)), s.stdout.join("\n"));
  });

  // @spec DASH-HOST-RCV-003, DSRV-RCV-003
  test("every route that recovery mode does not serve is a 503 on the full surface, and there is no LAN listener", async () => {
    const s = server();
    const seen: unknown[] = [];
    for (const [method, path] of [["GET", "/nope"], ["GET", "/services"], ["POST", "/control"], ["GET", "/config/voice"], ["PUT", "/config/voice"]] as const) {
      const r = await request(s.port, path, { method });
      assert.equal(r.status, 503, `${method} ${path}`);
      seen.push([method, path, r.status, r.text, r.header("content-type")]);
    }
    sameAsNode(kind, "recovery fall-through", seen);
    assert.equal(await accepts(s.lanPort), false, "the LAN listener is not up");
  });

  // @spec DASH-HOST-RCV-005, DASH-HOST-RCV-006
  test("a recovery write is refused without the control token, and refused writes change nothing", async () => {
    const s = server();
    const before = await request(s.port, "/recovery");
    const seen: unknown[] = [];
    const refused: Record<string, string>[] = [{ "content-type": "application/json" }, { authorization: "Bearer nope", "content-type": "application/json" }];
    for (const headers of refused) {
      const r = await request(s.port, "/recovery/reset", { method: "POST", headers, body: JSON.stringify({ etag: "1", path: "llm.temperature" }) });
      assert.equal(r.status, 401);
      seen.push([r.status, r.text, r.header("content-type")]);
    }
    sameAsNode(kind, "recovery gate", seen);
    assert.equal((await request(s.port, "/recovery")).text, before.text);
  });

  // @spec DSRV-START-009, DASH-HOST-RCV-011, DSRV-RTE-113
  test("a mending write leaves recovery mode: normal mode listens on both ports and answers the routes recovery mode refused", async () => {
    const s = server();
    for (const path of ["llm.retired_key", "llm.temperature"]) {
      const state = JSON.parse((await request(s.port, "/recovery")).text) as { etag: string };
      const r = await request(s.port, "/recovery/reset", { method: "POST", headers: bearer, body: JSON.stringify({ etag: state.etag, path }) });
      assert.equal(r.status, 200, r.text);
    }
    const end = Date.now() + 30_000;
    for (;;) {
      const r = await request(s.port, "/recovery").catch(() => undefined);
      if (r !== undefined && r.status === 200 && (JSON.parse(r.text) as { active: boolean }).active === false && (await accepts(s.lanPort))) break;
      assert.ok(Date.now() < end, `normal mode did not come up within 30 s: ${JSON.stringify(r?.status)} stdout ${s.stdout.slice(-12).join("\n")} stderr ${s.stderr.join("").slice(-1500)}`);
      await new Promise((r2) => setTimeout(r2, 50));
    }
    assert.equal((await request(s.port, "/services")).status, 200, "a route recovery mode refused");
    assert.equal((await request(s.port, "/health")).text, "ok");
    assert.ok(s.stdout.filter((l) => l.startsWith("Unlock this browser: ")).length >= 1);
  });
});
