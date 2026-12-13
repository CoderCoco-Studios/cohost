/**
 * reflect: the reflection pass, the entry point of the Compose one-shot `reflect` that the app's Reflect action runs as the
 * memory unit while the memory service is stopped.
 *
 * Reads everything remembered since the last reflection, asks the LLM what the co-host should carry forward, and appends it to
 * the "## Learned" section of the personality. The pass cannot write the settings store: it leaves the new text in the
 * personality outbox under its data directory, and the app applies it once the container has exited 0. This is how the
 * personality drifts over time instead of resetting every stream. The last line it prints says what the pass did.
 */
import { createChatProvider } from "@cohost/llm";
import { createMemoryEmbedder, createStore } from "./backend.js";
import { personalityThroughOutbox, runReflectCommand } from "./reflect-run.js";
import { startOneShot } from "./oneshot.js";

// @spec MEM-RT-START-007, MEM-REFLECT-017
const { log, cfg } = await startOneShot("reflect");
const llm = createChatProvider(cfg.llm);
const memory = createStore(cfg, createMemoryEmbedder(cfg), log);

// The personality is read from the projection; the new text goes to the outbox with the hash of the text read, and the app
// writes it into the settings store (settings-store STORE-OUT-001, STORE-OUT-002).
// @spec STORE-OUT-001, MEM-REFLECT-007, MEM-REFLECT-016
await runReflectCommand({ cfg, llm, memory, log, ...personalityThroughOutbox(), now: () => new Date() });
