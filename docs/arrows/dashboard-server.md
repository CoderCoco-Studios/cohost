# Arrow: dashboard-server

The dashboard's HTTP server, gate, feed, avatar relay and config recovery mode as one Rust crate, `cohost-dashboard`, so the dashboard no longer needs a Node process.

## Status

**MAPPED** — 30 specs: 0 implemented, 29 gaps, 1 deferred. The design and specs are written (#417); there is no code and there are no tests. The second of three epics for the desktop app (#365): the native-core crates (#416), then this server, then the app. The server's behavior stays specified by the dashboard leaves' specs and, for `POST /inject/event`, module-contract's MOD-TEST-002 to MOD-TEST-006, which this segment's crate has to meet; of native-core it needs the pure crates, and native-core's last control slice (the facade swap) follows this segment's cutover; this segment owns the layout, the order of the slices, the conformance suite, what replaces what Node supplied, the measurement and the cutover. The design is awaiting the owner's review, in particular the open questions (the terminal crate, the pinned unlock line, the fake Docker).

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
- docs/intent/dashboard-server/dashboard-server-specs.md (30 specs, prefix `DSRV`: 0 `[x]`, 29 `[ ]`, 1 `[D]`)

### Tests
- None yet.

### Code
- None yet.

## Architecture

**Purpose:** Give the dashboard one Rust server that the desktop app links and a headless binary runs, with the behavior of the Node server it replaces shown by a suite that runs the same assertions against both.

**Key components:** the crate and its binary, the two listeners and one handler, the route slices in their order, the replacements for what Node supplied (raw early answers, request timeouts, WebSocket queues, URL rules, the build terminal, the event schemas, the logging sink), the bearer check through the store's checker, the standalone unlock-link CLI, the conformance suite, the measurement and the cutover.

## Notes

- The Node server stays the only server the owner runs until the last slice (DSRV-ORD-001).
