import { test } from "node:test";
import assert from "node:assert/strict";
import { recordingLog } from "@cohost/testing";
import { HealthTracker, type BuildEvent, type StackResult, type StackStatus } from "@cohost/control";
import { StackService, type StackOps } from "../src/stack.js";
import { createFeed, type FeedSocket } from "../src/feed.js";
import { createScreen } from "../src/build-log.js";

/** A StackOps whose long actions the test releases. */
function fakeOps(initial: StackStatus) {
  let release: (r: StackResult) => void = () => {};
  const hold = () => new Promise<StackResult>((r) => { release = r; });
  const ops: StackOps = {
    status: async () => initial,
    launch: async () => hold(), rebuild: async () => hold(), stopAll: async () => hold(), restartAll: async () => hold(), consolidate: async () => hold(),
  };
  return { ops, finish: (r: StackResult) => release(r) };
}

const up: StackStatus = { docker: { ok: true }, services: [{ service: "cortex", status: "running" }] };
const restarter = { restart: async () => ({ ok: true }) };
const text = (line: string): BuildEvent => ({ type: "text", stream: "stderr", line });
/** Lets the headless terminal's queued writes (completed on a timer) and their callbacks run. */
const settled = () => new Promise<void>((r) => setTimeout(r, 20));

type Msg = { type: string } & Record<string, unknown>;
const lanSocks = new WeakSet<FeedSocket>();
class Sock implements FeedSocket {
  readyState = 1;
  bufferedAmount = 0;
  sent: Msg[] = [];
  constructor(lan = false) { if (lan) lanSocks.add(this); }
  send(d: string) { this.sent.push(JSON.parse(d) as Msg); }
  logs() { return this.sent.filter((m) => m.type === "stack-log") as Array<Msg & { run: number; seq: number; data: string; reset?: true }>; }
  types() { return this.sent.map((m) => (m.type === "stack-log" ? (m.reset ? "reset" : "delta") : m.type)); }
}

async function rig() {
  const rec = recordingLog();
  const svc = new StackService({ log: rec.log, bus: () => "connected", pid: 1, progressMs: 0 });
  const f = fakeOps(up);
  svc.attach(f.ops);
  await svc.probe();
  const socks = new Set<Sock>();
  const bus = { recent: async () => [], tail: async () => {}, recentHealth: async () => [], tailHealth: async () => {} };
  const feed = createFeed({ bus: bus as never, tracker: new HealthTracker(), clients: () => socks, stack: svc, redacts: (ws) => lanSocks.has(ws) });
  const add = (s: Sock) => { socks.add(s); return s; };
  return { svc, f, feed, socks, add, rec };
}

// @spec DASH-HOST-FEED-014
test("on connect with a record, a stack-log reset snapshot follows stack-progress, holding every delta up to its seq", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, feed, add } = await rig();
  const none = add(new Sock());
  await feed.onConnection(none);
  assert.equal(none.logs().length, 0, "no record, no stack-log");
  assert.ok(svc.request("launch", restarter).ok);
  svc.hooks.onOutput("launch", text("alpha"));
  t.mock.timers.tick(100);
  await settled();
  svc.hooks.onOutput("launch", text("beta"));
  t.mock.timers.tick(100);
  await settled();
  const late = add(new Sock());
  await feed.onConnection(late);
  const types = late.types();
  assert.equal(types.indexOf("reset"), types.indexOf("stack-progress") + 1, "the snapshot follows stack-progress");
  const snap = late.logs()[0]!;
  assert.equal(snap.run, svc.progress()!.startedAt);
  assert.equal(snap.seq, 2);
  // The snapshot is the serialized headless terminal: replayed into a terminal of the same geometry it shows both lines.
  const replay = createScreen();
  await new Promise<void>((r) => replay.write(snap.data, r));
  const shown = Array.from({ length: replay.terminal.buffer.active.length }, (_, i) => replay.terminal.buffer.active.getLine(i)!.translateToString(true));
  assert.ok(shown.includes("alpha") && shown.includes("beta"));
  replay.dispose();
  const lan = add(new Sock(true));
  await feed.onConnection(lan);
  assert.equal(lan.logs().length, 0, "a redacted socket gets no snapshot");
  svc.hooks.onOutput("launch", text("gamma"));
  t.mock.timers.tick(100);
  await settled();
  assert.deepEqual(late.logs().slice(1).map((m) => [m.seq, m.reset]), [[3, undefined]], "later deltas follow the snapshot in seq order");
  feed.stop();
});

// @spec DASH-HOST-FEED-015
test("each non-empty frame goes as a delta to every open unredacted socket, seq counting up from 1 within a run", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, feed, add } = await rig();
  const local = add(new Sock());
  const lan = add(new Sock(true));
  const closed = add(new Sock());
  closed.readyState = 3;
  assert.ok(svc.request("launch", restarter).ok);
  const run = svc.progress()!.startedAt;
  for (const l of ["one", "two"]) {
    svc.hooks.onOutput("launch", text(l));
    t.mock.timers.tick(100);
    await settled();
  }
  t.mock.timers.tick(100); // nothing new: an empty frame sends nothing
  await settled();
  const deltas = local.logs().filter((m) => !m.reset);
  assert.deepEqual(deltas.map((m) => [m.run, m.seq]), [[run, 1], [run, 2]]);
  assert.match(deltas[0]!.data, /one/);
  assert.match(deltas[1]!.data, /two/);
  assert.equal(lan.logs().length, 0);
  assert.equal(closed.sent.length, 0);
  feed.stop();
});

// @spec DASH-HOST-FEED-017
test("a new record sends every open unredacted socket an empty seq-0 reset before its first stack-progress", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, f, feed, add } = await rig();
  const local = add(new Sock());
  const lan = add(new Sock(true));
  assert.ok(svc.request("launch", restarter).ok);
  svc.hooks.onOutput("launch", text("old run"));
  t.mock.timers.tick(100);
  await settled();
  f.finish({ ok: true });
  await settled();
  local.sent.length = 0;
  assert.ok(svc.request("rebuild", restarter).ok);
  const run = svc.progress()!.startedAt;
  assert.deepEqual(local.types().slice(0, 2), ["reset", "stack-progress"]);
  assert.deepEqual(local.logs()[0], { type: "stack-log", run, seq: 0, reset: true, data: "" });
  assert.equal(lan.logs().length, 0);
  feed.stop();
});

// @spec DASH-HOST-FEED-018
test("at the end, the final delta (FINISHED or FAILED) reaches each socket before the final stack-progress", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, f, feed, add } = await rig();
  const local = add(new Sock());
  assert.ok(svc.request("launch", restarter).ok);
  svc.hooks.onOutput("launch", text("work"));
  f.finish({ ok: false, detail: "boom" });
  await settled();
  const finalDelta = local.sent.findIndex((m) => m.type === "stack-log" && !m.reset && /FAILED/.test(String(m.data)));
  const finalProgress = local.sent.findIndex((m) => m.type === "stack-progress" && m.running === false);
  assert.ok(finalDelta >= 0 && finalProgress >= 0);
  assert.ok(finalDelta < finalProgress, "the terminal is finished before the record says so");
  assert.equal(local.sent.slice(finalProgress + 1).filter((m) => m.type === "stack-log").length, 0);
  feed.stop();
});

// @spec DASH-HOST-FEED-016
test("a socket over 1 MiB buffered is skipped, then gets a reset snapshot at a later delta once drained, followed by later deltas", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, feed, add } = await rig();
  const slow = add(new Sock());
  const fast = add(new Sock());
  assert.ok(svc.request("launch", restarter).ok);
  slow.sent.length = 0;
  slow.bufferedAmount = 1_048_577;
  for (const l of ["a", "b"]) {
    svc.hooks.onOutput("launch", text(l));
    t.mock.timers.tick(100);
    await settled();
  }
  assert.equal(slow.logs().length, 0, "skipped while over the limit");
  slow.bufferedAmount = 1_048_576; // at the limit counts as drained
  svc.hooks.onOutput("launch", text("c"));
  t.mock.timers.tick(100);
  await settled();
  svc.hooks.onOutput("launch", text("d"));
  t.mock.timers.tick(100);
  await settled();
  assert.deepEqual(slow.logs().map((m) => [m.seq, m.reset ?? false]), [[3, true], [4, false]], "a snapshot in place of the missed deltas, then the next");
  assert.match(slow.logs()[0]!.data, /a[\s\S]*b[\s\S]*c/);
  assert.deepEqual(fast.logs().filter((m) => !m.reset).map((m) => m.seq), [1, 2, 3, 4]);
  feed.stop();
});

// @spec DASH-HOST-FEED-016
test("a waiting socket that drains after the action ended gets its reset at a 100 ms flush tick", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, f, feed, add } = await rig();
  const slow = add(new Sock());
  assert.ok(svc.request("launch", restarter).ok);
  slow.bufferedAmount = 2_000_000;
  svc.hooks.onOutput("launch", text("x"));
  t.mock.timers.tick(100);
  await settled();
  f.finish({ ok: true });
  await settled();
  slow.sent.length = 0;
  t.mock.timers.tick(100);
  await settled();
  assert.equal(slow.logs().length, 0, "still over the limit");
  slow.bufferedAmount = 0;
  t.mock.timers.tick(100);
  await settled();
  const logs = slow.logs();
  assert.equal(logs.length, 1);
  assert.equal(logs[0]!.reset, true);
  assert.equal(logs[0]!.seq, 2, "holds the final frame");
  assert.match(logs[0]!.data, /FINISHED/);
  t.mock.timers.tick(300);
  await settled();
  assert.equal(slow.logs().length, 1, "sent once");
  feed.stop();
});

// @spec DASH-HOST-FEED-014
test("a frame queued while a connect's snapshot is being taken reaches that socket as the next delta, after the snapshot", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, feed, add } = await rig();
  assert.ok(svc.request("launch", restarter).ok);
  svc.hooks.onOutput("launch", text("alpha"));
  t.mock.timers.tick(100);
  await settled();
  const late = add(new Sock());
  const connected = feed.onConnection(late); // the snapshot's write is queued now
  svc.hooks.onOutput("launch", text("beta"));
  t.mock.timers.tick(100); // this frame's write is queued right behind it, before either completes
  await settled();
  await connected;
  assert.deepEqual(late.logs().map((m) => [m.seq, m.reset ?? false]), [[1, true], [2, false]]);
  assert.match(late.logs()[1]!.data, /beta/);
  feed.stop();
});

// @spec DASH-HOST-FEED-014, DASH-HOST-FEED-016
test("a frame queued while a drained socket's resync snapshot is being taken reaches it as the next delta, after the snapshot", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, feed, add } = await rig();
  const slow = add(new Sock());
  assert.ok(svc.request("launch", restarter).ok);
  slow.sent.length = 0;
  slow.bufferedAmount = 2_000_000;
  svc.hooks.onOutput("launch", text("a"));
  t.mock.timers.tick(100);
  await settled();
  assert.equal(slow.logs().length, 0, "skipped while over the limit");
  slow.bufferedAmount = 0;
  t.mock.timers.tick(100); // no new frame; the flush tick asks for the resync snapshot
  svc.hooks.onOutput("launch", text("b"));
  t.mock.timers.tick(100); // this frame's write is queued behind the snapshot's, before either completes
  await settled();
  assert.deepEqual(slow.logs().map((m) => [m.seq, m.reset ?? false]), [[1, true], [2, false]]);
  feed.stop();
});

// @spec DASH-HOST-FEED-014, DASH-HOST-FEED-015
test("a stack-log listener or snapshot receiver that throws is logged; the other listeners still get every message", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { svc, feed, rec } = await rig();
  feed.stop();
  const got: Array<[number, boolean]> = [];
  svc.onLog(() => { throw new Error("listener boom"); });
  svc.onLog((m) => { got.push([m.seq, m.reset ?? false]); });
  assert.ok(svc.request("launch", restarter).ok);
  svc.hooks.onOutput("launch", text("one"));
  t.mock.timers.tick(100);
  await settled();
  assert.deepEqual(got, [[0, true], [1, false]]);
  let snapped = false;
  svc.logSnapshot(() => { snapped = true; throw new Error("snapshot boom"); });
  await settled();
  assert.ok(snapped);
  const errors = rec.lines.filter((l) => l.level === "error").map((l) => String((l.obj as { err?: Error }).err?.message));
  assert.deepEqual(errors, ["listener boom", "listener boom", "snapshot boom"]);
});
