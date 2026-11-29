# Arrow: cortex

The language region: the only service that calls the chat LLM. Turns `attention.focus` into a spoken `brain.say` via recall, prompt, LLM, parse and critic, and reports `brain.status`.

## Status

**PARTIAL.** The spec file holds 286 specs: 285 `[x]`, 0 `[ ]`, 1 `[D]` (CTX-THINK-REPLAN-001, dynamic speech). The early reply (CTX-PROV, CTX-PROV-INTJ, and CTX-THINK-EVT-001, 009, CTX-THINK-GATE-001, CTX-THINK-SAY-006, CTX-THINK-START-002) closed with #225. The LLD has an open question (a repeat on a mention).

## Spoken fallback line

Design: LLD § Fallback acknowledgement. The transcript marks a line replaced by a fallback; the next reply gets a hint stating the base chance (`brain.cortex.fallback_ack_chance`, 0.25) and the model decides in character; nothing enforces the rate, so it drifts. `CTX-THINK-EVT-008`, `CTX-CTXT-FALL-001` to `007`. `voice.failed` is subscribed in `startup.ts`; `cortex.ts` keeps the pending glitch and consumes it when the reply that carried its hint is published; `prompt.ts` renders the one `## Now` line (`glitchLine`).

## Viewer notes

Design: LLD § Viewer notes. `CTX-CTXT-VIEWER-001` to `004` (familiarity line from memory's `regular` flag, keyed by `viewerKey`; a `memory.viewer` without `platform` makes no note) and `CTX-CTXT-NOTES-001` to `011` (`notesViewers` and `fetchNotes` in `cortex.ts`, requested in parallel with recall under one deadline; `matchNotes` matches reply entries by platform and user id, else by name; `peopleBlock` in `prompt.ts`). `CTX-CTXT-FORGET-001` to `003`: `chat.removed` calls `ctx.forget` and, for `scope: user`, deletes that viewer's familiarity note; the think in flight is not aborted and builds its prompt, after the recall and notes replies, from the window and notes as they then stand.

## Streamed reply

Design: LLD §§ The think pipeline, Streaming the reply, Critic, Repetition check. `services/cortex/src/clauses.ts` holds the pure parts: `readHead` (the leading `Name:`, `[emotion]` and `[gesture:name]`, decided at the first non-tag character, at 80 characters, or at the end), `cutClause` (boundaries, `clause_min_chars`/`clause_max_chars`, bracketed spans) and `cleanClause`. `cortex.ts` `readReply` reads `llm.stream` under an `AbortSignal`: with a `rules` critic each clause is checked as it arrives (critic on the first clause only, then repetition, then the mute and busy re-check) and published; with an `llm` or `http` critic the whole reply is read, criticised once and then cut. The first clause is `brain.say` (`more` unless it is the whole reply); later clauses are `brain.clause` with `seq` from 1; exactly one closing `brain.clause` (`last`, `through`, optional `cut`: `repeat`, `muted`, `busy`, `length`, `stopped`) closes each line that had `more`. `closeLine` aborts the stream before the closing event. `stop()` is async and closes an open line as `stopped`. The cortex's own `brain.clause` extends its working-memory line (`extendSelf`). `trackLlm` in `startup.ts` tracks `stream()` outcomes (CTX-THINK-HEALTH-003). A reply line's release record (`Pending`, `armValve`, `settle`) releases a streamed line by its players' completion, by the claim window and failure condition, or by the valve; released lines are kept in `retired` (bounded) until their closing clause reads back, so a `voice.failed` queued before the release still applies its mark and a late failure still judges who played (CTX-LINE-REL-016, CTX-LINE-FALL-009).

A round that offers no tools ends its text at the first newline and aborts the stream (CTX-LINE-STREAM-004); a round that offers tools is read to its end (see The tool loop).

## The tool loop

Design: LLD § The tool loop. Specs CTX-TOOL-001 to 041. `cortex.ts` `readReply` runs the rounds of one reply inside one streamed line; `offerFor` and `originOf` decide the offer; `prompt.ts` renders the `## Tools` block, the tool notice and quoted results.

- **Offer.** The latest `tool.catalog` is used for three of its intervals; the origin comes from the focus kind (speech by source, guest for an unlisted source, chat, reminder, vision and idle). The origin allows the offered tools: any for speech, reads for reminder, read tools marked `chat` for chat and guest, none for vision and idle. The offer is fixed for the think. A round offering no tools passes no `tools` option; a round offering tools passes `maxTokens` as `tools.reply.max_tokens`.
- **Rounds.** A round's text is published as clauses before its calls run; the calls become `tool.request`s with the reply's origin, the round, `listed` and `injected`. Reads of a round are published together and awaited together; a round with an acting call runs its calls one at a time. Each result returns as a `tool` message quoted with `quoteUntrusted(content, tools.max_result_chars)`; the assistant message of the round is appended unchanged. Calls past `tools.reply.max_calls` in one round, invalid calls and calls to a tool that is not offered are answered locally and not requested.
- **Limits.** `tools.reply.max_rounds` rounds that ended in calls, or `tools.reply.budget_ms` since the first request, make the next round final: it keeps the same tools and answers its calls `No more tool calls.`. A second final round that calls again ends the reply `cut` `tools`, after what was said or after the built-in line.
- **Waits.** A wait lasts `tools.timeout_ms` + 2000 ms, plus `tools.confirm_timeout_ms` for an acting tool other than `timer`; no answer in time is the error `The tool did not answer in time.`. The valve does not run during a wait; the end of a wait counts as progress. `brain.status` renews `waiting for <tool>` and `tool round <n>` every half valve interval. After `tools.reply.filler_after_ms` with no clause out, one filler line (`think` emotion, never the one used last) is spoken.
- **Gates.** The mute and busy re-check runs at the start of each round and before each request. A mute, pause or `voice.stop` naming the line ends a wait; the requests already published are not cancelled and their late results are ignored.
- **Failures.** A stream that fails before any clause, with no wait run, is a failed think. After a wait, the built-in line `Sorry, I couldn't find that out.` is spoken and the reply closes `failed`.
- **Critics.** `rules` checks the first model clause with the critic and each later clause for repetition across rounds; the filler and the built-in line are not shown to the critic or the repetition check. `llm` and `http` collect the text of all rounds (spoken by none of it until the last round ends), criticise it once and publish it as one reply.
- **Cut-off calls.** A round that offered tools and finished `length` runs none of its calls and ends the reply `cut` `length`; the heartbeat detail says a tool call was cut off until a later tool round is clean (CTX-TOOL-HEALTH-009). `deps.tools` is `ok`, `down` or `n/a` from the catalog (CTX-TOOL-HEALTH-008).
- **Timing.** The first clause carries `toolStartedAt` when a request came before it, and `toolEndedAt` when the wait that held it back completed (CTX-THINK-SAY-009).
- **Records.** No tool call or result is written to working memory or memory (CTX-TOOL-041).

## Decisions applied

Owner decisions of 2026-11-01 on the audit questions (P product, B bug, R robustness, S small choice), each with the spec that carries it.

1. **R4** Runtime `deps.llm` → every `llm.chat` and `llm.stream` outcome feeds it through `tracked()`. `CTX-THINK-HEALTH-003`.
2. **R1** Failed status publish on the early gates, and a rejected unawaited think → logged. `CTX-THINK-GATE-008`.
3. **B21** Raw model reply → logged at `debug`; timing and counts stay at `info`. `CTX-CTXT-PROMPT-007`.
4. **P8** Restart replay → start mode `latest`. `CTX-THINK-EVT-001`.
5. **P7** Operator `say` → the override of mute, pause and busy. `CTX-THINK-CTRL-006`.
6. **S28** Speaking-timeout release → publish `idle` (or `muted`) when it fires. `CTX-THINK-GATE-009`.
7. **B10** Reply length → the llm critic enforces the prompt's one short spoken line. `CTX-CHECK-CRITIC-006`.
8. **B9** Viewer note → deleted only after the reply's `brain.say` is published. `CTX-CTXT-VIEWER-003`.
9. **S29** `forget_context` → also clears the last vision summary. `CTX-THINK-CTRL-004`.
10. **S30** Empty focus text → recall falls back to the vision summary. `CTX-CTXT-RECALL-001`.
11. **P10** Tag/stop contract → working-memory owns the tags; a cortex-level test pins tags against the provider's stops. `CTX-CTXT-PROMPT-008`.
12. **R4** Bedrock ping always true → the heartbeat `detail` says `llm` is not probed; `deps.llm` reads `n/a` until the first reply. `CTX-THINK-HEALTH-004`.
13. **R3** Readiness → `ready` once the `cortex` consumer group exists. `CTX-THINK-START-003`.

## Barge-in and echo gate

CTX-THINK-EVT-010 (end pending lines on `voice.stop`), CTX-THINK-GATE-010 (no abort) and CTX-THINK-GATE-011 (late interrupted `voice.done` ignored) are `[x]`; CTX-THINK-REPLAN-001 is `[D]`. Design: LLD § Interruption and the HLD's Barge-in and echo gate protocol.

## References

### HLD
- docs/high-level-design.md

### LLD
- docs/intent/cortex/cortex-design.md

### EARS
- docs/intent/cortex/cortex-specs.md (286 specs, prefix `CTX`: 285 `[x]`, 0 `[ ]`, 1 `[D]`)

### Tests (files carrying `@spec CTX-`)
- services/cortex/test/cortex.region.test.ts
- services/cortex/test/cortex.stream.test.ts
- services/cortex/test/transcript-stops.test.ts
- services/cortex/test/cortex.dispositions.test.ts
- services/cortex/test/cortex.release.test.ts
- services/cortex/test/cortex.stop.test.ts
- services/cortex/test/cortex.test.ts
- services/cortex/test/critic.test.ts
- services/cortex/test/fallback.test.ts
- services/cortex/test/health.test.ts
- services/cortex/test/main.test.ts
- services/cortex/test/mock.test.ts
- services/cortex/test/partial.test.ts
- services/cortex/test/prompt.test.ts
- services/cortex/test/startup.test.ts
- services/cortex/test/tools.test.ts
- services/cortex/test/timing.test.ts
- services/cortex/test/transcript-stops.test.ts

### Code (files carrying `@spec CTX-`)
- services/cortex/src/cortex.ts
- services/cortex/src/clauses.ts
- services/cortex/src/critic.ts
- services/cortex/src/health.ts
- services/cortex/src/main.ts
- services/cortex/src/prompt.ts
- services/cortex/src/startup.ts
- services/cortex/package.json
- services/cortex/tsconfig.json

## Architecture

**Purpose:** Decide what to say once salience has decided to speak: gather working memory, mood, viewer notes and recalled memories, ask the LLM, filter through the critic hook, publish the line and track speaking state.

**Key Components:**
1. `cortex.ts` — `Cortex` class: event handling, think pipeline, `brain.status` state machine (`idle`/`thinking`/`speaking`/`muted`), recall request/reply, control commands, speaking-release logic.
2. `prompt.ts` — `buildMessages` (system + user prompt) and `parseReply` (emotion/gesture tags).
3. `critic.ts` — `cortex.critic` `Module` hook (rules pass-through, llm or http veto/rewrite).
4. `startup.ts` — `waitForLlm` ping loop (infinite, reports degraded), `startCortex` (idle, group reset, subscribe at `latest`, then `ready`), `trackLlm` (every `chat` and `stream` outcome feeds `deps.llm`).
5. `health.ts` — heartbeat spec (`mode`, `deps.llm`); `main.ts` adds the critic hook's `hook.cortex.critic` dependency and pings it (`CTX-THINK-HEALTH-006`, `CTX-THINK-HEALTH-007`).
6. `main.ts` — `cortexMain` on the shared `runService` bootstrap: provider, critic, `Cortex`, `waitForLlm`, `startCortex`; `index.ts` only calls `runCortex()`.

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Event handling | CTX-THINK-EVT-001 to CTX-LINE-EVT-013 | 13 | 0 | 0 |
| Think gating | CTX-THINK-GATE-001 to CTX-THINK-GATE-013 | 13 | 0 | 0 |
| Memory recall | CTX-CTXT-RECALL-001 to CTX-CTXT-RECALL-005 | 5 | 0 | 0 |
| Viewer notes | CTX-CTXT-VIEWER-001 to CTX-CTXT-VIEWER-004 | 4 | 0 | 0 |
| Viewer notes from memory | CTX-CTXT-NOTES-001 to CTX-CTXT-NOTES-012 | 12 | 0 | 0 |
| Prompt and reply | CTX-CTXT-PROMPT-001 to CTX-CTXT-PROMPT-020 | 20 | 0 | 0 |
| Fallback acknowledgement | CTX-CTXT-FALL-001 to CTX-LINE-FALL-012 | 12 | 0 | 0 |
| Critic | CTX-CHECK-CRITIC-001 to CTX-CHECK-CRITIC-013 | 13 | 0 | 0 |
| Saying | CTX-THINK-SAY-001 to CTX-THINK-SAY-010 | 10 | 0 | 0 |
| Control | CTX-THINK-CTRL-001 to CTX-LINE-CTRL-011 | 11 | 0 | 0 |
| Interruptible speech | CTX-THINK-REPLAN-001 | 0 | 1 | 0 |
| Test injection | CTX-THINK-INJ-001 to CTX-THINK-INJ-002 | 2 | 0 | 0 |
| Startup and shutdown | CTX-THINK-START-001 to CTX-THINK-START-005 | 5 | 0 | 0 |
| Health | CTX-THINK-HEALTH-001 to CTX-TOOL-HEALTH-009 | 9 | 0 | 0 |
| Repetition check | CTX-CHECK-REPEAT-001 to CTX-CHECK-REPEAT-015 | 15 | 0 | 0 |
| Streamed reply | CTX-LINE-STREAM-001 to CTX-LINE-STREAM-037 | 37 | 0 | 0 |
| Forgetting | CTX-CTXT-FORGET-001 to CTX-CTXT-FORGET-003 | 3 | 0 | 0 |
| Early reply, tools, release | CTX-PROV, CTX-PROV-INTJ, CTX-TOOL, CTX-LINE-REL | 101 | 0 | 0 |

**Summary:** 286 specs: 285 implemented, 0 gaps, 1 deferred. `node scripts/lid-check.mjs` finds no reverse orphans.

## Key Findings

1. **Status publishes are guarded** — the three early gates log a failed `brain.status` publish (`statusLogged` in `cortex.ts`), and the unawaited think logs a rejection.
2. **Speaking release is published** — `startSpeaking` in `cortex.ts` arms a timer that publishes `idle`/`muted` when `speaking_timeout_ms` elapses without `voice.done`; `voiceBusy()` keeps the lazy check.
3. **Readiness follows the group** — `startCortex` in `startup.ts` awaits `Bus.resetGroup("cortex")` before it subscribes at start mode `latest` and reports `ready`.
4. **`deps.llm` follows replies** — `trackLlm` in `startup.ts` wraps `llm.chat` in `tracked()` and `llm.stream` in `trackStream` (an abort or an abandoned stream is ok); `main.ts` owns `llmOk` and `llmProbed`.
5. **Viewer notes are consumed after the say** — `readReply` calls its `onSaid` once the first clause's `brain.say` is out; a newer note is never deleted by an older reply.
6. **Raw LLM text is `debug` only**, logged once per think in `readReply`'s `finally`; the `llm reply` info line is logged only when the reply was not stopped (`cortex.ts`).
7. **Tag/stop contract is pinned** — `transcript-stops.test.ts` captures the stop list the Ollama and OpenAI-compatible providers send (`TRANSCRIPT_STOPS` is not exported) and checks it against `TRANSCRIPT_TAGS` and the rendered transcript.
8. **`forget_context` relies on `Context.clear`** — the cortex calls `ctx.clear()`, which also resets `lastVision` (working-memory).
9. **Own-vs-other `brain.say` depends on the bus source string** — `ev.source !== "cortex"` in `cortex.ts` ties behaviour to `new Bus("cortex")` built by the bootstrap.
10. **Critic misconfiguration fails through the bootstrap** — the `Module` constructor throws for an unusable critic config (`packages/modules/src/index.ts`) while `cortexMain` builds the critic, so it takes the `fatal` path and exits 1 (`CTX-THINK-START-005`).
11. **One held think at a time** — `held` in `cortex.ts` is the provisional think of a `provisional` `attention.focus` (`openHold`); its clauses are queued on the reply's `Line` (`heldOf`, `lineOut`) and published by `drain` on release, `releaseHeld` runs the mute and busy re-check, `endHeld` aborts the stream through its signal and publishes the no-line exit unless it is a replacement. `onResolve` matches `attention.resolve` by `utteranceId` and `seq`.

## Work Required

- None open in the spec file (Spec Coverage above). The LLD's open question: a repeat on a mention.
- The early-reply readings are current intent and are written into the specs and the LLD: the no-line result publishes only its status; a held think's end publishes no status of its own when a mute, pause or operator `say` ends it; `confirmedAt` is the time the resolve arrived; an interjected release takes the final's timing.
