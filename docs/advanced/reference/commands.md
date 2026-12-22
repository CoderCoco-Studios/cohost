---
title: Commands
description: The cohost app, the one program that operates cohost (the installed AppImage, or mise run app in a checkout), the mise tasks a developer runs, and the Docker Compose profiles and one-shot jobs the app drives.
track: advanced
verified: a86e930
---

# Commands

The app is the one program that operates cohost: the installed AppImage, `cohost-<version>-x86_64.AppImage` from the project's GitHub Releases, started with `--appimage-extract-and-run` ([Install for real](../../guide/install/real-install.md)), or `mise run app` in a development checkout, which runs the same app over the checkout's files. Everything else is done in the app. It takes two flags, `--host <address>` and `--advanced`, described under [Run on the host](#run-on-the-host). The other commands of the project are the tasks in the root `mise.toml` that a developer runs in a checkout: they install, build, test and lint cohost, build its docs, check the host, run the examples and the dev loop, and drive the bus, perf and stub tools. None of them starts, stops or changes an installed cohost. The [Compose](../../start/glossary.md#docker-compose) services and one-shot jobs the app drives are listed below for reference. Run every task from the repository root.

## mise tasks

Every command of the project is a task in `mise.toml`, run as `mise run <task>`. A task runs what it needs first (its `depends`), and a task with `sources` and `outputs` is skipped while nothing it reads has changed, so no command has a manual first step. `mise run --force <task>` runs a task and its dependencies regardless. Arguments after the task name reach the program the task runs:

```bash
mise run test:file -- services/voice/test/wav.test.ts
mise run bus:tail -- --replay 20
```

Adding or removing a dependency is the one thing that is not a task: run `pnpm add` or `pnpm remove` for a workspace package, and `cargo add` or `cargo remove` for a crate. `mise tasks` lists every task with its description.

### Install and build

| Task | What it does |
| --- | --- |
| `install` | `pnpm install --frozen-lockfile`; skipped while `pnpm-lock.yaml` and the `package.json` files are unchanged |
| `install:fetch` | `pnpm fetch`, then removes `node_modules/.modules.yaml` so the next `install` runs: fills pnpm's store from the lockfile alone. The `Dockerfile` runs it before it copies the sources; a person has no use for it |
| `install:prod` | Replaces `node_modules` with the production dependencies of the services Compose runs (`pnpm install --prod --frozen-lockfile`), then removes `node_modules/.modules.yaml`. The `Dockerfile` runs it for the image; a person has no use for it, and the next `install` restores a development tree |
| `build:native` | Builds `crates/cohost-bus-node` with `cargo build --release` and copies the library to `packages/bus/native/cohost-bus.linux-x64-gnu.node`. `@cohost/bus` cannot be imported without it, so every task that starts a host program depends on it. Skipped while no Rust source changed |
| `build:helper` | Builds the desktop audio helper the app starts and stops, `target/release/cohost-desktop-audio`. Skipped while no Rust source changed |
| `build:ts` | `install`, then `tsc -b`: every package and service, incrementally |
| `stage:runtime` | `build:ts`, then copies the built output the runtime image holds (every project's `dist`, the files the services read at run time and `build/native/`'s addons) into `build/runtime/`. The `Dockerfile` runs it; a person has no use for it |
| `build:ui` | `build:ts` (the UI imports `@cohost/shared/head-rotation`, which resolves to the built `packages/shared/dist/`), then the dashboard's web UI into `services/dashboard/dist-ui/`; skipped while `services/dashboard/ui` and `packages/shared/src` are unchanged |
| `build` | `build:native`, `build:helper`, `build:ts` and `build:ui` |
| `clean` | Removes every `dist/`, `services/dashboard/dist-ui` and `build/runtime/` |

### Lint and test

| Task | What it does |
| --- | --- |
| `typecheck` | `tsc -b`, which type-checks every project and writes the build output, then the dashboard UI's type check, then the type check of every test directory |
| `lint:ts` | `typecheck`, then `oxlint --type-aware --deny-warnings` with the rules in `.oxlintrc.json`; any finding fails it |
| `lint:rust` | `cargo fmt --check`, then Clippy over the workspace with warnings denied |
| `lint` | `lint:ts` and `lint:rust` |
| `test:rust` | `cargo test --workspace`, then the desktop audio helper's Windows check |
| `test` | `test:rust` and `build`, then every `test/*.test.ts` under `packages/*` and `services/*` (and the dashboard UI's `.test.tsx` files) with Node's runner through `tsx`; it starts no [container](../../start/glossary.md#container) |
| `test:only` | The same TypeScript tests with no build first |
| `test:file` | Builds, then runs the test files given after the task name (`mise run test:file -- services/voice/test/wav.test.ts`); runner flags such as `--test-name-pattern` go before the files |
| `test:launch` | `doctor:docker`, then the launch end-to-end test against [Docker](../../start/glossary.md#docker), a Rust test of the control crate (one container of its own project); `test` does not run it |
| `test:live` | `build` and `doctor:docker`, then builds the app's windowless binary and runs the live-stack end-to-end test: the whole stack under Docker with a dashboard in front; `test` does not run it |
| `test:conformance` | `build`, then builds the app's windowless binary and runs the conformance suite: the binary started as a child process and held to the black-box cases, each answer compared with the recorded one in the files under `services/dashboard/test/conformance/recorded/` (no container and no [Redis](../../start/glossary.md#redis) needed); `test` does not run it, CI does. `--bless` rewrites those files from the binary's answers (refused when `CI` is set); read the diff of the files before committing it |
| `test:rust-example` | The Rust bus example's round trip against Redis; fails when the round trip is skipped |
| `lid-check` | Every `@spec` ID in code and tests exists and is defined once |
| `cla` | The `cla` workflow's CLA signature check; it needs the workflow's payload and `GITHUB_TOKEN`, so it does not run locally |
| `smoke` | `doctor:docker`, then builds the service images and checks that a few services come up healthy in Compose |

### Run on the host

| Task | What it does |
| --- | --- |
| `app` | Starts cohost. Builds the dashboard UI (`build:ui`; a failed UI build stops it), rebuilds the documentation site when the docs changed (`docs:build`; if that fails it says so and starts anyway, without fresh docs), runs `app:build`, which does nothing while `build/app/cohost.AppImage` is newer than what it is built from (a failed build stops the task and starts no app), and runs the app from the repository root. Every argument after the task name goes to the app, which takes two, read once at start: `--host <address>` is where the full dashboard listens (default `127.0.0.1`; another address, such as `0.0.0.0`, opens it to other machines, the control token and the unlock cookie then crossing the network in cleartext, and the startup log prints the URL it actually listens on) and `--advanced` lets Redis and [Postgres](../../start/glossary.md#postgres) be stopped and restarted from the dashboard (still behind the token); any other argument prints the usage and stops it with status 2. A window opens with the dashboard in it, already unlocked; with no display, or when the window cannot open, the app runs without one and prints a one-time unlock link to the terminal (`Unlock this browser: http://127.0.0.1:3000/unlock?n=...`). A second `mise run app` brings the first one's window to the front, if it has one, and exits. Closing the window stops the app, after a confirmation when a page on the LAN listener is connected; it never stops the containers. Its first start, and any start while the settings store holds no control token, shows the setup screen, where the control token is set and the recovery key is shown. It refuses to start while its own process environment defines `CONTROL_TOKEN`, delivers credentials to every running unit that waits for them, and, when the settings store cannot be used, serves the config recovery screen instead of exiting. It is the one thing you start by hand |
| `app:build` | Builds the app as one AppImage, `build/app/cohost.AppImage`, inside a container, so no package is installed on your PC; the first build, and the first one after the app's code changes, takes minutes. mise skips it while the AppImage is newer than the code, the build files and the build container's files; `mise run -f app:build` forces a rebuild. `app` runs it on every start |
| `app:edge` | Runs the newest edge build, the installed app CI builds on every merge to `main`, with nothing built on your PC. It downloads `cohost-edge-x86_64.AppImage` from the GitHub prerelease tagged `edge` to `build/edge/` when a newer one is published, then runs it as an installed app, so Launch pulls the edge build's images. With GitHub out of reach it runs the copy it downloaded before, and fails only when it has none. It takes the same arguments as `app` |
| `app:bundle` | Builds the installed app: `build/app/cohost-<version>-x86_64.AppImage`, which carries the dashboard UI, the documentation site, the example settings, the Compose files and the desktop audio helper, so it runs with no checkout. It builds the UI and the docs, stages them under `build/app/resources/` with the Compose file `COHOST_BUNDLE_COMPOSE` names (default `build/release/docker-compose.yml`, the release's, whose images are pinned by digest), and builds the helper and the AppImage in the same container as `app:build`; any failure stops it. The release workflow runs it |
| `app:bundle:check` | Unpacks the AppImage `app:bundle` wrote and fails, naming each path, unless every resource and the helper are where the installed app looks for them, the development overlay `docker-compose.build.yml` is absent and every cohost image in its Compose file is pinned by digest It then starts that AppImage under a virtual display in a clean `ubuntu:24.04` container and fails unless the window opens and the app keeps running, which needs Docker |
| `release:plan` | Writes the changelog of the commits since the last `v*` tag (`COHOST_RELEASE_FROM` to start elsewhere) to `build/release/changelog.md`, with git-cliff's context beside it, and the next version's tag to `GITHUB_OUTPUT`: a `feat` bumps the minor version, a breaking change the major, anything else the patch (`COHOST_RELEASE_BUMP` to choose), and the first release is `v0.1.0`. The release workflow runs it first |
| `release:notes` | Writes `build/release/notes.md`, the release's body: the AI summary in `build/release/summary.md`, or a placeholder when there is none, above the full changelog folded in a `<details>` block |
| `release:bump` | Writes the version of `COHOST_RELEASE_TAG` to the root `package.json`, every workspace `package.json`, the root and example `Cargo.toml` files and the workspace crates in both `Cargo.lock` files, and nothing else |
| `release:tag` | Commits the bumped files as `chore(release): <tag>` as the release App's bot, pushes the commit to `main`, then creates and pushes the tag; it skips whatever is already done, so a second run pushes nothing twice. The release workflow runs it with the App's token |
| `release:replay` | Replaces the notes of the existing GitHub Release of `COHOST_RELEASE_REPLAY_TAG` with `build/release/notes.md` |
| `release:version` | Fails unless `COHOST_RELEASE_TAG` is `v` followed by the version in the root `package.json`; the release workflow's build job runs it first, so a tag can never publish under another version |
| `release:images` | Builds the twelve application images for `linux/amd64`, tagged `ghcr.io/codercoco-studios/cohost-<build>:<version>`, pushes each unless `COHOST_RELEASE_PUSH=0` and writes their digests to `build/release/digests.json` (placeholder digests when nothing is pushed). The speech engines are never built or pushed here |
| `release:check-pull` | Checks every pushed image with an empty Docker configuration, so no credential is presented, and fails naming each image the registry refuses, as a user's Launch would be refused; each image is a GHCR package with its own visibility |
| `release:compose` | Writes `build/release/docker-compose.yml`, the Compose file the installed app carries, with every cohost image pinned by its version and digest from `build/release/digests.json` |
| `edge:publish` | Replaces the GitHub prerelease tagged `edge` with one at the commit just built, carrying `build/app/cohost-<version>-x86_64.AppImage` as `cohost-edge-x86_64.AppImage`. The edge workflow runs it last, after `app:bundle:check` |
| `release:prune` | Removes the image builder's cache and every local Docker image, so the AppImage build that follows has the disk; the release workflow runs it after `release:compose`. On your own machine it removes every unused image, not only cohost's |
| `app:image:load`, `app:image:save` | Load the app's build image from `build/app/image.tar.gz` when that file exists, and save it there; CI keeps the image between runs with them, and both do nothing when there is nothing to do |
| `app:smoke` | Starts `build/app/cohost.AppImage` with no display as a test run and checks `GET /health`, the warning that it has no window and the status of a `SIGTERM`; CI runs it |
| `dashboard:ui` | The dashboard UI's Vite dev server |
| `dev:<service>` | Builds what changed, then runs one service through the unit runner (`packages/control/dist/run-unit.js`), which writes the unit's projection, names its folder in the service's `--config-dir` argument and passes the unit's credentials on a pipe (`dev:salience`, `dev:cortex`, and so on for each folder under `services/` except `dashboard`). `mise watch --restart dev:<service>` rebuilds and restarts it on every saved change |
| `dev` | Every `dev:<service>` task under one `mise watch --restart`, against the infrastructure units started from the app's Services screen; see [Developer setup](../dev-setup.md) |

### Developer tools

| Task | What it does |
| --- | --- |
| `bus:pub` | Publishes one zod-validated [event](../../start/glossary.md#event) onto the [bus](../../start/glossary.md#bus); see [Fake inputs](../testing/inject.md) |
| `bus:tail` | Prints bus events as they arrive |
| `bus:bench` | Benchmarks the bus, the TypeScript client against the native one |
| `bench:config`, `bench:store` | Benchmark the config crate and the store crate against the recorded TypeScript figures |
| `bench:dashboard` | Measures the dashboard binary's start time and resident memory; `--cmd` measures another build and `--compare` checks it against the recorded baseline |
| `perf:connector` | Plays a clip into `ears` as a test connector |
| `perf:baseline` | A developer's measuring rig: starts the stack with plain Compose, starts the app's windowless build over the checkout's set-up settings store, drives the speech path and prints the latency report of the app's `GET /latency`. Needs a cohost whose first-run setup is finished |
| `stub:llm` | A stand-in for Ollama's chat API on port 11434; see [One service on its own](../testing/isolated.md) |
| `stub:tts` | A stand-in for the [Kokoro](../../start/glossary.md#kokoro) TTS server on port 8880 |
| `hooks:schemas` | Regenerates the [hook](../../start/glossary.md#hook) reply JSON Schemas in `examples/modules/schemas/` |

### Examples

Each program under `examples/` that a page tells you to run has a task; the [Extend](../extend/index.md) pages use them.

| Task | What it runs |
| --- | --- |
| `example:hook-server:py`, `example:hook-server:ts`, `example:hook-server:rust` | The example hook server on port 8900, in Python, TypeScript or Rust |
| `example:hook-try` | One request to each hook of a running hook server |
| `example:model-stub:py`, `example:model-stub:ts` | The example model server stub on port 8901 |
| `example:model-try` | The example requests against a running model server (its base URL after `--`) |
| `example:audio-send:sh`, `example:audio-send:py`, `example:audio-send:ts` | Sends a WAV clip to the `http` source of `ears`, the listener key typed at a prompt or read from standard input |
| `example:audio-wav:sox`, `example:audio-wav:ffmpeg` | Converts a recording to the WAV `ears` expects |
| `example:rust-bus` | The Rust bus example |
| `example:now-playing` | The example TypeScript service |
| `example:typecheck` | Type-checks the TypeScript examples |

### Docs site and host checks

| Task | What it does |
| --- | --- |
| `docs:build` | Checks and builds the documentation site; skipped while its sources are unchanged |
| `docs:dev` | Starts the documentation site's dev server |
| `docs:preview` | Serves the built site |
| `docs:mintlify` | Previews `mintlify/`, the pages as published on the Mintlify site |
| `docs:notify` | Asks the CoderCoco Studios docs site to re-aggregate `mintlify/`; run by the `notify-docs` workflow, which supplies the token |
| `doctor` | Checks the host's system prerequisites (Docker with Compose, the NVIDIA runtime when a GPU is present, `git`, `curl`, `libatomic1`, and the glibc floor), printing the fix for each that fails; installs nothing |
| `doctor:docker`, `doctor:gpu`, `doctor:fetch`, `doctor:libatomic`, `doctor:glibc` | One of those checks each |

## Docker Compose

The app is not a Compose service: it runs on the host and its Launch button runs Compose, writing each unit's projection first and delivering each started unit's credentials after. Every Compose command runs in the runtime copy of the Compose files in the data folder (`runtime/<version>/`, `runtime/checkout/` in a checkout), and refuses while a `.env` file is there. In the installed app, Launch pulls the published cohost images of the app's version (`ghcr.io/codercoco-studios/cohost-<service>:<version>`) that are missing and builds a speech engine built on the user's machine (`tts-pocket`, `stt-nemotron`, `stt-kyutai`) on its first use; Rebuild pulls every image again and rebuilds those engines. In a checkout both build the images from the working tree, with the development overlay `docker-compose.build.yml`. Each Launch derives the optional services from the settings and passes their profiles itself, so there is no profile list to keep; it removes the containers of the optional services the settings leave off (volumes are kept), and the Services screen shows each as an `Off` row with the reason.

| Profile | Services | Launch runs it when |
| --- | --- | --- |
| none (always started) | `redis`, `postgres`, `ollama`, `models`, `tts`, `stt`, `chat`, `salience`, `affect`, `memory`, `cortex`, `tools`, `voice`, `avatar` | Always: the core talking path and its infrastructure. `models` pulls the [Ollama](../../start/glossary.md#ollama) models once and exits |
| `eyes` | `eyes` | `vision.enabled` is on ([OBS](../../start/glossary.md#obs) vision) |
| `ears` | `ears` | A source of `ears.sources` needs it: `http` always, `dir` when `ears.dir.path` is set, `discord` when the Discord [connector](../../start/glossary.md#connector) runs, any other tag (such as `desktop`) always |
| `mouth` | `mouth` | An enabled output of `mouth.outputs` needs it: `discord` when the connector runs, `dryrun` and `file` always, `http` when `mouth.outputs.http.url` is set |
| `discord` | `connector-discord` | `connections.discord.enabled` is on, the credential `connections.discord.token` is set, and `connections.discord.guild_id` and `connections.discord.voice_channel_id` are filled in. It is the one bot login, with source and [sink](../../start/glossary.md#sink) `discord` |
| `pocket` | `tts-pocket` | `voice.engine` is `pocket` and `voice.pocket.url` addresses the Compose service: an `http` URL whose host is `tts-pocket` and whose port is 8000 (the default `http://tts-pocket:8000`); any other address means the server runs outside Compose |
| `nemotron`, `kyutai` | `stt-nemotron`, `stt-kyutai` | `ears` runs, `ears.stt_engine` names the engine and `ears.nemotron.url` or `ears.kyutai.url` addresses the Compose service: an `http` URL whose host is `stt-nemotron` or `stt-kyutai` and whose port is 8080 (the defaults) |
| `maintenance` | `consolidate`, `reembed` | Never: one-shot jobs |

### One-shot jobs

The app runs them, writing the projection and delivering the credentials the job waits for.

| Action | What it does |
| --- | --- |
| **Run consolidation pass** (Services screen) | The viewer-note consolidation pass in its container (`docker compose run` of the `consolidate` service), with its credentials delivered. Best-effort: `memory` catches up at its next start if you never run it. It starts `postgres` and `ollama` if they are down and leaves them running |
| **Re-embed** (Services screen) | Re-embeds every stored memory, viewer note and deletion record after you change the embedder to one with another vector size. `memory` refuses to start until you do, and an interrupted run changes nothing, so a rerun resumes |
| **Run reflection pass** (Services screen) | The reflection pass of `memory`, which appends a dated block of bullets to `## Learned` in the personality |

### The GPU overlay

`docker-compose.gpu.yml` adds an NVIDIA device request to `ollama`, `tts` and `stt`, and switches the [TTS](../../start/glossary.md#tts) and [STT](../../start/glossary.md#stt) images to their CUDA builds. The setting `stack.gpu` chooses it: `auto` (the default) layers it when Docker reports an `nvidia` runtime, which the NVIDIA container toolkit sets up for a [GPU](../../start/glossary.md#gpu); `on` and `off` force the choice. Every Compose command of the app passes it with `-f`. `stack.images.kokoro` and `stack.images.speaches` replace the pinned TTS and STT images (an image reference with an explicit tag or digest, never `latest`); set `stack.images.kokoro` to `ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126` where the default CUDA 12.8 build does not run (GTX 9xx and 10xx cards, drivers older than R570, arm64 hosts).
