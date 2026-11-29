// The Body page's feed: which rows each scope shows (overview, a lab, the Brain lab, the Spine lab) and the words of the
// body-output rows (design: The Body page, The feed).
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { FEED_TYPES } from "../../ui/src/state/feed";
import { rowText } from "../../ui/src/screens/body/feedRows";
import { LAB_TYPES, inScope, plainLine } from "../../ui/src/screens/body/feedScope";
import { LOBES, PARTS, type PartId } from "../../ui/src/screens/body/parts";
import type { FeedEvent } from "../../ui/src/state/types";

const RENDERED = [
  "chat.message", "brain.say", "vision.summary", "speech.heard", "brain.status", "control", "service.lifecycle", "inject.request", "inject.result",
  "voice.utterance", "voice.playing", "voice.done", "voice.failed", "tool.request", "tool.result", "tool.timer",
];
const LAB_ONLY: Partial<Record<PartId, string[]>> = {
  ears: ["speech.partial", "speech.early", "speech.retracted"],
  nerves: ["chat.removed"],
  thinking: ["tool.answer"],
  attention: ["attention.focus", "attention.resolve"],
  mood: ["affect.state"],
  "long-term-memory": ["memory.recall.request", "memory.recall.reply"],
};
const ev = (type: string, data: Record<string, unknown> = {}): FeedEvent => ({ id: `${type}-1`, type, ts: 1, source: "t", data });
const control = (cmd: string) => ev("control", { cmd });
const shown = (scope: Parameters<typeof inScope>[0], types: string[]) => types.filter((t) => inScope(scope, ev(t)));

// @spec DASH-SHELL-UI-002
test("the rendered types are the sixteen of the feed, voice.failed among them", () => {
  assert.deepEqual([...FEED_TYPES].toSorted(), [...RENDERED].toSorted());
});

// @spec DASH-BODY-021
test("the lab-only types are the part-internal types each lab adds", () => {
  for (const [id, types] of Object.entries(LAB_ONLY)) assert.deepEqual([...(LAB_TYPES[id as PartId] ?? [])].toSorted(), [...types].toSorted(), id);
  for (const id of ["eyes", "mouth", "spine", "persona", "short-term-memory"] as const) assert.deepEqual(LAB_TYPES[id] ?? [], [], id);
});

// @spec DASH-BODY-019, DASH-SHELL-UI-002
test("the overview shows every rendered type and none of the lab-only ones", () => {
  assert.deepEqual(shown("overview", RENDERED), RENDERED);
  for (const cmd of ["mute", "say", "reload_personality", "forget_context"]) assert.equal(inScope("overview", control(cmd)), true, cmd);
  const labOnly = Object.values(LAB_ONLY).flat();
  assert.deepEqual(shown("overview", labOnly), []);
  for (const t of ["brain.clause", "avatar.state", "voice.stop", "tool.confirm", "tool.catalog", "service.heartbeat", "memory.viewer"]) assert.equal(inScope("overview", ev(t)), false, t);
});

// @spec DASH-BODY-020, DASH-BODY-021
test("an organ's lab shows only the rendered types the part map gives it, plus its lab-only types", () => {
  assert.deepEqual(shown("eyes", [...RENDERED, ...Object.values(LAB_ONLY).flat()]), ["vision.summary"]);
  assert.deepEqual(shown("ears", [...RENDERED, ...Object.values(LAB_ONLY).flat()]).toSorted(), ["speech.early", "speech.heard", "speech.partial", "speech.retracted"]);
  assert.deepEqual(shown("mouth", [...RENDERED, ...Object.values(LAB_ONLY).flat(), "voice.stop", "avatar.state"]).toSorted(), ["voice.done", "voice.failed", "voice.playing", "voice.utterance"]);
  assert.deepEqual(shown("nerves", [...RENDERED, ...Object.values(LAB_ONLY).flat()]).toSorted(), ["chat.message", "chat.removed"]);
  for (const cmd of ["mute", "say", "reload_personality"]) assert.equal(inScope("eyes", control(cmd)), false, cmd);
});

// @spec DASH-BODY-020, DASH-BODY-021
test("a lobe's lab shows its own rows: Thinking the say control but no other, Persona and Short-term memory their control", () => {
  const all = [...RENDERED, ...Object.values(LAB_ONLY).flat()].filter((t) => t !== "control");
  assert.deepEqual(shown("thinking", all).toSorted(), ["brain.say", "brain.status", "tool.answer", "tool.request", "tool.result", "tool.timer"]);
  assert.equal(inScope("thinking", control("say")), true);
  assert.equal(inScope("thinking", control("mute")), false);
  assert.deepEqual(shown("attention", all).toSorted(), ["attention.focus", "attention.resolve"]);
  assert.deepEqual(shown("mood", all), ["affect.state"]);
  assert.deepEqual(shown("long-term-memory", all).toSorted(), ["memory.recall.reply", "memory.recall.request"]);
  assert.deepEqual(shown("persona", all), []);
  assert.equal(inScope("persona", control("reload_personality")), true);
  assert.equal(inScope("persona", control("forget_context")), false);
  assert.deepEqual(shown("short-term-memory", all), []);
  assert.equal(inScope("short-term-memory", control("forget_context")), true);
  assert.equal(inScope("short-term-memory", control("say")), false);
});

// @spec DASH-BODY-022
test("the Brain lab's feed is the union of its six lobes' feeds", () => {
  const candidates = [...RENDERED, ...Object.values(LAB_ONLY).flat()].map((t) => ev(t));
  const controls = ["mute", "unmute", "say", "reload_personality", "forget_context", "pause"].map(control);
  for (const e of [...candidates, ...controls]) {
    const union = LOBES.some((l) => inScope(l, e));
    assert.equal(inScope("brain", e), union, `${e.type} ${JSON.stringify(e.data)}`);
  }
  assert.equal(inScope("brain", ev("affect.state")), true);
  assert.equal(inScope("brain", ev("vision.summary")), false);
});

// @spec DASH-BODY-023
test("the Spine lab's feed is unscoped: every rendered type and every lab-only type, each with a plain-language line", () => {
  assert.deepEqual(shown("spine", RENDERED), RENDERED);
  const labOnly = Object.values(LAB_ONLY).flat();
  assert.deepEqual(shown("spine", labOnly), labOnly);
  for (const cmd of ["mute", "say", "reload_personality", "forget_context"]) assert.equal(inScope("spine", control(cmd)), true, cmd);
  for (const t of [...RENDERED, ...labOnly]) assert.ok(plainLine(ev(t)).trim().length > 0, `${t} has a plain-language line`);
  assert.notEqual(plainLine(ev("chat.message")), plainLine(ev("voice.utterance")), "the line says what the event is");
});

// @spec DASH-BODY-020
test("every part's lab feed reads its part's types from the part map", () => {
  assert.equal(PARTS.length, 12);
  for (const p of PARTS.filter((x) => !["spine", "brain"].includes(x.id))) {
    for (const t of p.types.filter((x) => RENDERED.includes(x))) assert.equal(inScope(p.id, ev(t)), true, `${p.id} ${t}`);
  }
});

// @spec DASH-BODY-024
test("a voice.utterance row names the clause from 1 and gives the clip as a length, never as a delay", () => {
  const text = rowText(ev("voice.utterance", { id: "l1", seq: 1, text: "hello", durationMs: 1800 }));
  assert.equal(text, "clause 2 ready, 1.8 s of audio");
  assert.equal(rowText(ev("voice.utterance", { id: "l1", seq: 0, text: "hello", durationMs: 1234.4 })), "clause 1 ready, 1.2 s of audio");
  assert.doesNotMatch(text, /ms|delay|after/);
});

// @spec DASH-BODY-025
test("voice.playing names the clause and its sink; voice.done also says in words whether it was the last clause or interrupted", () => {
  const playing = rowText(ev("voice.playing", { id: "l1", seq: 0, sink: "discord" }));
  assert.match(playing, /\bclause 1\b/);
  assert.match(playing, /discord/);
  const plain = rowText(ev("voice.done", { id: "l1", seq: 0, sink: "discord" }));
  const last = rowText(ev("voice.done", { id: "l1", seq: 2, sink: "discord", final: true }));
  const cut = rowText(ev("voice.done", { id: "l1", seq: 1, sink: "dashboard", interrupted: true }));
  assert.match(plain, /\bclause 1\b/);
  assert.match(last, /\bclause 3\b/);
  assert.match(cut, /\bclause 2\b/);
  assert.match(plain, /discord/);
  assert.match(last, /last clause/i);
  assert.match(cut, /interrupted/i);
  assert.match(cut, /dashboard/);
  assert.doesNotMatch(plain, /last clause|interrupted/i);
});

// @spec DASH-BODY-026
test("a voice.failed row names the sink, the clause and the reason, and the fallback line's text when one was said", () => {
  const bare = rowText(ev("voice.failed", { id: "l1", seq: 0, sink: "discord", reason: "connection lost" }));
  assert.match(bare, /discord/);
  assert.match(bare, /\bclause 1\b/);
  assert.match(bare, /connection lost/);
  const withFallback = rowText(ev("voice.failed", { id: "l1", seq: 0, sink: "discord", reason: "connection lost", fallback: { clip: "brb.wav", text: "Be right back" } }));
  assert.match(withFallback, /Be right back/);
  assert.doesNotMatch(bare, /fallback/i);
});
