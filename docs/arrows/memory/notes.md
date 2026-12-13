# Arrow: memory/notes

The viewer notes: layers and strength, live capture, consolidation, surfacing to the cortex, the owner's operations on notes, and a voice speaker's notes. A leaf of the [memory](../../intent/memory/memory-design.md) sub-HLD.

## Status

**MAPPED.** 70 specs: 70 implemented, 0 gaps, 0 deferred. Built in both stores and proven by the contract. Name-only surfacing reaches name-keyed rows only (MEM-NOTES-SURF-006), a link's `discord_display` is never a name key (MEM-NOTES-VOICE-007), and a voice turn reaches a linked speaker's notes by `speakerId` through the link (MEM-NOTES-SURF-008). The `consolidate` command is what the Compose one-shot `consolidate` runs when the app's Consolidate action starts it (MEM-NOTES-CONSOL-012).

Orientation:

- Design: [notes-design.md](../../intent/memory/notes/notes-design.md); which row a note belongs to is the [viewers](viewers.md) leaf's; the untrusted-text policy, the LAN-only rule for the notes models and the advisory lock shared with `reembed` and `reflect` are the [memory](../../intent/memory/memory-design.md) sub-HLD's.
- Cross-segment edges: region-hooks runs `memory.capture` and `memory.consolidator`; model-backends provides their providers; shared-runtime quotes viewer text; cortex asks with `memory.notes.request`, and its `brain.status` paces a pass; the dashboard's Viewers page sends the owner operations.

## Choices

- Chat lines have `«` and `»` replaced with straight quotes before bounding, so no hook payload carries those marks (MEM-NOTES-CAPTURE-020). Speech lines are not changed.

## Architecture

**Key Components:**
1. `capture.ts` — the `memory-notes` group: the capture hook and the writer (suppression, duplicate, soft return, insert); `notes.ts` — strength, fade and the category hints.
2. `consolidation.ts`, `consolidator.ts`, `scheduler.ts`, `consolidate.ts`, `consolidate-run.ts` — the pass, its hook, its idle pacing and triggers, and the one-shot.
3. `surface.ts` — `memory.notes.request`; `admin.ts` — the owner operations on notes.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: memory)

### LLD
- docs/intent/memory/memory-design.md (sub-HLD)
- docs/intent/memory/notes/notes-design.md

### EARS
- docs/intent/memory/notes/notes-specs.md (70 specs, prefix `MEM-NOTES`: 70 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec MEM-NOTES-` annotations are in:
- services/memory/test/admin.test.ts
- services/memory/test/capture.test.ts
- services/memory/test/consolidate-run.test.ts
- services/memory/test/consolidation.test.ts
- services/memory/test/fake-store.test.ts
- services/memory/test/main.test.ts
- services/memory/test/memory.test.ts
- services/memory/test/notes-store.pg.test.ts
- services/memory/test/notes.test.ts
- services/memory/test/region.test.ts
- services/memory/test/scheduler.test.ts
- services/memory/test/startup.test.ts
- services/memory/test/store-contract.ts
- services/memory/test/surface.test.ts

### Code
`@spec MEM-NOTES-` annotations are in:
- services/memory/src/admin.ts
- services/memory/src/capture.ts
- services/memory/src/consolidate-run.ts
- services/memory/src/consolidate.ts
- services/memory/src/consolidation.ts
- services/memory/src/consolidator.ts
- services/memory/src/fake-store.ts
- services/memory/src/main.ts
- services/memory/src/notes.ts
- services/memory/src/region.ts
- services/memory/src/scheduler.ts
- services/memory/src/startup.ts
- services/memory/src/store.ts
- services/memory/src/surface.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Notes and strength | MEM-NOTES-NOTE-001 to MEM-NOTES-NOTE-012 | 12 | 0 | 0 |
| Live capture | MEM-NOTES-CAPTURE-001 to MEM-NOTES-CAPTURE-020 | 20 | 0 | 0 |
| Consolidation | MEM-NOTES-CONSOL-001 to MEM-NOTES-CONSOL-019 | 19 | 0 | 0 |
| Surfacing to the cortex | MEM-NOTES-SURF-001 to MEM-NOTES-SURF-009 | 9 | 0 | 0 |
| Owner operations | MEM-NOTES-ADMIN-001 to MEM-NOTES-ADMIN-005, MEM-NOTES-ADMIN-007 | 6 | 0 | 0 |
| Voice speakers' notes | MEM-NOTES-VOICE-003, MEM-NOTES-VOICE-007 to MEM-NOTES-VOICE-009 | 4 | 0 | 0 |

**Summary:** 70 specs: 70 implemented, 0 deferred, 0 gaps.

## Work Required

### Must Fix
None.

### Nice to Have
None.
