import { test } from "node:test";
import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import { recordingLog } from "@cohost/testing";
import { HealthTracker, NO_PROVISION, type BuildEvent, type ExecFile, type StackResult, type StackStatus } from "@cohost/control";
import { ObservedStackController, StackService, type StackLogMessage, type StackOps, type StackProgress, type StackSnapshot } from "../src/stack.js";
import { LOG_CAP_BYTES, PlainLog, createScreen } from "../src/build-log.js";
import { createFeed, type FeedSocket } from "../src/feed.js";

/** A StackOps whose long actions the test releases. */
function fakeOps(initial: StackStatus) {
  let status = initial;
  let release: (r: StackResult) => void = () => {};
  const hold = () => new Promise<StackResult>((r) => { release = r; });
  const ops: StackOps = {
    status: async () => status,
    launch: async () => hold(),
    rebuild: async () => hold(),
    stopAll: async () => hold(),
    restartAll: async () => hold(),
    consolidate: async () => hold(),
  };
  return { ops, setStatus: (s: StackStatus) => { status = s; }, finish: (r: StackResult) => release(r) };
}

const up: StackStatus = { docker: { ok: true }, services: [{ service: "redis", status: "exited", exitCode: 0 }, { service: "cortex", status: "running" }] };
const restarter = { restart: async () => ({ ok: true }) };
const tick = () => new Promise<void>((r) => setImmediate(r));
/** The record's terminal snapshot, as the feed takes it (DASH-HOST-FEED-014). */
const snapshotOf = (svc: StackService) => new Promise<StackLogMessage | null>((r) => svc.logSnapshot(r));

function service(o: { progressMs?: number; initial?: StackStatus } = {}) {
  const rec = recordingLog();
  const svc = new StackService({ log: rec.log, bus: () => "connected", pid: 1, progressMs: o.progressMs ?? 0 });
  const f = fakeOps(o.initial ?? up);
  svc.attach(f.ops);
  return { svc, f, rec };
}

async function started(kind: "launch" | "rebuild" | "restart" | "stop" | "consolidate", o: { progressMs?: number; initial?: StackStatus } = {}) {
  const h = service(o);
  await h.svc.probe();
  const r = h.svc.request(kind, restarter);
  assert.equal(r.ok, true);
  return h;
}

const T0 = "2026-11-28T10:00:00.000Z";
const T1 = "2026-11-28T10:00:01.500Z";
const vtx = (digest: string, name: string, extra: Record<string, unknown> = {}): BuildEvent =>
  ({ type: "solve", vertexes: [{ digest, name, ...extra }], statuses: [], logs: [], warnings: [] }) as BuildEvent;
const out = (digest: string, text: string): BuildEvent => ({ type: "solve", vertexes: [], statuses: [], logs: [{ vertex: digest, stream: 1, text }], warnings: [] });
const text = (line: string): BuildEvent => ({ type: "text", stream: "stderr", line });
const container = (name: string): BuildEvent => ({ type: "compose", id: `Container ${name}`, status: "Done", text: "Recreated" });

/** A voice build: its definition, a cached FROM, a running RUN step with a line of output. */
const BUILD: BuildEvent[] = [
  vtx("sha256:1", "[voice internal] load build definition from Dockerfile", { started: T0 }),
  vtx("sha256:2", "[voice 1/2] FROM cuda", { started: T0, completed: T0, cached: true }),
  vtx("sha256:3", "[voice 2/2] RUN pip install -r requirements.txt", { started: T0 }),
  out("sha256:3", "Collecting torch\n"),
];
const FAIL = vtx("sha256:3", "[voice 2/2] RUN pip install -r requirements.txt", { started: T0, completed: T1, error: "process did not complete successfully: exit code: 1" });

/** Waits for the end sequence (its last frame's write to the headless terminal completes on a timer). */
const settled = () => new Promise<void>((r) => setTimeout(r, 20));
/** The record's plain-text log as lines (the trailing newline dropped). */
const logLines = (svc: StackService): string[] => {
  const t = svc.logFile()?.text ?? "";
  return t === "" ? [] : t.slice(0, -1).split("\n");
};

// @spec DASH-HOST-STACK-011
test("a launch starts a new record, passes each build event to the BuildTerminal and the parser, and keeps rows and log after it finishes", async () => {
  const { svc, f } = await started("launch");
  const p0 = svc.progress()!;
  assert.equal(p0.kind, "launch");
  assert.equal(p0.running, true);
  assert.deepEqual([p0.rows, p0.logLines], [[], 0]);
  assert.equal("lines" in p0, false, "the record carries no output lines, only their count");
  for (const e of BUILD) svc.hooks.onOutput("launch", e);
  const p1 = svc.progress()!;
  assert.equal(p1.rows.length, 1);
  assert.equal(p1.rows[0]!.service, "voice");
  assert.equal(p1.rows[0]!.state, "building");
  assert.equal(p1.rows[0]!.step, 2);
  assert.deepEqual(logLines(svc), ["=> CACHED [voice 1/2] FROM cuda", "#3 [voice 2/2] RUN pip install -r requirements.txt", "#3 Collecting torch"], "the BuildTerminal's plain lines");
  f.finish({ ok: true });
  await settled();
  const p2 = svc.progress()!;
  assert.equal(p2.running, false);
  assert.equal(p2.ok, true);
  assert.equal(typeof p2.finishedAt, "number");
  assert.equal(p2.rows[0]!.state, "built", "a row still building reads built after an ok launch");
  assert.match(logLines(svc).at(-1)!, /^FINISHED \d/);
  assert.equal(p2.logLines, logLines(svc).length);
});

// @spec DASH-HOST-STACK-011
test("a launch's pull is a row from Compose's Pulling event with its bytes, and a row still pulling reads pulled after an ok launch", async () => {
  const { svc, f } = await started("launch");
  svc.hooks.onOutput("launch", { type: "compose", id: "Image ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu128", status: "Working", text: "Pulling" });
  svc.hooks.onOutput("launch", { type: "compose", id: "73389fbd088f", parent: "Image ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu128", status: "Working", text: "Downloading", current: 512, total: 2048, percent: 25 });
  const p1 = svc.progress()!;
  assert.deepEqual(p1.rows.map((r) => [r.service, r.state, r.current, r.downloaded, r.size]), [["ghcr.io/remsky/kokoro-fastapi-gpu", "pulling", "Downloading", 512, 2048]]);
  f.finish({ ok: true });
  await settled();
  assert.equal(svc.progress()!.rows[0]!.state, "pulled");
});

// @spec DASH-HOST-STACK-011
test("a started container row takes its health from the stack status while the launch waits, and an ok launch ends each container row healthy or started", async () => {
  const { svc, f } = await started("launch");
  const ev = (name: string, text: string): BuildEvent => ({ type: "compose", id: `Container cohost-${name}-1`, status: "Done", text });
  svc.hooks.onOutput("launch", ev("redis", "Started"));
  svc.hooks.onOutput("launch", ev("cortex", "Started"));
  svc.hooks.onOutput("launch", ev("models", "Created"));
  const rows = () => svc.progress()!.rows.map((r) => [r.service, r.state, ...(r.detail ? [r.detail] : [])]);
  assert.deepEqual(rows(), [["redis", "started"], ["cortex", "started"], ["models", "created"]]);
  svc.hooks.observe({ docker: { ok: true }, services: [{ service: "redis", status: "running", health: "starting" }, { service: "cortex", status: "running", health: "unhealthy" }] });
  assert.deepEqual(rows(), [["redis", "waiting"], ["cortex", "failed", "unhealthy"], ["models", "created"]]);
  svc.hooks.observe({ docker: { ok: true }, services: [{ service: "redis", status: "running", health: "healthy" }, { service: "cortex", status: "running", health: "healthy" }] });
  assert.deepEqual(rows(), [["redis", "healthy"], ["cortex", "healthy"], ["models", "created"]]);
  f.finish({ ok: true, services: [{ service: "redis", status: "running", health: "healthy" }, { service: "cortex", status: "running" }, { service: "models", status: "exited", exitCode: 0 }] });
  await settled();
  assert.deepEqual(rows(), [["redis", "healthy"], ["cortex", "started"], ["models", "started"]], "the result's health decides: healthy, else started");
});

// @spec DASH-HOST-STACK-011
test("a stop or consolidate leaves the record, its terminal and log included; the next rebuild replaces it", async () => {
  const { svc, f } = await started("launch");
  svc.hooks.onOutput("launch", text("line one"));
  f.finish({ ok: true });
  await settled();
  const kept = svc.progress();
  const keptLog = svc.logFile();
  const keptScreen = await snapshotOf(svc);
  for (const kind of ["stop", "consolidate"] as const) {
    assert.ok(svc.request(kind, restarter).ok);
    f.finish({ ok: true });
    await settled();
  }
  assert.deepEqual(svc.progress(), kept);
  assert.deepEqual(svc.logFile(), keptLog);
  assert.deepEqual(await snapshotOf(svc), keptScreen);
  assert.ok(svc.request("rebuild", restarter).ok);
  assert.equal(svc.progress()!.kind, "rebuild");
  assert.equal(svc.progress()!.logLines, 0);
  assert.deepEqual(logLines(svc), []);
  assert.equal((await snapshotOf(svc))!.data, "", "a new, empty terminal");
});

// @spec DASH-HOST-STACK-012
test("each plain line the BuildTerminal yields is logged at info as `<kind> | <line>`, FINISHED included; no event in its JSON form", async () => {
  const { svc, f, rec } = await started("rebuild");
  for (const e of BUILD) svc.hooks.onOutput("rebuild", e);
  svc.hooks.onOutput("rebuild", text("plain text"));
  f.finish({ ok: true });
  await settled();
  const info = rec.msgs("info").filter((m): m is string => typeof m === "string");
  for (const l of logLines(svc)) assert.ok(info.includes(`rebuild | ${l}`), `logged: ${l}`);
  assert.ok(info.some((m) => m.startsWith("rebuild | FINISHED ")));
  assert.ok(!info.some((m) => m.includes("vertexes") || m.includes('"type"')), "no build event logged as JSON");
});

// @spec DASH-HOST-STACK-013, DASH-HOST-STACK-017, DASH-HOST-STACK-024
test("restart-all rows come from the phases and the per-unit outcomes, with a plain line for each, before FAILED", async () => {
  const { svc, f } = await started("restart");
  svc.hooks.onPhase("restart", "restarting voice");
  assert.deepEqual(svc.progress()!.rows, [{ service: "voice", state: "restarting" }]);
  svc.hooks.onPhase("restart", "restarting chat");
  assert.deepEqual(svc.progress()!.rows, [{ service: "voice", state: "done" }, { service: "chat", state: "restarting" }]);
  f.finish({ ok: false, detail: "chat: boom", restarts: [{ id: "voice", ok: true }, { id: "chat", ok: false, detail: "boom" }] });
  await settled();
  const p = svc.progress()!;
  assert.deepEqual(p.rows, [{ service: "voice", state: "done" }, { service: "chat", state: "failed", detail: "boom" }]);
  const lines = logLines(svc);
  assert.deepEqual(lines.slice(0, -1), ["restarting voice", "restarting chat", "voice restarted", "chat failed: boom"]);
  assert.match(lines.at(-1)!, /^FAILED /);
  assert.deepEqual(p.failure, { service: "chat", lines: ["boom"] });
});

// @spec DASH-HOST-STACK-017, DASH-HOST-STACK-024
test("a failed launch's failure is the parser's, else the last 10 lines of the build's own log, else the result's detail", async () => {
  {
    const { svc, f } = await started("launch");
    for (const e of [...BUILD, FAIL]) svc.hooks.onOutput("launch", e);
    f.finish({ ok: false, detail: "failed to solve" });
    await settled();
    assert.deepEqual(svc.progress()!.failure, { service: "voice", lines: ["Collecting torch", "ERROR: process did not complete successfully: exit code: 1"] });
    assert.equal(svc.progress()!.rows[0]!.state, "failed");
  }
  {
    const { svc, f } = await started("launch");
    for (let i = 0; i < 12; i++) svc.hooks.onOutput("launch", text(`out ${i}`));
    f.finish({ ok: false, detail: "Error response from daemon" });
    await settled();
    assert.deepEqual(svc.progress()!.failure, { lines: Array.from({ length: 10 }, (_, i) => `out ${i + 2}`) }, "taken before the detail line and FAILED are added");
  }
  {
    const { svc, f } = await started("launch");
    f.finish({ ok: false, detail: "docker: command not found" });
    await settled();
    assert.deepEqual(svc.progress()!.failure, { lines: ["docker: command not found"] });
  }
});

// @spec DASH-HOST-STACK-023, DASH-HOST-STACK-024
test("a launch's waiting phase and its result's detail are plain lines; the detail comes after the build and before FINISHED", async () => {
  const { svc, f } = await started("launch");
  svc.hooks.onOutput("launch", text("built"));
  svc.hooks.onPhase("launch", "waiting");
  f.finish({ ok: true, detail: "models exited with code 1" });
  await settled();
  const lines = logLines(svc);
  assert.deepEqual(lines.slice(0, -1), ["built", "waiting for the containers to be ready", "models exited with code 1"]);
  assert.match(lines.at(-1)!, /^FINISHED /);
});

// @spec DASH-HOST-STACK-020
test("the plain-text log keeps at most 2 MiB, drops the oldest lines behind a marker, and counts every line as logLines", async () => {
  const { svc, f } = await started("launch");
  const N = 3000;
  for (let i = 0; i < N; i++) svc.hooks.onOutput("launch", text(`${String(i).padStart(4, "0")} ${"x".repeat(995)}`));
  f.finish({ ok: true });
  await settled();
  const file = svc.logFile()!;
  assert.ok(Buffer.byteLength(file.text) <= LOG_CAP_BYTES);
  const lines = logLines(svc);
  const m = /^\[(\d+) earlier lines dropped\]$/.exec(lines[0]!);
  assert.ok(m, `marker first: ${lines[0]!.slice(0, 40)}`);
  const dropped = Number(m[1]);
  assert.equal(lines.length - 1 + dropped, N + 1, "kept and dropped lines add up to every line, FINISHED included");
  assert.ok(lines[1]!.startsWith(String(dropped).padStart(4, "0")), "the oldest kept line follows the dropped ones");
  assert.ok(Buffer.byteLength(file.text) + 1001 > LOG_CAP_BYTES, "no more dropped than needed");
  assert.equal(svc.progress()!.logLines, N + 1);
});

// @spec DASH-HOST-STACK-020
test("plain log: a line that alone passes the cap is cut to fit, keeping its start; the marker and each newline count", () => {
  const log = new PlainLog(40);
  log.add("a".repeat(10));
  log.add("b".repeat(10));
  assert.equal(log.text(), `${"a".repeat(10)}\n${"b".repeat(10)}\n`);
  log.add("c".repeat(30));
  // marker "[2 earlier lines dropped]" is 25 bytes + 1; the line keeps 40 - 26 - 1 = 13 bytes.
  assert.equal(log.text(), `[2 earlier lines dropped]\n${"c".repeat(13)}\n`);
  assert.equal(log.count, 3);
  const first = new PlainLog(10);
  first.add("é".repeat(10)); // 2 bytes each: a cut never splits a character
  assert.equal(first.text(), `${"é".repeat(4)}\n`);
});

// @spec DASH-HOST-STACK-019
test("the headless terminal is 120 by 20 with 5000 rows of scrollback, older rows dropped", async () => {
  const screen = createScreen();
  assert.deepEqual([screen.terminal.cols, screen.terminal.rows, screen.terminal.options.scrollback], [120, 20, 5000]);
  await new Promise<void>((r) => screen.write(Array.from({ length: 5100 }, (_, i) => `row ${i}`).join("\r\n"), r));
  const buf = screen.terminal.buffer.active;
  assert.equal(buf.length, 5020);
  assert.equal(buf.getLine(0)!.translateToString(true), "row 80");
  screen.dispose();
});

// @spec DASH-HOST-STACK-019
test("every 100 ms a non-empty frame goes to the headless terminal; the end writes the last frame at once and stops the frames", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, f } = await started("launch");
  const deltas: StackLogMessage[] = [];
  svc.onLog((m) => deltas.push(m));
  svc.hooks.onOutput("launch", text("first"));
  t.mock.timers.tick(99);
  await settled();
  assert.equal(deltas.length, 0);
  t.mock.timers.tick(1);
  await settled();
  assert.equal(deltas.length, 1);
  assert.match(deltas[0]!.data, /first/);
  t.mock.timers.tick(100);
  await settled();
  assert.equal(deltas.length, 1, "an empty frame is not written");
  assert.match((await snapshotOf(svc))!.data, /first/);
  f.finish({ ok: true });
  await settled();
  assert.equal(deltas.length, 2, "the last frame, written at once");
  assert.match(deltas[1]!.data, /FINISHED/);
  svc.hooks.onOutput("launch", text("late"));
  t.mock.timers.tick(500);
  await settled();
  assert.equal(deltas.length, 2, "no frame after the end");
});

// @spec DASH-HOST-STACK-014
test("while a launch builds, a non-running container Compose has not touched is stale; touched or waiting, it is not", async () => {
  const { svc } = await started("launch");
  const stale = (s: StackSnapshot) => s.services.filter((c) => c.stale).map((c) => c.service);
  assert.deepEqual(stale(svc.snapshot()), ["redis"]);
  assert.equal(svc.snapshot().services.find((c) => c.service === "cortex")!.stale, undefined);
  svc.hooks.onOutput("launch", container("cohost-redis-1"));
  assert.deepEqual(stale(svc.snapshot()), []);
  const again = await started("rebuild");
  assert.deepEqual(stale(again.svc.snapshot()), ["redis"]);
  again.svc.hooks.onPhase("rebuild", "waiting");
  assert.deepEqual(stale(again.svc.snapshot()), []);
  const idle = service();
  await idle.svc.probe();
  assert.ok(idle.svc.snapshot().services.every((c) => !("stale" in c)));
});

// @spec DASH-HOST-STACK-015
test("a probe that reads restart counts changes the snapshot once, never with the plain status it reads first", async () => {
  const exec: ExecFile = async (_file, args) => {
    if (args[0] === "inspect") return { stdout: `memory 1 null\n`, stderr: "" };
    if (args.includes("-q")) return { stdout: "0123456789ab\n", stderr: "" };
    if (args.includes("ps")) return { stdout: JSON.stringify([{ ID: "0123456789ab", Service: "memory", State: "running", Health: "healthy" }]), stderr: "" };
    return { stdout: "", stderr: "" };
  };
  const rec = recordingLog();
  const svc = new StackService({ log: rec.log, bus: () => "connected", pid: 1 });
  svc.attach(new ObservedStackController({ provision: NO_PROVISION, exec, cwd: tmpdir(), env: {}, onPath: (n) => n === "docker" }, svc.hooks));
  const seen: StackSnapshot[] = [];
  svc.onChange((s) => seen.push(s));
  for (let i = 0; i < 3; i++) await svc.probe();
  assert.equal(seen.length, 1, "one change: the probes after the first find nothing new");
  assert.equal(seen[0]!.services[0]!.restartCount, 1);
});

// @spec DASH-HOST-STACK-016
test("a status without restart counts keeps each container's last count while its id is unchanged; a count never drops for the same id; a container gone from a status leaves no count", async () => {
  const { svc, f } = service({ initial: { docker: { ok: true }, services: [{ service: "memory", status: "running", id: "a1", restartCount: 2 }] } });
  await svc.probe();
  const count = () => svc.snapshot().services.find((c) => c.service === "memory")!.restartCount;
  assert.equal(count(), 2);
  f.setStatus({ docker: { ok: true }, services: [{ service: "memory", status: "running", id: "a1" }] });
  await svc.probe();
  assert.equal(count(), 2);
  f.setStatus({ docker: { ok: true }, services: [{ service: "memory", status: "running", id: "a1", restartCount: 1 }] });
  await svc.probe();
  assert.equal(count(), 2);
  f.setStatus({ docker: { ok: true }, services: [{ service: "memory", status: "running", id: "b2" }] });
  await svc.probe();
  assert.equal(count(), undefined, "a recreated container starts afresh");
  f.setStatus({ docker: { ok: true }, services: [] });
  await svc.probe();
  f.setStatus({ docker: { ok: true }, services: [{ service: "memory", status: "running", id: "a1" }] });
  await svc.probe();
  assert.equal(count(), undefined, "the count of a1 was dropped when a1 was missing from a status");
});

// @spec DASH-HOST-STACK-016
test("a failed status read keeps the restart counts", async () => {
  const { svc, f } = service({ initial: { docker: { ok: true }, services: [{ service: "memory", status: "running", id: "a1", restartCount: 2 }] } });
  await svc.probe();
  f.setStatus({ docker: { ok: false, detail: "daemon gone" }, services: [] });
  await svc.probe();
  f.setStatus({ docker: { ok: true }, services: [{ service: "memory", status: "running", id: "a1" }] });
  await svc.probe();
  assert.equal(svc.snapshot().services.find((c) => c.service === "memory")!.restartCount, 2);
});

class Sock implements FeedSocket {
  readyState = 1;
  sent: Array<{ type: string } & Record<string, unknown>> = [];
  constructor(lan = false) { if (lan) lanSocks.add(this); }
  send(d: string) { this.sent.push(JSON.parse(d)); }
  progress() { return this.sent.filter((m) => m.type === "stack-progress") as unknown as Array<StackProgress & { type: string }>; }
}

const lanSocks = new WeakSet<FeedSocket>();
function feedFor(svc: StackService, socks: Set<Sock>) {
  const bus = { recent: async () => [], tail: async () => {}, recentHealth: async () => [], tailHealth: async () => {} };
  return createFeed({ bus: bus as never, tracker: new HealthTracker(), clients: () => socks, stack: svc, redacts: (ws) => lanSocks.has(ws) });
}

// @spec DASH-HOST-FEED-013
test("stack-progress goes to unredacted sockets on connect (after the stack snapshot) and on change, never to redacted ones", async () => {
  const { svc } = service();
  await svc.probe();
  const socks = new Set<Sock>();
  const feed = feedFor(svc, socks);
  const before = new Sock();
  await feed.onConnection(before);
  assert.equal(before.progress().length, 0, "no record yet, no message");
  const local = new Sock();
  const lan = new Sock(true);
  socks.add(local); socks.add(lan);
  assert.ok(svc.request("launch", restarter).ok);
  svc.hooks.onOutput("launch", text("#2 [voice 1/2] FROM cuda"));
  assert.ok(local.progress().length >= 2);
  assert.equal(local.progress().at(-1)!.logLines, 1);
  assert.equal("lines" in local.progress().at(-1)!, false);
  assert.equal(lan.progress().length, 0);
  const late = new Sock();
  const lateLan = new Sock(true);
  await feed.onConnection(late);
  await feed.onConnection(lateLan);
  const types = late.sent.map((m) => m.type);
  assert.ok(types.indexOf("stack-progress") === types.indexOf("stack") + 1, "the record follows the stack snapshot");
  assert.equal(lateLan.progress().length, 0);
  feed.stop();
});

// @spec DASH-HOST-FEED-013
test("stack-progress pushes are throttled to one per 250 ms with the latest record, and the end is sent at once", async (t) => {
  const real = globalThis.setTimeout;
  t.after(() => { globalThis.setTimeout = real; });
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] });
  // The headless terminal schedules its writes with a delay-less `setTimeout(fn)`, which the mock never runs: give it 0.
  const mocked = globalThis.setTimeout;
  globalThis.setTimeout = ((fn: () => void, ms?: number) => mocked(fn, ms ?? 0)) as typeof setTimeout;
  const { svc, f } = await started("launch", { progressMs: 250 });
  const got: StackProgress[] = [];
  svc.onProgress((p) => got.push(p));
  for (let i = 0; i < 20; i++) svc.hooks.onOutput("launch", text(`l${i}`));
  assert.equal(got.length, 0, "the start opened a window: the lines wait for its end");
  t.mock.timers.tick(249);
  assert.equal(got.length, 0);
  t.mock.timers.tick(1);
  assert.equal(got.length, 1, "one push for the whole window");
  assert.equal(got[0]!.logLines, 20);
  t.mock.timers.tick(250);
  assert.equal(got.length, 1, "an unchanged record is not sent again");
  svc.hooks.onOutput("launch", text("next"));
  assert.equal(got.length, 2, "a change after a quiet window goes at once");
  svc.hooks.onOutput("launch", text("last"));
  f.finish({ ok: true });
  // The end waits for its last frame's write to the headless terminal, which completes on a (mocked) timer.
  for (let i = 0; i < 10 && got.at(-1)!.running; i++) { await tick(); t.mock.timers.tick(1); }
  assert.equal(got.at(-1)!.running, false, "the final record is sent without waiting for the throttle");
  assert.equal(got.at(-1)!.logLines, 23, "every line, FINISHED included");
});
