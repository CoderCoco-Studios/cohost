---
parent: high-level-design
prefix: DSRV
---

# dashboard-server

The dashboard's HTTP server, gate, feed, listeners, avatar relay and config recovery mode become one Rust crate, `cohost-dashboard`, so the dashboard no longer needs a Node process. The crate links `cohost-config`, `cohost-store`, `cohost-control` and `cohost-bus` directly; the React UI bundle stays TypeScript and is served unchanged. This segment owns how the crate is laid out, in what order its routes land, how it is shown to behave as the Node server did, the pieces Node supplied that Rust has to replace, the measurement of its footprint and start time, and the cutover. The behavior stays with the dashboard segment's leaves ([dashboard](../dashboard/dashboard-design.md)); this segment decides none of it. See the [high-level design](../../high-level-design.md) (Native layer, tenets 11 and 12).

## Context and Design Philosophy

`services/dashboard/src` is 34 files and about 5,800 lines of TypeScript: two listeners over `node:http`, one request handler with about fifty routes, a WebSocket feed and an avatar relay on `ws`, streaming model uploads, a headless xterm for the build log, and a recovery mode with its own listener. It rests on four TypeScript packages that the [native-core](../native-core/native-core-design.md) pass moves to Rust (`@cohost/config`, `@cohost/store`, `@cohost/control`, and the bus transport), which is what makes a Rust server possible without reimplementing them. The server's behavior is already specified in the dashboard leaves (`DASH-SRV`, `DASH-HOST`, `DASH-SET`, `DASH-VIEWERS`, `DASH-SAY`, `DASH-AV`, `DASH-BODY`, `DASH-SHELL-UNL`: about 670 specs in all, the UI's share of which stays TypeScript); those stay the source of truth, and the port is judged on meeting them and on memory and start time measured before and after (issue #417), not on the bus gate.

Design philosophy: a port, not a redesign. Every route, header, status, gate rule and cap stays as the leaves specify. Where Node supplied behavior that a leaf relies on and Rust does not (a socket callback, a library's close code, a terminal emulator), this design names the replacement and a test that pins the behavior, so the port can fail loudly where the two differ.

## The crate

`crates/cohost-dashboard` is a library with a thin binary. The library's entry point starts the server from parsed options and returns a handle that reports the bound addresses and the number of pages connected through the LAN listener, and stops the server; the app links it (desktop-app design, "The server"). The binary, `cohost-dashboard`, parses `--host` and `--advanced` and runs the library headless; it is what `mise run dashboard` starts from the cutover until the app replaces that task. The crate depends on `cohost-bus`, `cohost-config`, `cohost-store` and `cohost-control` and on no napi wrapper, no Tauri and no UI code.

Modules follow the TypeScript files so a reader can set one beside the other: the access rules (session cookie, unlock links), the Host and Origin guards, the body reader, the route dispatcher, the feed, the avatar relay, the model store, static files and the docs site, injection and uploads, settings, secrets and expressions routes, options and egress, viewers, the stack service and its build log, credential re-delivery, and recovery mode. HTTP and WebSocket run on axum over hyper and tokio, which the Tauri app's runtime already provides; one handler serves both listeners, as the Node server's one handler did (dashboard design, "One process, two listeners, one handler").

The settings store is a blocking SQLite handle, so the server keeps one in an `Arc` and runs each call on tokio's blocking pool, serialised as the store's own handle rules require (CORE-BND-010). The control plane is used as the crate it is: the controller, the stack controller, the health tracker fed from the bus, the lifecycle lock. The server and `cohostctl` are two processes on one SQLite file; the store's busy timeout (STORE-DB-003) and its dashboard profile already cover that, and the server runs recovery as the Node dashboard did.

## Route order

The routes land in slices, each with its tests first, each leaving the crate complete for the routes it holds. Until the cutover the Node server keeps serving the owner and the crate serves nothing to anyone.

| Slice | Holds | Why this order |
|---|---|---|
| 1. Foundation | Arguments, the two listeners, the Host and Origin guards, the gate and session cookie, the unlock routes, the body reader and the one error rule, `GET /health`, the 404, the UI bundle and the docs site, the conformance harness and both servers' test daemons | Everything else sits behind the listeners and the gate; the harness is how every later slice is shown to match |
| 2. Feed | `/ws` with its replay, redaction and withheld events, heartbeats through the tracker, the bus tail, the stack state on the socket | The feed is the one long-lived stream and fixes the bus and tracker wiring |
| 3. Reads and small writes | `GET /personality`, the services routes, `POST /control` and the say rules, `/mouth/routing`, `/tools/answer`, injection and its uploads, options, egress, viewers | Request and reply routes over the bus, store and controller |
| 4. Settings | `/config/*`, `/secrets`, `/expressions` and the personality write | Store writes with revisions and etags |
| 5. Stack | The stack routes, the action slot, the build log with its terminal, credential re-delivery | Needs the control crate's stack controller and a terminal emulator (below) |
| 6. Avatar | The relay socket, the renderer page and status, the model store and its streaming upload, the applied view | The two transport-heavy parts (a backpressured socket, an upload answered before its body is read) |
| 7. Recovery | Recovery mode, its listener, its routes and writes, start-up (outbox, daily backup, signals), the exit codes | Needs every route above to answer its recovery-mode form |
| 8. Cutover | `mise run dashboard` starts the Rust binary; the Node server and its dependencies are deleted; the measurement | The last change, so each earlier one is reviewed against a working Node server |

## What Node supplied

**Raw HTTP answers before the body is read.** The model upload answers 400, 408, 413 or 507 on the raw socket with `connection: close`, drains at most 2 s and destroys, and relies on a server with `requestTimeout: 0` so an idle upload ends at its own 30 s rule (DASH-AV-MDL-017 to 024). hyper answers before it has read a body and closes the connection when the response says so, and the port drives the body as a stream it can stop reading. A conformance test per refusal pins the status, the headers, that no further body byte is read after a refusal and that the connection closes.

**WebSocket semantics.** The relay depends on the `ws` library's payload cap closing 1009, its own close code 1008, a send-completion callback and `bufferedAmount` (DASH-AV-AVR-013, -030, -033, -035; DASH-HOST-FEED-016). tungstenite, under axum, has a maximum message size that closes 1009 and no `bufferedAmount`; the port keeps a bounded queue per socket that it owns and measures, which is also what the feed's per-socket backpressure state machine needs. Upgrade refusals (Origin, Host, a full relay) are written before the upgrade as the leaves state.

**URL, header and cookie parsing.** The Host and Origin rules compare URLs the way `new URL` parses them (default port 80 equivalence, `origin: null`, bracketed IPv6) and the gate parses cookies by hand. The port writes these as plain functions with table tests copied from the TypeScript tests, since a general URL library would differ at the edges the specs name.

**The build terminal.** `build-log.ts` feeds Compose's output to a headless `@xterm/headless` terminal (120 columns, 20 rows, 5,000 lines of scrollback) and serialises it with its serialize addon for a `/ws` client that joins late (DASH-HOST-STACK-019, -020). There is no Rust twin of those two packages. The port uses a Rust terminal emulator crate with a screen serialiser (`vt100`), configured to the same size and scrollback, and a differential test replays the control crate's captured Compose output through both and compares what xterm.js shows after replaying each serialisation.

**The bus event schemas.** The dashboard validates what it publishes and reads against zod schemas in `packages/bus/src/events.ts` (`control`, `voice.playing`, `voice.done`, `inject.request`, `chat.message`, `speech.heard`, `vision.summary`, `service.lifecycle`, `tool.answer`, the viewer request and reply, and the avatar frame) that exist only in TypeScript. The crate holds the dashboard's subset as serde types that refuse what zod refuses, with a differential test of the two over a corpus, as the config crate did for its schema. The schemas the other services publish stay zod's alone.

**Process concerns.** The pinned terminal line, the unlock-link CLI's prompt and `--open` are terminal concerns of a Node process. The window opens the page in the app (desktop-app design, "The window"), `--open` is not an argument of the app or of the binary (DESK-PROC-001), and the binary prints the unlock link as a plain line. The pinned, redrawn line stays specified and is deferred (DSRV-DEF-001); `unlock-link.ts`, the CLI that asks a running dashboard for a link, stays TypeScript, since it is a `cohostctl`-style tool that calls `POST /unlock/link`.

**Logging.** The server logs through `tracing` at the `logging.level` the settings give, to standard error and to the log file the TypeScript logger writes, with the same fields, so the owner reads one set of logs.

## Test strategy

Each module has Rust tests ported from the TypeScript tests that exercise it (the control pass's method), written first. A black-box conformance suite sits above them: `node:test` files under `services/dashboard/test/conformance/` that start a server as a child process (the Node server and the Rust server each through a small test daemon that builds its fakes from the same environment: a real Redis, a temporary data directory, a fake voice upstream, a fake Docker on `PATH`), drive it with `fetch` and `ws`, and assert the leaves' observable behavior. While both servers exist the suite runs against both and every assertion must hold on each; after the cutover it runs on the Rust server alone. The suite is ported from the TypeScript Pattern A, B and C tests (real HTTP against an in-process handler, a full service rig, a listener alone) by replacing the injected fakes with the daemon's; tests of internals (the feed's socket state machine, the stack log, the pinned line, the arguments) become Rust unit tests.

## Test plan

Tests cite their specs with `@spec`. A slice writes its tests first.

| Specs | Layer | What the tests do |
|---|---|---|
| DSRV-LAY-001, DSRV-LAY-002 | Rust and `node:test` | The crate's dependency edges (a layout test beside the native-core one) and the library's handle: bound addresses, the LAN page count, stop. |
| DSRV-LAY-003, DSRV-LAY-004, DSRV-PROC-001, DSRV-PROC-002 | Rust integration | The binary's arguments and exit codes, both listeners answering through one handler, the log level and fields, a signal's exit status. |
| DSRV-PAR-001 to DSRV-PAR-004 | Rust and conformance suite | Every route's behavior through a child process against the Node server and the crate; Rust tests of each module's internals ported from the TypeScript tests. |
| DSRV-HTTP-001 to DSRV-HTTP-003, DSRV-WS-001 to DSRV-WS-003 | Conformance suite and Rust | One test per refusal and per socket rule, with raw clients that keep sending after a refusal; the URL and Origin tables copied from the Node tests. |
| DSRV-EVT-001, DSRV-EVT-002 | Rust, differential | The payload corpus through zod and through the serde types; what the crate publishes, read back from Redis. |
| DSRV-TERM-001 | Differential | Captured Compose output through the headless xterm and the Rust terminal, each serialisation replayed into xterm.js and compared. |
| DSRV-GATE-001, DSRV-GATE-002, DSRV-ORD-001, DSRV-CUT-001, DSRV-CUT-002 | Benchmark and layout test | The recorded figures against the binary's; which tasks start which server; the deleted files and dependencies. |

## Measurement

The issue judges the port on memory and start time. The Node dashboard's figures are recorded in this segment's arrow document before the crate's first code lands: the time from the process starting to both listeners bound, and the resident set after the server has been up 10 s with one `/ws` client and the UI's files fetched, each over at least 30 launches (10 for the resident set) on one machine, with the commit. `mise run bench:dashboard` measures the same for the Rust binary and prints both. The crate lands when each of its medians is no greater than the Node server's.

## Cutover

In the last slice `mise run dashboard` starts `cohost-dashboard`; `services/dashboard/src`, its tests that import it, its Dockerfile entries and its `ws` and xterm dependencies are deleted in the same change; the documents and specs that name `node:http`, `ws` or the Node process are reworded to current intent. There is no Node fallback and no flag that selects one (pre-alpha, no compatibility). The UI bundle's build stays: `services/dashboard/ui` and `dist-ui` are unchanged.

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|---|---|---|---|
| Where the intent lives | This one segment, with the leaves staying the source of truth for behavior | A section in each of the eight leaves; rewriting the leaves for Rust | The layout, order, harness, replacements and cutover are the same for every leaf, and the leaves keep to behavior; each slice rewords the leaf text that names Node when it lands. |
| Framework | axum over hyper and tokio | hyper alone; actix-web; warp | The app already runs tokio; axum is thin over hyper, so early responses, body streams and connection control stay reachable, and its WebSocket support is tungstenite, which the relay's own queue sits on. |
| Side by side | No: the Node server serves until the cutover; the harness runs both against the same assertions | Both servers on different ports for the owner to compare; the Rust server behind a flag | A running pair of servers would double every port and store writer; the shared assertions prove the same behavior without it, and pre-alpha has no one to migrate. |
| How parity is shown | A black-box suite run against both servers, plus Rust tests of internals | Rewrite every TypeScript test as a Rust test; run the TypeScript tests unchanged against the Rust server | The existing tests import `../src` and inject fakes, so none can run against another process unchanged; rewriting all of them as Rust loses the check that the two servers agree. |
| Terminal for the build log | A Rust terminal emulator with a serialiser, pinned by a differential replay test | Send the plain log to late joiners and no screen; keep a Node sidecar for the terminal | The late joiner's screen is specified (DASH-HOST-STACK-019, -020) and a sidecar keeps Node on the dashboard's path. |
| Event schemas | The dashboard's subset as serde types, differential-tested against zod | Generate Rust types from zod; read an exported JSON Schema | The subset is about a dozen payloads; the config crate showed a differential test is the check that matters, and no zod-to-Rust generator exists. |
| Rust or TypeScript for the unlock-link CLI | TypeScript | Port it into the binary | It prompts for a hidden token and calls a route; it is a client, not the server. |

## Open Questions & Future Decisions

1. The terminal crate (`vt100` here) is chosen before a spike; if its serialisation cannot be made to replay to the same screen for Compose's output, the slice returns with the alternatives (another crate, or the plain log for late joiners with the leaf specs amended).
2. Whether the Rust binary and the app share one log file with the TypeScript services' logger or write their own; the rule above (same file and fields) is the starting point and the foundation slice confirms it against the logger.
3. The pinned unlock line (DASH-SHELL-UNL-009 to -013) is deferred to after the cutover; the owner decides whether the app's headless mode needs it.
4. The conformance suite's fake Docker is a script on `PATH`; whether the stack slice needs a richer fake (Compose's progress stream) is decided in that slice.

## References

- Issue #417 (the second of three epics for the desktop app, #365); the dashboard segment and its leaves ([dashboard](../dashboard/dashboard-design.md)); [native-core](../native-core/native-core-design.md); [desktop-app](../desktop-app/desktop-app-design.md); HLD Native layer, tenets 11 and 12.
- `services/dashboard/src` (the server being ported), `services/dashboard/test` (the tests the harness and the Rust tests port), `services/dashboard/ui` and `dist-ui` (unchanged), `packages/bus/src/events.ts` (the schemas).
