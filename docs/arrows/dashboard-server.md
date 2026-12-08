# Arrow: dashboard-server

The dashboard's HTTP server, gate, feed, avatar relay and config recovery mode as one Rust crate, `cohost-dashboard`, so the dashboard no longer needs a Node process.

## Status

**PARTIAL** — 42 specs: 16 implemented, 25 gaps, 1 deferred. The design and specs are written (#417). Slices 1a and 1b of the foundation are built in `crates/cohost-dashboard`: the arguments, the logging sink, the Host and Origin guards, the two listeners with their timers (the 300 s whole-request limit included) and the library's handle; the gate with its session cookie, the unlock routes and the plain unlock line, `--open`, the body reader with its 413 and not-UTF-8 answers, the one error rule, `GET /health`, the UI bundle and the docs site. The conformance harness, slice 1c, runs those routes against the Node server and the binary (`mise run test:conformance`), Slice 2a, the bus event schemas, is built in `src/events/`: the payload of every event type of `packages/bus/src/events.ts` as schemas read by one interpreter, JavaScript's JSON, the stream entry as `Bus` reads it and the fields a publish writes, held to the zod schemas and the real `Bus` by golden corpora; no feed, bus connection or route yet, and every later slice is unbuilt. The second of three epics for the desktop app (#365): the native-core crates (#416), then this server, then the app. The server's behavior stays specified by the dashboard leaves' specs and, for `POST /inject/event`, module-contract's MOD-TEST-002 to MOD-TEST-006, which this segment's crate has to meet; of native-core it needs the pure crates, and native-core's last control slice (the facade swap) follows this segment's cutover; this segment owns the layout, the order of the slices, the conformance suite, what replaces what Node supplied, the measurement and the cutover. The design is awaiting the owner's review, in particular the open questions (the terminal crate, the pinned unlock line, the fake Docker).

## Orientation

- Design: [dashboard-server-design.md](../intent/dashboard-server/dashboard-server-design.md), with the HLD's Native layer and tenets 11 and 12.
- Cross-segment edges: the behavior is the dashboard leaves' (`DASH-SRV`, `DASH-HOST`, `DASH-SET`, `DASH-VIEWERS`, `DASH-SAY`, `DASH-AV`, `DASH-BODY`, `DASH-SHELL-UNL`) and module-contract's (MOD-TEST-002 to MOD-TEST-006); the bearer check is settings-store's (STORE-TOK-003, STORE-TOK-006) and the logging rules are config's (CFG-LOG); the crates it links are native-core's; the app that runs it is desktop-app's. Each slice rewords the leaf text that names Node when it lands (DSRV-PAR-004).
- The measurement baseline (DSRV-GATE-001): the Node server's figures, recorded here before the crate's first code lands. The Node dashboard (`node services/dashboard/dist/index.js`) as it stands at commit `829ffa2`, Node 26.13.1, x86_64 Linux, 4 cores (Intel Xeon, 2.10 GHz), a settings store seeded from `config/` with a control token and free ports, no Docker and no stack (so the stack probe fails as it does with Docker stopped), the UI built; six consecutive runs of `mise run bench:dashboard`, each of 30 start-time launches and 10 resident-set launches, and the table is one of the six, the one with the largest start-time median:

  | Figure | Median | 95th percentile | Runs |
  |---|---|---|---|
  | Process start to both listeners accepting connections | 309.6 ms | 346.2 ms | 30 |
  | Resident set after the server has been up 10 s with the UI's files fetched and one `/ws` client connected | 113.8 MiB | 114.2 MiB | 10 |

  The benchmark is `mise run bench:dashboard` (`scripts/dev/dashboard-bench.ts`); `--cmd <program>`, with `--cmd-arg <argument>` once for each of its arguments, measures another build, and with `--compare` it exits 1 when a median or a 95th percentile, to the one decimal place the rows hold, is greater than its row (DSRV-GATE-002). It refuses, with exit 2, fewer than 30 start-time launches or 10 resident-set launches, and a comparison at a settle time other than 10 s. Across the six runs the start-time median was 296.7 to 309.6 ms and its 95th percentile 326.8 to 358.3 ms, and the resident-set median 112.0 to 114.0 MiB and its 95th percentile 112.4 to 114.2 MiB, so the Node server run against its own rows can land on either side of them: six further runs with `--compare` on the same machine gave start-time medians of 300.5 to 315.7 ms and resident-set medians of 113.6 to 113.8 MiB, and five of the six were over at least one row. The rows stand as recorded and the gate judges the Rust binary against them; a Node run over a row is not a failure of the gate.

## References

### HLD
- docs/high-level-design.md (Segments table, platform: dashboard-server; Native layer; tenets 11 and 12)

### LLD
- docs/intent/dashboard-server/dashboard-server-design.md

### EARS
- docs/intent/dashboard-server/dashboard-server-specs.md (42 specs, prefix `DSRV`: 16 `[x]`, 25 `[ ]`, 1 `[D]`)

### Tests
- crates/cohost-dashboard/tests/ (`args.rs`, `guards.rs`, `listeners.rs`, `logging.rs`, `handle.rs`, `access.rs`, `body.rs`, `files.rs`, `docs.rs`, `routes.rs`, `opener.rs`: Rust tests ported from the Node dashboard's `args`, `host`, `host-rules`, `host-docs`, `ws-origin`, `unlock`, `body`, `static`, `docs`, `opener` and `routes` tests and the config package's `logging` tests; `common/` holds the raw HTTP client and the fixtures; `golden/` holds the TypeScript logger's lines, captured by `golden/capture.mts`, and the event-schema corpora `events-cases.json` and `envelope-cases.json`, recorded from the zod schemas and the real `Bus` by `golden/events.mts`; `events.rs` runs them through the crate)
- services/dashboard/test/event-schemas-golden.test.ts (DSRV-EVT-008: regenerates the corpora and fails when the committed files differ)
- services/dashboard/test/conformance/ (`daemon.ts`, `http.ts`, `suite.ts` and the cases `basics`, `guards`, `lan`, `unlock`, `static`, `docs`, `listeners`, `body`, `open` and `bind`: black-box cases that start the Node server and the binary as child processes and hold both to the same assertions; run by `mise run test:conformance`, which CI's `test` workflow runs)
- packages/config/test/dashboard-server-layout.test.ts (DSRV-LAY-001, DSRV-ORD-001)

### Code
- crates/cohost-dashboard/src/ (`args.rs`, `guards.rs`, `listeners.rs`, `routes.rs`, `server.rs`, `access.rs`, `body.rs`, `files.rs`, `opener.rs`, `main.rs`, `logging/`, `events/`: the bus event schemas as data (`catalog.rs`), their interpreter (`schema.rs`), JavaScript's JSON (`json.rs`) and the stream entry (`envelope.rs`); the library's entry point `start`, which returns a handle, and the binary, which parses its arguments and calls it. Not yet built: the feed, the relay, recovery mode, the pinned and redrawn unlock line (DSRV-DEF-001) and signal handling.

## Architecture

**Purpose:** Give the dashboard one Rust server that the desktop app links and a headless binary runs, with the behavior of the Node server it replaces shown by a suite that runs the same assertions against both.

**Key components:** the crate and its binary, the two listeners and one handler, the route slices in their order, the replacements for what Node supplied (raw early answers, request timeouts, WebSocket queues, URL rules, the build terminal, the event schemas, the logging sink), the bearer check through the store's checker, the standalone unlock-link CLI, the conformance suite, the measurement and the cutover.

## Notes

- The Node server stays the only server the owner runs until the last slice (DSRV-ORD-001).
- Slice 2a marked `[x]`: DSRV-EVT-001, -004, -006 to -011. Left `[ ]`: DSRV-EVT-005 (the crate refuses a payload holding half of a surrogate pair written as an escape, where zod accepts it; the golden cases that hold one are in `events-cases.json` under `surrogates` and run by an ignored test), DSRV-EVT-002 (needs the bus connection), DSRV-EVT-003 (the route) and DSRV-EVT-012 (the avatar frame, with the relay).
- Marked `[x]` after slices 1a to 1c: DSRV-PAR-005 (slice 1c), DSRV-LAY-001, DSRV-LAY-003, DSRV-HTTP-002, DSRV-HTTP-003, DSRV-HTTP-005, DSRV-HTTP-007, DSRV-ORD-001. Met in part and left `[ ]`: DSRV-LAY-002 (the LAN page count has no production caller until `/ws` lands in slice 2), DSRV-LAY-004 (the sockets), DSRV-LAY-005 (the bearer check is built for normal mode; recovery mode's gate and the test over the binary wait for slice 7), DSRV-HTTP-004 (the 60 s header rule and the 300 s whole-request rule are built and tested on the LAN listener; recovery mode's listener is slice 7), DSRV-HTTP-006 (the parser edges are hyper's by construction; no test pins them, and a `HEAD` answer of 304 carries `content-length: 0` where the Node server's carries none), DSRV-WS-003 (the full-relay refusal) and DSRV-PROC-001 (the sink is held to lines captured from the TypeScript logger, not to a live differential run).
- DSRV-PAR-002 is `[ ]`: the suite (slice 1c) starts both servers as child processes and runs every case against both, and the routes that exist hold on each, but the spec also names a real Redis, a fake voice upstream and WebSocket clients, and none of those has a route to exercise before the feed (slice 2); the body-reader cases (DASH-SRV-HTTP-011, -018) run on the Node server and are `todo` on the binary until it has a route that reads a body; the 503 page of an unbuilt UI is not asserted by the suite (the Node server finds its UI beside its own `dist/`, the binary under the workspace root of its working directory, so the suite cannot move Node's UI; the difference is intended, see the design's Decisions & Alternatives), and the LAN listener's 60 s and 300 s limits are not run by it (the Rust tests run them with shortened timers). On the suite's cases the two servers decide the same in everything our own code decides. The one framing difference, an HTTP/1.0 keep-alive request kept alive by the binary whatever the body and by the Node server only when the body has a `content-length`, is DSRV-HTTP-006's, and the suite's case uses a file, which both frame by length.
- DSRV-PAR-004 in slices 1a and 1b rewords the leaf text that names Node, `node:http`, `ws` or a JavaScript API as its rule and concerns arguments, listeners, guards, the gate, the body reader, the static files and the docs site; the rest waits for its slice.
- The routes of slices 1a and 1b are, in the order the Node server tries them, the UI bundle (`GET /`, `/assets/*`, `/favicon.svg`), the docs site under `/cohost`, the unlock routes, `GET /health` and the 404, with the 500 of a target that does not parse and of any failed handler, behind the guards, and the LAN listener's allow-list and redirect. The avatar page and the model routes are a later slice. A WebSocket upgrade that passes the guards for `/ws` or `/avatar/ws` is answered as an ordinary request until the feed (slice 2) and the relay (slice 6) accept it.
