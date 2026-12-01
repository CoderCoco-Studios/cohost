# Arrow: desktop-app

The desktop app: one Rust process built with Tauri that runs the dashboard's server and shows the dashboard in a native window, with a headless fallback when no window can open.

## Status

**MAPPED** — 41 specs: 0 implemented, 40 gaps, 1 deferred. Design and specs are written (#365); the pure decisions (arguments, window address, navigation policy, close and stop rules) are coded and tested, and the shell, the server and the build are not. The app is the last of three epics: the store, config and control crates (#416), then the Rust dashboard server (#417), then this app, so none of it can be built before the server exists.

## Orientation

- Design: [desktop-app-design.md](../intent/desktop-app/desktop-app-design.md), with the HLD's Native layer and tenets 12 and 14.
- Cross-segment edges: the server, its gate, its listeners and config recovery mode are the dashboard segment's (`DASH-SRV-*`, `DASH-HOST-*`, `DASH-SHELL-UNL-*`); the app cites them and decides none of them. `mise run app` replaces `mise run dashboard` in the app epic, which cascades into deployment's start-task specs (DEPLOY-HOST-001, DEPLOY-TOOL-025) and the docs that name the old task; that cascade has not been made.

## References

### HLD
- docs/high-level-design.md (Segments table, operator: desktop-app; Native layer; tenets 12 and 14)

### LLD
- docs/intent/desktop-app/desktop-app-design.md

### EARS
- docs/intent/desktop-app/desktop-app-specs.md (41 specs, prefix `DESK`: 0 `[x]`, 40 `[ ]`, 1 `[D]`)

### Tests
- crates/cohost-desktop/tests/ (args, window address, navigation policy and CSP, start, close and stop decisions: 21 Rust tests); packages/config/test/desktop-app-build.test.ts (build and task tests, todo until the build exists)

### Code
- crates/cohost-desktop/src/ (args.rs, window.rs, policy.rs, lifecycle.rs): the decisions that need no Tauri, no server and no display. The Tauri shell, the in-process server and the build container are not started; they wait for the Rust server (#417).

## Architecture

**Purpose:** Replace the Node dashboard process with one Rust process that serves the same dashboard and opens it in a window, so the owner starts an application instead of opening a URL.

**Key components:** the process wiring (arguments, start, stop), the window and its close rule, the in-process unlock, the headless fallback, the webview's limits, and the container build that produces the AppImage.

## Notes

- Specs that need a real WSLg display, the bundled webview libraries or the unpack start time are listed in the LLD's "To verify on the owner's machine" and cannot be checked in CI.

## Cascade owed to the dashboard segment

Two DESK specs name exceptions to dashboard specs, which the dashboard segment states when the Rust server lands (#417): the server prints no unlock line while the app opens a window (DESK-UNL-004, against DASH-SHELL-UNL-001), and `POST /app/raise` passes the gate with no credential (DESK-PROC-008, against DASH-SRV-CTRL-011 and DASH-SRV-CTRL-004).
