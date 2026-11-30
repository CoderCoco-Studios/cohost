# memory/episodes specs

Prefix `MEM-EPI`. Design: [episodes-design.md](episodes-design.md). These specs cover what memory stores and recalls: the memories written from chat, speech and the co-host's lines (including a streamed line held until it closes), test injection, recall, and forgetting a removed message. `[x]` = implemented, `[ ]` = intended but not yet implemented (gap), `[D]` = deferred. Test paths are relative to the repo root; a `<!-- test: -->` pointer names the test file that carries the matching `@spec` annotation; `<!-- openspec: -->` names the retired OpenSpec requirement the line descends from (the LID line wins where they differ).

## Storing memories

- [x] **MEM-EPI-WRITE-001**: When a `chat.message` arrives, the memory service shall remember it as kind `chat` with its text as bounded by MEM-EPI-WRITE-006 (who = the message `user`) only if `mentionsCohost` is true, and shall store nothing for unaddressed chat. <!-- openspec: memory § Storing memories --> <!-- test: services/memory/test/region.test.ts, services/memory/test/region.test.ts -->
- [x] **MEM-EPI-WRITE-002**: When a `speech.heard` arrives, the memory service shall remember it as kind `speech` with its text as bounded by MEM-EPI-WRITE-007 with who = the `speaker`. <!-- openspec: memory § Storing memories --> <!-- test: services/memory/test/region.test.ts -->
- [x] **MEM-EPI-WRITE-003**: When a `brain.say` without `more` that is not a preview (MEM-EPI-WRITE-020) arrives from any publisher, the memory service shall remember it as kind `self` (who = `cfg.cohost.name`) only if its text is two or more characters. <!-- openspec: memory § Storing memories --> <!-- test: services/memory/test/region.test.ts -->
- [x] **MEM-EPI-WRITE-004**: When the Postgres store remembers a line, it shall embed the string `"<who>: <text>"` and insert `kind`, `who`, `text` and the embedding as a pgvector literal into table `memories`. <!-- openspec: memory § Storing memories --> <!-- test: services/memory/test/memory.test.ts -->
- [x] **MEM-EPI-WRITE-005**: If embedding or INSERT throws while remembering, the Postgres store shall log a warning and not propagate the error. <!-- openspec: memory § Storing memories --> <!-- test: services/memory/test/memory.test.ts -->
- [x] **MEM-EPI-WRITE-006**: When the memory service remembers a `chat` line, it shall store and embed its text as `boundText(text, viewer_text.max_chars)`, whatever put the event on the bus.
- [x] **MEM-EPI-WRITE-007**: When the memory service remembers a `speech` line, it shall store and embed its text as `boundText(text, brain.input_limits.speech_max_chars)`.
- [x] **MEM-EPI-WRITE-008**: When the memory service takes in a `chat.message` or `speech.heard`, it shall bound the `user` or `speaker` name with `boundText(name, viewer_text.max_name_chars)`, using `unknown` when nothing remains, before using it as a memory's `who`, a viewer row's display or the capture hook's viewer name.
- [x] **MEM-EPI-WRITE-009**: When the memory service remembers a `chat.message` as kind `chat`, it shall record the message's `platform`, and its `userId` and `messageId` when present, on the stored row, in both stores. <!-- test: services/memory/test/region.test.ts, services/memory/test/store-contract.ts -->

## Streamed lines

Design: [Streamed lines](episodes-design.md#streamed-lines). A streamed reply is one `self` row, written when its line closes; memory's 300 s write-out bound counts memory's own events (it is not the line-end bound of event-bus).

- [x] **MEM-EPI-WRITE-010**: When a `brain.say` carrying `more` arrives, the memory service shall open a line keyed by its `id` holding its text and its `skipInjected` decision, and write no row yet; more than one line may be open at once.
- [x] **MEM-EPI-WRITE-011**: When a `brain.clause` arrives for an open line, whose `seq` is exactly one more than the last it accepted and whose text is not empty, the memory service shall add the text to the line, separated by one space.
- [x] **MEM-EPI-WRITE-012**: When a `brain.clause` arrives for an `id` with no open line, or with a `seq` that is a duplicate or out of order, the memory service shall drop it, logging a warning for the latter; an empty closing clause shall append nothing.
- [x] **MEM-EPI-WRITE-013**: When a `brain.clause` with `last` true arrives for an open line, the memory service shall write the line as one row of kind `self` (who = `cfg.cohost.name`) if its text is two or more characters, and close it.
- [x] **MEM-EPI-WRITE-014**: When a `brain.status` of `idle` or `muted` arrives, the memory service shall write and close every open line.
- [x] **MEM-EPI-WRITE-015**: When 300 s have passed since the memory service last read a `brain.say` or `brain.clause` of an open line, it shall write and close that line.
- [x] **MEM-EPI-WRITE-016**: When the memory service stops, it shall write every open line.
- [x] **MEM-EPI-WRITE-017**: When the memory service restarts, it shall hold no open line: a line open at the restart is lost, and the `brain.clause` events replayed for it shall be dropped.
- [x] **MEM-EPI-WRITE-018**: A `brain.say` of another line, and a `brain.status` of `thinking` or `speaking`, shall close no open line and drop no later clause of it.
- [x] **MEM-EPI-WRITE-019**: Where an open line's `brain.say` was injected and not remembered (MEM-EPI-INJ-*), the memory service shall write no row for the line or its clauses.
- [x] **MEM-EPI-WRITE-020**: When a `brain.say` marked `preview` (event-bus BUS-EVT-064) arrives, the memory service shall neither remember it (MEM-EPI-WRITE-003) nor open a line for it (MEM-EPI-WRITE-013). <!-- test: services/memory/test/region.test.ts -->

## Test injection

- [x] **MEM-EPI-INJ-001**: When a `chat.message`, `speech.heard` or `brain.say` arrives with `injected` true and `remember` not true, the memory service shall store no memory, touch no viewer row and publish no `memory.viewer`. <!-- openspec: memory § Storing memories; memory § Injected chat and viewers --> <!-- test: services/memory/test/region.test.ts -->
- [x] **MEM-EPI-INJ-002**: When a `chat.message`, `speech.heard` or `brain.say` arrives with `injected` true and `remember` true, the memory service shall handle it exactly like a real event. <!-- openspec: memory § Injected chat and viewers --> <!-- test: services/memory/test/region.test.ts -->
- [x] **MEM-EPI-INJ-003**: When an event without `injected` true carries `remember` false, the memory service shall ignore the `remember` flag and handle the event normally. <!-- openspec: memory § Storing memories (Flag ignored on real events) --> <!-- test: services/memory/test/region.test.ts -->

## Recall

- [x] **MEM-EPI-RECALL-001**: When a `memory.recall.request` arrives, the memory service shall publish `memory.recall.reply` carrying the same `id` and the recalled memories as `{ts (epoch ms), kind, who, text, similarity}`; an empty list is a valid answer. <!-- openspec: memory § Recall --> <!-- test: services/memory/test/region.test.ts, services/memory/test/backend.test.ts -->
- [x] **MEM-EPI-RECALL-002**: Where a `memory.recall.request` omits `k`, the memory service shall use `brain.memory.recall_k` (default 6). <!-- openspec: memory § Recall --> <!-- test: services/memory/test/memory.test.ts -->
- [x] **MEM-EPI-RECALL-003**: When the Postgres store recalls, it shall embed the query and return up to `k` rows ordered by cosine distance, excluding rows whose `ts` is within the last 2 minutes. <!-- openspec: memory § Recall --> <!-- test: services/memory/test/memory.test.ts -->
- [x] **MEM-EPI-RECALL-004**: When recalling, the memory service shall drop any result whose similarity is below `brain.memory.min_similarity` (default 0.35), keeping results equal to it. <!-- openspec: memory § Recall --> <!-- test: services/memory/test/memory.test.ts, services/memory/test/fake-store.test.ts -->
- [x] **MEM-EPI-RECALL-005**: If `k` is 0 or less, the memory store shall return an empty list without embedding or querying. <!-- openspec: memory § Recall --> <!-- test: services/memory/test/memory.test.ts, services/memory/test/fake-store.test.ts -->
- [x] **MEM-EPI-RECALL-006**: If embedding or the recall query fails, the Postgres store shall log a warning and return an empty list, so the memory service still publishes a `memory.recall.reply`. <!-- openspec: memory § Recall --> <!-- test: services/memory/test/memory.test.ts -->
- [x] **MEM-EPI-RECALL-007**: When a `memory.recall.request` arrives, the memory service shall answer it in the same way whichever service published it (the cortex for a reply's focus, the tools service for `memory_lookup`), and shall publish the reply with the request's `id` only.

## Forgetting a removed message

- [x] **MEM-EPI-FORGET-001**: The memory service shall read `chat.removed` in the `memory` consumer group in start mode `resume`, in the same subscription as `chat.message`. <!-- test: services/memory/test/startup.test.ts -->
- [x] **MEM-EPI-FORGET-002**: When a `chat.removed` of `scope` `message` arrives, the memory service shall delete every stored memory row of kind `chat` whose `platform` equals the event's `platform` and whose `message_id` equals its `messageId`, in both stores. <!-- test: services/memory/test/store-contract.ts, services/memory/test/region.test.ts -->
- [x] **MEM-EPI-FORGET-003**: When a `chat.removed` of `scope` `user` arrives, the memory service shall delete every stored memory row of kind `chat` whose `platform` equals the event's `platform` and whose `user_id` equals its `userId`, in both stores. <!-- test: services/memory/test/store-contract.ts -->
- [x] **MEM-EPI-FORGET-004**: When a `chat.removed` of `scope` `all` arrives, the memory service shall delete no stored memory row. <!-- test: services/memory/test/store-contract.ts -->
- [x] **MEM-EPI-FORGET-005**: When a `chat.removed` matches no stored memory row, the memory service shall change nothing and raise no error. <!-- test: services/memory/test/store-contract.ts -->
- [x] **MEM-EPI-FORGET-006**: If deleting the rows for a `chat.removed` fails, then the memory service shall log a warning and handle the next event. <!-- test: services/memory/test/region.test.ts -->
- [x] **MEM-EPI-FORGET-007**: When a `chat.removed` arrives, the memory service shall leave every viewer row, its `msg_count` and flags, and every viewer note and deletion record unchanged. <!-- test: services/memory/test/store-contract.ts -->
