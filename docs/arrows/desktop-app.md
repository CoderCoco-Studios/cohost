# Arrow: desktop-app

The desktop app: one Rust process built with Tauri that runs the dashboard's server and shows the dashboard in a native window, with a headless fallback when no window can open.

## Status

**MAPPED** — 74 specs: 5 implemented, 68 gaps, 1 deferred. Design and specs are written (#365). The decisions that need no Tauri (arguments, window address, navigation policy, start, close and stop rules) and the one-instance half (the `/app/` handler of DESK-PROC-006, -008, -012, -013, -020, tested against a real in-process server in normal mode and config recovery mode; the raise nonce, its file and its removal; the probe and the second launch's raise request) are coded and tested in `crates/cohost-desktop`. Those marked implemented are DESK-PROC-006, -008, -012, -013 and -020; DESK-PROC-003, -007, -009, -014 to -017, -019 and -021 have their functions and tests but stay open for what only the binary's `main` and the window slice can do (the order of start, the call at stop, the real window, the log). The window trait, the binary `cohost` and its `main`, the `window` feature with the Tauri code and the build are not written. The build and task tests are written and are `todo` tests until the app epic, except the ignore rule of DESK-BLD-007 and the pin rules of DESK-BLD-004, which run now. The app is the last of three epics: the store, config and control crates (#416), then the Rust dashboard server (#417), then this app, so none of it can be built before the server exists.

## Orientation

- Design: [desktop-app-design.md](../intent/desktop-app/desktop-app-design.md), with the HLD's Native layer and tenets 12 and 14.
- Cross-segment edges: the server, its gate, its listeners and config recovery mode are the dashboard segment's (`DASH-SRV-*`, `DASH-HOST-*`, `DASH-SHELL-UNL-*`); the app cites them and decides none of them. `mise run app` replaces `mise run dashboard` in the app epic, which cascades into deployment's start-task specs (DEPLOY-HOST-001, DEPLOY-HOST-002, DEPLOY-HOST-006, DEPLOY-TOOL-025), the dashboard specs for `--open`, which is not an argument of the app (DASH-SRV-CTRL-012, DASH-SHELL-UNL-007, DASH-SHELL-UNL-014, DASH-SHELL-UNL-015, DASH-SHELL-ACC-010), and the docs that name the old task; that cascade is made in the last slice of the app epic.

## References

### HLD
- docs/high-level-design.md (Segments table, operator: desktop-app; Native layer; tenets 12 and 14)

### LLD
- docs/intent/desktop-app/desktop-app-design.md

### EARS
- docs/intent/desktop-app/desktop-app-specs.md (74 specs, prefix `DESK`: 5 `[x]`, 68 `[ ]`, 1 `[D]`)

### Tests
- crates/cohost-desktop/tests/ (args, window address, navigation policy and content security policy, start, close and stop decisions, the `/app/` handler, the raise nonce, the probe and raise client, and the one-instance tests against a real in-process server)
- packages/config/test/desktop-app-build.test.ts (DESK-BLD-001 to DESK-BLD-007; todo tests until the app epic; DESK-BLD-009 to DESK-BLD-017 are not written)

### Code
- crates/cohost-desktop/src/ (args.rs, window.rs, policy.rs, lifecycle.rs, routes.rs, nonce.rs, instance.rs): the decisions that need no Tauri and no display, and the one-instance I/O under them. The binary's `main`, the window trait with its fake, the Tauri code behind the `window` feature and the build container are not written.

## Architecture

**Purpose:** Replace the Node dashboard process with one Rust process that serves the same dashboard and opens it in a window, so the owner starts an application instead of opening a URL.

**Key components:** the crate layout (one binary, two builds, the window trait), the process wiring (arguments, start, stop), the window and its close rule, the in-process unlock, the headless fallback, the webview's limits, and the container build that produces the AppImage.

## Notes

- Specs that need a real WSLg display, the bundled webview libraries or the unpack start time are listed in the LLD's "To verify on the owner's machine" and cannot be checked in CI.

## Cascade to other segments

Made with the layout specs:

- The server withholds its unlock line while the app opens a window (DESK-UNL-004): DASH-SHELL-UNL-001 names the exception and dashboard-server DSRV-EMB-001 states the option.
- `POST /app/raise` is a state-changing route outside the token gate, decided by its own `Origin` refusal and raise nonce (DESK-PROC-008, DESK-PROC-012, DESK-PROC-013): DASH-SRV-CTRL-004 lists it among the routes outside the gate of DASH-SRV-CTRL-011, and dashboard-server DSRV-EMB-003 to -005 state the handler.
- The raise nonce file is in `data/app/`, which no Compose service mounts: DEPLOY-COMPOSE-039.
- The standalone `cohost-dashboard` binary is not kept: the dashboard crate is a library, and its safety arm has one caller, this crate's `main` (dashboard-server DSRV-LAY-001, DSRV-LOC-007, DSRV-LOC-021, DSRV-ORD-001, DSRV-ORD-002).

Owed in the last slice of the app epic, when `mise run dashboard` and `--open` are removed: DASH-SRV-CTRL-012, DASH-SHELL-UNL-007, DASH-SHELL-UNL-014, DASH-SHELL-UNL-015, DASH-SHELL-ACC-010, DEPLOY-HOST-001, DEPLOY-HOST-002, DEPLOY-HOST-006, DEPLOY-TOOL-025, the deployment, host and dashboard design text and the docs pages that name the task.
