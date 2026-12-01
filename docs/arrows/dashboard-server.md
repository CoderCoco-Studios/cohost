# Arrow: dashboard-server

The dashboard's HTTP server, gate, feed, avatar relay and config recovery mode as one Rust crate, `cohost-dashboard`, so the dashboard no longer needs a Node process.

## Status

**MAPPED** — 25 specs: 0 implemented, 24 gaps, 1 deferred. The design and specs are written (#417); there is no code and there are no tests. The second of three epics for the desktop app (#365): the native-core crates (#416), then this server, then the app. The server's behavior stays specified by the dashboard leaves' specs, which this segment's crate has to meet; this segment owns the layout, the order of the slices, the conformance suite, what replaces what Node supplied, the measurement and the cutover. The design is awaiting the owner's review, in particular the open questions (the terminal crate, the logging rule, the pinned unlock line, the fake Docker).

## Orientation

- Design: [dashboard-server-design.md](../intent/dashboard-server/dashboard-server-design.md), with the HLD's Native layer and tenets 11 and 12.
- Cross-segment edges: the behavior is the dashboard leaves' (`DASH-SRV`, `DASH-HOST`, `DASH-SET`, `DASH-VIEWERS`, `DASH-SAY`, `DASH-AV`, `DASH-BODY`, `DASH-SHELL-UNL`); the crates it links are native-core's; the app that runs it is desktop-app's. Each slice rewords the leaf text that names Node when it lands (DSRV-PAR-004).
- The measurement baseline (DSRV-GATE-001): the Node server's figures, recorded here before the crate's first code lands. The Node dashboard (`node services/dashboard/dist/index.js`) as it stood at commit `075f54a`, Node 26.13.1, x86_64 Linux, 4 cores, a settings store seeded from `config/` with a control token and free ports, no Docker and no stack (so the stack probe fails as it does with Docker stopped), the UI built; two runs of 30 start-time launches and 10 resident-set launches, the two runs averaged:

  | Figure | Median | 95th percentile | Runs |
  |---|---|---|---|
  | Process start to both listeners accepting connections | 304.0 ms | 387.5 ms | 30 |
  | Resident set after the server has been up 10 s with the UI's files fetched and one `/ws` client connected | 111.7 MiB | 112.3 MiB | 10 |

  The benchmark is `mise run bench:dashboard` (`scripts/dev/dashboard-bench.ts`); `--cmd "<program> <args>"` measures another build, and with `--compare` it exits 1 when a median is greater than its row (DSRV-GATE-002).

## References

### HLD
- docs/high-level-design.md (Segments table, platform: dashboard-server; Native layer; tenets 11 and 12)

### LLD
- docs/intent/dashboard-server/dashboard-server-design.md

### EARS
- docs/intent/dashboard-server/dashboard-server-specs.md (25 specs, prefix `DSRV`: 0 `[x]`, 24 `[ ]`, 1 `[D]`)

### Tests
- None yet.

### Code
- None yet.

## Architecture

**Purpose:** Give the dashboard one Rust server that the desktop app links and a headless binary runs, with the behavior of the Node server it replaces shown by a suite that runs the same assertions against both.

**Key components:** the crate and its binary, the two listeners and one handler, the route slices in their order, the replacements for what Node supplied (raw early answers, WebSocket queues, URL rules, the build terminal, the event schemas), the conformance suite, the measurement and the cutover.

## Notes

- The Node server stays the only server the owner runs until the last slice (DSRV-ORD-001).
