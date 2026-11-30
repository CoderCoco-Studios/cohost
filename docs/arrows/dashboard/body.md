# Arrow: dashboard/body

The Body page: the dashboard's home, the figure, the event flow, the feed scoping and a lab per part. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 117 specs: 112 implemented, 2 gaps, 3 deferred. The Body page (`services/dashboard/ui/src/screens/body/`) is built: the part map `parts.ts`, the event flow `flow.ts` and `packets.ts`, the feed's scoping `feedScope.ts`, the status strip's `tiles.ts`, the Wiring lists `wiring.ts`, the figure `Figure.tsx` and one module per lab under `labs/`. The Mouth lab's Pick a voice sends a line's own voice and speed (DASH-BODY-LAB-011 to -014), and its Preview in this tab plays a line in this tab only (DASH-BODY-LAB-018). Deferred: the lab capabilities that wait on other segments (the per-line pitch, the Attention lab's focus match, the Services test sheet's Spine link). Gaps: the figure's Holo Classic look (DASH-BODY-011) and its parallax (DASH-BODY-044), checked by eye.

Orientation:

- Design: [body-design.md](../../intent/dashboard/body/body-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: The labs exercise every region through its real code path and bus events; the Mouth lab's line is the say leaf's.

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/body/body-design.md

### EARS
- docs/intent/dashboard/body/body-specs.md (117 specs, prefix `DASH-BODY`: 112 `[x]`, 2 `[ ]`, 3 `[D]`)

### Tests
`@spec DASH-BODY-` annotations are in:
- services/dashboard/test/ui/audio.test.tsx
- services/dashboard/test/ui/body-feed.test.tsx
- services/dashboard/test/ui/body-flow.test.tsx
- services/dashboard/test/ui/body-labs.test.tsx
- services/dashboard/test/ui/body-model.test.tsx
- services/dashboard/test/ui/body-motion.test.tsx
- services/dashboard/test/ui/body-packets.test.tsx
- services/dashboard/test/ui/body-page.test.tsx
- services/dashboard/test/ui/body-parts.test.tsx
- services/dashboard/test/ui/body-tiles.test.tsx
- services/dashboard/test/ui/feed.test.tsx
- services/dashboard/test/ui/inject-form.test.tsx
- services/dashboard/test/ui/mouth-say.test.tsx
- services/dashboard/test/ui/routes.test.tsx
- services/dashboard/test/ui/visual-defects.test.tsx

### Code
`@spec DASH-BODY-` annotations are in:
- services/dashboard/ui/src/app/routes.ts
- services/dashboard/ui/src/app/shortcuts.ts
- services/dashboard/ui/src/screens/body/Feed.tsx
- services/dashboard/ui/src/screens/body/Figure.tsx
- services/dashboard/ui/src/screens/body/PacketLayer.tsx
- services/dashboard/ui/src/screens/body/feedRows.ts
- services/dashboard/ui/src/screens/body/feedScope.ts
- services/dashboard/ui/src/screens/body/flow.ts
- services/dashboard/ui/src/screens/body/index.tsx
- services/dashboard/ui/src/screens/body/labs/Attention.tsx
- services/dashboard/ui/src/screens/body/labs/AvatarSection.tsx
- services/dashboard/ui/src/screens/body/labs/Brain.tsx
- services/dashboard/ui/src/screens/body/labs/Ears.tsx
- services/dashboard/ui/src/screens/body/labs/Eyes.tsx
- services/dashboard/ui/src/screens/body/labs/InjectForm.tsx
- services/dashboard/ui/src/screens/body/labs/LongTermMemory.tsx
- services/dashboard/ui/src/screens/body/labs/Mood.tsx
- services/dashboard/ui/src/screens/body/labs/Mouth.tsx
- services/dashboard/ui/src/screens/body/labs/Nerves.tsx
- services/dashboard/ui/src/screens/body/labs/Persona.tsx
- services/dashboard/ui/src/screens/body/labs/SayLine.tsx
- services/dashboard/ui/src/screens/body/labs/ShortTermMemory.tsx
- services/dashboard/ui/src/screens/body/labs/Spine.tsx
- services/dashboard/ui/src/screens/body/labs/Thinking.tsx
- services/dashboard/ui/src/screens/body/labs/WipeContext.tsx
- services/dashboard/ui/src/screens/body/labs/common.tsx
- services/dashboard/ui/src/screens/body/labs/index.tsx
- services/dashboard/ui/src/screens/body/labs/useInjectStatus.ts
- services/dashboard/ui/src/screens/body/model.ts
- services/dashboard/ui/src/screens/body/motion.ts
- services/dashboard/ui/src/screens/body/packets.ts
- services/dashboard/ui/src/screens/body/parts.ts
- services/dashboard/ui/src/screens/body/tiles.ts
- services/dashboard/ui/src/screens/body/wiring.ts
- services/dashboard/ui/src/state/audio.ts
- services/dashboard/ui/src/state/feed.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Body page (BODY) | DASH-BODY-001 to DASH-BODY-046 | 44 | 0 | 2 |
| Event flow (FLOW) | DASH-BODY-FLOW-001 to DASH-BODY-FLOW-021 | 21 | 0 | 0 |
| Labs (LAB) | DASH-BODY-LAB-001 to DASH-BODY-LAB-132 (42 IDs) | 40 | 2 | 0 |
| Lab controls | DASH-BODY-UI-009 to DASH-BODY-UI-080 (8 IDs) | 7 | 1 | 0 |

**Summary:** 117 specs: 112 implemented, 3 deferred, 2 gaps.
