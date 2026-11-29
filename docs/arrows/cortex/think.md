# Arrow: cortex/think

The think pipeline's frame: the subscription and event handling, the gates and the thinking flag, saying a line and its latency stamps, the control commands and the status machine, test injection, startup, health and shutdown. A leaf of the [cortex](../../intent/cortex/cortex-design.md) sub-HLD.

## Status

**PARTIAL.** 57 specs: 56 implemented, 0 gaps, 1 deferred (CTX-THINK-REPLAN-001, dynamic speech, deferred until a playback position, the interrupted-thought stack, a re-think inside the latency budget and live vision exist). The early reply's event and gate changes (CTX-THINK-EVT-001, 009, CTX-THINK-GATE-001, CTX-THINK-SAY-006, CTX-THINK-START-002) closed with #225.

Orientation:

- Design: [think-design.md](../../intent/cortex/think/think-design.md); the think pipeline, the no-line exit and the no-progress valve are the [cortex](../../intent/cortex/cortex-design.md) sub-HLD's.
- Cross-segment edges: subscribes through event-bus at start mode `latest`; reports to control-plane's heartbeat contract on the shared-runtime bootstrap; waits for model-backends' `ping()`; reports the region-hooks critic hook's health; pushes events into working-memory's `Context`; salience waits on its `brain.status`.

## Decisions applied

Owner decisions of 2026-11-01 on the audit questions (P product, B bug, R robustness, S small choice) that fall in this leaf, each with the spec that carries it; the others are in [context](context.md) and [checks](checks.md).

1. **R4** Runtime `deps.llm` → every `llm.chat` and `llm.stream` outcome feeds it through `tracked()`. `CTX-THINK-HEALTH-003`.
2. **R1** Failed status publish on the early gates, and a rejected unawaited think → logged. `CTX-THINK-GATE-008`.
3. **P8** Restart replay → start mode `latest`. `CTX-THINK-EVT-001`.
4. **P7** Operator `say` → the override of mute, pause and busy. `CTX-THINK-CTRL-006`.
5. **S28** Speaking-timeout release → publish `idle` (or `muted`) when it fires. `CTX-THINK-GATE-009`.
6. **S29** `forget_context` → also clears the last vision summary. `CTX-THINK-CTRL-004`.
7. **R4** Bedrock ping always true → the heartbeat `detail` says `llm` is not probed; `deps.llm` reads `n/a` until the first reply. `CTX-THINK-HEALTH-004`.
8. **R3** Readiness → `ready` once the `cortex` consumer group exists. `CTX-THINK-START-003`.

## Barge-in and echo gate

CTX-THINK-EVT-010 (end pending lines on `voice.stop`), CTX-THINK-GATE-010 (no abort) and CTX-THINK-GATE-011 (late interrupted `voice.done` ignored) are `[x]`; CTX-THINK-REPLAN-001 is `[D]`. Design: [line](../../intent/cortex/line/line-design.md#interruption) Interruption and the HLD's Barge-in and echo gate protocol.

## Key Findings

1. **Status publishes are guarded** — the three early gates log a failed `brain.status` publish (`statusLogged` in `cortex.ts`), and the unawaited think logs a rejection.
2. **Speaking release is published** — `startSpeaking` in `cortex.ts` arms a timer that publishes `idle`/`muted` when `speaking_timeout_ms` elapses without progress; `voiceBusy()` keeps the lazy check.
3. **Readiness follows the group** — `startCortex` in `startup.ts` awaits `Bus.resetGroup("cortex")` before it subscribes at start mode `latest` and reports `ready`.
4. **`deps.llm` follows replies** — `trackLlm` in `startup.ts` wraps `llm.chat` in `tracked()` and `llm.stream` in `trackStream` (an abort or an abandoned stream is ok); `main.ts` owns `llmOk` and `llmProbed`.
5. **`forget_context` relies on `Context.clear`** — the cortex calls `ctx.clear()`, which also resets `lastVision` (working-memory).
6. **Own-vs-other `brain.say` depends on the bus source string** — `ev.source !== "cortex"` in `cortex.ts` ties behaviour to `new Bus("cortex")` built by the bootstrap.
7. **Critic misconfiguration fails through the bootstrap** — the `Module` constructor throws for an unusable critic config (`packages/modules/src/index.ts`) while `cortexMain` builds the critic, so it takes the `fatal` path and exits 1 (`CTX-THINK-START-005`).

## Architecture

**Key Components:**
1. `cortex.ts` — `Cortex` class: event handling, the think frame and its gates, the `brain.status` state machine (`idle`/`thinking`/`speaking`/`muted`), control commands, `say()` and the pending lines.
2. `startup.ts` — `waitForLlm` ping loop (infinite, reports degraded), `startCortex` (idle, group reset, subscribe at `latest`, then `ready`), `trackLlm` (every `chat` and `stream` outcome feeds `deps.llm`).
3. `health.ts` — heartbeat spec (`mode`, `deps.llm`); `main.ts` adds the critic hook's `hook.cortex.critic` dependency and pings it (`CTX-THINK-HEALTH-006`, `CTX-THINK-HEALTH-007`).
4. `main.ts` — `cortexMain` on the shared `runService` bootstrap: provider, critic, `Cortex`, `waitForLlm`, `startCortex`; `index.ts` only calls `runCortex()`.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: cortex)

### LLD
- docs/intent/cortex/cortex-design.md (sub-HLD)
- docs/intent/cortex/think/think-design.md

### EARS
- docs/intent/cortex/think/think-specs.md (57 specs, prefix `CTX-THINK`: 56 `[x]`, 0 `[ ]`, 1 `[D]`)

### Tests
`@spec CTX-THINK-` annotations are in:
- services/cortex/test/cortex.dispositions.test.ts
- services/cortex/test/cortex.region.test.ts
- services/cortex/test/cortex.release.test.ts
- services/cortex/test/cortex.stop.test.ts
- services/cortex/test/cortex.stream.test.ts
- services/cortex/test/fallback.test.ts
- services/cortex/test/health.test.ts
- services/cortex/test/main.test.ts
- services/cortex/test/mock.test.ts
- services/cortex/test/partial.test.ts
- services/cortex/test/provisional.test.ts
- services/cortex/test/startup.test.ts
- services/cortex/test/timing.test.ts
- services/cortex/test/tools.test.ts

### Code
`@spec CTX-THINK-` annotations are in:
- services/cortex/src/cortex.ts
- services/cortex/src/health.ts
- services/cortex/src/main.ts
- services/cortex/src/startup.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Event handling | CTX-THINK-EVT-001 to CTX-THINK-EVT-012 | 12 | 0 | 0 |
| Think gating | CTX-THINK-GATE-001 to CTX-THINK-GATE-013 | 13 | 0 | 0 |
| Saying | CTX-THINK-SAY-001 to CTX-THINK-SAY-010 | 10 | 0 | 0 |
| Control | CTX-THINK-CTRL-001 to CTX-THINK-CTRL-007 | 7 | 0 | 0 |
| Test injection | CTX-THINK-INJ-001 to CTX-THINK-INJ-002 | 2 | 0 | 0 |
| Startup and shutdown | CTX-THINK-START-001 to CTX-THINK-START-005 | 5 | 0 | 0 |
| Health | CTX-THINK-HEALTH-001 to CTX-THINK-HEALTH-007 | 7 | 0 | 0 |
| Interruptible speech | CTX-THINK-REPLAN-001 | 0 | 1 | 0 |

**Summary:** 57 specs: 56 implemented, 1 deferred, 0 gaps.
