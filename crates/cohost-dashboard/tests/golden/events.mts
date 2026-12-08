// Records what the TypeScript bus does with payloads and stream entries, for the golden files the Rust event module is held to
// (DSRV-EVT-005 to DSRV-EVT-011):
//   events-cases.json    for every event type of `EventPayloads`, a corpus of payload texts and what the zod schema made of each:
//                        the JSON text of the parsed payload, or null when the schema refuses it.
//   envelope-cases.json  stream entries as the real `Bus.recent` reads them (the event, or null when it drops the entry) and
//                        publishes as the real `Bus.publish` writes them (the entry's fields, or null when it refuses).
// Run from a checkout with its dependencies and addons built, to rewrite the files:
//   pnpm exec tsx crates/cohost-dashboard/tests/golden/events.mts
// `services/dashboard/test/event-schemas-golden.test.ts` calls `generate()` and fails when the files differ from its output.
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Bus, EventPayloads } from "../../../../packages/bus/src/index.js";
import type { BusTransport, RawEntry } from "../../../../packages/bus/src/transport.js";

const here = dirname(fileURLToPath(import.meta.url));

/** A number or string written into a payload exactly as given, for what `JSON.stringify` cannot write (`-0`, `1e999`). */
class Raw { constructor(readonly text: string) {} }
type J = null | boolean | number | string | Raw | J[] | { [k: string]: J };

/** The payload text of a value: `JSON.stringify`'s, with each `Raw` written as it is. */
function render(v: J): string {
  if (v instanceof Raw) return v.text;
  if (Array.isArray(v)) return `[${v.map(render).join(",")}]`;
  if (v !== null && typeof v === "object") return `{${Object.entries(v).map(([k, x]) => `${JSON.stringify(k)}:${render(x)}`).join(",")}}`;
  return JSON.stringify(v);
}

// ---------------------------------------------------------------------------------------------------------------- seeds

const TIMING_FULL = { audioEndedAt: 1, heardAt: 2, capturedAt: 3, describedAt: 4, focusedAt: 5, llmStartedAt: 6, llmEndedAt: 7, criticEndedAt: 8, closedAt: 9, confirmedAt: 10, heldAt: 11, toolStartedAt: 12, toolEndedAt: 13 };
/** Every member of `Timing`, in the two seeds that carry it in full; the other seeds carry three of them, which the one schema shares. */
const TIMING_SMALL = { audioEndedAt: 1, capturedAt: 3, toolEndedAt: 13 };
const FOCUS_FULL = { kind: "chat", source: "s", who: "w", platform: "twitch", userId: "u1", speakerId: "d1", text: "hello", mention: true, eventId: "1-0" };
const FOCUS_MIN = { kind: "speech", text: "hello" };
const VIEWER_FULL = { user: "u", platform: "youtube", userId: "u1", speakerId: "d1" };
const UUID4 = "123e4567-e89b-42d3-a456-426614174000";
const TOOL_REQ = { id: "r1", tool: "get_time", arguments: { zone: "UTC", n: 1, nested: { a: [1, null, "x"] } }, origin: "speech", round: 1, listed: true, injected: true };
const CATALOG_SERVER = { name: "builtin", state: "ok", external: false, left_out: 0, detail: "d" };
const CATALOG_TOOL = { name: "get_time", description: "the time", parameters: { type: "object", properties: { a: { type: "string" } } }, label: "read", effect: "read", enabled: true, acts: false, chat: true, confirm: false, offered: true, server: "builtin", title: "Time", hash: "h", reason: "changed" };
const NOTE = { layer: "core", category: "general", text: "likes cats", hint: "h", strength: 0.5 };
const NOTES_VIEWER = { user: "u", platform: "discord", userId: "u1", speakerId: "d1", regular: true, msgCount: 3, notes: [NOTE] };

/** Valid payloads of each event type: the first is the fullest, each later one takes another branch or the minimum. */
const SEEDS: Record<string, J[]> = {
  "chat.message": [
    { platform: "twitch", user: "u", userId: "1", messageId: "m", text: "hi", isMod: true, isSub: true, mentionsCohost: true, injected: true, remember: true },
    { platform: "discord", user: "u", text: "hi" },
  ],
  "chat.removed": [
    { platform: "twitch", scope: "message", messageId: "m", userId: "u", reason: "r" },
    { platform: "youtube", scope: "user", userId: "u" },
    { platform: "discord", scope: "all" },
  ],
  "vision.summary": [{ text: "a game", changed: false, timing: TIMING_FULL, injected: true, remember: false }, { text: "a game" }],
  "speech.heard": [
    { speaker: "s", speakerId: "d", text: "t", durationMs: 12.5, timing: TIMING_SMALL, source: "http", utteranceId: "u", earlySeq: 2, earlySttMs: 30, earlyLate: true, injected: true, remember: true },
    { speaker: "s", text: "t", durationMs: 0 },
  ],
  "speech.partial": [{ speaker: "s", speakerId: "d", source: "dir", text: "t", utteranceId: "u", seq: 0, timing: TIMING_SMALL }, { speaker: "s", source: "dir", text: "t", utteranceId: "u", seq: 3 }],
  "speech.early": [{ speaker: "s", speakerId: "d", source: "dir", text: "t", utteranceId: "u", seq: 0, sttMs: 5, timing: TIMING_SMALL }, { speaker: "s", source: "dir", text: "t", utteranceId: "u", seq: 3, sttMs: 0 }],
  "speech.retracted": [{ speaker: "s", speakerId: "d", source: "dir", utteranceId: "u", seq: 1 }, { speaker: "s", source: "dir", utteranceId: "u", seq: 0 }],
  "brain.say": [
    { id: "l1", text: "hello", emotion: "happy", gesture: "wave", reason: "why", route: ["discord", "dryrun"], voice: "af_heart", speed: 1.5, preview: true, timing: TIMING_FULL, injected: true, remember: true, more: true, interjected: true },
    { id: "l1", text: "hello", emotion: "neutral" },
  ],
  "brain.clause": [
    { id: "l1", seq: 1, text: "more" },
    { id: "l1", seq: 2, text: "", last: true, through: 1, cut: "busy" },
    { id: "l1", seq: 2, text: "end", last: true, through: 2 },
  ],
  "brain.status": [{ state: "thinking", detail: "d" }, { state: "idle" }],
  "attention.focus": [
    { reason: "mentioned", score: 0.5, focus: FOCUS_FULL, provisional: true, seq: 2, utteranceId: "u", timing: TIMING_SMALL, injected: true, remember: true },
    { reason: "idle", score: -3 },
    { reason: "r", score: 1, focus: FOCUS_MIN },
  ],
  "attention.resolve": [
    { utteranceId: "u", seq: 1, outcome: "confirm", reason: "r", interjected: true, score: 2, focus: FOCUS_FULL, injected: true, remember: true, timing: TIMING_SMALL },
    { utteranceId: "u", seq: 0, outcome: "confirm" },
    { utteranceId: "u", seq: 1, outcome: "withdraw", reason: "resumed", interjected: true, timing: TIMING_SMALL },
    { utteranceId: "u", seq: 0, outcome: "withdraw" },
  ],
  "affect.state": [{ valence: -0.5, arousal: 0.75, mood: "happy", cause: "c" }, { valence: 1, arousal: 0, mood: "neutral" }],
  "memory.recall.request": [{ id: "q", query: "cats", k: 3 }, { id: "q", query: "cats" }],
  "memory.recall.reply": [{ id: "q", memories: [{ ts: 1.5, kind: "note", who: "w", text: "t", similarity: 0.5 }, { ts: -1, kind: "chat", who: "w", text: "t" }] }, { id: "q", memories: [] }],
  "memory.viewer": [{ user: "u", platform: "twitch", userId: "1", isNew: true, msgCount: 5, regular: false }, { user: "u", isNew: false, msgCount: -2, regular: true }],
  "memory.notes.request": [{ id: "n", viewers: [VIEWER_FULL, { user: "v" }] }],
  "memory.notes.reply": [{ id: "n", viewers: [NOTES_VIEWER, { user: "v", regular: false, msgCount: 0, notes: [] }] }],
  "memory.viewers.request": [
    { id: "r", op: "list", query: "q" }, { id: "r", op: "list" },
    { id: "r", op: "get", key: "k" },
    { id: "r", op: "delete_note", noteId: "n", reason: "why" }, { id: "r", op: "delete_note", noteId: "n" },
    { id: "r", op: "restore", deletionId: "d" },
    { id: "r", op: "clear", key: "k", reason: "why" }, { id: "r", op: "clear", key: "k" },
    { id: "r", op: "set_regular", regular: true, key: "k", name: "nm" }, { id: "r", op: "set_regular", regular: false, name: "nm" }, { id: "r", op: "set_regular", regular: false, key: "k" },
    { id: "r", op: "link_discord", discordId: "d", key: "k", name: "nm" }, { id: "r", op: "link_discord", discordId: "d", name: "nm" }, { id: "r", op: "link_discord", discordId: "d", key: "k" },
    { id: "r", op: "unlink_discord", discordId: "d" },
  ],
  "memory.viewers.reply": [
    { id: "r", ok: false, error: "not_found", detail: "d", data: { a: [1, { b: null }], "10": 1, "9": 2, z: "x" } },
    { id: "r", ok: true },
    { id: "r", ok: true, data: null }, { id: "r", ok: true, data: [3, "4"] }, { id: "r", ok: true, data: "s" }, { id: "r", ok: true, data: 1.25 }, { id: "r", ok: true, error: "failed" },
  ],
  "voice.utterance": [
    { id: "l1", seq: 0, text: "t", emotion: "sad", gesture: "g", route: ["discord"], preview: true, durationMs: 10.5, envelopeHz: 50, envelope: [0, 0.5, 1], audioUrl: "/audio/l1-0.wav", sampleRate: 24000, more: true },
    { id: "l1", seq: 1, text: "t", emotion: "neutral", durationMs: 0, envelopeHz: 0, envelope: [], audioUrl: "/a", sampleRate: 1 },
  ],
  "voice.playing": [{ id: "l1", seq: 0, sink: "dashboard", preview: true }, { id: "l1", seq: 3, sink: "discord" }],
  "voice.done": [
    { id: "l1", seq: 0, sink: "dashboard", preview: true, interrupted: true, final: true, spokenText: "a", unsaidText: "b" },
    { id: "l1", seq: 0, sink: "dashboard" },
    { id: "l1", seq: 0, sink: "dashboard", final: true },
    { id: "l1", seq: 0, sink: "dashboard", interrupted: true },
  ],
  "voice.stop": [{ reason: "r", ids: ["a", "b"] }, { reason: "r" }],
  "voice.failed": [{ id: "l1", seq: 0, sink: "discord", reason: "r", fallback: { clip: "c", text: "t" }, preview: true }, { id: "l1", seq: 0, sink: "discord", reason: "r" }],
  "avatar.state": [
    { emotion: "happy", intensity: 0.5, mouthOpen: 0.25, mouthSmile: 1, headX: -90, headY: 90, headZ: 0.5, eyeX: -1, eyeY: 1, blink: 0, driver: "d", connected: true },
    { emotion: "neutral", intensity: 0, mouthOpen: 0, mouthSmile: 0, headX: 0, headY: 0, headZ: 0, eyeX: 0, eyeY: 0, blink: 1, driver: "", connected: false },
  ],
  control: [
    { cmd: "say", text: "t", target: "voice", routing: { discord: { enabled: true, gain_db: -40 }, file: { enabled: false } }, route: ["dashboard"], id: UUID4, voice: "af", speed: 0.25, preview: true },
    { cmd: "mute" }, { cmd: "unmute" }, { cmd: "forget_context" }, { cmd: "reload_personality" }, { cmd: "pause" }, { cmd: "resume" },
    { cmd: "set_routing", routing: { discord: { gain_db: 12 } } },
  ],
  "inject.request": [
    { id: "i", target: "connector-discord", kind: "audio", uploadId: "up", contentType: "audio/wav", text: "t", meta: { user: "u", platform: "twitch", isMod: true, isSub: false, source: "s" }, remember: true },
    { id: "i", target: "eyes", kind: "image", remember: false },
    { id: "i", target: "tools", kind: "text", meta: {}, remember: false },
  ],
  "inject.result": [{ id: "i", ok: true, detail: "d", eventId: "1-0" }, { id: "i", ok: false }],
  "tool.request": [TOOL_REQ, { id: "r1", tool: "a-b_C9", arguments: {}, origin: "idle", round: 2, listed: false }],
  "tool.result": [
    { id: "r1", tool: "get_time", status: "ok", reason: undefined as never, content: "noon", durationMs: 5, truncated: true, mock: true },
    { id: "r1", tool: "get_time", status: "refused", reason: "denied", content: "", durationMs: 0 },
    { id: "r1", tool: "get_time", status: "error", reason: "limit", content: "x", durationMs: 1 },
    { id: "r1", tool: "get_time", status: "timeout", content: "x", durationMs: 1 },
  ].map((o) => JSON.parse(JSON.stringify(o)) as J),
  "tool.catalog": [
    { intervalMs: 5000, mode: "live", servers: [CATALOG_SERVER, { name: "x", state: "mock", external: true, left_out: 2 }], tools: [CATALOG_TOOL, { ...CATALOG_TOOL, label: "unlabelled", effect: "acts", parameters: {}, server: undefined as never, title: undefined as never, hash: undefined as never, reason: undefined as never }].map((o) => JSON.parse(JSON.stringify(o)) as J) },
    { intervalMs: 1, mode: "mock", servers: [], tools: [] },
  ],
  "tool.timer": [{ id: "t", note: "n", setAt: 1, dueAt: 2, missed: true }, { id: "t", note: "n", setAt: -5, dueAt: 2 }],
  "tool.confirm": [{ id: "c", tool: "get_time", arguments: { a: 1 }, origin: "chat", expiresAt: 99 }],
  "tool.answer": [{ id: "c", allow: true }],
  "service.lifecycle": [{ service: "cortex", action: "restart", by: "dashboard", ok: true, detail: "d" }, { service: "cortex", action: "stop", by: "cohostctl", ok: false }],
  "service.heartbeat": [
    { service: "cortex", instance: "i", pid: 1, version: "0.1.0", startedAt: 1.5, state: "degraded", deps: { redis: "ok", tts: "n/a", stt: "down" }, mode: "live", detail: "d", intervalMs: 5000 },
    { service: "cortex", instance: "i", pid: -1, version: "v", startedAt: 0, state: "starting", deps: {}, mode: "", intervalMs: 1 },
  ],
};

/** The types whose seeds each take a branch: a union, a discriminated union or a refinement on how members combine. */
const BRANCHED = new Set(["chat.removed", "brain.clause", "attention.resolve", "memory.viewers.request", "voice.done", "tool.result", "control"]);

/** Payload texts written by hand: what the generic mutations cannot reach (a rule that joins two members, a text `Raw` cannot place). */
const RAW_EXTRAS: Record<string, string[]> = {
  "chat.removed": [
    `{"platform":"twitch","scope":"message"}`, `{"platform":"twitch","scope":"message","messageId":""}`, `{"platform":"twitch","scope":"user"}`, `{"platform":"twitch","scope":"user","userId":""}`,
    `{"platform":"twitch","scope":"user","messageId":"m"}`, `{"platform":"twitch","scope":"all","messageId":"m","userId":"u"}`, `{"platform":"twitch","scope":"message","userId":"u"}`,
  ],
  "brain.clause": [
    `{"id":"a","seq":1,"text":"t","last":true}`, `{"id":"a","seq":1,"text":"t","last":true,"through":1}`, `{"id":"a","seq":1,"text":"t","last":true,"through":2}`,
    `{"id":"a","seq":1,"text":"t","last":true,"through":0}`, `{"id":"a","seq":1,"text":"","last":true,"through":0}`, `{"id":"a","seq":1,"text":"t","through":1}`, `{"id":"a","seq":1,"text":"t","cut":"busy"}`,
    `{"id":"a","seq":1,"text":""}`, `{"id":"a","seq":1,"text":"t","last":false}`, `{"id":"a","seq":1,"text":"t","last":false,"through":1}`, `{"id":"a","seq":1,"text":"","last":false}`,
    `{"id":"a","seq":1,"text":"t","extra":1}`, `{"id":"a","seq":0,"text":"t"}`, `{"id":"a","seq":1.5,"text":"t"}`,
    `{"id":"a","seq":3,"text":"t","last":true,"through":3,"cut":"repeat"}`, `{"id":"a","seq":3,"text":"t","last":true,"through":3,"cut":"nope"}`,
    ...["repeat", "muted", "busy", "failed", "length", "stopped", "timeout", "vetoed", "tools"].map((c) => `{"id":"a","seq":3,"text":"","last":true,"through":2,"cut":"${c}"}`),
  ],
  "voice.done": [
    `{"id":"a","seq":0,"sink":"s","spokenText":"x"}`, `{"id":"a","seq":0,"sink":"s","unsaidText":"x"}`, `{"id":"a","seq":0,"sink":"s","interrupted":true,"spokenText":"x"}`,
    `{"id":"a","seq":0,"sink":"s","interrupted":false,"spokenText":"x"}`, `{"id":"a","seq":0,"sink":"s","interrupted":false}`, `{"id":"a","seq":0,"sink":"s","interrupted":true,"unsaidText":"x","spokenText":"y"}`,
    `{"id":"a","seq":0,"sink":"s","interrupted":true,"final":false}`, `{"id":"a","seq":0,"sink":"s","extra":1}`,
  ],
  "tool.result": [
    ...["ok", "error", "timeout", "refused"].flatMap((st) =>
      ["unknown_tool", "not_enabled", "acts_not_allowed", "not_approved", "definition_changed", "origin_not_allowed", "invalid_arguments", "server_down", "busy", "denied", "unconfirmed", "shutdown", "tool_error", "unavailable", "limit", "other"]
        .map((r) => `{"id":"a","tool":"t","status":"${st}","reason":"${r}","content":"c","durationMs":1}`)),
    `{"id":"a","tool":"t","status":"ok","content":"c","durationMs":1,"truncated":false}`, `{"id":"a","tool":"t","status":"ok","content":"c","durationMs":1,"mock":false}`,
  ],
  "memory.viewers.request": [
    `{"id":"r","op":"set_regular","regular":true}`, `{"id":"r","op":"set_regular","regular":true,"name":""}`, `{"id":"r","op":"set_regular","regular":true,"key":""}`, `{"id":"r","op":"set_regular","regular":true,"key":"","name":"n"}`,
    `{"id":"r","op":"link_discord","discordId":"d"}`, `{"id":"r","op":"link_discord","discordId":"","key":"k"}`, `{"id":"r","op":"link_discord","discordId":"d","name":""}`, `{"id":"r","op":"unlink_discord","discordId":""}`,
    `{"id":"r","op":"nope"}`, `{"id":"r"}`, `{"op":"list"}`, `{"id":"r","op":"get"}`, `{"id":"r","op":"list","query":null}`, `{"id":"r","op":"list","key":"k"}`, `{"id":"r","op":["list"]}`, `{"id":"r","op":"LIST"}`,
  ],
  "attention.resolve": [
    `{"utteranceId":"u","seq":1}`, `{"utteranceId":"u","seq":1,"outcome":"other"}`, `{"utteranceId":"u","seq":1,"outcome":null}`, `{"utteranceId":"u","seq":1,"outcome":["confirm"]}`,
    `{"utteranceId":"u","seq":1,"outcome":"withdraw","score":3,"focus":{"kind":"chat","text":"x"},"injected":true,"remember":true}`,
    `{"utteranceId":"u","seq":1,"outcome":"withdraw","reason":"nope"}`, `{"utteranceId":"u","seq":1,"outcome":"confirm","reason":"nope"}`,
    ...["resumed", "muted", "paused", "forgotten", "superseded", "timeout"].map((r) => `{"utteranceId":"u","seq":1,"outcome":"withdraw","reason":"${r}"}`),
    `{"outcome":"confirm"}`, `{"outcome":"withdraw","utteranceId":"u","seq":-1}`,
  ],
  control: [
    `{"cmd":"say","id":"123E4567-E89B-42D3-A456-426614174000"}`, `{"cmd":"say","id":"123e4567-e89b-42d3-a456-426614174000\\n"}`, `{"cmd":"say","id":"123e4567-e89b-12d3-a456-426614174000"}`,
    `{"cmd":"say","id":"123e4567-e89b-42d3-c456-426614174000"}`, `{"cmd":"say","id":"123e4567-e89b-42d3-b456-426614174000"}`, `{"cmd":"say","id":"123e4567-e89b-42d3-8456-426614174000"}`,
    `{"cmd":"say","id":"123e4567-e89b-42d3-9456-426614174000"}`, `{"cmd":"say","id":"123e4567-e89b-42d3-A456-426614174000"}`, `{"cmd":"say","id":"00000000-0000-0000-0000-000000000000"}`,
    `{"cmd":"say","id":"123e4567e89b42d3a456426614174000"}`, `{"cmd":"say","id":"{123e4567-e89b-42d3-a456-426614174000}"}`, `{"cmd":"say","id":"123e4567-e89b-42d3-a456-42661417400"}`,
    `{"cmd":"say","id":"123e4567-e89b-42d3-a456-4266141740000"}`, `{"cmd":"say","id":"123e4567-e89b-42d3-a456-42661417400g"}`, `{"cmd":"say","id":"１23e4567-e89b-42d3-a456-426614174000"}`,
    `{"cmd":"say","speed":0.25}`, `{"cmd":"say","speed":0.2499999999999999}`, `{"cmd":"say","speed":4}`, `{"cmd":"say","speed":4.000000000000001}`, `{"cmd":"say","voice":""}`, `{"cmd":"say","preview":false}`,
    `{"cmd":"set_routing","routing":{}}`, `{"cmd":"set_routing","routing":{"a":{}}}`, `{"cmd":"set_routing","routing":{"a":{"extra":1}}}`, `{"cmd":"set_routing","routing":{"a":{"gain_db":-40.00000000000001}}}`,
    `{"cmd":"set_routing","routing":{"a":{"gain_db":12.000000000000002}}}`, `{"cmd":"set_routing","routing":{"a":null}}`, `{"cmd":"set_routing","routing":{"b":{"enabled":true},"2":{"enabled":false},"1":{}}}`,
    `{"cmd":"set_routing","routing":[]}`, `{"cmd":"say","route":[]}`, `{"cmd":"say","route":["a",1]}`, `{"cmd":"say","route":"discord"}`, `{"cmd":"nope"}`, `{"cmd":"SAY"}`,
  ],
  "tool.request": [
    `{"id":"a","tool":"t","arguments":{"a":1e999},"origin":"chat","round":1,"listed":true}`, `{"id":"a","tool":"t","arguments":{"a":-1e999},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":{"a":-0},"origin":"chat","round":1,"listed":true}`, `{"id":"a","tool":"t","arguments":{"a":1.0,"b":1E2,"c":0.1e-6,"d":1e21,"e":1e-7,"f":123456789012345678901234567890,"g":0.000001,"h":1e20,"i":4.35,"j":5e-324,"k":1.7976931348623157e308},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":{"b":1,"2":2,"1":3,"a":{"z":1,"10":1,"9":2,"01":1,"4294967294":1,"4294967295":2,"-1":3}},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":{"a":1,"a":2,"b":3,"a":4},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":{"s":"\\u00e9\\ud83d\\ude00\\n\\t\\"\\\\\\/\\u0001\\u001f\\u007f\\u2028\\u2029 é😀\\b\\f\\r"},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":{"__proto__":{"x":1}},"origin":"chat","round":1,"listed":true}`, `{"id":"a","tool":"t","arguments":{"__proto__":1,"b":2},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":{"constructor":1,"toString":2,"hasOwnProperty":3},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":{"deep":[[[[[[[[[[1]]]]]]]]]]},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":{"":1},"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"t","arguments":[],"origin":"chat","round":1,"listed":true}`, `{"id":"a","tool":"t","arguments":null,"origin":"chat","round":1,"listed":true}`,
    `{"id":"a","tool":"a1234567890123456789012345678901234567890123456789012345678901234","origin":"chat","arguments":{},"round":1,"listed":true}`,
    `{"id":"a","tool":"a123456789012345678901234567890123456789012345678901234567890123","origin":"chat","arguments":{},"round":1,"listed":true}`,
    `{"id":"a","tool":"","origin":"chat","arguments":{},"round":1,"listed":true}`, `{"id":"a","tool":"a.b","origin":"chat","arguments":{},"round":1,"listed":true}`,
    `{"id":"a","tool":"a\\n","origin":"chat","arguments":{},"round":1,"listed":true}`, `{"id":"a","tool":"é","origin":"chat","arguments":{},"round":1,"listed":true}`,
    `{"id":"a","tool":"a-","origin":"chat","arguments":{},"round":1,"listed":true}`, `{"id":"a","tool":"_","origin":"chat","arguments":{},"round":1,"listed":true}`,
    `{"round":1,"listed":true,"origin":"chat","arguments":{},"tool":"t","id":"a"}`,
  ],
  "memory.viewers.reply": [
    `{"id":"r","ok":true,"data":{"a":1e999}}`, `{"id":"r","ok":true,"data":-0}`, `{"id":"r","ok":true,"data":[-0,0.0,1e21,1e-7]}`, `{"id":"r","ok":true,"data":{"b":1,"1":2}}`, `{"ok":true,"id":"r","data":{"a":1,"a":2}}`,
    `{"id":"r","ok":true,"data":9007199254740993}`, `{"id":"r","ok":true,"data":0.1}`, `{"id":"r","ok":true,"data":100000000000000000000}`,
  ],
  "speech.heard": [`{"speaker":"s","text":"t","durationMs":-0}`, `{"speaker":"s","text":"t","durationMs":1e999}`, `{"speaker":"s","text":"t","durationMs":-1e999}`, `{"speaker":"s","text":"t","durationMs":1e308}`],
  "tool.timer": [
    `{"id":"t","note":"n","setAt":9007199254740991,"dueAt":-9007199254740991}`, `{"id":"t","note":"n","setAt":9007199254740992,"dueAt":0}`, `{"id":"t","note":"n","setAt":1.0,"dueAt":2e3}`,
    `{"id":"t","note":"n","setAt":-9007199254740992,"dueAt":0}`, `{"id":"t","note":"n","setAt":1e21,"dueAt":0}`, `{"id":"t","note":"n","setAt":0.5,"dueAt":0}`, `{"id":"t","note":"n","setAt":-0,"dueAt":0}`,
  ],
  "service.heartbeat": [
    `{"service":"c","instance":"i","pid":1,"version":"v","startedAt":1,"state":"ready","deps":{"b":"ok","2":"down","1":"n/a"},"mode":"m","intervalMs":1}`,
    `{"service":"c","instance":"i","pid":1,"version":"v","startedAt":1,"state":"ready","deps":{"a":"maybe"},"mode":"m","intervalMs":1}`,
    `{"service":"c","instance":"i","pid":1,"version":"v","startedAt":1,"state":"ready","deps":{"__proto__":"ok"},"mode":"m","intervalMs":1}`,
    `{"service":"c","instance":"i","pid":1,"version":"v","startedAt":1,"state":"ready","deps":{"a":"ok","a":"down"},"mode":"m","intervalMs":0}`,
  ],
  "memory.notes.request": [`{"id":"n","viewers":[]}`, `{"id":"n"}`, `{"id":"n","viewers":[{"user":"u"}]}`, `{"id":"n","viewers":{}}`],
  "tool.catalog": [`{"intervalMs":0,"mode":"live","servers":[],"tools":[]}`, `{"intervalMs":-1,"mode":"live","servers":[],"tools":[]}`],
};

// ------------------------------------------------------------------------------------------------------------ mutations

const NUMBER_PROBES: J[] = [
  -1, 0, 1, 2, 0.5, -0.5, 1.5, -2, 3, 0.1, 0.25, 0.24, 0.2499999999999999, 4, 4.01, 3.99, -0.25, -40, -40.5, -39.5, 12, 12.5, 11.5, -90, -91, 90, 91, 89.5, -1.0001, 1.0001, 0.9999, 5000, 24000, 100,
  new Raw("-0"), new Raw("0.0"), new Raw("1e999"), new Raw("-1e999"), new Raw("1e21"), new Raw("1e-7"), new Raw("5e-324"), new Raw("1.7976931348623157e308"),
  9007199254740991, new Raw("9007199254740992"), new Raw("9007199254740993"), new Raw("-9007199254740991"), new Raw("-9007199254740992"), new Raw("4294967296"), new Raw("123456789012345678901234567890"),
];
const STRING_PROBES = ["", " ", "x", "A", "é", "a b", "a\nb", "😀", "a".repeat(64), "a".repeat(65), "a".repeat(300), "ＵＴＦ", "0", "true", "null"];
/** The probes every leaf gets; the long lists above go to one leaf of each name in a type, which is where its rules are. */
const LIGHT_NUMBERS: J[] = [-1, 0, 0.5, 1];
const LIGHT_STRINGS = ["", "x"];
const WRONG_TYPES: J[] = ["wrong", 7, true, [], {}];
const UUID_PROBES = [UUID4, UUID4.toUpperCase(), "123e4567-e89b-12d3-a456-426614174000", "00000000-0000-0000-0000-000000000000", `${UUID4}\n`, " " + UUID4, "123e4567-e89b-42d3-c456-426614174000"];

/** Every enum and literal value set found anywhere in a schema, so a seed leaf that holds one member is tried with the others. */
function enumSets(schema: unknown): string[][] {
  const out: string[][] = [];
  const seen = new Set<unknown>();
  const visit = (v: unknown): void => {
    if (v === null || typeof v !== "object" || seen.has(v)) return;
    seen.add(v);
    const o = v as Record<string, unknown>;
    if (o.type === "enum" && o.entries !== null && typeof o.entries === "object") out.push(Object.values(o.entries as Record<string, string>));
    if (o.type === "literal" && Array.isArray(o.values)) out.push((o.values as unknown[]).map(String));
    for (const x of Object.values(o)) visit(x);
  };
  visit((schema as { _zod: { def: unknown } })._zod.def);
  return out;
}

type Path = (string | number)[];
const clone = <T,>(v: T): T => (v instanceof Raw ? v : Array.isArray(v) ? (v.map(clone) as T) : v !== null && typeof v === "object" ? (Object.fromEntries(Object.entries(v).map(([k, x]) => [k, clone(x)])) as T) : v);

function setAt(root: J, path: Path, value: J | undefined): J {
  if (path.length === 0) return value as J;
  const out = clone(root);
  let cur: any = out;
  for (const k of path.slice(0, -1)) cur = cur[k];
  const last = path[path.length - 1]!;
  if (value === undefined) { if (Array.isArray(cur)) cur.splice(last as number, 1); else delete cur[last]; } else cur[last] = value;
  return out;
}

/** The nodes of a value, each with its path, parents first. */
function nodes(v: J, path: Path = []): { path: Path; value: J }[] {
  const out = [{ path, value: v }];
  if (Array.isArray(v)) v.forEach((x, i) => out.push(...nodes(x, [...path, i])));
  else if (v !== null && typeof v === "object" && !(v instanceof Raw)) for (const [k, x] of Object.entries(v)) out.push(...nodes(x, [...path, k]));
  return out;
}

function mutants(seed: J, enums: string[][], heavy: Set<string>): J[] {
  const out: J[] = [];
  for (const { path, value } of nodes(seed)) {
    // The elements of an array after the first are the same schema: only the first is mutated.
    if (path.some((k, i) => typeof k === "number" && k > 0 && i < path.length)) continue;
    const last = typeof path[path.length - 1] === "string" ? (path[path.length - 1] as string) : "[]";
    const owner = typeof path[path.length - 2] === "string" ? (path[path.length - 2] as string) : "";
    const key = owner === "timing" ? "timing.*" : last;
    const full = !heavy.has(`${key}:${typeof value}`);
    heavy.add(`${key}:${typeof value}`);
    const put = (x: J | undefined): void => { out.push(setAt(seed, path, x)); };
    if (path.length > 0) put(undefined);
    put(null);
    for (const w of WRONG_TYPES) put(w);
    if (typeof value === "number" || value instanceof Raw) for (const p of full ? NUMBER_PROBES : LIGHT_NUMBERS) put(p);
    if (typeof value === "string") {
      for (const p of full ? STRING_PROBES : LIGHT_STRINGS) put(p);
      for (const set of enums) if (set.includes(value)) { for (const m of set) put(m); put(`${value}x`); put(value.toUpperCase()); }
      if (UUID_PROBES.includes(value)) for (const p of UUID_PROBES) put(p);
    }
    if (typeof value === "boolean") for (const p of [true, false, "true", 0, 1]) put(p);
    if (Array.isArray(value)) {
      put([]);
      if (value.length > 0) { put([value[0]!, value[0]!]); put([value[0]!, value[0]!, value[0]!]); put(["x"]); put([null]); }
    }
    if (value !== null && typeof value === "object" && !Array.isArray(value) && !(value instanceof Raw)) {
      put({ ...(value as object), zz_unknown: 1 } as J);
      put({ ...(value as object), constructor: { a: 1 } } as J);
      put({ ...(value as object), "10": 1, "9": 2, b: 3, "01": 4 } as J);
      put({});
    }
  }
  return out;
}

type Case = [type: string, payload: string, result: string | null];

/** What the zod schema makes of one payload text. The text must be JSON, which the generator checks. */
function verdict(type: string, text: string): string | null {
  const r = (EventPayloads as Record<string, { safeParse(v: unknown): { success: boolean; data?: unknown } }>)[type]!.safeParse(JSON.parse(text));
  return r.success ? JSON.stringify(r.data) : null;
}

/** Payload texts holding an unpaired surrogate escape: JavaScript keeps them and a Rust string cannot (see the design's event schemas). */
const SURROGATE_CASES: [string, string][] = [
  ["tool.request", `{"id":"a","tool":"t","arguments":{"s":"\\ud800"},"origin":"chat","round":1,"listed":true}`],
  ["memory.viewers.reply", `{"id":"r","ok":true,"data":"\\udc00x"}`],
  ["chat.message", `{"platform":"twitch","user":"\\ud83d","text":"t"}`],
  ["chat.message", `{"platform":"twitch","user":"\\ud83d\\ude00","text":"\\ude00\\ud83d"}`],
];

function eventCases(): { cases: Case[]; surrogates: Case[] } {
  const cases: Case[] = [];
  const types = Object.keys(EventPayloads);
  for (const type of types) {
    const schema = (EventPayloads as Record<string, unknown>)[type];
    const enums = enumSets(schema);
    const seen = new Set<string>();
    const add = (text: string): void => {
      if (seen.has(text)) return;
      seen.add(text);
      cases.push([type, text, verdict(type, text)]);
    };
    for (const seed of SEEDS[type] ?? []) add(render(seed));
    const heavy = new Set<string>();
    // Types that are unions or have rules that join members have a seed for each branch; every seed is mutated. The others
    // mutate their fullest seed only: the rest are valid payloads that take the minimum.
    const seeds = (SEEDS[type] ?? []);
    for (const seed of BRANCHED.has(type) ? seeds : seeds.slice(0, 1)) for (const m of mutants(seed, enums, heavy)) add(render(m));
    for (const text of RAW_EXTRAS[type] ?? []) add(text);
    for (const top of ["null", "[]", "{}", `"x"`, "1", "true", "[{}]", `{"a":1}`]) add(top);
  }
  const surrogates = SURROGATE_CASES.map(([type, text]): Case => [type, text, verdict(type, text)]);
  return { cases, surrogates };
}

// -------------------------------------------------------------------------------------------------------------- envelope

/** A transport that answers only what `Bus.recent` and `Bus.publish` ask of it. */
function fakeTransport(entries: RawEntry[], appended: { fields?: Record<string, string> }): BusTransport {
  return {
    recent: async () => entries,
    append: async (_stream: unknown, fields: Record<string, string>) => { appended.fields = fields; return "1-0"; },
    close: async () => {},
  } as unknown as BusTransport;
}
const makeBus = (entries: RawEntry[], appended: { fields?: Record<string, string> }): Bus =>
  new Bus("dashboard", undefined, "redis://127.0.0.1:1", { transport: () => fakeTransport(entries, appended), frames: () => ({ close: async () => {} }) as never });

type Entry = { id: string; type?: string; ts?: string; source?: string; data?: string };
const goodData = `{"platform":"twitch","user":"u","text":"hi","extra":1}`;

function envelopeEntries(): Entry[] {
  const e = (o: Partial<Entry>): Entry => ({ id: "1-0", type: "chat.message", ts: "1700000000123", source: "src", data: goodData, ...o });
  const out: Entry[] = [e({})];
  for (const ts of ["0", "1", "-1", "1.5", "1e3", "1E3", "0x10", "0X1f", "0o17", "0b101", "0x", "0b2", "-0x10", "+5", "-5", " 12 ", "\t\n12\u00a0", "\ufeff7", "\u20287", "12abc", "abc", "", " ", "Infinity", "-Infinity", "+Infinity", "infinity", "NaN", "nan", "inf", "1e999", "-1e999", ".5", "5.", ".", "-", "+", "1_000", "1,5", "1e", "1e+", "1e+3", "1e-3", "00012", "0.0000001", "1e21", "123456789012345678901234567890", "9007199254740993", "١٢٣", "5e-324", "1e-400", "０", "--5", "0x1.8", "0.1e1", "1.e1", ".e1"])
    out.push(e({ ts }));
  out.push({ id: "2-0", type: "chat.message", source: "s", data: goodData }, { id: "3-0", type: "chat.message", ts: "5", data: goodData });
  for (const type of ["", "nope", "constructor", "__proto__", "toString", "hasOwnProperty", "CHAT.MESSAGE", "chat.message ", "service.heartbeat", "control"]) out.push(e({ type }));
  out.push({ id: "4-0", ts: "5", source: "s", data: goodData }, { id: "5-0" }, { id: "6-0", type: "brain.status" });
  for (const data of ["", "{", "}", "nan", " {} ", "\n{\"platform\":\"twitch\",\"user\":\"u\",\"text\":\"t\"}\r\n", "{\"a\":1,}", "[1,]", "'x'", "01", "1.", ".5", "+1", "\"\\x\"", "\"a\u0001b\"", "\ufeff{}", "{} x", "null", "[]", "1", "\"s\"", "true", "{\"a\":Infinity}", "{\"a\":NaN}",
    "{\"platform\":\"twitch\",\"user\":\"u\",\"text\":\"t\"}\u00a0", "\f{}", "{\"a\":1e999}", "{'a':1}", "{a:1}", "{\"a\":1 \"b\":2}", "{\"a\"}", "-", "--1", "1e", "0x10", "{\"user\":\"\\u00e9\"}", "{\"a\":\"\\ud800\"}"]) {
    out.push(e({ data }));
    out.push(e({ type: "brain.status", data }));
  }
  out.push(
    e({ type: "chat.message", data: `{"platform":"twitch","user":"u","text":"t","isMod":null}` }), e({ type: "brain.status", data: `{"state":"idle","detail":"d","zz":{"a":1}}` }),
    e({ type: "brain.status", data: `{"detail":"d","state":"idle"}` }), e({ type: "chat.message", data: `{"text":"t","user":"u","platform":"twitch","mentionsCohost":true}` }),
    e({ source: "" }), e({ source: "é\n" }), e({ id: "" }), e({ id: "x" }), e({ type: "attention.resolve", data: `{"utteranceId":"u","seq":1,"outcome":"withdraw","score":2}` }),
  );
  return out;
}

async function decodeVia(entry: Entry): Promise<string | null> {
  const bus = makeBus([entry], {});
  const events = await bus.recent(1);
  await bus.stop();
  return events.length === 0 ? null : JSON.stringify(events[0]);
}

const PUBLISH_NOW = 1700000000123;
async function publishVia(type: string, payloadText: string): Promise<string | null> {
  const appended: { fields?: Record<string, string> } = {};
  const bus = makeBus([], appended);
  const realNow = Date.now;
  Date.now = () => PUBLISH_NOW;
  try {
    await bus.publish(type as never, JSON.parse(payloadText));
    return JSON.stringify(appended.fields);
  } catch {
    return null;
  } finally {
    Date.now = realNow;
    await bus.stop();
  }
}

async function envelopeCases(events: Case[]): Promise<{ decode: [Entry, string | null][]; publish: [string, string, string | null][] }> {
  const decode: [Entry, string | null][] = [];
  for (const entry of envelopeEntries()) decode.push([entry, await decodeVia(entry)]);
  const publish: [string, string, string | null][] = [];
  const picks = new Map<string, number>();
  for (const [type, text] of events) {
    // Every distinct outcome of a type is not needed here, only that a publish refuses what the schema refuses: a spread of the corpus.
    const n = picks.get(type) ?? 0;
    picks.set(type, n + 1);
    if (n % 11 === 0) publish.push([type, text, await publishVia(type, text)]);
  }
  for (const type of ["nope", "constructor", "__proto__", "toString", "hasOwnProperty", ""]) publish.push([type, "{}", await publishVia(type, "{}")]);
  publish.push(["service.heartbeat", `{"service":"c","instance":"i","pid":1,"version":"v","startedAt":1,"state":"ready","deps":{},"mode":"m","intervalMs":1}`, await publishVia("service.heartbeat", `{"service":"c","instance":"i","pid":1,"version":"v","startedAt":1,"state":"ready","deps":{},"mode":"m","intervalMs":1}`)]);
  return { decode, publish };
}

// ---------------------------------------------------------------------------------------------------------------- output

const line = (v: unknown): string => `  ${JSON.stringify(v)}`;

/** The two golden files' text, from the schemas and the bus as they are now. */
export async function generate(): Promise<{ "events-cases.json": string; "envelope-cases.json": string }> {
  const { cases, surrogates } = eventCases();
  const env = await envelopeCases(cases);
  const events = `{\n"types": ${JSON.stringify(Object.keys(EventPayloads))},\n"cases": [\n${cases.map(line).join(",\n")}\n],\n"surrogates": [\n${surrogates.map(line).join(",\n")}\n]\n}\n`;
  const envelope = `{\n"publishNow": ${PUBLISH_NOW},\n"decode": [\n${env.decode.map(line).join(",\n")}\n],\n"publish": [\n${env.publish.map(line).join(",\n")}\n]\n}\n`;
  return { "events-cases.json": events, "envelope-cases.json": envelope };
}

if (process.argv[1] !== undefined && fileURLToPath(import.meta.url) === process.argv[1]) {
  const files = await generate();
  for (const [name, text] of Object.entries(files)) writeFileSync(join(here, name), text);
  console.log(Object.entries(files).map(([n, t]) => `${n}: ${t.length} bytes`).join("\n"));
  process.exit(0);
}
