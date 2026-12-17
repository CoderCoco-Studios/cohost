# Arrow: desktop-app

The desktop app: one Rust process built with Tauri that runs the dashboard's server and shows the dashboard in a native window, with a headless fallback when no window can open.

## Status

**MAPPED** — 99 specs: 91 implemented, 7 gaps, 1 deferred. Open besides the earlier gaps: DESK-PROC-026 with DESK-BLD-022 and -028 (the WSL graphics settings move into the app) and DESK-BLD-031 (the window smoke). The AppImage bundles GStreamer's plugins from the build container and its launcher points GStreamer at them alone (`bundleMediaFramework` in `tauri.conf.json`, the plugin packages in `docker/app-build/Dockerfile`), so the window plays the say sink's clips on a host with no plugins or with plugins of another GStreamer; `app:bundle:check` and `app:smoke` fail when the plugins or the hook are missing (DESK-BLD-030, DESK-BLD-025). `mise run app:edge` downloads the edge prerelease's AppImage when it changed and runs it in the installed layout (`scripts/app-edge.mjs`; DESK-BLD-026 to -029, tested in `packages/config/test/app-edge.test.ts`). Design and specs are written (#365). Every rule of the start, the stop, the window, the unlock, the headless fallback and the webview's navigation is coded and tested in the library crate `crates/cohost-desktop`: the window trait (`shell.rs`: open on a first URL, load, raise, dialog, close) with a fake window in the tests, the session state machine (`session.rs`), the opener (`opener.rs`) and the entry point `run` (`run.rs`), which performs the whole life of the app with every outside effect injected, over a real in-process dashboard server on named temporary locations. The one-instance half (the `/app/` handler, the raise nonce and its file, the probe and the second launch's raise request) was coded before. The binary `cohost` is built (`src/main.rs`: it arms the process, builds the real `Deps` and runs `run` with the factory that always fails, so it is the windowless app that the conformance suite, the benchmark and `test:live` run; DESK-LAY-001), tested over real processes in `tests/binary.rs`. The Tauri window layer (`src/window_layer.rs`, behind the cargo feature `window`, off by default), `tauri.conf.json`, the container build (`docker/app-build/`, `scripts/app-build-in-container.sh`), the tasks `app`, `app:build` and `app:smoke` and the CI job `app` are built; the AppImage is built and started with no display in CI. The installed app's AppImage is built by `app:bundle`, which stages its resources (`scripts/app-bundle-stage.mjs`) and builds the helper and the AppImage in the same container (`scripts/app-bundle-in-container.sh`), and `app:bundle:check` unpacks it and checks every resource (`scripts/app-bundle-check.mjs`; DESK-BLD-023 to DESK-BLD-025, tested in `packages/config/test/app-bundle.test.ts`); the release workflow, which runs both and so builds a real bundle in CI, is deployment's (DEPLOY-REL). Still open: DESK-LAY-006, DESK-PROC-007 (its window half) and DESK-WV-007 (the real window and the webview's storage are only checked by an owner run in a display; the code behind `window` is compiled and started only in CI, where it falls back to headless). DESK-WV-003 is met by the policy the dashboard server sends with the page (dashboard DASH-SRV-HTTP-025), which a headless browser loads every screen under with no violation. The app is the last of three epics: the store, config and control crates (#416), then the Rust dashboard server (#417), then this app. The window opens on an app link in setup mode, in config recovery mode with any cause and in normal mode, and loads a fresh one each time the server reports a mode, so it holds the owner session (DESK-WIN-008, DESK-UNL-001, -003, -006, -008); with no window the printed line is an app link in those modes, followed by a line saying it works only on this machine and what it opens, in setup mode and where the recovery cause lets no session be made (DESK-HEAD-008 to -010; `session.rs`, `run.rs`). `mise run app` runs `build:helper` before the AppImage and only warns when that build fails, so the server finds the desktop audio helper under the checkout (DESK-BLD-021; [one operator surface](../decisions/one-operator-surface.md)).

## Orientation

- Design: [desktop-app-design.md](../intent/desktop-app/desktop-app-design.md), with the HLD's Native layer and tenets 12 and 14.
- Cross-segment edges: the server, its gate, its listeners, setup mode, config recovery mode and the owner session are the dashboard segment's (`DASH-SRV-*`, `DASH-HOST-*`, `DASH-SHELL-UNL-*`, `DASH-SHELL-OWN-*`); the app cites them and decides none of them. `mise run app` is the one start command; deployment's start-task specs (DEPLOY-HOST-001, -002 and -006 are retired; DEPLOY-TOOL-025), DASH-SHELL-ACC-010, the design text and the docs name it.

## References

### HLD
- docs/high-level-design.md (Segments table, operator: desktop-app; Native layer; tenets 12 and 14)

### LLD
- docs/intent/desktop-app/desktop-app-design.md

### EARS
- docs/intent/desktop-app/desktop-app-specs.md (91 specs, prefix `DESK`: 87 `[x]`, 3 `[ ]`, 1 `[D]`)

### Tests
- crates/cohost-desktop/tests/ (args, window address, navigation policy and content security policy, start, close and stop decisions, the `/app/` handler, the raise nonce, the probe and raise client, the one-instance tests against a real in-process server, the session state machine, the opener, the source rules, and the whole-app tests `run_start`, `run_window`, `run_headless` and `run_stop` through `run` with a fake window, a fake opener and a real in-process server; the fake window and the rig are in `tests/common/`)
- packages/config/test/desktop-app-build.test.ts (DESK-BLD-001 to DESK-BLD-020 except the deferred DESK-BLD-008, with fakes for docker and the AppImage), packages/config/test/app-bundle.test.ts (DESK-BLD-023 to DESK-BLD-025 and DESK-BLD-030's bundle check, over temporary trees and a fake AppImage), crates/cohost-dashboard/tests/locations.rs (DESK-PROC-022, DESK-PROC-023), crates/cohost-desktop/tests/tauri_config.rs (DESK-LAY-002, -003, -009, -010; DESK-WV-002, -003 as far as the configuration goes) and the `app` CI job (`.github/workflows/app.yml`, `scripts/dev/app-smoke.ts`: DESK-BLD-001 to -003, -009, -012 to -015, -019, -020)

### Code
- crates/cohost-desktop/src/ (args.rs, window.rs, policy.rs, lifecycle.rs, routes.rs, nonce.rs, instance.rs, shell.rs, session.rs, opener.rs, run.rs): the decisions that need no Tauri and no display, the one-instance I/O under them, the window trait, the session state machine and the entry point `run`. The binary's `main` is `src/main.rs`; the Tauri code behind the `window` feature and the build container live in `src/window_layer.rs`, `docker/app-build/` and `scripts/app-build-in-container.sh`. The dashboard library gained `ShutdownTrigger::fire_signal`, `Shutdown::os_and_manual`, `Shutdown::before_stop` and `Handle::lan_page_counter` for the app's run loop (crates/cohost-dashboard/src/start.rs, server.rs).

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

The start command is `mise run app`: DEPLOY-HOST-001 and DEPLOY-HOST-006 are retired (DESK-BLD-006, DESK-BLD-010, DESK-BLD-016 and DESK-BLD-017 hold what they required), DEPLOY-TOOL-025 and DASH-SHELL-ACC-010 name it, and so do the deployment, host and dashboard design text and the docs pages.
