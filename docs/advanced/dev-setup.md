---
title: Developer setup
description: What a host needs (mise and the system prerequisites), the workspace layout, the build, and the Docker-free loop for working on one service at a time.
track: advanced
verified: a86e930
---

# Developer setup

This page gets a checkout to the point where you can change a service and watch it run. You will install the toolchains, build the workspace, start the infrastructure in [containers](../start/glossary.md#container), and run the TypeScript services on your host, rebuilt and restarted on every saved change.

If you only want to run the co-host, you do not need this page: the [simple track](../guide/install/prerequisites.md) downloads the app, one AppImage, and runs it with no checkout and no toolchain.

## What you need

A host needs [mise](https://mise.jdx.dev/) and these system prerequisites, nothing more:

| Need | Why |
| --- | --- |
| mise | Installs the project's toolchains and runs every command as a task |
| [Docker](../start/glossary.md#docker) with the Compose plugin (Docker Desktop on WSL2) | Runs [Redis](../start/glossary.md#redis), [Postgres](../start/glossary.md#postgres), [Ollama](../start/glossary.md#ollama) and the speech servers |
| The NVIDIA driver and the NVIDIA container toolkit | Only for a [GPU](../start/glossary.md#gpu), which the containers reach through them |
| `git` and `curl` | Fetch the repository and the downloads |

Node, pnpm, Rust, Zig and Python come from the checkout's `mise.toml` through `mise install`, into mise's own data directory, so they never change a Node or Rust you installed yourself. Install no Node, pnpm, Rust or C toolchain of your own for cohost: Zig from `mise.toml` compiles and links the native code. `mise run doctor` checks the system prerequisites and prints one line per check, with the command that fixes each one that fails.

```bash
mise install
mise run doctor
```

Linux x64 is the only native target: the bus addon is built for `linux-x64-gnu`, and importing `@cohost/bus` on anything else fails with an error that names the platform it looked for. On a Windows PC, work inside [WSL2](../start/glossary.md#wsl2).

`scripts/install.sh` sets up a development checkout: it installs mise and the system prerequisites on Ubuntu and Debian, then builds cohost and its app ([What the installer does](../guide/install/prerequisites.md#what-the-installer-does) lists its steps).

In a checkout, `mise run app` runs the same app as the installed AppImage over the checkout's files: the dashboard UI, the docs, the seed of a new store, the Compose files and the desktop audio helper all come from the checkout. Its Launch and Rebuild build cohost's service images from the working tree under local `:dev` names, through the development overlay `docker-compose.build.yml`, where the installed app pulls the published images. The data folder is the same per-user folder as the installed app's.

To try what was just merged without building anything, run `mise run app:edge`. On every merge to `main`, CI builds an edge build: the installed app and its images, exactly as a release builds them, at a prerelease version such as `0.1.1-edge.42`, published as the GitHub prerelease tagged `edge`. The task downloads that AppImage to `build/edge/` when a newer one is published and runs it as an installed app, so Launch pulls the edge build's images instead of building them. It uses the same data folder as the installed app: a Launch from either brings the stack to its own version.

## The workspace

cohost is a pnpm workspace (`pnpm-workspace.yaml` lists `packages/*` and `services/*`) beside a Cargo workspace (`crates/*`). Every command is a task in the root `mise.toml`, run as `mise run <task>`; the [Commands](reference/commands.md) page lists them all. Adding or removing a dependency is the one exception: run `pnpm add` or `pnpm remove` for a workspace package, and `cargo add` or `cargo remove` for a crate.

| Path | Holds |
| --- | --- |
| `services/*` | One folder per service. Each is one `src/index.ts` that builds a `Bus` and runs on the shared runtime: `chat`, `eyes`, `ears`, `mouth`, `connector-discord`, `salience`, `affect`, `memory`, `cortex`, `tools`, `voice`, `avatar`, `dashboard` |
| `packages/bus` | `@cohost/bus`: the typed bus client, the zod [event](../start/glossary.md#event) registry (`src/events.ts`) and the loader for the native addon |
| `packages/config` | `@cohost/config`: the config schema (`src/schema.ts`), the projection loader, the settings editor and `src/units.ts` (what each unit may read) |
| `packages/store` | `@cohost/store`: the [settings store](../start/glossary.md#settings-store), its keys, projections and credential delivery, a facade over `crates/cohost-store` |
| `packages/control` | `@cohost/control`: the container healthcheck and the unit runner, the two entry scripts a unit starts through |
| `packages/shared` | `@cohost/shared`: service start-up, shutdown, [heartbeats](../start/glossary.md#heartbeat), retry, the idle plan and the `control` and `inject.request` handlers every service shares |
| `packages/llm`, `modules`, `working-memory` | The model backends, the [hook](../start/glossary.md#hook) runner and the rolling prompt window |
| `packages/testing` | `@cohost/testing`: the test helpers, see [Unit-test helpers](testing/helpers.md) |
| `crates/cohost-bus`, `crates/cohost-bus-node` | The [bus](../start/glossary.md#bus) client in Rust, and the thin napi wrapper that Node loads |
| `crates/cohost-config`, `crates/cohost-store` and their `-node` wrappers | The config schema and the settings store in Rust, loaded by `@cohost/config` and `@cohost/store` |
| `crates/cohost-control` | The control plane: the service manifest (`src/manifest.rs`), the [Compose](../start/glossary.md#docker-compose) runtime, the stack controller and the health tracker |
| `crates/cohost-dashboard`, `crates/cohost-desktop`, `crates/cohost-desktop-audio` | The dashboard server, the desktop app that runs it, and the desktop audio helper |
| `config/` | `config.example.yaml`, `personality.example.md`, `expressions.example.yaml`: the seed of a new settings store and the documentation of every setting. Editing them changes nothing for a store that exists |
| `docker-compose.yml`, `docker-compose.gpu.yml`, `docker-compose.build.yml` | The stack's Compose file, its GPU overlay and the development overlay that builds the images from the checkout. The app copies them to `runtime/checkout/` in the data folder and runs every Compose command there |
| `scripts/` | The installer, the programs behind the developer tasks in `scripts/dev/` and the checks CI runs |
| `examples/` | Runnable examples, such as the hook server in `examples/modules/`, each run through an `example:*` task |
| `mise.toml` | The toolchains and every task |

The checkout holds no data. The settings store (`store/`), the projections (`projections/`), the logs (`logs/`) and what services keep across restarts are in the per-user data folder, `~/.local/share/cohost` (`cohost` under `XDG_DATA_HOME` when that is set), as for the installed app; [Environment and ports](reference/env.md) describes it.

## Build

```bash
mise run build
```

`mise run build` runs three tasks. `build:native` compiles `crates/cohost-bus-node` with `cargo build --release` and copies the result to `packages/bus/native/cohost-bus.linux-x64-gnu.node`. `build:ts` installs the workspace's dependencies (the `install` task) and compiles every package and service with `tsc -b`. `build:ui` builds the dashboard's web UI.

You never run a separate addon build before a host program. `@cohost/bus` loads that `.node` file when it is imported and has no fallback, so every task that starts a host program (`app`, `dev` and each `dev:<service>`, the `bus:*` tools and `test`) depends on `build:native` and builds the addon first. `build:native` is skipped while no Rust source changed, so it costs one cargo build after a Rust change and nothing otherwise. The first build compiles Rust from scratch and takes a few minutes.

| Command | What it does |
| --- | --- |
| `mise run build` | The native addon, the TypeScript workspace and the dashboard UI |
| `mise run typecheck` | `tsc -b`, which type-checks every project and writes the build output, then the dashboard UI's type check, then the type check of every test directory |
| `mise run lint` | The type check and oxlint's type-aware rules (`.oxlintrc.json`), then `cargo fmt --check` and Clippy; any finding fails it |
| `mise run test:rust` | The Rust tests |
| `mise run clean` | Removes every `dist/` and `build/runtime/` |

## The Docker-free dev loop

The infrastructure runs in containers; the services run on your host and are rebuilt and restarted when you save a change.

1. Start the infrastructure only: start the app with `mise run app --advanced`, finish its setup if it asks, and on the Services screen start `redis`, `postgres`, `ollama`, `tts` and `stt`. Compose publishes them on `127.0.0.1` at the ports the services default to: Redis on 6379, Postgres on 5432, Ollama on 11434, the [TTS](../start/glossary.md#tts) server on 8880 and the [STT](../start/glossary.md#stt) server on 8000. The [Environment and ports](reference/env.md) page lists them all.

2. The app's setup has created the settings store and set the control token.

   cohost reads no setting from a `.env` file or the environment. Every setting, the personality, the emotion map and every credential live in the [settings store](../start/glossary.md#settings-store), one SQLite file at `store/cohost.db` in the data folder. The first program that opens it creates it, seeded from the committed `config/*.example.*` files, and creates the master key at `~/.config/cohost/master.key` (outside the data folder). The master key's text is the recovery key, the only way to recover the stored credentials if the key file is lost: the app's setup screen shows it, so save it in your password manager. The same screen sets the control token, shows a generated one once, and keeps only its verifier in the store; the unit runner does not start a service without one.

   Change a setting on the dashboard's Settings screen; a credential has a masked field there. The [Configuration](reference/config.md) page lists every setting.

3. Run every service:

   ```bash
   mise run dev
   ```

   This is one `mise watch --restart` over every `dev:<service>` task. Each runs its service through the unit runner (`packages/control/dist/run-unit.js`), which opens the settings store, writes the unit's projection (`projections/<unit>/settings.json` in the data folder: the sections and documents the unit declares, no credential), starts the service's built `dist/index.js` with `--config-dir` naming that projection's folder, and hands it its credentials on a pipe (`COHOST_CREDENTIALS_FD`), so a host-run service reads what its container would and never opens the store itself. A saved change under a service's `src/` or any package's `src/` rebuilds what changed (`build:ts`, and `build:native` after a Rust change) and restarts the services.

   mise puts each task's name in front of its lines, so a log line reads `[dev:chat] 14:03:22.519 INFO  chat: joined channel channel=cocostream`, and the indented lines below an entry (the rest of a long message, an error's stack) carry the same prefix. Each service also writes its full log, one JSON line per entry, to `logs/<service>.log` in the data folder. Setting `logging.level` to `debug` shows more (the Logging section of the Settings screen); `logging.terminal` set to `json` prints the raw JSON lines instead. A setting applies at each service's next start, which under `mise watch` is the next restart.

4. Run the dashboard on the host in a second terminal:

   ```bash
   mise run app
   ```

   The [dashboard](../guide/operate/dashboard.md) is a host process. It builds the page and the docs first, and the app itself the first time and after a change to its code (minutes), then opens the dashboard in a window, already unlocked. With no window it prints a one-time unlock link to its terminal (`Unlock this browser: http://127.0.0.1:3000/unlock?n=...`): open it to unlock that browser, or enter the control token when the page asks. The port is the setting `dashboard.port` (3000 by default).

To work on one service, start only that one:

```bash
mise watch --restart dev:salience
```

`mise run dev:salience` starts it once, without watching. A service whose outside dependency is missing idles instead of exiting, so you can start any subset. Which backends can be replaced by stand-ins is on [One service on its own](testing/isolated.md); with the settings `llm.provider` set to `mock`, `brain.memory.store` to `memory` and `brain.memory.embedder` to `hash` (or `COHOST_ISOLATION='{"LLM_PROVIDER":"mock","MEMORY_STORE":"memory","MEMORY_EMBEDDER":"hash"}'` in the shell) you can work on the brain with no model server and no database.

::: aside
`mise run dev` starts everything at once, including services you have no account for. They sulk in "degraded" and the rest carry on, which is more than I can say for most group projects.
:::

## Docker by hand

The app runs every Docker Compose command of an installed cohost, with the stack's files, profiles and images. Two things a developer still does with Docker directly; both read or delete and neither starts anything. `cohost` is the Compose project name, whatever folder the checkout is in.

### Reading a container's log

Each service writes its log to `logs/<service>.log` in the data folder; a container's own output, which is all the `tools` service and the infrastructure containers have, comes from Docker:

```bash
docker compose -p cohost logs --tail 50 cortex
```

Swap `cortex` for the service you are chasing.

### Deleting the memory database

This deletes every stored message, memory and viewer note. Stop the stack on the app's Services screen first, then remove the stopped containers and the database's volume:

```bash
docker compose -p cohost down
docker volume rm cohost_pg18-data
```

The next Launch creates an empty database. A volume named `cohost_pg-data` belongs to an older Postgres version and is not used; `docker volume rm cohost_pg-data` removes it.

## Adding or changing a service

Every service meets the same four obligations (the [module contract](https://github.com/CoderCoco-Studios/cohost/blob/main/docs/intent/module-contract/module-contract-design.md)): it is configurable from the dashboard, operable on its own, injectable with a test input, and built on the shared runtime. A service declares how it meets them in one entry of `crates/cohost-control/src/manifest.rs` and one of `packages/config/src/units.ts`: the settings sections it reads (`config`), its credentials (`secrets`), the stored documents it reads (`documents`) and whether it gets a state key (`stateKey`). The projection and the credential delivery hold exactly what those lists name, and the dashboard reads the same entries. See [Ways to extend cohost](extend/index.md) for the routes that are supported.

## Checks before you push

| Command | What it checks |
| --- | --- |
| `mise run test` | The Rust tests, the build, then every TypeScript test; see [Running the tests](testing/index.md) |
| `mise run lint` | The type check, oxlint, `cargo fmt --check` and Clippy; a warning fails it like an error |
| `mise run lid-check` | Every `@spec` ID in code and tests exists and is defined once |
| `mise run docs:build` | The documentation site, including its link and fact checks |

The TypeScript lint rules are in `.oxlintrc.json` at the repository root. A rule that is wrong for the project is turned off there, with a comment giving the reason; a single line that is a real exception gets `// oxlint-disable-next-line <rule> -- <reason>` above it.

Changes flow through the specs first: [How specs work](../project/spec-driven.md) explains the order.
