# Arrow: control-plane

Service manifest, heartbeat contract and health derivation, start/stop/restart controller with the compose runtime, the stack controller (launch, rebuild, stop-all, restart-all), the lifecycle lock, the `cohostctl` CLI with its latency report, and the compose container healthcheck.

## Status

**Native core control pass (in progress, #416):** 165 specs: 162 `[x]`, 1 `[ ]`, 2 `[D]`. The behavior is being ported to `crates/cohost-control` ([native-core](native-core.md)); the lifecycle lock's acquire became one step under an advisory lock on the data directory, which closes a race of the TypeScript lock (CTRL-LOCK-005, `crates/cohost-control/tests/lock.rs`).

**#416 store credential source (built):** 165 specs: 162 `[x]`, 1 `[ ]`, 2 `[D]`. The settings store as the control plane's credential source is opened at its first call and kept open (CTRL-RUNTIME-019), a failed open is tried again at the next call (CTRL-RUNTIME-020), `close` closes it and a later call reopens it (CTRL-RUNTIME-021), and a call that panicked costs one reopen (CTRL-RUNTIME-022); `crates/cohost-control/src/store_source.rs`, `crates/cohost-control/tests/store_source.rs`.

**#416 buffered exec (built):** 160 specs: 158 `[x]`, 0 `[ ]`, 2 `[D]`. A call of the default exec with no `onOutput` is buffered: it resolves on code 0 with no signal and otherwise rejects with the output, the code and the signal (CTRL-STACK-055), one stream holds at most 16 MiB (CTRL-STACK-056), and a command that ends with code 0 after its timeout's signal was sent has succeeded (CTRL-STACK-057); `crates/cohost-control/tests/process.rs`.

**#402 pull progress (built):** 157 specs: 155 `[x]`, 0 `[ ]`, 2 `[D]`. `decodeBuildLine` keeps a layer event's `parent_id`, `current`, `total` and `percent` (CTRL-STACK-039); `BuildProgress` adds a `pulling` row per image Compose pulls, sums its layers' bytes and marks it `pulled` or `failed` (CTRL-STACK-054), and the first container event ends a row still pulling (CTRL-STACK-024); the launch end-to-end test removes the projects of killed earlier runs (CTRL-STACK-015).

**#403 fixed project name (built):** 156 specs: 154 `[x]`, 0 `[ ]`, 2 `[D]`. The builder passes no `-p`, so every Compose command addresses the project the Compose file names, `cohost`, from any checkout or git worktree (CTRL-STACK-053; deployment DEPLOY-COMPOSE-036).

**#393 no `.env`, control-plane step built:** 155 specs: 153 `[x]`, 0 `[ ]`, 2 `[D]`. The optional services are derived from one store read (CTRL-STACK-025 to -030, `compose.ts`), every Compose command goes through one argv builder with start and observe scopes (CTRL-STACK-031 to -037), Launch removes the containers of services derived off before `up` (CTRL-STACK-034), and `cohostctl` has `compose <args>` and `--advanced` (CTRL-CLI-020, -021).

**#372 settings-store design (docs only, not built):** 120 specs: 114 `[x]`, 4 `[ ]`, 2 `[D]`; projection before and credential delivery after every start, the listener key from the store, `configRefusal` over `checkStore` ([settings-store.md](settings-store.md)). The status paragraphs below describe the code before that design.

Built since the one-place configuration design ([decision](../decisions/config-in-one-place.md)): isolation presets are delivered as `COHOST_ISOLATION` and the stack status reports each running container's overrides (CTRL-STACK-014, -016). Total 120 specs: 103 `[x]`, 15 `[ ]`, 2 `[D]`.

**Build log terminal (built):** 155 specs: 120 `[x]`, 33 `[ ]`, 2 `[D]`. The launch and rebuild `up` runs with `--progress json` (CTRL-STACK-002); its lines are capped at 1 MiB and decoded into build events (CTRL-STACK-020, -038, -039); `BuildProgress` reads rows from BuildKit's step records, single-target builds attributed through Compose's `Image` events (CTRL-STACK-022 to 024, -040, -045 to -048); the pure `BuildTerminal` renders the same events as a 120-column ANSI stream with a live block and a plain-text log (CTRL-STACK-041 to 044, -049 to -052).

**MAPPED**: 155 specs: 120 implemented, 2 deferred (CTRL-LAT-009, CTRL-LAT-010), 33 gaps (#393, docs only, not built). The control plane reads no control token (CTRL-CONFIG-001); `bearerOk` checks a bearer against the settings store's verifier (CTRL-CONFIG-003); the ears listener key comes from the store (CTRL-RUNTIME-017). Around every start it writes the projections and delivers the credentials (CTRL-RUNTIME-014, -018), including to a container Docker restarted since its recorded delivery, and refuses to start anything when the containers cannot be listed; a one-shot whose wait fails is removed (CTRL-RUNTIME-010). The healthcheck reports a unit that waits for its credentials as unhealthy (CTRL-CHECK-001). CTRL-LAT-030 and -031 run through the `perf:baseline` task of deployment #344.

## Orientation

- Design: LLD § Service manifest, Runtime, Controller, Stack controller, Lifecycle lock, Health derivation, Container healthcheck, `cohostctl`, Latency report.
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
- docs/intent/control-plane/control-plane-specs.md (165 specs, prefix `CTRL`: 162 `[x]`, 1 `[ ]`, 2 `[D]`; CTRL-LAT-030 and -031 name the `perf:baseline` task of deployment #344)

### Tests
- packages/control/test/build-progress.test.ts (build output streaming, the line decoder and the `BuildProgress` rows, CTRL-STACK-020 to 024, -038 to 040 and -045 to -048, over the captured Compose output in `packages/control/test/fixtures/compose-json/`), build-terminal.test.ts (the renderer, CTRL-STACK-041 to 044, -049 to -052)
- packages/control/test/cli.test.ts
- packages/control/test/cli-main.test.ts
- packages/control/test/compose.test.ts
- packages/control/test/config.test.ts
- packages/control/test/controller.test.ts
- packages/control/test/health.test.ts
- packages/control/test/health-clock.test.ts
- packages/control/test/healthcheck.test.ts
- packages/control/test/latency.test.ts
- packages/control/test/latency-early.test.ts
- packages/control/test/perf-baseline.test.ts
- packages/control/test/launch.e2e.ts
- packages/control/test/lock.test.ts
- packages/control/test/manifest.test.ts
- packages/control/test/runtime.test.ts
- packages/control/test/stack.test.ts
- packages/control/test/stack-rebuild.test.ts

### Code
- packages/control/src/cli.ts, config-gate.ts, config.ts, controller.ts, docker.ts, health.ts, healthcheck.ts, latency.ts, lock.ts, manifest.ts, runtime.ts, stack.ts, build-progress.ts, build-terminal.ts
- scripts/dev/perf-baseline.sh, scripts/dev/perf-connector.ts (connector mode, CTRL-LAT-030, -031)
- packages/bus/src/index.ts (`Bus.serverTime`, CTRL-CHECK-004), crates/cohost-bus/src/transport.rs (CTRL-CHECK-004)
- Consumers (owned elsewhere): services/dashboard/src/control.ts, routes.ts, stack.ts; docker-compose.yml (`x-ts-service`, realizes CTRL-CHECK-003, not annotated); Dockerfile

## Architecture

**Purpose:** Let the operator see per-service health and start, stop or restart services (compose containers), safely and with an audit trail, from the dashboard or a CLI.

**Key Components:**
1. `manifest.ts` — allow-list of 20 units (12 pnpm services, 8 compose-only), with consumer groups, default start mode, `infra` flag, `requires`, isolation env presets.
2. `runtime.ts` — `ComposeRuntime` (`docker compose up -d|stop|restart`, `--force-recreate` for env overrides, the `consolidate` and `reembed` one-shots), the only runtime; `docker.ts` resolves the Docker executable.
3. `controller.ts` — `ServiceController`: guards (unknown, infra), fresh/resume orchestration with consumer-group reset to `$`, the `requires` closure for isolated starts, `service.lifecycle` audit callback.
4. `stack.ts` — `StackController`: launch, rebuild, stop-all, restart-all, status with restart counts, derived stack state; `build-progress.ts` decodes the `--progress json` lines into build events and reads build rows from them, `build-terminal.ts` renders them as a terminal stream.
5. `lock.ts` — `LifecycleLock` on `data/control.lock` (taken by `cohostctl` for every command but `status` and `latency`).
6. `health.ts` — `HealthTracker`: up, degraded, stale, down, unknown, crash-looping, on a monotonic clock; `withContainerRestarts` overlay.
7. `healthcheck.ts` — compose container healthcheck from the newest heartbeat.
8. `cli.ts` — `cohostctl status | start | stop | restart | latency | consolidate | reembed | launch | rebuild | stop-all | restart-all` (exit 0/1/2).
9. `latency.ts` — speech-path and vision-path latency report from bus history.
10. `config.ts` — `CONTROL_*` parsing and constant-time bearer check (used by the dashboard).

## Spec Coverage

| Category | Spec IDs | Specs | Implemented | Deferred | Gaps |
|----------|----------|-------|-------------|----------|------|
| Service manifest | CTRL-MANIFEST-001 to CTRL-MANIFEST-006 | 6 | 6 | 0 | 0 |
| Runtime adapters | CTRL-RUNTIME-001 to -004, CTRL-RUNTIME-009 to -018 | 14 | 11 | 0 | 3 |
| Controller guards and orchestration | CTRL-GUARD-001, -003 to -008 | 7 | 6 | 0 | 1 |
| Stack controller | CTRL-STACK-001 to CTRL-STACK-057 | 57 | 57 | 0 | 0 |
| Lifecycle lock | CTRL-LOCK-001 to CTRL-LOCK-005 | 5 | 4 | 1 | 0 |
| Control configuration | CTRL-CONFIG-001 to CTRL-CONFIG-003 | 3 | 2 | 0 | 1 |
| Health derivation | CTRL-HEALTH-001 to CTRL-HEALTH-011 | 11 | 11 | 0 | 0 |
| Container healthcheck | CTRL-CHECK-001 to CTRL-CHECK-004 | 4 | 4 | 0 | 0 |
| cohostctl command line | CTRL-CLI-001 to -005, -008 to -021 | 19 | 12 | 0 | 7 |
| Config gate | CTRL-GATE-001 to CTRL-GATE-002 | 2 | 1 | 0 | 1 |
| Latency report | CTRL-LAT-001 to CTRL-LAT-014 | 14 | 12 | 2 | 0 |
| Early-reply latency | CTRL-LAT-018 to CTRL-LAT-033 | 16 | 16 | 0 | 0 |
| Streamed-line latency | CTRL-LAT-015 to CTRL-LAT-017 | 3 | 3 | 0 | 0 |

**Summary:** 155 specs: 120 implemented, 33 gaps (#393), 2 deferred (CTRL-RUNTIME-016 built, #349). The early-reply latency specs (CTRL-LAT-018 to 033, with CTRL-LAT-003 to 005 revised) are implemented. `node scripts/lid-check.mjs` finds no reverse orphans.

## Key Findings

1. **Partial test coverage behind annotated tests** — CTRL-MANIFEST-001 (field shapes, not every id), CTRL-RUNTIME-001 (argv, not timeout or `cwd`), CTRL-HEALTH-007 (no-overwrite on replay untested).
2. **`stopping` depends on a graceful shutdown** — a crash or SIGKILL publishes nothing and the service only goes stale (3x) then down (10x) (SHARED-LIFE-006 to -014).
3. **Single ownership with the bus and shared runtime** — the heartbeat transport and shutdown mechanics are BUS-STREAM-004, BUS-HEALTH-001 and SHARED-LIFE-*; this segment owns what the states mean (CTRL-HEALTH-*) and the healthcheck (CTRL-CHECK-*).
4. **Manifest groups match the subscriptions** — chat and eyes own groups of their own name and chat, eyes and ears default to `fresh`, as every `latest` subscriber does; memory alone is `resume`; `connector-discord` owns none (CTRL-MANIFEST-002).

## Work Required

- Speech engine servers (design 2026-11-16, built in #190): three compose-only units (CTRL-MANIFEST-006), Launch with engine profiles (CTRL-STACK-018) and the Pocket token file (CTRL-STACK-019).
- The chat isolation preset `CHAT_SOURCES=[fake]` is built (CTRL-RUNTIME-009).
### Must Fix
None.

### Should Fix
None.

### Nice to Have
1. Tests for `isLoopback` and the partial gaps in Key Finding 1.
