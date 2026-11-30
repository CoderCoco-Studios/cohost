import { test, type TestContext } from "node:test";
import assert from "node:assert/strict";
import type { Emotion, ExpressionMap } from "@cohost/config";
import { FakeBus, event, recordingLog, testConfig, waitFor } from "@cohost/testing";
import { expressionsFor, runAvatar, type AvatarBus, type AvatarEnv } from "../src/boot.js";
import type { AvatarDriver, AvatarParams, DriverContext } from "../src/types.js";

type SubscribeCall = { opts: Record<string, unknown>; handler: (ev: never) => unknown };

/** A FakeBus plus the two group calls boot makes; each can be held open or made to fail. */
class BootBus extends FakeBus {
  calls: string[] = [];
  subscribed: SubscribeCall[] = [];
  stopped = false;
  avatarFrames: unknown[] = [];
  async publishAvatarFrame(frame: unknown): Promise<string> { this.avatarFrames.push(frame); return "1-0"; }
  resetGate?: Promise<void>;
  subscribeError?: Error;
  async resetGroup(group: string): Promise<void> {
    this.calls.push(`resetGroup:${group}`);
    await this.resetGate;
  }
  subscribe = (async (opts: SubscribeCall["opts"], handler: SubscribeCall["handler"]) => {
    this.calls.push("subscribe");
    this.subscribed.push({ opts, handler });
    if (this.subscribeError) throw this.subscribeError;
    await new Promise(() => {}); // like the real loop: runs until stop()
  }) as unknown as AvatarBus["subscribe"];
  stop(): void { this.stopped = true; }
  deliver(ev: ReturnType<typeof event>) { return this.subscribed[0]!.handler(ev as never); }
}

// @spec AVATAR-DRV-001
class FakeDriver implements AvatarDriver {
  readonly name = "fake";
  params: AvatarParams[] = [];
  expressions: [Emotion, number][] = [];
  gestures: string[] = [];
  ctx?: DriverContext;
  disconnected = false;
  isConnected = false;
  /** What `connect` does; the default never settles, like a VTS pairing nobody has approved. */
  onConnect: (ctx: DriverContext) => Promise<void> = () => new Promise(() => {});
  connect(ctx: DriverContext) { this.ctx = ctx; return this.onConnect(ctx); }
  async disconnect() { this.disconnected = true; }
  connected() { return this.isConnected; }
  setParams(p: AvatarParams) { this.params.push({ ...p }); }
  setExpression(e: Emotion, i: number) { this.expressions.push([e, i]); }
  trigger(g: string) { this.gestures.push(g); }
}

/** Builds a run; its shutdown steps run when the test ends, pass or fail, so no engine timer or driver outlives it. */
function boot(ctx: TestContext, over: { bus?: BootBus; driver?: FakeDriver; env?: Partial<AvatarEnv> } = {}) {
  const bus = over.bus ?? new BootBus();
  const driver = over.driver ?? new FakeDriver();
  const rec = recordingLog();
  const exits: number[] = [];
  const shutdown: (() => void | Promise<void>)[] = [];
  const b: AvatarEnv = {
    log: rec.log,
    loadConfig: () => testConfig({ avatar: { driver: "vmc", fps: 100, idle_motion: false } }),
    createBus: () => bus as unknown as AvatarBus,
    createDriver: () => driver,
    loadExpressions: () => blocks({ vmc: { happy: "Smile", gestures: { wave: "WAVE" } } }),
    stateDir: "/state",
    onShutdown: (fn) => { shutdown.push(fn); },
    exit: (code) => { exits.push(code); },
    ...over.env,
  };
  let closed: Promise<void> | undefined;
  const close = () => (closed ??= (async () => { for (const fn of shutdown) await fn(); })());
  ctx.after(close);
  return { b, bus, driver, rec, exits, shutdown, close };
}

/** The zod type of an expression block cannot express `gestures` next to string-valued emotions, so literals are cast once, here. */
const blocks = (x: unknown) => x as ExpressionMap;

/**
 * The engine reads `performance.now` (boot has no clock to inject): skew it so a hold elapses without waiting for it.
 * Restored when the test ends.
 */
function skewClock(ctx: TestContext) {
  const real = performance.now.bind(performance);
  let offset = 0;
  ctx.mock.method(performance, "now", () => real() + offset);
  return (ms: number) => { offset += ms; };
}

const states = (bus: FakeBus) => bus.health.map((h) => h.state);

// @spec AVATAR-BUS-001
test("subscribes in group avatar with start mode latest to the five body events, after the engine started", async (ctx) => {
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  assert.deepEqual(t.bus.calls, ["resetGroup:avatar", "subscribe"]);
  const { opts } = t.bus.subscribed[0]!;
  assert.equal(opts.group, "avatar");
  assert.equal(opts.start, "latest");
  assert.equal("fromNow" in opts, false);
  assert.deepEqual([...(opts.types as string[])].toSorted(), ["affect.state", "brain.say", "voice.done", "voice.playing", "voice.utterance"]);
  await waitFor(() => t.driver.params.length > 0, "engine frames"); // the engine is running
});

// @spec AVATAR-BUS-002, AVATAR-BUS-003, AVATAR-BUS-004, AVATAR-BUS-005, AVATAR-BUS-006
test("events reach the engine: brain.say shows the emotion, utterance + playing lip-syncs, done ends it, affect.state sets the mood", async (ctx) => {
  const advance = skewClock(ctx);
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  await t.bus.deliver(event("brain.say", { id: "u1", text: "hi", emotion: "smug" }));
  assert.deepEqual(t.driver.expressions.at(-1), ["smug", 1]);
  await t.bus.deliver(event("voice.utterance", {
    id: "u1", seq: 0, text: "hi", emotion: "happy", gesture: "wave", durationMs: 1000, envelopeHz: 30, envelope: Array(30).fill(0.9), audioUrl: "http://v/audio/u1.wav", sampleRate: 24000,
  }));
  assert.deepEqual(t.driver.gestures, []); // prepared, not playing
  await t.bus.deliver(event("voice.playing", { id: "u1", seq: 0, sink: "discord" }));
  assert.deepEqual(t.driver.gestures, ["wave"]);
  assert.deepEqual(t.driver.expressions.at(-1), ["happy", 1]);
  // The envelope spans the whole 1 s line, so any frame while it plays opens the mouth: a 100 ms envelope needed a
  // frame inside that window, which an event loop stalled under load could miss.
  await waitFor(() => t.driver.params.some((p) => p.mouthOpen > 0.5), "mouth moves");
  await t.bus.deliver(event("voice.done", { id: "u1", seq: 0, sink: "discord" }));
  await waitFor(() => t.driver.params.at(-1)!.mouthOpen < 0.3, "mouth closes");
  await t.bus.deliver(event("affect.state", { mood: "sad", valence: -0.5, arousal: 0.2 } as never));
  // The playing line still holds the face (durationMs + 4000 ms); the mood is the resting face once that hold expires.
  assert.deepEqual(t.driver.expressions.at(-1), ["happy", 1], "the held emotion is not replaced by the mood");
  advance(6000);
  await waitFor(() => {
    const last = t.driver.expressions.at(-1);
    return last?.[0] === "sad" && last[1] === 0.5;
  }, "the mood shows softly as the resting face");
});

// @spec AVATAR-BUS-010
test("a preview sets no emotion and starts no lip-sync: its brain.say, utterance, playing and done are ignored", async (ctx) => {
  skewClock(ctx);
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  const shown = t.driver.expressions.length;
  await t.bus.deliver(event("brain.say", { id: "p1", text: "hi", emotion: "smug", route: ["dashboard"], preview: true }));
  await t.bus.deliver(event("voice.utterance", {
    id: "p1", seq: 0, text: "hi", emotion: "happy", gesture: "wave", route: ["dashboard"], preview: true, durationMs: 1000, envelopeHz: 30, envelope: Array(30).fill(0.9), audioUrl: "http://v/audio/p1-0.wav", sampleRate: 24000,
  }));
  await t.bus.deliver(event("voice.playing", { id: "p1", seq: 0, sink: "dashboard", preview: true }));
  await new Promise((r) => setTimeout(r, 80)); // several frames at 100 fps
  assert.ok(!t.driver.expressions.slice(shown).some(([e]) => e === "smug" || e === "happy"), "no emotion from a preview");
  assert.deepEqual(t.driver.gestures, [], "no gesture");
  assert.ok(t.driver.params.every((p) => p.mouthOpen < 0.3), "the mouth does not move");
  // A preview's voice.done ends nothing: an on-stream clause with the same id and seq keeps lip-syncing.
  await t.bus.deliver(event("voice.utterance", {
    id: "p1", seq: 0, text: "hi", emotion: "happy", durationMs: 1000, envelopeHz: 30, envelope: Array(30).fill(0.9), audioUrl: "http://v/audio/p1-0.wav", sampleRate: 24000,
  }));
  await t.bus.deliver(event("voice.playing", { id: "p1", seq: 0, sink: "discord" }));
  await waitFor(() => t.driver.params.some((p) => p.mouthOpen > 0.5), "the on-stream clause moves the mouth");
  await t.bus.deliver(event("voice.done", { id: "p1", seq: 0, sink: "dashboard", preview: true }));
  await new Promise((r) => setTimeout(r, 60));
  assert.ok(t.driver.params.at(-1)!.mouthOpen > 0.5, "the preview's done did not end the clause");
});

// @spec AVATAR-BUS-002
test("brain.say holds the emotion for 6000 ms, then the face returns to the resting mood", async (ctx) => {
  const advance = skewClock(ctx);
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  await t.bus.deliver(event("brain.say", { id: "u2", text: "hm", emotion: "angry" }));
  assert.deepEqual(t.driver.expressions.at(-1), ["angry", 1], "shown at once, before any audio exists");
  advance(5800); // past the 4000 ms default hold, inside 6000
  await new Promise((r) => setTimeout(r, 60)); // several frames at 100 fps
  assert.deepEqual(t.driver.expressions.at(-1), ["angry", 1], "still held at 5800 ms");
  advance(400); // 6200 ms
  await waitFor(() => t.driver.expressions.at(-1)?.[0] === "neutral", "released after 6000 ms");
});

// @spec AVATAR-HEALTH-001, AVATAR-VTS-002
test("ready once the consumer group is positioned, without waiting for the driver to connect", async (ctx) => {
  const bus = new BootBus();
  let release!: () => void;
  bus.resetGate = new Promise<void>((r) => { release = r; });
  const t = boot(ctx, { bus }); // driver.connect never settles
  void runAvatar(t.b);
  await waitFor(() => bus.calls.includes("resetGroup:avatar"), "group positioning started");
  await new Promise((r) => setTimeout(r, 30));
  assert.deepEqual(states(bus), ["starting"]);
  release();
  await waitFor(() => bus.subscribed.length === 1, "subscription");
  await waitFor(() => states(bus).includes("degraded") || states(bus).includes("ready"), "ready");
  // the driver is still connecting: the heartbeat reports it as a down dependency, not as an unready service
  assert.equal(bus.health.at(-1)!.deps.driver, "down");
  assert.equal(t.driver.ctx !== undefined, true); // connect was started
});

// @spec AVATAR-VTS-002, AVATAR-DRV-006
test("the engine runs and the subscription starts while the first driver connect is still pending", async (ctx) => {
  const t = boot(ctx); // connect() never resolves
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  await waitFor(() => t.driver.params.length > 0, "engine frames");
  assert.deepEqual(t.driver.ctx?.expressions, { happy: "Smile" });
  assert.deepEqual(t.driver.ctx?.gestures, { wave: "WAVE" });
  assert.equal(t.driver.ctx?.stateDir, "/state");
  assert.deepEqual(t.exits, []);
});

// @spec AVATAR-BRW-002
test("the driver context carries frames, the bus client's publishAvatarFrame, beside the log, maps and state directory", async (ctx) => {
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.driver.ctx !== undefined, "driver connect started");
  const c = t.driver.ctx as unknown as { frames: unknown; log: unknown; expressions: unknown; gestures: unknown; stateDir: string };
  assert.ok(c.log && c.expressions && c.gestures && c.stateDir === "/state");
  const frame = { mouthOpen: 0, mouthSmile: 0, headX: 0, headY: 0, headZ: 0, eyeX: 0, eyeY: 0, blink: 0, emotion: "neutral", intensity: 0, expression: "" };
  const frames = c.frames as { publishAvatarFrame: (f: unknown) => Promise<unknown> };
  assert.equal(typeof frames.publishAvatarFrame, "function", "frames is the bus client's avatar-frame writer object");
  await frames.publishAvatarFrame(frame);
  assert.deepEqual(t.bus.avatarFrames, [frame], "a write through frames reaches the bus client's publishAvatarFrame");
});

// @spec AVATAR-BUS-007
test("a startup failure after the config loads (driver creation, expressions load) logs fatal and exits 1", async (ctx) => {
  const t = boot(ctx);
  t.b.createDriver = () => { throw new Error("driver invalid"); };
  await runAvatar(t.b);
  assert.deepEqual(t.exits, [1]);
  assert.ok(t.rec.msgs("error").includes("fatal"));
  assert.equal(t.bus.subscribed.length, 0);
});

// @spec AVATAR-BUS-007
test("a rejecting driver.connect logs fatal and exits 1", async (ctx) => {
  const driver = new FakeDriver();
  driver.onConnect = async () => { throw new Error("bad ws url"); };
  const t = boot(ctx, { driver });
  void runAvatar(t.b);
  await waitFor(() => t.exits.length > 0, "fatal exit");
  assert.deepEqual(t.exits, [1]);
  assert.ok(t.rec.msgs("error").includes("fatal"));
});

// @spec AVATAR-BUS-008
test("a rejecting subscription logs fatal and exits 1", async (ctx) => {
  const bus = new BootBus();
  bus.subscribeError = new Error("NOGROUP consumer group deleted");
  const t = boot(ctx, { bus });
  await runAvatar(t.b);
  assert.deepEqual(t.exits, [1]);
  assert.ok(t.rec.msgs("error").includes("fatal"));
});

// @spec AVATAR-HEALTH-004
test("shutdown stops the engine, disconnects the driver and stops the bus", async (ctx) => {
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  await t.close();
  assert.equal(t.driver.disconnected, true);
  assert.equal(t.bus.stopped, true);
  const frames = t.driver.params.length;
  await new Promise((r) => setTimeout(r, 50));
  assert.equal(t.driver.params.length, frames); // the engine loop is stopped
});

// @spec AVATAR-BUS-007
test("a configuration that does not load logs the loader's message and exits 1, with no bus and no heartbeat", async (ctx) => {
  const t = boot(ctx, { env: { loadConfig: () => { throw new Error("bad config"); } } });
  await runAvatar(t.b);
  assert.deepEqual(t.exits, [1]);
  assert.deepEqual(t.rec.msgs("error"), ["bad config"]);
  assert.equal(t.bus.health.length, 0);
});

// @spec AVATAR-BUS-007
test("a failed expressions load logs fatal and exits 1", async (ctx) => {
  const t = boot(ctx, { env: { loadExpressions: () => { throw new Error("expressions.yaml invalid"); } } });
  await runAvatar(t.b);
  assert.deepEqual(t.exits, [1]);
  assert.ok(t.rec.msgs("error").includes("fatal"));
  assert.equal(t.bus.subscribed.length, 0);
});

// @spec AVATAR-DRV-005
test("expressionsFor takes the block named after the active driver and splits its gestures", () => {
  const all = blocks({
    vmc: { happy: "Joy", sad: "Sorrow", gestures: { wave: "WAVE" } },
    "vtube-studio": { happy: "Smile", gestures: {} },
  });
  assert.deepEqual(expressionsFor(all, "vmc"), { expressions: { happy: "Joy", sad: "Sorrow" }, gestures: { wave: "WAVE" } });
  assert.deepEqual(expressionsFor(all, "vtube-studio"), { expressions: { happy: "Smile" }, gestures: {} });
  assert.deepEqual(expressionsFor(all, "null"), { expressions: {}, gestures: {} }, "no block: empty maps");
});

// @spec AVATAR-DRV-005
test("the service hands the driver the active driver's block of expressions.yaml", async (ctx) => {
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.driver.ctx !== undefined, "driver connect started");
  assert.deepEqual(t.driver.ctx!.expressions, { happy: "Smile" });
  assert.deepEqual(t.driver.ctx!.gestures, { wave: "WAVE" });
});

// @spec AVATAR-BUS-003, AVATAR-BUS-004, AVATAR-BUS-005
test("a streamed line: each clause is prepared by id and seq, played on its own voice.playing, closed on its own voice.done", async (ctx) => {
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  const utt = (seq: number, level: number) => event("voice.utterance", {
    id: "l1", seq, text: "c", emotion: "happy", durationMs: 1000, envelopeHz: 30, envelope: Array(30).fill(level), audioUrl: "http://v/a.wav", sampleRate: 24000,
  } as never);
  await t.bus.deliver(utt(0, 0.9));
  await t.bus.deliver(utt(1, 0.5));
  assert.equal(t.driver.expressions.length, 0, "prepared, none playing");
  await t.bus.deliver(event("voice.playing", { id: "l1", seq: 1, sink: "discord" }));
  await waitFor(() => t.driver.params.some((p) => p.mouthOpen > 0.3 && p.mouthOpen < 0.7), "clause 1 envelope drives the mouth");
  await t.bus.deliver(event("voice.done", { id: "l1", seq: 0, sink: "discord" })); // another clause: no effect
  assert.ok(t.driver.params.at(-1)!.mouthOpen > 0.1);
  await t.bus.deliver(event("voice.done", { id: "l1", seq: 1, sink: "discord" }));
  await waitFor(() => t.driver.params.at(-1)!.mouthOpen < 0.1, "mouth closes");
});

// @spec AVATAR-BUS-004, AVATAR-ENG-021
test("voice.playing from any sink plays the clause, and a second sink's playing for seq 0 does not fire the gesture again", async (ctx) => {
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  await t.bus.deliver(event("voice.utterance", {
    id: "l2", seq: 0, text: "c", emotion: "happy", gesture: "wave", durationMs: 1000, envelopeHz: 30, envelope: Array(30).fill(0.9), audioUrl: "http://v/a.wav", sampleRate: 24000,
  } as never));
  await t.bus.deliver(event("voice.playing", { id: "l2", seq: 0, sink: "discord" }));
  await t.bus.deliver(event("voice.playing", { id: "l2", seq: 0, sink: "browser" } as never));
  assert.deepEqual(t.driver.gestures, ["wave"]);
});

// @spec AVATAR-BUS-009
test("does not subscribe to brain.clause", async (ctx) => {
  const t = boot(ctx);
  void runAvatar(t.b);
  await waitFor(() => t.bus.subscribed.length === 1, "subscription");
  assert.ok(!(t.bus.subscribed[0]!.opts.types as string[]).includes("brain.clause"));
  await t.bus.deliver(event("brain.clause", { id: "l3", seq: 1, text: "x" } as never));
  assert.equal(t.driver.expressions.length, 0, "a brain.clause that reached the handler changes nothing");
});
