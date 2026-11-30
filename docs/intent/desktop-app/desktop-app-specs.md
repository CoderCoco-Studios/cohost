# desktop-app specs

Prefix `DESK`. Design: [desktop-app-design.md](desktop-app-design.md). These specs cover the desktop app, the one Rust process that runs the dashboard's server and shows the dashboard in a native window: how it starts and stops the server, its window, the unlock of that window, its headless fallback, what the webview may do, and how it is built. The server's routes, gate, listeners, feed and config recovery mode are the dashboard segment's (`DASH-*`).

In these specs, the *app* is the desktop app process; the *server* is the dashboard server the app runs in its own process; the *full-surface listener* and the *LAN listener* are the dashboard's two listeners (DASH-HOST-001); the *window* is the app's one native window with its webview; a *LAN page* is a page connected through the LAN listener by an open `/ws` or `/avatar/ws` socket.

## Start and stop

- [ ] **DESK-PROC-001**: When the app starts, it shall accept `--host <address>` and `--advanced` and no other argument, the `--host` value taking the forms DASH-SRV-CTRL-012 allows; if an argument is none of these, `--host` has no value or a value of none of those forms, or an option is given twice, then the app shall write a usage line naming the two options to standard error and exit with status 2 before it opens the settings store or binds any listener.
- [ ] **DESK-PROC-002**: The app shall run the dashboard server inside its own process and shall start no Node.js process.
- [ ] **DESK-PROC-003**: When the app has parsed its arguments and, before it binds any listener, the dashboard port answers as a running instance of the app (DESK-PROC-006), the app shall ask that instance to raise its window, start no server of its own, and exit with status 0.
- [ ] **DESK-PROC-004**: If the dashboard port did not answer as a running instance of the app and a listener of the server cannot bind, then the app shall open no window, write the port and the cause to standard error, and exit with a non-zero status without running the server headless (DESK-HEAD-001).
- [ ] **DESK-PROC-005**: When the app stops for any reason (the window closed, `SIGINT`, `SIGTERM`), it shall stop the server and shall start, stop or restart no service of the Compose stack.
- [ ] **DESK-PROC-006**: The app's server shall answer `GET /app/identity` on the full-surface listener without a session, with a fixed JSON body naming the app (`{"app":"cohost-desktop"}`), and a probe shall count the port as a running instance of the app only when it receives that body with status 200 within 2 seconds.
- [ ] **DESK-PROC-007**: When the app's server receives `POST /app/raise` and the window exists, the app shall bring the window to the front and focus it, and the server shall answer 204; when no window exists, the server shall answer 204 and change nothing.

## Window

- [ ] **DESK-WIN-001**: When both listeners of the server are bound, the app shall try to open one window on `http://<address>:<dashboard.port>/`, where `<address>` is the `--host` address the full-surface listener is bound to, except that `0.0.0.0` is replaced by `127.0.0.1` and `::` by `[::1]`, and an IPv6 address is written in brackets.
- [ ] **DESK-WIN-002**: When the user closes the window and no LAN page is connected, the app shall stop the server and exit with status 0.
- [ ] **DESK-WIN-003**: When the user closes the window while at least one LAN page is connected, the app shall show a native dialog asking whether to stop the server and cut those pages; when the user confirms, the app shall stop the server and exit with status 0, and when the user declines, the app shall leave the window and the server running.
- [ ] **DESK-WIN-004**: While the server is in config recovery mode, the window shall show the page the server serves at its address and no screen of the app's own.

## Unlocking the window

- [ ] **DESK-UNL-001**: When the app opens the window and the server is in normal mode or in config recovery mode with cause `invalid-settings`, the app shall make the one-time unlock link of DASH-SHELL-UNL-002 inside its own process and have the webview consume it before the window shows the first page, so that the window holds the session cookie the gate of DASH-SRV-CTRL-011 accepts.
- [ ] **DESK-UNL-002**: While the app is opening a window that will consume the unlock link of DESK-UNL-001, the app shall not write that link to standard output, to its log or to any command line.
- [ ] **DESK-UNL-003**: While the server is in config recovery mode with cause `damaged-store`, `newer-store` or `missing-key` (DASH-HOST-RCV-028), the app shall open the window without making or consuming an unlock link.

## Running without a window

- [ ] **DESK-HEAD-001**: When the app cannot open the window (no display, the webview cannot be created, or any other failure of opening it), the app shall write one warning naming the cause to standard error and to its log, and keep the server running without a window.
- [ ] **DESK-HEAD-002**: The app shall try to open the window whatever the values of `DISPLAY` and `WAYLAND_DISPLAY`, and shall not decide to run without a window from them.
- [ ] **DESK-HEAD-003**: While the app runs without a window, it shall write the unlock line of DASH-SHELL-UNL-001 to its standard output, and the full-surface listener and the LAN listener shall answer exactly as they do while a window is open.
- [ ] **DESK-HEAD-004**: While the app runs without a window, when it stops on `SIGINT` or `SIGTERM` after stopping the server cleanly, it shall exit with status 0.

## What the webview may do

- [ ] **DESK-WV-001**: The window shall navigate only to the origin of DESK-WIN-001; when a link or script would navigate it to any other address, the app shall instead open that address in the owner's default browser, through `wslview` when it exists and otherwise `xdg-open`, and leave the window where it is.
- [ ] **DESK-WV-002**: The app shall register no native command for the window's page to call and shall grant the window an empty capability set.
- [ ] **DESK-WV-003**: The app shall serve the window under a content security policy that allows only the origin of DESK-WIN-001.

## Build and distribution

- [ ] **DESK-BLD-001**: When `mise run app:build` runs, it shall build the app inside a container image that holds the system packages Tauri needs and write the app as one AppImage, and shall install no package on the host system.
- [ ] **DESK-BLD-002**: The AppImage written by `mise run app:build` shall bundle the webview's shared libraries.
- [ ] **DESK-BLD-003**: When `mise run app` runs, it shall run the AppImage with its extract-and-run option, so that the app starts on a host with no FUSE library installed.
- [ ] **DESK-BLD-004**: The container image, the Tauri CLI and the Rust toolchain that `mise run app:build` uses shall each be pinned in the repository.
