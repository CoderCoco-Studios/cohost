# dashboard-server specs

Prefix `DSRV`. Design: [dashboard-server-design.md](dashboard-server-design.md). These specs cover how the dashboard's server is laid out as the Rust crate `cohost-dashboard`, the order its routes land in, how it is shown to behave as the Node server did, what it replaces from Node, its measurement and the cutover. The behavior of every route stays in the dashboard leaves' specs (`DASH-*`).

In these specs, the *crate* is `crates/cohost-dashboard`; the *binary* is its `cohost-dashboard` executable; the *Node server* is `services/dashboard/src` as it stands before the cutover; the *conformance suite* is the black-box tests of DSRV-PAR-002; a *test daemon* is the small program that starts one server for the suite; the *server's leaf specs* are the `DASH-SRV`, `DASH-HOST`, `DASH-SET`, `DASH-VIEWERS`, `DASH-SAY`, `DASH-AV`, `DASH-BODY` and `DASH-SHELL-UNL` specs that describe the server's behavior and not the UI's.

## Layout

- [ ] **DSRV-LAY-001**: The Cargo workspace shall hold the crate `crates/cohost-dashboard`, a library with one binary, `cohost-dashboard`, and the crate shall depend on no workspace crate other than `cohost-bus`, `cohost-config`, `cohost-store` and `cohost-control`, and on no napi crate, no Tauri crate and no UI code, counting development and build dependencies.
- [ ] **DSRV-LAY-002**: The library shall expose one entry point that starts the server from parsed options (the `--host` address, `--advanced`) and returns a handle that reports each bound listener's address, reports the number of pages connected through the LAN listener, and stops the server; the binary shall only parse its arguments and call it.
- [ ] **DSRV-LAY-003**: The binary shall accept `--host <address>` and `--advanced` and no other argument, with the rules of DASH-SRV-CTRL-012, and shall exit 2 after naming the problem on standard error for any other argument.
- [ ] **DSRV-LAY-004**: The crate shall serve both listeners with one request handler, one body reader with per-route caps and one error rule, and shall serve the `/ws` socket and the `/avatar/ws` socket from the same two listeners (DASH-HOST-001).

## Parity

- [ ] **DSRV-PAR-001**: The crate shall meet every server leaf spec; a server leaf spec shall be marked `[x]` only where a test of the crate cites it.
- [ ] **DSRV-PAR-002**: The conformance suite shall start a server as a child process through a test daemon, with a real Redis, a temporary data directory, a fake voice upstream and a fake Docker executable on `PATH`, drive it with HTTP and WebSocket clients, and assert the leaf specs' observable behavior, and while the Node server exists every assertion shall run against both the Node server and the crate and shall hold on each.
- [ ] **DSRV-PAR-003**: Every module of the crate shall have Rust tests, written before the module, that port the TypeScript tests exercising the same module and cite the specs they cover.
- [ ] **DSRV-PAR-004**: When a leaf spec names Node, `node:http`, `ws` or the Node process, the slice that lands the behavior it describes shall reword that spec and its design text to describe the behavior without the library.

## Transport

- [ ] **DSRV-HTTP-001**: When the server refuses a request before reading its body (an upload past its cap, a refused gate, a bad name), it shall answer with the status the leaf specifies and `connection: close`, shall read no further body byte after the decision, and shall close the connection once the answer is sent, whatever the client is still sending.
- [ ] **DSRV-HTTP-002**: The full-surface listener shall set no limit on how long a request may take to arrive, so that an upload idle for 30 s ends by its own rule (DASH-AV-MDL-023) and no earlier.
- [ ] **DSRV-HTTP-003**: The Host and Origin rules shall compare addresses as `new URL` parses them in the Node server (default port 80, `null` origin, bracketed IPv6, a host with a trailing dot or in another case), and a table test copied from the Node server's tests shall pin each case.
- [ ] **DSRV-WS-001**: When a `/avatar/ws` page sends a message of more than 4096 bytes, the relay shall close that socket with code 1009, and when a page exceeds its message rate, shall close it with code 1008 (DASH-AV-AVR-030, DASH-AV-AVR-033).
- [ ] **DSRV-WS-002**: The relay and the feed shall keep one bounded outgoing queue per socket that the server owns, shall judge a send stuck and a socket slow from that queue and the time of its last completed write, and shall apply the stuck-send and backpressure rules of DASH-AV-AVR-013, DASH-AV-AVR-035 and DASH-HOST-FEED-016 from it.
- [ ] **DSRV-WS-003**: When a WebSocket upgrade is refused (a foreign Origin, a refused Host, a full relay, an unknown path), the server shall answer the refusal as the leaf specifies before it accepts the upgrade.

## Events and schemas

- [ ] **DSRV-EVT-001**: The crate shall hold the payload types of the events the dashboard publishes and reads (`control`, `voice.playing`, `voice.done`, `inject.request`, `chat.message`, `speech.heard`, `vision.summary`, `service.lifecycle`, `tool.answer`, the viewer request and reply, and the avatar frame) and shall refuse every payload the zod schema in `packages/bus/src/events.ts` refuses and accept every payload it accepts, and a differential test shall run a corpus through both.
- [ ] **DSRV-EVT-002**: When the server publishes an event, it shall write the envelope and the data the way `Bus.publish` does (the member order of the schema, `ts` as the publisher's wall clock in milliseconds, `source` as `dashboard`), and a test shall read back what the crate published through the bus.

## Build terminal

- [ ] **DSRV-TERM-001**: The server shall keep the build log's terminal at 120 columns, 20 rows and 5,000 lines of scrollback and shall serialise it for a client that joins late, and a differential test shall replay the control crate's captured Compose output through this terminal and through the headless xterm of the Node server and shall show that the screen, with its text and attributes, is the same after each serialisation is replayed into xterm.js.

## Process

- [ ] **DSRV-PROC-001**: The binary shall log through `tracing` at the level of the `logging` section of the settings, to standard error and to the log file, with the same fields as the TypeScript logger, and shall write no log line to standard output other than the unlock link and the start-up lines the leaves specify.
- [ ] **DSRV-PROC-002**: When the binary or the library is stopped by a signal Rust handles or by the handle, it shall shut down as DASH-SRV-HTTP-010 specifies and exit with 128 plus the signal number when a signal stopped it.

## Measurement

- [ ] **DSRV-GATE-001**: The arrow document shall record, before any crate code lands, the Node server's figures: the time from the process starting to both listeners bound, and the resident set 10 s after start with one `/ws` client connected and the UI's files fetched, as medians and 95th percentiles over at least 30 launches (at least 10 for the resident set) with the commit and the machine.
- [ ] **DSRV-GATE-002**: `mise run bench:dashboard` shall measure the same two figures for the binary on the same workload, print them beside the recorded Node figures and exit 1 when a median is greater than the Node server's.

## Order and cutover

- [ ] **DSRV-ORD-001**: Until the cutover the Node server shall be the only server any task starts for the owner, and the crate shall be started only by tests, the conformance suite and the benchmark.
- [ ] **DSRV-CUT-001**: When the last slice lands, `mise run dashboard` shall start the binary, and the same change shall delete `services/dashboard/src`, the tests that import it, its Dockerfile entries and its `ws` and xterm dependencies, and shall keep `services/dashboard/ui` and its built bundle unchanged.
- [ ] **DSRV-CUT-002**: After the cutover no task, flag or environment variable shall select a Node dashboard, and the conformance suite shall run against the binary alone.
- [D] **DSRV-DEF-001**: Where the binary runs on a terminal, the pinned and redrawn unlock line of DASH-SHELL-UNL-009 to DASH-SHELL-UNL-013 shall be kept as specified; deferred until after the cutover, the binary printing the link as a plain line until then.
