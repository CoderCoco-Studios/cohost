# Arrow: dashboard/host

The dashboard as a host program: starting it outside Compose, its listeners and their Origin and Host rules, the stack routes and launch progress record, the stack card, service rows and launch progress dialog, the host helpers, the egress note, and config recovery mode. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 138 specs: 138 implemented, 0 gaps, 0 deferred. The stack snapshot names the app's version and, only while the stack runs another, the versions its containers carry, and each container's version (DASH-HOST-STACK-029); the stack card shows a notice of a stack of another version with a Launch that asks first (DASH-HOST-UI-084). An installed app's Launch pulls under phase `pulling`, whose events become `pulling` rows and terminal lines (DASH-HOST-STACK-030) and which the card and the launch progress dialog show as `Pulling images` (DASH-HOST-UI-085). The desktop audio helper is built as a host helper the app starts and stops ([decision](../../decisions/one-operator-surface.md)): `GET /helpers` and `POST /helpers/desktop-audio/(start|stop)`, the `helpers` feed message, the start at launch when `desktop_audio.autostart` is set, and the stop at shutdown (DASH-HOST-HELPER-001 to -011; `crates/cohost-dashboard/src/helpers.rs`), with its row under the Services table's Host helpers group (DASH-HOST-UI-081 to -083; `HelperRow.tsx`). The entry carries the stored device as `storedDevice` beside the running process's `device`, so the row says what the next start captures while the helper runs (DASH-HOST-HELPER-002, DASH-HOST-UI-083), and the `helpers` message goes only to sockets of the full surface on a loopback address, never to the LAN listener's or to a redacted one (DASH-HOST-HELPER-009; `feed/mod.rs`). The Re-embed and Reflect stack actions are built: `POST /stack/reembed` and `POST /stack/reflect`, refused while the `memory` container runs, the personality outbox applied after a reflect that exited 0 and named in `last.personality` (DASH-HOST-STACK-025 to -028), and their buttons in the stack card's Memory maintenance group, `MaintenanceAction.tsx` (DASH-HOST-UI-078 to -080). The recovery-key banner offers the owner's page "Show the recovery key", which opens the key on the Store screen, any other page the sentence that names the app's window, and either page the "I have saved it" confirmation (DASH-HOST-RCV-029; `RecoveryKeyBanner.tsx`). Setup mode is built: a store that can be used and holds no control token starts it on one listener, its handler serves the setup routes to the owner session alone, and its screen sets the token, shows the recovery key and finishes into normal operation, a page that is not the owner's being told only where setup is finished (DASH-HOST-SETUP-001 to -010; `setup.rs`, `start.rs`, `SetupScreen.tsx`). In recovery mode the owner session stands in for host commands: where the token verifier cannot be read only an owner request passes and every other write is a 409 naming the app's window, the recovery key is accepted from a local peer alone, and a discard of the credentials prints its new key nowhere (DASH-HOST-RCV-013, -026 to -028). Config recovery mode's 503 for every other request leaves a request whose path begins `/app/` to the embedding caller's handler (DASH-HOST-RCV-010; dashboard-server DSRV-EMB-013). While bound to loopback, the full surface judges the `Host` header's own text by the control plane's `isLoopback`, so a spelling a URL parser would rewrite to a loopback address is refused like a foreign name (DASH-HOST-004, `hostAllowed` in `crates/cohost-dashboard/src/listeners.rs`; control-plane CTRL-CONFIG-002). The launch progress record keeps a headless terminal fed by the control plane's `BuildTerminal` (DASH-HOST-STACK-019) and a 2 MiB plain-text log (DASH-HOST-STACK-020) served at `GET /stack/log` (DASH-HOST-STACK-021, -022); `/ws` carries it as `stack-log` snapshots and 100 ms deltas (DASH-HOST-FEED-013 to -018). Launch, rebuild and restart-all progress shows in a launch progress dialog over every operator screen, not dismissible while the action runs (DASH-HOST-UI-055 to -057, DASH-HOST-UI-060 to -064), with an xterm.js Build log offering Copy, Download .log and Text view (DASH-HOST-UI-057, DASH-HOST-UI-072 to -077). The containers without a heartbeat are Infrastructure rows of the Services table, the one-shot `models` read as completed (DASH-HOST-UI-058, DASH-HOST-UI-065, -066); services the settings turn off show as Off rows (DASH-HOST-UI-071). `GET /egress` answers the engine and chat-model destinations of the saved config (DASH-HOST-EGR-001 to -004) and the Services screen marks the rows that leave the LAN (DASH-HOST-UI-037). Config recovery mode covers the four causes `checkStore()` reports (DASH-HOST-RCV-001 to -029).

Orientation:

- Design: [host-design.md](../../intent/dashboard/host/host-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: Stack and lifecycle actions are control-plane's (CTRL-STACK-*, CTRL-LOCK-*); the store check, backups, restore, import and the recovery key are settings-store's (STORE-RCV-*, STORE-DB-*, STORE-KEY-*); the start task is the desktop app's (DESK-BLD-*) and its flags are deployment's (DEPLOY-TOOL-025); the egress destinations are config's (CFG-EGR-*); the consolidate offer runs memory's one-shot (MEM-NOTES-CONSOL-012), and Re-embed and Reflect run memory's `reembed` and `reflect` one-shots through the control plane; the reflection's outbox is settings-store's (STORE-OUT-001, STORE-OUT-002); the desktop audio helper is ears' and its registration connections' (EARS-SRC-014 to EARS-SRC-022, CONN-DESK-001, CONN-DESK-004), and its settings (`desktop_audio.autostart`, `desktop_audio.device`) are config's.

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/host/host-design.md

### EARS
- docs/intent/dashboard/host/host-specs.md (138 specs, prefix `DASH-HOST`: 138 `[x]`, 0 `[ ]`, 0 `[D]`)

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
- services/dashboard/test/ui/setup.test.tsx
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
- crates/cohost-dashboard/src/setup.rs
- crates/cohost-dashboard/src/start.rs
- crates/cohost-dashboard/src/stack.rs
- services/dashboard/ui/src/app/App.tsx
- services/dashboard/ui/src/app/Header.tsx
- services/dashboard/ui/src/app/LaunchDialog.tsx
- services/dashboard/ui/src/app/RecoveryKeyBanner.tsx
- services/dashboard/ui/src/app/RecoveryScreen.tsx
- services/dashboard/ui/src/app/SetupScreen.tsx
- services/dashboard/ui/src/app/dashboardWait.tsx
- services/dashboard/ui/src/app/firstMode.ts
- services/dashboard/ui/src/app/shortcuts.ts
- services/dashboard/ui/src/screens/body/labs/LongTermMemory.tsx
- services/dashboard/ui/src/screens/services/InfraRow.tsx
- services/dashboard/ui/src/screens/services/ServiceRow.tsx
- services/dashboard/ui/src/screens/services/StackCard.tsx
- services/dashboard/ui/src/screens/services/MaintenanceAction.tsx
- services/dashboard/ui/src/screens/services/index.tsx
- services/dashboard/ui/src/screens/services/model.ts
- services/dashboard/ui/src/state/build-log.ts
- services/dashboard/ui/src/state/derive.ts
- services/dashboard/ui/src/state/egress.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Host process and listeners | DASH-HOST-001 to DASH-HOST-011 | 11 | 0 | 0 |
| Stack control | DASH-HOST-STACK-001 to DASH-HOST-STACK-030 | 30 | 0 | 0 |
| Launch progress on the feed | DASH-HOST-FEED-013 to DASH-HOST-FEED-018 | 6 | 0 | 0 |
| Stack card, service rows and the launch progress dialog | DASH-HOST-UI-017 to DASH-HOST-UI-085 (37 IDs) | 37 | 0 | 0 |
| Host helpers (HELPER) | DASH-HOST-HELPER-001 to DASH-HOST-HELPER-011 | 11 | 0 | 0 |
| Egress marks (EGR) | DASH-HOST-EGR-001 to DASH-HOST-EGR-004 | 4 | 0 | 0 |
| Config recovery mode (RCV) | DASH-HOST-RCV-001 to DASH-HOST-RCV-029 | 29 | 0 | 0 |
| Setup mode (SETUP) | DASH-HOST-SETUP-001 to DASH-HOST-SETUP-010 | 10 | 0 | 0 |

**Summary:** 138 specs: 138 implemented, 0 deferred, 0 gaps.

## Coverage notes

DASH-HOST-007 is retired; no number is reused.
