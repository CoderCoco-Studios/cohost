import { type Bus } from "@cohost/bus";
import { retryWithBackoff, tracked } from "@cohost/shared";
import type { Logger } from "@cohost/config";
import type { ChatEvent, ChatProvider } from "@cohost/llm";
import type { Cortex } from "./cortex.js";

export interface WaitForLlmOptions {
  log: Logger;
  /** Called after every ping with its result (feeds `deps.llm`). */
  setOk?: (ok: boolean) => void;
  /** Called on each failed ping with a human-readable reason (the degraded heartbeat hook). */
  onDown?: (detail: string) => void;
  sleep?: (ms: number) => Promise<unknown>;
  retryMs?: number;
}

// @spec CTX-THINK-START-001, CTX-THINK-HEALTH-002
/**
 * Block until the model backend answers `ping()`. Never silent and never fatal:
 * every miss is logged and reported through `onDown`, so a supervisor sees `degraded`
 * instead of a service that just hangs. The mock provider answers immediately.
 */
export async function waitForLlm(llm: ChatProvider, o: WaitForLlmOptions): Promise<void> {
  class PingMiss extends Error {}
  const retryMs = o.retryMs ?? 3000;
  await retryWithBackoff(async () => {
    const ok = await llm.ping();
    o.setOk?.(ok);
    if (!ok) throw new PingMiss("ping failed");
  }, {
    baseMs: retryMs, maxMs: retryMs, factor: 1, // a fixed 3 s
    isFatal: (err) => !(err instanceof PingMiss), // a ping that throws is not an unreachable backend: it propagates as before
    sleep: o.sleep ? async (ms) => { await o.sleep!(ms); } : undefined,
    onFailure: () => {
      const detail = `model backend unreachable (${llm.name}/${llm.model})${llm.lastError ? `: ${llm.lastError}` : ""}`;
      o.log.warn({ provider: llm.name, model: llm.model, error: llm.lastError }, "waiting for the model backend...");
      o.onDown?.(detail);
    },
  });
}

/** Every bus event type the cortex reads. */
// @spec CTX-THINK-EVT-001, CTX-CTXT-FORGET-001
const CORTEX_EVENTS = [
  "chat.message", "chat.removed", "speech.heard", "vision.summary", "brain.say", "brain.clause", "voice.utterance", "voice.playing", "voice.done", "voice.stop", "voice.failed",
  "attention.focus", "attention.resolve", "memory.recall.reply", "memory.notes.reply", "memory.viewer", "affect.state", "tool.catalog", "tool.result", "control",
] as const;

export interface StartCortexOptions {
  bus: Pick<Bus, "resetGroup" | "subscribe">;
  cortex: Pick<Cortex, "status" | "onEvent">;
  heartbeat: { ready(): void };
  /** The subscription loop ended with an error. */
  onFatal: (err: unknown) => void;
}

// @spec CTX-THINK-START-003, CTX-THINK-EVT-001
/**
 * Go idle, make sure the `cortex` consumer group exists at the stream's newest entry, subscribe at
 * start mode `latest`, and only then report `ready`. `resetGroup` is awaited because `subscribe`
 * creates its group asynchronously and gives the caller no signal when it has.
 */
export async function startCortex(o: StartCortexOptions): Promise<void> {
  await o.cortex.status("idle");
  await o.bus.resetGroup("cortex");
  o.bus.subscribe({ group: "cortex", types: CORTEX_EVENTS, start: "latest" }, (ev) => o.cortex.onEvent(ev)).catch(o.onFatal);
  o.heartbeat.ready();
}

/**
 * A reply stream as cortex's dependency health sees it: a stream that ends, is abandoned by its consumer, or stops because the
 * consumer aborted its signal counts as ok; a stream that throws otherwise counts as down (CTX-THINK-HEALTH-003).
 */
// @spec CTX-THINK-HEALTH-003
async function* trackStream(inner: AsyncGenerator<ChatEvent>, signal: AbortSignal | undefined, set: (ok: boolean) => void): AsyncGenerator<ChatEvent> {
  let failed = false;
  try {
    for await (const ev of inner) yield ev;
  } catch (err) {
    failed = !signal?.aborted;
    throw err;
  } finally {
    set(!failed);
  }
}

// @spec CTX-THINK-HEALTH-003
/**
 * The provider as cortex's dependency health sees it: every `chat` and `stream` outcome is reported to `set` (ok after a reply, not
 * ok after a failure, CTX-THINK-HEALTH-003). `complete()` passes through untracked.
 */
export function trackLlm(llm: ChatProvider, set: (ok: boolean) => void): ChatProvider {
  return {
    get name() { return llm.name; },
    get model() { return llm.model; },
    get lastError() { return llm.lastError; },
    get pingIsNominal() { return llm.pingIsNominal; },
    chat: tracked((m, opts) => llm.chat(m, opts), set),
    complete: (m, req) => llm.complete(m, req),
    stream: (m, opts) => trackStream(llm.stream(m, opts), opts?.signal, set),
    ping: () => llm.ping(),
  };
}
