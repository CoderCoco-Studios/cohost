---
title: Commands
description: The project's mise tasks, the settings tasks, every cohostctl command, and the Docker Compose profiles and one-shot jobs.
track: advanced
verified: a86e930
---

# Commands

Three families of commands: the tasks in the root `mise.toml`, `cohostctl` (a command-line twin of the dashboard's stack controls), and the [Compose](../../start/glossary.md#docker-compose) services and one-shot jobs that both of them drive. Run everything from the repository root.

## mise tasks

Every command of the project is a task in `mise.toml`, run as `mise run <task>`. A task runs what it needs first (its `depends`), and a task with `sources` and `outputs` is skipped while nothing it reads has changed, so no command has a manual first step. `mise run --force <task>` runs a task and its dependencies regardless. Arguments after the task name reach the program the task runs:

```bash
mise run cohostctl -- status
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
| `build:ts` | `install`, then `tsc -b`: every package and service, incrementally |
| `stage:runtime` | `build:ts`, then copies the built output the runtime image holds (every project's `dist`, the files the services read at run time and `build/native/`'s addons) into `build/runtime/`. The `Dockerfile` runs it; a person has no use for it |
| `build:ui` | `build:ts` (the UI imports `@cohost/shared/head-rotation`, which resolves to the built `packages/shared/dist/`), then the dashboard's web UI into `services/dashboard/dist-ui/`; skipped while `services/dashboard/ui` and `packages/shared/src` are unchanged |
| `build` | `build:native`, `build:ts` and `build:ui` |
| `clean` | Removes every `dist/`, `services/dashboard/dist-ui` and `build/runtime/` |

### Lint and test

| Task | What it does |
| --- | --- |
| `typecheck` | `tsc -b`, which type-checks every project and writes the build output, then the dashboard UI's type check, then the type check of every test directory |
| `lint:ts` | `typecheck`, then `oxlint --type-aware --deny-warnings` with the rules in `.oxlintrc.json`; any finding fails it |
| `lint:rust` | `cargo fmt --check`, then Clippy over the workspace with warnings denied |
| `lint` | `lint:ts` and `lint:rust` |
| `test:rust` | `cargo test --workspace`, then the desktop audio helper's Windows check |
| `test` | `test:rust` and `build`, then every `test/*.test.ts` under `packages/*` and `services/*` (and the dashboard UI's `.test.tsx` files) with Node's runner through `tsx`; it starts no container |
| `test:only` | The same TypeScript tests with no build first |
| `test:file` | Builds, then runs the test files given after the task name (`mise run test:file -- services/voice/test/wav.test.ts`); runner flags such as `--test-name-pattern` go before the files |
| `test:launch` | `doctor:docker`, then the launch end-to-end test against Docker, a Rust test of the control crate (one container of its own project); `test` does not run it |
| `test:live` | `build` and `doctor:docker`, then builds the app's windowless binary and runs the live-stack end-to-end test: the whole stack under Docker with a dashboard in front; `test` does not run it |
| `test:conformance` | `build`, then builds the app's windowless binary and runs the conformance suite: the binary started as a child process and held to the black-box cases, each answer compared with the recorded one in the files under `services/dashboard/test/conformance/recorded/` (no container and no Redis needed); `test` does not run it, CI does. `--bless` rewrites those files from the binary's answers (refused when `CI` is set); read the diff of the files before committing it |
| `test:rust-example` | The Rust bus example's round trip against Redis; fails when the round trip is skipped |
| `lid-check` | Every `@spec` ID in code and tests exists and is defined once |
| `cla` | The `cla` workflow's CLA signature check; it needs the workflow's event and `GITHUB_TOKEN`, so it does not run locally |
| `smoke` | `doctor:docker`, then builds the service images and checks that a few services come up healthy in Compose |

### Run on the host

| Task | What it does |
| --- | --- |
| `app` | Starts cohost. Builds the dashboard UI (`build:ui`; a failed UI build stops it), rebuilds the documentation site when the docs changed (`docs:build`; if that fails it says so and starts anyway, without fresh docs), runs `app:build`, which does nothing while `build/app/cohost.AppImage` is newer than what it is built from (a failed build stops the task and starts no app), and runs the app from the repository root. Every argument after the task name goes to the app, which takes two, read once at start: `--host <address>` is where the full dashboard listens (default `127.0.0.1`; another address, such as `0.0.0.0`, opens it to other machines, the control token and the unlock cookie then crossing the network in cleartext, and the startup log prints the URL it actually listens on) and `--advanced` lets Redis and [Postgres](../../start/glossary.md#postgres) be stopped and restarted from the dashboard (still behind the token); any other argument prints the usage and stops it with status 2. A window opens with the dashboard in it, already unlocked; with no display, or when the window cannot open, the app runs without one and prints a one-time unlock link to the terminal (`Unlock this browser: http://127.0.0.1:3000/unlock?n=...`). A second `mise run app` brings the first one's window to the front, if it has one, and exits. Closing the window stops the app, after a confirmation when a page on the LAN listener is connected; it never stops the containers. It refuses to start while the settings store holds no control token (set one with `mise run config:token`) or while its own process environment defines `CONTROL_TOKEN`, delivers credentials to every running unit that waits for them, and, when the settings store cannot be used, serves the config recovery screen instead of exiting. It is the one thing you start by hand |
| `app:build` | Builds the app as one AppImage, `build/app/cohost.AppImage`, inside a container, so no package is installed on your PC; the first build, and the first one after you update cohost, takes minutes. mise skips it while the AppImage is newer than the code, the build files and the build container's files; `mise run -f app:build` forces a rebuild. `app` runs it on every start |
| `app:smoke` | Starts `build/app/cohost.AppImage` with no display as a test run and checks `GET /health`, the warning that it has no window and the status of a `SIGTERM`; CI runs it |
| `desktop-audio` | Builds the desktop capture helper and starts it with the `ears` listener key piped from the settings store, so you set nothing; helper flags go after `--`. See [Send audio to ears](../extend/audio-in.md#capture-this-computer-s-audio) |
| `dashboard:unlock` | Prints a fresh one-time unlock link (`http://127.0.0.1:3000/unlock?n=...`) for the running dashboard, as `mise run app` prints at start. It asks for the control token without echo, or reads it from standard input when something is piped in (`op read <reference> \| mise run dashboard:unlock`, with your password manager's own command); it takes no token from an argument or the environment, and refuses to run while its environment defines `CONTROL_TOKEN`. `--host <address>` names the address the dashboard was started with (default `127.0.0.1`), and the port comes from the setting `dashboard.port` (the default when the store cannot be read), and asks the dashboard through `POST /unlock/link`. It exits 1 and says why when no token is given, the dashboard is not running at that address, or the token is refused. See [HTTP routes](http.md#dashboard-unlock) |
| `dashboard:ui` | The dashboard UI's Vite dev server |
| `cohostctl` | Builds `packages/control`, then runs `cohostctl` with the arguments after `--` (see below) |
| `reflect` | The reflection pass of `memory`, through the unit runner: appends a dated block of bullets to `## Learned` in the personality, which the runner saves to the settings store when the pass exits cleanly |
| `consolidate` | The viewer-note consolidation pass of `memory`, on the host, through the unit runner |
| `reembed` | Re-embeds every stored memory vector on the host, through the unit runner, after an embedder change |
| `deliver` | Runs `cohostctl deliver`: delivers credentials to every running unit that waits for them. After a reboot the containers wait, reporting `waiting for credentials`, until the dashboard starts or this runs |
| `infra:up` | `doctor:docker`, then `mise run cohostctl -- compose up -d redis postgres ollama tts stt`: the infrastructure for the dev loop, from [Compose](../../start/glossary.md#docker-compose) |
| `infra:down` | `mise run cohostctl -- compose stop redis postgres ollama tts stt`: stops those containers |
| `dev:<service>` | Builds what changed, then runs one service through the unit runner (`packages/control/dist/run-unit.js`), which writes the unit's projection, names its folder in the service's `--config-dir` argument and passes the unit's credentials on a pipe (`dev:salience`, `dev:cortex`, and so on for each folder under `services/` except `dashboard`). `mise watch --restart dev:<service>` rebuilds and restarts it on every saved change |
| `dev` | Every `dev:<service>` task under one `mise watch --restart`, against the infrastructure from `infra:up`; see [Developer setup](../dev-setup.md) |

### Settings

Every task opens the [settings store](../../start/glossary.md#settings-store) and takes its arguments after `--`. The [Configuration](config.md#the-config-tasks) page describes each in full.

```bash
mise run config:set -- logging.level debug
mise run config:secret -- connections.discord.token
mise run config:key -- --show
```

| Task | What it does |
| --- | --- |
| `config:get` | Prints the effective value of a setting; a credential prints `set` or `not set` |
| `config:set` | Sets one setting: `config:set -- <path> <yaml value>` |
| `config:reset` | Removes one setting so its default applies: `config:reset -- <path>` |
| `config:secret` | Sets a credential read without echo, or clears it: `config:secret -- <path> [--clear]` |
| `config:personality` | Prints the personality, or edits it in `$EDITOR` with `--edit` |
| `config:token` | Sets the control token: a generated one, printed once, or your own with `--stdin` |
| `config:key` | The master key: `--show`, `--confirm`, `--rotate` or `--restore` |
| `config:listener-key` | Prints the `ears` listener key, alone on standard output, for a pipe into a program that sends audio to `ears`; exits 1 while no control token was ever set |
| `config:reset-credentials` | Deletes every stored credential and generated key after a typed confirmation, and makes a new master key |
| `config:export` | Exports the settings as YAML: `config:export -- [file] [--secrets]` |
| `config:import` | Imports an export, or parts (`--settings`, `--personality`, `--expressions`, `--secrets`); `--dry-run` writes nothing. A file that is not valid UTF-8 is refused by name |
| `config:backup` | Takes a backup of the settings store |
| `config:restore` | Restores a backup: `config:restore -- <file>` |
| `config:check` | Lists every problem that stops the settings store's use; prints `ok` when there is none |
| `config:project` | Writes every unit's projection (no credentials) under `data/projections/` |

### Developer tools

| Task | What it does |
| --- | --- |
| `bus:pub` | Publishes one zod-validated event onto the [bus](../../start/glossary.md#bus); see [Fake inputs](../testing/inject.md) |
| `bus:tail` | Prints bus events as they arrive |
| `bus:bench` | Benchmarks the bus, the TypeScript client against the native one |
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
| `example:audio-send:sh`, `example:audio-send:py`, `example:audio-send:ts` | Sends a WAV clip to the `http` source of `ears`, the listener key on standard input (`mise run config:listener-key \| mise run example:audio-send:py -- clip.wav`) |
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
| `doctor` | Checks the host's system prerequisites (Docker with Compose, the NVIDIA runtime when a GPU is present, `git`, `curl`, `libatomic1`, and the glibc floor), printing the fix for each that fails; installs nothing |
| `doctor:docker`, `doctor:gpu`, `doctor:fetch`, `doctor:libatomic`, `doctor:glibc` | One of those checks each |

## cohostctl

`cohostctl` drives services through [Docker](../../start/glossary.md#docker) Compose, using the same controller as the [dashboard](../../guide/operate/dashboard.md). It runs as you, with your access to the settings store and the master key, so the control token, which gates the dashboard's HTTP routes, does not apply to it; it refuses to start anything while its environment defines `CONTROL_TOKEN`. Before each start it writes the projections, and after it delivers the started units' credentials. `--advanced` on `start`, `stop` and `restart` lets them act on `redis` and `postgres`, which they refuse otherwise.

```bash
mise run cohostctl -- status
mise run cohostctl -- restart cortex --mode fresh
```

| Command | What it does |
| --- | --- |
| `status [service]` | One line per service: name, state (`up`, `degraded`, `stale`, `down`, `crash-looping` or `unknown`), mode (`live`, `mock` or `off`) and the age of its last [heartbeat](../../start/glossary.md#heartbeat) |
| `start <service> [--mode resume\|fresh] [--isolated] [--advanced]` | Starts one service. `fresh` resets its [consumer groups](../../start/glossary.md#consumer-group) so it ignores [events](../../start/glossary.md#event) published while it was away, and `resume` keeps its place. `--isolated` sets the isolation presets and also starts the services it needs |
| `stop <service> [--advanced]` | Stops one service |
| `restart <service> [--mode resume\|fresh] [--isolated] [--advanced]` | Stops and starts one service |
| `latency [--count N]` | Per-stage p50 and p95 latency of the speech and vision paths, from the last N events on the [bus](../../start/glossary.md#bus) (default 5000). Read-only. A streamed reply is one sample: `tts`, `sink` and `total` are measured on its clause 0 (the earliest non-virtual `voice.playing` with `seq` 0, else the earliest one with `seq` 0), and `llm` ends at the `brain.say`'s `llmEndedAt`. The speech path starts with `endpoint` (the end-of-speech wait, `audioEndedAt` to `closedAt`, `0` when no `closedAt`) and `stt` from `closedAt`. A reply released from a prepared think is cut at its `confirmedAt`, so its stages still add up to `total`; `think` (focus to the end of the provisional think) is printed after `total` and is not in the sum. Lines marked `interjected` or `injected` are not samples. After the speech rows, an `early transcripts:` line counts published, retracted, reused, released, interjected and still-running early transcripts (absent when all are zero), and an `early stt` row gives the count, p50 and p95 of their speech-to-text time. To measure the connector path, run `mise run perf:baseline -- --mode connector` (the default `--mode http` posts whole clips and has no `endpoint` row) |
| `consolidate` | The viewer-note consolidation one-shot. Works with the stack down. Exit 0 ok, 1 failed |
| `reembed` | Re-embeds stored memory vectors after an embedder change. Stop `memory` first. Exit 0 ok, 1 failed |
| `launch` | Builds the images, brings the whole stack up and waits until it is ready |
| `rebuild` | The same as `launch` |
| `stop-all` | Stops every [container](../../start/glossary.md#container) of the stack without removing any, then suggests `cohostctl consolidate` |
| `restart-all` | Restarts every running application service |
| `deliver` | Delivers credentials to every running unit that reports `waiting for credentials` or was started since its last delivery, printing one line per unit; exits 1 naming each unit whose delivery failed. Without Redis it warns and judges by the containers' start times alone. Also `mise run deliver` |
| `compose <args>...` | Runs `docker compose -f docker-compose.yml [-f docker-compose.gpu.yml] <--profile flags> <args>` with the same GPU overlay, images and derived optional services Launch uses: the hand-run Compose. It takes no lock, writes no projection and delivers no credential. Like `launch` it is refused while the settings store cannot be used, except for commands that only observe or stop, such as `ps`, `logs`, `stop` and `down` |

Exit codes: 0 for success, 1 for a failure or a refusal, 2 for a usage error. Every command except `status`, `latency` and `compose` takes a lock shared with the dashboard (`data/control.lock`): while one runs an action, the other refuses with a message naming the action and who holds it, and a lock left by a crashed process is cleared automatically. `launch`, `rebuild`, `start`, `restart`, `restart-all`, `deliver`, `consolidate` and `reembed` check the settings store first and refuse, printing why and suggesting `mise run config:check`, when it cannot be used; `stop`, `stop-all`, `status` and `latency` are never refused: they read only the store's `stack` section, through a read that writes nothing, and use its defaults when the store cannot be used. `launch`, `rebuild`, `stop-all` and `consolidate` never open the bus, so they work when [Redis](../../start/glossary.md#redis) is stopped. Every start, stop and restart is recorded as a `service.lifecycle` event with `by` set to `cohostctl`.

## Docker Compose

The dashboard is not a Compose service: it runs on the host and its Launch button runs Compose for you, writing each unit's projection first and delivering each started unit's credentials after. Each Launch derives the optional services from the settings and passes their profiles itself, so there is no profile list to keep; it removes the containers of the optional services the settings leave off (volumes are kept), and the Services screen shows each as an `Off` row with the reason.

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

To run Compose by hand, use `mise run cohostctl -- compose <args>`, which passes the same files, profiles and images Launch uses:

```bash
mise run cohostctl -- compose ps                              # what is running
mise run cohostctl -- compose logs --tail 50 cortex           # one service's log
mise run cohostctl -- compose up -d --build                   # everything the settings select, rebuilding the images first
mise run cohostctl -- compose up -d chat salience affect memory cortex voice avatar   # the minimal talking path
```

A hand-run `up` or `restart` writes no projection and delivers no credential: run `mise run config:project` first, and the services wait, reporting `waiting for credentials`, until the dashboard delivers them or you run `mise run deliver`.

### One-shot jobs

Run them through `cohostctl` or the tasks, which write the projection and deliver the credentials the job waits for.

| Command | What it does |
| --- | --- |
| `mise run cohostctl -- consolidate` | The viewer-note consolidation pass in its container (`docker compose run` of the `consolidate` service), with its credentials delivered. Best-effort: `memory` catches up at its next start if you never run it. It starts `postgres` and `ollama` if they are down and leaves them running |
| `mise run cohostctl -- reembed` | Re-embeds every stored memory, viewer note and deletion record after you change the embedder to one with another vector size. `memory` refuses to start until you do, and an interrupted run changes nothing, so a rerun resumes |
| `mise run reflect` | The reflection pass, on the host through the unit runner |

### The GPU overlay

`docker-compose.gpu.yml` adds an NVIDIA device request to `ollama`, `tts` and `stt`, and switches the [TTS](../../start/glossary.md#tts) and [STT](../../start/glossary.md#stt) images to their CUDA builds. The setting `stack.gpu` chooses it: `auto` (the default) layers it when Docker reports an `nvidia` runtime, which the installer sets up when it finds a [GPU](../../start/glossary.md#gpu); `on` and `off` force the choice. Launch and `mise run cohostctl -- compose` pass it with `-f`. `stack.images.kokoro` and `stack.images.speaches` replace the pinned TTS and STT images (an image reference with an explicit tag or digest, never `latest`); set `stack.images.kokoro` to `ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126` where the default CUDA 12.8 build does not run (GTX 9xx and 10xx cards, drivers older than R570, arm64 hosts).
