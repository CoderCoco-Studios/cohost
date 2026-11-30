# Arrow: dashboard/say

The say path and the playback of lines on the dashboard's pages, the sink view included. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 52 specs: 52 implemented, 0 gaps, 0 deferred. Built: the `say` command of `POST /control` with its line id, a line's own voice and speed (DASH-SAY-008) and body checks (`sayRefusal` in `services/dashboard/src/routes.ts`), the Mouth lab's correlated say timeline (`state/say.ts`, `screens/body/labs/SayTimeline.tsx`; DASH-SAY-010 to -019), the audio queue, autoplay handling and stop on the page, the streamed-line page specs (DASH-SAY-UI-038 to -054), and Preview: a `say` marked `preview` routed to the dashboard alone (DASH-SAY-007, -024), played only by the tab that minted it, which unlocks audio within the press and reports the flag or a refusal (DASH-SAY-021, -022, -025, DASH-SAY-SINK-008). DASH-SAY-023 is retired.

Orientation:

- Design: [say-design.md](../../intent/dashboard/say/say-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: Cortex speaks a `say` as a `brain.say` under the `control`'s line id, with its own voice and speed (CTX-THINK-CTRL-008, CTX-THINK-CTRL-009, BUS-EVT-062, BUS-EVT-063); voice synthesizes the line with them and arbitrates sinks (VOICE-SYN-010, VOICE-*); event-bus defines streamed lines and the `preview` flag (BUS-*, BUS-EVT-064); mouth's outputs are the other sinks. A preview is invisible to the stream because each consumer of speech ignores it: cortex/think (CTX-THINK-CTRL-010, -011, CTX-THINK-EVT-013), cortex/line (CTX-LINE-STREAM-038), cortex/early-reply (CTX-PROV-039), voice (VOICE-UTT-005, VOICE-SINK-014), mouth (MOUTH-ROUTE-009), salience (SAL-BUSY-009), avatar (AVATAR-BUS-010), affect (AFF-IN-021), working-memory (WM-PUSH-026), memory/episodes (MEM-EPI-WRITE-020) and ears (EARS-ECHO-010).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/say/say-design.md

### EARS
- docs/intent/dashboard/say/say-specs.md (52 specs, prefix `DASH-SAY`: 52 `[x]`, 0 `[ ]`, 0 `[D]`)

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
- services/dashboard/test/ui/say-timeline.test.tsx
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
- services/dashboard/ui/src/screens/body/labs/SayLine.tsx
- services/dashboard/ui/src/screens/body/labs/SayTimeline.tsx
- services/dashboard/ui/src/screens/body/labs/avatar.ts
- services/dashboard/ui/src/state/audio.ts
- services/dashboard/ui/src/state/feed.ts
- services/dashboard/ui/src/state/say.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Say path (SAY) | DASH-SAY-001 to DASH-SAY-025 | 25 | 0 | 0 |
| Audio playback on the page | DASH-SAY-UI-011 to DASH-SAY-UI-079 (6 IDs) | 6 | 0 | 0 |
| Streamed lines on the page (SINK, UI) | DASH-SAY-SINK-005 to DASH-SAY-SINK-008, DASH-SAY-UI-038 to DASH-SAY-UI-054 | 21 | 0 | 0 |

**Summary:** 52 specs: 52 implemented, 0 deferred, 0 gaps.
