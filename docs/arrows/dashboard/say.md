# Arrow: dashboard/say

The say path and the playback of lines on the dashboard's pages, the sink view included. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 50 specs: 33 implemented, 0 gaps, 17 deferred. Built: the `say` command of `POST /control` with its body checks (`sayRefusal` in `services/dashboard/src/routes.ts`), the audio queue, autoplay handling and stop on the page, and the streamed-line page specs (DASH-SAY-UI-038 to -054). Deferred: the say timeline, Preview and the per-line voice and speed (DASH-SAY-010 to -023 among them, and DASH-SAY-SINK-008), which wait on event-bus and cortex.

Orientation:

- Design: [say-design.md](../../intent/dashboard/say/say-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: Cortex speaks a `say` as a `brain.say`; voice synthesizes and arbitrates sinks (VOICE-*); event-bus defines streamed lines and the `preview` flag (BUS-*); mouth's outputs are the other sinks.

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/say/say-design.md

### EARS
- docs/intent/dashboard/say/say-specs.md (50 specs, prefix `DASH-SAY`: 33 `[x]`, 0 `[ ]`, 17 `[D]`)

### Tests
`@spec DASH-SAY-` annotations are in:
- services/dashboard/test/routes.test.ts
- services/dashboard/test/say-body.test.ts
- services/dashboard/test/ui/audio.test.tsx
- services/dashboard/test/ui/body-labs.test.tsx
- services/dashboard/test/ui/feed-card.test.tsx
- services/dashboard/test/ui/feed.test.tsx
- services/dashboard/test/ui/mouth-avatar.test.tsx
- services/dashboard/test/ui/mouth-say.test.tsx
- services/dashboard/test/ui/shell.test.tsx
- services/dashboard/test/ui/sink.test.tsx
- services/dashboard/test/ui/tools-feed-rows.test.tsx

### Code
`@spec DASH-SAY-` annotations are in:
- services/dashboard/src/routes.ts
- services/dashboard/ui/src/app/App.tsx
- services/dashboard/ui/src/app/SinkView.tsx
- services/dashboard/ui/src/screens/body/Feed.tsx
- services/dashboard/ui/src/screens/body/labs/AvatarSection.tsx
- services/dashboard/ui/src/screens/body/labs/avatar.ts
- services/dashboard/ui/src/state/audio.ts
- services/dashboard/ui/src/state/feed.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Say path (SAY) | DASH-SAY-001 to DASH-SAY-023 | 7 | 16 | 0 |
| Audio playback on the page | DASH-SAY-UI-011 to DASH-SAY-UI-079 (6 IDs) | 6 | 0 | 0 |
| Streamed lines on the page (SINK, UI) | DASH-SAY-SINK-005 to DASH-SAY-SINK-008, DASH-SAY-UI-038 to DASH-SAY-UI-054 | 20 | 1 | 0 |

**Summary:** 50 specs: 33 implemented, 17 deferred, 0 gaps.
