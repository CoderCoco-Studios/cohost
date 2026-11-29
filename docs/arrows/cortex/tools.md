# Arrow: cortex/tools

The cortex's side of the tool runtime: the offer, the rounds, the calls and waits, the filler, the built-in line, the limits, and the tools heartbeat. A leaf of the [cortex](../../intent/cortex/cortex-design.md) sub-HLD.

## Status

**MAPPED.** 43 specs: 43 implemented, 0 gaps, 0 deferred. The tool loop (#210) is built and tested with fakes; no audit pass has run on it yet.

Orientation:

- Design: [tools-design.md](../../intent/cortex/tools/tools-design.md); the reply's one line and its closing event are the [line](line.md) leaf's.
- Cross-segment edges: the tools segment publishes `tool.catalog` and answers `tool.request` with `tool.result`, and owns who may cause a call; model-backends carries tool definitions and calls on the stream.

## The tool loop

Design: LLD The tool loop and Health. Specs CTX-TOOL-001 to 041. `cortex.ts` `readReply` runs the rounds of one reply inside one streamed line; `offerFor` and `originOf` decide the offer; `prompt.ts` renders the `## Tools` block, the tool notice and quoted results.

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

## Architecture

**Key Components:**
1. `cortex.ts` — `readReply` runs the rounds of one reply inside one streamed line; `offerFor` and `originOf` decide the offer.
2. `prompt.ts` — renders the `## Tools` block, the tool notice and quoted results (the [context](context.md) leaf's prompt).
3. `health.ts` — `deps.tools` from the catalog.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: cortex)

### LLD
- docs/intent/cortex/cortex-design.md (sub-HLD)
- docs/intent/cortex/tools/tools-design.md

### EARS
- docs/intent/cortex/tools/tools-specs.md (43 specs, prefix `CTX-TOOL`: 43 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec CTX-TOOL-` annotations are in:
- services/cortex/test/tools.test.ts

### Code
`@spec CTX-TOOL-` annotations are in:
- services/cortex/src/cortex.ts
- services/cortex/src/health.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| The tool loop | CTX-TOOL-001 to CTX-TOOL-041 | 41 | 0 | 0 |
| Health | CTX-TOOL-HEALTH-008, CTX-TOOL-HEALTH-009 | 2 | 0 | 0 |

**Summary:** 43 specs: 43 implemented, 0 deferred, 0 gaps.
