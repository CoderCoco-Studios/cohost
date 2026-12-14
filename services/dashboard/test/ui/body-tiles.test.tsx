// The status strip: each part's status, folded from its units' heartbeats, and its key number (design: The Body page,
// Overview).
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { createActivityLog, keyNumber, partStatus, type TileInputs } from "../../ui/src/screens/body/tiles";
import { agoWords } from "../../ui/src/screens/services/model";
import type { FeedEvent, HealthState, ServiceHealth, StackSnapshot } from "../../ui/src/state/types";

const MIN = 60_000;
let n = 0;
const ev = (type: string, data: Record<string, unknown> = {}, ts = 0): FeedEvent => ({ id: `e-${++n}`, type, ts, source: "t", data });
const svc = (service: string, state: HealthState): ServiceHealth => ({ service, state, restarts: 0, heartbeat: { service } });
const stack = (bus: StackSnapshot["bus"]): StackSnapshot => ({ state: "up", docker: { ok: true }, bus, action: null, last: null, services: [], version: { app: "0.1.0" } });
const ALL_UNITS = ["eyes", "ears", "voice", "mouth", "avatar", "chat", "connector-discord", "cortex", "tools", "salience", "affect", "memory"];
const allUp = (over: Record<string, HealthState> = {}) => ALL_UNITS.map((u) => svc(u, over[u] ?? "up"));
const DASH = /^[-–—]$/;

function inputs(over: Partial<TileInputs> = {}): TileInputs {
  return { now: 10 * MIN, log: createActivityLog(), latest: {}, services: allUp(), stack: stack("connected"), ...over };
}

// @spec DASH-BODY-005
test("a part's status folds its units' heartbeats as the Services screen does: all up is ok, the worst unit wins", () => {
  assert.equal(partStatus("eyes", inputs())?.status, "ok");
  assert.equal(partStatus("eyes", inputs())?.word, "Up");
  assert.equal(partStatus("eyes", inputs({ services: allUp({ eyes: "down" }) }))?.status, "bad");
  assert.equal(partStatus("mouth", inputs({ services: allUp({ avatar: "degraded" }) }))?.status, "warn", "one of three units degraded");
  assert.equal(partStatus("mouth", inputs({ services: allUp({ avatar: "degraded", voice: "crash-looping" }) }))?.status, "bad", "the worst of them");
  assert.equal(partStatus("nerves", inputs({ services: allUp({ "connector-discord": "stale" }) }))?.status, "warn");
  assert.equal(partStatus("thinking", inputs({ services: allUp({ tools: "down" }) }))?.status, "bad");
});

// @spec DASH-BODY-005
test("the fold is worst first, failed over degraded over unknown over ok, ignoring off units; Off only when all are off", () => {
  const off = (...units: string[]): StackSnapshot => ({ ...stack("connected"), derived: units.map((service) => ({ service, on: false, reason: "avatar.enabled is off" })) });
  const mouth = (over: Record<string, HealthState>, st: StackSnapshot = stack("connected")) => partStatus("mouth", inputs({ services: allUp(over), stack: st }));
  assert.equal(mouth({ voice: "unknown" })?.status, "stopped", "unknown beats ok");
  assert.match(mouth({ voice: "unknown" })?.word ?? "", /unknown/i);
  assert.equal(mouth({}, off("avatar"))?.status, "ok", "a unit that is off is ignored while its siblings are up");
  assert.match(mouth({ voice: "unknown" }, off("avatar"))?.word ?? "", /^unknown$/i, "an off unit is ignored beside an unknown one");
  assert.match(mouth({}, off("avatar", "voice", "mouth"))?.word ?? "", /^off$/i, "Off only when every unit is off");
  assert.equal(mouth({}, off("avatar", "voice", "mouth"))?.status, "stopped");
  assert.equal(mouth({ voice: "degraded" }, off("avatar"))?.status, "warn", "degraded beats the rest");
  assert.equal(mouth({ voice: "stale" })?.status, "warn", "stale folds as degraded");
  assert.equal(mouth({ voice: "degraded", mouth: "down" }, off("avatar"))?.status, "bad", "failed beats degraded");
  assert.equal(mouth({ voice: "crash-looping" })?.status, "bad", "crash-looping folds as failed");
  assert.equal(partStatus("eyes", inputs({ services: allUp().filter((s) => s.service !== "eyes") }))?.word.toLowerCase(), "unknown", "a unit with no row is unknown");
});

// @spec DASH-BODY-006
test("the Spine's status is the latest stack message's bus reachability", () => {
  assert.equal(partStatus("spine", inputs({ stack: stack("connected") }))?.status, "ok");
  assert.match(partStatus("spine", inputs({ stack: stack("connected") }))?.word ?? "", /connected/i);
  const down = partStatus("spine", inputs({ stack: stack("unreachable") }));
  assert.equal(down?.status, "bad");
  assert.match(down?.word ?? "", /unreachable/i);
});

// @spec DASH-BODY-006
test("Persona and Short-term memory show cortex's status", () => {
  for (const id of ["persona", "short-term-memory"] as const) {
    assert.equal(partStatus(id, inputs())?.status, "ok", id);
    assert.equal(partStatus(id, inputs({ services: allUp({ cortex: "down" }) }))?.status, "bad", id);
    assert.equal(partStatus(id, inputs({ services: allUp({ tools: "down" }) }))?.status, "ok", `${id}: only cortex counts`);
  }
});

// @spec DASH-BODY-006
test("the Brain's status is the worst of its lobes'", () => {
  assert.equal(partStatus("brain", inputs())?.status, "ok");
  assert.equal(partStatus("brain", inputs({ services: allUp({ affect: "degraded" }) }))?.status, "warn");
  assert.equal(partStatus("brain", inputs({ services: allUp({ affect: "degraded", memory: "down" }) }))?.status, "bad");
});

function logged(entries: [type: string, data: Record<string, unknown>, atMs: number, replay?: boolean][]) {
  const log = createActivityLog();
  for (const [type, data, at, replay] of entries) log.record(ev(type, data), replay === true, at);
  return log;
}

// @spec DASH-BODY-007, DASH-BODY-039
test("Eyes, Ears, Nerves, Thinking and Attention count their event over the last 5 min of live events", () => {
  const now = 10 * MIN;
  const cases: [Parameters<typeof keyNumber>[0], string][] = [
    ["eyes", "vision.summary"], ["ears", "speech.heard"], ["nerves", "chat.message"], ["thinking", "brain.say"], ["attention", "attention.focus"],
  ];
  for (const [id, type] of cases) {
    const log = logged([
      [type, {}, now - 6 * MIN], // too old
      [type, {}, now - 4 * MIN], [type, {}, now - 1000], [type, {}, now],
      [type, {}, now - 1000, true], // replay: never counted
      ["something.else", {}, now],
    ]);
    assert.match(keyNumber(id, inputs({ now, log })), /(^|\D)3(\D|$)/, `${id} counts 3 ${type}`);
  }
  assert.match(keyNumber("eyes", inputs({ now })), /(^|\D)0(\D|$)/, "a page that has just loaded shows 0");
});

// @spec DASH-BODY-007, DASH-BODY-039
test("Mouth counts the distinct line ids with a voice.playing in the last 5 min", () => {
  const now = 10 * MIN;
  const log = logged([
    ["voice.playing", { id: "a", seq: 0, sink: "discord" }, now - MIN],
    ["voice.playing", { id: "a", seq: 1, sink: "discord" }, now - MIN],
    ["voice.playing", { id: "a", seq: 0, sink: "dashboard" }, now - MIN],
    ["voice.playing", { id: "b", seq: 0, sink: "discord" }, now - 2 * MIN],
    ["voice.playing", { id: "c", seq: 0, sink: "discord" }, now - 6 * MIN],
    ["voice.playing", { id: "d", seq: 0, sink: "discord" }, now, true],
    ["voice.utterance", { id: "e", seq: 0 }, now],
  ]);
  assert.match(keyNumber("mouth", inputs({ now, log })), /(^|\D)2(\D|$)/);
});

// @spec DASH-BODY-007, DASH-BODY-039
test("Spine shows the live events of the last 10 s divided by 10, as events per second", () => {
  const now = 10 * MIN;
  const entries: [string, Record<string, unknown>, number, boolean?][] = [];
  for (let i = 0; i < 12; i++) entries.push(["chat.message", {}, now - i * 500]); // 12 within 10 s
  entries.push(["chat.message", {}, now - 11_000]); // too old
  for (let i = 0; i < 5; i++) entries.push(["brain.say", {}, now, true]); // replay
  const text = keyNumber("spine", inputs({ now, log: logged(entries) }));
  assert.match(text, /1\.2/);
  assert.match(text, /\/\s?s|per second/i);
});

// @spec DASH-BODY-007
test("Brain shows the lobes whose status is ok out of the lobes that have a status", () => {
  assert.match(keyNumber("brain", inputs()), /6\D+6/);
  assert.match(keyNumber("brain", inputs({ services: allUp({ affect: "down", memory: "degraded" }) })), /4\D+6/);
  assert.match(keyNumber("brain", inputs({ services: allUp({ cortex: "down" }) })), /3\D+6/, "cortex down takes Thinking, Persona and Short-term memory with it");
});

// @spec DASH-BODY-007, DASH-BODY-042
test("Mood shows the latest affect.state's valence to two decimals with its mood word, and a dash before one is seen", () => {
  assert.match(keyNumber("mood", inputs()), DASH);
  const text = keyNumber("mood", inputs({ latest: { "affect.state": ev("affect.state", { valence: 0.456, arousal: 0.2, mood: "happy" }) } }));
  assert.match(text, /0\.46/);
  assert.match(text, /happy/);
  assert.match(keyNumber("mood", inputs({ latest: { "affect.state": ev("affect.state", { valence: -0.3, arousal: 0.2, mood: "sad" }) } })), /-0\.30/);
});

// @spec DASH-BODY-007, DASH-BODY-042
test("Persona shows how long ago the latest reload_personality was, in plain words, and a dash before one is seen", () => {
  const now = 10 * MIN;
  assert.match(keyNumber("persona", inputs({ now })), DASH);
  const reload = ev("control", { cmd: "reload_personality" }, now - 3 * MIN - 5000);
  assert.equal(keyNumber("persona", inputs({ now, lastReload: reload })), `last reloaded ${agoWords(3 * MIN + 5000)} ago`);
  assert.equal(keyNumber("persona", inputs({ now, lastReload: { ...reload, replay: true } })), `last reloaded ${agoWords(3 * MIN + 5000)} ago`, "a replayed reload counts");
});

// @spec DASH-BODY-007, DASH-BODY-042
test("Short-term memory shows the brain.working_memory_events setting, and a dash until it is read", () => {
  assert.match(keyNumber("short-term-memory", inputs()), DASH);
  assert.match(keyNumber("short-term-memory", inputs({ workingMemoryEvents: 24 })), /(^|\D)24(\D|$)/);
});

// @spec DASH-BODY-007, DASH-BODY-041, DASH-BODY-042
test("Long-term memory shows the viewer count, 'locked' on a 401, and a dash before the answer or on another failure", () => {
  assert.match(keyNumber("long-term-memory", inputs({ viewers: 17 })), /(^|\D)17(\D|$)/);
  assert.match(keyNumber("long-term-memory", inputs({ viewers: "locked" })), /^locked$/i);
  assert.match(keyNumber("long-term-memory", inputs({ viewers: "failed" })), DASH);
  assert.match(keyNumber("long-term-memory", inputs()), DASH);
});

// @spec DASH-BODY-047
test("Mouth does not count a line whose voice.playing is a preview", () => {
  const now = 10 * MIN;
  const log = logged([
    ["voice.playing", { id: "p", seq: 0, sink: "dashboard", preview: true }, now - MIN],
    ["voice.playing", { id: "a", seq: 0, sink: "discord" }, now - MIN],
  ]);
  assert.equal(keyNumber("mouth", inputs({ now, log })), "1 line in 5 min");
});
