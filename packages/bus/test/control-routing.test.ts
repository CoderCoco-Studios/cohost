import { test } from "node:test";
import assert from "node:assert/strict";
import { EventPayloads } from "../src/index.js";

const control = EventPayloads.control;

// @spec BUS-EVT-004
test("control accepts set_routing with a routing map of enabled and gain_db (-40 to 12) per output, and rejects a malformed one", () => {
  assert.ok(control.safeParse({ cmd: "set_routing", target: "mouth", routing: { discord: { enabled: false, gain_db: -6 }, dryrun: { enabled: true } } }).success);
  assert.ok(control.safeParse({ cmd: "set_routing", routing: {} }).success);
  assert.ok(control.safeParse({ cmd: "mute" }).success, "routing stays optional");
  for (const routing of [{ discord: { enabled: "yes" } }, { discord: { gain_db: 13 } }, { discord: { gain_db: -41 } }, { discord: { gain_db: "x" } }, { discord: { volume: 1 } }, [], "x"]) {
    assert.equal(control.safeParse({ cmd: "set_routing", routing }).success, false, JSON.stringify(routing));
  }
});

// @spec BUS-EVT-062
test("control accepts an optional id that is a UUID version 4, in either case, keeps it unchanged, and rejects any other id", () => {
  const id = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
  assert.deepEqual(control.parse({ cmd: "say", text: "hi", id }), { cmd: "say", text: "hi", id });
  assert.equal(control.parse({ cmd: "say", text: "hi", id: id.toUpperCase() }).id, id.toUpperCase(), "kept unchanged, never lower-cased");
  assert.equal("id" in control.parse({ cmd: "say", text: "hi" }), false, "absent when the publisher omitted it");
  for (const bad of [
    "1b4e28ba-2fa1-11d2-883f-0016d3cca427", // version 1
    "1b4e28ba-2fa1-41d2-c83f-0016d3cca427", // variant c
    "00000000-0000-0000-0000-000000000000",
    "{1b4e28ba-2fa1-41d2-883f-0016d3cca427}",
    "1b4e28ba2fa141d2883f0016d3cca427",
    "",
    "line-1",
    42,
    null,
  ]) {
    assert.equal(control.safeParse({ cmd: "say", text: "hi", id: bad }).success, false, JSON.stringify(bad));
  }
});

// @spec BUS-EVT-063
test("control and brain.say accept an optional voice (a non-empty string) and speed (0.25 to 4), keep each unchanged, and reject any other", () => {
  const say = EventPayloads["brain.say"];
  const base = { control: { cmd: "say", text: "hi" }, "brain.say": { id: "l1", text: "hi", emotion: "neutral" } } as const;
  for (const [name, schema] of [["control", control], ["brain.say", say]] as const) {
    const b = base[name];
    for (const voice of ["af_heart", "af_bella(2)+af_sky", "nova", "https://example.com/v.wav"]) {
      assert.equal((schema.parse({ ...b, voice }) as { voice?: string }).voice, voice, `${name} voice ${voice}`);
    }
    for (const speed of [0.25, 1, 1.05, 4]) {
      assert.equal((schema.parse({ ...b, speed }) as { speed?: number }).speed, speed, `${name} speed ${speed}`);
    }
    const plain = schema.parse(b) as Record<string, unknown>;
    assert.equal("voice" in plain, false, `${name}: voice absent when omitted`);
    assert.equal("speed" in plain, false, `${name}: speed absent when omitted`);
    for (const voice of ["", 3, null, ["af_heart"]]) assert.equal(schema.safeParse({ ...b, voice }).success, false, `${name} voice ${JSON.stringify(voice)}`);
    for (const speed of [0.24, 4.01, 0, -1, Number.NaN, Number.POSITIVE_INFINITY, "1", null]) assert.equal(schema.safeParse({ ...b, speed }).success, false, `${name} speed ${String(speed)}`);
  }
});

// @spec BUS-EVT-064, BUS-EVT-023
test("control, brain.say, voice.utterance, voice.playing, voice.done and voice.failed accept an optional preview (the literal true), keep it, and reject any other value", () => {
  const utt = { id: "l1", seq: 0, text: "hi", emotion: "neutral", durationMs: 10, envelopeHz: 30, envelope: [0], audioUrl: "/audio/l1-0.wav", sampleRate: 24000 };
  const bases: Record<string, Record<string, unknown>> = {
    control: { cmd: "say", text: "hi", route: ["dashboard"] },
    "brain.say": { id: "l1", text: "hi", emotion: "neutral", route: ["dashboard"] },
    "voice.utterance": { ...utt, route: ["dashboard"] },
    "voice.playing": { id: "l1", seq: 0, sink: "dashboard" },
    "voice.done": { id: "l1", seq: 0, sink: "dashboard", final: true },
    "voice.failed": { id: "l1", seq: 0, sink: "discord", reason: "x" },
  };
  for (const [type, base] of Object.entries(bases)) {
    const schema = EventPayloads[type as keyof typeof EventPayloads];
    const parsed = schema.parse({ ...base, preview: true }) as Record<string, unknown>;
    assert.equal(parsed.preview, true, `${type}: preview kept`);
    if ("route" in base) assert.deepEqual(parsed.route, ["dashboard"], `${type}: the dashboard route kept`);
    assert.equal("preview" in (schema.parse(base) as Record<string, unknown>), false, `${type}: preview absent when omitted`);
    for (const bad of [false, "true", 1, null]) assert.equal(schema.safeParse({ ...base, preview: bad }).success, false, `${type} preview ${JSON.stringify(bad)}`);
  }
});
