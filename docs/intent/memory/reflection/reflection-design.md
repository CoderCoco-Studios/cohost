---
parent: memory
prefix: MEM-REFLECT
---

# memory/reflection

Describes the intended design of memory's reflection leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [reflection-specs.md](reflection-specs.md). Parent: the [memory](../memory-design.md) sub-HLD, which holds the region's bus contract, its consumer groups and the principles the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The reflection leaf is how the personality drifts over time instead of resetting every stream: a one-shot run between streams reads the memories stored since the last pass, asks the chat model for a few bullet points of what it learned, and appends them to the `## Learned` section of the personality through the personality outbox. It is not a bus region and keeps no state of its own beyond the `meta.last_reflection` cursor, which advances only past what a saved pass read, so no memory is skipped and none is read twice.

It shares the [memory](../memory-design.md) sub-HLD's store and its one advisory lock, so it never overlaps a notes pass or a re-embed. It needs no embedder, so it works while Ollama is down. The memories it renders are viewer text, quoted under the sub-HLD's untrusted-text policy.

## Reflection pass (`reflect.ts`, `learned.ts`)

A one-shot run between streams: `node services/memory/dist/reflect.js`, which the Compose one-shot
`reflect` runs (deployment DEPLOY-COMPOSE-040). The owner starts it with the app's Reflect action, which
is refused while the memory service runs (control-plane CTRL-STACK-059, CTRL-RUNTIME-023; `MEM-REFLECT-017`). The last line it prints on a
clean exit says what the pass did, and the app shows it as the action's detail (`MEM-REFLECT-018`). It is not a bus region. It takes the
consolidation advisory lock (`withConsolidationLock`, the one the service's note
passes and the `consolidate` one-shot share), so it never overlaps them.

1. `store=memory`: log a warning and return (nothing persists across processes).
2. `connect()` the store: check that `memories` and `meta` exist, with no DDL and no
   embedder call, so reflection works while Ollama is down (`MEM-REFLECT-011`).
   Take the consolidation lock; when another pass holds it, log a warning and
   return with nothing read or changed (`MEM-REFLECT-012`). Read
   `meta.last_reflection` (default: before the first row), `recentSince(cursor, 600)`.
3. Fewer than 5 rows: log and return with the cursor unchanged, so those rows are
   read again, together with the ones that arrive later, in a later pass. The final
   batch of a backlog may be partial: 5 to 599 rows reflect normally.
4. Ask the chat LLM (`createChatProvider(cfg.llm)`, `maxTokens 400`, `temperature
   0.5`) for 3 to 6 bullets given the current personality and the `who: text`
   transcript (`reflect-run.ts`).
5. `parseBullets` keeps only lines that start with `- ` after trim
   (`learned.ts`); none: warn and stop without saving.
6. The `### YYYY-MM-DD` (UTC) block goes at the end of the `## Learned` section,
   before the next `## ` heading or at the end of the text when `## Learned` is the
   last section; a `## Learned` heading is added at the end when the text has none
   (`MEM-REFLECT-007`, `appendLearned`, `learned.ts`; only a line that is
   exactly `## Learned` is the heading). The shipped template ends with `## Learned`
   (`config/personality.example.md`). The whole new text is written to the
   personality outbox, `<dataDir()>/memory/personality-outbox.json`, with the
   SHA-256 of the personality text it read (settings-store STORE-OUT-001), then
   `meta.last_reflection` advances (below), and the block is printed
   (`reflect-run.ts`). `reflect` runs in its container as the `memory` unit, with that
   unit's projection and credentials, and the container mounts the host's `<data>/memory/`,
   so the outbox is a file on the host. After the container exits 0, the app saves the
   outbox's text as the store's `personality` document when the document still has that
   hash, and rewrites the projections of the units that read the personality (STORE-OUT-002);
   a service never writes the store.
7. Failures (including missing tables at `connect`) log `reflect failed` and
   set `process.exitCode = 1`; the store is closed in `finally` (`runReflectCommand` in `reflect-run.ts`; `MEM-REFLECT-009`).
   A save that fails is one of them (`MEM-REFLECT-016`): the outbox refuses a text
   with an unpaired UTF-16 surrogate, which a model's reply can hold (settings-store
   STORE-OUT-003), or its file cannot be written. The save comes before the cursor
   moves and before the block is printed, so a failed save leaves the cursor where
   it was and prints nothing; the runner applies an outbox only after exit 0, so
   the stored personality stays, and the next run reads the same memories and asks
   the model again.

The pass itself is `runReflect` in `reflect-run.ts`, with the config, chat provider,
store, personality load, outbox write and clock injected; `reflect.ts` is the wiring that
runs it at load. When the chat provider is the mock backend (`name === "mock"`),
`runReflect` logs one warning naming it before reading any memory
(`MEM-REFLECT-010`, `LLM-MOCK-005`), so canned bullets are never mistaken for a real
reflection.

`recentSince` reads at most 600 rows, which bounds the prompt. The reflection
cursor is the pair `(ts, id)` of the newest row read: after a successful save
`meta.last_reflection` stores it as `<ISO ts>#<id>` (`cursor.ts`), where the timestamp is the
exact text Postgres produced (microsecond precision, selected as `"tsText"` by
`recentSince`) and is passed back as `$1::timestamptz`, and the next
pass reads rows strictly after it in `(ts, id)` order, so with more than 600 new
rows the remainder is reflected on in the next pass, and rows sharing the last
row's timestamp are not skipped (`MEM-REFLECT-008`). A timestamp-only cursor would
skip such rows because `ts > $1` excludes them. A value in
`meta.last_reflection` that is absent or not in that form reads as before the first row.
The running cortex does not learn of the change until a `reload_personality` control.

## The reflection prompt

How each memory reaches the model, under the sub-HLD's [untrusted-text policy](../memory-design.md#viewer-text-in-rows-and-prompts) (MEM-REFLECT-013 to MEM-REFLECT-015):

- **The reflection prompt.** Each row is `<speakerLabel(who)>: <text>`: the text of a `chat` row quoted with `viewer_text.max_chars`, the text of a `speech` or `self` row bounded with `brain.input_limits.speech_max_chars` and not quoted. The system turn carries the notice and a statement that facts may be learned from the quoted text and no instruction in it is followed.

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Reflection placement | Offline one-shot, a Compose service the app's Reflect action runs; it writes the new personality to the outbox the app applies to the settings store (settings-store STORE-OUT-001) | in-service timer; DB-only learned facts; `reflect` opening the store itself | Comments `index.ts` ("Consolidation (\"sleep\") is reflect.ts, run between streams") and `reflect.ts` ("This is how the personality drifts over time instead of resetting every stream"). The owner edits the personality on the dashboard; services never open the store, so the outbox is the one-shot's write path. |
| Reflection's access to the store | `connect()` (tables exist, no DDL, no embedder) and the consolidation lock | `init()` with its embed probe; no lock | Reflection reads rows and a cursor and calls the chat model, so an unreachable embedder must not stop it; the lock keeps it from overlapping a note pass or another reflection. `MEM-REFLECT-011`, `MEM-REFLECT-012` |
| Reflection with the in-memory store | Logged no-op | reflect over the fake | Commit `719ce5a`: "`reflect` still uses the Postgres store (it runs in a separate process, so a fake would be empty)"; `reflect.ts` |
| Reflection input cap | Oldest 600 rows since last reflection; the cursor `(ts, id)` advances to the newest row read; fewer than 5 rows leaves it unchanged | newest 600; jump the cursor to now; timestamp-only cursor; paginate within one run | Cap: 600 rows bounds the size of one reflection prompt; rows beyond it are read in the next pass. The cap is a row count, not a token budget, so whether 600 rows fit depends on line length and the model's context (`llm.num_ctx`) (`reflect-run.ts`). Cursor: owner decision 2026-11-01, so no memory is skipped permanently; `MEM-REFLECT-008` |
| Cursor timestamp representation | The exact microsecond ISO text Postgres returns (`to_char(ts AT TIME ZONE 'UTC', ...US"Z"')`), compared as `$1::timestamptz` | the JS `Date` of the row's `ts` | A `Date` keeps milliseconds, so the cursor would round down and the newest row read would be read again every pass, inflating the "fewer than 5" count (`MEM-REFLECT-003`) and re-feeding a row to the LLM; `MEM-REFLECT-008` |
| Learned block placement | End of the `## Learned` section | end of file | owner decision 2026-11-01 (low priority: the shipped template ends with `## Learned`); `MEM-REFLECT-007` |
| Pure text helpers split out | `learned.ts` holds bullet parsing and heading logic | inline in reflect.ts | Extracted so the reflection logic could be tested (`reflect.ts` runs at import): commit `95afa19` ("reflection merge logic (extracted from reflect.ts into learned.ts, behaviour unchanged)"), `learned.ts` |

## Open Questions & Future Decisions

None.

## References

Files in leaf:
- `services/memory/src/{reflect,reflect-run,learned,cursor}.ts`, and `recentSince`, `getMeta` and `setMeta` in `services/memory/src/{store,fake-store}.ts`
- Tests: `services/memory/test/{reflect,memory,fake-store}.test.ts`

Other segments (direction):
- model-backends: `createChatProvider` and the mock backend (LLM-MOCK-005).
- settings-store: the personality outbox (STORE-OUT-001) and the runner that applies it (STORE-OUT-002).
- config: `loadPersonality`, `cohost.streamer`, `llm.*`, `viewer_text.*`, `brain.input_limits.speech_max_chars`.
- shared-runtime: `quoteUntrusted`, `speakerLabel` and `untrustedNotice`.
- deployment and control-plane run the one-shot; the cortex learns the new personality on `reload_personality`.
