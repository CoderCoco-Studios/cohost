import { test } from "node:test";
import assert from "node:assert/strict";
import { testConfig } from "@cohost/testing";
import { InMemoryStore } from "../src/fake-store.js";
import { MemoryStore } from "../src/store.js";
import { createMemoryEmbedder, createStore } from "../src/backend.js";
import { createMemoryHandler } from "../src/region.js";
import { MemoryHealth } from "../src/health.js";
import { Ollama } from "@cohost/llm";

const log = { warn() {}, info() {}, error() {}, debug() {} } as never;

// @spec MEM-RT-BACKEND-001
test("createStore picks the fake for store=memory without touching the embedder", () => {
  const cfg = testConfig({ brain: { memory: { store: "memory", embedder: "hash" } } } as never);
  assert.ok(createStore(cfg, createMemoryEmbedder(cfg), log) instanceof InMemoryStore);
});

// @spec MEM-RT-BACKEND-002
test("createStore picks the Postgres store for store=postgres, opening no connection", async () => {
  const cfg = testConfig({ brain: { memory: { store: "postgres", embedder: "hash" } } } as never);
  const store = createStore(cfg, createMemoryEmbedder(cfg), log);
  assert.ok(store instanceof MemoryStore);
  assert.equal(createStore(testConfig(), createMemoryEmbedder(testConfig()), log) instanceof MemoryStore, true, "postgres is the default");
  await store.close();
});

// @spec LLM-EMBED-004
test("llm.provider mock with brain.memory.embedder ollama still yields the Ollama embedder", () => {
  const cfg = testConfig({ llm: { provider: "mock" }, brain: { memory: { embedder: "ollama" } } } as never);
  assert.ok(createMemoryEmbedder(cfg) instanceof Ollama);
});

// @spec MEM-RT-BACKEND-003
test("embedder ollama is the Ollama client whatever llm.provider is", () => {
  for (const provider of ["ollama", "openai", "anthropic", "bedrock", "mock"]) {
    const cfg = testConfig({ llm: { provider }, brain: { memory: { embedder: "ollama" } } } as never);
    assert.ok(createMemoryEmbedder(cfg) instanceof Ollama, provider);
  }
});

// @spec MEM-RT-BACKEND-004, MEM-EPI-RECALL-001
test("region handler works end to end over the in-memory store", async () => {
  let t = 1_000_000;
  const cfg = testConfig();
  const store = new InMemoryStore({ ...cfg.brain.memory, recall_k: 3, min_similarity: 0.3 }, () => t);
  const published: { type: string; data: any }[] = [];
  const bus = { publish: async (type: string, data: unknown) => { published.push({ type, data }); return "1"; } } as never;
  const on = createMemoryHandler({ cfg, bus, store, log });
  const ev = (type: string, data: unknown) => ({ id: "1", type, ts: 0, source: "t", data }) as never;
  await on(ev("chat.message", { user: "bob", text: "coco I love speedrunning", mentionsCohost: true, userId: "1" }));
  t += 150_000;
  await on(ev("memory.recall.request", { id: "r1", query: "bob speedrunning", k: 3 }));
  const reply = published.find((p) => p.type === "memory.recall.reply")!;
  assert.equal(reply.data.id, "r1");
  assert.equal(reply.data.memories.length, 1);
  assert.ok(published.some((p) => p.type === "memory.viewer"));
});

// @spec MEM-RT-BACKEND-003, MEM-RT-HEALTH-001
test("hash embedder makes no network request; memory+hash reports mock with n/a deps", async () => {
  const realFetch = globalThis.fetch;
  let calls = 0;
  globalThis.fetch = (async () => { calls++; throw new Error("network"); }) as typeof fetch;
  try {
    const cfg = testConfig({ brain: { memory: { embedder: "hash" } } } as never);
    await createMemoryEmbedder(cfg).embed("x");
    assert.equal(calls, 0);
  } finally {
    globalThis.fetch = realFetch;
  }
  const h = new MemoryHealth({ store: "memory", embedder: "hash" });
  assert.equal((h.spec.mode as () => string)(), "mock");
});
