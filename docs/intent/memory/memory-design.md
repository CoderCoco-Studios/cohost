---
parent: high-level-design
prefix: MEM
---

# memory

Describes the intent memory's leaves share. memory is a sub-HLD: it owns no EARS specs, and each of its five leaf LLDs below owns its design and its specs under the path-concatenated prefix `MEM-<leaf code>`. Each row in Decisions & Alternatives cites the evidence for its rationale. See the [high-level design](../../high-level-design.md).

## Context and Design Philosophy

memory is the brain's "hippocampus" (`services/memory/src/index.ts`). It turns what happened on stream into embedded rows and answers "what do we remember about X" requests over the bus ([episodes](episodes/episodes-design.md)); tells the cortex who a viewer is, new or a regular ([viewers](viewers/viewers-design.md)); keeps the short, fading notes the co-host keeps about each viewer ([notes](notes/notes-design.md)); and, in a separate one-shot run between streams, consolidates stored memories into the `## Learned` section of the personality, which it reads from its projection and writes to the personality outbox (settings-store STORE-OUT-001; [reflection](reflection/reflection-design.md)). The service, its stores and its startup are the [runtime](runtime/runtime-design.md) leaf.

These principles hold across every leaf:

- **The only region that touches Postgres, reachable only over the bus.** memory alone opens the Postgres/pgvector connection. Every other region, and the dashboard, reaches memories, viewers and notes only through the events of the Event flow below, never through Postgres and never over HTTP (HLD tenet 1). The cortex is the usual caller, but "any region may ask" (`index.ts`).
- **The durable region.** memory is the one subscriber that keeps the backlog across a restart (start mode `resume`): events published while it was down are stored when it comes back. It does not subscribe to `control`, so `pause`, `resume`, `mute` or `forget_context` addressed to it have no effect: only cortex and salience act on mute and pause, and memory keeps recording while the co-host is muted.
- **Best-effort writes, a fatal misconfiguration.** A failed write or recall logs a warning and the show goes on: the Postgres `remember` and `recall` swallow errors (`store.ts`), a failed viewer upsert is logged without losing the mention (`MEM-VWR-VIEWER-006`), and the cortex tolerates a missing or slow memory by timing out (cortex). A configuration error that would make every write fail, a vector-size mismatch between the stored tables and the configured embedder, fails startup instead (`MEM-RT-STORE-002`); the `reembed` one-shot is the way forward ([runtime](runtime/runtime-design.md#re-embedding-reembedts-reembed-runts)).
- **One identity key.** A chat viewer is the shared guard's `viewerKey` of a platform and a user id, never a display name (shared-runtime SHARED-GUARD-025..027). Viewer rows, notes, the `memory.viewer` announcement and a notes request all key on it, and a Discord voice speaker is a namespace of its own until the owner links it to a chat viewer ([viewers](viewers/viewers-design.md)). Notes about a person must never land on someone else, so no leaf resolves an identity by a guess.
- **Viewer text is untrusted everywhere.** Text a person typed is bounded on intake, and bounded and quoted again by every prompt that reads it back: capture, consolidation and reflection (Viewer text in rows and prompts, below).
- **Memories and notes stay on the LAN.** Embeddings come from local Ollama unless the hash embedder is configured ([runtime](runtime/runtime-design.md#stores-and-embedders)), and the two notes hooks run on the local `ollama` provider unless the hook itself names a hosted one ([notes](notes/notes-design.md#live-capture), `MEM-NOTES-NOTE-011`), so memories and notes leave the LAN only through explicitly configured egress (HLD tenet 8).
- **One advisory lock.** A notes consolidation pass (in the service or the `consolidate` one-shot), the `reembed` one-shot and the `reflect` one-shot hold the same Postgres session advisory lock (`withConsolidationLock`; `MEM-NOTES-CONSOL-010`, `MEM-RT-REEMBED-004`, `MEM-REFLECT-012`), so no two of them run at once, and a crashed holder never leaves it taken.
- **Swappable backends, a mock mode.** The store and the embedder are chosen by config, so the whole service can run on Redis alone (`brain.memory.store: memory`, `brain.memory.embedder: hash`), at the price of `mode: mock` and no durability ([runtime](runtime/runtime-design.md#stores-and-embedders)).
- **Older than the live conversation.** The cortex's working-memory window holds what was just said; memory holds what is older. Recall leaves out rows from the last 2 minutes, so a reply does not "remember" what was said a moment ago ([episodes](episodes/episodes-design.md#recall)). The window is a count of events and the cutoff a span of time, so the two meet approximately, not exactly.

## Event flow

Every event memory reads and publishes, with the consumer group that reads it; the leaf that owns each row is linked in its text.

| Direction | Event | Group | What happens | Evidence |
|-----------|-------|-------|--------------|----------|
| in | `chat.message` | `memory` | `touchViewer(viewerKey, user)` on every line, with the key the shared guard's `viewerKey` gives ([viewers](viewers/viewers-design.md#viewer-rows-and-identity)); if `mentionsCohost`, publish `memory.viewer` (with the viewer's `platform` and `userId`) then `remember("chat", user, text)` with the text bounded (Viewer text in rows and prompts, below) and the line's `platform`, `userId` and `messageId` recorded on the row; a line named `unknown` with no `userId` skips the viewer row and `memory.viewer` | `region.ts` |
| in | `chat.removed` | `memory` | delete the stored chat memory rows the removal covers ([episodes](episodes/episodes-design.md#forgetting-a-removed-message)) | `region.ts` |
| in | `speech.heard` | `memory` | `remember("speech", speaker, text)` for every utterance; when it carries a `speakerId`, also `touchSpeaker` so the speaker has a viewer row ([viewers](viewers/viewers-design.md#voice-speakers), `MEM-VWR-VOICE-002`) | `region.ts` |
| in | `brain.say` | `memory` | a line without `more`: if `text.length >= 2`, `remember("self", cfg.cohost.name, text)`; any publisher (cortex, reflex, operator). A line with `more` is held open instead ([episodes](episodes/episodes-design.md#streamed-lines)) | `region.ts` |
| in | `brain.clause` | `memory` | add the clause to the open line with that id; the closing clause (`last`) writes the line ([episodes](episodes/episodes-design.md#streamed-lines)) | `region.ts` |
| in | `memory.recall.request` | `memory-recall` | `store.recall(query, k)` then publish `memory.recall.reply` ([episodes](episodes/episodes-design.md#recall)) | `region.ts` |
| in | `chat.message`, `speech.heard` | `memory-notes` | live note capture on every non-skipped chat line and every non-skipped voice line that carries a `speakerId` ([notes](notes/notes-design.md#live-capture), `MEM-NOTES-CAPTURE-*`, `MEM-NOTES-VOICE-003`) | `capture.ts` |
| in | `brain.status` | `memory` | remember the cortex's latest state, so a consolidation pass runs only while the cortex is idle ([notes](notes/notes-design.md#consolidation), `MEM-NOTES-CONSOL-002`); an `idle` or `muted` state also writes every open streamed line ([episodes](episodes/episodes-design.md#streamed-lines)) | `region.ts`, `startup.ts` |
| in | `memory.notes.request` | `memory-recall` | answer the cortex with the notes of the named viewers ([notes](notes/notes-design.md#surfacing-to-the-cortex), `MEM-NOTES-SURF-*`) | `surface.ts`, `region.ts` |
| in | `memory.viewers.request` | `memory-recall` | owner operations from the [dashboard Viewers page](../dashboard/viewers/viewers-design.md) ([notes](notes/notes-design.md#owner-operations), `MEM-NOTES-ADMIN-*`; [viewers](viewers/viewers-design.md#owner-operations-on-viewers), `MEM-VWR-ADMIN-006`) | `admin.ts`, `region.ts` |
| out | `memory.viewer` | | `{user, platform, userId?, isNew, msgCount, regular}`; published before the slow embed so the cortex has it when it builds the reply ([viewers](viewers/viewers-design.md#regular-status)) | `region.ts`; `MEM-VWR-VIEWER-002` |
| out | `memory.recall.reply` | | `{id, memories:[{ts(epoch ms), kind, who, text, similarity}]}` | `region.ts` |
| out | `memory.notes.reply` | | `{id, viewers:[{user, regular, msgCount, notes:[{layer, category, text? (never for health or family), hint?, strength}]}]}` | `surface.ts` (`MEM-NOTES-SURF-001`) |
| out | `memory.viewers.reply` | | `{id, ok, error?, detail?, data?}` | `admin.ts` (`MEM-NOTES-ADMIN-007`) |

Two consumer groups exist so a recall never queues behind the embed plus INSERT
writes (`startup.ts`). A third group, `memory-notes`, runs live note capture,
so a slow classifier call never delays memory writes or recall answers
(`MEM-NOTES-CAPTURE-001`). All subscribe with the bus start mode `resume`
(`MEM-RT-EVT-001`): a group the subscription creates starts at the newest entry
(`XGROUP CREATE ... $`), and a group that already exists resumes after its last
delivered entry. So:

- on the very first start (no groups yet), events published before the groups are
  created are never seen;
- on any later start the service receives everything published while it was
  down, up to the stream's approximate 20 000-entry cap
  (`crates/cohost-bus/src/consts.rs`), and stores it. Every other subscribing service
  uses start mode `latest`, which resets its group to `$` on each start; memory
  is the exception because the backlog is exactly what it exists to keep.

How the service subscribes, reports ready and handles a handler error is the [runtime](runtime/runtime-design.md#event-handling) leaf's.

## Viewer text in rows and prompts

Text a person typed is untrusted (HLD tenet 13), and memory is where it is stored and where three prompts read it. Memory uses the shared untrusted text guard ([shared-runtime](../shared-runtime/shared-runtime-design.md) Untrusted text guard).

- **Intake.** Before a row is embedded and stored, and before a line goes to the capture hook, the text is `boundText`: with `viewer_text.max_chars` for a `chat` line and with `brain.input_limits.speech_max_chars` for a `speech` line, whatever put the event on the bus (the chat sense bounds already; a bus-level injection does not pass through it). The name is bounded too: the `user` of a chat line and the `speaker` of a voice line, with `viewer_text.max_name_chars`, `unknown` when nothing remains, before it is a memory's `who`, a viewer row's display or the capture hook's viewer name (MEM-EPI-WRITE-008), as working-memory and affect bound names. A co-host (`self`) line is stored as it is. The embedder never receives an unbounded message.
- **What is read back.** A stored row is bounded at the write, but nothing relies on that when it is read: each prompt that reads rows or notes bounds and quotes what it renders. Memory's own prompts do so as their leaves describe: the capture prompt in [notes](notes/notes-design.md#live-capture), the consolidation prompt in [notes](notes/notes-design.md#consolidation) and the reflection prompt in [reflection](reflection/reflection-design.md#the-reflection-prompt); cortex does the same for recalled memories and notes ([cortex](../cortex/context/context-design.md) Prompt and reply).
- **A chat line with no usable name.** A `chat.message` that carries no `userId` and whose `user` is `unknown` (`UNKNOWN_NAME`, the name a bounded-to-nothing name falls back to) creates no viewer row, publishes no `memory.viewer` and captures no note, because a viewer with no `userId` is keyed by platform and name and every such viewer would otherwise share one row and one set of notes, and notes about a person must never land on someone else. The line is still remembered as a memory when it mentions the co-host (MEM-EPI-WRITE-006, MEM-EPI-WRITE-007, MEM-VWR-VIEWER-007, MEM-NOTES-CAPTURE-012 to MEM-NOTES-CAPTURE-020, MEM-NOTES-CONSOL-018, MEM-NOTES-CONSOL-019, MEM-REFLECT-013 to MEM-REFLECT-015).

## Leaves

| Leaf | Owns | Design |
|---|---|---|
| episodes (`MEM-EPI`) | Storing memories from chat, speech and the co-host's lines, streamed lines held until they close, test injection, recall, forgetting a removed message | [episodes-design.md](episodes/episodes-design.md) |
| viewers (`MEM-VWR`) | Viewer rows and the `viewerKey` identity, `memory.viewer`, the regular rule and the subscriber flag, owner placeholders, a voice speaker's identity and its link to a chat viewer, `set_regular` | [viewers-design.md](viewers/viewers-design.md) |
| notes (`MEM-NOTES`) | Viewer notes: layers and strength, live capture, consolidation, surfacing to the cortex, the owner's operations on notes, a voice speaker's notes | [notes-design.md](notes/notes-design.md) |
| reflection (`MEM-REFLECT`) | The one-shot reflection pass into the personality's `## Learned` section | [reflection-design.md](reflection/reflection-design.md) |
| runtime (`MEM-RT`) | Consumer groups and their subscriptions, the stores and their schema, backend and embedder selection, re-embedding, startup and shutdown, health | [runtime-design.md](runtime/runtime-design.md) |

## Edge cases

| Case | Handling | Spec |
|---|---|---|
| Mute, pause, `forget_context` | memory ignores `control`; notes are unaffected | `MEM-RT-EVT-002` |

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Where vectors live | Postgres with pgvector, hnsw cosine index | in-process index; dedicated vector DB | One durable store holds memories, viewers and the reflection cursor (`meta`), so a vector search, a viewer update and the cursor share one dependency and one backup; pgvector's hnsw index gives approximate cosine search without running a separate vector service, and an in-process index would not survive a restart; `store.ts` |
| Two consumer groups | `memory` (writes) and `memory-recall` | one group | Comment `startup.ts`: "so a recall never queues behind the (embed + INSERT) writes." |
| Capture consumer group | Third group `memory-notes` | classify inside the `memory` group handler |. The classifier call is slower than an embed; in the shared handler it would delay memory writes and, through ordering, `memory.viewer`. `MEM-NOTES-CAPTURE-001` |
| Restart start mode | `resume` for every group: the backlog published while memory was down is stored | `latest` (reset to `$` each start) like every other subscriber | owner decision 2026-11-01: memory is the durable region and wants the backlog; delivery is still at-most-once across a crash (event-bus); `MEM-RT-EVT-001` |
| Mute and pause | Memory never reads `control`; it records while the co-host is muted | honour mute/pause | owner decision 2026-11-01: only the services that act on mute and pause (cortex, salience) see them |
| Write error handling | `remember`/`recall` swallow and warn; a failed `touchViewer` is caught, logged, and the mention is still remembered | throw everywhere; let the bus drop the whole event | owner decision 2026-11-01: the show goes on without memory, and a viewer-table error must not lose the memory itself; `store.ts`, `MEM-VWR-VIEWER-006` |
| Owner access path | `memory.viewers.request` / `memory.viewers.reply` over the bus | the dashboard queries Postgres; memory serves an HTTP API the dashboard calls | HLD tenet 1: only memory touches Postgres and services do not call each other over HTTP. event names. `MEM-NOTES-ADMIN-*`, `MEM-VWR-ADMIN-006` |
| Viewer text in memory's prompts and rows | Bound on intake with the shared guard; every prompt that reads chat, chat rows or notes bounds and quotes what it renders, once; speech is bounded and unquoted; the capture input carries an origin; a nameless chat line makes no viewer row or note | A private bound and quoting in memory; mark the line only; rely on the bound at the write; quote every kind | One implementation of the treatment serves every prompt (HLD tenet 11). Capture reads every chat line, so it sees the most attacker-chosen text of any prompt. A row or note read back later is viewer text that took a detour through storage, and the store can hold rows written before any limit, so a read-time bound is the one that holds. Speech is the streamer's and guests' (owner decision), so it is not quoted, which is why capture needs the origin. The capture validator and the forbidden-topic filter already limit what an obeyed line could write, so marking is not the only line of defence. |
| Retention of YouTube viewers | A YouTube viewer is remembered exactly as a Twitch viewer: viewer row, remembered chat lines and notes are kept across streams with no platform-specific expiry. Owner decision 2026-11-16 | Expire YouTube-sourced rows and notes 30 days after the viewer last chatted; store nothing from YouTube (memory ignores `chat.message` with `platform: youtube`) | The YouTube API Services Developer Policies (III.E.4) say that stored API data is to be deleted or refreshed after 30 days, and deleted within 7 days of a user's request. Keeping YouTube viewers' rows and notes indefinitely does not meet the 30-day term, and cohost has no refresh of stored YouTube data; the owner made this decision knowing that. The dashboard's Viewers page is the means of deleting a viewer's notes on request (`clear`, `delete_note`); it has no operation that deletes a viewer's row or stored chat lines. |
| Testable reflection and startup | `runReflect` (`reflect-run.ts`) and `startMemory` (`startup.ts`) take their dependencies as arguments; `reflect.ts` and `main.ts` only wire them | keep the logic at module load | Both entry files run at import, which made the cursor, readiness, retry and subscription behaviour untestable; `MEM-REFLECT-008`, `MEM-RT-HEALTH-007`, `MEM-RT-EVT-001` |

## Open Questions & Future Decisions

None at this level; each leaf lists its own.

## References

- Code: `services/memory/src/{index,main,startup,region,store,cursor,backend,fake-store,notes,capture,surface,admin,consolidation,consolidator,scheduler,consolidate,consolidate-run,reembed,reembed-run,reflect,reflect-run,learned,health}.ts`,
  `services/memory/package.json`, `services/memory/tsconfig.json`
- Tests: `services/memory/test/{admin,backend,capture,consolidate-run,consolidation,contract,fake-store,health,main,memory,notes,notes-store,notes-store.pg,reembed,reflect,region,scheduler,startup,surface}.test.ts` and the shared `store-contract.ts`
- Parent: [high-level-design](../../high-level-design.md)
- Config keys read besides `brain.memory.*`: `viewer_text.max_chars`, `viewer_text.max_name_chars`, `brain.input_limits.speech_max_chars`.
- Depends on: shared-runtime (`@cohost/shared/untrusted`), event-bus (events `chat.message`, `speech.heard`, `brain.say`, `brain.clause`,
  `memory.*`, `Bus.subscribe/publish`, start mode `resume`, the `onReady` group-ready option), config
  (`loadConfig`, `urls.database`, `loadPersonality`,
  `brain.memory.*`), model-backends (`Ollama`, `HashEmbedder`, `createChatProvider`),
  region-hooks (`Module` for `memory.capture` and `memory.consolidator`),
  control-plane (heartbeat contract, `startHeartbeat`, `tracked`, manifest start
  mode `resume` and groups `memory`, `memory-recall` and `memory-notes`), cortex (`brain.status`, read to pace consolidation)
- Depended on by: cortex (sends `memory.recall.request` and `memory.notes.request`,
  consumes `memory.recall.reply`, `memory.notes.reply` and `memory.viewer`), tools (sends `memory.recall.request` for `memory_lookup` and consumes `memory.recall.reply`),
  dashboard (test injection of chat and speech reaches memory with
  `injected`/`remember` flags; Viewers page through `memory.viewers.*`),
  deployment (compose service `memory`, reflect and consolidate invocation, the
  notes model pull)
- External: PostgreSQL with the pgvector extension (`pg` ^8.13), Ollama embeddings, Redis streams
