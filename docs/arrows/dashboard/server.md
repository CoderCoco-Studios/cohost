# Arrow: dashboard/server

The dashboard server: process wiring, the one HTTP handler and its gate, the WebSocket feed and health, the audio proxy and sink route, test-input injection and the upload store, the docs route at `/cohost/`, and the build and serving of the UI bundle. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 97 specs: 97 implemented, 0 gaps, 0 deferred. `GET /` carries the page's content security policy, the one the app's window runs under (DASH-SRV-HTTP-025, `files.rs`). The latency report route `GET /latency` (DASH-SRV-HTTP-022 to -024, `reads.rs`) serves the control crate's report (CTRL-LAT-*) to the Spine lab's latency view and the baseline harness. The one gate function classifies a request as nothing, a session, a bearer or the owner session and decides the three tiers from it in setup mode, in config recovery mode and in normal mode (`access.rs`): the gate holds the Store screen's writes and its listener-key read, `POST /access/token` answers a bearer or the owner session and never a session cookie alone, and `GET /store/recovery-key` and `POST /store/rotate-key` answer the owner session alone (`store_routes.rs`; DASH-SRV-CTRL-004, -011). A start over a store that holds no token enters setup mode, one over a damaged store enters recovery mode, and `CONTROL_TOKEN` in the environment is refused before either binds (DASH-SRV-CTRL-002). Every text or JSON body is decoded as UTF-8 strictly, and one that is not valid UTF-8 is answered `400` with one issue, in normal and in recovery mode (DASH-SRV-HTTP-018; `bodyText` in `body.ts`). The dashboard takes `--host <address>` and `--advanced` as its own arguments and reads no environment variable for them (DASH-SRV-CTRL-003, -007, -008, -012); the gate checks a bearer against the settings store's verifier and accepts an unlocked browser's session cookie (DASH-SRV-CTRL-004, -011). The entry makes one call to the shared bootstrap `runService` after the store check (DASH-SRV-HTTP-016). The stack snapshot sent on connect carries each optional service's `derived` decision (DASH-SRV-FEED-008). The HTTP routes page of the docs site names the flags, the owner session, the setup, access, store, helper and latency routes and the tier of each (DASH-SRV-DOCS-016).

Orientation:

- Design: [server-design.md](../../intent/dashboard/server/server-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: The service and stack controllers, `HealthTracker` and the heartbeat contract are control-plane's (CTRL-*); uploads are read by eyes, ears and the Discord connector (SHARED-INJ-005); the settings editor's routes and the test side sheet are module-contract's (MOD-CFG-*, MOD-TEST-*); `POST /mouth/routing` feeds mouth (MOUTH-LIVE-*); the served docs are docs-site's build (DOCS-*), rebuilt when they changed by `mise run app` (DESK-BLD-010); docs-site's live health component reads `GET /services` (DOCS-LIVE-*).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/server/server-design.md

### EARS
- docs/intent/dashboard/server/server-specs.md (97 specs, prefix `DASH-SRV`: 97 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec DASH-SRV-` annotations are in:
- packages/control/test/derived-lists.test.ts
- services/dashboard/test/dev-proxy.test.ts
- services/dashboard/test/root-scripts.test.ts
- services/dashboard/test/ui/access-dialog.test.tsx
- services/dashboard/test/ui/api.test.tsx
- services/dashboard/test/ui/build.test.tsx
- services/dashboard/test/ui/services-test-sheet.test.tsx
- services/dashboard/test/ui/stylesheet.test.tsx
- services/dashboard/test/ui/theme.test.tsx
- services/dashboard/test/ui/tools-test-sheet.test.tsx

### Code
`@spec DASH-SRV-` annotations are in:
- crates/cohost-dashboard/src/access.rs
- crates/cohost-dashboard/src/args.rs
- crates/cohost-dashboard/src/relay.rs
- crates/cohost-dashboard/src/body.rs
- crates/cohost-dashboard/src/start.rs
- crates/cohost-dashboard/src/files.rs
- crates/cohost-dashboard/src/feed/mod.rs
- crates/cohost-dashboard/src/heartbeat.rs
- crates/cohost-dashboard/src/listeners.rs
- crates/cohost-dashboard/src/main.rs
- crates/cohost-dashboard/src/inject.rs
- crates/cohost-dashboard/src/model_routes.rs
- crates/cohost-dashboard/src/recovery.rs
- crates/cohost-dashboard/src/routes.rs
- crates/cohost-dashboard/src/writes.rs
- crates/cohost-dashboard/src/start.rs
- crates/cohost-dashboard/src/config.rs
- crates/cohost-dashboard/src/stack.rs
- crates/cohost-dashboard/src/files.rs
- crates/cohost-dashboard/src/uploads.rs
- services/dashboard/ui/dev-proxy.ts
- services/dashboard/ui/src/screens/services/TestSheet.tsx
- services/dashboard/ui/src/state/name.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| HTTP routes | DASH-SRV-HTTP-001 to DASH-SRV-HTTP-024 | 24 | 0 | 0 |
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

**Summary:** 97 specs: 97 implemented, 0 deferred, 0 gaps.

## Coverage notes

Implemented without a test `@spec` annotation: DASH-SRV-SINK-004 (its behaviour is `urls.voice()`, tested in `packages/config/test/config.test.ts`) and DASH-SRV-DOCS-013 to 016 (docs-page content, checked by the docs build). DASH-SRV-CTRL-006 is retired and not defined; no number is reused.
