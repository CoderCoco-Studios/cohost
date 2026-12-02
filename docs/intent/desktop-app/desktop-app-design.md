---
parent: high-level-design
prefix: DESK
---

# desktop-app

The desktop app is one Rust process built with Tauri. It runs the dashboard's server and shows the dashboard in a native window, so the owner opens an application instead of copying a URL into a browser, and the dashboard no longer needs a Node process of its own. It is the operator's front door; it decides nothing the [dashboard](../dashboard/dashboard-design.md) segment owns. See the [high-level design](../../high-level-design.md) (Native layer, Trust boundary).

## Context and Design Philosophy

The dashboard is the one program the owner starts by hand; everything else starts from it. Today that is a Node server whose address the owner opens in a browser. The owner wants a standalone application with a smaller footprint and a faster start, on the owner's machine: Windows with WSL2, Docker Desktop and an NVIDIA GPU, where the stack runs in the distro.

The app separates three things that stay separate by construction:

- **The server** (routes, gate, feed, listeners, config recovery) is the dashboard segment's behavior, implemented in a Rust crate that the app links in. This segment owns only how the app starts it and stops it.
- **The UI** is the dashboard's TypeScript, HTML and CSS bundle, served by the server as static files exactly as a browser receives it. The app contains no UI code, and the bundle contains no Tauri code (HLD tenet 12).
- **The window** is a webview pointed at the server's own address. This segment owns the window, its menu and its failure modes.

The shell adds no power. The page in the webview is an ordinary dashboard page with the same cookie, Origin and gate rules as a page in a browser, and it can call nothing native.

## Process model

One process, started by `mise run app` from the distro, the one task that starts the dashboard; there is no separate `mise run dashboard`. It takes two arguments, `--host <address>` and `--advanced`, with the meaning and the address forms the dashboard gives them (DASH-SRV-CTRL-012), and no other: `--open`, with which the Node dashboard hands its unlock link to a browser (DASH-SHELL-UNL-014), is not an argument of the app, whose window takes that place and which prints the link when it runs without one. It starts the dashboard server on the process's async runtime, waits until both listeners are bound, and then opens the window on `http://<address>:<dashboard.port>/`, where `<address>` is the `--host` address (127.0.0.1 by default), with `0.0.0.0` shown as `127.0.0.1` and `::` as `[::1]`. If a listener cannot bind, the app opens no window, prints the port and the cause, and exits non-zero; it neither moves to another port nor runs headless, since both the window and headless mode need the server. The window's origin is therefore the server's own origin and no listener, Host or Origin rule changes.

Closing the window quits the app: the server stops with it. While at least one page is connected through the LAN listener (an open `/ws` or `/avatar/ws` socket, as an OBS Browser Source on another PC holds), closing first asks, in a native dialog, whether to stop the server and cut those pages; declining leaves the window open. Stopping the app never stops the stack, as stopping the dashboard never did; the next start picks the stack's state up again from Compose and the bus.

A second launch finds the first through the server's port: the app's server answers a small identity request (`GET /app/identity`), and a second launch that gets the app's fixed answer asks the first to raise its window with `POST /app/raise`. It does not start another server; it asks the running app to raise its window and exits zero. When the port is held by anything that does not answer as this app, the second launch exits non-zero with an error that names the port. The probe comes before any bind, so a bind failure is reported only when the port did not answer as this app.

## Unlocking the window

The app mints the one-time unlock link in process and loads it in its own webview before the first page, so the window arrives unlocked and the owner never sees or pastes a link or the token. The link is never printed, logged or put on a command line when a window is going to consume it, and while the app opens a window the server prints no unlock line at all. If the window cannot open, or the webview cannot consume the link, the app discards that link and makes a fresh one to print for headless use. The same minting rule as the dashboard's applies: the link is single-use, and the window's session cookie is the one the gate already accepts.

While the server is in config recovery mode the window opens the page the server serves, locked: where the server can make no session cookie (the causes of DASH-HOST-RCV-028) no unlock link is consumed, and the recovery screen and its host commands are the dashboard's. The app has no recovery screen of its own.

## Headless fallback

The window is optional, as every optional dependency is (HLD tenet 5). The app always tries to open the window once the listeners are bound; the attempt is the test, not a check of `DISPLAY` or `WAYLAND_DISPLAY`, which can be set with no working display. When the window cannot open (WSLg missing or off, no display, or the webview cannot be created), the app logs and prints a warning that names the cause and runs the server without a window. In that mode it prints a freshly made unlock link to its terminal as the dashboard does, the owner opens it in a browser, and every listener, including the LAN listener a second PC's OBS source uses, behaves as with a window. Starting without a window is not an error, and a clean stop on a signal exits as it does with a window (128 plus the signal number).

## What the webview may do

- It navigates only to the server's own origin. A link to another http or https address opens in the owner's default browser, through `wslview`, else `xdg-open`, and never inside the window; a link of any other scheme is dropped, and a request for a new window is handled as a navigation of the one window.
- The page is granted no native commands: the app registers none and its capability set is empty, so a compromised page cannot call into the process.
- The app sets a content security policy that allows only the server's own origin, plus a WebSocket to it and `data:` and `blob:` for images and media.

## Build and distribution

The app builds inside a container that holds Tauri's system packages, so a checkout installs nothing system-wide (HLD tenet 14, which gains no exception). `mise run app:build` runs that build and writes an AppImage that bundles the webview's libraries, so the app also runs with nothing installed beyond what a distro already has. `mise run app` runs the built app. The container image, the Tauri CLI and the Rust toolchain are pinned in the repository. The AppImage is written to `build/app/cohost.AppImage`. New build output goes under the repository's `build/` directory, in a subfolder per product (`build/app/` here), and `build/` is git-ignored; existing outputs move there later (Deferred 5).

An AppImage normally mounts itself through FUSE 2, a system library that current Ubuntu does not install by default. `mise run app` always runs the AppImage with its extract-and-run option, which unpacks it to a cache folder at start, so the app needs no FUSE library and the project installs none.

## Delivery order

The app is the last of three epics, because the server it runs does not exist in Rust yet: the `cohost-store`, `cohost-config` and `cohost-control` crates with their napi wrappers, then the Rust dashboard server, then this app. This segment's specs are active only as each epic lands; until the Rust server exists, the app has nothing to run, and the Node dashboard keeps its `mise run dashboard` task. When the app lands, `mise run app` replaces that task outright, with `--host` and `--advanced` as its flags, and the docs, tests and specs that name the old task or `--open` (DASH-SRV-CTRL-012, DASH-SHELL-UNL-014, DASH-SHELL-UNL-015) change in the same epic.

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Where the server runs | In the app's own process, linked as a crate | The app starts a Node dashboard as a sidecar; the app attaches to a server the owner already started | Owner decision: no Node process for the dashboard, a smaller footprint and a faster start. A sidecar keeps Node and a second process; attach-only leaves the manual start the app is meant to remove. |
| What the window loads | The server's own `http://<host>:<port>/` | Bundled assets under `tauri://localhost` as a cross-origin client of the server | The page keeps the server's origin, so the cookie, the Host and Origin guards and `/ws` work unchanged and the same bundle runs in a browser. A bundled origin needs new Origin rules and token storage for no gain. |
| Platform | Linux in WSL2, shown through WSLg | A Windows-native app (WebView2) with the server in WSL | Owner decision: start the app in WSL and the window appears. One Linux build, no Windows toolchain, and HLD Non-Goal 7 stands. |
| Build | In a container, shipped as an AppImage that bundles the webview libraries | A Tenet 14 exception for webkit2gtk development packages; CI builds and the installer downloads | Owner decision: self-contained at build and at run time. Docker is already a named system dependency; the other two add global packages or a release pipeline. |
| No window available | Run the server headless with a warning | Exit with an error; a separate server-only command | Owner decision, and HLD tenet 5: a missing optional dependency degrades. The LAN listener and the OBS pages must keep working without a display. |
| How the AppImage runs | Always unpacked to a cache folder at start (extract-and-run) | Mounting it through FUSE 2; mounting when FUSE 2 is present and unpacking otherwise | Owner decision: current Ubuntu and a fresh WSL2 distro do not install FUSE 2, and HLD tenet 14 asks for no system package that an alternative avoids. The cost is a slower start, to be measured (Deferred 4). |
| Second launch | Raise the running app's window and exit zero; exit non-zero when something else holds the port | Fail with an error; open a second window | Owner decision: a second start is almost always a mis-click, and a second process cannot own a server that is already running. |
| Closing the window | Quit the app and server, after a native confirmation while a LAN page is connected | Quit with no prompt; keep the server running with no window | Owner decision: an unprompted quit mid-stream would cut an OBS source, and a hidden server needs a tray to come back, which is deferred. |
| When to go headless | Always try the window and fall back when it cannot open | Check `DISPLAY` first; an explicit `--headless` flag | Owner decision: the attempt is the only reliable test, since a display variable can be set with no working display. |
| Failure to bind a listener | Exit non-zero with the port and cause, no window and no headless fallback | Move to another port; open a window with an error page | Owner decision: every OBS source and bookmark expects the configured port, and no server exists to serve an error page. |
| Native surface offered to the page | None | Commands for notifications, the tray or the clipboard | The page is untrusted-by-default content from a gated server; a native command would let a page, or text reaching it, act outside the browser sandbox. |

## Open Questions & Future Decisions

### Deferred

1. Tray icon and desktop notifications (issue #365 lists them as optional).
2. A Windows-native build with the server in WSL.
3. Installers, signing and updates.
4. Mounting the AppImage instead of unpacking it at start, if a measured start time or a newer AppImage runtime that needs no FUSE 2 makes it worthwhile.
5. Moving the repository's existing build outputs under `build/` (DESK-BLD-008): the TypeScript `dist/` directories and `*.tsbuildinfo` files, `services/dashboard/dist-ui/`, `target/`, `packages/bus/native/*.node` and the docs site's `docs/.vitepress/dist` and `docs/.vitepress/cache`. It touches every package's tsconfig, the Rust and docs tooling, the Dockerfiles and the specs that name those paths, so it is its own change.

### Test plan

Tests cite their specs with `@spec`. The window is reached through one trait (open, raise, reload, close request, webview events) so every rule that depends on it runs against a fake window; only the real webview is left to the owner's machine (below).

| Specs | Layer | What the tests do |
|---|---|---|
| DESK-PROC-001 | Rust unit, `crates/cohost-desktop` | Parse argument lists: each accepted form, each rejected form (unknown argument, missing or invalid value, repeats) with status 2 and no store opened or listener bound. |
| DESK-PROC-002, DESK-PROC-005, DESK-PROC-010, DESK-PROC-011 | Rust integration | Start the app with the fake window; assert no child process starts, stop on each signal and on a window close, check the exit status and that no Compose command runs; a server that will not stop gives status 1 after the limit. |
| DESK-PROC-003, DESK-PROC-004, DESK-PROC-006 to DESK-PROC-009 | Rust integration | A first app on a free port, then a second launch: it raises and exits 0; a foreign listener, a Node dashboard and a slow listener make it bind and fail with status 1 and both causes named; the LAN listener answers 404 for both routes; the probe address follows `--host`. |
| DESK-WIN-001 to DESK-WIN-006 | Rust integration with the fake window | The address the window opens on for each `--host` form; close with and without a LAN page; the dialog's confirm, decline, default and Escape; the window shows the server's page in recovery mode and reloads when the mode changes. |
| DESK-UNL-001 to DESK-UNL-005 | Rust integration | The window consumes the link before the first page; no unlock line on stdout, in the log or in any command line; no link for the three damaged-store causes; a failed consume falls back to headless with the cause and no link in the warning. |
| DESK-HEAD-001 to DESK-HEAD-003, DESK-HEAD-005, DESK-HEAD-006 | Rust integration | A fake window that fails to open, fails at the first page or ends later: one warning, the server keeps running, a fresh unlock line is printed, both listeners answer as with a window; `DISPLAY` and `WAYLAND_DISPLAY` are ignored. |
| DESK-WV-001 to DESK-WV-006 | Rust unit | The navigation policy as a pure function over an address: same origin stays, other http and https go to the opener, other schemes are dropped, a new-window request becomes a navigation; opener missing or failing warns; the capability set and command list are empty; the policy string is the one specified. |
| DESK-BLD-001 to DESK-BLD-007 | `node:test`, `packages/config/test/desktop-app-build.test.ts` | Written (todo until the app epic): the tasks, the container file and the pins, and `mise run app` against a fake AppImage and fake `mise`. What counts as a pin (DESK-BLD-004) is tested now, on example lines: an image by digest or by a tag that starts with a full version, the Tauri CLI by one full version. |

### To verify on the owner's machine

These depend on a real WSL2 distro with WSLg and cannot be checked in a build container or in CI. Each is checked by hand once the app builds, and its result is recorded here.

1. The AppImage runs with extract-and-run and no FUSE library installed, and how long the unpack adds to the start.
2. Whether the AppImage Tauri's bundler produces uses a runtime that needs no FUSE 2, which would make unpacking unnecessary (Deferred 4).
3. The window opens through WSLg and renders the dashboard, including the bundled webview libraries.
4. Headless start with WSLg unavailable prints the warning and serves every listener.
5. Memory and start time of the dashboard against the Node dashboard, measured before and after.

## References

- Issue #365; the dashboard segment ([dashboard](../dashboard/dashboard-design.md)); HLD Native layer and Trust boundary.
