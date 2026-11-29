# Arrow: memory/viewers

Who a viewer is: viewer rows keyed by `viewerKey`, the `memory.viewer` announcement, the regular rule and the subscriber flag, owner placeholders, a voice speaker's identity and its link to a chat viewer, and `set_regular`. A leaf of the [memory](../../intent/memory/memory-design.md) sub-HLD.

## Status

**MAPPED.** 23 specs: 23 implemented, 0 gaps, 0 deferred. Viewer identity by platform and user id (`viewerKey`) is built in both stores and proven by the contract. A key-looking owner placeholder name is refused (MEM-VWR-REG-006), and a Discord id that could form a chat viewer's key is refused (MEM-VWR-VOICE-011).

Orientation:

- Design: [viewers-design.md](../../intent/memory/viewers/viewers-design.md); the notes a row carries are the [notes](notes.md) leaf's, and the retention of YouTube viewers is the [memory](../../intent/memory/memory-design.md) sub-HLD's owner decision.
- Cross-segment edges: shared-runtime's `viewerKey` (SHARED-GUARD-025..027) keys every chat row; ears publishes `speakerId`; cortex reads `memory.viewer`; the dashboard's Viewers page sends `set_regular`, `link_discord` and `unlink_discord`.

## Choices

- Viewers are keyed by the shared `viewerKey` (SHARED-GUARD-025..027), never case-folded by id. Voice rows (`discord:<speakerId>`) are a separate namespace read by the voice rules; owner placeholders (MEM-VWR-REG-003) stay readable until claimed (the MEM-VWR-VIEWER-011 readings, recorded in the LLD).

## Architecture

**Key Components:**
1. `region.ts` — `touchViewer` and `memory.viewer` for each chat line, `touchSpeaker` for a voice line with a `speakerId`.
2. `admin.ts` — `set_regular`, `link_discord`, `unlink_discord`; `store.ts` / `fake-store.ts` — the viewer rows, placeholders and `viewer_links`.

## References

### HLD
- docs/high-level-design.md (Segments table, brain: memory)

### LLD
- docs/intent/memory/memory-design.md (sub-HLD)
- docs/intent/memory/viewers/viewers-design.md

### EARS
- docs/intent/memory/viewers/viewers-specs.md (23 specs, prefix `MEM-VWR`: 23 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec MEM-VWR-` annotations are in:
- services/memory/test/admin.test.ts
- services/memory/test/capture.test.ts
- services/memory/test/fake-store.test.ts
- services/memory/test/memory.test.ts
- services/memory/test/region.test.ts
- services/memory/test/store-contract.ts
- services/memory/test/surface.test.ts

### Code
`@spec MEM-VWR-` annotations are in:
- services/memory/src/admin.ts
- services/memory/src/capture.ts
- services/memory/src/fake-store.ts
- services/memory/src/notes.ts
- services/memory/src/region.ts
- services/memory/src/store.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Viewers | MEM-VWR-VIEWER-001 to MEM-VWR-VIEWER-003, MEM-VWR-VIEWER-006 to MEM-VWR-VIEWER-011 | 9 | 0 | 0 |
| Regular status and viewer row | MEM-VWR-REG-001 to MEM-VWR-REG-006 | 6 | 0 | 0 |
| Voice speakers | MEM-VWR-VOICE-001 to MEM-VWR-VOICE-002, MEM-VWR-VOICE-004 to MEM-VWR-VOICE-006, MEM-VWR-VOICE-010 to MEM-VWR-VOICE-011 | 7 | 0 | 0 |
| Owner operations | MEM-VWR-ADMIN-006 | 1 | 0 | 0 |

**Summary:** 23 specs: 23 implemented, 0 deferred, 0 gaps.

## Work Required

### Must Fix
None.

### Nice to Have
None.
