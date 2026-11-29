import { test } from "node:test";
import assert from "node:assert/strict";
import { ModuleSchema } from "@cohost/config";
import { Module } from "@cohost/modules";
import { MockProvider, type ChatProvider } from "@cohost/llm";
import { EMOTIONS } from "@cohost/config";
import { FakeBus, event, recordingLog, silentLog, testConfig, waitFor } from "@cohost/testing";
import { Cortex } from "../src/cortex.js";
import type { CriticInput, CriticOutput } from "../src/critic.js";
import { waitForLlm } from "../src/startup.js";

const critic = new Module<CriticInput, CriticOutput>("critic", ModuleSchema.parse({}), {} as never, { rules: () => ({ ok: true }) }, silentLog);
const focus = { reason: "mentioned", score: 1, focus: { kind: "chat" as const, who: "bob", text: "hey Coco, how are you?", mention: true } };

function setup(cfgOver: Record<string, unknown> = {}) {
  const cfg = testConfig({ llm: { provider: "mock" }, ...cfgOver });
  const bus = new FakeBus();
  const cortex = new Cortex({ cfg, bus, llm: new MockProvider(cfg.llm), critic, log: recordingLog().log, loadPersonality: () => "You are Coco." });
  return { bus, cortex };
}

// @spec CTX-THINK-START-002
test("mock provider: attention.focus produces a brain.say with text and a valid emotion", async () => {
  const { bus, cortex } = setup({ brain: { memory: { recall_k: 0 } } });
  await cortex.think(focus);
  const [say] = bus.of("brain.say");
  assert.ok(say!.text.length > 0);
  assert.ok((EMOTIONS as readonly string[]).includes(say!.emotion));
});

// @spec CTX-THINK-START-002, CTX-PROV-019
test("mock provider: a provisional focus is answered on its confirm, not before", async () => {
  // Nothing answers the viewer-notes request here, so the think's wait for it is cut short to keep the test quick.
  const { bus, cortex } = setup({ brain: { memory: { recall_k: 0 }, cortex: { recall_timeout_ms: 50 } } });
  const early = { utteranceId: "u1", seq: 0, focus: { kind: "speech" as const, who: "bob", text: "hey Coco, how are", mention: true } };
  await cortex.onEvent(event("attention.focus", { reason: "mentioned", score: 1, provisional: true, ...early }, "salience"));
  await new Promise((r) => setTimeout(r, 60));
  assert.equal(bus.of("brain.say").length, 0, "nothing is said while held");
  await cortex.onEvent(event("attention.resolve", { utteranceId: "u1", seq: 0, outcome: "confirm", reason: "mentioned", score: 1, focus: { ...early.focus, text: "hey Coco, how are you?" } }, "salience"));
  await waitFor(() => bus.of("brain.say").length === 1, "brain.say on the confirm");
  const [say] = bus.of("brain.say");
  assert.ok(say!.text.length > 0);
  assert.ok((EMOTIONS as readonly string[]).includes(say!.emotion));
});

// @spec CTX-CTXT-RECALL-003
test("no memory region: recall times out after recall_timeout_ms and the cortex still speaks", async () => {
  const { bus, cortex } = setup({ brain: { memory: { recall_k: 3 }, cortex: { recall_timeout_ms: 50 } } });
  await cortex.think(focus);
  await waitFor(() => bus.of("memory.recall.request").length === 1, "recall request");
  assert.equal(bus.of("brain.say").length, 1);
});

// @spec CTX-THINK-START-001, CTX-THINK-HEALTH-002
test("waitForLlm: mock answers at once; a dead backend is logged and reported degraded until it recovers", async () => {
  let downs: string[] = [];
  await waitForLlm(new MockProvider({ model: "m" }), { log: silentLog, onDown: (d) => downs.push(d) });
  assert.deepEqual(downs, []);

  let n = 0;
  const flaky: ChatProvider = { name: "ollama", model: "q", chat: async () => "", complete: async () => { throw new Error("not used"); }, stream: () => { throw new Error("not used"); }, ping: async () => ++n > 2, lastError: "cannot reach ollama" };
  const oks: boolean[] = [];
  downs = [];
  await waitForLlm(flaky, { log: silentLog, setOk: (o) => oks.push(o), onDown: (d) => downs.push(d), sleep: async () => {} });
  assert.deepEqual(oks, [false, false, true]);
  assert.equal(downs.length, 2);
  assert.match(downs[0]!, /ollama\/q.*cannot reach ollama/);
});
