# Arrow: control-plane

Service manifest, heartbeat contract and health derivation, start/stop/restart controller with the compose runtime, the stack controller (launch, rebuild, stop-all, restart-all and the memory one-shots), the lifecycle lock, the latency report, and the compose container healthcheck. The control plane is the Rust crate `cohost-control`, which the desktop app's dashboard server links; it has no command line.

## Status

**MAPPED.** 171 specs: 162 `[x]`, 7 `[ ]`, 2 `[D]`. Of the `[x]` lines, 22 are retired numbers that specify nothing: CTRL-RUNTIME-015, CTRL-STACK-019, and the twenty numbers of the removed command line (CTRL-CLI-001 to -005 and -008 to -021, CTRL-LAT-001), which stay defined only while `@spec` annotations in `packages/control/src/cli.ts`, its tests and four files of the crate cite them, and go with that code. The gaps: CTRL-MANIFEST-007 (the generated manifest file), CTRL-RUNTIME-023, CTRL-STACK-059, CTRL-STACK-060 and CTRL-STACK-061 (the `reembed` and `reflect` stack actions, the `reflect` one-shot and the `data/memory` directory made before it), CTRL-STACK-015 (the launch end-to-end test runs the TypeScript stack controller, not the crate's) and CTRL-GATE-001 (the refusal text names the app's recovery screen alone). The deferred lines are CTRL-LAT-009 and CTRL-LAT-010.

The behavior is the crate's, and the dashboard server runs it: the lifecycle lock it takes is the Rust one, with the advisory lock on the data directory (CTRL-LOCK-005, `crates/cohost-control/tests/lock.rs`). A spec's test pointer names a Rust test, except the container healthcheck's and the Compose file's, whose tests are TypeScript. `packages/control` still holds the TypeScript implementation and the command line beside the healthcheck and the unit runner; they are deleted with the code change that follows this design ([native-core](native-core.md)), and so is the crate's copy of the health test (`healthcheck.rs`, of which the `waiting for credentials` constant stays).

- **Token and credentials.** The control plane reads no control token (CTRL-CONFIG-001); `bearerOk` checks a bearer against the settings store's verifier (CTRL-CONFIG-003); the ears listener key comes from the store (CTRL-RUNTIME-017). Around every start it writes the projections and delivers the credentials (CTRL-RUNTIME-014, -018), including to a container Docker restarted since its recorded delivery, and refuses to start anything when the containers cannot be listed; a one-shot whose wait fails is removed (CTRL-RUNTIME-010). The healthcheck reports a unit that waits for its credentials as unhealthy (CTRL-CHECK-001). In the crate, the settings store as the credential source is opened at its first call and kept open (CTRL-RUNTIME-019), a failed open is tried again at the next call (CTRL-RUNTIME-020), `close` closes it and a later call reopens it (CTRL-RUNTIME-021), and a call that panicked costs one reopen (CTRL-RUNTIME-022); `crates/cohost-control/src/store_source.rs`.
- **Compose commands.** The optional services are derived from one store read (CTRL-STACK-025 to -030, `compose.ts`); every Compose command goes through one argv builder with start and observe scopes (CTRL-STACK-031 to -037) and passes no `-p`, so it addresses the project the Compose file names, `cohost`, from any checkout or git worktree (CTRL-STACK-053; deployment DEPLOY-COMPOSE-036). Launch removes the containers of services derived off before `up` (CTRL-STACK-034). Isolation presets are delivered as `COHOST_ISOLATION`, and the stack status reports each running container's overrides (CTRL-STACK-014, -016). Redis and Postgres are behind the app's `--advanced` start flag (CTRL-GUARD-003, CTRL-CONFIG-002).
- **Exec.** A call of the default exec with no `onOutput` is buffered: it resolves on code 0 with no signal and otherwise rejects with the output, the code and the signal (CTRL-STACK-055), one stream holds at most 16 MiB (CTRL-STACK-056), and a command that ends with code 0 after its timeout's signal was sent has succeeded (CTRL-STACK-057).
- **Build output.** The launch and rebuild `up` runs with `--progress json` (CTRL-STACK-002); its lines are capped at 1 MiB and decoded into build events (CTRL-STACK-020, -038, -039), a layer event keeping its `parent_id`, `current`, `total` and `percent`. `BuildProgress` reads rows from BuildKit's step records, single-target builds attributed through Compose's `Image` events (CTRL-STACK-022 to 024, -040, -045 to -048), and adds a `pulling` row per image Compose pulls, summing its layers' bytes and marking it `pulled` or `failed` (CTRL-STACK-054); the first container event ends a row still pulling (CTRL-STACK-024). The pure `BuildTerminal` renders the same events as a 120-column ANSI stream with a live block and a plain-text log (CTRL-STACK-041 to 044, -049 to -052). The launch end-to-end test removes the projects of killed earlier runs (CTRL-STACK-015).
- **One-shots.** Consolidate, Re-embed and Reflect are stack actions over three Compose one-shots of the `maintenance` profile (CTRL-RUNTIME-010, -011, -023, CTRL-STACK-059, -060); before a Reflect the crate creates `data/memory`, the directory the one-shot mounts for the personality outbox (CTRL-STACK-061). The crate has the `consolidate` and `reembed` runtime one-shots and the `consolidate` stack action; `reflect` and the `reembed` stack action are not built.
- **Latency.** The report is the crate's `latency_report` over `BusLink::recent_events` (CTRL-LAT-002 to -033); the dashboard serves it on the read route `GET /latency` (dashboard DASH-SRV-HTTP-022 to -024) and the baseline harness reads that route (deployment DEPLOY-TOOL-030). CTRL-LAT-030 and -031 run through the `perf:baseline` mise task.

## Orientation

- Design: LLD § Service manifest, Runtime, Controller, Stack controller, Lifecycle lock, Health derivation, Container healthcheck, Config gate and configuration, Latency report.
- The manifest has 20 units: twelve pnpm application services (`connector-discord` and `tools` among them) and eight compose-only units. The host-run dashboard is not a unit.
- The heartbeat publisher is `startHeartbeat` in `packages/shared/src/lifecycle.ts`, called from `packages/shared/src/boot.ts`; its mechanics are SHARED-LIFE-006 to SHARED-LIFE-014 ([shared-runtime.md](shared-runtime.md)). What a published state means to an observer is CTRL-HEALTH-*.
- Compose side: the `x-ts-service` anchor in `docker-compose.yml` realizes CTRL-CHECK-003 and passes the isolation preset through (CTRL-RUNTIME-009); the `Dockerfile` bakes `SERVICE` into the image. Both belong to [deployment.md](deployment.md) (DEPLOY-HC-001, DEPLOY-COMPOSE-017).
- The dashboard consumes the stack controller (DASH-HOST-STACK-*, [dashboard/host.md](dashboard/host.md)); the readiness wait relies on the Compose healthcheck.
- Original proposal, superseded by the LLD: docs/plans/control-plane.md.

## References

### HLD
- docs/high-level-design.md

### LLD
- docs/intent/control-plane/control-plane-design.md

### EARS
- docs/intent/control-plane/control-plane-specs.md (171 specs, prefix `CTRL`: 162 `[x]`, 7 `[ ]`, 2 `[D]`; CTRL-LAT-030 and -031 name the `perf:baseline` mise task)

### Tests
- crates/cohost-control/tests/: manifest.rs, runtime.rs, provision.rs, provision_files.rs, store_source.rs, controller.rs, bus_link.rs, compose.rs, docker.rs, stack.rs, launch.rs, process.rs, lines.rs, build_events.rs, build_progress.rs, build_terminal.rs (the last four over the captured Compose output in `packages/control/test/fixtures/compose-json/`), lock.rs, lock_default_dir.rs, gate.rs, health.rs, latency.rs
- packages/control/test/healthcheck.test.ts (CTRL-CHECK-001, -002, -004)
- packages/control/test/compose.test.ts (the Compose file's healthcheck and isolation pass-through, CTRL-CHECK-003, CTRL-RUNTIME-009)
- packages/control/test/perf-baseline.test.ts

### Code
- crates/cohost-control/src/: manifest.rs, controller.rs, runtime.rs, provision.rs, store_source.rs, deliveries.rs, compose.rs, docker.rs, exec.rs, process.rs, stack.rs, build_events.rs, build_progress.rs, build_terminal.rs, lines.rs, lock.rs, health.rs, latency.rs, gate.rs, config.rs, bus.rs, logs_dir.rs
- packages/control/src/healthcheck.ts, run-unit.ts
- scripts/dev/perf-baseline.sh, scripts/dev/perf-connector.ts (connector mode, CTRL-LAT-030, -031)
- packages/bus/src/index.ts (`Bus.serverTime`, CTRL-CHECK-004), crates/cohost-bus/src/transport.rs (CTRL-CHECK-004)
- Consumers (owned elsewhere): crates/cohost-dashboard/src/start.rs, routes.rs, stack.rs, stack_routes.rs, deliver.rs; docker-compose.yml (`x-ts-service`, realizes CTRL-CHECK-003, not annotated); Dockerfile

## Architecture

**Purpose:** Let the operator see per-service health and start, stop or restart services (compose containers), safely and with an audit trail, from the desktop app.

**Key Components:**
1. `manifest.rs` — allow-list of 20 units (12 pnpm services, 8 compose-only), with consumer groups, default start mode, `infra` flag, `requires`, isolation env presets; the crate's `generate` program writes it to `build/native/control.manifest.json` for TypeScript tests.
2. `runtime.rs` — `ComposeRuntime` (`docker compose up -d|stop|restart`, `--force-recreate` for env overrides, the `consolidate`, `reembed` and `reflect` one-shots), the only runtime; `docker.rs` resolves the Docker executable.
3. `controller.rs` — `ServiceController`: guards (unknown, infra), fresh/resume orchestration with consumer-group reset to `$`, the `requires` closure for isolated starts, `service.lifecycle` audit callback.
4. `stack.rs` — `StackController`: launch, rebuild, stop-all, restart-all, the one-shot actions, status with restart counts, derived stack state; `build_progress.rs` decodes the `--progress json` lines into build events and reads build rows from them, `build_terminal.rs` renders them as a terminal stream.
5. `lock.rs` — `LifecycleLock` on `data/control.lock`, taken by the dashboard for every lifecycle action.
6. `health.rs` — `HealthTracker`: up, degraded, stale, down, unknown, crash-looping, on a monotonic clock; `withContainerRestarts` overlay.
7. `packages/control/src/healthcheck.ts` — compose container healthcheck from the newest heartbeat, the health test's one implementation.
8. `latency.rs` — speech-path and vision-path latency report from bus history.
9. `gate.rs`, `config.rs` — the config gate's refusal, the `advanced` switch and the bearer check against the store's verifier (used by the dashboard).

## Spec Coverage

| Category | Spec IDs | Specs | Implemented | Deferred | Gaps |
|----------|----------|-------|-------------|----------|------|
| Service manifest | CTRL-MANIFEST-001 to CTRL-MANIFEST-007 | 7 | 6 | 0 | 1 |
| Runtime adapters | CTRL-RUNTIME-001 to -004, CTRL-RUNTIME-009 to -023 | 19 | 18 | 0 | 1 |
| Controller guards and orchestration | CTRL-GUARD-001, -003 to -008 | 7 | 7 | 0 | 0 |
| Stack controller | CTRL-STACK-001 to CTRL-STACK-061 | 61 | 57 | 0 | 4 |
| Lifecycle lock | CTRL-LOCK-001 to CTRL-LOCK-005 | 5 | 5 | 0 | 0 |
| Control configuration | CTRL-CONFIG-001 to CTRL-CONFIG-003 | 3 | 3 | 0 | 0 |
| Health derivation | CTRL-HEALTH-001 to CTRL-HEALTH-011 | 11 | 11 | 0 | 0 |
| Container healthcheck | CTRL-CHECK-001 to CTRL-CHECK-004 | 4 | 4 | 0 | 0 |
| Retired command-line numbers | CTRL-CLI-001 to -005, -008 to -021 | 19 | 19 | 0 | 0 |
| Config gate | CTRL-GATE-001 to CTRL-GATE-002 | 2 | 1 | 0 | 1 |
| Latency report | CTRL-LAT-001 to CTRL-LAT-014 (CTRL-LAT-001 a retired number) | 14 | 12 | 2 | 0 |
| Early-reply latency | CTRL-LAT-018 to CTRL-LAT-033 | 16 | 16 | 0 | 0 |
| Streamed-line latency | CTRL-LAT-015 to CTRL-LAT-017 | 3 | 3 | 0 | 0 |

**Summary:** 171 specs: 162 implemented (22 of them retired numbers), 7 gaps (CTRL-MANIFEST-007, CTRL-RUNTIME-023, CTRL-STACK-015, -059, -060, -061, CTRL-GATE-001), 2 deferred (CTRL-LAT-009, -010). `node scripts/lid-check.mjs` finds no reverse orphans.

## Key Findings

1. **Partial test coverage behind annotated tests** — CTRL-MANIFEST-001 (field shapes, not every id), CTRL-RUNTIME-001 (argv, not timeout or `cwd`), CTRL-HEALTH-007 (no-overwrite on replay untested). CTRL-STACK-017, CTRL-LOCK-004 and CTRL-GATE-002 have no test that cites them in the crate; the dashboard server's tests of DASH-HOST-STACK-009 and DASH-HOST-RCV-019 exercise the last two.
2. **`stopping` depends on a graceful shutdown** — a crash or SIGKILL publishes nothing and the service only goes stale (3x) then down (10x) (SHARED-LIFE-006 to -014).
3. **Single ownership with the bus and shared runtime** — the heartbeat transport and shutdown mechanics are BUS-STREAM-004, BUS-HEALTH-001 and SHARED-LIFE-*; this segment owns what the states mean (CTRL-HEALTH-*) and the healthcheck (CTRL-CHECK-*).
4. **Manifest groups match the subscriptions** — chat and eyes own groups of their own name and chat, eyes and ears default to `fresh`, as every `latest` subscriber does; memory alone is `resume`; `connector-discord` owns none (CTRL-MANIFEST-002).

## Work Required

### Must Fix
1. CTRL-RUNTIME-023, CTRL-STACK-059, CTRL-STACK-060, CTRL-STACK-061: `ComposeRuntime.reflect`, the `reembed` and `reflect` stack actions and kinds, `reflect` among `ONE_SHOTS`, and `data/memory` created before the `reflect` run, with Rust tests. The `reflect` Compose service is deployment's, the routes and the refusal while memory runs are the dashboard host's, and applying the outbox after a Reflect is the dashboard server's.
2. CTRL-MANIFEST-007: the crate's `generate` program and its Rust test (native-core CORE-SCH-009 wires it into `build:native`).
3. CTRL-GATE-001: the refusal text in `gate.rs` and its test (`crates/cohost-control/tests/gate.rs` asserts the text that names `mise run config:check`).
4. CTRL-STACK-015: the launch end-to-end test (`packages/control/test/launch.e2e.ts`) as an ignored Rust test of the crate's `StackController` (`crates/cohost-control/tests/launch_e2e.rs`), which the `test:launch` task runs (deployment DEPLOY-TOOL-012).
5. Delete the TypeScript control plane and the command line from `packages/control`, the crate's `healthcheck.rs` but for the constant, and with them the retired numbers' lines and annotations.

### Should Fix
None.

### Nice to Have
1. Tests for the partial gaps in Key Finding 1.
