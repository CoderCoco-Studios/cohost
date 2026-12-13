---
parent: memory
prefix: MEM-RT
---

# memory/runtime

Describes the intended design of memory's runtime leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [runtime-specs.md](runtime-specs.md). Parent: the [memory](../memory-design.md) sub-HLD, which holds the region's bus contract, its consumer groups and the principles the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The runtime leaf is the memory service as a process and the stores the other leaves run on: the consumer-group subscriptions and how they start, the Postgres `MemoryStore` and the in-process `InMemoryStore` behind one interface, the embedders, the schema and its vector size, the `reembed` one-shot that moves a database to a new vector size, startup, the heartbeat and shutdown, and how the one-shots load their configuration. The other leaves say what memory does; this leaf says what it runs on.

It carries the [memory](../memory-design.md) sub-HLD's principles into the machinery: Postgres is opened here and nowhere else; writes are best effort but a vector-size mismatch ends startup; the store and the embedder are swappable, and either substitute reports `mode: mock`; and the service reports `ready` only once every consumer group exists, so the durable backlog is never dropped by a group created late.

## Event handling

Handler: `createMemoryHandler` in `services/memory/src/region.ts`. One handler
function is shared by the `memory` and `memory-recall` consumer groups; the
`memory-notes` group has its own handler (`capture.ts`) (`startup.ts`).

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

An event type the handler does not act on (for example `affect.state`) changes nothing and publishes nothing (`MEM-RT-EVT-002`). Memory does not subscribe to `control`, so `pause`, `resume`, `mute` and `forget_context` never reach it and it keeps recording while the co-host is muted (Edge cases, below).

Every subscription passes `start: "resume"` (`startup.ts`). The control-plane
manifest also starts memory in `resume` mode (`packages/control/src/manifest.ts`);
a control-plane `fresh` start resets its three groups to `$` first.

`ready` is reported once every consumer group exists (`MEM-RT-START-005`). Each
subscription passes the bus's `onReady` option, which the bus calls once the group
exists and is positioned, before the first read; `startup.ts` waits for all of them
and fails startup if a subscription rejects first. Calling `resetGroup` from memory
would move a resumed group to `$` and drop the backlog, so it is not used.

Bus handler errors are caught, logged, and the entry is acked
(`packages/bus/src/index.ts`), so an exception in this handler drops
that event rather than retrying it. The handler therefore catches a failed
`touchViewer` itself, logs it, skips `memory.viewer` and still remembers the
mention (`MEM-VWR-VIEWER-006`, `region.ts`).

## Stores and embedders

Factories in `services/memory/src/backend.ts`:

- `createMemoryEmbedder(cfg)`: `brain.memory.embedder === "hash"` gives `HashEmbedder`
  from `@cohost/llm` (no network); anything else gives `new Ollama(cfg.llm)`
  regardless of `llm.provider` (`backend.ts`, LLM-EMBED-004).
- `createStore(cfg, embedder, log)`: `brain.memory.store === "memory"` gives
  `InMemoryStore`, which ignores the supplied embedder; anything else gives the
  Postgres `MemoryStore` (`backend.ts`).

Both stores implement `MemoryBackend` (`services/memory/src/store.ts`): `init, connect,
reembed, remember, recall, touchViewer, recentSince, getMeta, setMeta, close` for memories,
viewers and metadata; for viewers `getViewer, findNameKeyedViewerByDisplay, getLinkedViewer, ensureViewer, touchSpeaker,
setRegular, listViewers, linkDiscord, unlinkDiscord, listLinks`; and for viewer notes
`embedText, insertNote, reinforceNote, markSurfaced, listNotes, listDeletions, deleteNote,
restoreDeletion, clearNotes, dirtyNoteCount, dirtyViewerKeys, commitViewer, purgeSoftDeletions,
withConsolidationLock`. `region.ts` types the store as
`Pick<MemoryStore, ...>` of the methods it uses, which either backend satisfies
structurally.

### Postgres `MemoryStore` (`store.ts`)

- Pool: `new pg.Pool({ connectionString: urls.database(), max: 4 })`
  (`store.ts`); `DATABASE_URL`, default `postgres://cohost:cohost@127.0.0.1:5432/cohost`
  (`packages/config/src/index.ts`). The pool is built in the constructor, so
  `reflect` (with the Postgres store) and the unit tests create one.
- Every pool query goes through `MemoryStore.query` (`store.ts`), which wraps it
  with `tracked()` and reports the outcome to the `onQuery` callback; the service
  passes `health.setPostgres` (`main.ts`), so `deps.postgres` follows the latest
  query (`MEM-RT-HEALTH-005`).
- `init()` (`store.ts`): embeds the literal `"hello"` to learn the vector
  dimension, then `CREATE EXTENSION IF NOT EXISTS vector`, `CREATE TABLE IF NOT
  EXISTS` for `memories(id, ts, kind, who, text, embedding vector(dims), platform, user_id, message_id)` (the last three nullable text columns, set on chat rows, with an index on `(platform, message_id)` and one on `(platform, user_id)`; MEM-RT-STORE-004),
  `viewers(user_key PK, display, first_seen, last_seen, msg_count, regular_manual, is_sub, placeholder)` and
  `meta(k PK, v)`, the tables of the [viewers](../viewers/viewers-design.md#storage) and [notes](../notes/notes-design.md#storage) leaves' Storage sections and their
  btree indexes (`viewers_placeholder_idx`, `viewer_links_user_idx`, `viewer_notes_user_idx`,
  `viewer_notes_dirty_idx`, `viewer_note_deletions_user_idx`), then an hnsw cosine index whose
  failure is only a warning.
  The dimension is fixed when the table is first created. `init` compares the
  existing column's dimension (`atttypmod` of `memories.embedding`,
  `checkDimensions`, `store.ts`) with the probed one and throws
  `DimensionMismatchError` (`store.ts`, code `MEMORY_DIM_MISMATCH`) naming
  both when they differ. Startup does not retry that error, so the service ends in
  its fatal exit instead of running with every write and recall failing
  (`MEM-RT-STORE-002`). The operator's way out is the `reembed` command (Re-embedding).

- `recentSince(cursor, limit=400)` and `getMeta/setMeta` back the reflection job
  (`store.ts`). `recentSince` selects `WHERE (ts, id) > ($1::timestamptz, $2)
  ORDER BY ts, id LIMIT $3`, returning `ts` also as microsecond text (`"tsText"`).

### In-memory `InMemoryStore` (`fake-store.ts`)

Same interface, state in JS arrays and maps, lost on exit. It embeds with
`@cohost/llm`'s `HashEmbedder` (64 dims, signed FNV-1a buckets over
`[\p{L}\p{N}]+` tokens, L2-normalised, a fixed unit vector for empty text;
model-backends LLM-EMBED-005, 006), the same embedder `store=postgres` with
`embedder=hash` uses, so hash-mode recall behaves the same in both stores
(MEM-RT-BACKEND-004). Signed buckets make unrelated texts score near or below zero
and related texts lower than plain word overlap would, so the fake store's recall
tests choose fixtures whose similarity clears `min_similarity` (default 0.35)
rather than relying on any overlap scoring positive. `recall` mirrors the SQL semantics: 2-minute cutoff against an
injectable clock, cosine by dot product, sort, top `k`, `min_similarity` filter
(`fake-store.ts`). `touchViewer` stores the key as given, without case-folding (`MEM-VWR-VIEWER-008`), counts from 1 and never
returns notes other than `""` (`fake-store.ts`). `recentSince` returns rows
after the `(ts, id)` cursor in `(ts, id)` order with a default limit of 400, and
`meta` is a `Map` (`fake-store.ts`).

## Re-embedding (`reembed.ts`, `reembed-run.ts`)

After the owner changes the embedder to one with another vector size, `init` refuses the
existing tables (`MEM-RT-STORE-002`). The `reembed` one-shot (`node services/memory/dist/reembed.js`, the Compose `reembed` job in the
`maintenance` profile, deployment DEPLOY-COMPOSE-021) is the way forward. The owner runs it with the app's
Re-embed action, which starts that job and is refused while the memory service runs (control-plane CTRL-STACK-059).

- `runReembed` (`reembed-run.ts`) takes the consolidation lock (`MEM-RT-REEMBED-004`), calls
  `MemoryStore.reembed`, logs per-table progress and a summary, and closes the store.
  With `store=memory` it only warns (`MEM-RT-REEMBED-005`); a failure logs `reembed failed` and
  sets exit code 1 (`MEM-RT-REEMBED-006`).
- `MemoryStore.reembed` probes the embedder's dimension, then for each of `memories`,
  `viewer_notes` and `viewer_note_deletions` that exists and whose `embedding` column has another
  dimension: adds a staging column `embedding_new vector(N)` (dropping a leftover one of another
  dimension), embeds the rows that still have no new vector in pages of 100 (`memories` from
  `<who>: <text>`, the note tables from `text`, the text the write path embeds) and stores each
  vector as it is made. Only when every row of every table is done does one transaction drop the old
  columns and rename the staging ones, after which the hnsw index on `memories` is recreated
  (a failure is a warning, as in `init`). Nothing but the vectors changes (`MEM-RT-REEMBED-001`,
  `MEM-RT-REEMBED-003`). When every column already has the right dimension it does nothing
  (`MEM-RT-REEMBED-002`).
- The old columns keep serving until the swap, so a failed or killed run is harmless and a rerun
  continues where it stopped. The lock is a session advisory lock, so a crashed run never leaves
  it held.

## Startup, health and shutdown

Config read: `brain.memory.{store, embedder, recall_k, min_similarity, regular_messages, notes.*}` (the isolation
overrides `MEMORY_STORE`, `MEMORY_EMBEDDER` replace them by key path, config CFG-ISO-007),
`cohost.name`, `cohost.streamer` (reflect), `llm.*` (Ollama client), and `DATABASE_URL` (internal wiring, config
CFG-ENV-013); the heartbeat interval is the heartbeat package's fixed 5000 ms (shared-runtime SHARED-LIFE-007).

The one-shots `consolidate`, `reembed` and `reflect` do not run on `runService`; each creates its logger first, then, inside one `try`, resolves the config directory its `--config-dir` argument names (config CFG-DIR-001) before it waits for its credentials message and loads the configuration, so a malformed argument (CFG-DIR-009), a missing projection or an invalid section ends the one-shot with the loader's message in the readable terminal form and in its log file and status 1 (MEM-RT-START-007), as `runService` does for the service (shared-runtime SHARED-BOOT-002).

Startup sequence (`startMemory` in `services/memory/src/startup.ts`, called from
`memoryMain` in `main.ts` (`runMemory`, on the shared `runService` bootstrap); its dependencies are injected so `startup.test.ts` runs it without
Redis, Ollama or Postgres):

1. The shared bootstrap (`runService`) starts the heartbeat immediately: state `starting`.
2. If store or embedder is non-default, warn `mode mock; data is not durable`.
3. If `store=postgres` and `embedder=ollama`: ping Ollama every 3 s forever; each miss
   sets `deps.ollama=down` and reports heartbeat `degraded` with the detail
   `waiting for ollama (embeddings)`, as the cortex does while it waits for its
   backend (`MEM-RT-HEALTH-007`); success sets `ok` (`startup.ts`).
4. If `store=postgres`: `store.init()` with a retry every 3 s; each failure sets
   `deps.postgres=down` and reports `degraded` with a detail naming Postgres
   (`MEM-RT-HEALTH-007`), success sets `ok`, and the 21st failure rethrows so the
   process logs `fatal` and exits 1 (`startup.ts`, `main.ts`). A
   `DimensionMismatchError` is rethrown at once, without a retry
   (`MEM-RT-STORE-002`). Otherwise a single `store.init()` on the fake
   (`startup.ts`).
5. Start the subscriptions (`memory`, `memory-recall` and `memory-notes`) with `start: "resume"`, call `heartbeat.ready()`
   (once every group exists, `MEM-RT-START-005`), log `memory online`
   (`startup.ts`).

Health (`health.ts`): `MemoryHealth` builds the `HeartbeatSpec`. `mode` is `live`
only for postgres plus ollama, else `mock`. `deps.postgres` is `n/a` unless the
store is Postgres; `deps.ollama` is `n/a` unless postgres plus ollama. The embedder
handed to the store is wrapped with `tracked()` so each `embed()` success or failure
sets `deps.ollama` (`health.ts`), giving `degraded` at runtime when Ollama
stops answering. Postgres pool queries are wrapped the same way (`store.ts`),
so `deps.postgres` follows the latest query and a Postgres outage after startup
shows as `degraded` even though `remember`/`recall` swallow the error
(`MEM-RT-HEALTH-005`). Heartbeat contract and `degraded` derivation are owned by the
control-plane segment (`packages/shared/src/lifecycle.ts`).

The two hooks the service runs, `memory.capture` and `memory.consolidator`, report through the same `hookHealth` and `pingHooks` as the other region hooks (region-hooks, HOOK-HEALTH-004, HOOK-HEALTH-005). `memoryMain` builds both, hands `hookHealth([capture, consolidator])` to `MemoryHealth` (`attachHooks`), which merges `hook.memory.capture` and `hook.memory.consolidator` into `deps` (nothing for a rules hook) and makes the mode `mock` also while either hook sits on the mock provider, and starts `pingHooks` without waiting (`MEM-RT-HEALTH-008`, `MEM-RT-HEALTH-009`). Only the long-running service has a heartbeat: the one-shot `consolidate` run builds the consolidator hook and the `reflect` run builds none, and neither publishes health.

Shutdown: a teardown step registered with the bootstrap stops the bus then closes the store (`main.ts`); the
`stopping` heartbeat is sent by the heartbeat package's `beforeShutdown` hook.
Before closing the store, memory records that a shutdown consolidation run is owed
(`MEM-NOTES-CONSOL-013`, [notes](../notes/notes-design.md#consolidation)).

## Edge cases

| Case | Handling | Spec |
|---|---|---|
| Mute, pause, `forget_context` | memory ignores `control`; notes are unaffected | `MEM-RT-EVT-002` |

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Two consumer groups | `memory` (writes) and `memory-recall` | one group | Comment `startup.ts`: "so a recall never queues behind the (embed + INSERT) writes." |
| Restart start mode | `resume` for every group: the backlog published while memory was down is stored | `latest` (reset to `$` each start) like every other subscriber | owner decision 2026-11-01: memory is the durable region and wants the backlog; delivery is still at-most-once across a crash (event-bus); `MEM-RT-EVT-001` |
| Mute and pause | Memory never reads `control`; it records while the co-host is muted | honour mute/pause | owner decision 2026-11-01: only the services that act on mute and pause (cortex, salience) see them |
| Embedder for memory | Always local Ollama unless `embedder=hash` | follow `llm.provider` | Keeps the vector size independent of the chat model: commit `969f6d7` ("Embeddings always come from local Ollama so the memory table's vector size is independent of the chat model"), `packages/config/src/schema.ts`. Not following `llm.provider: mock` is deliberate, "avoids silent offline" (commit `51d5a9c` review notes). |
| Vector dimension | Probed from a live embedding at first `init` | fixed constant in config | Comment `store.ts`: "Probe embedding size so the table matches whatever model is configured." |
| Vector dimension mismatch | Fail `init` loudly, no retry, fatal exit | silently keep running; report degraded; migrate or re-embed | owner decision 2026-11-01: a mismatch makes every write and recall fail while health says `ok`, so it must stop startup; migration is decided separately; `MEM-RT-STORE-002` |
| Moving to a new vector dimension | A `reembed` one-shot, started by the app's Re-embed action, that stages new vectors in `embedding_new` and swaps every table's column in one transaction | a table per model; drop and start over; migrate lazily inside the running service | The stored text is the source of truth and the owner keeps memories and viewer notes across an embedder change; staging keeps the old vectors serving until every row is done, so an interrupted run loses nothing. A table per model would split recall across vector spaces that cannot be compared; starting over throws away notes the owner curated; a running service would race live writes with half-migrated columns. The dimension check at `init` stays fatal (`MEM-RT-STORE-002`). `MEM-RT-REEMBED-*` |
| Isolated backend | Separate in-process store that embeds with `@cohost/llm`'s `HashEmbedder` | Its own unsigned hash embedder | One embedder means fake-store tests exercise the vectors hash mode really stores; a second hasher with different tokens, signs and empty-text output made the two disagree. The fake still ignores `brain.memory.embedder` and needs no network. Owner decision (shared-runtime, Hash embedding). |
| Mode reporting | `mock` if either store or embedder is non-default | per-dependency mode | `live` means memory as a real stream needs it: persistent rows and semantic recall. Either substitute (the in-process store forgets on restart; the hash embedder matches words, not meaning) means recall is not real, so the mode says `mock`; which dependency is substituted is already visible per dependency as `n/a` in `deps`; `health.ts` |
| Postgres health | Every pool query feeds `deps.postgres` through `tracked()`; `degraded` with a detail while waiting for Ollama or Postgres at startup | startup-only flag; stay `starting` while waiting | owner decision 2026-11-01: the heartbeat reflects runtime dependency state, as the cortex does; `MEM-RT-HEALTH-005`, `MEM-RT-HEALTH-007` |
| Startup readiness vs group creation | `ready` is reported once every subscription's `onReady` (the bus's group-ready option, event-bus) has fired; startup waits for all of them | report ready right after starting the subscriptions; wait with a timer; call `resetGroup` first; raw Redis `XGROUP CREATE` | `resetGroup` would move a resumed group to `$`, and raw Redis access would bypass the bus; the bus's `onReady` hook is the group-exists signal, implemented in the shared foundation (`MEM-RT-START-005`) |
| Real-Postgres coverage | The store contract and the Postgres-specific checks run against pgvector in CI (`COHOST_TEST_DATABASE_URL`); they skip with a message where no database is configured | recorded SQL only | The `atttypmod` dimension query, the `(ts, id)` row comparison and `listViewers` are SQL the fakes cannot check. |

## Open Questions & Future Decisions

None.

## References

Files in leaf:
- `services/memory/src/{index,main,startup,backend,health,oneshot,reembed,reembed-run}.ts`, and the pool, `init`, `connect`, `reembed` and schema parts of `services/memory/src/{store,fake-store}.ts`
- Tests: `services/memory/test/{startup,main,health,backend,reembed,oneshot-config,boot-projection,contract,memory}.test.ts` and the shared `store-contract.ts`

Other segments (direction):
- shared-runtime: `runService`, the heartbeat, `tracked` (SHARED-LIFE-001, SHARED-LIFE-007, SHARED-BOOT-002).
- event-bus: `Bus.subscribe` with start mode `resume` and the `onReady` group-ready option.
- config: `loadConfig`, `urls.database`, `brain.memory.{store, embedder}`, the isolation overrides (CFG-ISO-007).
- model-backends: `Ollama` and `HashEmbedder` (LLM-EMBED-004 to LLM-EMBED-006).
- settings-store: the one-shots wait for the memory unit's credentials message before they load the configuration from its projection (STORE-DLV-004, `oneshot.ts`).
- region-hooks: `hookHealth` and `pingHooks` for the two notes hooks (HOOK-HEALTH-004, HOOK-HEALTH-005).
- control-plane: the heartbeat contract and the manifest that starts memory in `resume` mode with its three groups; deployment: the compose service and the `reembed` job.
