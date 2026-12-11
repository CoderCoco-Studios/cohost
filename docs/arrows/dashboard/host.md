# Arrow: dashboard/host

The dashboard as a host program: starting it outside Compose, its listeners and their Origin and Host rules, the stack routes and launch progress record, the stack card, service rows and launch progress dialog, the egress note, and config recovery mode. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 103 specs: 103 implemented, 0 gaps, 0 deferred. Config recovery mode's 503 for every other request leaves a request whose path begins `/app/` to the embedding caller's handler (DASH-HOST-RCV-010; dashboard-server DSRV-EMB-013). While bound to loopback, the full surface judges the `Host` header's own text by the control plane's `isLoopback`, so a spelling a URL parser would rewrite to a loopback address is refused like a foreign name (DASH-HOST-004, `hostAllowed` in `crates/cohost-dashboard/src/listeners.rs`; control-plane CTRL-CONFIG-002). The launch progress record keeps a headless terminal fed by the control plane's `BuildTerminal` (DASH-HOST-STACK-019) and a 2 MiB plain-text log (DASH-HOST-STACK-020) served at `GET /stack/log` (DASH-HOST-STACK-021, -022); `/ws` carries it as `stack-log` snapshots and 100 ms deltas (DASH-HOST-FEED-013 to -018). Launch, rebuild and restart-all progress shows in a launch progress dialog over every operator screen, not dismissible while the action runs (DASH-HOST-UI-055 to -057, DASH-HOST-UI-060 to -064), with an xterm.js Build log offering Copy, Download .log and Text view (DASH-HOST-UI-057, DASH-HOST-UI-072 to -077). The containers without a heartbeat are Infrastructure rows of the Services table, the one-shot `models` read as completed (DASH-HOST-UI-058, DASH-HOST-UI-065, -066); services the settings turn off show as Off rows (DASH-HOST-UI-071). `GET /egress` answers the engine and chat-model destinations of the saved config (DASH-HOST-EGR-001 to -004) and the Services screen marks the rows that leave the LAN (DASH-HOST-UI-037). Config recovery mode covers the four causes `checkStore()` reports (DASH-HOST-RCV-001 to -029).

Orientation:

- Design: [host-design.md](../../intent/dashboard/host/host-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: Stack and lifecycle actions are control-plane's (CTRL-STACK-*, CTRL-LOCK-*); the store check, backups, restore, import and the recovery key are settings-store's (STORE-RCV-*, STORE-DB-*, STORE-KEY-*); the start task is the desktop app's (DESK-BLD-*) and its flags are deployment's (DEPLOY-TOOL-025); the egress destinations are config's (CFG-EGR-*); the consolidate offer runs memory's one-shot (MEM-NOTES-CONSOL-012).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/host/host-design.md

### EARS
- docs/intent/dashboard/host/host-specs.md (103 specs, prefix `DASH-HOST`: 102 `[x]`, 1 `[ ]`, 0 `[D]`)

### Tests
`@spec DASH-HOST-` annotations are in:
- services/dashboard/test/ui/build-log.test.tsx
- services/dashboard/test/ui/egress-note.test.tsx
- services/dashboard/test/ui/launch-modal.test.tsx
- services/dashboard/test/ui/mouth-say.test.tsx
- services/dashboard/test/ui/recovery-key-banner.test.tsx
- services/dashboard/test/ui/recovery.test.tsx
- services/dashboard/test/ui/services-infra.test.tsx
- services/dashboard/test/ui/services-off.test.tsx
- services/dashboard/test/ui/services-stack.test.tsx
- services/dashboard/test/ui/services-table.test.tsx
- services/dashboard/test/ui/services.test.tsx
- services/dashboard/test/ui/shell.test.tsx
- services/dashboard/test/ui/sink.test.tsx
- services/dashboard/test/ui/visual-defects.test.tsx

### Code
`@spec DASH-HOST-` annotations are in:
- crates/cohost-dashboard/src/build_log.rs
- crates/cohost-dashboard/src/reads.rs
- crates/cohost-dashboard/src/feed/mod.rs
- crates/cohost-dashboard/src/listeners.rs
- crates/cohost-dashboard/src/main.rs
- crates/cohost-dashboard/src/recovery.rs
- crates/cohost-dashboard/src/routes.rs
- crates/cohost-dashboard/src/start.rs
- crates/cohost-dashboard/src/stack.rs
- services/dashboard/ui/src/app/App.tsx
- services/dashboard/ui/src/app/Header.tsx
- services/dashboard/ui/src/app/LaunchDialog.tsx
- services/dashboard/ui/src/app/RecoveryKeyBanner.tsx
- services/dashboard/ui/src/app/RecoveryScreen.tsx
- services/dashboard/ui/src/app/shortcuts.ts
- services/dashboard/ui/src/screens/body/labs/LongTermMemory.tsx
- services/dashboard/ui/src/screens/services/InfraRow.tsx
- services/dashboard/ui/src/screens/services/ServiceRow.tsx
- services/dashboard/ui/src/screens/services/StackCard.tsx
- services/dashboard/ui/src/screens/services/index.tsx
- services/dashboard/ui/src/screens/services/model.ts
- services/dashboard/ui/src/state/build-log.ts
- services/dashboard/ui/src/state/derive.ts
- services/dashboard/ui/src/state/egress.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Host process and listeners | DASH-HOST-001 to DASH-HOST-010 | 10 | 0 | 0 |
| Stack control | DASH-HOST-STACK-001 to DASH-HOST-STACK-024 | 24 | 0 | 0 |
| Launch progress on the feed | DASH-HOST-FEED-013 to DASH-HOST-FEED-018 | 6 | 0 | 0 |
| Stack card, service rows and the launch progress dialog | DASH-HOST-UI-017 to DASH-HOST-UI-077 (29 IDs) | 29 | 0 | 0 |
| Egress marks (EGR) | DASH-HOST-EGR-001 to DASH-HOST-EGR-004 | 4 | 0 | 0 |
| Config recovery mode (RCV) | DASH-HOST-RCV-001 to DASH-HOST-RCV-029 | 29 | 0 | 0 |

**Summary:** 103 specs: 103 implemented, 0 deferred, 0 gaps.

## Coverage notes

DASH-HOST-007 is retired; no number is reused.
