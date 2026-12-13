# Arrow: dashboard/body

The Body page: the dashboard's home, the figure, the event flow, the feed scoping and a lab per part. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 125 specs: 122 implemented, 2 gaps, 1 deferred. The Spine lab's Latency section reads `GET /latency` when the lab opens and on Refresh and lays the report's lines out as two tables (`labs/Latency.tsx` over the line reader `latencyReport.ts`, DASH-BODY-LAB-053 to -056). The Persona lab's Reflection section and the Long-term memory lab's Re-embed section offer the stack's two maintenance actions through the stack card's `MaintenanceAction` (DASH-BODY-LAB-111, -133). The Body page (`services/dashboard/ui/src/screens/body/`) is built: the part map `parts.ts`, the event flow `flow.ts` and `packets.ts`, the feed's scoping `feedScope.ts`, the status strip's `tiles.ts`, the Wiring lists `wiring.ts`, the figure `Figure.tsx` and one module per lab under `labs/`. The Mouth lab's Pick a voice sends a line's own voice and speed (DASH-BODY-LAB-011 to -014), and its Preview in this tab plays a line in this tab only (DASH-BODY-LAB-018); a preview is badged in the feed and left out of Mouth's count and speaking state (DASH-BODY-047, DASH-BODY-FLOW-022). The Attention lab shows what attention did with its test input (DASH-BODY-LAB-092), and the Services test sheet links each bus event type to the Spine lab's raw event form (DASH-BODY-UI-078). Deferred: the per-line pitch (DASH-BODY-LAB-016), which waits on voice. Gaps: the figure's Holo Classic look (DASH-BODY-011) and its parallax (DASH-BODY-044), checked by eye.

Orientation:

- Design: [body-design.md](../../intent/dashboard/body/body-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: The labs exercise every region through its real code path and bus events; the Mouth lab's line is the say leaf's. The Attention lab follows a test input by the bus id of its event: salience names it on the focus (SAL-FOCUS-009) and chat on its `inject.result` (CHAT-INJ-015), on the event-bus fields BUS-EVT-065 and BUS-EVT-066. The Spine lab's raw event form is the dashboard's one bus-event form; the Services test sheet links to it (DASH-BODY-UI-078, module-contract MOD-TEST-001).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/body/body-design.md

### EARS
- docs/intent/dashboard/body/body-specs.md (125 specs, prefix `DASH-BODY`: 118 `[x]`, 6 `[ ]`, 1 `[D]`)

### Tests
`@spec DASH-BODY-` annotations are in:
- services/dashboard/test/ui/audio.test.tsx
- services/dashboard/test/ui/body-feed.test.tsx
- services/dashboard/test/ui/body-flow.test.tsx
- services/dashboard/test/ui/body-labs.test.tsx
- services/dashboard/test/ui/body-latency.test.tsx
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
- services/dashboard/ui/src/screens/body/latencyReport.ts
- services/dashboard/ui/src/screens/body/labs/Attention.tsx
- services/dashboard/ui/src/screens/body/labs/AvatarSection.tsx
- services/dashboard/ui/src/screens/body/labs/Brain.tsx
- services/dashboard/ui/src/screens/body/labs/Ears.tsx
- services/dashboard/ui/src/screens/body/labs/Eyes.tsx
- services/dashboard/ui/src/screens/body/labs/InjectForm.tsx
- services/dashboard/ui/src/screens/body/labs/Latency.tsx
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
- services/dashboard/ui/src/screens/services/MaintenanceAction.tsx

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Body page (BODY) | DASH-BODY-001 to DASH-BODY-047 | 45 | 0 | 2 |
| Event flow (FLOW) | DASH-BODY-FLOW-001 to DASH-BODY-FLOW-022 | 22 | 0 | 0 |
| Labs (LAB) | DASH-BODY-LAB-001 to DASH-BODY-LAB-133 (48 IDs) | 47 | 1 | 0 |
| Lab controls | DASH-BODY-UI-009 to DASH-BODY-UI-080 (8 IDs) | 8 | 0 | 0 |

**Summary:** 125 specs: 118 implemented, 1 deferred, 6 gaps.
