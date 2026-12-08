# Arrow: dashboard/server

The dashboard server: process wiring, the one HTTP handler and its gate, the WebSocket feed and health, the audio proxy and sink route, test-input injection and the upload store, the docs route at `/cohost/`, and the build and serving of the UI bundle. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 91 specs: 91 implemented, 0 gaps, 0 deferred. Every text or JSON body is decoded as UTF-8 strictly, and one that is not valid UTF-8 is answered `400` with one issue, in normal and in recovery mode (DASH-SRV-HTTP-018; `bodyText` in `body.ts`). The dashboard takes `--host <address>`, `--advanced` and `--open` as its own arguments and reads no environment variable for them (DASH-SRV-CTRL-003, -007, -008, -012); the gate checks a bearer against the settings store's verifier and accepts an unlocked browser's session cookie (DASH-SRV-CTRL-004, -011). The entry makes one call to the shared bootstrap `runService` after the store check (DASH-SRV-HTTP-016). The stack snapshot sent on connect carries each optional service's `derived` decision (DASH-SRV-FEED-008). The HTTP routes page of the docs site names the flags (DASH-SRV-DOCS-016).

Orientation:

- Design: [server-design.md](../../intent/dashboard/server/server-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: The service and stack controllers, `HealthTracker` and the heartbeat contract are control-plane's (CTRL-*); uploads are read by eyes, ears and the Discord connector (SHARED-INJ-005); the settings editor's routes and the test side sheet are module-contract's (MOD-CFG-*, MOD-TEST-*); `POST /mouth/routing` feeds mouth (MOUTH-LIVE-*); the served docs are docs-site's build (DOCS-*), rebuilt when they changed by deployment's `mise run dashboard` (DEPLOY-HOST-001); docs-site's live health component reads `GET /services` (DOCS-LIVE-*).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/server/server-design.md

### EARS
- docs/intent/dashboard/server/server-specs.md (91 specs, prefix `DASH-SRV`: 91 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec DASH-SRV-` annotations are in:
- packages/control/test/derived-lists.test.ts
- services/dashboard/test/args.test.ts
- services/dashboard/test/body.test.ts
- services/dashboard/test/control.test.ts
- services/dashboard/test/dev-proxy.test.ts
- services/dashboard/test/docs.test.ts
- services/dashboard/test/feed.test.ts
- services/dashboard/test/host-docs.test.ts
- services/dashboard/test/host.test.ts
- services/dashboard/test/inject-connector.test.ts
- services/dashboard/test/inject-event.test.ts
- services/dashboard/test/inject.test.ts
- services/dashboard/test/models-applied.test.ts
- services/dashboard/test/models-upload.test.ts
- services/dashboard/test/options.test.ts
- services/dashboard/test/recovery-start.test.ts
- services/dashboard/test/recovery.test.ts
- services/dashboard/test/relay-routes.test.ts
- services/dashboard/test/relay-socket.test.ts
- services/dashboard/test/root-scripts.test.ts
- services/dashboard/test/routes.test.ts
- services/dashboard/test/routing.test.ts
- services/dashboard/test/say-body.test.ts
- services/dashboard/test/service.test.ts
- services/dashboard/test/settings.test.ts
- services/dashboard/test/stack-derived.test.ts
- services/dashboard/test/stack-rebuild.test.ts
- services/dashboard/test/stack.test.ts
- services/dashboard/test/static.test.ts
- services/dashboard/test/tools-feed.test.ts
- services/dashboard/test/tools.test.ts
- services/dashboard/test/ui/access-dialog.test.tsx
- services/dashboard/test/ui/api.test.tsx
- services/dashboard/test/ui/build.test.tsx
- services/dashboard/test/ui/services-test-sheet.test.tsx
- services/dashboard/test/ui/stylesheet.test.tsx
- services/dashboard/test/ui/theme.test.tsx
- services/dashboard/test/ui/tools-test-sheet.test.tsx
- services/dashboard/test/unit-contract.test.ts
- services/dashboard/test/unlock.test.ts
- services/dashboard/test/uploads.test.ts
- services/dashboard/test/viewers.test.ts

### Code
`@spec DASH-SRV-` annotations are in:
- services/dashboard/src/access.ts
- services/dashboard/src/args.ts
- services/dashboard/src/avatar-relay.ts
- services/dashboard/src/body.ts
- services/dashboard/src/control.ts
- services/dashboard/src/docs.ts
- services/dashboard/src/feed.ts
- services/dashboard/src/health.ts
- services/dashboard/src/host.ts
- services/dashboard/src/index.ts
- services/dashboard/src/inject.ts
- services/dashboard/src/model-routes.ts
- services/dashboard/src/recovery.ts
- services/dashboard/src/routes.ts
- services/dashboard/src/routing.ts
- services/dashboard/src/service.ts
- services/dashboard/src/settings.ts
- services/dashboard/src/stack.ts
- services/dashboard/src/static.ts
- services/dashboard/src/uploads.ts
- services/dashboard/ui/dev-proxy.ts
- services/dashboard/ui/src/screens/services/TestSheet.tsx
- services/dashboard/ui/src/state/name.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| HTTP routes | DASH-SRV-HTTP-001 to DASH-SRV-HTTP-018 | 18 | 0 | 0 |
| Audio proxy and sink | DASH-SRV-SINK-001 to DASH-SRV-SINK-004 | 4 | 0 | 0 |
| WebSocket feed | DASH-SRV-FEED-001 to DASH-SRV-FEED-010 | 10 | 0 | 0 |
| Control gating | DASH-SRV-CTRL-001 to DASH-SRV-CTRL-012 (11 IDs) | 11 | 0 | 0 |
| Service lifecycle | DASH-SRV-SVC-001 to DASH-SRV-SVC-004 | 4 | 0 | 0 |
| Mouth routing | DASH-SRV-ROUTE-001 to DASH-SRV-ROUTE-003 | 3 | 0 | 0 |
| Test-input injection | DASH-SRV-INJ-001 to DASH-SRV-INJ-012 | 12 | 0 | 0 |
| Upload store (Redis) | DASH-SRV-UPL-001 to DASH-SRV-UPL-003 | 3 | 0 | 0 |
| Docs site | DASH-SRV-DOCS-001 to DASH-SRV-DOCS-016 | 16 | 0 | 0 |
| Build and serving | DASH-SRV-BUILD-001 to DASH-SRV-BUILD-008 | 8 | 0 | 0 |
| Health | DASH-SRV-HEALTH-001 | 1 | 0 | 0 |

**Summary:** 91 specs: 91 implemented, 0 deferred, 0 gaps.

## Coverage notes

Implemented without a test `@spec` annotation: DASH-SRV-SINK-004 (its behaviour is `urls.voice()`, tested in `packages/config/test/config.test.ts`) and DASH-SRV-DOCS-013 to 016 (docs-page content, checked by the docs build). DASH-SRV-CTRL-006 is retired and not defined; no number is reused.
