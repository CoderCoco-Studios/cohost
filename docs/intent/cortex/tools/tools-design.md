---
parent: cortex
prefix: CTX-TOOL
---

# cortex/tools

Describes the intended design of the cortex's tools leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [tools-specs.md](tools-specs.md). Parent: the [cortex](../cortex-design.md) sub-HLD, which holds the think pipeline every leaf plugs into and the principles the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The tools leaf is the cortex's side of the tool runtime the HLD gives it. When the owner has enabled tools, the model may ask for one in the middle of a reply; cortex runs the loop and never calls a tool itself: it offers the tools the reply's origin may call, publishes `tool.request`, waits for the matching `tool.result` and gives the result back to the model ([tools](../../tools/tools-design.md) owns the call pipeline and the rules of who may call what). The reply stays one line with one id across every round and every wait, so a tool-using reply is spoken, gated, released and recorded like any other. Every wait has a stated bound (HLD tenet 3), the rounds run one after another so one model call at most is in flight, and a result is untrusted text that reaches the prompt only quoted.

## The tool loop

When the owner has enabled tools, the model may ask for one in the middle of a reply. cortex runs the loop and never calls a tool: it publishes `tool.request` and waits for the matching `tool.result` ([tools](../../tools/tools-design.md)). The reply stays one line with one id across every round and every wait.

**What is offered.** At the start of a think, after recall, cortex takes the latest `tool.catalog` (absent when none arrived within three of its intervals, in which case the reply is an ordinary reply with no tools and no wait) and derives the reply's **origin** from the focus kind, whether or not the focus was injected: for a `speech` focus `speech` when `tools.owner_sources` is `all` or lists its `source`, and `guest` otherwise; `chat`, `vision` or `reminder` by the focus kind; `idle` when there is no focus object (the origin `dashboard` belongs to the dashboard's own tool test and never to a focus). It offers the tools whose `offered` is true and which that origin allows under the table in tools (Who can cause a call, the one definition of which origin may call which tool). The offer is fixed for the think, and an empty offer means the `llm.stream` call carries no `tools`. A round that offers tools asks the provider for `tools.reply.max_tokens` (default 512) in place of `llm.max_tokens`, so a call's JSON has room; the spoken length stays bounded by the clause rules, so a long reply is cut `length` by `max_clauses` and not by the model's cap.

**Rounds.** A round is one `llm.stream` call. Round 1 takes the two messages of `buildMessages`; a later round appends the previous round's assistant message unchanged (`result.message`) and one `tool` message for each call, in the order of the calls. Rounds run one after another, so at most one model call is in flight ([One thought at a time](../cortex-design.md#context-and-design-philosophy)). Reading a round is [Streaming the reply](../line/line-design.md#streaming-the-reply), with four differences:

- *Read to the end.* A round that offers tools does not stop at the first newline. The provider delivers calls after the text (model-backends LLM-STREAM-012) and sends no stop sequences when tools are offered, so cortex reads to the end of the stream, discards the text after the first newline and keeps the calls; `tools.reply.max_tokens` bounds what is read (CTX-TOOL-005).
- *Text before a call is spoken.* The clause rule, the checks and the publishing apply as for any reply. When a round ends in calls, the text still in the buffer is cut as a clause whatever its length and goes through the checks: whatever the co-host has to say before the wait is said before it.
- *One set of tags.* The line's emotion and gesture are decided once, from the first text of the reply; the leading tags of a later round are removed with the other bracketed text.
- *One numbering.* Clause numbers continue across rounds and `max_clauses` counts every clause of the reply, the filler and the built-in line included. A round that reaches it ends the reply cut `length`, and the calls of that round are not run.

**Cut-off calls.** The provider gives no flag for a call it dropped at the token cap, so cortex treats a round that offered tools and finished `length` as a cut-off call: it runs none of the round's calls, logs a warning and sets the heartbeat detail (CTX-TOOL-018, CTX-TOOL-HEALTH-009). The detail clears when a later round that offered tools finishes without `length`. This is a heuristic: a `length` finish with no call in it is treated the same way.

**Calls.** A round that ends with finish `tool_calls` hands cortex calls, taken in the order the model asked, up to `tools.reply.max_calls` (default 3).

- cortex answers a call itself, with an error `tool` message and no request, when its arguments are `invalid`, when its name was not offered, or when it is beyond the maximum.
- Every other call is a `tool.request` with a fresh uuid `id`, the tool's name, its arguments, the origin, `round` (the number of the round that asked, from 1) and `listed` (true when the reply's speech source is named in a `tools.owner_sources` list). When every call of the round is `read` in the catalog, the requests are published together and run in parallel; when any of them acts, they are published one at a time in the order asked, each after the previous result, so an effect never overtakes the call before it.
- A round that ends `length` has no calls to run: the provider drops a call the cap cut off (model-backends LLM-TOOL-022) and cortex ignores calls completed before the cut, so the reply ends with `cut` `length` after the text of the round, which is published as a clause first. A call cut off by `tools.reply.max_tokens` is treated as no call: cortex logs a warning and sets its heartbeat detail to `a tool call was cut off by tools.reply.max_tokens`, which the Services screen shows.
- A call to a tool that acts waits in `tools` for the owner's answer inside the call's time limit ([tools](../../tools/tools-design.md) Confirming an acting call); to cortex it is a slow call, and a `refused` result with reason `denied` or `unconfirmed` is an error result like any other.

**Waiting.** cortex waits for each result at most `tools.timeout_ms` plus 2000 ms, the service's own limit and a margin for publishing, plus `tools.confirm_timeout_ms` when the catalog's effect for the tool is `acts` and the tool is not `timer` (the cases that may need the owner's answer; cortex does not know whether this call will); with no result by then (the service is down or stuck) it treats the call as a timeout, with the message "The tool did not answer in time." Each result becomes a `tool` message: `isError` for every status but `ok`, and `content` the result's text through `quoteUntrusted(content, tools.max_result_chars)` ([Prompt and reply](../context/context-design.md#prompt-and-reply)). During a wait cortex:

- publishes `brain.status` at the start of each wait and each round and again every half interval of the valve that applies while the wait or the round lasts: `speaking` with the detail `waiting for <tool>` during a wait and `tool round <n>` during a round every `brain.cortex.speaking_timeout_ms` / 2 (10 s by default) when a clause of the reply has been published, and `thinking` with the same detail every `brain.salience.thinking_timeout_ms` / 2 (30 s) when none has. Salience records the time of every status ([salience](../../salience/salience-design.md) Busy Gating and Cooldown), so it never sees a live reply as free, whatever the sum of the waits;
- runs no no-progress valve: that valve runs while a published clause is outstanding, and during a wait every published clause has finished, so the wait is bounded by this section alone, and the end of a wait counts as progress for the line, so the valve measures from it;

**The filler.** When `tools.reply.filler_after_ms` (default 1500) has passed since the first `tool.request` of the reply, a call is still outstanding and no clause of the reply has been published, cortex publishes one canned line as the first clause: a `brain.say` carrying `more`, with the fields of any first clause (`reason`, `timing`, the injection flags of the focus and `route`), the emotion `think` and a text picked at random from `tools.reply.filler_lines`, never the line used last when the list holds another. The line's emotion and gesture are the first thing published's: when the filler is first, the emotion is `think` and the tags of later text are removed. It goes through the mute and busy re-check and counts toward `max_clauses`. It is the owner's text and not the model's: the critic does not see it, the repetition check neither runs on it nor compares it. At most one filler is spoken per reply, none when any clause was already published (text before the call), and none when the list is empty.

**Round and budget limits.** After `tools.reply.max_rounds` rounds that ended in calls (default 3), or once `tools.reply.budget_ms` (default 30000) has passed since the reply's first `tool.request`, the next round, the **final round**, is made with the same `tools` and no request is ever sent with tool history and no tool definitions. Any call the model makes in the final round is answered by cortex itself with the error result "No more tool calls." and no request; a call of the round in progress that had not been published when the budget ran out is answered the same way. If the model made calls in the final round, cortex makes one more round with the same rule, and if that round makes calls again the loop stops: the reply ends with `cut` `tools` and what has been said, or with the built-in line when nothing has been (An answer that does not come). The budget is checked before each request and each round and cuts neither a round nor a call that is running.

**Worst case.** A call is bounded by `tools.timeout_ms` (10 s). A round whose calls all read runs them in parallel and waits at most one limit; a round with an acting call runs its calls in order and waits at most `max_calls` limits (30 s). The budget is wall time since the reply's first `tool.request` and is checked before each request and each round; a wait or call in progress when it passes still ends within its own bound, which for an acting call is the confirmation window plus the limit (30 s with the defaults), and the next round is the final round. So the time spent on calls is at most `budget_ms` plus that bound (60 s with the defaults), whatever the number of rounds. Model time is separate: at most `max_rounds + 2` rounds, each bounded by the model-backends stream bounds (the first-output and gap bounds of `llm.timeout_ms`); a round that fails or times out ends as An answer that does not come says, so the status renewals during a round cannot outlast a hung stream. Salience stays busy throughout because the status is republished at half the valve interval.

**The end of the reply.** A round that ends without calls ends the reply as a reply without tools ends: the text left is the last clause, whatever its length (also when it is the first clause, so a short reply with no call is published as one), then the one closing `brain.clause` ([Ending the reply](../line/line-design.md#streaming-the-reply)). The line stays unclosed across rounds and waits, so a `brain.say` published before the reply has ended carries `more`, and a round that ends in calls is not the end: a first clause cut at the end of the stream of a round with calls is published with `more`. A catalog that goes stale during a think changes nothing for that think: the offer is fixed, and a call whose service has stopped ends as a timeout.

**An answer that does not come.** When a round that follows a tool wait fails, or ends with no speakable text, cortex publishes the built-in line `Sorry, I couldn't find that out.` as the next clause (a `brain.say` carrying `more` when it is the line's first clause, with the emotion `confused`), through the mute and busy re-check, and closes the reply with one empty closing `brain.clause` whose `through` is that clause and whose `cut` is `failed` for a failed stream and absent for an empty round. It is cortex's own text, so neither the critic nor the repetition check sees it, and it is the one case where cortex speaks after a stream failure ([line](../line/line-design.md#streaming-the-reply) Failure). A tool that timed out or failed does not need it: the model got the error result and answers from it. The messages cortex writes itself (the timeout, the local errors) are fixed sentences and are not quoted; a result's text always is.

**By critic type.**

- *`rules`.* Each clause of each round is checked and published as it arrives, as [Streaming the reply](../line/line-design.md#streaming-the-reply) says. The repetition check on text before a call and the count toward `max_clauses` apply under this critic; under `llm` or `http` they apply to the collected reply once.
- *`llm` or `http`.* The critic sees the whole reply, which spans every round. cortex collects the text of every round, joined by single spaces, publishes nothing of it while rounds and waits run, and when the last round ends criticises, checks and publishes the whole as a collected reply. The filler is still spoken at its mark. The critic sees the reply's text and the transcript, and never a tool result. A veto after the filler was spoken closes the line with an empty closing `brain.clause`, `cut` `vetoed` and `through` the filler's clause; a veto with nothing published is the no-line exit. A repetition hit on the collected text ends the reply `repeat` the same way.

**What each rule does across a wait.**

- *Repetition check.* It runs on every clause of the reply's text so far, across rounds, as for any reply. A hit on a clause before a call ends the reply (a first clause: the no-line exit; a later one: `repeat`) and the calls of that round are not run, because they come after the text and none has been requested.
- *Mute and busy re-check.* Before every clause, and also at the start of each round and before each request is published. Muted or paused ends the think there: a no-line exit while nothing has been published, and while a line exists the stop of [Stopping its own line](../line/line-design.md#stopping-its-own-line-on-a-mute-or-pause). A line from someone else that is pending ends the reply `busy`, or drops it when nothing has been published. A request already published is not cancelled and its result is ignored.
- *Mute during a wait.* A mute or pause that lands during a wait stops the reply's line as [Stopping its own line](../line/line-design.md#stopping-its-own-line-on-a-mute-or-pause) says, abandons the wait and ignores results that arrive later. A think with no line abandons the wait at once and ends without a line, publishing `muted`.
- *Stop.* A `voice.stop` that names the line, or that carries no `ids`, ends the reply as [Interruption](../think/think-design.md#interruption) says, abandons the wait and starts no further round. A think that has not published a clause is left alone.
- *Failure.* The first round failing with nothing published is a failed think. Any later failure follows [line](../line/line-design.md#streaming-the-reply) Failure, except after a tool wait, where An answer that does not come applies. Each round has the model-backends stream bounds of its own.

**Records.** The calls and results are not recorded in the transcript or in memory. The line's `self` entry and its memory row hold the clauses published, the filler and the built-in line included, as for any reply, so a later think knows what the co-host said and not what it looked up.

**Bounds of a tool-using reply.**

| Wait | Bound | Exit |
|---|---|---|
| One call, inside `tools` | `tools.timeout_ms`, 10 s | a `timeout` result |
| cortex's wait for a result | `tools.timeout_ms` plus 2 s, plus `tools.confirm_timeout_ms` (20 s) for an acting tool other than `timer` | treated as a timeout |
| No clause spoken yet | `tools.reply.filler_after_ms`, 1.5 s | one filler line |
| Calls in one round | `tools.reply.max_calls`, 3 | the rest answered with an error |
| One call, confirmation included | `tools.confirm_timeout_ms` plus `tools.timeout_ms`, 30 s | `refused` (`unconfirmed`) or `timeout` |
| Rounds that end in calls | `tools.reply.max_rounds`, 3 | the final round: calls answered locally |
| Calls over one reply | `tools.reply.budget_ms`, 30 s from the first request, plus one call | the final round |
| The final round | one more round, then stop | the reply ends with what was said, or the built-in line |
| Round tokens | `tools.reply.max_tokens`, 512 | a cut-off call is no call, with a warning |
| A result's size | `tools.max_result_chars`, 1500 | cut with `…`, `truncated` |
| The model, each round | `llm.timeout_ms` (model-backends) | the failure rules above |
| The thinking and speaking valves | status republished at half the valve interval | salience stays busy |

## Health

The heartbeat reports `deps.tools` from the latest `tool.catalog`: `ok` while a current catalog offers at least one tool, `down` once a catalog that offered a tool has gone stale (the service then derives `degraded` as for any `down` dependency), and `n/a` before any catalog and while none offers a tool (CTX-TOOL-HEALTH-008). A call cut off by `tools.reply.max_tokens` sets the standing heartbeat `detail` `a tool call was cut off by tools.reply.max_tokens` until a later think's tool rounds all end with no cut-off call (CTX-TOOL-HEALTH-009). The rest of the heartbeat is the [think](../think/think-design.md#startup-health-and-shutdown) leaf's.

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| One line across rounds | The line stays unclosed while the model asks for a tool and the tool runs; clause numbers continue; one closing clause ends the reply | A new line per round; close the line before a wait and open another for the answer | Everything that acts once per line (the cooldown, the mood nudge, the gesture, `voice.stop.ids`, the latency join) keys on one id, and a second line would restart the cooldown and make the answer a separate reply. The sinks already keep a line open across a gap of seconds, bounded by the 300 s rule. |
| Filler line | One canned line from an owner-edited list at the 1.5 s mark when nothing has been spoken, as the first clause of the same line, exempt from the critic and the repetition check | Ask the model for a preamble in the prompt; speak the filler through `voice` directly; a fixed built-in line | The model cannot be relied on for a preamble before a call, and a model-written one is text before the call that is spoken anyway. Publishing it as the line's first clause keeps the speaking gates (HLD tenet 4) and the one-line rules; the owner's list lets the persona choose the words. |
| Built-in answer line | A fixed line when the round after a tool wait fails or comes back empty | Say nothing; the mouth's fallback line; a list | A co-host that said it would check and then stays silent is the worst outcome; the mouth fallback is for failed playback. A fixed line has no list to misconfigure and the model already answers from an error result in the ordinary case. |
| Parallel and sequential calls | Calls of a round run together when all read, one at a time in order when any acts | Always parallel; always sequential | Reads save the time of the slowest only; acts may depend on the order the model asked for. |
| Limits | Three rounds, three calls a round, 30 s of calls, a 1500 character result; past the limits a final round still carries the tools and answers its calls locally, then the reply ends | Unbounded rounds; a final round with no tool definitions; a hard cut of the reply | Every wait has a stated exit (HLD tenet 3); a request with tool history and no definitions can be rejected by a provider, and an error result lets the model finish what it started. |
| Status during a wait | Republish `brain.status` at each wait and round and every half valve interval while it lasts | Once per step; raise the valves | Salience measures each valve from the last status, so a status at half the interval means no wait or round, however long, lets it see a live reply as free. |
| Critic and the filler | The filler is spoken even with an `llm` or `http` critic; a later veto closes the line `vetoed` | Hold the filler until the critic has seen the reply; no filler under such a critic | The wait for a call is the case the filler exists for, and the critic cannot judge the owner's own words. A veto of the rest after a spoken filler is rare and must still end the line. |
| Tool results never reach the critic | The critic sees the reply and the transcript only | Show it the results | The critic judges what is said; a result is untrusted text a critic prompt would have to quote and carry for no judgement it makes. |
| Origin and the offer | cortex derives the origin from the focus and offers the tools the table of tools allows; `tools` repeats the check | Offer every tool and rely on `tools`; derive the origin in salience | Cortex knows the focus it answers; offering only what may be called keeps the model from asking for what will be refused. |
| Records | The calls and results are not recorded | Record a line per call in the transcript and memory | The transcript is what was said and heard; a record of tool traffic would enter prompts and memory as text with no author a person wrote. |

## Open Questions & Future Decisions

None.

## References

Files in leaf:
- In `services/cortex/src/cortex.ts`, the tool loop: the offer, the rounds, the requests and waits, the filler, the built-in line and the limits; in `services/cortex/src/health.ts`, `deps.tools`
- Tests: `services/cortex/test/tools.test.ts`

Other segments (direction):
- tools: `tool.catalog`, `tool.request` / `tool.result`, who can cause a call, confirming an acting call.
- model-backends: tool definitions on `ChatProvider.stream`, calls after the text, a call dropped at the token cap.
- shared-runtime: `quoteUntrusted` for a result's text.
- config: `tools.{timeout_ms, confirm_timeout_ms, max_result_chars, owner_sources, reply.*}`, `brain.salience.thinking_timeout_ms` (the half interval of the thinking status).
