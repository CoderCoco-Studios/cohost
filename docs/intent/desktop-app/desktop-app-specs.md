# desktop-app specs

Prefix `DESK`. Design: [desktop-app-design.md](desktop-app-design.md). These specs cover the desktop app, the one Rust process that runs the dashboard's server and shows the dashboard in a native window: how it starts and stops the server, its window, the unlock of that window, its headless fallback, what the webview may do, and how it is built. The server's routes, gate, listeners, feed and config recovery mode are the dashboard segment's (`DASH-*`).

In these specs, the *app* is the desktop app process; the *server* is the dashboard server the app runs in its own process; the *full-surface listener* and the *LAN listener* are the dashboard's two listeners (DASH-HOST-001); the *window* is the app's one native window with its webview; a *LAN page* is a page connected through the LAN listener by an open `/ws` or `/avatar/ws` socket.

## Start and stop

- [ ] **DESK-PROC-001**: When the app starts, it shall accept `--host <address>` and `--advanced` and no other argument, the `--host` value taking the forms DASH-SRV-CTRL-012 allows; if an argument is none of these, `--host` has no value or a value of none of those forms, or an option is given twice, then the app shall write a usage line naming the two options to standard error and exit with status 2 before it opens the settings store or binds any listener.
- [ ] **DESK-PROC-002**: The app shall run the dashboard server inside its own process and shall start no Node.js process.
- [ ] **DESK-PROC-003**: When the app has parsed its arguments and, before it binds any listener, the dashboard port answers as a running instance of the app (DESK-PROC-006), the app shall ask that instance to raise its window (DESK-PROC-017), start no server of its own, and exit with status 0 once the instance has answered 204.
- [ ] **DESK-PROC-004**: If the dashboard port did not answer as a running instance of the app and a listener of the server cannot bind, then the app shall open no window, release any listener that did bind, write the port and the cause of every listener that did not bind to standard error, and exit with status 1 without running the server headless (DESK-HEAD-001).
- [ ] **DESK-PROC-005**: When the app stops for any reason (the window closed, `SIGINT`, `SIGTERM`), it shall stop the server and shall start, stop or restart no service of the Compose stack.
- [ ] **DESK-PROC-006**: The app's server shall answer `GET /app/identity` on the full-surface listener without a session, with a fixed JSON body naming the app (`{"app":"cohost-desktop"}`), and a probe shall count the port as a running instance of the app only when it receives that body with status 200 within 2 seconds.
- [ ] **DESK-PROC-007**: When the app's server receives a `POST /app/raise` that DESK-PROC-012 and DESK-PROC-013 do not refuse and the window exists, the app shall bring the window to the front and focus it, and the server shall answer 204; when no window exists, the server shall answer 204 and change nothing.
- [ ] **DESK-PROC-008**: The app's server shall serve `GET /app/identity` and `POST /app/raise` on the full-surface listener only and answer both 404 on the LAN listener, and shall decide `POST /app/raise` by DESK-PROC-012 and DESK-PROC-013 alone, asking it for neither the control token nor a session cookie (DASH-SRV-CTRL-011).
- [ ] **DESK-PROC-009**: When the app probes the port (DESK-PROC-003), it shall probe the address of its own `--host` argument (`127.0.0.1` when none is given, `127.0.0.1` for `0.0.0.0`, `[::1]` for `::`) at the `dashboard.port` it reads from the settings store through a read-only open, the schema default when the store cannot be read, and shall open the store for writing only after the probe has found no running instance.
- [ ] **DESK-PROC-010**: When the app stops on `SIGINT` or `SIGTERM` with or without a window, after stopping the server cleanly, it shall exit with status 128 plus the signal number (130 or 143).
- [ ] **DESK-PROC-011**: If the server has not stopped cleanly within 10 seconds of the app's stop, or stopping it fails, then the app shall exit with status 1, with or without a window.
- [ ] **DESK-PROC-012**: If a `POST /app/raise` carries an `Origin` header, whatever its value, then the server shall answer 403 and the app shall leave the window as it is.
- [ ] **DESK-PROC-013**: If a `POST /app/raise` carries no `X-Cohost-Raise` header, or one whose value is not equal, compared in constant time, to the raise nonce the app holds (DESK-PROC-014), or the app holds no raise nonce (DESK-PROC-015), then the server shall answer 403 and the app shall leave the window as it is.
- [ ] **DESK-PROC-014**: When the app has found no running instance (DESK-PROC-003) and before it binds any listener, it shall make a raise nonce of 32 random bytes written in base64url, hold it for the life of the process, and write it to `<dataDir()>/app/raise-nonce` with mode 0600 through a temporary file in that directory and a rename, replacing any file of that name and creating a missing directory with mode 0700; it shall write the nonce to no other file, to no log, to neither standard stream and to no command line.
- [ ] **DESK-PROC-015**: If the raise nonce file cannot be written, then the app shall write one warning naming the file and the cause to standard error and to its log, hold no raise nonce, and start the server as it does otherwise.
- [ ] **DESK-PROC-016**: When the app stops (DESK-PROC-005), it shall delete the raise nonce file when the file still holds the nonce this process wrote, and shall leave a file that holds anything else.
- [ ] **DESK-PROC-017**: When the app asks a running instance to raise its window (DESK-PROC-003), it shall read `<dataDir()>/app/raise-nonce` and send `POST /app/raise` to the probed address with the file's content as the `X-Cohost-Raise` header and with no `Origin` header; if the file is missing, empty or cannot be read, or the instance does not answer 204 within 2 seconds, then the app shall write an error naming the cause, and not the nonce, to standard error, start no server of its own, and exit with status 1.

## Window

- [ ] **DESK-WIN-001**: When both listeners of the server are bound, the app shall try to open one window on `http://<address>:<dashboard.port>/`, where `<address>` is the `--host` address the full-surface listener is bound to, except that `0.0.0.0` is replaced by `127.0.0.1` and `::` by `[::1]`, and an IPv6 address is written in brackets.
- [ ] **DESK-WIN-002**: When the user closes the window and no LAN page is connected, the app shall stop the server and exit with status 0.
- [ ] **DESK-WIN-003**: When the user closes the window while at least one LAN page is connected, the app shall show a native dialog asking whether to stop the server and cut those pages; when the user confirms, the app shall stop the server and exit with status 0, and when the user declines, the app shall cancel the close so that the window stays open and the server keeps running.
- [ ] **DESK-WIN-004**: While the server is in config recovery mode, the window shall show the page the server serves at its address and no screen of the app's own.
- [ ] **DESK-WIN-005**: The dialog of DESK-WIN-003 shall have the decline answer as its default and shall treat Escape and closing the dialog as a decline.
- [ ] **DESK-WIN-006**: When the server enters or leaves config recovery mode while the window is open, the app shall reload the window's page from the server's address.

## Unlocking the window

- [ ] **DESK-UNL-001**: When the app opens the window and the server is in normal mode or in config recovery mode with cause `invalid-settings`, the app shall make the one-time unlock link of DASH-SHELL-UNL-002 inside its own process and have the webview consume it before the window shows the first page, so that the window holds the session cookie the gate of DASH-SRV-CTRL-011 accepts.
- [ ] **DESK-UNL-002**: While the app is opening a window that will consume the unlock link of DESK-UNL-001, the app shall not write that link to standard output, to its log or to any command line.
- [ ] **DESK-UNL-003**: While the server is in config recovery mode with cause `damaged-store`, `newer-store` or `missing-key` (DASH-HOST-RCV-028), the app shall open the window without making or consuming an unlock link.
- [ ] **DESK-UNL-004**: While the app is opening a window that will consume the unlock link of DESK-UNL-001, the server shall write no unlock line (DASH-SHELL-UNL-001) to standard output.
- [ ] **DESK-UNL-005**: If the webview does not obtain the session cookie by consuming the unlock link of DESK-UNL-001, then the app shall treat the window as one that cannot be opened (DESK-HEAD-001), and the warning shall name the cause and not the link.

## Running without a window

- [ ] **DESK-HEAD-001**: When the app cannot open the window (no display, the webview cannot be created, or any other failure of opening it), the app shall write one warning naming the cause to standard error and to its log, and keep the server running without a window.
- [ ] **DESK-HEAD-002**: The app shall try to open the window whatever the values of `DISPLAY` and `WAYLAND_DISPLAY`, and shall not decide to run without a window from them.
- [ ] **DESK-HEAD-003**: While the app runs without a window, it shall write the unlock line of DASH-SHELL-UNL-001 to its standard output, and the full-surface listener and the LAN listener shall answer exactly as they do while a window is open.
- [ ] **DESK-HEAD-005**: When the window cannot be opened after the app made the unlock link of DESK-UNL-001, the app shall discard that link without printing it and shall make a fresh link for the unlock line of DESK-HEAD-003.
- [ ] **DESK-HEAD-006**: When the webview ends without the user closing the window, the app shall treat the window as one that cannot be opened (DESK-HEAD-001) and shall make a fresh link for the unlock line of DESK-HEAD-003.

## What the webview may do

- [ ] **DESK-WV-001**: The window shall navigate only to the origin of DESK-WIN-001; when a link or script would navigate it to any other address, the app shall instead open that address in the owner's default browser, through `wslview` when it exists and otherwise `xdg-open`, and leave the window where it is.
- [ ] **DESK-WV-002**: The app shall register no native command for the window's page to call and shall grant the window an empty capability set.
- [ ] **DESK-WV-003**: The app shall serve the window under a content security policy that allows scripts, styles, frames and fetches from the origin of DESK-WIN-001 alone, a WebSocket (`ws:`) to that origin, and `data:` and `blob:` sources for images and media only.
- [ ] **DESK-WV-004**: When a link or script would navigate the window to an address whose scheme is neither `http` nor `https`, the app shall drop the navigation, open nothing and leave the window where it is.
- [ ] **DESK-WV-005**: If neither `wslview` nor `xdg-open` exists, or the one the app runs fails, then the app shall write one warning naming the cause and the address's origin to its log and change nothing else.
- [ ] **DESK-WV-006**: When a page asks for a new window (`window.open`, `target=_blank`), the app shall open no second window and shall treat the request as a navigation of the window to that address (DESK-WV-001, DESK-WV-004).

## Build and distribution

- [ ] **DESK-BLD-001**: When `mise run app:build` runs, it shall build the app inside a container image that holds the system packages Tauri needs and write the app as one AppImage, and shall install no package on the host system.
- [ ] **DESK-BLD-002**: The AppImage written by `mise run app:build` shall bundle the webview's shared libraries.
- [ ] **DESK-BLD-003**: When `mise run app` runs, it shall run the AppImage with its extract-and-run option, so that the app starts on a host with no FUSE library installed.
- [ ] **DESK-BLD-004**: The container image, the Tauri CLI and the Rust toolchain that `mise run app:build` uses shall each be pinned in the repository.
- [ ] **DESK-BLD-005**: When `mise run app` runs, it shall pass every argument after the task name to the AppImage, and shall exit with the status of the app.
- [ ] **DESK-BLD-006**: When `mise run app` runs and the AppImage does not exist, it shall run `mise run app:build` first; when the AppImage exists, it shall not rebuild it.
- [ ] **DESK-BLD-007**: `mise run app:build` shall write the AppImage to `build/app/cohost.AppImage`, a path the repository's ignore rules exclude, and `mise run app` shall run the AppImage at that path.
- [D] **DESK-BLD-008**: Every build output of the repository (the TypeScript `dist/` directories and `*.tsbuildinfo` files, `services/dashboard/dist-ui/`, `target/`, `packages/bus/native/*.node`, and the docs site's `docs/.vitepress/dist` and `docs/.vitepress/cache`) shall be written under `build/`, in a subfolder per product.
