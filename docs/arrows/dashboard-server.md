# Arrow: dashboard-server

The dashboard's HTTP server, gate, feed, avatar relay and config recovery mode as one Rust crate, `cohost-dashboard`, so the dashboard needs no Node process. It is the second of three epics for the desktop app (#365): the native-core crates (#416), this server (#417), then the app.

## Status

**PARTIAL** — 361 specs: 349 implemented, 10 gaps, 2 deferred.

Built, in `crates/cohost-dashboard`: every route of the Node server, on both listeners and in config recovery mode; the bus event schemas, the `/ws` feed, the avatar relay, the stack service with its actions, build log and credentials re-delivery, the settings, config and secret writes, the model store, the start path with its location guard, the shutdown and the binary. The conformance suite runs the same assertions against the Node server and the binary (`mise run test:conformance`, run by CI), and against the binary alone with the Node server's answers read from checked-in files (`mise run test:conformance --only rust`, run by CI after the both-servers run, DSRV-PAR-010 to DSRV-PAR-022); a body that is a repository file or a generated schema or manifest is recorded as a token naming it, so the files do not change with a build. The unlock-link CLI carries its own copies of the server rules it used to import and is held to them and to the crate by one table of cases (DSRV-CUT-004 to DSRV-CUT-007).

Open (the `[ ]` specs): the parity umbrella specs DSRV-PAR-001 to -004 (marked when every leaf has a crate test, a conformance case, a crate test per module and reworded leaf text), DSRV-PAR-023 (after the cutover a blessing rewrites the recorded files from the binary), DSRV-GATE-001 and -002 (the record is below and the script's unit tests hold its reading and comparison; see the owner notes) and DSRV-CUT-001 to -003 (the cutover: `unlock-link.ts` already stands alone, DSRV-CUT-006, but the directory holds the server's files until the cutover deletes them). Deferred: DSRV-PROC-010 (whether a shutdown waits for a credentials delivery) and DSRV-DEF-001 (the pinned and redrawn unlock line, after the cutover). The Node server stays the only server the owner runs until the cutover (DSRV-ORD-001).

The parity audit of DSRV-PAR-001 (the method is in the design's test plan): of 632 server leaf ids, 291 are cited by a crate test, 14 are retired lines with no behavior, 320 describe the browser's code, the build tooling or the docs site, 1 stays in TypeScript (DASH-SHELL-UNL-007, the `dashboard:unlock` script that DSRV-CUT-003 keeps), 5 are deferred by DSRV-DEF-001 (DASH-SHELL-UNL-009 to -013, the pinned unlock line) and 1 is met in another way by design (DASH-AV-MDL-038: an upload answered mid-body closes after the bounded discard of DSRV-HTTP-008, 5 s or 1 MiB, where the leaf says 2 s; DSRV-RTE-102). No server behavior is missing. The cutover is to reword DASH-AV-MDL-038, move DASH-SHELL-UNL-009 to -013 under the deferral and then mark DSRV-PAR-001.

The leaf specs' `<!-- test: services/dashboard/test/... -->` notes name 55 TypeScript test files outside `test/ui` and `test/conformance` on 562 lines: 208 lines on `avatar/avatar-specs.md` (9 files), 124 on `server/server-specs.md` (27), 108 on `host/host-specs.md` (20), 27 on `settings/settings-specs.md` (6), 23 on `shell/shell-specs.md` (7), 17 on `viewers/viewers-specs.md` (1), 9 on `say/say-specs.md` (2), 26 on module-contract (5), 13 on settings-store (6), 4 on deployment (2), 2 on config (2) and 1 on control-plane (1); the cutover rewrites the notes of each file it deletes.

## Orientation

- Design: [dashboard-server-design.md](../intent/dashboard-server/dashboard-server-design.md), with the HLD's Native layer and tenets 11 and 12.
- Cross-segment edges: the behavior is the dashboard leaves' (`DASH-SRV`, `DASH-HOST`, `DASH-SET`, `DASH-VIEWERS`, `DASH-SAY`, `DASH-AV`, `DASH-BODY`, `DASH-SHELL-UNL`) and module-contract's (MOD-TEST-002 to MOD-TEST-006), which the crate has to meet; the bearer check is settings-store's (STORE-TOK-003, STORE-TOK-006), the credentials re-delivery is settings-store's STORE-DLV-005, the logging rules are config's (CFG-LOG), the crates it links are native-core's (`cohost-config`, `cohost-store`, `cohost-control`, `cohost-bus`; native-core's control facade swap follows this segment's cutover), and the app that runs it is desktop-app's. A leaf spec that names Node is reworded when the slice that lands its behavior lands (DSRV-PAR-004).
- This segment owns the layout, the order of the slices, the conformance suite, what replaces what Node supplied, the measurement and the cutover.
- The measurement record (DSRV-GATE-001, DSRV-GATE-002): the Node server's figures as `mise run bench:dashboard` measures them, with the binary's beside them, taken on one machine in one session at commit `a100dd47` (slice 8a): AMD Ryzen 9 9950X (16 cores, 32 threads) under WSL2 on Linux 6.18, Node 24.18.0, the binary built with `cargo build --release -p cohost-dashboard` and measured with `--cmd target/release/cohost-dashboard`. Each figure is 30 start-time launches after 3 not counted and 10 resident-set launches, one launch at a time, and every launch of either server is confined to a temporary workspace with an inert `docker` on a `PATH` of its own and a `REDIS_URL` that reaches nothing (the script's header). The Node columns are the baseline `--compare` judges the binary against:

  | Figure | Node median | Node 95th percentile | Binary median | Binary 95th percentile | Runs |
  |---|---|---|---|---|---|
  | Process start to both listeners accepting connections | 192.1 ms | 217.7 ms | 11.4 ms | 12.1 ms | 30 |
  | Resident set after the server has been up 10 s with the UI's files fetched and one `/ws` client connected | 115.5 MiB | 115.9 MiB | 14.6 MiB | 15.0 MiB | 10 |

  The binary's medians and 95th percentiles are below the Node server's.

  The benchmark is `mise run bench:dashboard` (`scripts/dev/dashboard-bench.ts`); `--cmd <program>`, with `--cmd-arg <argument>` once for each of its arguments, measures another build, and with `--compare` it reads the Node columns of the rows above (`scripts/dev/dashboard-bench-record.ts`) and exits 1 when a median or a 95th percentile of the measured server, to the one decimal place the rows hold, is greater than its row (DSRV-GATE-002). It refuses, with exit 2, fewer than 30 start-time launches or 10 resident-set launches, and a comparison at a settle time other than 10 s. `services/dashboard/test/dashboard-bench.test.ts` holds the reading of the rows and the comparison, with these figures.

## References

### HLD
- docs/high-level-design.md (Segments table, platform: dashboard-server; Native layer; tenets 11 and 12)

### LLD
- docs/intent/dashboard-server/dashboard-server-design.md

### EARS
- docs/intent/dashboard-server/dashboard-server-specs.md (361 specs, prefix `DSRV`: 349 `[x]`, 10 `[ ]`, 2 `[D]`)

### Tests
- crates/cohost-dashboard/tests/, one file per module or route group: `access`, `applied`, `args`, `avatar_frames`, `body`, `build_log`, `callsite_interest`, `config`, `deliver`, `docs`, `events`, `feed`, `files`, `guards`, `handle`, `heartbeat`, `http_parser` (what hyper's parser decides, on each listener), `inject`, `js`, `listener_limits` (the 60 s and 300 s limits of the LAN and recovery listeners, on the paused tokio clock), `listeners`, `locations`, `logging`, `model_routes`, `model_upload`, `models`, `opener`, `process_log`, `publish`, `reads`, `recovery` (the recovery handler over a store broken four ways), `recovery_listener`, `recovery_review`, `recovery_routes` (the three `/recovery` routes of normal mode), `redis_bus` (skips without a Redis, runs in CI), `relay`, `relay_socket`, `routes`, `secrets`, `settings`, `sources`, `stack`, `stack_actions`, `stack_log_route`, `stack_record`, `stack_record_log`, `start`, `start_binary`, `terminal`, `terminal_golden`, `upstreams`, `urls`, `viewers`, `writes`, `ws`. `common/` holds the raw HTTP client, the fixtures, the fake bus and clock, `fake_upstream.rs` and `BusyWaits` (the recorder of a save's waits on a busy store); `recovery_site/` is the recovery rig; `golden/` holds the recorded corpora (the TypeScript logger's lines and log-file scenarios, the event schemas and their fingerprints and the avatar-frame corpus, the JavaScript whitespace table, the model head cases, the build terminal's frames) and the scripts that regenerate them.
- services/dashboard/test/models-golden.test.ts, event-schemas-golden.test.ts, logging-golden.test.ts and build-terminal-diff.test.ts regenerate or replay the corpora and fail when a committed file differs.
- services/dashboard/test/conformance-record.test.ts (the recorder, the recorded files' format and contents, the Redis cases' independence of them), services/dashboard/test/unlock-link-cases.test.ts and crates/cohost-dashboard/tests/unlock_link_cases.rs (the table of `golden/unlock-link-cases.json`, DSRV-CUT-004 to DSRV-CUT-007).
- services/dashboard/test/conformance/ (`daemon.ts`, `http.ts`, `suite.ts`, `recorded.ts` with the checked-in answers under `recorded/`, `redis.ts`, `projections.ts`, `feed-client.ts`, `relay-client.ts`, `models-files.ts`, `store-raw.ts` and the cases `basics`, `bind`, `body`, `config`, `docs`, `feed`, `feed-redis`, `guards`, `inject`, `lan`, `listeners`, `models`, `models-upload`, `open`, `reads`, `recovery`, `recovery-routes`, `relay`, `route-matrix`, `secrets`, `settings`, `stack-actions`, `static`, `unlock`, `upstreams`, `viewers`, `writes`): black-box cases that start the Node server and the binary as child processes and hold both to the same assertions. The cases that need a Redis run only where `COHOST_CONFORMANCE_REDIS_URL` names one, as CI does.
- packages/config/test/dashboard-server-layout.test.ts (DSRV-LAY-001, DSRV-ORD-001).

### Code
- crates/cohost-dashboard/src/: the entry points `lib.rs`, `server.rs` (`start`, which returns a handle), `start.rs` (`start_dashboard`, recovery mode's run, the shutdown) and `main.rs` (the binary); the listeners and guards (`listeners.rs`, `guards.rs`, `args.rs`, `access.rs`, `opener.rs`, `locations.rs`); the request path (`routes.rs`, `body.rs`, `files.rs`, `reads.rs`, `writes.rs`, `inject.rs`, `uploads.rs`, `viewers.rs`, `proxy.rs`, `upstream.rs`, `urls.rs`, `publish.rs`, `js.rs`); the settings routes (`settings.rs`, `config.rs`, `secrets.rs`, `storewrite.rs`); the avatar (`models.rs`, `applied.rs`, `avatar.rs`, `model_routes.rs`, `relay.rs`, `relay_ws.rs`, `avatar_frames.rs`); the feed (`ws.rs`, `bus.rs`, `heartbeat.rs`, `feed/`, `events/`: the event schemas as data, their interpreter, JavaScript's JSON and the stream entry); the stack (`stack.rs`, `stack_routes.rs`, `stack_record.rs`, `build_log.rs`, `terminal.rs`, `deliver.rs`); recovery mode (`recovery.rs`, `recovery_routes.rs`); and the logging sink (`logging/`).

## Route parity

Every request the Node server answers specially, enumerated from `services/dashboard/src/routes.ts` in its dispatch order and from the handlers it calls, the LAN handler and upgrade handler of `host.ts` and recovery mode's handler (`recovery.ts`). `route-matrix.test.ts` holds the Rust server to the Node server on all of them (DSRV-PAR-001): every path below, its near misses (a trailing slash, a sub-path, a prefix, a query string, a `%2F` or `%2e` form, a `//` prefix, capitals) and each path with a `?dryRun=1` query, with GET, HEAD, POST, PUT, DELETE, PATCH and OPTIONS, on the full surface, on the LAN listener and in config recovery mode, without a credential and, for the methods that change nothing, with the control token, and an upgrade request for every path but `/ws` and `/avatar/ws`. Both servers must give the same status, body and `connection`, `etag` (its modification time masked), `content-type`, `cache-control`, `www-authenticate`, `location`, `content-security-policy`, `x-content-type-options`, `retry-after`, `content-disposition`, `allow` and `set-cookie` headers; the length each server sends is the length of its body and, where the Node server sends one, the same length; a HEAD answer carries no body. `Gate` is the one gate of DASH-SRV-CTRL-011 (a bearer token or the session cookie); `JSON 401` is its refusal as JSON. Listener: F is the full surface, L is also served on the LAN listener (DASH-HOST-002).

The matrix does not send `POST` or `PUT` with the control token, and it has no case for the accepted answer of `POST /stack/<action>`, the 200 and the 409 busy of `POST /services/<id>/<action>`, or `GET /stack/log` with a build log: the suite's fake `docker` answers only as a stopped daemon. Each server's own tests cover them (the design's test plan names the files).

| # | Request | Listener | Gate | Node handler | Rust handler | Status |
|---|---|---|---|---|---|---|
| 1 | `GET /` | F, L (L redirects to `/?sink=1` without a `sink` parameter) | none | `handleUi` | `files::handle_ui` | equal |
| 2 | `GET`, `HEAD /assets/*`, `/favicon.svg` | F, L | none | `handleUi` | `files::handle_ui` | equal |
| 3 | `GET`, `HEAD /avatar` | F, L | none | `handleAvatarPage` | `files::handle_avatar_page` | equal |
| 4 | `GET /avatar/renderer` | F | none | `routes.ts` (the relay's status) | `relay_ws::handle_renderer` | equal |
| 5 | `GET`, `HEAD /cohost`, `/cohost/*` | F | none | `handleDocs` | `files::handle_docs` | equal |
| 6 | `GET /unlock?n=` | F | none | `handleUnlock` | `access::handle_unlock` | equal |
| 7 | `POST /unlock/link` | F | Gate, JSON 401 | `handleUnlock` | `access::handle_unlock` | equal |
| 8 | `POST /unlock/forget` | F | none | `handleUnlock` | `access::handle_unlock` | equal |
| 9 | `GET /audio/*` | F, L | none | `routes.ts` | `proxy::handle_proxies` | equal |
| 10 | `GET`, `POST /viewers`, `/viewers/*` (every method gated) | F | Gate | `handleViewers` | `viewers::handle_viewers` | equal |
| 11 | `GET /avatar/expressions` | F | none | `handleExpressions` | `settings::handle_settings` | equal |
| 12 | `PUT /avatar/expressions` | F | Gate | `handleExpressions` | `settings::handle_settings` | equal |
| 13 | `GET`, `HEAD /avatar/model` | F, L | none | `handleModels` | `model_routes::handle_models` | equal |
| 14 | `GET /avatar/models` | F | none | `handleModels` | `model_routes::handle_models` | equal |
| 15 | `POST /avatar/models` | F | Gate | `handleModels` | `model_routes::upload` | equal |
| 16 | `GET`, `HEAD /avatar/models/<name>` | F | none | `handleModels` | `model_routes::handle_models` | equal |
| 17 | `DELETE /avatar/models/<name>` | F | Gate | `handleModels` | `model_routes::handle_models` | equal |
| 18 | `POST /tools/answer` | F | Gate, JSON 401 | `handleToolAnswer` | `writes::handle_writes` | equal |
| 19 | `POST /inject/text` | F | Gate | `handleInject` | `inject::handle_inject` | equal |
| 20 | `POST /inject/event` | F | Gate | `handleInject` | `inject::handle_inject` | equal |
| 21 | `POST /inject/image` | F | Gate | `handleInject` | `inject::handle_inject` | equal |
| 22 | `POST /inject/audio` | F | Gate | `handleInject` | `inject::handle_inject` | equal |
| 23 | `POST /mouth/routing` | F | Gate | `handleMouthRouting` | `writes::handle_writes` | equal |
| 24 | `PUT /secrets`, `PUT /secrets/<path>` | F | Gate, JSON 401 | `handleSecrets` | `secrets::handle_secrets` | equal |
| 25 | `GET /options/voices` | F | none | `handleOptions` | `proxy::handle_proxies` | equal |
| 26 | `GET /options/models` | F | none | `handleOptions` | `proxy::handle_proxies` | equal |
| 27 | `GET /egress` | F | none | `handleEgress` | `reads::handle_reads` | equal |
| 28 | `GET /recovery` | F | none | `routes.ts` | `recovery_routes::handle_recovery` | equal (DSRV-RTE-113, -116) |
| 29 | `POST /recovery/key-confirmed` | F | Gate, JSON 401 | `routes.ts` | `recovery_routes::handle_recovery` | equal (DSRV-RTE-114, -116) |
| 30 | `POST /recovery/<text>` (any other, `/recovery/` included) | F | none | `routes.ts` | `recovery_routes::handle_recovery` | equal (DSRV-RTE-115) |
| 31 | `GET /config/schema` | F | none | `handleConfig` | `config::handle_config` | equal |
| 32 | `GET /config/<section>` | F | none | `handleConfig` | `config::handle_config` | equal |
| 33 | `PUT /config/<section>` | F | Gate | `handleConfig` | `config::handle_config` | equal |
| 34 | `GET /services` | F | none | `routes.ts` | `reads::handle_reads` | equal |
| 35 | `GET /services/manifest` | F | none | `routes.ts` | `reads::handle_reads` | equal |
| 36 | `GET /services/control` | F | none | `routes.ts` | `reads::handle_reads` | equal |
| 37 | `POST /services/<id>/(start|stop|restart)` | F | Gate | `routes.ts` | `stack_routes::handle_stack` | equal |
| 38 | `GET /stack` | F | none | `routes.ts` | `reads::handle_reads` | equal |
| 39 | `GET /stack/log` | F | Gate, JSON 401 | `routes.ts` | `stack_routes::handle_stack` | equal |
| 40 | `POST /stack/(launch|rebuild|stop|restart|consolidate)` | F | Gate | `routes.ts` | `stack_routes::handle_stack` | equal |
| 41 | `GET /personality` | F | none | `routes.ts` | `reads::handle_reads` | equal |
| 42 | `PUT /personality` | F | Gate | `routes.ts` | `settings::handle_settings` | equal |
| 43 | `POST /control` | F | Gate | `routes.ts` | `writes::handle_writes` | equal |
| 44 | `POST /sink` | F, L | none | `routes.ts` | `writes::handle_writes` | equal (the words after `SyntaxError: `, DSRV-RTE-012) |
| 45 | any method `/health` | F, L | none | `routes.ts` | `routes::route` | equal |
| 46 | any other request: 404 `not found` | F, L | none | `routes.ts` | `routes::route` | equal |
| 47 | upgrade `/ws` | F, L | Origin and Host guards | `attachUpgrade` | `ws::accept` | equal |
| 48 | upgrade `/avatar/ws` | F, L | Origin and Host guards | `attachUpgrade` | `relay_ws::accept` | equal |
| 49 | upgrade any other path: 400 | F, L | Origin and Host guards | `attachUpgrade` | `listeners.rs` | equal |
| 50 | the LAN allow-list, its 404 and the `/` redirect | L | Origin guard | `lanAllows` | `listeners.rs` | equal |
| 51 | recovery mode: UI, `/health`, `GET /services/control`, unlock, `PUT /secrets/*`, `GET /recovery`, `POST /stack/stop`, the other stack and lifecycle posts, `POST /recovery/<op>`, 503 for the rest | recovery listener | Gate | `recovery.ts` | `recovery.rs` | equal (DSRV-RCV-001 to -011) |

Where two patterns could both match a request, the Node order and the crate's reach the same handler: the paths of rows 28 to 30 are named by no other route, so the crate tries them first (DSRV-RTE-114), and the rest differ in method or in path. The crate's own order is the one of `routes::route`: the UI, the avatar page, the renderer's status, the docs, the unlock routes, the read routes, the proxies, the write routes, injection, the settings routes, the secrets, the config routes, the model upload, the stack routes, the viewers, the model routes, `/health` and the 404. The dispatch order is not checked route by route; the matrix checks the answers.

## Architecture

**Purpose:** give the dashboard one Rust server that the desktop app links and a headless binary runs, with the behavior of the Node server it replaces shown by a suite that runs the same assertions against both.

**Key components:** the crate and its binary, the two listeners and one handler, the route groups in their order, the replacements for what Node supplied (raw early answers, request timeouts, WebSocket queues, URL rules, the build terminal, the event schemas, the logging sink), the bearer check through the store's checker, the standalone unlock-link CLI, the conformance suite, the measurement and the cutover.

## Stated differences from the Node server

Each is a spec line of its own or a decision in the design; the conformance suite compares everything else.

- **Framing and the connection.** A body past its route's cap, and any answer written before the request's body has arrived whole, close the connection after a bounded discard of 5 s or 1 MiB, where Node drains the body and keeps the connection (DSRV-HTTP-008, -009, DSRV-RTE-102); a body that arrived with its head counts as arrived and the connection is kept. Where the parser alone decides the server is hyper's, on the full-surface, LAN and recovery listeners alike, each case held by `tests/http_parser.rs` (DSRV-HTTP-006); the Node answers are those of a plain `node:http` server with default options, probed on Node 24.18.0 with raw sockets (the probe is a throwaway script, not part of the repository).

  - **Header size and count.** A request line, header lines and closing blank line of up to 16 KiB together (`MAX_HEAD`, 16,384 bytes) are served and one byte more is a bodiless 431 with `connection: close`; the same 431 answers a header value or a target of 64 KiB or 1 MiB. Node answers the same 431 with `connection: close` past about 16.4 KiB, by a count that leaves some framing bytes out (a block of 16,412 bytes holding one long value is served and one of 16,413 is refused). Neither server caps the number of connections (`server.maxConnections` is unset in Node), so a client holding connections open makes each server buffer about 16 KiB and one read for each, the same order of magnitude, where hyper's default would let it buffer 408 KiB. 100 header lines are served and 101 are a 431, where Node serves 2,000 and more (2,001 and 2,100 lines are served).
  - **Methods and targets.** A method that is not a known one (`FOO`, `get`, `M-SEARCH-X`) is given to the handler, where Node answers 400; one with a space in it is a 400 in both. A target holding a space, a tab, a control byte, a byte over 127 or a NUL is a 400 before the handler in both; one holding `<`, `>` or a backtick is a 400 where Node serves it; `|`, braces, `\`, `#`, `^` and `%zz` are served in both.
  - **Framing on a kept connection.** Each request here is followed on the same socket by a second one. A request with both `content-length` and `transfer-encoding: chunked`, in either order, is read as chunked and answered with `connection: close`, so the second request is never read as the first's body (RFC 9112 section 6.1); Node answers 400. hyper drops the `content-length` before the handler sees the request, so the server cannot refuse it as Node does. A request with two `content-length` headers of different values, one holding a list (`3, 5`) or one that is not a number is a 400 in both; two equal `content-length` headers are one length, served with the connection kept, where Node answers 400. A `transfer-encoding` whose last coding is not chunked (`chunked, identity`, `xchunked`, `gzip`) is a 400 in both; `identity, chunked` is served in both. A header line ended by a line feed alone is served with the connection kept, where Node answers 400; a space before a header's colon and a folded header line are a 400 in both. An absolute-form target is the handler's target as written in both, whatever the `Host` header says, and the Host rules judge the header; one with no `Host` is a 400 in both.
  - **HTTP/1.0.** A request is answered with an `HTTP/1.0` status line and no `connection` header, and the connection is closed; one that sends `connection: keep-alive` is kept and answered `connection: keep-alive`. Node's status line says `HTTP/1.1` and it answers `connection: close` and closes in both cases. A body of no known size has neither framing header and ends at the close.
  - **Response framing.** A short answer whose size is known has `content-length` and one whose size is not is chunked, where Node frames one written after `writeHead` as chunked and sends none on a HEAD. The suite's client hides the framing difference.
- **The WebSocket handshake and frames.** A handshake the library refuses is answered with the library's text, content type `text/plain; charset=utf-8` and the connection kept (`` `Upgrade` header did not include 'websocket' ``, `` `Sec-WebSocket-Key` header missing ``, `` `Sec-WebSocket-Version` header did not include '13' ``, 405 `` Request method must be `GET` ``), where Node's `ws` answers `Invalid Upgrade header`, `Missing or invalid Sec-WebSocket-Key header`, `Missing or invalid Sec-WebSocket-Version header` and `Invalid HTTP method` as `text/html` with `connection: close`; a key that is not 16 bytes in base64 is accepted where `ws` refuses it; no subprotocol is chosen where `ws` chooses the first one a client offers; a close frame is answered with its own code and reason, as in Node (`tests/ws.rs`, DSRV-HTTP-006). A message on `/ws` or a frame is limited by the library (64 MiB and 16 MiB, closing with 1009 above) where `ws` allows 100 MiB; no test sends a message that large.
- **JSON.** A body nested more than 512 levels is refused as a body `JSON.parse` refuses on the routes that read JSON, where Node parses it (DSRV-EVT-014, DSRV-RTE-017, -072, -078). Where Node's error text comes from `JSON.parse` or zod, the status, content type and prefix are Node's and the rest is the crate's own (`SyntaxError: `, `TypeError: `, `bad outputs: `, DSRV-RTE-012 to -018).
- **Upstreams.** `https` upstreams are unreachable, and an unusable address is one warning at start (DSRV-UP-002, -012); a redirect from the voice service is passed on, not followed (DSRV-UP-003); at most 16 audio fetches run at once across both listeners, and an audio reply over 64 MiB or not whole in 30 s is a 500 (DSRV-UP-005, -006, -011).
- **Models.** A model file that changes length after its headers are sent ends the body in a cut connection when shorter and is sent to the declared length when longer (DSRV-RTE-097, -098); a head judgement that would throw in Node is a 400 (DSRV-RTE-106); the upload's idle timer times only the wait for the next body frame (DSRV-RTE-107); an errno the crate has no name for is `the write failed` (DSRV-RTE-102 to -107).
- **Stack.** A server with no stack answers its action routes 503 (DSRV-STK-014); a lock that cannot be taken is a 500 with the error's text (DSRV-STK-012); a panic of a lifecycle request's work is a 500 and a panic of a stack action's work is its failed result; the isolation overrides of one container are read in sorted order; the observe-scope read of the `stack` section uses the store the server holds open, with Node's busy retries. A lifecycle lock that cannot be taken at all skips a credentials re-delivery run and logs one warning, where Node's `acquire` throws out of the run; a server stopped before the feed's seed completed makes no first re-delivery.
- **Terminal.** The build terminal is vt100 with the crate's own serialiser, held to xterm.js by a differential test; a wide character that wraps from the last column is not marked wrapped, attributes beyond those the serialiser writes are not kept, bold and dim are exclusive, a colon-form SGR parameter is ignored and a palette index above 255 ends the reading of its sequence (DSRV-TERM-007 to -011); a snapshot that would pass half of the feed's queue is the 20 screen rows alone (DSRV-TERM-008). The progress throttle's window ignores a late task of an earlier one (DSRV-STK-025).
- **Avatar frames.** The frame reader's task ends a retry wait the moment it is stopped, and a panic in a handler is caught and logged with the id of the batch's last entry (DSRV-WS-020 to -028).
- **Secrets.** A body nested more than 512 levels is the shape-error 400 (DSRV-RTE-072). The scrub of a submitted value does not catch its escaped form and blanks a one-character value everywhere in a text; both servers do the same.
- **Recovery mode.** A body nested more than 512 levels is "the body is not a JSON object"; a list index above 100,000 in a `set` of a list entry is refused where Node would pad the array; the recovery key notice goes to the injected `NoticeSink`.
- **Start and stop.** A signal ends the process with status 0, as Node's `runShutdown` does, and a signal before the start's next phase ends it with status 0 where Node dies of the signal's disposition (DSRV-PROC-012); a lifecycle action or credentials delivery running at shutdown is not waited for, as in Node, and its child keeps running because the binary ends with `std::process::exit` (DSRV-PROC-003, -009); the heartbeat, teardown and bus phases of the shutdown have Node's bounds of 2, 5 and 2 seconds; a panic that reaches the entry ends the process with status 1 after the sink logs it, but a panic in a spawned task ends that task alone; a store that cannot be checked or opened is a `fatal` line and status 1 where Node ends with an unhandled rejection.
- **Log lines.** Every log line of the Node server has a Rust line of the same text, level and fields, except four that report a failure Rust cannot have: `feed failed to start` (the feed's start cannot fail), `request handler failed` (a handler's failure is an answer), and `stack-log listener failed` and `stack-log snapshot receiver failed` (a listener is a function that cannot throw). Config recovery mode logs none of the control setup's start lines, as in Node.
- **Test runs.** The start refuses, with a `fatal` line and status 1, every location not named and not under the system's temporary directory, and an unnamed bus, in a test run (every process but the binary's own, and the binary with `COHOST_TEST_ENV` set); no test touches the developer's settings, key file, `data/` or Docker (DSRV-LOC-001 to -020).

## The TypeScript tests and the crate's (DSRV-PAR-003)

Every TypeScript test file under `services/dashboard/test/` (not `conformance/`), by what becomes of it at the cutover. The mapping is by the specs each file cites: every spec a "Ported" file cites is cited by a crate test (`@spec` in `crates/cohost-dashboard/tests` or a `#[cfg(test)]` module of `src`), except the ids each row names, which belong to the page, the store, the config or control crates or are retired; case-by-case equivalence is audited only for the rows marked **NO PORT**. The 65 files under `test/ui` test the page and the dev server's UI code, which the cutover keeps unchanged. The helper files `control-fixture.ts`, `store-fixture.ts`, `started.ts`, `terminal-fixture.ts`, `models-rig.ts` and `relay-rig.ts` import deleted server files and go with their tests; `host-spellings.ts` imports nothing of the server and is imported by the conformance suite's `guards.test.ts`, so it stays.

Of the 65 files: 53 are ported, 9 stay (they test code the cutover keeps: `scripts/dev`, `ui/`, `mise.toml`, `packages/bus`, `packages/config`, Docker, the conformance recorder, the unlock-link CLI), 1 retires with its generator (`models-golden.test.ts`) and 2 have a part with no port.

**Gaps (NO PORT).**

1. `pinned-line.test.ts` (15 test calls) and the pinned-line wiring of `pinned-wiring.test.ts` (13): the pinned, redrawn unlock line of DASH-SHELL-UNL-009 to -013. Deferred by DSRV-DEF-001; the crate prints the link as a plain line, so there is nothing to test until the line is built.


Also to be moved before the cutover deletes their files: the three `freshUnlockLink` and `dashboard:unlock` cases of `recovery-start.test.ts` test the kept `unlock-link.ts`, and the unlock-link cases of `args.test.ts` are covered by the table of DSRV-CUT-004 to DSRV-CUT-006.

| TypeScript test (`services/dashboard/test/`) | Test calls | Rust test (`crates/cohost-dashboard/tests/`) | Disposition |
|---|---|---|---|
| `applied-view.test.ts` | 8 | `applied.rs`, `avatar.rs` (module tests) | Ported |
| `args.test.ts` | 4 | `args.rs`, `start_binary.rs`; the unlock arguments: `unlock_link_cases.rs` | Ported |
| `body.test.ts` | 5 | `body.rs` | Ported |
| `build-terminal-diff.test.ts` | 3 | `terminal_golden.rs`, `terminal.rs` | Ported; the TypeScript half replays `src/build-log.ts`, so it retires with it and the golden file stays |
| `conformance-record.test.ts` | 14 | - | Stays: tests the conformance suite's recorder and the recorded files (DSRV-PAR-010 to DSRV-PAR-022); after the cutover it runs over the binary's blessing (DSRV-PAR-023) |
| `control.test.ts` | 22 | `stack_actions.rs`, `stack_routes.rs`, `writes.rs`, `sources.rs` | Ported; CFG-ENV-008 and CTRL-STACK-001 are the config and control crates' (no dashboard crate test cites them) |
| `dashboard-bench.test.ts` | 3 | - | Stays: tests `scripts/dev/dashboard-bench-record.ts` |
| `deliver.test.ts` | 7 | `deliver.rs` | Ported |
| `dev-proxy.test.ts` | 10 | - | Stays: tests `ui/dev-proxy.js` |
| `docs-script.test.ts` | 7 | - | Stays: tests `mise.toml` tasks (the `dashboard` task changes at the cutover, DEPLOY-TOOL-025) |
| `docs.test.ts` | 19 | `docs.rs`, `files.rs` | Ported |
| `egress.test.ts` | 6 | `reads.rs` | Ported |
| `event-schemas-golden.test.ts` | 1 | `events.rs`, `avatar_frames.rs` | Stays: regenerates the golden files from `packages/bus` |
| `expressions.test.ts` | 13 | `settings.rs`, `secrets.rs` | Ported |
| `feed.test.ts` | 17 | `feed.rs`, `ws.rs` | Ported |
| `host-docs.test.ts` | 1 | `listeners.rs` | Ported |
| `host-rules.test.ts` | 10 | `listeners.rs`, `ws.rs` | Ported |
| `host.test.ts` | 20 | `listeners.rs`, `handle.rs` | Ported |
| `inject-connector.test.ts` | 4 | `inject.rs` | Ported |
| `inject-event.test.ts` | 10 | `inject.rs` | Ported |
| `inject.test.ts` | 15 | `inject.rs` | Ported (DASH-SRV-INJ-007 is retired) |
| `live-stack.e2e.ts` | 1 | - | Stays: the Docker end-to-end test (`mise run test:live`, outside `mise run test`) |
| `logging-golden.test.ts` | 1 | `logging.rs` | Stays: regenerates the golden files from the TypeScript logger of `packages/config` |
| `logging.test.ts` | 1 | `logging.rs`, `process_log.rs` | Ported |
| `models-applied.test.ts` | 17 | `model_routes.rs`, `applied.rs` | Ported |
| `models-golden.test.ts` | 1 | `models.rs` | The generator imports `src/models.ts`: the test retires with it, the golden file stays (DSRV-RTE-080 then goes) |
| `models-transport.test.ts` | 5 | `model_routes.rs`, `model_upload.rs` | Ported |
| `models-upload.test.ts` | 24 | `model_upload.rs`, `models.rs` | Ported |
| `models.test.ts` | 17 | `models.rs`, `model_routes.rs` | Ported |
| `opener.test.ts` | 6 | `opener.rs` | Ported |
| `options.test.ts` | 14 | `upstreams.rs`, `proxy.rs` | Ported |
| `pinned-line.test.ts` | 15 | - | **NO PORT**: the pinned, redrawn unlock line (DASH-SHELL-UNL-009 to -013) is deferred by DSRV-DEF-001; the crate prints the link as a plain line |
| `pinned-wiring.test.ts` | 13 | `opener.rs`, `start.rs` (the `--open` cases only) | **NO PORT** for the pinned-line wiring (DASH-SHELL-UNL-009, -011, -012: DSRV-DEF-001); its `--open` and first-link cases are ported |
| `recovery-listener.test.ts` | 3 | `recovery_listener.rs`, `listeners.rs` | Ported |
| `recovery-start.test.ts` | 13 | `start.rs`, `recovery.rs` | Ported, except the three `freshUnlockLink` / `dashboard:unlock` cases (lines 395, 433, 455): they test the kept `unlock-link.ts` and must move to a new file that imports nothing deleted before this file is deleted |
| `recovery.test.ts` | 27 | `recovery.rs`, `recovery_review.rs` | Ported |
| `relay-hardening.test.ts` | 5 | `relay_ws.rs`, `relay_socket.rs` | Ported |
| `relay-messages.test.ts` | 16 | `relay.rs` | Ported |
| `relay-routes.test.ts` | 5 | `model_routes.rs`, `files.rs` | Ported |
| `relay-socket.test.ts` | 14 | `relay.rs`, `relay_socket.rs` | Ported |
| `relay-status.test.ts` | 9 | `relay.rs` | Ported |
| `root-scripts.test.ts` | 8 | - | Stays: tests the root `mise.toml` scripts |
| `routes.test.ts` | 23 | `writes.rs`, `routes.rs` | Ported |
| `routing.test.ts` | 4 | `writes.rs` | Ported |
| `say-body.test.ts` | 9 | `writes.rs` | Ported |
| `secrets.test.ts` | 26 | `secrets.rs` | Ported (DASH-SHELL-ACC-004 is the page's) |
| `service.test.ts` | 8 | `handle.rs`, `access.rs`, `listeners.rs`, `start.rs`, `sources.rs` (the crate reads no environment variable but an allow-list's, and no port variable) | Ported (CFG-SCH-041, the `allowed_hosts` schema, is the config crate's) |
| `settings.test.ts` | 34 | `config.rs`, `settings.rs` | Ported (DASH-SET-033 is the page's, MOD-MAN-002 the manifest's) |
| `stack-derived.test.ts` | 6 | `stack.rs` | Ported |
| `stack-lock.test.ts` | 6 | `stack_actions.rs`, `stack.rs` | Ported |
| `stack-log-route.test.ts` | 2 | `stack_routes.rs`, `stack_log_route.rs` | Ported |
| `stack-log.test.ts` | 9 | `stack_record.rs`, `stack_record_log.rs`, `feed.rs` | Ported |
| `stack-progress.test.ts` | 18 | `stack_record.rs`, `stack.rs` | Ported |
| `stack-rebuild.test.ts` | 7 | `stack.rs`, `stack_actions.rs` | Ported (MOD-MAN-007, `GET /services/manifest`, is read in `reads.rs`) |
| `stack.test.ts` | 23 | `stack_actions.rs`, `stack.rs`, `stack_routes.rs` | Ported |
| `static.test.ts` | 9 | `files.rs` | Ported |
| `tools-feed.test.ts` | 10 | `ws.rs`, `feed.rs` | Ported |
| `tools-secrets.test.ts` | 14 | `secrets.rs` | Ported |
| `tools.test.ts` | 18 | `writes.rs`, `inject.rs` | Ported |
| `unit-contract.test.ts` | 4 | `config.rs` (each declared section: etag and stale `PUT`), `stack_actions.rs` (`restart` of every application unit reaches the controller for that unit alone), `inject.rs` (every declared input of every application unit: 202 while up, 409 while down or unknown) | Ported (MOD-MAN-010 is cited by the last two, which loop over `service_manifest()`) |
| `unlock-link-cases.test.ts` | 3 | `unlock_link_cases.rs` | Stays: at the cutover it drops the assertions about the original modules (`args.ts`, `access.ts`, `recovery.ts`), which are gone, and keeps the golden file held to the CLI and the CLI's import list |
| `unlock.test.ts` | 25 | `access.rs`, `recovery.rs` | Ported (DASH-SHELL-ACC-004 and -007 are the page's, CTRL-RUNTIME-017 the store's) |
| `uploads.test.ts` | 3 | `uploads.rs`, `inject.rs` | Ported |
| `viewers.test.ts` | 18 | `viewers.rs` | Ported |
| `ws-origin.test.ts` | 8 | `ws.rs`, `listeners.rs` | Ported |

## Owner notes

- DSRV-GATE-001 and -002 stay `[ ]`: met by the record and the script's unit tests?
- `GET /recovery` is ungated, as in Node (DASH-HOST-RCV-004): any client the Host rule admits reads the cause, the problem messages (which carry file paths), the backup names and the etag, and on a LAN bind that is every device on the network that can name an allowed host; only the writes and the Stop are gated.
- The TypeScript `LifecycleLock` and other Node roots resolve the workspace root from the working directory with no refusal in a test run, so a run of the TypeScript suite creates and removes `data/control.lock` in whichever checkout it runs in. The Rust server refuses a default root in a test run, and no Rust test of this crate touches a `data/` directory.
- Shutdown with work in flight (DSRV-PROC-010, deferred): a running stack action or a credentials delivery is neither waited for nor cancelled, as in Node. Node's child is orphaned with the process; the control crate's executor kills its child when dropped, so the binary ends without dropping its runtime and the child runs on. A docker client that dies mid-delivery (its 30 s timeout) leaves a truncated credentials message installed, in Node too; the script belongs to the control plane.
- `MOD-CFG-003` and `MOD-CFG-007` (module-contract) do not state the 404 before the gate for an undeclared config section name, and MOD-TEST-005 names `ears` for an image where Node's unit is `eyes`; both are open questions for module-contract.
- The design's open questions are the terminal crate, the pinned unlock line and the fake Docker.
- Node's `links.unlocked()` call in the recovery handler releases the pinned unlock line, which this server does not have (DSRV-DEF-001), so it has no observable effect and is not built.
- The Redis conformance cases and the `redis_bus` test run only where a Redis is named (CI).
