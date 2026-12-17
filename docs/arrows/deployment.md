# Arrow: deployment

Compose topology, the single parameterised Dockerfile, the project's toolchains and command surface (`mise.toml`), the Linux installer, CI workflows (including the docs site's build and Pages deploy; the site itself is [docs-site](docs-site.md)), workspace/TypeScript build setup, and the licensing and contribution rules (AGPL-3.0-only plus an owner-reserved commercial licence, an individual CLA).

## Status

**MAPPED.** 261 specs: 253 `[x]`, 8 `[ ]`, 0 `[D]`. Open besides the manual checks: DEPLOY-COMPOSE-020 (mouth's outputs mount) and DEPLOY-HOST-008 (the full list of host libraries). The gaps are the manual Docker-host checks DEPLOY-ENG-018, -020, -034, -035, DEPLOY-COMPOSE-048 and DEPLOY-NET-006. The edge builds are built: `.github/workflows/edge.yml` runs the release's build steps at `<next>-edge.<run>` on every push to `main` and `edge:publish` replaces the prerelease tagged `edge` (DEPLOY-EDGE-001 to -008, tested in `packages/config/test/edge.test.ts` and `release.test.ts`); a real edge run is the owner's to see on the first merge. The installed-app decision ([decision](../decisions/installed-app.md)) is built: the installer's next steps say a checkout's Launch builds the images (DEPLOY-INST-008), and the docs pages describe the installed app, its data folder and updating it (DEPLOY-HOST-003, -007, DEPLOY-README-003). The release is built: `.github/workflows/release.yml`, started by hand on `main`, cuts the release (`release:plan` with git-cliff under `cliff.toml`, the AI summary, `release:notes`, `release:bump`, `release:tag` with the release App's token) and builds the tag it pushed (the other `release:*` tasks of `scripts/release.mjs` and `app:bundle`) into a draft GitHub Release; it runs as a dry run on a pull request that changes what it builds from, and `replay` rewrites an existing release's notes (DEPLOY-REL-001 to -021, tested in `packages/config/test/release.test.ts`), and `release:compose` writes the installed Compose file with every application image pinned by digest (DEPLOY-COMPOSE-014). A real release run (the App installed with its variable and secret, the App a bypass actor of `main`'s ruleset), its GHCR push, the packages' public visibility and the anonymous pull are the owner's to run. The one operator surface ([decision](../decisions/one-operator-surface.md)) is built: the Compose comments name the app and give no command (DEPLOY-COMPOSE-041), the smoke run writes its own projections from a temporary store (DEPLOY-SECRET-011, `scripts/dev/smoke-project.ts`), `app` is the only operating task (DEPLOY-TOOL-009, -022, -024, -029, -031), the installer installs and builds only (`scripts/install.sh`: DEPLOY-INST-007, -011, -019, -020), and ears publishes its audio listener on `127.0.0.1:8765` and binds every interface inside its container through the `--http-host 0.0.0.0` of its command (DEPLOY-COMPOSE-042, -043).

- **One version.** The root `package.json`'s `version` is the version of the workspace, the nine crates under `crates/` take theirs from the root `Cargo.toml`'s `[workspace.package]`, and the toolchain test holds that line, every workspace `package.json` and the two example crates to it (DEPLOY-REPO-009; `versionProblems` in `packages/config/test/toolchain.test.ts`).
- **Compose.** `docker-compose.yml` declares `name: cohost` and the GPU overlay names none, so a worktree or a checkout under another folder name addresses the same `cohost-*` containers and `cohost_*` volumes (DEPLOY-COMPOSE-036). No application service has a `build:`: each runs the published image of its build, `ghcr.io/codercoco-studios/cohost-<build>:${COHOST_VERSION}`, twelve images in all, the one-shots `models`, `consolidate`, `reembed` and `reflect` on `cohost-memory`; the three engines keep their `build:` and are tagged `cohost-<service>:<upstream>-${COHOST_VERSION}`, labelled with the app's version (DEPLOY-COMPOSE-037, -044, -045). The development overlay `docker-compose.build.yml`, which the app adds in a checkout, builds every published image from `${COHOST_SOURCE_DIR}` as `cohost-<build>:dev` (DEPLOY-COMPOSE-046), and the `Dockerfile`'s runtime stage labels each image with its `VERSION` and source (DEPLOY-IMG-016). Compose mounts each unit's projection and a `/run/cohost` tmpfs, carries no operator credential, and has no `.env`, `.env.example` or `env_file` (DEPLOY-COMPOSE-035, DEPLOY-REPO-008); the environment blocks carry constants only and no `COHOST_DATA_DIR`, and the only interpolated variables are the five the app sets on every command plus, in the overlay alone, `COHOST_SOURCE_DIR` (DEPLOY-COMPOSE-002, -003, -035). The `x-ts-service-base` anchor's `command` and the one-shots' own commands end with `--config-dir /app/config`, and no Compose file sets `CONFIG_DIR` (DEPLOY-COMPOSE-038, -002, -003, -026). The GPU overlay, the optional services' profiles and the engine images are passed by the control plane at Launch from the settings (control-plane CTRL-STACK-025 to -034). `tools` joins only a `tools-redis` network holding `redis` (DEPLOY-NET-001 to -006; DEPLOY-NET-005 is met by `docs/guide/connect/mcp.md`). The operator credentials file and its mounts are retired (DEPLOY-SECRET-*); `.gitignore` and `.dockerignore` keep plaintext settings and credential files out (DEPLOY-REPO-007).
- **Installer and tasks.** The installer installs the toolchain, builds (the app included) and builds the docs; it writes no configuration file, runs no Compose command, pulls no image and opens no settings store, all of which the app's first run and first Launch do (DEPLOY-INST-007, -008, -020; DEPLOY-INST-005 and -006 retired). `app` is the only task that operates an installed cohost (DEPLOY-TOOL-029): there is no task for Compose, the memory one-shots, the settings store, credential delivery or the desktop audio helper, which `build:helper` builds and the app starts (DEPLOY-TOOL-031). The baseline harness is a developer rig that runs plain Compose itself and reads the latency report from the app's `GET /latency` (DEPLOY-TOOL-030). The dev tasks run the unit runner, which passes `--config-dir` (DEPLOY-TOOL-014). The dashboard's exposure switches are `mise run app` flags (DEPLOY-TOOL-025; DEPLOY-HOST-002 retired). The test tasks run with temporary data, config and key paths and `COHOST_TEST_ENV=1`, under which the store has no default key path and `CONFIG_DIR`, `COHOST_DATA_DIR` and `COHOST_KEY_FILE` are honoured, and a structural test holds every hand-built test environment that starts a store-opening program to naming `COHOST_KEY_FILE` (DEPLOY-TOOL-022). `app` is `raw`, so the unlock link the app prints reaches the terminal as written and an interrupt reaches its shutdown (DEPLOY-TOOL-024).
- **Toolchains and commands.** `mise.toml` pins Node, Zig, Python and watchexec, reads pnpm from `packageManager` and Rust from `rust-toolchain.toml`, and its `[tasks]` are the one command surface: no `package.json` has a `scripts` block. `mise.lock` holds the locked tool versions, and native code compiles and links through Zig by the wrappers `scripts/zig-cc`, `scripts/zig-cxx` and `scripts/zig-ar`. `scripts/fetch-mise.sh` downloads mise at a pinned version and verifies it against `scripts/mise-release-key.asc` before unpacking it; `scripts/doctor.sh` (`mise run doctor`) checks the system prerequisites of HLD Tenet 14 and installs nothing. `scripts/install.sh` bootstraps mise per user, installs system-wide only those prerequisites and runs the same tasks the `Dockerfile` stages and every workflow step run. `packages/config/test/toolchain.test.ts` holds the pins, the task graph, the `Dockerfile` and the workflows to the specs (DEPLOY-TOOL-001 to -021, DEPLOY-TOOL-023, DEPLOY-INST-015, -016, DEPLOY-CI-012 and the toolchain clauses of DEPLOY-IMG-001, -006, DEPLOY-INST-004, -007, -008, -009, -011, -012, -014, DEPLOY-CI-001 to -004, -006, -007, DEPLOY-SECRET-006, DEPLOY-REPO-002, -006, DEPLOY-HOST-003 to -005 and DEPLOY-README-006); `typecheck` also checks every test directory (DEPLOY-TOOL-023). The `Dockerfile`'s `native` stage copies `mise.toml` and `mise.lock` with `rust-toolchain.toml` before `mise install --locked rust zig`, since Zig's version and the locked downloads live in them (DEPLOY-IMG-001).
- **Linting.** `mise run lint` is `lint:ts` (`typecheck`, then `oxlint --type-aware --deny-warnings`) and `lint:rust`; `.oxlintrc.json` holds the rule set (the `correctness` and `suspicious` categories and the promise rules at `error`, each rule turned off with its reason), a `tsconfig.json` in each test directory gives tsgolint the project's compiler options for tests, and CI's `mise run lint` step fails on any finding. `packages/config/test/lint.test.ts` holds the configuration to DEPLOY-LINT-001 to -010; `tsconfig.base.json` sets `noImplicitReturns`, the check `typescript/consistent-return` would duplicate (DEPLOY-LINT-008), the workspace, the UI type check and the UI bundle are on ES2024 with `no-array-sort` and `no-array-reverse` on (DEPLOY-LINT-009), and the dashboard UI is linted with the `react` plugin and the two `react-hooks` rules (DEPLOY-LINT-010).
- **CI.** No workflow installs a system package: the desktop audio helper's Linux back end speaks the PulseAudio protocol through the pure-Rust `pulseaudio` client (ears EARS-SRC-023), so every workflow step is an action or one `mise run` (DEPLOY-CI-001, DEPLOY-CI-012). The smoke script runs under its own project, `docker compose -p cohost-smoke -f docker-compose.yml -f docker-compose.build.yml`, building the overlay's images from the working tree, so its `down -v` cannot touch the stack (DEPLOY-CI-002), and the workflow restores the Cargo cache before it, because the smoke's projection step builds the native addons on the runner (DEPLOY-CI-018). The `cla` workflow runs `scripts/cla/cla.mjs` from the base commit through `mise run cla` and keeps the `cla-signatures` record format (DEPLOY-CI-005, DEPLOY-CI-013 to -017); it is tested on fixtures against a mocked GitHub API (`packages/config/test/cla.test.ts`).
- **Speech engine servers.** Three opt-in Compose profiles (`pocket`, `nemotron`, `kyutai`) build and run Pocket TTS, NeMo-Speech.cpp and `moshi-server`: image names `cohost-<service>:<upstream>-<app version>`, sources pinned by full commit SHA or exact crate version, loopback ports, weight-cache volumes, GPU overlay entries, healthchecks and the Pocket token path are DEPLOY-ENG-001 to -018; the two-stage build of the Nemotron and Kyutai images (build stage on the CUDA development image, final stage on the CUDA base image at the same version, what the final stage holds, cache mounts, `ARG` order) is DEPLOY-ENG-006, -021 to -027, -030 to -033, -036 and -037 (-028 and -029 are not used); the pin checks in `scripts/lid-check.mjs` are DEPLOY-CI-010 and -011. The readiness checks and the library and start checks of the two images (DEPLOY-ENG-034, -035) are manual. Unverified: the servers' cache paths, VRAM, the Pocket and NeMo-Speech.cpp build times and whether the Pocket download needs the token.
- **Docs.** The docs site describes the settings store, the settings and the flags (DEPLOY-README-002 to -005, -007, DEPLOY-HOST-003, -004), and the installed app, its data folder and its updates (DEPLOY-HOST-007).

## Orientation

- Design: LLD § Compose topology (services, profiles, isolation pass-through, healthcheck, `models`, `consolidate`, `reembed`, `reflect`), § Host-run dashboard, § Toolchains and commands, § Image build, § Installer, § Build, test and CI, § Docs site (the CI side only), § Licensing and contribution.
- The docs site's pages, checks and README shape are [docs-site](docs-site.md) (`DOCS-*`). The deployment specs that name a site page (DEPLOY-HOST-003, -004, DEPLOY-README-002, -003, -005, -006, DEPLOY-INST-011) carry what the page must say about this segment's files.
- The dashboard is not a Compose service; its start task is `mise run app` (DESK-BLD-*; DEPLOY-HOST-001 and -006 retired) and its flags are DEPLOY-TOOL-025. The `app` task rebuilds the docs site first when it changed, because the dashboard serves the build at `/cohost/` (dashboard DASH-SRV-DOCS-*). Dashboard owner decisions: [dashboard host](../intent/dashboard/host/host-design.md#host-process-and-stack-control) § Host process and stack control and its [decision doc](../intent/dashboard/decisions/standalone-dashboard.md).
- The listening/speaking split (`ears`, `mouth`, `connector-discord`) is in [mouth.md](mouth.md) and [connections.md](connections.md): DEPLOY-COMPOSE-001, -004, -017, -020, -023, DEPLOY-REPO-001 and DEPLOY-README-004, -005 carry it into this segment. The Compose Discord connector service is `connector-discord`.
- The control plane's stack controller runs `docker compose up -d --remove-orphans` (with `--build` in a checkout, after a `pull` of the missing published images in an install; CTRL-STACK-002, -064, -065) and `docker compose stop` against this Compose file, and the container healthcheck binary is `packages/control/dist/healthcheck.js` (see [control-plane.md](control-plane.md)).
- `.github/cla/signatures.json` (DEPLOY-CI-005, DEPLOY-LIC-003) is not in the `main` tree: the `cla` workflow writes it on the `cla-signatures` branch.

## References

### HLD
- docs/high-level-design.md (Segments table, operator / deployment)

### LLD
- docs/intent/deployment/deployment-design.md

### EARS
- docs/intent/deployment/deployment-specs.md (223 specs, prefix `DEPLOY`: 217 `[x]`, 6 `[ ]`, 0 `[D]`)

### Tests
- packages/config/test/compose-standalone.test.ts
- packages/config/test/compose-consolidate.test.ts
- packages/config/test/compose-reflect.test.ts (DEPLOY-COMPOSE-040: the `reflect` one-shot, its mounts and the `./data/memory` directory no other service mounts)
- packages/config/test/compose-models.test.ts
- packages/config/test/compose-chat-data.test.ts
- packages/config/test/compose-avatar.test.ts (DEPLOY-COMPOSE-028: the avatar service publishes no port and mounts only `./config`)
- packages/config/test/compose-engines.test.ts (the engine servers' Compose, Dockerfile and script checks)
- packages/config/test/installer.test.ts
- packages/config/test/lid-check.test.ts
- packages/config/test/stage-runtime.test.ts (`scripts/stage-runtime.mjs` over a fixture workspace, DEPLOY-TOOL-028)
- packages/config/test/image-imports.test.ts (`scripts/check-image-imports.mjs` against fixture trees, DEPLOY-IMG-015)
- packages/config/test/perf-baseline.test.ts (the baseline harness run in a throwaway checkout over stand-ins for Docker, curl and the app, DEPLOY-TOOL-030)
- packages/config/test/toolchain.test.ts (the `mise.toml` pins and tasks, `mise.lock`, the Zig wrappers, the `Dockerfile` stages and the workflows' `mise run` steps)
- packages/control/test/compose.test.ts
- packages/control/test/healthcheck.test.ts (control-plane's file, cited from DEPLOY-HC-002 by a `<!-- test: -->` pointer, not annotated here)
- scripts/compose-smoke.sh (run by `.github/workflows/compose-smoke.yml`; guards DEPLOY-IMG-002, DEPLOY-IMG-003 and, in a built image, DEPLOY-IMG-007, -008, -010, -011, -013 and -015)
- packages/config/test/cla.test.ts (`scripts/cla/cla.mjs` against a mocked GitHub API, and the `cla` workflow's shape; the workflow itself runs only on `pull_request_target` from the base branch)

### Code
Files carrying `@spec DEPLOY-` annotations (trailing comments on mapping keys in the Compose files, appended to existing comment lines in `Dockerfile` and `scripts/install.sh`, full comment lines elsewhere):
- docker-compose.yml, docker-compose.gpu.yml, Dockerfile, .dockerignore
- docker/tts-pocket/entrypoint.sh, docker/stt-nemotron/Dockerfile, docker/stt-kyutai/Dockerfile (the engine servers, DEPLOY-ENG-*)
- mise.toml, scripts/zig-cc, scripts/zig-cxx, scripts/zig-ar, scripts/fetch-mise.sh, scripts/doctor.sh
- scripts/install.sh, scripts/compose-smoke.sh, scripts/stage-runtime.mjs, scripts/check-image-imports.mjs, scripts/lid-check.mjs, scripts/cla/cla.mjs, scripts/dev/bus-pub.ts, scripts/dev/bus-tail.ts, scripts/dev/stub-llm.ts, scripts/dev/stub-tts.ts, scripts/dev/perf-baseline.sh
- .github/workflows/test.yml, .github/workflows/compose-smoke.yml, .github/workflows/lid-check.yml, .github/workflows/pages.yml, .github/workflows/cla.yml, .github/workflows/docs-build.yml

Cited from the specs with `<!-- impl: -->` (files owned elsewhere or plain data): package.json, pnpm-workspace.yaml, tsconfig.json, tsconfig.base.json, services/dashboard/tsconfig.json, .gitignore, LICENSE, CONTRIBUTING.md, CLA.md, COMMERCIAL.md, README.md, .github/workflows/cla.yml, docs/.vitepress/config.ts (DEPLOY-LIC-004's footer), packages/control/src/healthcheck.ts

Cited from the specs, not annotated: docs/guide/tune/model.md (DEPLOY-README-002, a docs-site page). The test of DEPLOY-README-005 in `packages/config/test/compose-chat-data.test.ts` reads `docs/guide/connect/discord.md`.

## Architecture

**Purpose:** Turn the repository into a running stack (Compose), a verified build (CI), a published site (Pages) and a licensed, contributable project (AGPL-3.0-only plus a commercial licence; CLA). Owns no cohost runtime logic.

**Key Components:**
1. `docker-compose.yml` — 5 infra services (redis, postgres, ollama, tts, stt), the one-shot `models`, the `maintenance`-profile one-shots `consolidate`, `reembed` and `reflect` (memory image; `reflect` alone mounts `./data/memory`, for the personality outbox, DEPLOY-COMPOSE-040), and 12 application services: eleven from the `x-ts-service` anchor (which passes the isolation env through) and `tools`, which takes the base anchor, a least-privilege environment of its own and a read-only `./config` mount (DEPLOY-COMPOSE-026); `eyes` / `ears` / `mouth` / `connector-discord` behind profiles (`eyes`, `ears`, `mouth`, `discord`).
2. `Dockerfile` — a `toolchain` stage (Debian 13 with a verified mise), `native` (Rust and Zig through mise, `mise run build:native`), `fetch` (`mise run install:fetch` in a layer keyed on the lockfile), `build` (`mise run stage:runtime`: `build:ts`, then the built output into `build/runtime/`), `manifests` (the `package.json` files alone), `prod` (`mise run install:prod`, the production dependencies of what Compose runs, with only linux/x64 `onnxruntime-node` binaries) and `runtime` on `node:<x.y.z>-trixie-slim` (the production `node_modules`, then the built output; `SERVICE` selects the entrypoint); no prune.
3. Container healthcheck — `node packages/control/dist/healthcheck.js $SERVICE` from `@cohost/control`.
4. `docker-compose.gpu.yml` — NVIDIA overlay for ollama, tts, stt and the streaming STT servers, layered by the control plane at Launch from `stack.gpu`.
5. `scripts/install.sh` — Ubuntu/Debian/WSL2 bootstrap: Docker and the NVIDIA toolkit (system prerequisites), a verified per-user mise and `mise install --locked` (Node, pnpm, Rust, Zig, Python), shell activation, `mise run build`, `mise run app:build`, the docs build; no Compose command beyond the plugin check, no pull and no settings store (DEPLOY-INST-007, -020).
5a. `mise.toml` — the toolchain pins and the task graph, the one command surface (`mise run <task>`), with `mise.lock`, mise's release key `scripts/mise-release-key.asc` and the Zig wrappers `scripts/zig-cc`, `scripts/zig-cxx`, `scripts/zig-ar`.
6. CI — every step an action or one `mise run <task>`: `test.yml` (`mise run lint`, `mise run test` with Redis and Postgres), `compose-smoke.yml` (build and `healthy`-with-no-restarts check of the smoke services, plus the launch end-to-end test), `lid-check.yml`, `cla.yml` (CLA Assistant Lite), `docs-build.yml` (build-only docs check on PRs), `pages.yml` (VitePress to GitHub Pages).
7. Docs site build — `docs-build.yml` and `pages.yml` run `mise run docs:build`; the site is [docs-site](docs-site.md).
8. Governance — AGPL-3.0-only (`LICENSE`, every `package.json`), commercial licence (`COMMERCIAL.md`), individual CLA (`CLA.md`, required by `CONTRIBUTING.md`, signatures in `.github/cla/signatures.json` on the `cla-signatures` branch).

## Spec Coverage

| Category | Spec IDs | Specs | Implemented | Deferred | Gaps |
|----------|----------|-------|-------------|----------|------|
| Compose topology | DEPLOY-COMPOSE-001 to DEPLOY-COMPOSE-048 (no 016) | 47 | 46 | 0 | 1 |
| Secret scoping | DEPLOY-SECRET-001 to DEPLOY-SECRET-013 | 13 | 13 | 0 | 0 |
| The tools network | DEPLOY-NET-001 to DEPLOY-NET-006 | 6 | 5 | 0 | 1 |
| Speech engine servers | DEPLOY-ENG-001 to DEPLOY-ENG-037 (no 028, 029) | 35 | 31 | 0 | 4 |
| Container health | DEPLOY-HC-001 to DEPLOY-HC-002 | 2 | 2 | 0 | 0 |
| Toolchains and commands | DEPLOY-TOOL-001 to DEPLOY-TOOL-032 | 32 | 32 | 0 | 0 |
| Linting | DEPLOY-LINT-001 to DEPLOY-LINT-010 | 10 | 10 | 0 | 0 |
| Image build | DEPLOY-IMG-001 to DEPLOY-IMG-017 | 17 | 17 | 0 | 0 |
| Installer | DEPLOY-INST-001 to DEPLOY-INST-020 (no 013, 017) | 18 | 18 | 0 | 0 |
| Continuous integration | DEPLOY-CI-001 to DEPLOY-CI-018 | 18 | 18 | 0 | 0 |
| Licensing and contribution | DEPLOY-LIC-001 to DEPLOY-LIC-007 | 7 | 7 | 0 | 0 |
| Workspace and repository hygiene | DEPLOY-REPO-001 to DEPLOY-REPO-009 | 9 | 9 | 0 | 0 |
| Host-run dashboard | DEPLOY-HOST-001 to DEPLOY-HOST-007 | 7 | 7 | 0 | 0 |
| Documentation consistency | DEPLOY-README-001 to DEPLOY-README-007 | 7 | 7 | 0 | 0 |
| Release | DEPLOY-REL-001 to DEPLOY-REL-021 | 21 | 21 | 0 | 0 |
| Edge builds | DEPLOY-EDGE-001 to DEPLOY-EDGE-008 | 8 | 8 | 0 | 0 |
| Dev helpers | DEPLOY-DEV-001 to DEPLOY-DEV-003 | 3 | 3 | 0 | 0 |

**Summary:** 254 of 260 specs implemented; 0 deferred; 6 open: DEPLOY-ENG-018, -020, -034, -035, DEPLOY-COMPOSE-048 and DEPLOY-NET-006 (manual checks, `[ ]` by design until a Docker host run). The logging lines (DEPLOY-COMPOSE-002, -003, -018, -020, -022, -023 and -028 to -031) are built: `docker-compose.yml`, `scripts/test-env.sh` and the test tasks in `mise.toml`. `node scripts/lid-check.mjs` finds no reverse orphans.

## Work Required

### Must Fix
None.

### Should Fix
- Run `scripts/install.sh` once on a clean machine to observe DEPLOY-INST-007 and DEPLOY-INST-014 end to end (their tests run the script's build block over a stub mise and check its source, not a run).

### Nice to Have
1. Run as non-root.
