// The Body page's part map: every part's name, hash, status units and owned event types, defined in one module (design:
// The Body page, Parts).
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { LOBES, ORGANS, PARTS, ownerOf, part, partByHash, type PartId } from "../../ui/src/screens/body/parts";

const ev = (type: string, data: Record<string, unknown> = {}) => ({ type, data });
const units = (id: PartId) => [...(part(id)?.units ?? [])].toSorted();
const types = (id: PartId) => [...(part(id)?.types ?? [])].toSorted();

// @spec DASH-BODY-002, DASH-BODY-004
test("the map defines six organs and six lobes, in the order of the part hashes, each with its name and hash", () => {
  assert.deepEqual(ORGANS, ["eyes", "ears", "mouth", "spine", "nerves", "brain"]);
  assert.deepEqual(LOBES, ["thinking", "attention", "mood", "persona", "short-term-memory", "long-term-memory"]);
  assert.deepEqual(PARTS.map((p) => p.id), [...ORGANS, ...LOBES]);
  assert.deepEqual(PARTS.map((p) => [p.name, p.hash]), [
    ["Eyes", "#body/eyes"], ["Ears", "#body/ears"], ["Mouth", "#body/mouth"], ["Spine", "#body/spine"], ["Nerves", "#body/nerves"], ["Brain", "#body/brain"],
    ["Thinking", "#body/brain/thinking"], ["Attention", "#body/brain/attention"], ["Mood", "#body/brain/mood"], ["Persona", "#body/brain/persona"],
    ["Short-term memory", "#body/brain/short-term-memory"], ["Long-term memory", "#body/brain/long-term-memory"],
  ]);
  assert.deepEqual(PARTS.filter((p) => p.lobe).map((p) => p.id), LOBES);
});

// @spec DASH-BODY-004
test("each part hash finds its part, and nothing else does", () => {
  assert.equal(PARTS.length, 12);
  for (const p of PARTS) assert.equal(partByHash(p.hash)?.id, p.id, p.hash);
  for (const h of ["#body", "#body/", "#body/face", "#body/brain/hub", "#body/thinking", "#body/mood", "#services", "#body/brain/mood/x", ""]) {
    assert.equal(partByHash(h), undefined, h);
  }
});

// @spec DASH-BODY-027
test("Eyes: unit eyes, owns vision.summary", () => {
  assert.deepEqual(units("eyes"), ["eyes"]);
  assert.deepEqual(types("eyes"), ["vision.summary"]);
});

// @spec DASH-BODY-028
test("Ears: unit ears, owns speech.partial, speech.early, speech.retracted and speech.heard", () => {
  assert.deepEqual(units("ears"), ["ears"]);
  assert.deepEqual(types("ears"), ["speech.early", "speech.heard", "speech.partial", "speech.retracted"]);
});

// @spec DASH-BODY-029
test("Mouth: units voice, mouth and avatar, owns the voice.* events and avatar.state", () => {
  assert.deepEqual(units("mouth"), ["avatar", "mouth", "voice"]);
  assert.deepEqual(types("mouth"), ["avatar.state", "voice.done", "voice.failed", "voice.playing", "voice.stop", "voice.utterance"]);
});

// @spec DASH-BODY-030
test("Spine: no units, owns inject.request, inject.result and service.lifecycle", () => {
  assert.deepEqual(units("spine"), []);
  for (const t of ["inject.request", "inject.result", "service.lifecycle"]) assert.equal(ownerOf(ev(t)), "spine", t);
});

// @spec DASH-BODY-031
test("Nerves: units chat and connector-discord, owns chat.message and chat.removed", () => {
  assert.deepEqual(units("nerves"), ["chat", "connector-discord"]);
  assert.deepEqual(types("nerves"), ["chat.message", "chat.removed"]);
});

// @spec DASH-BODY-032
test("Brain: its units and types are its lobes' units and types", () => {
  const lobeUnits = [...new Set(LOBES.flatMap((l) => part(l)?.units ?? []))].toSorted();
  const lobeTypes = [...new Set(LOBES.flatMap((l) => part(l)?.types ?? []))].toSorted();
  assert.ok(lobeUnits.length > 0 && lobeTypes.length > 0, "the lobes define units and types");
  assert.deepEqual([...new Set(units("brain"))].toSorted(), lobeUnits);
  assert.deepEqual([...new Set(types("brain"))].toSorted(), lobeTypes);
});

// @spec DASH-BODY-033
test("Thinking: units cortex and tools, owns brain.say, brain.clause, brain.status, the tool events and the say control", () => {
  assert.deepEqual(units("thinking"), ["cortex", "tools"]);
  for (const t of ["brain.say", "brain.clause", "brain.status", "tool.request", "tool.confirm", "tool.answer", "tool.result", "tool.timer"]) {
    assert.equal(ownerOf(ev(t)), "thinking", t);
  }
  assert.equal(ownerOf(ev("control", { cmd: "say", text: "hi" })), "thinking");
});

// @spec DASH-BODY-034
test("Attention: unit salience, owns attention.focus and attention.resolve", () => {
  assert.deepEqual(units("attention"), ["salience"]);
  assert.deepEqual(types("attention"), ["attention.focus", "attention.resolve"]);
});

// @spec DASH-BODY-035
test("Mood: unit affect, owns affect.state", () => {
  assert.deepEqual(units("mood"), ["affect"]);
  assert.deepEqual(types("mood"), ["affect.state"]);
});

// @spec DASH-BODY-036
test("Persona: unit cortex, owns the reload_personality control", () => {
  assert.deepEqual(units("persona"), ["cortex"]);
  assert.equal(ownerOf(ev("control", { cmd: "reload_personality" })), "persona");
});

// @spec DASH-BODY-037
test("Short-term memory: unit cortex, owns the forget_context control", () => {
  assert.deepEqual(units("short-term-memory"), ["cortex"]);
  assert.equal(ownerOf(ev("control", { cmd: "forget_context" })), "short-term-memory");
});

// @spec DASH-BODY-038
test("Long-term memory: unit memory, owns memory.recall.request and memory.recall.reply", () => {
  assert.deepEqual(units("long-term-memory"), ["memory"]);
  assert.deepEqual(types("long-term-memory"), ["memory.recall.reply", "memory.recall.request"]);
});

// @spec DASH-BODY-002
test("every type a part's list names is owned by that part (a lobe, never the Brain itself)", () => {
  assert.equal(PARTS.length, 12);
  for (const p of PARTS.filter((x) => x.id !== "brain")) {
    for (const t of p.types) {
      const [type, cmd] = t.startsWith("control:") ? ["control", t.slice("control:".length)] : [t, undefined];
      assert.equal(ownerOf(ev(type, cmd ? { cmd } : {})), p.id, t);
    }
  }
});

// @spec DASH-BODY-003, DASH-BODY-030
test("the Spine is the default: every unnamed type, and every control other than say, reload_personality and forget_context", () => {
  for (const t of ["memory.viewer", "tool.catalog", "something.new", "service.heartbeat", "memory.notes.request"]) assert.equal(ownerOf(ev(t)), "spine", t);
  for (const cmd of ["mute", "unmute", "pause", "resume", "set_routing", "bogus"]) assert.equal(ownerOf(ev("control", { cmd })), "spine", cmd);
  assert.equal(ownerOf(ev("control")), "spine", "a control with no cmd");
  assert.equal(ownerOf({ type: "control", data: null }), "spine", "a control with no data");
});
