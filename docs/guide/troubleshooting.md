---
title: Troubleshooting
description: Symptoms, causes and fixes for the problems you are most likely to meet, grouped by the step you were on.
track: simple
verified: a86e930
---

# Troubleshooting

Find the step you were on, then the symptom. Each entry gives the likely cause and what to do. When a service misbehaves, two tools help every time: the **Services** screen of the [dashboard](operate/dashboard.md) (read it with [Service health](operate/health.md)) and a service's [container](../start/glossary.md#container) log:

```bash
mise run cohostctl -- compose logs --tail 50 cortex
```

Swap `cortex` for the service you are chasing. The images for every service build and start, so a service that will not run almost always has a setting or an outside dependency to fix, and its log says which.

### Where the logs are

Each line in the terminal and in a container log reads `14:03:22.517 ERROR cortex: message`: the time, the level, the program and the message. A message of several lines, such as the list of problems in settings that fail their checks, prints as indented lines below it, and details such as an error's stack print indented underneath.

Every program also writes its full log to `data/logs/<program>.log` in the checkout: `dashboard.log`, `chat.log`, `cortex.log`, `consolidate.log` and so on. Each line there is one JSON entry with every detail, including the exact time. A file that grows past 10 MiB is moved aside as `<program>.1.log` (then `.2.log`, `.3.log`) and the oldest beyond three is deleted; the `logging` settings (the Logging section of the Settings screen) change the level, the terminal format and those limits (see [Configuration](../advanced/reference/config.md#logging)). The `tools` service writes no file: read it with `mise run cohostctl -- compose logs tools`.

### `data/logs` or its files belong to root

- **Cause:** the containers run as root, so the log files they write are root's (mode 0644: you can read them, and only root can delete them). The dashboard, `cohostctl` and the installer create `data/logs` as you before any container starts; a plain `docker compose up` run by hand on a checkout with no `data/logs` lets Docker create the folder as root, and programs you then run on your PC cannot write their log there. They warn once in the terminal and carry on without a file.
- **Fix:** `sudo chown -R "$USER" data/logs` gives the folder back to you. To remove container-written files, use `sudo rm data/logs/<file>`.

### Removing chat text from the logs

- **Cause:** the logs hold what passes through the co-host: chat messages, what it heard and what it said. A viewer's forget request removes their notes and memories, not log lines.
- **Fix:** delete the files under `data/logs/` (with `sudo` for the ones containers wrote). Rotation also deletes old files on its own as new ones fill.

## Installing and starting the dashboard

### `@cohost/bus cannot load the native addon`

The full message continues `(...): looked for cohost-bus.linux-x64-gnu.node for platform ... at <path>. Build it with mise run build:native.`

- **Cause:** the [bus](../start/glossary.md#bus) client has a small compiled part, and it has not been built on this machine (or this machine is not 64-bit Linux, the only kind it supports). Every `mise run` task that starts a program on your machine, such as `mise run cohostctl` or `mise run dev:chat`, builds it first, so this message means the program was started some other way, or the build failed.
- **Fix:** start the program through its task (`mise run cohostctl`, `mise run dev:chat`), or build the part with `mise run build:native` and read the error it prints. The build uses the Rust and Zig that mise installs from `mise.toml`; if `mise run doctor` or `mise install` reports a problem, fix that first. See [What you need](install/prerequisites.md).

### The dashboard will not start, mentioning `CONTROL_TOKEN`

The terminal shows `the dashboard cannot start:` followed by the reason.

- **Cause:** one of two things. The environment of the shell that started the dashboard defines `CONTROL_TOKEN`, for example from a shell profile: the [control token](../start/glossary.md#control-token) belongs only in your password manager, so the dashboard refuses to start while a copy sits in its environment, and names the variable (never the value). Or the [settings store](../start/glossary.md#settings-store) holds no control token yet. The control plane refuses a `CONTROL_TOKEN` in its own environment the same way, before it starts any container.
- **Fix:** for a `CONTROL_TOKEN` in the environment, keep the token: run `mise run config:token -- --stdin` and paste it at the hidden prompt, save it in your password manager, then `unset CONTROL_TOKEN` in that shell and remove it from any shell profile that sets it. When no token is set, run `mise run config:token`, which makes one and prints it once: save it. Then start the dashboard again and open the [unlock link](../start/glossary.md#unlock-link) it prints.

### The dashboard shows Config recovery

The page shows **Config recovery** instead of the usual screens, and the terminal shows `config recovery mode: <cause>, <n> problems; fix them at http://127.0.0.1:3000`.

- **Cause:** the settings store cannot be used, so every other program would refuse to start; the dashboard starts in recovery mode to let you fix it instead of exiting. Launch, Rebuild and every service start or restart are refused until it is fixed, and so are `cohostctl launch`, `rebuild`, `start`, `restart` and `restart-all`. The cause is one of four:
  - `damaged store`: the store file fails its integrity check.
  - `newer store`: the store was made by a newer cohost build than this checkout.
  - `missing key`: the [master key](../start/glossary.md#master-key) file is missing, is not the key the store was encrypted with, or can be read by other users.
  - `invalid settings`: stored settings fail this build's checks, for example after an update changed a setting's rules.
- **Fix:** open the page at the address in the log (the usual one, or `http://localhost:3000` when the `dashboard` settings themselves fail). For a damaged store, restore one of the listed backups or import an export; the damaged file is kept aside as `cohost.db.damaged-<stamp>`. For a newer store, update cohost to the build that made it. For a missing key, enter your [recovery key](../start/glossary.md#recovery-key) (from a browser on the same PC), or as a last resort discard the stored credentials and enter them again. For invalid settings, each failing setting has its own row: type a value and press **Set**, or press **Reset to default**; **Reset all failing keys** resets every one it can. If the stack is still running from before, **Stop the stack** stops it, as `mise run cohostctl stop-all` does. When nothing is left to fix, the page says the dashboard is starting and reloads into the normal screens; there is nothing to restart.
- **The page asks for the token.** Every button asks for the control token unless the browser is unlocked. For a damaged store, a newer store or a missing key there is no unlock link: enter the control token from your password manager. If the store is too damaged even to check the token, the page lists the commands to run on the PC instead: `mise run config:restore -- <backup>`, `mise run config:import -- <file>` or `mise run config:key -- --restore`. `mise run config:check` prints the same problems in a terminal, or `ok`. [Recovery mode](operate/settings.md#recovery-mode) has the details.

### The address is already in use

- **Cause:** something else on your PC uses port 3000 or 3001.
- **Fix:** set the `dashboard.port` and `dashboard.lan_port` settings (3000 and 3001 by default, and they must differ) with `mise run config:set -- dashboard.port 3100`, then start the dashboard again. The startup log prints the URL it actually uses.

### The Access dialog rejects my token

- **Cause:** the token you typed is not the control token set in the settings store, or a new one was set with `mise run config:token` since you saved yours.
- **Fix:** paste the whole token from your password manager, with no spaces or quotes. A rejected token is never kept, so you can try again in the same dialog. If the token is lost, see [I forgot the control token](#i-forgot-the-control-token).

### The unlock link says it is not valid

- **Cause:** each unlock link works once and only for 10 minutes, and a restart of the dashboard ends the links it printed before. The link was already opened, is older than 10 minutes, or came from an earlier start.
- **Fix:** while the dashboard runs, run `mise run dashboard:unlock` and open the link it prints, or restart cohost (`mise run app`): its window opens unlocked, and with no window it prints a new link in its terminal.

### I forgot the control token

- **Cause:** the settings store keeps only a check value of the token, never the token itself, so nothing on the PC can show it again.
- **Fix:** run `mise run config:token`, which makes a new token and prints it once; save it in your password manager. This ends every unlocked browser session: open a fresh unlock link (`mise run dashboard:unlock`, which asks for the new token) and press **Restart all**, so `ears` gets its listener key from the new token.

### I set a new control token and the page is locked again

- **Cause:** expected. Setting a token with `mise run config:token` ends the session of every browser the unlock link unlocked.
- **Fix:** open a fresh unlock link with `mise run dashboard:unlock`, or enter the new token in the Access dialog. Then press **Restart all**, so `ears` gets the audio listener key derived from the new token.

### My settings are not being read

- **Cause:** the co-host reads the settings store, `data/store/cohost.db`, from the workspace root: `COHOST_APP_ROOT`, which `mise run app` sets to the cohost checkout's top folder, else the nearest folder above where it runs that holds `pnpm-workspace.yaml`. A store in some other folder is ignored, and no environment variable or file overrides a setting. The example files under `config/` are only the seed of a new store: editing them changes nothing in a store that exists.
- **Fix:** change settings on the **Settings** screen or with `mise run config:set -- <path> <value>`; `mise run config:get -- <path>` prints the stored value. The data folder is always `data/` under the workspace root. A changed setting applies when the service that reads it next starts.

### A program on my PC cannot reach the voice service

- **Cause:** a program on your PC finds the voice service at `http://127.0.0.1:8700`, and the stack publishes that port only on your own PC; the containers reach it at `http://voice:8700` on the [Compose](../start/glossary.md#docker-compose) network. Both addresses are internal wiring, not settings.
- **Fix:** check the voice service is `up` on the Services screen, and start or restart it if it is not.

### Services say `waiting for credentials` after a reboot

- **Cause:** Docker restarted the containers, but a container gets its credentials only from the control plane, into memory that a restart empties. Until then each service reports `waiting for credentials` and shows as unhealthy. The same happens after a Compose `up` run by hand with `mise run cohostctl -- compose up`.
- **Fix:** start cohost with `mise run app`, which hands every waiting service its credentials when it starts and whenever one waits, or run `mise run deliver` without it. See [after a reboot](operate/settings.md#after-a-reboot).

### The master key is lost

The dashboard starts in recovery mode with the cause `missing key`, or a `mise run config:*` command refuses, naming the key file `~/.config/cohost/master.key`.

- **Cause:** the key that encrypts your stored credentials is missing (a new PC, a wiped home folder) or is not the key the store was made with. cohost never makes a new key over a store that holds credentials, because the credentials would be lost.
- **Fix:** run `mise run config:key -- --restore` and paste the [recovery key](../start/glossary.md#recovery-key) from your password manager at the hidden prompt, or enter it on the recovery page. A backup taken with the old key needs that key too. With no recovery key, `mise run config:reset-credentials` (type `delete credentials` when asked) deletes every stored credential and makes a new key; enter the credentials again on the Settings screen, save the new recovery key it prints, and run `mise run config:token` again so `ears` gets its listener key. See [the recovery key](operate/settings.md#the-recovery-key).

## Docker and Launch

### The stack status says `Docker unavailable`

- **Cause:** the dashboard could not run the `docker` command. On [WSL2](../start/glossary.md#wsl2) without Docker Desktop's WSL integration, there is no `docker` on the path; [Docker](../start/glossary.md#docker) lives in Windows as `docker.exe`.
- **Fix:** set `stack.docker_bin` to `docker.exe` on the Settings screen (**Stack** section), or run `mise run config:set -- stack.docker_bin docker.exe`, then press **Launch**. At its default, `auto`, cohost runs `docker` when it is on the path and `docker.exe` otherwise. The **Stack** card shows what Docker said, which usually names the real problem (for example, the Docker daemon is not running).

### Launch takes forever the first time

- **Cause:** the first Launch builds every service image and downloads the models, several gigabytes in all.
- **Fix:** wait. The **Stack** card shows the phase and a timer. Later Launches reuse what was built.

### A model did not download

- **Cause:** the `models` one-shot exits with an error if the main, vision or [embedding](../start/glossary.md#embedding) model fails to download. The models are the ones the `llm.model`, `llm.embed_model` and `vision.model` settings name. A failed download of a hook model is only a warning.
- **Fix:** check disk space and your connection, then press **Launch** again to retry. The **Infrastructure** rows of the Services screen show whether `models` ended in an error.

### Launch, Stop or a restart answers `busy`

- **Cause:** the dashboard and `cohostctl` share one lock so two actions never collide, and the other is mid-action.
- **Fix:** wait for it to finish. A lock left behind by a crashed process clears automatically.

## Services and health

### A service is `stale`, `down` or `crash-looping`

- **Cause:** it stopped, crashed, or cannot start. `crash-looping` means it restarted three times in a minute.
- **Fix:** read its log with `mise run cohostctl -- compose logs --tail 50 <service>`. Common finds are a missing account setting, a model server that is not running, or the native addon error above. See [Service health](operate/health.md) for what each state means.

### Everything is `unknown`

- **Cause:** nothing has been launched, or the dashboard cannot reach Redis, the system's [message bus](../start/glossary.md#redis).
- **Fix:** press **Launch**. If the **Stack** card says the bus is unreachable, that is the same fault.

### A service is `degraded` with a dependency `down`

- **Cause:** a thing it relies on is not answering. A name like `hook.cortex.critic` means a [hook](../start/glossary.md#hook) set to ask a model or your own server cannot reach it. The service carries on with its built-in rules meanwhile.
- **Fix:** fix or restart the named dependency, or set the hook back to `rules`.

### `ears` answers 401, or `deps.http` is `down` with the listener key missing

- **Cause:** the `http` audio listener checks every clip for a key derived from the control token, on loopback too. Either `ears` has not received its credentials (it says `waiting for credentials`; see above), the control token changed since `ears` started, or the client sending the clip holds an older key.
- **Fix:** start or restart `ears` from the dashboard or `cohostctl`; after setting a new control token, press **Restart all**. Then start the client again with the current key: `mise run desktop-audio` for the desktop capture helper, or `mise run config:listener-key` piped into an example client. See [Send audio to ears](../advanced/extend/audio-in.md).

### The `chat` service does nothing

- **Cause:** `chat.twitch.channel` is empty, so the chat service stays idle and logs a warning.
- **Fix:** set `chat.twitch.channel` on the **Settings** screen (Chat) or with `mise run config:set -- chat.twitch.channel <your channel>` (see [Twitch chat](connect/twitch.md)) and restart `chat`. For scripted messages with no channel, start `chat` isolated (the **Isolated** switch in the **Start** dialog on the Services screen, or `mise run cohostctl start chat --isolated`), or add `fake` to `chat.sources`.

### The `youtube` chat source stops with a reason

The `chat` log and the Services screen name the reason. Each one has one fix:

- `chat.youtube.video is not a YouTube video URL or id`: the value names no video. Use the watch link or the video id, not a channel or handle.
- `the API key was rejected` or `authentication failed`: the key is wrong or not set. Set the credential `chat.youtube.api_key` on the **Settings** screen or with `mise run config:secret -- chat.youtube.api_key`, then restart `chat`.
- `live chat is disabled for this broadcast` or `the broadcast has ended`: the source stops and does not retry. Start a new broadcast, set its URL and restart `chat`.
- `this chat refuses the API key`: the key works for the lookup but not for this chat. Check the key's project and its restrictions.
- `video ... was not found`: private, deleted or mistyped. Check the URL.

### The `youtube` source is `retrying` with the reason `quota`

The daily YouTube Data API quota is spent. The source looks the broadcast up again every hour and resumes on its own. A larger `chat.youtube.poll_floor_ms` spends less.

## The co-host's behaviour

### It never speaks

Work down the list:

1. The header status says `Muted`: press **Unmute co-host** (or `m`) to unmute.
2. Audio is off in the browser: press **Audio off** in the dashboard header so it reads **Audio on** (on the sink page, **Turn audio on**), or on the [sink](../start/glossary.md#sink) page [OBS](../start/glossary.md#obs) plays. Browsers block sound until you press it.
3. [Salience](../start/glossary.md#salience) has nothing worth answering. Mention its name with **Pretend to be a viewer** in the dashboard's Nerves lab. If that works, lower `speak_threshold` or `idle_chatter_ms`; see [When it talks](tune/talkativeness.md).
4. A brain part is paused: the Services screen shows a `Paused` badge; press **Resume**.
5. The voice service is not `up`.

### It only says canned lines

- **Cause:** a mock backend is on. An isolated start of `cortex` (or `llm.provider: mock`) gives deterministic offline replies. The mode column says `mock`.
- **Fix:** restart the unit without **Isolated** (see [Install for real](install/real-install.md)), and check that the `llm.provider` setting (Language model on the **Settings** screen) names a real provider.

### I changed a setting and nothing happened

- **Cause:** services read their settings when they start.
- **Fix:** restart the services that read them; the **Settings** screen names them after a save and offers to restart them, and [Starting and stopping](operate/start-stop.md) shows how. A credential saved on the **Settings** screen or with `mise run config:secret` applies the same way: restart the service that reads it. The **Stack** settings and the settings that turn an optional service on or off apply at the next **Launch**.

### A reflex never fires

- **Cause:** the pattern does not match the text (check the escaping: backslashes are doubled in YAML), the `on` sense is wrong, or the rule is still in its cooldown.
- **Fix:** test with **Would the co-host answer this?** in the dashboard's Attention lab, using a line that should match. See [When it talks](tune/talkativeness.md).

### The face never changes

- **Cause:** no avatar driver is configured, or the avatar app is not connected.
- **Fix:** follow [Avatar](connect/avatar.md). Meanwhile the **Avatar** section of the dashboard's Mouth lab still follows the mood.

## Memory

### The Viewers screen asks for the token or says 401

- **Cause:** this browser is locked. Viewer notes are personal data, so reading them needs the control token like every change does.
- **Fix:** enter the control token from your password manager in the Access dialog, or open the unlock link the dashboard printed (`mise run dashboard:unlock` prints a fresh one). See [Memory and viewer notes](tune/memory.md).

### The memory service will not start after I changed the embedding model

- **Cause:** the new model's vectors are a different size from the stored ones, so the service refuses to start.
- **Fix:** stop memory and run `mise run cohostctl reembed`. See [Starting and stopping](operate/start-stop.md).

### No notes are being written about viewers

- **Cause:** the notes models (the `llm.model` entries under `brain.memory.notes.capture` and `brain.memory.notes.consolidator`) did not download, or the memory service is in [mock mode](../start/glossary.md#mock-mode) with the in-memory store.
- **Fix:** Launch again so `models` retries the download, and check the memory row on the Services screen.

### The reflection pass did nothing

- **Cause:** fewer than 5 new memories since the last reflection, a model answer with no bullet points, or another memory job running. See [After a stream](operate/after-stream.md).

## Known limits

- **Old traffic can reappear.** The bus keeps its history in Redis between runs, so replaying it with the developer tools shows messages from earlier sessions. A **fresh** start skips the backlog.
- **Not everything has been tried against the real service.** What has been run live and what has not is on the [Status page](../project/status.md).

## Still stuck

Ask in an issue on [the GitHub repository](https://github.com/CoderCoco-Studios/cohost), and include the service's log and its row from the Services screen.
