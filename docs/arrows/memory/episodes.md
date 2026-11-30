# Arrow: memory/episodes

What memory stores and recalls: memories from chat, speech and the co-host's lines, a streamed line held until it closes, test injection, recall, and forgetting a removed message. A leaf of the [memory](../../intent/memory/memory-design.md) sub-HLD.

## Status

**MAPPED.** 37 specs: 37 implemented, 0 gaps, 0 deferred. Built and proven in both stores by the store contract, including the Postgres run in CI: chat rows carry their platform, user id and message id, and a removed message or user is forgotten by deleting its chat rows (MEM-EPI-WRITE-009, MEM-EPI-FORGET-001 to MEM-EPI-FORGET-007). A streamed line is held by id and written as one `self` row on its closing clause, an idle or muted status, the 300 s idle bound or stop (MEM-EPI-WRITE-010 to MEM-EPI-WRITE-019).

Orientation:

- Design: [episodes-design.md](../../intent/memory/episodes/episodes-design.md); the consumer groups, the durable `resume` start and the 2-minute boundary with working-memory are the [memory](../../intent/memory/memory-design.md) sub-HLD's.
- Cross-segment edges: event-bus carries the events stored and the Streamed lines contract; shared-runtime's `boundText` bounds intake; cortex and tools ask for recall; chat publishes `chat.removed`.

## Architecture

**Key Components:**
1. `region.ts` — the `memory` group's handler: `remember` for chat, speech and `self`, the open streamed lines, `skipInjected`, `chat.removed`, and the recall answer in the `memory-recall` group.
2. `store.ts` / `fake-store.ts` — `remember`, `recall` (2-minute cutoff, `min_similarity`) and `forget` in each store; `limits.ts` — the intake bounds.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: memory)

### LLD
- docs/intent/memory/memory-design.md (sub-HLD)
- docs/intent/memory/episodes/episodes-design.md

### EARS
- docs/intent/memory/episodes/episodes-specs.md (37 specs, prefix `MEM-EPI`: 37 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec MEM-EPI-` annotations are in:
- services/memory/test/backend.test.ts
- services/memory/test/capture.test.ts
- services/memory/test/fake-store.test.ts
- services/memory/test/main.test.ts
- services/memory/test/memory.test.ts
- services/memory/test/recall-publisher.test.ts
- services/memory/test/region.test.ts
- services/memory/test/startup.test.ts
- services/memory/test/store-contract.ts

### Code
`@spec MEM-EPI-` annotations are in:
- services/memory/src/fake-store.ts
- services/memory/src/limits.ts
- services/memory/src/region.ts
- services/memory/src/startup.ts
- services/memory/src/store.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Storing memories | MEM-EPI-WRITE-001 to MEM-EPI-WRITE-009 | 9 | 0 | 0 |
| Streamed lines | MEM-EPI-WRITE-010 to MEM-EPI-WRITE-019 | 10 | 0 | 0 |
| An operator preview | MEM-EPI-WRITE-020 | 1 | 0 | 0 |
| Test injection | MEM-EPI-INJ-001 to MEM-EPI-INJ-003 | 3 | 0 | 0 |
| Recall | MEM-EPI-RECALL-001 to MEM-EPI-RECALL-007 | 7 | 0 | 0 |
| Forgetting a removed message | MEM-EPI-FORGET-001 to MEM-EPI-FORGET-007 | 7 | 0 | 0 |

**Summary:** 37 specs: 37 implemented, 0 deferred, 0 gaps.

## Work Required

### Must Fix
None.

### Nice to Have
None.
