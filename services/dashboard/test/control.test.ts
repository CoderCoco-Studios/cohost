import { test, after } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { FakeBus, recordingLog } from "@cohost/testing";
import type { Runtime } from "@cohost/control";
import { createDashboardHandler } from "../src/routes.js";
import { setupControl, type ControlFlags } from "../src/control.js";
import { StackService } from "../src/stack.js";
import { TEST_GATE, TOKEN } from "./control-fixture.js";
import { testStore } from "./store-fixture.js";

/** The start flags of a run without any (DASH-SRV-CTRL-012): the gate is the store's, so nothing carries the token (DASH-SRV-CTRL-011). */
const ON: ControlFlags = {};

class CtlBus extends FakeBus {
  resets: string[] = [];
  async resetGroup(g: string) { this.resets.push(g); }
}

function fakeRuntime() {
  const calls: string[] = [];
  const rt: Runtime = {
    name: "compose",
    async start(id) { calls.push(`start ${id}`); return { ok: true }; },
    async stop(id) { calls.push(`stop ${id}`); return { ok: true }; },
    async restart(id) { calls.push(`restart ${id}`); return { ok: true }; },
  };
  return { rt, calls };
}

async function boot(flags: ControlFlags, docsDir?: string, extra: Partial<Parameters<typeof createDashboardHandler>[0]> = {}) {
  const bus = new CtlBus();
  const rec = recordingLog();
  const { rt, calls } = fakeRuntime();
  const setup = setupControl(flags, bus, rec.log, TEST_GATE, rt);
  const st = await testStore({ token: false });
  after(() => st.close());
  assert.equal(st.store.write({ personality: "p" }).ok, true);
  const server = http.createServer(createDashboardHandler({
    bus, log: rec.log, cohostName: "Coco", voiceUrl: "http://127.0.0.1:1",
    store: st.store, root: st.root,
    services: () => [], control: setup.control, ...(docsDir ? { docsDir } : {}), stack: new StackService({ log: rec.log, bus: () => "connected" }), ...extra,
  }));
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  after(() => server.close());
  const base = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
  const send = (path: string, init: { method?: string; body?: unknown; token?: string } = {}) =>
    fetch(`${base}${path}`, {
      method: init.method ?? "POST",
      body: init.body === undefined ? undefined : typeof init.body === "string" ? init.body : JSON.stringify(init.body),
      headers: init.token ? { authorization: `Bearer ${init.token}` } : {},
    });
  return { bus, calls, setup, send, rec, get personality() { return st.store.personality(); } };
}

// @spec DASH-SRV-CTRL-001
test("the service and stack routes are served on every run behind the gate, whatever the flags", async () => {
  for (const flags of [ON, { advanced: true }, { host: "127.0.0.1" }]) {
    const t = await boot(flags);
    assert.ok(t.setup.control, "a controller on every run");
    assert.equal(t.setup.bind, "127.0.0.1");
    assert.equal((await t.send("/services/cortex/stop")).status, 401, "behind the gate, not a 404");
    for (const k of ["launch", "stop", "restart", "consolidate", "rebuild"]) assert.equal((await t.send(`/stack/${k}`)).status, 401, k);
    assert.equal((await t.send("/services/cortex/stop", { token: TOKEN })).status, 200);
    assert.deepEqual(t.calls, ["stop cortex"]);
  }
});

// @spec DASH-SRV-CTRL-011
test("setupControl reads no control token: the control dependency carries the gate it is given", () => {
  const setup = setupControl(ON, new CtlBus(), recordingLog().log, TEST_GATE);
  assert.equal(setup.control.gate, TEST_GATE);
});

// @spec DASH-SRV-CTRL-003
test("bind: the --host address, else loopback; a non-loopback address warns that the tokens travel in cleartext", () => {
  const a = recordingLog();
  assert.equal(setupControl(ON, new CtlBus(), a.log, TEST_GATE).bind, "127.0.0.1");
  assert.deepEqual(a.msgs("warn"), []);
  const b = recordingLog();
  assert.equal(setupControl({ host: "0.0.0.0" }, new CtlBus(), b.log, TEST_GATE).bind, "0.0.0.0");
  assert.equal(b.msgs("warn").length, 1);
  assert.match(String(b.msgs("warn")[0]), /cleartext/);
  const c = recordingLog();
  assert.equal(setupControl({ host: "127.0.0.1" }, new CtlBus(), c.log, TEST_GATE).bind, "127.0.0.1");
  assert.deepEqual(c.msgs("warn"), []);
  const d = recordingLog();
  assert.equal(setupControl({ host: "192.168.1.5" }, new CtlBus(), d.log, TEST_GATE).bind, "192.168.1.5");
  assert.equal(d.msgs("warn").length, 1);
  assert.equal(setupControl({ host: "::1" }, new CtlBus(), recordingLog().log, TEST_GATE).bind, "::1");
});

// @spec DASH-SRV-CTRL-003, DASH-SRV-CTRL-008, CFG-ENV-008
test("control.ts reads no environment variable for the address or advanced control", () => {
  const src = readFileSync(fileURLToPath(new URL("../src/control.ts", import.meta.url)), "utf8");
  assert.doesNotMatch(src, /process\.env|\benv\b|DASHBOARD_HOST|CONTROL_ADVANCED/);
});

// @spec DASH-SRV-CTRL-008
test("--advanced warns at startup that redis and postgres can be stopped and builds the controller with advanced; without it, nothing", () => {
  const warned = (flags: ControlFlags) => {
    const r = recordingLog();
    const setup = setupControl(flags, new CtlBus(), r.log, TEST_GATE, fakeRuntime().rt);
    return { advanced: setup.control.advanced, warns: r.msgs("warn").filter((m) => /redis/.test(String(m)) && /postgres/.test(String(m)) && /stopped/.test(String(m))) };
  };
  assert.deepEqual(warned({ advanced: true }).warns.length, 1);
  assert.equal(warned({ advanced: true }).advanced, true);
  assert.deepEqual(warned(ON), { advanced: false, warns: [] });
  assert.deepEqual(warned({ advanced: false }), { advanced: false, warns: [] });
});

// @spec DASH-SRV-CTRL-003
test("a non-loopback full-surface address starts", () => {
  assert.doesNotThrow(() => setupControl({ host: "0.0.0.0" }, new CtlBus(), recordingLog().log, TEST_GATE));
  assert.doesNotThrow(() => setupControl({ host: "192.168.1.5", advanced: true }, new CtlBus(), recordingLog().log, TEST_GATE));
});

// @spec DASH-HOST-006
test("the control token is accepted only from the Authorization header and never reaches the log", async () => {
  const t = await boot(ON);
  assert.equal((await t.send(`/control?token=${TOKEN}`, { body: { cmd: "mute" } })).status, 401);
  assert.equal((await t.send("/control", { body: { cmd: "mute", token: TOKEN } })).status, 401);
  assert.equal((await t.send("/control", { body: "{not json", token: TOKEN })).status, 500); // logged error path, with the header present
  assert.equal(JSON.stringify(t.rec.lines).includes("s3cret"), false);
  assert.equal(JSON.stringify(t.rec.lines).toLowerCase().includes("authorization"), false);
});

// @spec DASH-SRV-CTRL-004
test("every mutating route needs the bearer token (401 otherwise, nothing happens)", async () => {
  const t = await boot(ON);
  const before = t.bus.published.length;
  for (const token of [undefined, "wrong"]) {
    assert.equal((await t.send("/control", { body: { cmd: "mute" }, token })).status, 401);
    assert.equal((await t.send("/personality", { method: "PUT", body: "evil", token })).status, 401);
    assert.equal((await t.send("/services/voice/stop", { token })).status, 401);
  }
  assert.equal(t.bus.published.length, before);
  assert.equal(t.personality, "p");
  assert.deepEqual(t.calls, []);
});

// @spec DASH-SRV-CTRL-004, DASH-SRV-HTTP-008
test("with the token: POST /control (incl. targeted pause) and PUT /personality succeed", async () => {
  const t = await boot(ON);
  assert.equal((await t.send("/control", { body: { cmd: "pause", target: "affect" }, token: TOKEN })).status, 204);
  assert.deepEqual(t.bus.of("control").map((c) => [c.cmd, c.target]), [["pause", "affect"]]);
  assert.equal((await t.send("/personality", { method: "PUT", body: "new", token: TOKEN })).status, 204);
  assert.equal(t.personality, "new");
});

// @spec DASH-SRV-CTRL-005, DASH-SRV-CTRL-007
test("GET /services/control answers {runtime, advanced, unlocked} without needing a token", async () => {
  const t = await boot(ON);
  assert.deepEqual(await (await t.send("/services/control", { method: "GET" })).json(), { runtime: "compose", advanced: false, unlocked: false });
  const adv = await boot({ advanced: true });
  assert.deepEqual(await (await adv.send("/services/control", { method: "GET" })).json(), { runtime: "compose", advanced: true, unlocked: false });
});

// @spec DASH-SRV-CTRL-005, DASH-SRV-DOCS-001
test("control mode leaves docs requests unauthenticated, built or not", async () => {
  const dir = mkdtempSync(join(tmpdir(), "ctl-docs-"));
  const t = await boot(ON, dir);
  assert.equal((await t.send("/cohost/", { method: "GET" })).status, 503);
  writeFileSync(join(dir, "index.html"), "<h1>docs</h1>");
  for (const m of ["GET", "HEAD"]) assert.equal((await t.send("/cohost/", { method: m })).status, 200, m);
  assert.equal(await (await t.send("/cohost/", { method: "GET" })).text(), "<h1>docs</h1>");
  assert.equal((await t.send("/cohost/missing", { method: "GET" })).status, 404);
});

// @spec DASH-SRV-CTRL-005
test("control mode leaves the UI files and the pick-list routes unauthenticated, and still gates the secret write", async () => {
  const ui = mkdtempSync(join(tmpdir(), "ctl-ui-"));
  mkdirSync(join(ui, "assets"));
  writeFileSync(join(ui, "index.html"), "<title>ui</title>");
  writeFileSync(join(ui, "assets", "app.js"), "export {};");
  writeFileSync(join(ui, "favicon.svg"), "<svg/>");
  const backing = http.createServer((req, res) => { res.writeHead(200, { "content-type": "application/json" }); res.end(JSON.stringify(req.url?.includes("tags") ? { models: [{ name: "m1" }] } : { voices: ["v1"] })); });
  await new Promise<void>((r) => backing.listen(0, "127.0.0.1", r));
  after(() => backing.close());
  const origin = `http://127.0.0.1:${(backing.address() as { port: number }).port}`;
  const t = await boot(ON, undefined, { uiDir: ui, options: { urls: { tts: () => origin, ollama: () => origin } } });
  for (const path of ["/", "/assets/app.js", "/favicon.svg"]) assert.equal((await t.send(path, { method: "GET" })).status, 200, path);
  assert.equal((await t.send("/assets/app.js", { method: "HEAD" })).status, 200);
  for (const path of ["/options/voices", "/options/models"]) assert.equal((await t.send(path, { method: "GET" })).status, 200, path);
  const body = { value: "x" };
  assert.equal((await t.send("/secrets/discord.token", { method: "PUT", body })).status, 401);
  assert.equal(t.calls.length, 0);
});

// @spec DASH-SRV-CTRL-007
test("setupControl without an injected runtime always selects the compose runtime", () => {
  const setup = setupControl(ON, new CtlBus(), recordingLog().log, TEST_GATE);
  assert.equal(setup.control.runtime, "compose");
});

// @spec DASH-SRV-SVC-001
test("restart cortex: 200 {ok:true}, stop->reset->start, audited as dashboard", async () => {
  const t = await boot(ON);
  const r = await t.send("/services/cortex/restart", { token: TOKEN });
  assert.equal(r.status, 200);
  assert.deepEqual(await r.json(), { ok: true });
  assert.deepEqual(t.calls, ["stop cortex", "start cortex"]);
  assert.deepEqual(t.bus.resets, ["cortex"]);
  assert.deepEqual(t.bus.of("service.lifecycle"), [{ service: "cortex", action: "restart", by: "dashboard", ok: true }]);
});

// @spec DASH-SRV-SVC-002
test("body: mode override is honoured; bad bodies are 400 and run nothing", async () => {
  const t = await boot(ON);
  await t.send("/services/memory/restart", { body: { mode: "fresh" }, token: TOKEN });
  assert.deepEqual(t.bus.resets, ["memory", "memory-recall", "memory-notes"]);
  t.calls.length = 0;
  for (const body of ["{nope", { mode: "sideways" }, { isolated: "yes" }, "[1]"]) {
    assert.equal((await t.send("/services/memory/start", { body, token: TOKEN })).status, 400);
  }
  assert.deepEqual(t.calls, []);
});

// @spec DASH-SRV-SVC-002
test("isolated start is accepted in the body", async () => {
  const t = await boot(ON);
  assert.equal((await t.send("/services/salience/start", { body: { isolated: true }, token: TOKEN })).status, 200);
  assert.deepEqual(t.calls, ["start salience"]);
});

// @spec DASH-SRV-SVC-003
test("unknown id 404, crafted id 404, nothing executed or audited", async () => {
  const t = await boot(ON);
  assert.equal((await t.send("/services/nope/start", { token: TOKEN })).status, 404);
  assert.equal((await t.send(`/services/${encodeURIComponent("cortex; rm -rf /")}/stop`, { token: TOKEN })).status, 404);
  assert.deepEqual(t.calls, []);
  assert.deepEqual(t.bus.of("service.lifecycle"), []);
});

// @spec DASH-SRV-SVC-003
test("dashboard is not a manifest unit (404); infra is 403 unless the dashboard was started with --advanced", async () => {
  const t = await boot(ON);
  assert.equal((await t.send("/services/dashboard/stop", { token: TOKEN })).status, 404);
  assert.equal((await t.send("/services/dashboard/restart", { token: TOKEN })).status, 404);
  assert.equal((await t.send("/services/redis/stop", { token: TOKEN })).status, 403);
  assert.deepEqual(t.calls, []);
  const adv = await boot({ advanced: true });
  assert.equal((await adv.send("/services/postgres/stop", { token: TOKEN })).status, 200);
  assert.deepEqual(adv.calls, ["stop postgres"]);
});

// @spec DASH-SRV-SVC-004
test("a failed audit publish does not fail the request", async () => {
  const t = await boot(ON);
  t.bus.fail = (type) => type === "service.lifecycle";
  assert.equal((await t.send("/services/voice/stop", { token: TOKEN })).status, 200);
});

// @spec DASH-SRV-HTTP-011
test("lifecycle body over 64 KiB is a 413 and runs nothing", async () => {
  const t = await boot(ON);
  const big = JSON.stringify({ mode: "resume", pad: "x".repeat(64 * 1024) });
  for (const act of ["start", "stop", "restart"]) {
    assert.equal((await t.send(`/services/cortex/${act}`, { body: big, token: TOKEN })).status, 413);
  }
  assert.deepEqual(t.calls, []);
  assert.deepEqual(t.bus.of("service.lifecycle"), []);
});

// @spec DASH-SRV-HTTP-013
test("a malformed % escape in the service id is a 404 like an unknown service, not a 500", async () => {
  const t = await boot(ON);
  t.rec.lines.length = 0;
  for (const id of ["%E0%A4%A", "%", "cortex%zz"]) {
    const r = await t.send(`/services/${id}/stop`, { token: TOKEN });
    assert.equal(r.status, 404, id);
    assert.equal(((await r.json()) as { ok: boolean }).ok, false);
  }
  assert.deepEqual(t.calls, []);
  assert.deepEqual(t.rec.msgs("error"), []);
});

// @spec CTRL-STACK-001
test("the dashboard's own ComposeRuntime runs docker compose in the workspace root, whatever directory the process started in", async () => {
  const root = realpathSync(fileURLToPath(new URL("../../..", import.meta.url)));
  const dir = mkdtempSync(join(tmpdir(), "cohost-fake-docker-"));
  const out = join(dir, "cwd.txt");
  const bin = join(dir, "docker");
  writeFileSync(bin, `#!/bin/sh\npwd -P > "${out}"\n`);
  chmodSync(bin, 0o755);
  const before = { cwd: process.cwd(), path: process.env.PATH };
  // The known exception to DEPLOY-TOOL-022: this test is about the workspace root itself, and setupControl builds its
  // ComposeRuntime there with no seam for another directory, so the restart creates data/logs, the projections and the delivery record in the checkout
  // (CTRL-RUNTIME-016). It writes no file there, and removes the directories it created.
  const created = ["data", join("data", "logs"), join("data", "projections"), join("data", "control")].map((d) => join(root, d)).filter((d) => !existsSync(d)).toReversed();
  process.env.PATH = `${dir}:${process.env.PATH ?? ""}`; // the docker on PATH (control-plane CTRL-STACK-012)
  process.chdir(join(root, "services", "dashboard")); // as a task whose working directory is the package starts it
  try {
    const setup = setupControl(ON, new CtlBus(), recordingLog().log, TEST_GATE);
    const r = await setup.control.controller.restart("cortex");
    assert.equal(r.ok, true, JSON.stringify(r));
    assert.equal(readFileSync(out, "utf8").trim(), root);
  } finally {
    process.chdir(before.cwd);
    process.env.PATH = before.path;
    for (const d of created) if (existsSync(d)) rmSync(d, { recursive: true, force: true });
  }
});
