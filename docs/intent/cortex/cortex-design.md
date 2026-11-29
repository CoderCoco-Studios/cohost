---
parent: high-level-design
prefix: CTX
---

# cortex

Describes the intent the cortex's leaves share. The cortex is a sub-HLD: it owns no EARS specs, and each of its six leaf LLDs below owns its design and its specs under the path-concatenated prefix `CTX-<leaf code>`. It was audited against the code on 2026-11-01 and carries the owner's decisions of 2026-11-01. Each row in Decisions & Alternatives cites the evidence for its rationale. See the [high-level design](../../high-level-design.md).

## Context and Design Philosophy

cortex is the language region (`services/cortex`): the only region that generates the main reply (salience and affect `llm` hooks and the cortex critic hook may also call a model, per the HLD). It does not decide whether to speak (salience does) and it does not remember beyond a rolling window (memory does). It waits for `attention.focus`, assembles a prompt from personality, mood, viewer notes, recalled memories and a working-memory transcript, streams the model's reply, cuts it into clauses, checks each clause (the `cortex.critic` hook, the repetition check, the mute and busy re-checks), and publishes the first clause as `brain.say` and the rest as `brain.clause` events of the same line.

Five principles hold across every leaf:

- **One thought at a time.** At most one LLM call is in flight, and nothing is spoken over someone else's line. A reply that is being streamed is one thought until its last clause is published, and across the rounds of a tool-using reply. The one think that may be cancelled is a provisional think, prepared for an early transcript that salience has not yet confirmed and that has published no line ([early-reply](early-reply/early-reply-design.md#provisional-think)).
- **A status on every exit.** Every exit from `think()` reports a `brain.status`, because salience assumes the cortex is busy once it fires (`cortex.ts` comment); a failed status publish is logged, never left as an unhandled rejection (`CTX-THINK-GATE-008`). The status rules are below.
- **Mute and pause are owned upstream of the body.** cortex and salience are the only services that read `mute` and `pause`; voice, mouth and ears stay unaware of them and obey a `voice.stop`, which cortex publishes when a mute or pause lands on its own reply ([line](line/line-design.md#stopping-its-own-line-on-a-mute-or-pause)). The operator's `say` is an override that bypasses mute, pause and busy.
- **Degrade rather than block.** A silent memory region costs `recall_timeout_ms`, a failing LLM or critic goes back to `idle`, a down model backend is waited for at startup and reported `degraded`, and every wait has a bound (HLD tenet 3).
- **All logic lives in the `Cortex` class.** `cortex.ts` holds it, with the bus, LLM, critic, logger and personality loader injected (`CortexDeps`); `index.ts` and `main.ts` are only wiring. The leaves divide the class's behaviour, not the process: none adds a service, a subscription or a second model call in flight.

## The think pipeline

`think(focus)` (`cortex.ts`) is one ordered contract, and every leaf plugs into a fixed step of it. A leaf adds behaviour inside its step; it never reorders the steps, publishes a line before the steps that guard it have passed, or publishes a status outside the exits below.

1. **Gates** ([think](think/think-design.md#the-gates)). Already thinking with an ordinary think → `thinking`; muted or paused → `muted`; a line pending → `speaking`. Each publishes its status and returns without a model call.
2. **Start.** The thinking flag is set (cleared on every exit) and `brain.status` `thinking` is published with the focus reason ([think](think/think-design.md#the-gates)).
3. **Recall and notes** ([context](context/context-design.md#recall-and-notes)). `memory.recall.request` and `memory.notes.request` in parallel under one `recall_timeout_ms` deadline; a missing reply means none.
4. **Prompt** ([context](context/context-design.md#prompt-and-reply)). `buildMessages` builds the two messages of the first round; the tools the reply's origin may call are fixed for the think ([tools](tools/tools-design.md#the-tool-loop), What is offered).
5. **Stream** ([line](line/line-design.md#streaming-the-reply)). `llm.stream(messages, { signal, tools })`, read as it arrives: the leading tags, then clauses by the clause rule. The outcome of each call feeds `deps.llm` ([think](think/think-design.md#startup-health-and-shutdown)). When the model asks for a tool the reply continues in further rounds of the same line ([tools](tools/tools-design.md#the-tool-loop)).
6. **Check each clause**, in this order: the critic by its kind ([checks](checks/checks-design.md#critic); with an `llm` or `http` critic the whole reply is collected and criticised once, [line](line/line-design.md#streaming-the-reply), Checks by critic type), the repetition check on the reply so far ([checks](checks/checks-design.md#repetition-check)), then the mute and busy re-check ([line](line/line-design.md#streaming-the-reply), Before each clause is published).
7. **Publish.** The first clause to pass is `brain.say`, every later one a `brain.clause` of the same line; after the first the cortex publishes `speaking` ([think](think/think-design.md#saying-a-line)). A provisional think holds its clauses here instead and publishes them only once salience confirms ([early-reply](early-reply/early-reply-design.md#provisional-think)).
8. **Close.** A line published with `more` ends with exactly one closing `brain.clause`, whatever ends the reply ([line](line/line-design.md#streaming-the-reply), Ending the reply). The think then ends, and the line stays pending until it is released ([line](line/line-design.md#releasing-a-streamed-line)). A think that throws before it has published anything and before any tool wait has run in it logs `think failed` and publishes `idle` (CTX-THINK-SAY-003); after a clause was published the reply ends cut ([line](line/line-design.md#streaming-the-reply), Failure).

**Order of a clause.** Every clause is checked in this order before it is published: the critic (by its type), the repetition check, then the mute and busy re-check (CTX-THINK-GATE-013). For the first clause this is the order CTX-THINK-GATE-013 gives a whole reply; with an `llm` or `http` critic the whole reply passes the critic and the repetition check once, before any clause is published, and the mute and busy re-check then runs before each clause.

## The no-line exit and the single status rule

A think that ends without a line (an empty reply, a critic veto, a repetition hit on the first clause, a mute or busy re-check that fails before the first clause) publishes no `brain.say` and publishes `brain.status` `muted` when the cortex is muted or paused at that moment, else `speaking` while any line is pending or playing, else `idle`. The status rule is one, so the same state is reported on each of these paths (CTX-THINK-GATE-012). A reply cut after its first clause was published is not a no-line exit: its line exists and is released like any other.

A think that publishes a line reports its end through the line: after the first clause it publishes `speaking`, and when the line is released and no other line is pending the release publishes `idle`, or `muted` when muted or paused; a think that ends while a line is still pending publishes no status of its own. A think that throws before it has published anything and before any tool wait has run in it publishes `idle` (CTX-THINK-SAY-003). So every exit from `think()` reports exactly one end state, and the leaves reuse these rules rather than adding statuses of their own: a provisional think that ends unreleased takes the no-line exit too ([early-reply](early-reply/early-reply-design.md#provisional-think)).

## Worst-case bounds and the no-progress valve

`voiceBusy()` ends every pending line once `speaking_timeout_ms` (default 20000)
has elapsed without progress (`cortex.ts`): a stuck voice sink releases the cortex. A line makes **progress** when a `voice.utterance`, `voice.playing` or `voice.done` for it is read from any publisher, and when a clause is published while none of its clauses is outstanding. The valve runs while at least one published clause has not finished and restarts at each progress, so it bounds the wait for each step of a line and not the whole reply: a clause queued behind earlier ones is waited for from the moment the previous step progressed, not from its own publication. Salience's busy valve is renewed by the same playback events ([salience](../salience/salience-design.md) Busy Gating and Cooldown), so a long reply stays busy to it while it plays. The
elapsed time is measured on the monotonic clock (`performance.now`), so a wall
clock stepped forward by NTP or VM time sync does not release a playing line early.
A timer
armed per line while it has an outstanding clause (`startSpeaking`; re-armed on each progress; cleared when the line is released)
publishes `idle` (or `muted` when muted or paused) when the timeout elapses and no other
line is pending, so salience and the dashboard see the release (`CTX-THINK-GATE-009`); it
stays silent while a think is in flight, which ends with a status of its own, and it
schedules no think.

**Worst case, end to end.** The longest reply is `max_clauses` × `clause_max_chars` characters (8 × 160 = 1280 with the defaults), further capped by `llm.max_tokens`; text past the last allowed clause is never spoken and ends the reply cut `length`. Every wait on the way has a bound. The model: no first output within `llm.timeout_ms` fails the stream, and so does a gap longer than `llm.timeout_ms` between events (model-backends), so a stalled model ends the think, and a model that keeps producing is bounded by `llm.max_tokens` and the clause limit. Each wait after a clause is published is bounded by `speaking_timeout_ms` without progress, and a sink that goes silent mid-line, with no `voice.done` and no `final`, is ended by it: `speaking_timeout_ms` after the last progress cortex releases the line, aborts the stream and publishes `idle`. Voice's synthesis of a clause is bounded by `voice.timeout_ms`, and a clause it fails ends the line with a `final` done. A reply that uses tools adds rounds and tool waits, each bounded as the [tools](tools/tools-design.md#the-tool-loop) leaf says, and the whole is bounded by `tools.reply.budget_ms` for calls and `tools.reply.max_rounds` for rounds. Nothing waits without a bound (HLD tenet 3).

The default `speaking_timeout_ms` of 20 000 ms must be longer than the longest silent stretch of a healthy line, so a healthy line is never released. The stretches are: from publishing a clause to its `voice.utterance`, the wait behind earlier clauses' synthesis (each of which publishes an utterance and so progresses) plus its own synthesis, a second or two for a clause of up to 160 characters on Kokoro, plus on `pocket` at most one clip phrase already in the gate; from the utterance to `voice.playing`, the claim window (1.5 s) and, at a mouth output, the fetch and conversion (under a second when healthy, abandoned after 15 s), or the rest of an earlier clause, which ends in a `voice.done`; and from `voice.playing` to `voice.done`, the clause's own playing time, which for 160 characters at the default `voice.speed` is about 12 seconds. The longest healthy stretch is therefore the clause's playing time, and no default has to change. A voice speed below about 0.6 makes a full clause outlast the valve; the owner then raises `speaking_timeout_ms` or lowers `clause_max_chars`. A hung engine can exceed the valve before `voice.timeout_ms` fires (a hung request after a clip phrase on `pocket`), and the valve ending that line is the intended result.

## Leaves

| Leaf | Owns | Specs | Design |
|---|---|---|---|
| think (`CTX-THINK`) | Event wiring and handling, the gates and the thinking flag, saying a line and its latency stamps, the control commands and the status machine, test injection, startup, health and shutdown, the deferred dynamic speech | 57 | [think-design.md](think/think-design.md) |
| context (`CTX-CTXT`) | Memory recall, the familiarity line and the viewer notes from memory, the prompt and the parsing of the reply, the fallback acknowledgement, forgetting removed chat | 52 | [context-design.md](context/context-design.md) |
| line (`CTX-LINE`) | Streaming the reply, releasing a streamed line, what a failed sink records, stopping its own line on a mute or pause, interruption | 62 | [line-design.md](line/line-design.md) |
| tools (`CTX-TOOL`) | The tool loop: the offer, rounds, calls, waits, the filler, the built-in line, the limits, and the tools heartbeat | 43 | [tools-design.md](tools/tools-design.md) |
| early-reply (`CTX-PROV`) | The provisional think, the hold and its limit, the confirm and the interjected confirm, a prepared reply's stamps | 44 | [early-reply-design.md](early-reply/early-reply-design.md) |
| checks (`CTX-CHECK`) | The `cortex.critic` hook and the repetition check | 28 | [checks-design.md](checks/checks-design.md) |

## Cross-leaf invariants

- **One reply, one line.** A reply is one line with one id from its first clause to its closing event, across clauses, tool rounds and waits, and a held reply keeps its id when released; everything that acts once per line keys on that id (event-bus Streamed lines).
- **Nothing is published before its guards.** No clause is published before the critic, the repetition check and the mute and busy re-check have passed it, and no `brain.say` exists before salience's decision is final, so a provisional think publishes no line, no `tool.request` and no `voice.stop` until it is confirmed (HLD tenet 4).
- **A clause is published whole or not at all.** Every cut of a reply falls on a clause boundary; only a stop cuts audio that is playing.
- **What is recorded is what was published.** The line's `self` entry and its memory row hold the clauses the cortex published; tool calls, held clauses and the model's unspoken tail are never recorded.
- **Viewer text is quoted once.** Text a viewer, a server or a tool wrote reaches the model only bounded and quoted, by the one leaf that renders it ([context](context/context-design.md#prompt-and-reply)).

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| One thought at a time | `thinking` flag plus status echo, held until the reply's last clause is published; the one bounded exception is a provisional think, which the events of one list may cancel ([early-reply](early-reply/early-reply-design.md#provisional-think)) because it has published no line and recorded nothing | queue focuses; cancel in-flight | Status echo: comment `cortex.ts` ("Salience assumes we're busy once it fires, so every path out of here reports a status"). Single flight instead of a queue: a queued focus would be answered after the conversation had moved on, and salience re-decides on fresh context every tick once the cortex reports idle, so a dropped focus costs nothing; cancelling a call that has produced nothing spoken would waste the model work already spent. Test `cortex.region.test.ts` |
| Who sees mute and pause | cortex and salience only; cortex enforces a mute on its own speaking by publishing `voice.stop` | voice, mouth and ears also gate on mute | owner decision 2026-11-01: the services that decide to speak own the gate; the body plays what it is given and obeys `voice.stop`, so it needs no mute logic |
| Re-check busy and mute before every clause | Drop the first clause, or end the reply after a later one, if mute or pause is set or someone else's line started; the reply's own line does not count as busy | Check once after the model; check only the first clause; let a started reply finish | Comment `cortex.ts`: "A reflex or operator line may have started while we were thinking; don't talk over it." A streamed reply can run for seconds after its first clause, so one check at the start leaves it free to talk over a line that began meanwhile or past a mute; a cut reply ends cleanly with a closing event. Test `cortex.region.test.ts` |
| Stuck-sink release | `speaking_timeout_ms` inside `voiceBusy()` as a no-progress bound on each clause, plus a timer that publishes the release (`CTX-THINK-GATE-009`) | One bound on the whole reply; per clause from its publication; rely on `voice.done` only | Comment `cortex.ts` ("stuck-sink safety valve"), `packages/config/src/schema.ts` ("Give up on a stuck utterance / voice sink after this long"). A bound on the whole reply would release a healthy long reply, and one from each clause's publication would release a reply whose later clauses queue behind earlier ones (a reply of eight clauses can take longer to play than the timeout while every clause starts promptly). Counting from the later of a clause's publication and the previous clause's end keeps the bound on the wait for that clause: tenet 3's every wait has a way out. |
| No-line exit status | One rule for an empty reply, a veto and a repetition hit: `muted` if muted or paused, else `speaking` while any line is pending or playing, else `idle` | `idle` on each of the three; a separate status per path | A mute or pause that lands during the think is reported on every path that ends without a line, as the re-check already reports it; a line still playing keeps the cortex `speaking` so salience's busy gate and the dashboard do not read an end of think as an end of speech. |
| Reply streamed, tools in the same stream | Cortex calls `llm.stream()` and offers the tools the origin allows; text before a call is spoken as it arrives and the answer after the result continues the same line | `chat()` and publish the whole reply; a non-streamed first round that offers tools and a streamed answer; hold every clause until the stream ends when tools are on | The stream is what lets the first clause start before the reply exists ([HLD](../../high-level-design.md) Latency budget). A non-streamed first round would make every tool-capable reply wait for its whole text; holding clauses would make the preamble wait for the call. A pre-call clause costs nothing to speak and is exactly what the filler would otherwise have to invent. |

## Open Questions & Future Decisions

None span leaves; each leaf records its own.

## References

- Leaves: [think](think/think-design.md), [context](context/context-design.md), [line](line/line-design.md), [tools](tools/tools-design.md), [early-reply](early-reply/early-reply-design.md), [checks](checks/checks-design.md)
- Code: `services/cortex/src/{index,main,startup,cortex,clauses,prompt,critic,repeat,health}.ts`, `services/cortex/package.json`, `services/cortex/tsconfig.json`; tests under `services/cortex/test/`
- Parent: [high-level-design](../../high-level-design.md)

Other segments (direction):
- Depends on: event-bus (`Bus`, event schemas for the subscribed types and `brain.status`, `brain.say`, `brain.clause`, `memory.recall.request`, `memory.notes.request`, `tool.request`, `voice.stop`, start mode `latest`), config (`loadConfig`, `loadPersonality`, `EMOTIONS`), model-backends (`createChatProvider`, `ChatProvider.ping`, `ChatProvider.stream`, `MockProvider`), region-hooks (`Module` for `cortex.critic`), working-memory (`Context`, `extendSelf`, `propagatedFlags`), shared-runtime (`runService`, `quoteUntrusted`, `boundText`, `speakerLabel`, `untrustedNotice` and the delimiters from `@cohost/shared/untrusted`), control-plane (heartbeat contract: `startHeartbeat`, `HeartbeatSpec`; manifest start mode `fresh` and group `cortex`), memory (request/reply and `memory.viewer`), salience (`attention.focus` and `attention.resolve` producer, consumes `brain.status`), affect (`affect.state`), voice (`voice.utterance`, `voice.playing`, `voice.done`, `voice.failed`), tools (`tool.catalog`, `tool.result`; the call pipeline and the tools' rules). Each leaf names the ones it uses.
- Depended on by: salience (waits on `brain.status`), voice (consumes `brain.say` and `brain.clause`), avatar (consumes `brain.say`), memory (stores a line, `brain.say` and its `brain.clause` events, as `self`), dashboard (displays `brain.status`, sends `control`).
- External: the configured chat LLM backend (Ollama, OpenAI-compatible, Anthropic, Bedrock, or mock), optional HTTP critic endpoint.
