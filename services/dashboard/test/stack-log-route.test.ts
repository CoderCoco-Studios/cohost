import { test, after } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { FakeBus, recordingLog } from "@cohost/testing";
import type { BuildEvent, StackResult, StackStatus } from "@cohost/control";
import { createDashboardHandler } from "../src/routes.js";
import { lanHandler } from "../src/host.js";
import { SESSION_COOKIE, newSession } from "../src/access.js";
import { StackService, type StackOps } from "../src/stack.js";
import { SESSION_KEY, TOKEN, UNUSED_STORE, testControl } from "./control-fixture.js";

const up: StackStatus = { docker: { ok: true }, services: [{ service: "cortex", status: "running" }] };
const restarter = { restart: async () => ({ ok: true }) };
const text = (line: string): BuildEvent => ({ type: "text", stream: "stderr", line });
const settled = () => new Promise<void>((r) => setTimeout(r, 20));

async function boot() {
  let release: (r: StackResult) => void = () => {};
  const hold = () => new Promise<StackResult>((r) => { release = r; });
  const ops: StackOps = { status: async () => up, launch: hold, rebuild: hold, stopAll: hold, restartAll: hold, consolidate: hold };
  const svc = new StackService({ log: recordingLog().log, bus: () => "connected", pid: 1, progressMs: 0 });
  svc.attach(ops);
  await svc.probe();
  const handler = createDashboardHandler({
    bus: new FakeBus(), log: recordingLog().log, cohostName: "Coco", voiceUrl: "http://127.0.0.1:1",
    store: UNUSED_STORE, services: () => [], stack: svc, control: testControl(),
  });
  const full = http.createServer(handler);
  const lan = http.createServer(lanHandler(handler));
  await Promise.all([full, lan].map((s) => new Promise<void>((r) => s.listen(0, "127.0.0.1", r))));
  after(() => { full.close(); lan.close(); });
  const at = (s: http.Server) => `http://127.0.0.1:${(s.address() as { port: number }).port}`;
  const get = (headers: Record<string, string> = { authorization: `Bearer ${TOKEN}` }, server = full) => fetch(`${at(server)}/stack/log`, { headers });
  return { svc, finish: (r: StackResult) => release(r), get, lanGet: () => get({ authorization: `Bearer ${TOKEN}` }, lan), origin: at(full) };
}

// @spec DASH-HOST-STACK-021
test("GET /stack/log answers 404 with no record, and the plain-text log as an attachment while the action runs and after it ends", async () => {
  const t = await boot();
  const none = await t.get();
  assert.equal(none.status, 404);
  assert.deepEqual(await none.json(), { ok: false, detail: "no build log" });
  assert.ok(t.svc.request("rebuild", restarter).ok);
  const startedAt = t.svc.progress()!.startedAt;
  t.svc.hooks.onOutput("rebuild", text("step one"));
  t.svc.hooks.onOutput("rebuild", text("step two"));
  const running = await t.get();
  assert.equal(running.status, 200);
  assert.equal(running.headers.get("content-type"), "text/plain; charset=utf-8");
  assert.equal(running.headers.get("cache-control"), "no-store");
  assert.equal(running.headers.get("content-disposition"), `attachment; filename="cohost-rebuild-${startedAt}.log"`);
  assert.equal(await running.text(), "step one\nstep two\n");
  t.finish({ ok: true });
  await settled();
  const ended = await t.get();
  assert.equal(ended.status, 200);
  assert.match(await ended.text(), /^step one\nstep two\nFINISHED \S+\n$/);
});

// @spec DASH-HOST-STACK-022
test("GET /stack/log passes only the control-token gate, and the LAN listener answers it 404", async () => {
  const t = await boot();
  assert.ok(t.svc.request("launch", restarter).ok);
  const bare = await t.get({});
  assert.equal(bare.status, 401);
  assert.equal(bare.headers.get("www-authenticate"), "Bearer");
  assert.equal((await t.get({ authorization: "Bearer wrong-token-0123456789abcdef0123" })).status, 401);
  const cookie = `${SESSION_COOKIE}=${newSession(SESSION_KEY)}`;
  assert.equal((await t.get({ cookie })).status, 200, "a session cookie with no Origin");
  assert.equal((await t.get({ cookie, origin: t.origin })).status, 200, "a session cookie with a same-origin Origin");
  assert.equal((await t.get({ cookie, origin: "http://evil.example" })).status, 401, "a foreign Origin does not count");
  assert.equal((await t.lanGet()).status, 404);
});
