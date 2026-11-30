---
parent: memory
prefix: MEM-EPI
---

# memory/episodes

Describes the intended design of memory's episodes leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [episodes-specs.md](episodes-specs.md). Parent: the [memory](../memory-design.md) sub-HLD, which holds the region's bus contract, its consumer groups and the principles the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The episodes leaf is memory's record of what happened on stream. Every chat line that addresses the co-host, every utterance heard and every line the co-host speaks becomes one embedded row in `memories`, and recall answers "what do we remember about X" with the stored rows nearest a query. A row is an episode, not a fact about a person: the [viewers](../viewers/viewers-design.md) leaf counts who spoke and the [notes](../notes/notes-design.md) leaf keeps what a viewer is like.

Three things shape the leaf. Rows are written best effort and nothing on the live path waits for them, as the [memory](../memory-design.md) sub-HLD's principles require. A row is a whole line: a reply streamed clause by clause is one row, written when its line closes, because recall embeds and matches a row as a whole. And recall is for what is older than the live conversation: it leaves out the last 2 minutes, which the cortex already holds in its working-memory transcript. A chat message the platform removed is forgotten by deleting its rows, and a test-injected line is stored only when it asks to be.

## Storing memories

The `memory` consumer group's handler stores three kinds of row: a `chat.message` that mentions the co-host becomes a `chat` row recording the line's `platform`, `userId` and `messageId`; every `speech.heard` becomes a `speech` row; and every line the co-host speaks, from any publisher, becomes a `self` row; chat that does not address the co-host is not stored (MEM-EPI-WRITE-001 to MEM-EPI-WRITE-003, MEM-EPI-WRITE-009). The text and the name are bounded on intake under the sub-HLD's [untrusted-text policy](../memory-design.md#viewer-text-in-rows-and-prompts) (MEM-EPI-WRITE-006 to MEM-EPI-WRITE-008). In the Postgres store:

- `remember` embeds `"<who>: <text>"` and inserts the pgvector literal `[a,b,...]`
  (`store.ts`, `toVector` at `store.ts`). Kinds: `chat`, `speech`, `self`.

## Streamed lines

A reply the co-host speaks clause by clause is one line, and memory stores one `self` row for it holding the text of the clauses cortex published, whether the reply finished, was cut by a check or was interrupted ([event-bus](../../event-bus/event-bus-design.md) Streamed lines). One row, not one per clause, because recall embeds and matches a row as a whole, and a clause alone is a poor memory of what was said.

- A `brain.say` marked `preview` (an operator preview, event-bus BUS-EVT-064) is never stored and opens no line: it plays only in the operator's dashboard tab and is not something the co-host said on stream (MEM-EPI-WRITE-020).
- A `brain.say` without `more` is stored at once.
- A `brain.say` with `more` opens a line in memory, keyed by its id: the first clause and the `skipInjected` decision of the `brain.say`. More than one line may be open at once. Each `brain.clause` adds its text to the open line with its id, separated by one space, when its `seq` is exactly one more than the last it accepted for the line and its text is not empty; any other clause is dropped with a warning (an empty closing event appends nothing). A line is written, as one row with the usual `text.length >= 2` rule, when the first of these happens for it: its closing clause (`last`) arrives; cortex reports `idle` or `muted` through `brain.status`, which says it has nothing pending and so closes every open line (a safety for a line whose closing clause never came, as after a cortex crash); 300 seconds pass since the line's last `brain.say` or `brain.clause` was read (memory's write-out bound, the same number as the 300 s of [event-bus](../../event-bus/event-bus-design.md) Streamed lines but counted on memory's own events only); or memory stops. Another line's `brain.say` (an operator `say`, a reflex) and a `thinking` or `speaking` status close nothing and drop no later clause: a `thinking` status is published for a focus cortex declines while a reply is still streaming.
- A `brain.clause` for an id with no open line (the line was written, or memory started in the middle of it) is ignored.
- An open line is a small in-memory entry that nothing waits on, so it adds no wait to the live path. Open lines are not persisted: a line open when memory restarts is lost, and the clauses the `resume` group replays for it find no open line and are ignored. Persisting open lines was rejected as machinery for the rare loss of one line.

## Test injection

`skipInjected` (`region.ts`) returns true for `injected === true && remember !== true`.
For `chat.message`, `speech.heard` and `brain.say` an injected, not-remembered event
causes no viewer row, no `memory.viewer`, and no memory row (`region.ts`); the clauses of such a line, which carry no flags, follow the line's `brain.say` and are not remembered either.
`remember` is ignored on events that are not `injected` (`region.test.ts`).
`memory.recall.request` has no injection flag and is always served, whoever asks: cortex for the focus of each reply and the tools service for the model's own `memory_lookup` question ([tools](../../tools/tools-design.md) Built-in tools). Both read the reply by `id`; each ignores a reply to the other's request.

## Recall

A `memory.recall.request` is answered in the `memory-recall` consumer group, so it never queues behind a write, and the reply carries the request's `id` (MEM-EPI-RECALL-001, MEM-EPI-RECALL-007). The in-process store recalls the same way over hash vectors ([runtime](../runtime/runtime-design.md#in-memory-inmemorystore-fake-storets)). In the Postgres store:

- `recall` (`store.ts`): `k <= 0` returns `[]` with no query; otherwise embeds
  the query and selects `1 - (embedding <=> $1) AS similarity` where `ts < now() -
  interval '2 minutes'` ordered by cosine distance, limit `k`, then filters in JS by
  `similarity >= min_similarity`. The 2-minute exclusion keeps the immediate
  conversation out of "memories". `k` defaults to `brain.memory.recall_k` (default 6;
  `min_similarity` default 0.35, `packages/config/src/schema.ts`).

## Forgetting a removed message

When a platform removes chat, the chat sense publishes `chat.removed` ([event-bus](../../event-bus/event-bus-design.md), [chat](../../chat/chat-design.md) Forgetting a removed message), and memory forgets what it stored from that chat. The `memory` group reads it in the same subscription as `chat.message`, in start mode `resume`, and the bus delivers one entry at a time in stream order (BUS-SUB-006), so a removal always arrives after the message it names, including after a restart that replays the backlog, and never races that message's embed and insert (`MEM-EPI-FORGET-001`).

- `scope: message` deletes the `memories` rows of kind `chat` with that `platform` and `messageId`.
- `scope: user` deletes the `memories` rows of kind `chat` with that `platform` and `userId`: every remembered line of that viewer.
- `scope: all` deletes no row. A stored row is durable across streams and a cleared chat names no viewer or message, so memory cannot tell which stored rows belong to the cleared chat. The working-memory windows forget it; stored memory does not.
- A removal that matches no row changes nothing; a failing delete is logged at warn level and the next event is handled.

What memory does not do, plainly: it does not undo a viewer-notes capture that already ran, and it does not trace a note back to the message it came from, so a note derived from a removed message stands (the owner deletes it on the Viewers page); it does not change the viewer row, its `msg_count` or its flags; and a removal is not moderation: cohost never acts on the platform (HLD Non-Goal 1).

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Recency exclusion | `ts < now() - 2 minutes` | include everything | Keeps the live conversation, which the cortex already has in its working-memory transcript, out of recalled memories, so a reply does not "remember" what was said a moment ago. The window is a fixed time span while the cortex window is a count of events (`brain.working_memory_events`), so the two are an approximation of each other, not an exact match; `store.ts`, `fake-store.ts` |
| A streamed line is one memory row, written when it closes | Hold each open line by id and write one `self` row at its closing clause, an `idle` or `muted` status, a 300 s bound or shutdown | A row per clause; write the first clause at once and update the row as clauses arrive; write only the whole planned reply; persist open lines so a restart keeps them | Recall and the reflection pass read a `self` row as the co-host's line, so one row per line keeps them reading lines. Updating a stored row would embed it again for every clause. The text is what cortex published, the stance already taken for a failed line (the mouth decision Long-term memory keeps the intended line): a cut reply is remembered as far as it went. The status and the 300 s bound end the hold when no closing clause comes; a next line or a `thinking` status says nothing about this line, so neither closes it. Open lines live in memory only: persisting them is machinery for the rare loss of one line when the service restarts mid-line. |
| Memory kinds | `MemoryKind` is `chat`, `speech` or `self` | a `note` kind beside them | Nothing writes a `note` row: viewer notes live in `viewer_notes` (the [notes](../notes/notes-design.md) leaf), so the type names only the kinds stored. |
| Recall `k` validation | Left to the bus schema, which rejects `k <= 0` (`packages/bus/src/events.ts`); the stores keep their `k <= 0` short-circuit for `recall_k: 0` from config | validate again in the handler | A second check would restate the schema; `recall_k: 0` never reaches the store as a request because the cortex sends none. |
| Recall k=0 | Short-circuit with no embed or query | query anyway | `config/config.example.yaml` documents `recall_k: 0` as "disables recall"; `store.ts`, `fake-store.ts` |
| Forgetting a removed message | `chat.removed` deletes the stored chat rows it names (`message`: by platform and message id; `user`: by platform and user id) and nothing else; `all` deletes no stored row | Mark rows deleted and keep them; also delete the viewer's notes, row and counts; delete every stored chat row of the platform on `all`; trace notes back to their line | Owner decision 2026-11-16: cohost forgets a message the platform removed, without acting on the platform. A row is the only place chat text is stored, so deleting it is forgetting; notes are a model's description and carry no link to a line, so they are not traced back and the owner deletes them on the Viewers page; a viewer row holds only a name, a count and flags. A cleared chat names no message, and stored rows outlive the stream, so `all` is limited to the windows. `MEM-EPI-FORGET-001` to `MEM-EPI-FORGET-007` |

## Open Questions & Future Decisions

None.

## References

Files in leaf:
- `services/memory/src/region.ts` (the `memory` group's writes, streamed lines, injection, `chat.removed` and the recall answer), `services/memory/src/limits.ts`, and the `remember`, `recall` and `forget` parts of `services/memory/src/{store,fake-store}.ts`
- Tests: `services/memory/test/{region,memory,fake-store,backend,recall-publisher}.test.ts` and the shared `store-contract.ts`

Other segments (direction):
- event-bus: `chat.message`, `chat.removed`, `speech.heard`, `brain.say`, `brain.clause`, `brain.status` and `memory.recall.request` in, `memory.recall.reply` out; the Streamed lines contract.
- shared-runtime: `boundText` on intake (`@cohost/shared/untrusted`).
- config: `brain.memory.{recall_k, min_similarity}`, `viewer_text.max_chars`, `viewer_text.max_name_chars`, `brain.input_limits.speech_max_chars`, `cohost.name`.
- cortex asks for recall for a reply's focus and tools for `memory_lookup`; the dashboard injects test lines with `injected` and `remember`; chat publishes `chat.removed`.
