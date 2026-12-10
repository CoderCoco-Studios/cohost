# Arrow: dashboard/viewers

The Viewers page: its master and detail layout, its routes, their access protection, and the Viewers screen's states. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 27 specs: 27 implemented, 0 gaps, 0 deferred. Every stored viewer note is listed with its deletions, can be deleted or restored, and the regular flag is set here; every `/viewers` route, reads included, passes the one gate, and viewer notes never travel on `/ws` (DASH-SRV-FEED-007).

Orientation:

- Design: [viewers-design.md](../../intent/dashboard/viewers/viewers-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: Memory owns the notes and answers the page over a bus request and reply ([memory/notes](../../intent/memory/notes/notes-design.md#owner-operations); `set_regular` and the Discord links: [memory/viewers](../../intent/memory/viewers/viewers-design.md#owner-operations-on-viewers)).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/viewers/viewers-design.md

### EARS
- docs/intent/dashboard/viewers/viewers-specs.md (27 specs, prefix `DASH-VIEWERS`: 27 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec DASH-VIEWERS-` annotations are in:
- services/dashboard/test/ui/components-display.test.tsx
- services/dashboard/test/ui/stylesheet.test.tsx
- services/dashboard/test/ui/viewers.test.tsx
- services/dashboard/test/ui/visual-defects.test.tsx
- services/dashboard/test/viewers.test.ts
- services/dashboard/test/conformance/viewers.test.ts
- services/dashboard/test/conformance/feed-redis.test.ts
- crates/cohost-dashboard/tests/viewers.rs

### Code
`@spec DASH-VIEWERS-` annotations are in:
- services/dashboard/src/feed.ts
- services/dashboard/src/host.ts
- services/dashboard/src/routes.ts
- services/dashboard/src/viewers.ts
- crates/cohost-dashboard/src/viewers.rs
- services/dashboard/ui/src/screens/viewers/MemoryExplainer.tsx
- services/dashboard/ui/src/screens/viewers/ViewerDetail.tsx
- services/dashboard/ui/src/screens/viewers/ViewerList.tsx
- services/dashboard/ui/src/screens/viewers/index.tsx
- services/dashboard/ui/src/screens/viewers/memory.ts
- services/dashboard/ui/src/screens/viewers/useViewers.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Viewers page | DASH-VIEWERS-001 to DASH-VIEWERS-027 | 27 | 0 | 0 |

**Summary:** 27 specs: 27 implemented, 0 deferred, 0 gaps.
