---
title: Environment and ports
description: Every environment variable cohost reads and every port it publishes, with the default and what it changes.
track: advanced
verified: a86e930
---

# Environment variables and ports

cohost takes no setting from a `.env` file or from environment variables. Every operator setting and every credential lives in the [settings store](../../start/glossary.md#settings-store) (see [Configuration](config.md)): the [Compose](../../start/glossary.md#docker-compose) choices (the [GPU](../../start/glossary.md#gpu) overlay, the [Kokoro](../../start/glossary.md#kokoro) and [Speaches](../../start/glossary.md#speaches) images, the [Docker](../../start/glossary.md#docker) executable) are its `stack` section, and the optional services follow from the settings at every Launch. Where the dashboard listens and whether it may stop Redis and Postgres are the `--host` and `--advanced` flags of the app, given after `--appimage-extract-and-run` to the installed AppImage or to `mise run app` in a checkout (see [Commands](commands.md) and [The dashboard](../../guide/operate/dashboard.md)). No environment variable overrides a setting, so a variable in your shell never shadows one.

Provider credentials such as `ANTHROPIC_API_KEY` or `AWS_ACCESS_KEY_ID` are not read from the environment. They are credentials of the settings store: `llm.claude.api_key`, `llm.bedrock.access_key_id` and `llm.bedrock.secret_access_key`, among others, set on the Settings screen.

The variables below are every one cohost reads. None is a value you set to configure cohost.

## Internal wiring

Where a service finds the other pieces before it can open the bus. These are not operator settings: the Compose file sets them in each [container](../../start/glossary.md#container)'s `environment` block, the unit runner behind `mise run dev:<service>` sets them for a host-run service, and anything else uses the loopback default.

| Variable | Default | What it does |
| --- | --- | --- |
| `REDIS_URL` | `redis://127.0.0.1:6379` | The [bus](../../start/glossary.md#bus). Compose sets `redis://redis:6379` for containers |
| `DATABASE_URL` | `postgres://cohost:cohost@127.0.0.1:5432/cohost` | Postgres for `memory`. Compose sets the `postgres` host name |
| `OLLAMA_URL` | `http://127.0.0.1:11434` | Ollama, for chat and embeddings |
| `TTS_URL` | `http://127.0.0.1:8880` | The TTS server `voice` calls |
| `STT_URL` | `http://127.0.0.1:8000` | The STT server `ears` calls |
| `VOICE_URL` | `http://127.0.0.1:8700` | The `voice` service's public base URL, which ends up in `voice.utterance`. Compose sets `http://voice:8700` |
| `VOICE_PORT` | `8700` | The port `voice` listens on |
| `COHOST_CREDENTIALS_FD` | unset | Set by the unit runner on a host-run service: the file descriptor (`3`) of the pipe its credentials arrive on |

The folder holding a unit's projection (`settings.json`: the settings sections and documents the unit declares, no credential) is not an environment variable. Each service is started with the argument `--config-dir <folder>` (or `--config-dir=<folder>`): the Compose file's commands pass `/app/config`, where `projections/<unit>/` of the data folder is mounted read-only, and the unit runner passes the data folder's `projections/<unit>/` itself. A relative folder is taken from the working directory. Started without the argument, a service reads `config/` under its working directory. `--config-dir` with no value, with an empty value or given twice stops the service at once with a one-line error.

The data directory is the per-user data folder, `~/.local/share/cohost` (`cohost` under `XDG_DATA_HOME` when that is an absolute path), the same for the installed app and a development checkout, and `/var/lib/cohost` in the containers, whose image sets `XDG_DATA_HOME=/var/lib`; the app mounts the parts a container needs from the host's data folder. It holds the settings store (`store/cohost.db` and its `store/backups/`), files that must outlive a restart, such as the fallback clip cache, each program's log file (`logs/<program>.log`), the projections (`projections/<unit>/`) and the runtime copy of the Compose files (`runtime/<version>/`, `runtime/checkout/` for a checkout), the folder every Compose command runs in. The settings store's [master key](../../start/glossary.md#master-key) is `~/.config/cohost/master.key`, mode 0600, outside the data folder so a copy of the data folder or of a backup carries no key; its text, shown once, is the [recovery key](../../start/glossary.md#recovery-key) to keep in your password manager. Every service publishes its [heartbeat](../../start/glossary.md#heartbeat) every 5 seconds, and the version in it is the workspace version, the `version` of cohost's root `package.json`, on the host and in a container alike; no variable sets it.

## Set on Compose processes by the control plane

The app sets these on every `docker compose` command it runs, as interpolations of the Compose file. They are not owner settings.

| Variable | What it carries |
| --- | --- |
| `COHOST_ISOLATION` | The isolation preset of an isolated start (see below); empty otherwise |
| `KOKORO_IMAGE` | `stack.images.kokoro`, the [TTS](../../start/glossary.md#tts) image; blank leaves the Compose file's pinned image |
| `SPEACHES_IMAGE` | `stack.images.speaches`, the [STT](../../start/glossary.md#stt) image; blank leaves the Compose file's pinned image |
| `COHOST_DATA_DIR` | The data folder's absolute path, the source of every bind mount of data |
| `COHOST_VERSION` | The app's version, which names the cohost images (`ghcr.io/codercoco-studios/cohost-<service>:<version>`) |
| `COHOST_SOURCE_DIR` | In a development checkout only: the checkout, the build context of the development overlay `docker-compose.build.yml` |

Every Compose command runs in the runtime copy, and a `.env` file there makes every one of them refuse, naming the file: cohost reads no setting from a `.env` file, and Compose would apply it.

## The control token

`CONTROL_TOKEN` is never configuration. cohost's one lock, the [control token](../../start/glossary.md#control-token), which you keep in your password manager, is set on the app's setup screen at first run and replaced from its Access panel; the settings store keeps only its verifier. It is the bearer token every route that changes something requires (an unlocked browser's session cookie counts in its place, and the app's own window needs neither), and the key the `ears` audio listener checks is derived from it (see [HTTP routes](http.md#ears-capture-endpoint)). The dashboard and the control plane refuse to start while their own process environment defines `CONTROL_TOKEN`, for example from a shell profile, naming the variable and never the value. No cohost program takes the token from the environment: a script that needs it asks for it at a hidden prompt or reads it from its standard input, and the programs that send audio to `ears` are given the listener key instead, which the app hands to its desktop audio helper and shows on the Settings screen's Store page (see [Send audio to ears](../extend/audio-in.md)). Never export it, in a shell profile or anywhere else.

## Test environment

`COHOST_TEST_ENV` marks the test environment. Only while it is set does cohost honour `COHOST_DATA_DIR` (the data directory), `CONFIG_DIR` (the folder holding a unit's projection, for a program started without `--config-dir`) and `COHOST_KEY_FILE` (the master key file), and the settings store then has no default key path. Outside the test environment a set `COHOST_DATA_DIR`, `CONFIG_DIR` or `COHOST_KEY_FILE` is ignored, with no warning. Every test task runs through `scripts/test-env.sh`, which sets `COHOST_DATA_DIR`, `CONFIG_DIR` and `COHOST_KEY_FILE` to temporary paths and `COHOST_TEST_ENV` to `1`, so no test opens your settings store or master key. They are never values the owner sets.

Set these yourself only to point a script or a test somewhere else:

| Variable | Default | What it does |
| --- | --- | --- |
| `STUB_TTS_PORT` | `8880` | The port of the stand-in TTS server (`mise run stub:tts`) |
| `STUB_LLM_PORT` | `11434` | The port of the stand-in Ollama chat server (`mise run stub:llm`) |
| `COHOST_TEST_DATABASE_URL` | unset | A [pgvector](../../start/glossary.md#pgvector) database for the memory store tests. They skip without it |
| `COHOST_APP_ROOT` | unset | Set by `mise run app` to the checkout root. Outside a test run the app then reads its UI, docs, seed and Compose files from that checkout, and exits 1 when it is not a directory. Unset, the app reads them from its own install, found from where its program lies; the working directory plays no part |
| `COHOST_LIVE_STACK` | unset | `1` runs the live-stack end-to-end test, which needs Docker |
| `COHOST_LIVE_CLAUDE_MODEL` | unset | A Claude model id that, together with the Claude API key the test reads from `ANTHROPIC_API_KEY`, runs the Claude API smoke test. It is the one place that variable is read, and only by that test |

## Platform

| Variable | What cohost reads it for |
| --- | --- |
| `PATH` | Finding `docker` when `stack.docker_bin` is `auto` |
| `HOME` | The home directory that holds the master key, `~/.config/cohost/master.key`, and, unless `XDG_DATA_HOME` names it, the data folder `~/.local/share/cohost` |
| `XDG_DATA_HOME` | When it is an absolute path, the data folder is `cohost` under it |
| `HOSTNAME` | The prefix of a service's bus consumer name (`local` when unset) |
| `WSLENV` | Forwarding the variables the control plane sets on `docker compose` to a Windows `docker.exe` on [WSL2](../../start/glossary.md#wsl2): the control plane adds their names to it |
| `NO_COLOR` | When set to anything non-empty, log lines in a terminal carry no colour ([no-color.org](https://no-color.org)). Colour is only ever used when the output is a terminal, never under `docker compose logs` or a redirect |

The log level, the terminal format and the log files are the `logging` settings section (see [Configuration](config.md#logging)), not variables. Each program's logger reads that section before the rest of the configuration.

## `COHOST_ISOLATION`

`COHOST_ISOLATION` is the one variable that can change a setting. It holds a single JSON object from override name to value, such as `{"LLM_PROVIDER":"mock","AVATAR_DRIVER":"null"}`. The control plane sets it on the `docker compose` process for an isolated start of one unit, and Compose passes it to that container; you never write it. The name is reserved for the control plane: do not set it in the shell. Where a value in the shell counts depends on how the service is started. On the Compose paths it is ignored: the app sets the variable itself on every `docker compose` command it runs (empty unless it is an isolated start). A service run on the host with `mise run dev:<service>` inherits the shell's environment through the unit runner, so a `COHOST_ISOLATION` set in that shell is applied to that service. To run a host service on a stand-in, set the real setting on the Settings screen instead (see [One service on its own](../testing/isolated.md)). The loader applies each entry to the config key in the table, so the unit runs with no external backend while the rest of the stack uses the settings as stored. The Settings screen reports a key that a running isolated unit has overridden. See [One service on its own](../testing/isolated.md).

The override names are labels inside that object, not environment variables: a plain `LLM_PROVIDER` in the shell is read by nothing. A malformed value, or a name not in the table, stops the service with an error naming `COHOST_ISOLATION`.

| Override name | Config key it selects | Stand-in effect |
| --- | --- | --- |
| `LLM_PROVIDER` | `llm.provider` | `mock` answers with deterministic offline replies |
| `MEMORY_STORE` | `brain.memory.store` | `memory` is an in-process store lost on exit |
| `MEMORY_EMBEDDER` | `brain.memory.embedder` | `hash` makes deterministic, offline [embeddings](../../start/glossary.md#embedding) |
| `VOICE_ENGINE` | `voice.engine` | `stub` returns a silent WAV sized from the text |
| `CHAT_SOURCES` | `chat.sources` | `[fake]` sends scripted or stdin messages with no channel |
| `VISION_ENABLED` | `vision.enabled` | `false` makes `eyes` idle and never touch OBS |
| `VISION_PROVIDER` | `vision.provider` | `stub` answers with fixed text and no model |
| `EARS_SOURCES` | `ears.sources` | A list such as `[http, dir]` listens to those sources only; `[]` idles |
| `EARS_STT_ENGINE` | `ears.stt_engine` | `stub` gives every clip a fixed transcript with no STT server |
| `CONNECTIONS_DISCORD_ENABLED` | `connections.discord.enabled` | `false` makes the Discord [connector](../../start/glossary.md#connector) idle and hold no connection |
| `MOUTH_DISCORD_ENABLED` | `mouth.outputs.discord.enabled` | `false` makes `mouth` play nothing on the `discord` output |
| `MOUTH_DRYRUN_ENABLED` | `mouth.outputs.dryrun.enabled` | `true` adds the `dryrun` output, which accepts every line and plays nothing |
| `AVATAR_DRIVER` | `avatar.driver` | `null` means no avatar app |

## Ports

Compose publishes each infrastructure port on `127.0.0.1` only, so nothing is reachable from another machine unless you change the compose file.

| Port | What | Published by | Notes |
| --- | --- | --- | --- |
| `3000` | The full dashboard (page, controls, Launch and Stop) | The host process (the app) | The setting `dashboard.port`, bound to `127.0.0.1` unless the app's `--host <address>` names another address |
| `3001` | The LAN listener: the [sink](../../start/glossary.md#sink) page, its audio and the playback report, for a second PC's [OBS](../../start/glossary.md#obs) [Browser Source](../../start/glossary.md#browser-source) | The host process | The setting `dashboard.lan_port`, all interfaces. Must differ from `dashboard.port` |
| `6379` | [Redis](../../start/glossary.md#redis) | `redis` | For `mise run dev` outside Docker |
| `5432` | [Postgres](../../start/glossary.md#postgres) | `postgres` | |
| `11434` | [Ollama](../../start/glossary.md#ollama) | `ollama` | |
| `8880` | The TTS server | `tts` | |
| `8000` | The STT server | `stt` | |
| `8700` | The `voice` service's HTTP: audio, fallback clips, `/health` | `voice` | The host-run dashboard proxies audio from it |
| `8881` | The Pocket voice engine server (runs when `voice.engine` is `pocket`) | `tts-pocket` | Container port 8000 |
| `8081` | The NeMo-Speech.cpp streaming STT server (runs when `ears.stt_engine` is `nemotron`) | `stt-nemotron` | Container port 8080 |
| `8082` | The moshi-server Kyutai STT server (runs when `ears.stt_engine` is `kyutai`) | `stt-kyutai` | Container port 8080 |
| `8765` | `ears`' `http` source | Published by Compose on `127.0.0.1` | `ears.http.port`; the container listens on every address of the container, and `ears.http.host` applies to an ears run outside Docker |

Both dashboard ports are settings read when the dashboard starts, so a change to `dashboard.port` or `dashboard.lan_port` (on the Settings screen) applies at its next start, and its startup log prints the URL it actually uses. The app's `--host <address>` flag, such as `--host 0.0.0.0`, opens the full dashboard to other machines, behind the same control token: they open it by this PC's IP address, or by a name listed in `dashboard.allowed_hosts` (the dashboard answers any other name with `403`), and need the control token or an unlock link like any browser. The dashboard logs a warning, and the token and an unlocked browser's session cookie then cross the network in cleartext over HTTP. This is the way to reach the dashboard from another machine: never put a port forward or a proxy in front of the loopback port, because it makes every machine that reaches it look local. An `ssh -L` tunnel opened from your own machine is fine. The app's `--advanced` flag lets a lifecycle action also stop and restart `redis` and `postgres`, which are read-only otherwise; it still needs the token.

Ports on the machines cohost connects to, which cohost does not publish, are settings: [obs-websocket](../../start/glossary.md#obs-websocket) on `vision.obs.port` (4455), [VTube Studio](../../start/glossary.md#vtube-studio) on `avatar.vtube_studio.port` (8001) and a [VMC](../../start/glossary.md#vmc) receiver on `avatar.vmc.port` (39539).
