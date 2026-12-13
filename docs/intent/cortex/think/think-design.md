---
parent: cortex
prefix: CTX-THINK
---

# cortex/think

Describes the intended design of the cortex's think leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [think-specs.md](think-specs.md). Parent: the [cortex](../cortex-design.md) sub-HLD, which holds the think pipeline every leaf plugs into and the principles the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The think leaf is the cortex's core: the `Cortex` class that turns the events it reads into the one think in flight and the status that reports it. It owns the subscription and the handling of every event, the gates a focus passes before any model call, the thinking flag, the pending lines and the saying of a line, the control commands and the status machine, the injection flags, the startup, health and shutdown of the service, and the latency stamps a line carries. The steps of the think pipeline that build the prompt, stream the reply, run tools, hold an early reply and check a clause belong to the other leaves; this leaf is the frame they run in, and it keeps the promises of the [cortex](../cortex-design.md) sub-HLD that are about the frame: one thought at a time, a status on every exit, mute and pause read only by the cortex and salience, a backend that is down waited for and reported rather than fatal.

## Event wiring

Subscription (`startup.ts`): group `cortex`, start mode `latest`, types
`chat.message, chat.removed, speech.heard, vision.summary, brain.say, brain.clause, voice.utterance, voice.playing, voice.done, voice.stop, voice.failed,
attention.focus, attention.resolve, memory.recall.reply, memory.notes.reply, memory.viewer, affect.state, tool.catalog, tool.result, control`
(`CTX-THINK-EVT-001`; `voice.failed` carries the spoken fallback line, `CTX-THINK-EVT-008`; never
`speech.partial`: an interim transcript is not speech to the cortex, CTX-THINK-EVT-009). The service publishes `brain.status`,
`brain.say`, `brain.clause`, `voice.stop` (when a mute or pause lands while a line of its own is being spoken), `memory.recall.request`, `memory.notes.request` and `tool.request`.

Subscribing happens only after the model backend answered `ping()` (`main.ts`).
Start mode `latest` resets the `cortex` group to the stream's newest entry on every
start (`CTX-THINK-EVT-001`), so nothing published while the cortex was down or waiting
for its backend is delivered: a stale `attention.focus` must never trigger an LLM
call and a late `brain.say`. Delivery across a restart is at-most-once (event-bus).
The control plane's `fresh` start, cortex's default manifest mode
(`crates/cohost-control/src/manifest.rs`), resets the group as well; `latest` makes a
plain crash or container restart behave the same.

`ready` is reported once the `cortex` group exists (`CTX-THINK-START-003`): `startCortex`
(`startup.ts`) awaits `bus.resetGroup("cortex")`, which creates the group at
the stream's newest entry if it is missing, before it starts the subscription and
calls `heartbeat.ready()`. `Bus.subscribe` creates its group asynchronously and gives
the caller no signal when it has, so readiness cannot hang off it.

| Event in | Handling | Evidence |
|----------|----------|----------|
| `chat.message`, `speech.heard`, `vision.summary` | `ctx.push(ev)` into the `Context` window (`brain.working_memory_events`, default 24) | `cortex.ts` |
| `brain.say` (any source) | `ctx.pushSelf(text, emotion)`; if `ev.source !== "cortex"` also add `d.id` to the pending lines with the time and arm its speaking-timeout release (`startSpeaking`) | `cortex.ts` |
| `brain.clause` (the cortex's own) | add the clause text to the line's `self` entry (`ctx.extendSelf(id, seq, text)`); a clause for an entry the window no longer holds changes nothing | `cortex.ts` |
| `voice.utterance`, `voice.playing` | for a pending line: count as progress for the valve; `voice.playing` also records the publishing sink as a player of the line ([Releasing a streamed line](../line/line-design.md#releasing-a-streamed-line)) | `cortex.ts` |
| `voice.done` | for a pending line: record that sink as having completed the line when the clause is the line's last produced clause or the done is `final` or `interrupted`, count it as progress, and end the line when its release rule holds ([Releasing a streamed line](../line/line-design.md#releasing-a-streamed-line)); once no line is pending, publish `brain.status` `muted` (muted or paused) else `idle`. Whether or not the line is still pending, an interrupted `voice.done` with `spokenText` records it as what was heard (`markHeard`, see [Repetition check](../checks/checks-design.md#repetition-check)), and a `voice.done` that is flagged neither interrupted nor `final` clears an earlier record that nobody heard the line | `cortex.ts` |
| `voice.stop` | end every pending line the order names (all when `ids` is absent) and stop reading the stream of each such line that is still being streamed; once no line is pending, publish `brain.status` `muted` (muted or paused) else `idle`; a think that has not published its first clause is left alone (see Interruption). The stops cortex publishes itself ([Stopping its own line on a mute or pause](../line/line-design.md#stopping-its-own-line-on-a-mute-or-pause)) take this path too | `CTX-THINK-EVT-010`, `CTX-THINK-GATE-010` |
| `voice.failed` | a streamed line: only that sink stops playing it, and the reply ends only under the two conditions of [Releasing a streamed line](../line/line-design.md#releasing-a-streamed-line). With `fallback`: mark the line's transcript entry and keep a pending glitch for the next reply; without `fallback`: record what was heard, the clauses before the failed `seq` (the empty string when that is clause 0), by `markHeard` when no other sink has played the line (see [Fallback acknowledgement](../context/context-design.md#fallback-acknowledgement)). A line that is not streamed: the same records, and nothing else changes | `CTX-CTXT-FALL-002`, `CTX-CTXT-FALL-003`, `CTX-CTXT-FALL-007` |
| `attention.focus` | `this.think(...)` not awaited, so the recall reply can be delivered; a rejection is logged. A focus flagged `provisional` starts a provisional think, and any other focus discards a held one ([Provisional think](../early-reply/early-reply-design.md#provisional-think)) | `cortex.ts` |
| `attention.resolve` | confirm or withdraw the provisional think of that `utteranceId`; a confirm for an utterance cortex holds no think for is an ordinary focus ([Provisional think](../early-reply/early-reply-design.md#provisional-think)) | |
| `memory.recall.reply` | resolve the pending recall with the same `id`; unknown or late ids ignored | `cortex.ts` |
| `memory.notes.reply` | resolve the pending notes request with the same `id`; unknown or late ids ignored (`CTX-CTXT-NOTES-003`) | `cortex.ts` |
| `memory.viewer` | build or clear a one-line note for that viewer, keyed by platform and user id | `cortex.ts` |
| `chat.removed` | `ctx.forget(removal)`; for `scope: user`, also delete that viewer's familiarity note ([Forgetting removed chat](../context/context-design.md#forgetting-removed-chat)); a think already in flight is not aborted: an ordinary think reads the window and the notes as they stand when its prompt is built, and a provisional think uses the window snapshotted at its start (CTX-PROV-005) (`CTX-CTXT-FORGET-001` to `CTX-CTXT-FORGET-003`) | `cortex.ts` |
| `affect.state` | store as the latest `Mood` | `cortex.ts` |
| `tool.catalog` | store as the latest catalog with its arrival time; it is current for three of its own `intervalMs` and absent after that ([tools](../../tools/tools-design.md) Tools and the catalog) | `cortex.ts` |
| `tool.result` | resolve the pending tool request with the same `id`; unknown or late ids ignored ([The tool loop](../tools/tools-design.md#the-tool-loop)) | `cortex.ts` |
| `control` | see Control commands | `cortex.ts` |

Own versus other lines are distinguished purely by the bus source string:
`ev.source !== "cortex"` (`cortex.ts`) depends on `new Bus("cortex", ...)`
(`main.ts`). The cortex's own line is added to the pending lines inside `say()` before
it publishes; lines from salience reflexes or the operator are added on arrival. A line marked `preview` (an operator preview, event-bus BUS-EVT-064) is never pending and never enters working memory, whoever published it (`CTX-THINK-EVT-013`): it plays in the operator's dashboard tab only, so it holds back no think and is not part of the conversation. Pending
lines are a map by `brain.say` id, not a single id: a line stays pending until its own
release (a `voice.done` for it, below) or its valve, so an operator `say` over a playing line does not forget it
(`CTX-THINK-SAY-005`). Each own pending line is marked as a reply (published by a think) or not (the operator's `say`); only a reply line is stopped by a mute. A pending line is the whole reply, whatever the number of clauses; a line from a reflex or an operator `say` is one clause and is released by its first `voice.done`.

## The gates

`think(focus)` (`cortex.ts`) runs the steps of the [think pipeline](../cortex-design.md#the-think-pipeline) in order. Its first steps are this leaf's:

1. Gates, in order, each publishing a status and returning without an LLM call: already `thinking` with an ordinary think → `thinking` with the new reason (a held provisional think never counts, [early-reply](../early-reply/early-reply-design.md#provisional-think)); `muted || paused` → `muted`; `voiceBusy()` → `speaking`. A failed publish on these paths is logged and the think returns (`CTX-THINK-GATE-008`; `statusLogged`, `cortex.ts`).
2. Set `thinking = true` (cleared in `finally`, `cortex.ts`) and publish `thinking` with `focus.reason` as detail (CTX-THINK-SAY-002).

`voiceBusy()` reports a line pending until that line is released; the release rules of a streamed line are the [line](../line/line-design.md#releasing-a-streamed-line) leaf's, and the no-progress valve that ends a stuck line is the sub-HLD's ([Worst-case bounds and the no-progress valve](../cortex-design.md#worst-case-bounds-and-the-no-progress-valve)): when it fires and no other line is pending it publishes `idle` (or `muted`), and stays silent while a think is in flight (CTX-THINK-GATE-004, CTX-THINK-GATE-009).

Any thrown error is logged `think failed` and publishes `idle` (publish failure swallowed, `cortex.ts`) when nothing was published and no tool wait has run in the think (CTX-THINK-SAY-003); after a clause was published the reply ends cut ([line](../line/line-design.md#streaming-the-reply), Failure). A think that ends without a line takes the [no-line exit](../cortex-design.md#the-no-line-exit-and-the-single-status-rule).

## Saying a line

A think's first clause is published by `publishOut` inside `readReply` (`cortex.ts`): it adds the line to the pending lines (`startSpeaking`) before it publishes the `brain.say`, and once the publish has succeeded it calls the think's `onSaid` callback, which deletes the viewer note the reply used and consumes a pending glitch the prompt carried ([context](../context/context-design.md#recall-and-notes)); a publish that fails leaves the line not pending. `say()` is the operator's path only: it marks its line pending under the `control`'s `id`, or a fresh UUID when the `control` carries none (CTX-THINK-CTRL-008), publishes the `brain.say` under that id and publishes `speaking` (CTX-THINK-CTRL-006). After a think's first clause the cortex publishes `brain.status` `speaking` with that clause's text as detail (CTX-THINK-SAY-001); later clauses publish no status of their own. While one of its own lines is pending the cortex starts no other think (CTX-THINK-SAY-004), and a line said while another is pending leaves the earlier one pending, released by its own rule (CTX-THINK-SAY-005). A `brain.say` answering an injected focus carries `injected: true` and the focus's `remember`, the filler included, and a real focus or an operator `say` carries neither (CTX-THINK-INJ-001, CTX-THINK-INJ-002).

## Interruption

When salience stops a line it publishes `voice.stop` ([salience](../../salience/salience-design.md) Barge-in), and a decision later it publishes `attention.focus` for the person who interrupted. The cortex must be able to think about that focus, and a pending line would make it answer `speaking` and decline (CTX-THINK-GATE-003). Two events could release the line, `voice.done` flagged `interrupted` from the sink and the `voice.stop` itself, and they reach cortex in an order nothing fixes: a sink publishes its `voice.done` after it has handled the stop, which can be after the `attention.focus`. So the cortex does not wait for the sink: on `voice.stop` it ends every pending line the order names (all of them when `ids` is absent, which is what salience sends), then publishes `idle` (or `muted`) once none is pending, exactly as for a `voice.done` (CTX-THINK-EVT-010). A stop covers every clause of a line, queued or playing, because the order names the line's id; and when a line being streamed is stopped, cortex aborts the model stream and publishes the closing clause (`cut` `stopped`, [line](../line/line-design.md#streaming-the-reply) Ending the reply) and no other, so nothing is synthesized or played for a reply the person talked over. The interrupted `voice.done` that follows names a line that is no longer pending: it ends nothing and publishes no status (CTX-THINK-EVT-005), and its `spokenText`, when present, is recorded for the repetition check. This is also why lines that voice dropped before they started, which publish no `voice.done`, cannot leave the cortex waiting out `speaking_timeout_ms`.

The cortex neither starts a think because of a stop, and aborts none that has not published its first clause (CTX-THINK-GATE-010): the one-thought-at-a-time rule stands, and an interruption is only a release of the lines that were speaking, plus the end of reading a stream whose line was one of them. A provisional think is not a speaking line: a stop never touches it, and what may end it is the one list in [Provisional think](../early-reply/early-reply-design.md#provisional-think). The reply to the interrupter is an ordinary think on the next focus. The transcript keeps the interrupted line as cortex published it, every clause of it, whether it finished, was cut or was interrupted; the `unsaidText` that the interrupted `voice.done` can carry is not read, which is the deferred interrupted-thought work (WM-STACK-001, CTX-THINK-REPLAN-001), and `spokenText` is read only by the repetition check. The two texts are the sink's, over the clauses that sink received; cortex's own record holds every clause it published, so the part of the line that was never said is the sink's `unsaidText` plus the published clauses the sink never received, which cortex adds on its side; only `spokenText` is read.

A think that has not published its first clause when a stop is read is not cancelled and its reply is subject to the usual rechecks (CTX-THINK-GATE-005, CTX-THINK-GATE-006). That case arises only when a line spoken by someone other than the cortex (an operator `say`) was playing while the cortex thought, and salience stopped it; see Open Questions. A stop that finds the cortex's own line mid-stream is the stop above: the line ends and the stream is aborted.

## Control commands and status machine

`brain.status` states published: `idle`, `thinking`, `speaking`, `muted`
(`cortex.ts`; schema `packages/bus/src/events.ts`, field `detail`).

| Command | Effect | Evidence |
|---------|--------|----------|
| any with `target` other than `cortex` | ignored entirely; absent target = all services | `cortex.ts` |
| `pause` | `paused = true`, abort a provisional think, stop the cortex's own reply lines ([Stopping its own line on a mute or pause](../line/line-design.md#stopping-its-own-line-on-a-mute-or-pause)), publish `muted` with detail `paused`; events still ingest, no LLM call | `cortex.ts` |
| `resume` | `paused = false`, publish `muted` if also muted, else `idle` | `cortex.ts` |
| `mute` / `unmute` | `muted` flag; `mute` aborts a provisional think and stops the cortex's own reply lines ([Stopping its own line on a mute or pause](../line/line-design.md#stopping-its-own-line-on-a-mute-or-pause)); `unmute` publishes `muted` if still paused, else `idle` | `cortex.ts` |
| `forget_context` | abort a provisional think; clear the `Context` event window, the last vision summary and viewer notes; the mood and pending recalls are kept (`CTX-THINK-CTRL-004`) | `cortex.ts`, `packages/working-memory/src/index.ts` |
| `reload_personality` | re-read via injected `loadPersonality` | `cortex.ts` |
| `say` with `text` | operator override: `say(text, "neutral", undefined, "operator")` with no mute, pause or busy check, and no injection flags; leaves any pending line pending (`CTX-THINK-SAY-005`); the `brain.say` is published under the `control`'s `id` when it carries one, so the dashboard page that minted the id matches the line's events, and under a fresh UUID otherwise (`CTX-THINK-CTRL-008`); the `control`'s `route`, `voice` and `speed` ride onto the `brain.say` unchanged, so the line goes to the outputs named and is spoken with its own voice and speed (`CTX-THINK-CTRL-007`, `CTX-THINK-CTRL-009`); a `preview: true` rides on too (`CTX-THINK-CTRL-010`), and a preview is for the operator's ears only: it is not held pending, publishes no `brain.status` and leaves a held provisional think held (`CTX-THINK-CTRL-011`) | `cortex.ts` |

The bus schema (`packages/bus/src/events.ts`) has eight `control` commands; the
cortex handles these seven and ignores `set_routing`, which mouth reads. State summary: the cortex reports `muted` for
both mute and pause so salience stops waiting on it. After a successful `say` it
stays `speaking` until the line's release ([Releasing a streamed line](../line/line-design.md#releasing-a-streamed-line)) returns it to `idle`/`muted`, or
until `speaking_timeout_ms` releases it (`CTX-THINK-GATE-009`).

## Startup, health and shutdown

`index.ts` calls `runCortex()` (`main.ts`), which runs `cortexMain` on the shared
bootstrap `runService`: logger, configuration, `Bus("cortex")` and the heartbeat in
`starting` come from the bootstrap, whose `health` reads the model backend state
`cortexMain` keeps current (`cortexHealth(() => llmOk, cfg.llm.provider, () => llmProbed, pingIsNominal)`).
`cortexMain` then builds the chat provider (`createChatProvider(cfg.llm)`), wrapped by
`trackLlm`, the critic and the `Cortex`, and:

1. Warns if the provider is `mock` (`main.ts`).
2. `waitForLlm` (`startup.ts`): loop `llm.ping()`; every result goes to
   `setOk` (so `llmOk`); each miss logs a warning and calls
   `heartbeat.degraded("model backend unreachable (name/model): lastError")`; sleep 3 s
   (`retryMs`); never throws, never gives up. The mock provider answers at once.
3. `startCortex` (`startup.ts`): publish `brain.status idle`, await
   `bus.resetGroup("cortex")`, start the subscription, `heartbeat.ready()`
   (`CTX-THINK-START-003`); then log `cortex online`.

Health (`health.ts`): service `cortex`, mode `mock` if the provider is `mock`
else `live`, deps `{llm: ok|down|n/a, tools: ok|down|n/a}`, `llm` read from `llmOk` and `llmProbed` and `tools` from the latest `tool.catalog`: `ok` while a current catalog offers at least one tool, `down` once a catalog that offered a tool has gone stale, and `n/a` before any catalog and while none offers a tool. After
startup every `llm.stream` outcome feeds `llmOk` through `tracked()` (`trackLlm`,
`startup.ts`), so a model outage during operation shows as `degraded` and a
recovered backend as `ok` again (`CTX-THINK-HEALTH-003`). Bedrock has no cheap probe and
its `ping()` always answers true (`pingIsNominal`, `packages/llm/src/index.ts`);
with that provider `llm` reads `n/a` (not probed) until the first reply outcome. The
marker is a standing heartbeat `detail` (`CTX-THINK-HEALTH-004`) that `HeartbeatSpec`
(`packages/shared/src/lifecycle.ts`) carries and `cortexHealth` sets for a nominal-ping provider.

The critic hook reports through the same `hookHealth` and `pingHooks` as the other region hooks (region-hooks, HOOK-HEALTH-004, HOOK-HEALTH-005). `cortexMain` builds the critic, publishes `hookHealth([critic])` to a sink the bootstrap's `health` reads, and starts `pingHooks([critic], log)` without waiting. The heartbeat adds `hook.cortex.critic` to `deps` for an llm or http critic (nothing for a rules critic) and is `mock` when the provider is `mock` or the critic hook sits on the mock provider (`CTX-THINK-HEALTH-006`, `CTX-THINK-HEALTH-007`). The hook is a soft dependency: a down critic leaves the cortex speaking, since its fallback passes the line.

Shutdown: the bootstrap runs the teardown steps (`Cortex.stop` releases the line timers and, best effort, closes each streamed line whose reply had not closed with `cut` `stopped`),
then stops the bus; the `stopping` heartbeat is the heartbeat module's job. A pause also
shows as the heartbeat `detail` `paused` (`CTX-THINK-HEALTH-005`). Errors thrown inside
`cortexMain` log `fatal` and exit 1; a configuration that does not load logs the
loader's message and exits 1 (`CTX-THINK-START-004`).

Config keys read: `brain.working_memory_events` and `brain.working_memory_own_lines` (through `Context.forBrain`), `viewer_text.max_chars`, `viewer_text.max_name_chars`, `brain.input_limits.speech_max_chars`, `brain.memory.recall_k`,
`brain.cortex.{recall_timeout_ms, speaking_timeout_ms, hold_limit_ms, fallback_ack_chance, repeat_similarity, clause_min_chars, clause_max_chars, max_clauses, critic.*}`, `tools.{timeout_ms, max_result_chars, owner_sources, reply.*}`, `brain.salience.thinking_timeout_ms` (the half interval of the thinking status), `cohost.{name,
streamer, timezone}`, `llm.*`. Env: an isolated start's `LLM_PROVIDER`
override selects the mock preset through `COHOST_ISOLATION` (config CFG-ISO-007).

## Latency stamps

A `brain.say` the cortex publishes for an `attention.focus` carries `timing` (CTX-THINK-SAY-006, CTX-THINK-SAY-007): the focus's own `timing` (`audioEndedAt`, `heardAt`) copied unchanged, `focusedAt` (the `attention.focus` envelope `ts`), `llmStartedAt` (just before the think's first LLM request) and `llmEndedAt` (when the first clause has been cut from the stream; with an `llm` or `http` critic, when the stream has ended and the whole reply is in hand), and `criticEndedAt` when the `cortex.critic` hook's call returns (CTX-THINK-SAY-008; with the `rules` critic that is the call on the first clause). The hook runs for every think that reaches it, whatever its kind (the default `rules` critic included), so every think's `brain.say` carries the stamp. The time between `focusedAt` and `llmStartedAt` is recall and viewer-note lookups; the time after the last of these stamps up to the `brain.say` envelope `ts` is the publish itself, which includes the repetition check and the mute and busy re-check of the first clause. A streamed line has one `brain.say` and so one sample: the stamps describe the first clause, and the later clauses carry none ([control-plane](../../control-plane/control-plane-design.md) Latency report measures `tts` and `sink` on the first clause too). A think whose reply is vetoed, too similar to a recent line on its first clause, empty, a single character (dropped before the critic is asked) or failed before its first clause publishes no `brain.say` and so no sample. When a tool wait came before the first clause, the `brain.say` also carries `toolStartedAt` (the publication of the reply's first request) and, when the results had arrived by then, `toolEndedAt` (the arrival of the last result of the wait that held the first clause back); a first clause published before the results arrive (the filler, or text before the call) carries `toolStartedAt` only, and a first clause published before any `tool.request` carries neither, and a `toolEndedAt` after `llmEndedAt` is not set. A first clause that is the filler or the built-in line is not model text: its `brain.say` carries `llmEndedAt` set to its own publication time, the stamps of the focus, `focusedAt`, `llmStartedAt` and `toolStartedAt`, and no `criticEndedAt`, so the report's `llm` stage is the wait before the co-host spoke and its `say` stage is empty. The `llm` stage of the control plane's report leaves the `tool` stage out of itself when both stamps are present ([control-plane](../../control-plane/control-plane-design.md) Latency report). An operator `say` and a salience reflex are not thinks and carry no `llm` stamps.

What a reply released from a provisional think carries on top of these stamps is the [early-reply](../early-reply/early-reply-design.md#latency-stamps-of-a-prepared-reply) leaf's.

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Releasing lines on a stop | Cortex ends its pending lines when it reads `voice.stop`; the sink's interrupted `voice.done` then ends nothing, since its line is no longer pending | Wait for `voice.done` flagged `interrupted`; salience delays the `attention.focus` until it sees the done | `voice.stop` and the sink's `voice.done` race the `attention.focus` for the interrupter, and a focus that finds a line pending is answered `speaking` and lost (CTX-THINK-GATE-003); salience does not read `voice.done`, so delaying the focus would give it a new subscription and a wait with its own valve. Ending the lines on the stop itself is the only order-independent release, and it also frees lines voice dropped unstarted, which publish no `voice.done`. |
| No abort of a think on a stop | A stop ends pending lines, and stops reading the stream of a line it ended; a think that has not published its first clause finishes and its reply goes through the ordinary rechecks | Abort the in-flight think on a stop; drop its reply on a stop; keep reading a stopped line's stream and discard its clauses | [One thought at a time](../cortex-design.md#context-and-design-philosophy) and no cancellation of an unspoken thought stand: a chat-model call that has produced nothing the person heard has no useful abort, and the lines a stop ends are the cortex's own speaking, not a think. Dropping a reply on a stop would lose a thought whose focus salience has already marked seen. A stream whose line was stopped is different: its text is already being thrown away, and a stream left running would hold the thinking flag and the model against the reply to the interrupter, so it is aborted. |
| Interruptible, dynamic speech (deferred) | Recorded as a deferred spec (CTX-THINK-REPLAN-001); not built. Streaming and clause-sized speech are specified and not built | Build clause-boundary re-thinking with streaming | The deferred ideal ([HLD](../../../high-level-design.md) Future / ideal state) would supersede [One thought at a time](../cortex-design.md#context-and-design-philosophy) and the rejection of cancelling an in-flight think: at each clause boundary of a speaking line the cortex would decide to continue, adapt, pivot or resume an interrupted thought. It needs a playback position, a boundary re-think inside the latency budget and, for screen events, live vision, none of which exist; the clause boundaries and the stream it would act on are the streamed reply of the [line](../line/line-design.md#streaming-the-reply) leaf. |
| Do not await `attention.focus` | `void this.think()` | await inside the handler | Comment `cortex.ts`: "the LLM call must not block the subscription loop, or the memory reply we're waiting on could never be delivered"; test `cortex.region.test.ts` |
| Pending lines | A map of lines by id, each with its own valve and timer; a line is a whole reply, however many clauses; idle is published when the map empties | A single speaking id that a newer line overwrites; a pending entry per clause | Owner decision 2026-11-11: an operator `say` over a playing line must not make the cortex forget it, so each line's release is reconciled and the cortex reports idle only when nothing is playing. A reply is one line with one id (event-bus Streamed lines), so it is one pending entry whose release waits for its last clause. Overlap itself is voice's documented non-exclusivity. |
| Service construction | Provider, critic and `Cortex` are built inside `cortexMain` under `runService` | Build them at module load | A critic configuration the hook rejects must fail through the `fatal` path with the other startup errors, not as an uncaught exception at import (`CTX-THINK-START-005`). |
| Own vs other `brain.say` | compare `ev.source` to `"cortex"` | tag lines with an origin field | The bus stamps every event with the publishing service's name (`new Bus("cortex")`), so no extra field is needed. Cortex marks its own lines speaking at publish time (`say()`), so only another source's line (for example a salience reflex) starts the speaking state from the echo. This relies on each service using its own name as the bus source; `cortex.ts` |
| Restart start mode | `latest`: reset the `cortex` group to `$` on every start | `resume` (replay the backlog); drop old focuses by age | owner decision 2026-11-01: a stale `attention.focus` must not produce an LLM call and a late line; only memory keeps its backlog; `CTX-THINK-EVT-001` |
| Status publish failures | log and continue on every think exit | let the unawaited think reject | owner decision 2026-11-01: an unhandled rejection ends the process; `CTX-THINK-GATE-008` |
| Speaking-timeout release | publish `idle`/`muted` when the timeout fires | release silently on the next think | owner decision 2026-11-01: salience and the dashboard see the release; `CTX-THINK-GATE-009` |
| Runtime model health | every `llm.stream` outcome feeds `deps.llm`; Bedrock flagged as unprobed (a standing `detail`; `deps.llm: n/a` until the first reply) | startup ping only | owner decision 2026-11-01: the heartbeat reflects runtime dependency state; `CTX-THINK-HEALTH-003`, `CTX-THINK-HEALTH-004` |
| Readiness | `ready` after `resetGroup("cortex")` resolves, then the subscription starts | `ready` straight after `void subscribe`; a bus hook announcing group creation | `Bus.subscribe` creates its group inside the long-running call and signals nothing; `resetGroup` is awaitable, creates a missing group at `$` and is the same start-mode `latest` move; `CTX-THINK-START-003`, test `startup.test.ts` |
| Operator `say` bypasses gates | no mute, pause or busy check | route through `think` | owner decision 2026-11-01: `say` is the operator's override; `cortex.ts`, `CTX-THINK-CTRL-006` |
| `forget_context` scope | clear the window, the vision summary and viewer notes; keep mood and pending recalls | keep the vision summary | owner decision 2026-11-01: a forgotten screen must not keep feeding the prompt and the recall fallback; `CTX-THINK-CTRL-004` |
| Pause reported as `muted` | reuse existing status | add a `paused` state | Comment `cortex.ts`: "Reported as \"muted\" so salience stops waiting." |
| Wait for the LLM before subscribing | infinite `ping()` loop, reported `degraded` | exit and let a supervisor restart | Comment `startup.ts` ("Never silent and never fatal ... a supervisor sees `degraded` instead of a service that just hangs"); commit `51d5a9c` ("cortex (LLM down) now idle and report `degraded` instead of exiting or blocking silently") |
| Mock provider path | no special-casing in `Cortex`; the provider replies in tag format | stub inside cortex | Comment `packages/llm/src/mock.ts`: "`[happy] mock: <last user message>`, in the tag format the cortex parses"; tested in `mock.test.ts` |
| Critic stamped separately | `llmEndedAt` ends when the first clause is cut (the whole reply with an `llm` or `http` critic); the critic has its own `criticEndedAt` | Fold the critic into `llm`; stamp every clause | The critic's model call can be as long as the reply when the critic is an `llm` hook; its own stage shows what that costs, and a `rules` critic shows as a stage of near-zero length. The `llm` stage is the wait before the co-host can start, which is the first clause, so later clauses add no stamp: the line is one `brain.say` and one sample. |

## Open Questions & Future Decisions

- **A stop while a think is in flight.** An operator `say` that plays while the cortex thinks can be interrupted. The stop ends that line; the think continues and speaks its reply to an earlier focus, while the focus for the interrupter was answered `thinking` by CTX-THINK-GATE-001 and its events are already marked seen in salience, so the interrupter is not answered. Whether the cortex should drop the in-flight reply, requeue the interrupter's focus, or leave the case as it is is undecided.

## References

Files in leaf:
- `services/cortex/src/{index,main,startup,cortex,health}.ts` (`cortex.ts` holds the `Cortex` class, whose think frame, event handling, control handling and saying are this leaf's), `services/cortex/package.json`, `services/cortex/tsconfig.json`
- Tests: `services/cortex/test/{cortex.region,cortex,cortex.dispositions,health,mock,startup,timing,partial,main,independence,contract}.test.ts`

Other segments (direction):
- event-bus: `Bus`, the event schemas for the subscribed types and `brain.status`, `brain.say`, `brain.clause`, start mode `latest`.
- config: `loadConfig`, `loadPersonality`, `EMOTIONS`.
- model-backends: `createChatProvider`, `ChatProvider.ping`, `MockProvider`.
- control-plane: the heartbeat contract (`startHeartbeat`, `HeartbeatSpec`), manifest start mode `fresh` and group `cortex`.
- shared-runtime: `runService`.
- salience: produces `attention.focus`; waits on `brain.status`.
- affect: `affect.state`.
- dashboard: displays `brain.status`, sends `control`.
