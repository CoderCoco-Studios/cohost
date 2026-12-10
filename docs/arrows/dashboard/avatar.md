# Arrow: dashboard/avatar

The avatar renderer: the applied view, the relay, the renderer page, the model files, the renderer settings with a live preview, its health and its build. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 125 specs: 114 implemented, 11 gaps, 0 deferred. The model store, its routes and the applied view (DASH-AV-MDL-001 to -038, the applied lines DASH-AV-AVR-023, -024, -026 to -029) are implemented in `services/dashboard/src/models.ts`, `model-routes.ts` and `applied.ts`. The relay (`services/dashboard/src/avatar-relay.ts`: DASH-AV-AVR-001 to -021 and -030 to -035) is implemented and tested by `services/dashboard/test/relay-*.test.ts`. The renderer page (DASH-AV-AVP-003 to -040) is built in `services/dashboard/ui/src/avatar/`; the settings and Mouth-lab status (DASH-AV-AVS-001 to -011) are implemented. Gaps: the renderer page specs that need a browser or GPU (DASH-AV-AVP-006 to -008, -016 to -019, -025, -031, -034, -037), the owner's manual checks.

Orientation:

- Design: [avatar-design.md](../../intent/dashboard/avatar/avatar-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: The avatar segment's `browser` driver writes the frames (AVATAR-BRW-*) to the event bus's avatar-frame stream (BUS-AVF-*); the renderer's settings are config's `renderer` section (CFG-SCH-*); the third-party notices rule is deployment's (DEPLOY-LIC-*).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/avatar/avatar-design.md

### EARS
- docs/intent/dashboard/avatar/avatar-specs.md (125 specs, prefix `DASH-AV`: 114 `[x]`, 11 `[ ]`, 0 `[D]`)

### Tests
`@spec DASH-AV-` annotations are in:
- packages/control/test/config.test.ts
- services/dashboard/test/applied-view.test.ts
- services/dashboard/test/models-applied.test.ts
- services/dashboard/test/models-transport.test.ts
- services/dashboard/test/models-upload.test.ts
- crates/cohost-dashboard/tests/models.rs (the Rust model store, cited by DASH-AV-MDL-012, -014, -018, -026, -031)
- crates/cohost-dashboard/tests/model_routes.rs and services/dashboard/test/conformance/models.test.ts (the Rust model read and delete routes and the avatar page, cited by DASH-AV-MDL-004 to -010, -033 to -036 and DASH-AV-AVP-001)
- crates/cohost-dashboard/tests/relay.rs, relay_socket.rs and services/dashboard/test/conformance/relay.test.ts (the Rust avatar relay and GET /avatar/renderer, cited by DASH-AV-AVR-001 to -003, -005 to -007, -016, -018, -019, -021, -024, -030, -033)
- crates/cohost-dashboard/tests/applied.rs, config.rs and handle.rs (the Rust applied view and host, cited by DASH-AV-AVR-023, DASH-AV-AVR-024, DASH-AV-MDL-037)
- services/dashboard/test/models.test.ts
- services/dashboard/test/relay-hardening.test.ts
- services/dashboard/test/relay-messages.test.ts
- services/dashboard/test/relay-routes.test.ts
- services/dashboard/test/relay-socket.test.ts
- services/dashboard/test/relay-status.test.ts
- services/dashboard/test/ui/avatar-loader.test.tsx
- services/dashboard/test/ui/avatar-motion.test.tsx
- services/dashboard/test/ui/avatar-pose.test.tsx
- services/dashboard/test/ui/avatar-relay.test.tsx
- services/dashboard/test/ui/avatar-session.test.tsx
- services/dashboard/test/ui/body-labs.test.tsx
- services/dashboard/test/ui/build.test.tsx
- services/dashboard/test/ui/mouth-avatar.test.tsx
- services/dashboard/test/ui/notices.test.tsx
- services/dashboard/test/ui/settings-avatar.test.tsx

### Code
`@spec DASH-AV-` annotations are in:
- packages/control/src/config.ts
- services/dashboard/src/applied.ts
- services/dashboard/src/avatar-relay.ts
- services/dashboard/src/feed.ts
- services/dashboard/src/host.ts
- services/dashboard/src/model-routes.ts
- services/dashboard/src/models.ts
- services/dashboard/src/routes.ts
- services/dashboard/src/service.ts
- services/dashboard/src/settings.ts
- services/dashboard/src/static.ts
- services/dashboard/ui/notices.ts
- services/dashboard/ui/src/app/notices.ts
- services/dashboard/ui/src/avatar/context-loss.ts
- services/dashboard/ui/src/avatar/ease.ts
- services/dashboard/ui/src/avatar/etag.ts
- services/dashboard/ui/src/avatar/frame.ts
- services/dashboard/ui/src/avatar/framing.ts
- services/dashboard/ui/src/avatar/loader-url.ts
- services/dashboard/ui/src/avatar/model-loader.ts
- services/dashboard/ui/src/avatar/pose.ts
- services/dashboard/ui/src/avatar/preview.ts
- services/dashboard/ui/src/avatar/reconnect.ts
- services/dashboard/ui/src/avatar/relay.ts
- services/dashboard/ui/src/avatar/scene.ts
- services/dashboard/ui/src/avatar/session.ts
- services/dashboard/ui/src/avatar/status-dom.ts
- services/dashboard/ui/src/screens/body/labs/AvatarSection.tsx
- services/dashboard/ui/src/screens/settings/AvatarModels.tsx
- services/dashboard/ui/src/screens/settings/AvatarPreview.tsx
- services/dashboard/ui/src/screens/settings/AvatarRenderer.tsx
- services/dashboard/ui/src/screens/settings/RendererStatus.tsx

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Avatar renderer: applied view and relay (AVR) | DASH-AV-AVR-001 to DASH-AV-AVR-035 (33 IDs) | 33 | 0 | 0 |
| Avatar renderer: model files (MDL) | DASH-AV-MDL-001 to DASH-AV-MDL-038 | 38 | 0 | 0 |
| Avatar renderer: the page (AVP) | DASH-AV-AVP-001 to DASH-AV-AVP-040 | 29 | 0 | 11 |
| Avatar renderer: settings and visibility (AVS) | DASH-AV-AVS-001 to DASH-AV-AVS-011 | 11 | 0 | 0 |
| Avatar renderer: the build (BUILD) | DASH-AV-BUILD-009 to DASH-AV-BUILD-011 | 3 | 0 | 0 |

**Summary:** 125 specs: 114 implemented, 0 deferred, 11 gaps.

## Coverage notes

DASH-AV-AVR-014 is met with a bound: the bus gives no callback for a failed frame read, so the relay cannot observe the failure; it sends no frame, and the state reads `live` for at most 1 s after the last frame and `waiting` or `off` from then on. Implemented without a test `@spec` annotation: the plain-text half of DASH-AV-AVR-017 (the screens show `detail` through `textContent`; the cut at 200 characters is annotated and tested).
