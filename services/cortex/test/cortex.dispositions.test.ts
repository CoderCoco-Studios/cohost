import { test } from "node:test";
import assert from "node:assert/strict";
import { ModuleSchema } from "@cohost/config";
import { Module } from "@cohost/modules";
import type { ChatMessage, ChatProvider, ChatResult } from "@cohost/llm";
import { FakeBus, event, silentLog, testConfig, waitFor } from "@cohost/testing";
import { Cortex } from "../src/cortex.js";
import type { CriticInput, CriticOutput } from "../src/critic.js";

class FakeLlm implements ChatProvider {
  readonly name = "fake";
  readonly model = "fake";
  calls: ChatMessage[][] = [];
  reply: (msgs: ChatMessage[]) => string | Promise<string> = () => "[happy] hey chat!";
  async chat(msgs: ChatMessage[]) { this.calls.push(msgs); return this.reply(msgs); }
  async *stream(msgs: ChatMessage[]) { const text = await this.chat(msgs); yield { type: "text" as const, delta: text }; yield { type: "done" as const, result: { text, toolCalls: [], finish: "stop" as const, message: { role: "assistant" as const, content: text } } }; }
  async complete(): Promise<ChatResult> { throw new Error("the reply must be read with stream(), not complete()"); }
  async ping() { return true; }
  get system() { return this.calls.at(-1)![0]!.content; }
}
const critic = () => new Module<CriticInput, CriticOutput>("critic", ModuleSchema.parse({}), {} as never, { rules: () => ({ ok: true }) }, silentLog);

function setup(over: Record<string, unknown> = {}) {
  const cfg = testConfig({ brain: { memory: { recall_k: 0 }, cortex: { recall_timeout_ms: 100 } }, ...over });
  const bus = new FakeBus();
  const llm = new FakeLlm();
  const details: (string | undefined)[] = [];
  const cortex = new Cortex({ cfg, bus, llm, critic: critic(), log: silentLog, loadPersonality: () => "You are Coco.", heartbeat: { setDetail: (d) => details.push(d) } });
  return { cfg, bus, llm, cortex, details, statuses: () => bus.of("brain.status").map((s) => s.state) };
}
const mention = (who = "bob", text = "hey Coco, how are you?") =>
  ({ reason: "mentioned", score: 1, focus: { kind: "chat" as const, who, platform: "twitch" as const, text, mention: true } });
const operatorSay = (text: string) => event("control", { cmd: "say", text });

// ---- D1: an operator say over a pending line

test("an operator say over a pending line keeps that line pending: its voice.done is reconciled, idle only after both end", async () => { // @spec CTX-THINK-SAY-005, CTX-THINK-EVT-005, CTX-THINK-CTRL-006
  const { cortex, bus, llm, statuses } = setup();
  await cortex.onEvent(event("brain.say", { id: "reflex-1", text: "Oof.", emotion: "surprised" }, "salience"));
  await cortex.onEvent(operatorSay("Welcome everyone"));
  const [operator] = bus.of("brain.say");
  assert.equal(operator!.text, "Welcome everyone");
  assert.equal(operator!.emotion, "neutral");
  assert.equal(operator!.reason, "operator");

  await cortex.onEvent(event("voice.done", { id: "reflex-1", seq: 0, sink: "x" })); // the interrupted line ends first
  await cortex.think(mention());
  assert.equal(llm.calls.length, 0, "the operator's line is still playing");
  assert.ok(!statuses().includes("idle"), "not reported idle while a line plays");

  await cortex.onEvent(event("voice.done", { id: operator!.id, seq: 0, sink: "x" }));
  assert.equal(statuses().at(-1), "idle");
  await cortex.think(mention());
  assert.equal(llm.calls.length, 1);
});

test("the operator's line ending first does not free the cortex while the interrupted line plays", async () => { // @spec CTX-THINK-SAY-005, CTX-THINK-EVT-005
  const { cortex, bus, llm, statuses } = setup();
  await cortex.onEvent(event("brain.say", { id: "reflex-1", text: "Oof.", emotion: "surprised" }, "salience"));
  await cortex.onEvent(operatorSay("Quick note"));
  await cortex.onEvent(event("voice.done", { id: bus.of("brain.say")[0]!.id, seq: 0, sink: "x" }));
  assert.ok(!statuses().includes("idle"));
  await cortex.think(mention());
  assert.equal(llm.calls.length, 0);
  await cortex.onEvent(event("voice.done", { id: "reflex-1", seq: 0, sink: "x" }));
  assert.equal(statuses().at(-1), "idle");
});

test("an operator say bypasses mute, pause and a busy voice; without text it does nothing", async () => { // @spec CTX-THINK-CTRL-006
  const { cortex, bus } = setup();
  await cortex.onEvent(event("control", { cmd: "mute" }));
  await cortex.onEvent(event("control", { cmd: "pause" }));
  await cortex.onEvent(event("brain.say", { id: "playing", text: "x", emotion: "neutral" }, "salience"));
  await cortex.onEvent(operatorSay("Still goes out"));
  assert.deepEqual(bus.of("brain.say").map((s) => s.text), ["Still goes out"]);
  await cortex.onEvent(event("control", { cmd: "say" }));
  await cortex.onEvent(event("control", { cmd: "say", text: "" }));
  assert.equal(bus.of("brain.say").length, 1);
});

// ---- D4: the coverage gaps

test("with recall_k 0 no recall request is published, even with a vision line to query by", async () => { // @spec CTX-CTXT-RECALL-002
  const { cortex, bus, llm } = setup();
  await cortex.onEvent(event("vision.summary", { text: "a dragon appears", changed: true }));
  await cortex.think({ reason: "engaged", score: 1 });
  assert.equal(llm.calls.length, 1);
  assert.equal(bus.of("memory.recall.request").length, 0);
});

test("viewer notes are capped at 50: the oldest note is evicted first", async () => { // @spec CTX-CTXT-VIEWER-002
  const { cortex, llm, bus } = setup();
  for (let i = 0; i <= 50; i++) await cortex.onEvent(event("memory.viewer", { platform: "twitch", user: `user${i}`, isNew: true, msgCount: 1, regular: false }));
  const done = async () => cortex.onEvent(event("voice.done", { id: bus.of("brain.say").at(-1)!.id, seq: 0, sink: "x" }));
  await cortex.think(mention("user0")); // 51 notes were stored: the first is gone
  assert.doesNotMatch(llm.system, /user0 is new here/);
  await done();
  await cortex.think(mention("user1"));
  assert.match(llm.system, /user1 is new here/);
  await done();
  await cortex.think(mention("user50"));
  assert.match(llm.system, /user50 is new here/);
});

test("a reply that comes back after a pause is dropped and the cortex reports muted", async () => { // @spec CTX-THINK-GATE-005
  const { cortex, bus, llm, statuses } = setup();
  let release!: () => void;
  llm.reply = () => new Promise((r) => { release = () => r("[happy] too late"); });
  const thinking = cortex.think(mention());
  await waitFor(() => llm.calls.length === 1, "the llm call");
  await cortex.onEvent(event("control", { cmd: "pause" }));
  release();
  await thinking;
  assert.equal(bus.of("brain.say").length, 0);
  assert.equal(statuses().at(-1), "muted");
});

test("pause is reported in the heartbeat detail and cleared by resume", async () => { // @spec CTX-THINK-HEALTH-005
  const { cortex, details } = setup();
  await cortex.onEvent(event("control", { cmd: "pause", target: "salience" }));
  assert.deepEqual(details, []);
  await cortex.onEvent(event("control", { cmd: "pause" }));
  await cortex.onEvent(event("control", { cmd: "resume" }));
  assert.deepEqual(details, ["paused", undefined]);
});

test("the cortex window is sized by brain.working_memory_events", async () => { // @spec WM-WIN-005
  const { cortex } = setup({ brain: { working_memory_events: 3, working_memory_own_lines: 2, memory: { recall_k: 0 } } });
  for (const t of ["a", "b", "c", "d", "e"]) {
    await cortex.onEvent(event("chat.message", { platform: "twitch", user: "bob", text: t, isMod: false, isSub: false, mentionsCohost: false }));
  }
  assert.deepEqual(cortex.ctx.all().map((e) => (e as { text: string }).text), ["c", "d", "e"]);
});

test("an operator say carries its route onto the brain.say unchanged; without one the brain.say has none", async () => { // @spec CTX-THINK-CTRL-007
  const { cortex, bus } = setup();
  await cortex.onEvent(event("control", { cmd: "say", text: "archive only", route: ["file"] }));
  await cortex.onEvent(operatorSay("everywhere"));
  const [routed, plain] = bus.of("brain.say");
  assert.deepEqual(routed!.route, ["file"]);
  assert.equal("route" in plain!, false);
});

// @spec CTX-CTXT-VIEWER-002
test("viewer notes keyed by platform and userId: the 50-note cap evicts the oldest across platforms", async () => {
  const { cortex, llm, bus } = setup();
  const focus = (n: number) => ({ reason: "mentioned", score: 1, focus: { kind: "chat" as const, who: "sam", platform: "youtube" as const, userId: `u${n}`, text: "hey Coco", mention: true } });
  for (let i = 0; i <= 50; i++) await cortex.onEvent(event("memory.viewer", { platform: "youtube", userId: `u${i}`, user: "sam", isNew: true, msgCount: 1, regular: false }));
  await cortex.think(focus(0)); // 51 notes were stored under one name: the first is gone
  assert.doesNotMatch(llm.system, /sam is new here/);
  await cortex.onEvent(event("voice.done", { id: bus.of("brain.say").at(-1)!.id, seq: 0, sink: "x" }));
  await cortex.think(focus(1));
  assert.match(llm.system, /sam is new here/);
});

test("an operator say carries its control id onto the brain.say and holds its pending line under it; without one the line gets a fresh UUID", async () => { // @spec CTX-THINK-CTRL-008
  const { cortex, bus, llm, statuses } = setup();
  const id = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
  await cortex.onEvent(event("control", { cmd: "say", text: "from the lab", id }));
  await cortex.onEvent(operatorSay("no id"));
  const [withId, withoutId] = bus.of("brain.say");
  assert.equal(withId!.id, id);
  assert.match(withoutId!.id, /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  assert.notEqual(withoutId!.id, id);
  await cortex.onEvent(event("voice.done", { id: withoutId!.id, seq: 0, sink: "x" }));
  await cortex.onEvent(event("voice.done", { id, seq: 0, sink: "x" })); // the line pending under the control's id is released by its own done
  assert.equal(statuses().at(-1), "idle");
  await cortex.think(mention());
  assert.equal(llm.calls.length, 1);
});

test("an operator say carries its voice and speed onto the brain.say unchanged; without them the brain.say carries neither", async () => { // @spec CTX-THINK-CTRL-009
  const { cortex, bus } = setup();
  await cortex.onEvent(event("control", { cmd: "say", text: "both", voice: "af_bella(2)+af_sky", speed: 1.5 }));
  await cortex.onEvent(event("control", { cmd: "say", text: "speed only", speed: 0.25 }));
  await cortex.onEvent(operatorSay("neither"));
  const [both, speedOnly, neither] = bus.of("brain.say");
  assert.equal(both!.voice, "af_bella(2)+af_sky");
  assert.equal(both!.speed, 1.5);
  assert.equal(speedOnly!.speed, 0.25);
  assert.equal("voice" in speedOnly!, false);
  assert.equal("voice" in neither!, false);
  assert.equal("speed" in neither!, false);
});

// ---- an operator preview (event-bus BUS-EVT-064)

const PREVIEW_ID = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
const previewSay = (text = "a preview") => event("control", { cmd: "say", id: PREVIEW_ID, text, route: ["dashboard"], preview: true });

test("an operator preview carries preview onto its brain.say with its route; an ordinary say carries none", async () => { // @spec CTX-THINK-CTRL-010
  const { cortex, bus } = setup();
  await cortex.onEvent(previewSay());
  await cortex.onEvent(operatorSay("on stream"));
  const [preview, plain] = bus.of("brain.say");
  assert.equal(preview!.preview, true);
  assert.deepEqual(preview!.route, ["dashboard"]);
  assert.equal(preview!.id, PREVIEW_ID);
  assert.equal("preview" in plain!, false);
});

test("an operator preview is not held pending and publishes no brain.status: a think proceeds while it plays", async () => { // @spec CTX-THINK-CTRL-011
  const { cortex, bus, llm, statuses } = setup();
  await cortex.onEvent(previewSay());
  assert.equal(bus.of("brain.say").length, 1);
  assert.deepEqual(statuses(), [], "no speaking status for a preview");
  await cortex.think(mention());
  assert.equal(llm.calls.length, 1, "the preview gates no think");
});

test("an operator preview over a pending line leaves that line pending, and its voice.done ends nothing", async () => { // @spec CTX-THINK-CTRL-011, CTX-THINK-SAY-005
  const { cortex, llm, statuses } = setup();
  await cortex.onEvent(event("brain.say", { id: "reflex-1", text: "Oof.", emotion: "surprised" }, "salience"));
  await cortex.onEvent(previewSay());
  await cortex.onEvent(event("voice.done", { id: PREVIEW_ID, seq: 0, sink: "dashboard", preview: true }));
  await cortex.think(mention());
  assert.equal(llm.calls.length, 0, "the reflex line still plays");
  assert.ok(!statuses().includes("idle"));
  await cortex.onEvent(event("voice.done", { id: "reflex-1", seq: 0, sink: "x" }));
  assert.equal(statuses().at(-1), "idle");
});

test("a brain.say marked preview enters neither working memory nor the pending lines, whatever its source", async () => { // @spec CTX-THINK-EVT-013, CTX-THINK-EVT-003, CTX-THINK-EVT-004, CTX-CTXT-FALL-001
  const { cortex, llm } = setup();
  await cortex.onEvent(event("brain.say", { id: PREVIEW_ID, text: "a preview from me", emotion: "neutral", reason: "operator", preview: true }, "cortex"));
  await cortex.onEvent(event("brain.say", { id: "p2", text: "a preview from elsewhere", emotion: "neutral", preview: true }, "salience"));
  assert.equal(cortex.ctx.transcript("Coco"), "", "no self line for a preview");
  await cortex.think(mention());
  assert.equal(llm.calls.length, 1, "a foreign preview is not pending");
  await cortex.onEvent(event("brain.say", { id: "s1", text: "on stream", emotion: "neutral" }, "salience"));
  assert.match(cortex.ctx.transcript("Coco"), /on stream/, "an ordinary line still enters working memory");
});
