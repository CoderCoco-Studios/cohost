// The event flow: `flowRoute(event)`, the one pure function that turns a bus event into a packet's route or a pulse in
// place (design: The Body page, Event flow).
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { arrival, createMouthSpeaking, flowRoute, lineIdOf, type Flow } from "../../ui/src/screens/body/flow";

const ev = (type: string, data: Record<string, unknown> = {}) => ({ type, data });

function route(flow: Flow | null, what: string): { path: readonly string[]; target: string; category: string } {
  assert.ok(flow, `${what} draws something`);
  assert.equal(flow.kind, "route", `${what} is a route`);
  return flow as Extract<Flow, { kind: "route" }>;
}
function pulse(flow: Flow | null, what: string): { part: string; category: string } {
  assert.ok(flow, `${what} draws something`);
  assert.equal(flow.kind, "pulse", `${what} is a pulse in place`);
  return flow as Extract<Flow, { kind: "pulse" }>;
}
const assertRoute = (type: string, path: string[], target: string, data: Record<string, unknown> = {}) => {
  const r = route(flowRoute(ev(type, data)), type);
  assert.deepEqual(r.path, path, `${type} path`);
  assert.equal(r.target, target, `${type} target`);
};
/** A route that stays inside one part: every point of its path is that part. */
const assertWithin = (type: string, partId: string) => {
  const r = route(flowRoute(ev(type)), type);
  assert.ok(r.path.length > 0, `${type} has a path`);
  assert.deepEqual([...new Set(r.path)], [partId], `${type} stays within ${partId}`);
  assert.equal(r.target, partId, `${type} target`);
};

// @spec DASH-BODY-FLOW-002
test("senses: chat.message runs Nerves, Spine, Attention; speech and vision run from their organ to Attention; chat.removed stays in Nerves", () => {
  assertRoute("chat.message", ["nerves", "spine", "attention"], "attention");
  for (const t of ["speech.partial", "speech.early", "speech.retracted", "speech.heard"]) assertRoute(t, ["ears", "attention"], "attention");
  assertRoute("vision.summary", ["eyes", "attention"], "attention");
  assertWithin("chat.removed", "nerves");
});

// @spec DASH-BODY-FLOW-003
test("thought: focus to Thinking, recall to and from Long-term memory, lines to Mouth, tool events within Thinking", () => {
  assertRoute("attention.focus", ["attention", "thinking"], "thinking");
  assertRoute("memory.recall.request", ["thinking", "long-term-memory"], "long-term-memory");
  assertRoute("memory.recall.reply", ["long-term-memory", "thinking"], "thinking");
  assertRoute("brain.say", ["thinking", "mouth"], "mouth");
  assertRoute("brain.clause", ["thinking", "mouth"], "mouth");
  for (const t of ["tool.request", "tool.confirm", "tool.answer", "tool.result", "tool.timer"]) assertWithin(t, "thinking");
});

// @spec DASH-BODY-FLOW-004
test("voice: voice.utterance stays in Mouth; playing, done and failed leave Mouth out through Nerves", () => {
  assertWithin("voice.utterance", "mouth");
  for (const t of ["voice.playing", "voice.done", "voice.failed"]) {
    const r = route(flowRoute(ev(t, { id: "l1", seq: 0, sink: "discord" })), t);
    assert.equal(r.path[0], "mouth", `${t} starts in Mouth`);
    assert.ok(r.path.indexOf("nerves") > 0, `${t} goes out through Nerves`);
    assert.equal(r.target, "nerves", `${t} arrives at Nerves`);
  }
});

// @spec DASH-BODY-FLOW-005
test("affect.state comes to Mood from the part its cause names, by prefix; any other cause, or none, pulses Mood in place", () => {
  const affect = (cause: string) => ({ valence: 0.2, arousal: 0.3, mood: "happy", cause });
  assertRoute("affect.state", ["thinking", "mood"], "mood", affect("said: hello there"));
  assertRoute("affect.state", ["thinking", "mood"], "mood", affect("said:no space"));
  assertRoute("affect.state", ["eyes", "mood"], "mood", affect("screen changed"));
  assertRoute("affect.state", ["eyes", "mood"], "mood", affect("screen changed again"));
  assertRoute("affect.state", ["nerves", "mood"], "mood", affect("sub: ada"));
  for (const cause of [undefined, "", "drift", "Sub: ada", "Said: hi", " said: hi"]) {
    const p = pulse(flowRoute(ev("affect.state", { valence: 0, arousal: 0, mood: "neutral", ...(cause === undefined ? {} : { cause }) })), `cause ${String(cause)}`);
    assert.equal(p.part, "mood");
  }
});

// @spec DASH-BODY-FLOW-006
test("control enters at the Dashboard point to Spine, and goes on to Persona, Short-term memory or Thinking by its cmd", () => {
  assertRoute("control", ["dashboard", "spine"], "spine", { cmd: "mute" });
  assertRoute("control", ["dashboard", "spine"], "spine", { cmd: "set_routing", target: "mouth" });
  assertRoute("control", ["dashboard", "spine", "persona"], "persona", { cmd: "reload_personality" });
  assertRoute("control", ["dashboard", "spine", "short-term-memory"], "short-term-memory", { cmd: "forget_context" });
  assertRoute("control", ["dashboard", "spine", "thinking"], "thinking", { cmd: "say", text: "hi" });
});

// @spec DASH-BODY-FLOW-007
test("tracked but unrouted types pulse their part in place, with no path", () => {
  const cases: [string, string][] = [
    ["brain.status", "thinking"], ["avatar.state", "mouth"], ["voice.stop", "mouth"], ["attention.resolve", "attention"],
    ["inject.request", "spine"], ["inject.result", "spine"], ["service.lifecycle", "spine"],
  ];
  for (const [type, partId] of cases) {
    const p = pulse(flowRoute(ev(type)), type);
    assert.equal(p.part, partId, type);
    assert.equal("path" in p, false, `${type} has no path`);
  }
});

// @spec DASH-BODY-FLOW-007
test("every other type draws nothing", () => {
  for (const t of ["memory.viewer", "tool.catalog", "service.heartbeat", "memory.notes.request", "memory.viewers.reply", "something.new", ""]) {
    assert.equal(flowRoute(ev(t)), null, t);
  }
});

// @spec DASH-BODY-FLOW-019
test("each route and pulse carries its event type's category", () => {
  const cat = (type: string, data: Record<string, unknown> = {}) => flowRoute(ev(type, data))?.category;
  for (const t of ["chat.message", "chat.removed", "speech.partial", "speech.early", "speech.retracted", "speech.heard", "vision.summary"]) assert.equal(cat(t), "sense", t);
  for (const t of ["attention.focus", "attention.resolve", "memory.recall.request", "memory.recall.reply", "brain.say", "brain.clause", "brain.status", "tool.request", "tool.confirm", "tool.answer", "tool.result", "tool.timer"]) {
    assert.equal(cat(t), "thought", t);
  }
  assert.equal(cat("affect.state", { cause: "said: x" }), "thought", "affect.state routed");
  assert.equal(cat("affect.state", {}), "thought", "affect.state pulsed");
  for (const t of ["voice.utterance", "voice.playing", "voice.done", "voice.failed", "voice.stop", "avatar.state"]) assert.equal(cat(t), "voice", t);
  for (const [t, d] of [["control", { cmd: "mute" }], ["control", { cmd: "say" }], ["inject.request", {}], ["inject.result", {}], ["service.lifecycle", {}]] as const) {
    assert.equal(cat(t, d), "control", `${t} ${JSON.stringify(d)}`);
  }
});

// @spec DASH-BODY-FLOW-001, DASH-BODY-FLOW-008
test("flowRoute is a pure function of the event: the same event gives the same answer, it reads and sends nothing", () => {
  const realFetch = globalThis.fetch;
  let fetched = 0;
  globalThis.fetch = (async () => { fetched++; return new Response(""); }) as typeof fetch;
  try {
    const events = [
      ev("chat.message", { user: "ada", text: "hi" }), ev("control", { cmd: "reload_personality" }), ev("affect.state", { cause: "sub: x" }),
      ev("brain.status", { state: "idle" }), ev("tool.catalog"), ev("voice.failed", { id: "l", seq: 0, sink: "discord", reason: "x" }),
    ];
    const first = events.map((e) => flowRoute(e));
    const frozen = JSON.stringify(events);
    assert.deepEqual(events.map((e) => flowRoute(structuredClone(e))), first);
    assert.equal(JSON.stringify(events), frozen, "the event is not changed");
    assert.ok(first.some((f) => f !== null), "it routes something");
    assert.equal(fetched, 0);
  } finally { globalThis.fetch = realFetch; }
});

// @spec DASH-BODY-FLOW-001
test("a malformed event never throws: data that is missing or not an object is routed by its type alone", () => {
  for (const data of [undefined, null, 3, "x", []]) {
    assert.doesNotThrow(() => flowRoute({ type: "control", data }));
    assert.doesNotThrow(() => flowRoute({ type: "affect.state", data }));
  }
  const r = route(flowRoute({ type: "control", data: null }), "control with null data");
  assert.deepEqual(r.path, ["dashboard", "spine"]);
});

// @spec DASH-BODY-FLOW-009
test("an arriving packet pulses and flashes its target only; the part it left never flashes", () => {
  assert.deepEqual(arrival(flowRoute(ev("speech.heard"))!), { pulse: "attention", flash: "attention" });
  assert.deepEqual(arrival(flowRoute(ev("vision.summary"))!), { pulse: "attention", flash: "attention" });
  assert.deepEqual(arrival(flowRoute(ev("chat.message"))!), { pulse: "attention", flash: "attention" });
  assert.deepEqual(arrival(flowRoute(ev("brain.say"))!), { pulse: "mouth", flash: "mouth" });
  assert.deepEqual(arrival(flowRoute(ev("affect.state", { cause: "screen changed" }))!), { pulse: "mood", flash: "mood" }, "from Eyes: Mood flashes, Eyes does not");
  assert.deepEqual(arrival(flowRoute(ev("brain.status"))!), { pulse: "thinking", flash: "thinking" });
});

// @spec DASH-BODY-FLOW-011
test("the line id of brain.say, brain.clause and the voice.* events is their id; any other type names no line", () => {
  for (const t of ["brain.say", "brain.clause", "voice.utterance", "voice.playing", "voice.done", "voice.failed"]) assert.equal(lineIdOf(ev(t, { id: "line-7", seq: 0 })), "line-7", t);
  for (const t of ["chat.message", "tool.request", "inject.result", "memory.recall.request", "attention.focus"]) assert.equal(lineIdOf(ev(t, { id: "x-1" })), undefined, t);
  assert.equal(lineIdOf(ev("brain.say", {})), undefined, "a line event without an id");
});

// @spec DASH-BODY-FLOW-010
test("a streamed line speaks until it is closed and the sink has finished its clause through", () => {
  const m = createMouthSpeaking();
  assert.equal(m.speaking(0), false);
  m.apply(ev("brain.say", { id: "a", text: "One.", more: true }), 0);
  m.apply(ev("voice.utterance", { id: "a", seq: 0 }), 0);
  assert.equal(m.speaking(0), false, "audio ready is not speaking");
  m.apply(ev("voice.playing", { id: "a", seq: 0, sink: "discord" }), 10);
  assert.equal(m.speaking(10), true);
  m.apply(ev("voice.done", { id: "a", seq: 0, sink: "discord" }), 20);
  assert.equal(m.speaking(20), true, "the line is not closed: more clauses may come");
  m.apply(ev("brain.clause", { id: "a", seq: 1, text: "Two." }), 30);
  m.apply(ev("voice.playing", { id: "a", seq: 1, sink: "discord" }), 40);
  m.apply(ev("brain.clause", { id: "a", seq: 2, text: "", last: true, through: 1 }), 50);
  assert.equal(m.speaking(50), true, "closed, but clause 1 is still playing");
  m.apply(ev("voice.done", { id: "a", seq: 1, sink: "discord" }), 60);
  assert.equal(m.speaking(60), false, "clause through finished on the sink: the line ended, with no final flag");
});

// @spec DASH-BODY-FLOW-010
test("a line also ends when it closes after its clause through already finished, and an operator line ends with its one clause", () => {
  const m = createMouthSpeaking();
  m.apply(ev("brain.say", { id: "s", text: "One.", more: true }), 0);
  m.apply(ev("voice.playing", { id: "s", seq: 0, sink: "mouth" }), 0);
  m.apply(ev("voice.done", { id: "s", seq: 0, sink: "mouth" }), 5);
  assert.equal(m.speaking(5), true);
  m.apply(ev("brain.clause", { id: "s", seq: 1, text: "", last: true, through: 0 }), 6);
  assert.equal(m.speaking(6), false, "closed with through 0, already finished");

  m.apply(ev("brain.say", { id: "op", text: "Be right back.", reason: "operator" }), 10);
  m.apply(ev("voice.playing", { id: "op", seq: 0, sink: "dashboard" }), 11);
  assert.equal(m.speaking(11), true);
  m.apply(ev("voice.done", { id: "op", seq: 0, sink: "dashboard" }), 12);
  assert.equal(m.speaking(12), false, "a line that is not streamed is one clause");
});

// @spec DASH-BODY-FLOW-010
test("final, interrupted and voice.stop end a line on a sink; a line with no activity for 300 s expires", () => {
  const m = createMouthSpeaking();
  m.apply(ev("brain.say", { id: "b", text: "x", more: true }), 0);
  m.apply(ev("voice.playing", { id: "b", seq: 0, sink: "dashboard" }), 0);
  m.apply(ev("voice.playing", { id: "b", seq: 0, sink: "discord" }), 0);
  m.apply(ev("voice.done", { id: "b", seq: 0, sink: "discord", final: true }), 1);
  assert.equal(m.speaking(1), true, "a final on one sink does not end the line on another");
  m.apply(ev("voice.done", { id: "b", seq: 0, sink: "dashboard", interrupted: true }), 2);
  assert.equal(m.speaking(2), false, "an interrupted clause ends it");

  m.apply(ev("brain.say", { id: "c", text: "x", more: true }), 10);
  m.apply(ev("voice.playing", { id: "c", seq: 0, sink: "discord" }), 10);
  m.apply(ev("voice.stop", { reason: "barge-in", ids: ["other"] }), 11);
  assert.equal(m.speaking(11), true, "a stop naming other lines leaves it");
  m.apply(ev("voice.stop", { reason: "barge-in" }), 12);
  assert.equal(m.speaking(12), false, "a stop naming no line covers every line");

  m.apply(ev("brain.say", { id: "d", text: "x", more: true }), 1000);
  m.apply(ev("voice.playing", { id: "d", seq: 0, sink: "discord" }), 1000);
  assert.equal(m.speaking(1000 + 299_999), true);
  assert.equal(m.speaking(1000 + 300_000), false, "300 s without activity ends the line");
});