# Arrow: dashboard-server

The dashboard's HTTP server, gate, feed, avatar relay and config recovery mode as the Rust library `cohost-dashboard`, which the desktop app links and which has no executable of its own. It is the second of three epics for the desktop app (#365): the native-core crates (#416), this server (#417), then the app.

## Status

**PARTIAL** — 405 specs: 401 implemented (retired numbers among them), 2 gaps, 2 deferred.

Built, in `crates/cohost-dashboard`: every route, on both listeners and in config recovery mode; the bus event schemas, the `/ws` feed, the avatar relay, the stack service with its actions, build log and credentials re-delivery, the settings, config and secret writes, the model store, the start path with its location guard and the shutdown. The crate is a library that defines no executable (DSRV-LAY-001); the one program that starts the server is the desktop app's windowless binary `cohost` (`crates/cohost-desktop/src/main.rs`), which `mise run app` starts as the AppImage built with the window; the conformance suite, the benchmark and `mise run test:live` run its windowless build (DSRV-ORD-001 to -004). The conformance suite starts the program alone and holds each answer to the checked-in recorded files (`mise run test:conformance`, run by CI; `--bless` rewrites the files from the binary and is refused in CI, DSRV-PAR-010 to DSRV-PAR-023); a body that is a repository file or a generated schema or manifest is recorded as a token naming it, so the files do not change with a build. The crate's address rules and the app's argument parser are held to one recorded table of cases (DSRV-CUT-005, DSRV-CUT-008).

Open (the `[ ]` specs): DSRV-GATE-001 and -002 (the record is below and the script's unit tests hold its reading and comparison; see the owner notes). `services/dashboard/src` holds no file, the dashboard package has no runtime dependency (`ws` and xterm are development dependencies of its tests and of the page) and none on `@cohost/control`, and no task asks a running server for an unlock link (DSRV-CUT-001). Built in slice 10: the start run again after a restore or an import in normal mode, which stops normal operation through the handle's stop phases, a running helper with it, runs the start again from the store's check with the same owner key and tells the caller of the mode it enters, `Run` and `until_shutdown` in `start.rs`, DSRV-START-024 and DSRV-HLP-006; the store routes, which call the server's one store on the blocking pool, run to their end and carry the three shown values in one body each, DSRV-OWN-004 and -005; the notices of setup mode and of a start run again, DSRV-EMB-026; `POST /access/token`, after which the gate drops the replaced session key and the remembered bearers before it answers, DSRV-OWN-006; the owner key made once by the start and handed to each mode, the local peer judged from the socket's two addresses, the one classification of a request with its three tiers, an app link in every mode and its redemption, DSRV-OWN-001 to -003 and DSRV-EMB-023, -025; setup mode's handler on the listener kind of recovery mode, the start that runs it while a usable store holds no verifier and tells its caller of it, DSRV-SETUP-001, DSRV-START-002, -003, -025; and recovery with the owner key and no notice sink, DSRV-RCV-001, -005; and the conformance suite and UI tests reading the manifest from `build/native/control.manifest.json`, DSRV-PAR-021. Built in slice 9, the app as the one operator surface: the desktop audio helper in `helpers.rs` (the helpers as an optional part of the options, the program's location and its test-run guard, the real runner that the binary alone builds, the store reads at each start, the stop before the bus at shutdown and the kill on a dropped handle, DSRV-HLP-001 to -006; the helper routes on the full-surface listener in normal mode only, DSRV-RTE-119) and the latency route, which reads the history through the control crate's bus link on the server's connection and lays nothing out itself, DSRV-RTE-118. Built: the embedding surface (the handler for the paths under `/app/` and the rules around it, DSRV-EMB-003 to -005, -011 to -013, -019, -020; the unlock line withheld and asked for, every listener that did not bind reported, the notices of recovery mode, the signal that ended the run, the stored port and the data directory: DSRV-EMB-001, -002, -006 to -010, -014 to -018); the library with no binary and the app's binary as the one program that starts the server (DSRV-LAY-001, DSRV-LAY-002, DSRV-ORD-001 to -004, DSRV-CUT-002, DSRV-CUT-008, DSRV-PAR-005); and the arm and its guards (DSRV-LOC-007, -010, -011, -021, -022). Deferred: DSRV-PROC-010 (whether a shutdown waits for a credentials delivery) and DSRV-DEF-001 (the pinned and redrawn unlock line, DASH-SHELL-UNL-009 to -013).

Server leaf specs are held by DSRV-PAR-003: every one marked `[x]` and not retired is cited by an `@spec` annotation in a crate test or a TypeScript test under `services/dashboard/test`, except DASH-SRV-DOCS-013 to -016 (the content of documentation pages) and DASH-AV-BUILD-011 (a rule of the renderer page), which `packages/config/test/spec-test-notes.test.ts` lists by id. The same test holds every `<!-- test: -->` note of the dashboard segments to files that exist and cite their id. The server leaves that stay outside the crate: the page's behavior (its tests are under `test/ui`), the build tooling and the docs site; DASH-SHELL-UNL-009 to -013 are deferred by DSRV-DEF-001.

The leaf specs' `<!-- test: -->` notes name the crate's test files (`crates/cohost-dashboard/tests/*.rs`) for every behavior of the server, and the TypeScript tests that remain: the page's tests under `test/ui`, the conformance suite and the golden-file tests.

## Orientation

- Design: [dashboard-server-design.md](../intent/dashboard-server/dashboard-server-design.md), with the HLD's Native layer and tenets 11 and 12.
- Cross-segment edges: the behavior is the dashboard leaves' (`DASH-SRV`, `DASH-HOST`, `DASH-SET`, `DASH-VIEWERS`, `DASH-SAY`, `DASH-AV`, `DASH-BODY`, `DASH-SHELL-UNL`) and module-contract's (MOD-TEST-002 to MOD-TEST-006), which the crate has to meet; the bearer check is settings-store's (STORE-TOK-003, STORE-TOK-006), the credentials re-delivery is settings-store's STORE-DLV-005, the logging rules are config's (CFG-LOG), the crates it links are native-core's (`cohost-config`, `cohost-store`, `cohost-control`, `cohost-bus`; native-core's control facade swap follows this segment's cutover), and the app that runs it is desktop-app's.
- This segment owns the layout, the order of the slices, the conformance suite, what the crate supplies itself (the pieces a Rust server has to write), the measurement and the cutover.
- The measurement record (DSRV-GATE-001, DSRV-GATE-002): the previous TypeScript server's recorded baseline as `mise run bench:dashboard` measures it, with the binary's figures beside it, taken on one machine in one session at commit `a100dd47`: AMD Ryzen 9 9950X (16 cores, 32 threads) under WSL2 on Linux 6.18, Node 24.18.0 for the baseline, the binary built with `cargo build --release -p cohost-dashboard` and measured with `--cmd target/release/cohost-dashboard`. Each figure is 30 start-time launches after 3 not counted and 10 resident-set launches, one launch at a time, and every launch is confined to a temporary workspace with an inert `docker` on a `PATH` of its own and a `REDIS_URL` that reaches nothing (the script's header). The baseline columns are what `--compare` judges the binary against:

  | Figure | Baseline median | Baseline 95th percentile | Binary median | Binary 95th percentile | Runs |
  |---|---|---|---|---|---|
  | Process start to both listeners accepting connections | 192.1 ms | 217.7 ms | 11.4 ms | 12.1 ms | 30 |
  | Resident set after the server has been up 10 s with the UI's files fetched and one `/ws` client connected | 115.5 MiB | 115.9 MiB | 14.6 MiB | 15.0 MiB | 10 |

  The binary's medians and 95th percentiles are below the baseline's.

  The benchmark is `mise run bench:dashboard` (`scripts/dev/dashboard-bench.ts`); `--cmd <program>`, with `--cmd-arg <argument>` once for each of its arguments, measures another build, and with `--compare` it reads the baseline columns of the rows above (`scripts/dev/dashboard-bench-record.ts`) and exits 1 when a median or a 95th percentile of the measured server, to the one decimal place the rows hold, is greater than its row (DSRV-GATE-002). It refuses, with exit 2, fewer than 30 start-time launches or 10 resident-set launches, and a comparison at a settle time other than 10 s. `services/dashboard/test/dashboard-bench.test.ts` holds the reading of the rows and the comparison, with these figures.

## References

### HLD
- docs/high-level-design.md (Segments table, platform: dashboard-server; Native layer; tenets 11 and 12)

### LLD
- docs/intent/dashboard-server/dashboard-server-design.md

### EARS
- docs/intent/dashboard-server/dashboard-server-specs.md (405 specs, prefix `DSRV`: 401 `[x]`, 2 `[ ]`, 2 `[D]`)

### Tests
- crates/cohost-dashboard/tests/, one file per module or route group: `access`, `applied`, `avatar_frames`, `body`, `build_log`, `callsite_interest`, `config`, `deliver`, `docs`, `embedding` (the embedding surface over the library's start), `embedding_signals` (the real SIGINT and SIGTERM, one at a time), `events`, `feed`, `files`, `guards`, `handle`, `heartbeat`, `http_parser` (what hyper's parser decides, on each listener), `inject`, `js`, `latency` (the latency route over the in-memory bus), `listener_limits` (the 60 s and 300 s limits of the LAN and recovery listeners, on the paused tokio clock), `listeners`, `locations`, `logging`, `model_routes`, `model_upload`, `models`, `process_log`, `publish`, `reads`, `recovery` (the recovery handler over a store broken four ways), `recovery_listener`, `recovery_review`, `recovery_routes` (the three `/recovery` routes of normal mode), `redis_bus` (skips without a Redis, runs in CI), `relay`, `relay_socket`, `routes`, `secrets`, `settings`, `setup` (the setup handler over a store with no control token), `sources` (what the crate's sources read, and through which module), `stack`, `stack_actions`, `stack_log_route`, `stack_record`, `stack_record_log`, `start`, `terminal`, `terminal_golden`, `unlock_link_cases`, `upstreams`, `urls`, `viewers`, `writes`, `ws`. `common/` holds the raw HTTP client, the fixtures, the fake bus and clock, `fake_upstream.rs` and `BusyWaits` (the recorder of a save's waits on a busy store); `recovery_site/` is the recovery rig; `golden/` holds the recorded corpora (the logger's lines and log-file scenarios, the event schemas and their fingerprints and the avatar-frame corpus, the JavaScript whitespace table, the model head cases, the build terminal's frames, the unlock-link cases) and the scripts that regenerate them.
- services/dashboard/test/ (the TypeScript tests that remain): `event-schemas-golden.test.ts` and `logging-golden.test.ts` regenerate the corpora and fail when a committed file differs; `build-terminal-golden.test.ts` replays the recorded terminal serialisations into headless xterm.js (DSRV-TERM-001, -007); `conformance-record.test.ts` (the recorder, the recorded files' format and contents, the Redis cases' independence of them); `unlock_link_cases.rs`, a crate test, holds the table of `golden/unlock-link-cases.json` (DSRV-CUT-005); `dashboard-bench.test.ts` (the measurement's reading and comparison); `dev-proxy.test.ts`, `docs-script.test.ts` and `root-scripts.test.ts` (the UI dev proxy and the `mise.toml` tasks); `live-stack.e2e.ts` (the Docker end-to-end test of `mise run test:live`, marked todo until the owner decides how it starts the dashboard, MOD-TEST-007); and the 65 page tests under `ui/`.
- services/dashboard/test/conformance/ (`daemon.ts`, `http.ts`, `suite.ts`, `recorded.ts` with the checked-in answers under `recorded/`, `redis.ts`, `projections.ts`, `feed-client.ts`, `relay-client.ts`, `models-files.ts`, `store-raw.ts` and the cases `basics`, `bind`, `body`, `config`, `docs`, `feed`, `feed-redis`, `guards`, `inject`, `lan`, `listeners`, `models`, `models-upload`, `open`, `reads`, `recovery`, `recovery-routes`, `relay`, `route-matrix`, `secrets`, `settings`, `setup`, `stack-actions`, `static`, `unlock`, `upstreams`, `viewers`, `writes`): black-box cases that start the binary as a child process and hold each answer to the recorded files. The cases that need a Redis run only where `COHOST_CONFORMANCE_REDIS_URL` names one, as CI does.
- packages/config/test/dashboard-server-layout.test.ts (DSRV-LAY-001, DSRV-ORD-001) and packages/config/test/spec-test-notes.test.ts (DSRV-PAR-001, DSRV-PAR-003, DSRV-PAR-004).

### Code
- crates/cohost-dashboard/src/: the entry points `lib.rs`, `server.rs` (`start`, which returns a handle), `start.rs` (`start_dashboard`, setup mode's run and recovery mode's, the shutdown), `embed.rs` (what the app that embeds the library is offered: the unlock link on request, the failure and notice types, the signal, the stored port and the data directory) and `programs.rs` (the arguments, the `PATH` lookup and the detached start of a browser opener that the app's `main` hands its library); the listeners and guards (`listeners.rs`, `guards.rs`, `args.rs` (the host and advanced values and the host rule), `access.rs`, `locations.rs` (the arm, the guard and the locations and bus the app's `main` names from the environment)); the request path (`routes.rs`, `body.rs`, `files.rs`, `reads.rs`, `writes.rs`, `inject.rs`, `uploads.rs`, `viewers.rs`, `proxy.rs`, `upstream.rs`, `urls.rs`, `publish.rs`, `js.rs`); the settings routes (`settings.rs`, `config.rs`, `secrets.rs`, `storewrite.rs`); the avatar (`models.rs`, `applied.rs`, `avatar.rs`, `model_routes.rs`, `relay.rs`, `relay_ws.rs`, `avatar_frames.rs`); the feed (`ws.rs`, `bus.rs`, `heartbeat.rs`, `feed/`, `events/`: the event schemas as data, their interpreter, JavaScript's JSON and the stream entry); the stack (`stack.rs`, `stack_routes.rs`, `stack_record.rs`, `build_log.rs`, `terminal.rs`, `deliver.rs`); recovery mode (`recovery.rs`, `recovery_routes.rs`, `setup.rs`); and the logging sink (`logging/`).

## Route table

Every request the server answers specially, in its dispatch order: the routes of `routes.rs` and the handlers it calls, the LAN handler and upgrade handler of `listeners.rs` and recovery mode's handler (`recovery.rs`). `route-matrix.test.ts` holds the binary to the recorded answers on all of them (DSRV-PAR-001): every path below, its near misses (a trailing slash, a sub-path, a prefix, a query string, a `%2F` or `%2e` form, a `//` prefix, capitals) and each path with a `?dryRun=1` query, with GET, HEAD, POST, PUT, DELETE, PATCH and OPTIONS, on the full surface, on the LAN listener and in recovery mode, with and without the control token.

The matrix does not send `POST` or `PUT` with the control token, and it has no case for the accepted answer of `POST /stack/<action>`, the 200 and the 409 busy of `POST /services/<id>/<action>`, or `GET /stack/log` with a build log: the suite's fake `docker` answers only as a stopped daemon. The crate's tests cover them (the design's test plan names the files).

| # | Request | Listener | Gate | Handler |
|---|---|---|---|---|
| 1 | `GET /` | F, L (L redirects to `/?sink=1` without a `sink` parameter) | none | `files::handle_ui` |
| 2 | `GET`, `HEAD /assets/*`, `/favicon.svg` | F, L | none | `files::handle_ui` |
| 3 | `GET`, `HEAD /avatar` | F, L | none | `files::handle_avatar_page` |
| 4 | `GET /avatar/renderer` | F | none | `relay_ws::handle_renderer` |
| 5 | `GET`, `HEAD /cohost`, `/cohost/*` | F | none | `files::handle_docs` |
| 6 | `GET /unlock?n=` (an app link from a local peer sets the owner cookie) | F | none | `access::handle_unlock` |
| 7 | `POST /unlock/link` | F | Gate, JSON 401 | `access::handle_unlock` |
| 8 | `POST /unlock/forget` (expires the session cookie and the owner cookie) | F | none | `access::handle_unlock` |
| 9 | `GET /audio/*` | F, L | none | `proxy::handle_proxies` |
| 10 | `GET`, `POST /viewers`, `/viewers/*` (every method gated) | F | Gate | `viewers::handle_viewers` |
| 11 | `GET /avatar/expressions` | F | none | `settings::handle_settings` |
| 12 | `PUT /avatar/expressions` | F | Gate | `settings::handle_settings` |
| 13 | `GET`, `HEAD /avatar/model` | F, L | none | `model_routes::handle_models` |
| 14 | `GET /avatar/models` | F | none | `model_routes::handle_models` |
| 15 | `POST /avatar/models` | F | Gate | `model_routes::upload` |
| 16 | `GET`, `HEAD /avatar/models/<name>` | F | none | `model_routes::handle_models` |
| 17 | `DELETE /avatar/models/<name>` | F | Gate | `model_routes::handle_models` |
| 18 | `POST /tools/answer` | F | Gate, JSON 401 | `writes::handle_writes` |
| 19 | `POST /inject/text` | F | Gate | `inject::handle_inject` |
| 20 | `POST /inject/event` | F | Gate | `inject::handle_inject` |
| 21 | `POST /inject/image` | F | Gate | `inject::handle_inject` |
| 22 | `POST /inject/audio` | F | Gate | `inject::handle_inject` |
| 23 | `POST /mouth/routing` | F | Gate | `writes::handle_writes` |
| 24 | `PUT /secrets`, `PUT /secrets/<path>` | F | Gate, JSON 401 | `secrets::handle_secrets` |
| 25 | `GET /options/voices` | F | none | `proxy::handle_proxies` |
| 26 | `GET /options/models` | F | none | `proxy::handle_proxies` |
| 27 | `GET /egress` | F | none | `reads::handle_reads` |
| 28 | `GET /recovery` | F | none | `recovery_routes::handle_recovery` (DSRV-RTE-113, -116) |
| 29 | `POST /recovery/key-confirmed` | F | Gate, JSON 401 | `recovery_routes::handle_recovery` (DSRV-RTE-114, -116) |
| 30 | `POST /recovery/<text>` (any other, `/recovery/` included) | F | none | `recovery_routes::handle_recovery` (DSRV-RTE-115) |
| 31 | `GET /config/schema` | F | none | `config::handle_config` |
| 32 | `GET /config/<section>` | F | none | `config::handle_config` |
| 33 | `PUT /config/<section>` | F | Gate | `config::handle_config` |
| 34 | `GET /services` | F | none | `reads::handle_reads` |
| 35 | `GET /services/manifest` | F | none | `reads::handle_reads` |
| 36 | `GET /services/control` | F | none | `reads::handle_reads` |
| 37 | `POST /services/<id>/(start|stop|restart)` | F | Gate | `stack_routes::handle_stack` |
| 38 | `GET /stack` | F | none | `reads::handle_reads` |
| 39 | `GET /stack/log` | F | Gate, JSON 401 | `stack_routes::handle_stack` |
| 40 | `POST /stack/(launch|rebuild|stop|restart|consolidate)` | F | Gate | `stack_routes::handle_stack` |
| 41 | `GET /personality` | F | none | `reads::handle_reads` |
| 42 | `PUT /personality` | F | Gate | `settings::handle_settings` |
| 43 | `POST /control` | F | Gate | `writes::handle_writes` |
| 44 | `POST /sink` | F, L | none | `writes::handle_writes` (the words after `SyntaxError: `, DSRV-RTE-012) |
| 45 | any method `/health` | F, L | none | `routes::route` |
| 46 | any other request: 404 `not found` | F, L | none | `routes::route` |
| 47 | upgrade `/ws` | F, L | Origin and Host guards | `ws::accept` |
| 48 | upgrade `/avatar/ws` | F, L | Origin and Host guards | `relay_ws::accept` |
| 49 | upgrade any other path: 400 | F, L | Origin and Host guards | `listeners.rs` |
| 50 | the LAN allow-list, its 404 and the `/` redirect | L | Origin guard | `listeners.rs` |
| 51 | recovery mode: UI, `/health`, `GET /services/control`, unlock, `PUT /secrets/*`, `GET /recovery`, `POST /stack/stop`, the other stack and lifecycle posts, `POST /recovery/<op>`, 503 for the rest | recovery listener | Gate | `recovery.rs` (DSRV-RCV-001 to -011) |
| 52 | `POST /stack/(reembed|reflect)` | F | Gate | `stack_routes::handle_stack` (DSRV-STK-039, -040) |
| 53 | `GET /latency` | F | none | `reads::handle_reads` (DSRV-RTE-118) |
| 54 | `GET /helpers`, `POST /helpers/<id>/(start|stop)` | F | none for the read, Gate for the posts | `helpers.rs` (DSRV-RTE-119, DSRV-HLP-001 to -006) |
| 55 | setup mode: UI, `/health`, `GET /services/control`, `/app/*`, `GET /unlock` (app links), `POST /unlock/forget`, `GET /setup`, `GET /recovery`, `POST /recovery/key-confirmed`, the 503 | setup listener | none (`POST /recovery/key-confirmed`: Gate, which only the owner session passes) | setup handler (DSRV-SETUP-001; DASH-HOST-SETUP-002, -003) |
| 56 | `POST /setup/token`, `POST /setup/finish` | setup listener; F and recovery answer the owner 409 | owner session only | setup handler, `setup.rs` (DASH-HOST-SETUP-004, -005) |
| 57 | `POST /access/token` | F, recovery (`invalid-settings`) | bearer or owner session, never a session cookie alone | `store_routes.rs` (DASH-SHELL-ACC-013, DSRV-OWN-006) |
| 58 | `GET /store` | F | none | `store_routes.rs` (DASH-SET-STORE-001) |
| 59 | `POST /store/(backups|restore|export|import|reset-credentials)` | F | Gate | `store_routes.rs` (DASH-SET-STORE-002 to -005, -011; DSRV-START-024) |
| 60 | `GET /store/listener-key` | F | Gate | `store_routes.rs` (DASH-SET-STORE-012) |
| 61 | `GET /store/recovery-key` | F, setup listener, recovery (`invalid-settings`) | owner session only | `store_routes.rs`, `setup.rs`, `recovery.rs` (DASH-SET-STORE-008) |
| 62 | `POST /store/rotate-key` | F | owner session only | `store_routes.rs` (DASH-SET-STORE-010) |

Where two patterns could both match a request, the paths of rows 28 to 30 are named by no other route, so the crate tries them first (DSRV-RTE-114), and the rest differ in method or in path. The order of `routes::route` is the UI, the avatar page, the renderer's status, the docs, the unlock routes, the read routes, the proxies, the write routes, injection, the settings routes, the secrets, the config routes, the model upload, the stack routes, the viewers, the model routes, `/health` and the 404. The dispatch order is not checked route by route; the matrix checks the answers.

## Architecture

**Purpose:** give the dashboard one Rust server that the desktop app links, with its behavior held to recorded answers by a black-box suite run against the app's windowless build.

**Key components:** the library and what it offers the app (the unlock line withheld, a fresh link, the `/app/` handler, bind failures, recovery mode changes, the ending signal, the read-only port), the two listeners and one handler, the route groups in their order, what the crate supplies itself (raw early answers, request timeouts, WebSocket queues, URL rules, the build terminal, the event schemas, the logging sink), the bearer check through the store's checker, the standalone unlock-link CLI, the conformance suite, the measurement.

## Edges of the binary and its libraries

Each is a spec line of its own or a decision in the design. The HTTP parser is hyper's and the WebSocket handshake and frames are tungstenite's, on the full-surface, LAN and recovery listeners alike; `tests/http_parser.rs` and `tests/ws.rs` hold each case (DSRV-HTTP-006).

- **Framing and the connection.** A body past its route's cap, and any answer written before the request's body has arrived whole, close the connection after a bounded discard of 5 s or 1 MiB (DSRV-HTTP-008, -009, DSRV-RTE-102); a body that arrived with its head counts as arrived and the connection is kept.
  - **Header size and count.** A request line, header lines and closing blank line of up to 16 KiB together (16,384 bytes) are served and one byte more is a bodiless 431 with `connection: close`; the same 431 answers a header value or a target of 64 KiB or 1 MiB. The server caps no number of connections, so a client holding connections open makes it buffer about 16 KiB and one read for each. 100 header lines are served and 101 are a 431.
  - **Methods and targets.** A method that is not a known one (`FOO`, `get`, `M-SEARCH-X`) is given to the handler; one with a space in it is a 400. A target holding a space, a tab, a control byte, a byte over 127 or a NUL is a 400 before the handler, as is one holding `<`, `>` or a backtick; `|`, braces, `\`, `#`, `^` and `%zz` are served.
  - **Framing on a kept connection.** A request with both `content-length` and `transfer-encoding: chunked`, in either order, is read as chunked and answered with `connection: close`, so the next request is never read as the first's body (RFC 9112 section 6.1). A request with two `content-length` headers of different values, one holding a list (`3, 5`) or one that is not a number is a 400; two equal `content-length` headers are one length, served with the connection kept. A `transfer-encoding` whose last coding is not chunked (`chunked, identity`, `xchunked`, `gzip`) is a 400; `identity, chunked` is served. A header line ended by a line feed alone is served with the connection kept; a space before a header's colon and a folded header line are a 400. An absolute-form target is the handler's target as written, whatever the `Host` header says, and the Host rules judge the header; one with no `Host` is a 400.
  - **HTTP/1.0.** A request is answered with an `HTTP/1.0` status line and no `connection` header, and the connection is closed; one that sends `connection: keep-alive` is kept and answered `connection: keep-alive`. A body of no known size has neither framing header and ends at the close.
  - **Response framing.** A short answer whose size is known has `content-length` and one whose size is not is chunked.
- **The WebSocket handshake and frames.** A handshake the library refuses is answered with the library's text, content type `text/plain; charset=utf-8` and the connection kept (`` `Upgrade` header did not include 'websocket' ``, `` `Sec-WebSocket-Key` header missing ``, `` `Sec-WebSocket-Version` header did not include '13' ``, 405 `` Request method must be `GET` ``); a key that is not 16 bytes in base64 is accepted; no subprotocol is chosen; a close frame is answered with its own code and reason (`tests/ws.rs`, DSRV-HTTP-006). A message on `/ws` or a frame is limited by the library (64 MiB and 16 MiB, closing with 1009 above); no test sends a message that large.

## Held by the app's windowless binary

DSRV-PROC-009, DSRV-PROC-011, DSRV-LOC-004, DSRV-LOC-015, DSRV-RTE-040, DSRV-RTE-041, DSRV-STK-006, DSRV-PAR-010, DSRV-PAR-013, DSRV-PAR-017, DSRV-PAR-018 and DSRV-PAR-023 are held by the app's windowless binary `cohost`: the conformance suite runs it alone against the recorded files, and `crates/cohost-desktop/tests/binary.rs` runs it over real processes under the test environment (the locations from `COHOST_TEST_ROOT`, the bus from `REDIS_URL`, the refusal of a stack outside the temporary directory, a signal's shutdown with a command still running). The binary answers what the standalone binary did, except where the desktop-app specs say otherwise: the unlock line is the app's (DESK-HEAD-008), one warning on standard error and in the log says the build has no window (DESK-HEAD-001), a signal ends it with 128 plus the signal's number (DESK-PROC-010), each listener that did not bind is a `fatal` line and a line on standard error (DESK-PROC-004), a bad argument is the app's usage text with status 2 (DESK-PROC-001), and the full surface answers the app's paths under `/app/` (DSRV-EMB-003).

## Owed to other segments

Lines outside this segment that still describe the dashboard as a program of its own:

- DASH-SRV-CTRL-002 and DASH-SRV-HTTP-016, which have the dashboard exit with status 1; the library reports the failure and the app exits (DESK-PROC-018).
- The docs page that lists the routes outside the gate (DASH-SRV-DOCS-016), which names `POST /sink`, `GET /unlock` and `POST /unlock/forget` as the exceptions.

## Behavior the specs state against the JavaScript the page and tools share

Each is a spec line of its own or a decision in the design.

- **JSON.** A body nested more than 512 levels is refused as a body `JSON.parse` refuses on the routes that read JSON (DSRV-EVT-014, DSRV-RTE-017, -072, -078). Where an error text comes from `JSON.parse` or zod, the status, content type and prefix are the recorded ones and the rest is the crate's own (`SyntaxError: `, `TypeError: `, `bad outputs: `, DSRV-RTE-012 to -018).
- **Upstreams.** `https` upstreams are unreachable, and an unusable address is one warning at start (DSRV-UP-002, -012); a redirect from the voice service is passed on, not followed (DSRV-UP-003); at most 16 audio fetches run at once across both listeners, and an audio reply over 64 MiB or not whole in 30 s is a 500 (DSRV-UP-005, -006, -011).
- **Models.** A model file that changes length after its headers are sent ends the body in a cut connection when shorter and is sent to the declared length when longer (DSRV-RTE-097, -098); a head judgement that would throw is a 400 (DSRV-RTE-106); the upload's idle timer times only the wait for the next body frame (DSRV-RTE-107); an errno the crate has no name for is `the write failed` (DSRV-RTE-102 to -107).
- **Stack.** A server with no stack answers its action routes 503 (DSRV-STK-014); a lock that cannot be taken is a 500 with the error's text (DSRV-STK-012); a panic of a lifecycle request's work is a 500 and a panic of a stack action's work is its failed result; the isolation overrides of one container are read in sorted order; the observe-scope read of the `stack` section uses the store the server holds open, with the busy retries. After a reflect that ended `ok`, a store error or a panic while the outbox is applied is logged at `warn`, and the action's `last` stays `ok` with `personality: "kept"`. A lifecycle lock that cannot be taken at all skips a credentials re-delivery run and logs one warning; a server stopped before the feed's seed completed makes no first re-delivery.
- **Terminal.** The build terminal is vt100 with the crate's own serialiser, held to xterm.js by a differential test; a wide character that wraps from the last column is not marked wrapped, attributes beyond those the serialiser writes are not kept, bold and dim are exclusive, a colon-form SGR parameter is ignored and a palette index above 255 ends the reading of its sequence (DSRV-TERM-007 to -011); a snapshot that would pass half of the feed's queue is the 20 screen rows alone (DSRV-TERM-008). The progress throttle's window ignores a late task of an earlier one (DSRV-STK-025).
- **Avatar frames.** The frame reader's task ends a retry wait the moment it is stopped, and a panic in a handler is caught and logged with the id of the batch's last entry (DSRV-WS-020 to -028).
- **Secrets.** A body nested more than 512 levels is the shape-error 400 (DSRV-RTE-072). The scrub of a submitted value does not catch its escaped form and blanks a one-character value everywhere in a text.
- **Recovery mode.** A body nested more than 512 levels is "the body is not a JSON object"; a list index above 100,000 in a `set` of a list entry is refused; the recovery key notice goes to the injected `NoticeSink`.
- **Start and stop.** A signal ends a normal run after the shutdown phases, and the library tells its caller which signal it was (DSRV-EMB-009), the app's exit status for it being DESK-PROC-010's and for a failed start DESK-PROC-004's and DESK-PROC-018's; a signal before the start's next phase, or during recovery mode, ends the start with the signal reported and no status (DSRV-PROC-012, DSRV-START-010), and a start that fails ends with a failure reported to the caller (DSRV-PROC-004, -013); a lifecycle action or credentials delivery running at shutdown is not waited for, and its child keeps running because the binary ends with `std::process::exit` (DSRV-PROC-003, -009); the heartbeat, teardown and bus phases of the shutdown are bounded at 2, 5 and 2 seconds; a panic that reaches the entry ends the process with status 1 after the sink logs it, but a panic in a spawned task ends that task alone; a store that cannot be checked or opened is a `fatal` line and a failure reported to the caller.
- **Log lines.** The log lines are stated by the sink's specs and config's (CFG-LOG): each has the text, level and fields those lines state. Four failures cannot happen in Rust and have no line: `feed failed to start` (the feed's start cannot fail), `request handler failed` (a handler's failure is an answer), and `stack-log listener failed` and `stack-log snapshot receiver failed` (a listener is a function that cannot throw). Config recovery mode logs none of the control setup's start lines.
- **Test runs.** The start refuses, with a `fatal` line and a failure reported to the caller, every location not named and not under the system's temporary directory, and an unnamed bus, in a test run (every process but the app's binary, and that binary with `COHOST_TEST_ENV` set); no test touches the developer's settings, key file, `data/` or Docker (DSRV-LOC-001 to -020).

## Test map

Which crate test file cites which leaf segments, by the `@spec` annotations it holds (the count is the number of distinct ids). The leaf specs' own `<!-- test: -->` notes are the per-spec map, and `spec-test-notes.test.ts` holds them to it.

| Crate test file | Leaf segments it cites (specs) |
|---|---|
| `access.rs` | `DASH-SHELL-OWN` (6), `DASH-SHELL-UNL` (7), `DASH-SRV-CTRL` (2), `DASH-SRV-HTTP` (1), `DSRV-EMB` (2), `DSRV-LAY` (1), `DSRV-OWN` (2), `STORE-TOK` (4) |
| `app_routes.rs` | `DASH-HOST-RCV` (1), `DASH-SRV-CTRL` (1), `DSRV-EMB` (10), `DSRV-RTE` (1) |
| `applied.rs` | `DASH-AV-AVR` (5), `DASH-AV-MDL` (2), `DSRV-RTE` (5) |
| `avatar_frames.rs` | `DSRV-EVT` (1), `DSRV-RTE` (1), `DSRV-WS` (9) |
| `body.rs` | `DASH-SHELL-UNL` (1), `DASH-SRV-HTTP` (4), `DSRV-HTTP` (1), `DSRV-LAY` (1) |
| `build_log.rs` | `DASH-HOST-STACK` (1) |
| `callsite_interest.rs` | `DSRV-START` (2) |
| `config.rs` | `DASH-AV-AVR` (2), `DASH-AV-MDL` (2), `DASH-SET` (2), `DASH-SRV-CTRL` (1), `DSRV-RTE` (20), `MOD-CFG` (20) |
| `deliver.rs` | `DASH-HOST-STACK` (1), `DASH-SRV-HTTP` (1), `DSRV-STK` (14), `STORE-DLV` (1) |
| `docs.rs` | `DASH-SRV-DOCS` (11) |
| `embedding.rs` | `DASH-HOST-SETUP` (2), `DASH-SHELL-OWN` (4), `DSRV-EMB` (19), `DSRV-OWN` (1), `DSRV-PROC` (2), `DSRV-RTE` (1), `DSRV-START` (3) |
| `embedding_signals.rs` | `DASH-HOST-SETUP` (1), `DSRV-EMB` (2), `DSRV-PROC` (1), `DSRV-START` (2) |
| `events.rs` | `DSRV-EVT` (14), `MOD-TEST` (1) |
| `feed.rs` | `DASH-HOST-FEED` (5), `DASH-SET-FEED` (2), `DASH-SRV-FEED` (10), `DASH-SRV-HTTP` (1), `DSRV-FEED` (5), `DSRV-RTE` (1), `DSRV-STK` (1), `DSRV-WS` (4) |
| `files.rs` | `DASH-SRV-BUILD` (4), `DASH-SRV-HTTP` (2) |
| `guards.rs` | `CTRL-CONFIG` (1), `DASH-HOST` (5), `DASH-SRV-HTTP` (1), `DSRV-HTTP` (1) |
| `handle.rs` | `DASH-AV-AVR` (1), `DASH-AV-MDL` (1), `DASH-HOST` (4), `DASH-SHELL-UNL` (3), `DASH-SRV-CTRL` (1), `DASH-SRV-HTTP` (1), `DSRV-DEF` (1), `DSRV-LAY` (1), `DSRV-RTE` (3) |
| `heartbeat.rs` | `DASH-SRV-HEALTH` (1), `DSRV-EVT` (1), `DSRV-HB` (7) |
| `http_parser.rs` | `DSRV-HTTP` (1) |
| `inject.rs` | `DASH-HOST` (1), `DASH-SRV-CTRL` (1), `DASH-SRV-HTTP` (1), `DASH-SRV-INJ` (11), `DASH-SRV-UPL` (3), `DSRV-EVT` (1), `DSRV-HTTP` (2), `DSRV-RTE` (13), `MOD-MAN` (1), `MOD-TEST` (5) |
| `js.rs` | `DSRV-JS` (2), `DSRV-RTE` (1) |
| `latency.rs` | `DASH-SRV-HTTP` (3), `DSRV-RTE` (1) |
| `listener_limits.rs` | `DSRV-HTTP` (1), `DSRV-WS` (1) |
| `listeners.rs` | `DASH-HOST` (10), `DASH-HOST-STACK` (1), `DASH-SRV-DOCS` (1), `DASH-SRV-HTTP` (5), `DSRV-HTTP` (5), `DSRV-LAY` (2), `DSRV-WS` (1) |
| `locations.rs` | `DSRV-LOC` (16) |
| `logging.rs` | `CFG-LOG` (20), `DSRV-PROC` (1), `DSRV-START` (1) |
| `model_routes.rs` | `DASH-AV-AVP` (2), `DASH-AV-AVR` (1), `DASH-AV-MDL` (12), `DSRV-RTE` (12) |
| `model_upload.rs` | `DASH-AV-AVR` (1), `DASH-AV-MDL` (16), `DSRV-HTTP` (2), `DSRV-RTE` (11) |
| `models.rs` | `DASH-AV-MDL` (16), `DSRV-RTE` (6) |
| `process_log.rs` | `CFG-LOG` (1), `DSRV-PROC` (1), `DSRV-START` (2) |
| `publish.rs` | `DSRV-RTE` (1) |
| `reads.rs` | `DASH-HOST` (1), `DASH-HOST-EGR` (4), `DASH-SRV-CTRL` (1), `DASH-SRV-FEED` (1), `DASH-SRV-HTTP` (4), `DSRV-RTE` (4), `MOD-MAN` (1) |
| `recovery.rs` | `DASH-HOST-RCV` (18), `DASH-SHELL-OWN` (3), `DASH-SHELL-UNL` (2), `DASH-SRV-HTTP` (2), `DSRV-HTTP` (1), `DSRV-LAY` (1), `DSRV-RCV` (8), `DSRV-RTE` (1) |
| `recovery_listener.rs` | `DASH-HOST` (1), `DASH-HOST-RCV` (3), `DSRV-HTTP` (2), `DSRV-RCV` (1) |
| `recovery_review.rs` | `DASH-HOST-RCV` (6), `DSRV-RCV` (3), `DSRV-RTE` (1) |
| `recovery_routes.rs` | `DASH-HOST-RCV` (3), `DASH-SRV-HTTP` (1), `DSRV-HTTP` (1), `DSRV-RTE` (6), `STORE-KEY` (1) |
| `redis_bus.rs` | `DSRV-WS` (1) |
| `relay.rs` | `DASH-AV-AVR` (24), `DASH-SRV-HTTP` (1), `DSRV-RTE` (4), `DSRV-WS` (11) |
| `relay_socket.rs` | `DASH-AV-AVR` (14), `DASH-HOST` (3), `DASH-SRV-CTRL` (1), `DASH-SRV-HTTP` (1), `DSRV-LAY` (2), `DSRV-PROC` (1), `DSRV-RTE` (1), `DSRV-WS` (8) |
| `routes.rs` | `DASH-SRV-HTTP` (3), `DSRV-RTE` (1) |
| `secrets.rs` | `CFG-SEC` (2), `DASH-HOST` (3), `DASH-SET-SECRET` (14), `DSRV-HTTP` (1), `DSRV-RTE` (11), `MOD-CFG` (2), `MOD-MAN` (1) |
| `settings.rs` | `DASH-HOST` (3), `DASH-SET-EXP` (5), `DASH-SRV-HTTP` (3), `DSRV-EVT` (1), `DSRV-RTE` (17), `STORE-PROJ` (2) |
| `setup.rs` | `DASH-HOST-RCV` (1), `DASH-HOST-SETUP` (5), `DASH-SET-STORE` (1), `DASH-SHELL-OWN` (3), `DSRV-OWN` (2), `DSRV-SETUP` (1), `DSRV-START` (1), `STORE-KEY` (1), `STORE-TOK` (1) |
| `shutdown_source.rs` | `DSRV-EMB` (1), `DSRV-PROC` (1) |
| `sources.rs` | `DASH-HOST` (1), `DASH-SRV-HTTP` (2), `DSRV-CUT` (2), `DSRV-LAY` (1), `DSRV-LOC` (4), `DSRV-ORD` (1) |
| `stack.rs` | `DASH-HOST-STACK` (9), `DASH-SRV-CTRL` (1), `DASH-SRV-FEED` (1), `DSRV-FEED` (1), `DSRV-LOC` (1), `DSRV-RTE` (3), `DSRV-STK` (15) |
| `stack_actions.rs` | `CTRL-STACK` (1), `DASH-HOST-FEED` (3), `DASH-HOST-STACK` (14), `DASH-SRV-CTRL` (3), `DASH-SRV-FEED` (1), `DASH-SRV-HTTP` (4), `DASH-SRV-SVC` (4), `DSRV-RTE` (1), `DSRV-STK` (10), `MOD-MAN` (1), `STORE-OUT` (1), `STORE-PROJ` (1) |
| `stack_log_route.rs` | `DASH-HOST-STACK` (2), `DSRV-STK` (1) |
| `stack_record.rs` | `DASH-HOST-FEED` (5), `DASH-HOST-STACK` (7), `DSRV-STK` (4), `DSRV-TERM` (1) |
| `stack_record_log.rs` | `DASH-HOST-STACK` (1) |
| `start.rs` | `DASH-HOST-RCV` (3), `DASH-HOST-SETUP` (3), `DASH-SHELL-UNL` (1), `DASH-SRV-CTRL` (3), `DASH-SRV-HTTP` (2), `DSRV-LOC` (5), `DSRV-PROC` (12), `DSRV-START` (17), `DSRV-STK` (1), `STORE-APP` (1), `STORE-DB` (1), `STORE-OUT` (1), `STORE-PROJ` (1), `STORE-TOK` (1) |
| `terminal.rs` | `DSRV-TERM` (10) |
| `terminal_golden.rs` | `DSRV-TERM` (5) |
| `unlock_link_cases.rs` | `DASH-HOST-RCV` (1), `DASH-SRV-CTRL` (1), `DSRV-CUT` (1) |
| `upstreams.rs` | `DASH-HOST` (1), `DASH-SET-OPT` (5), `DASH-SRV-HTTP` (1), `DASH-SRV-SINK` (1), `DSRV-RTE` (1), `DSRV-UP` (12) |
| `urls.rs` | `DASH-SRV-SINK` (1), `DSRV-RTE` (2), `DSRV-UP` (1) |
| `viewers.rs` | `DASH-SRV-CTRL` (1), `DASH-VIEWERS` (15), `DSRV-RTE` (6) |
| `writes.rs` | `DASH-HOST` (2), `DASH-SAY` (10), `DASH-SAY-SINK` (4), `DASH-SET-TOOL` (2), `DASH-SRV-CTRL` (2), `DASH-SRV-HTTP` (6), `DASH-SRV-ROUTE` (3), `DASH-SRV-SINK` (2), `DSRV-HTTP` (1), `DSRV-RTE` (8) |
| `ws.rs` | `DASH-HOST` (5), `DASH-SET-FEED` (2), `DASH-SRV-FEED` (4), `DASH-SRV-HEALTH` (1), `DASH-SRV-HTTP` (2), `DSRV-HB` (3), `DSRV-HTTP` (1), `DSRV-LAY` (1), `DSRV-WS` (6) |

The TypeScript tests that remain, and what each holds, are in the References above. The pinned, redrawn unlock line (DASH-SHELL-UNL-009 to -013) has no test because it is not built (DSRV-DEF-001).

## Owner notes

- DSRV-GATE-001 and -002 stay `[ ]`: met by the record and the script's unit tests?
- `GET /recovery` is ungated (DASH-HOST-RCV-004): any client the Host rule admits reads the cause, the problem messages (which carry file paths), the backup names and the etag, and on a LAN bind that is every device on the network that can name an allowed host; only the writes and the Stop are gated.
- The TypeScript `LifecycleLock` and the other TypeScript roots of the control package resolve the workspace root from the working directory with no refusal in a test run, so a run of the TypeScript suite creates and removes `data/control.lock` in whichever checkout it runs in. The Rust server refuses a default root in a test run, and no Rust test of this crate touches a `data/` directory.
- Shutdown with work in flight (DSRV-PROC-010, deferred): a running stack action or a credentials delivery is neither waited for nor cancelled. The control crate's executor kills its child when dropped, so the binary ends without dropping its runtime and the child runs on. A docker client that dies mid-delivery (its 30 s timeout) leaves a truncated credentials message installed; the script belongs to the control plane.
- `MOD-CFG-003` and `MOD-CFG-007` (module-contract) do not state the 404 before the gate for an undeclared config section name, and MOD-TEST-005 names `ears` for an image where the unit is `eyes`; both are open questions for module-contract.
- `mise run test:live` (MOD-TEST-007) is todo until the owner decides how the live isolated-stack run starts the dashboard (module-contract design, Open Questions).
- The design's open questions are the terminal's unstored attributes, the pinned unlock line and the fake Docker.
- The recovery handler does not release a pinned unlock line, which this server does not have (DSRV-DEF-001).
- The Redis conformance cases and the `redis_bus` test run only where a Redis is named (CI).
