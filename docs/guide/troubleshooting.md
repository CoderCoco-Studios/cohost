---
title: Troubleshooting
description: Symptoms, causes and fixes for the problems you are most likely to meet, grouped by the step you were on.
track: simple
verified: a86e930
---

# Troubleshooting

Find the step you were on, then the symptom. Each entry gives the likely cause and what to do. When a service misbehaves, start on the **Services** screen of the [dashboard](operate/dashboard.md) (read it with [Service health](operate/health.md)): each row's **Why** says in a sentence what is wrong. The image of every service starts, so a service that will not run almost always has a setting or an outside dependency to fix, and its row or its log says which.

### Where the logs are

Each line in the terminal and in a [container](../start/glossary.md#container) log reads `14:03:22.517 ERROR cortex: message`: the time, the level, the program and the message. A message of several lines, such as the list of problems in settings that fail their checks, prints as indented lines below it, and details such as an error's stack print indented underneath.

Every program also writes its full log to `logs/<program>.log` in your data folder, `~/.local/share/cohost` (`cohost` under `XDG_DATA_HOME` when that is set): `dashboard.log`, `chat.log`, `cortex.log`, `consolidate.log` and so on. Each line there is one JSON entry with every detail, including the exact time. A file that grows past 10 MiB is moved aside as `<program>.1.log` (then `.2.log`, `.3.log`) and the oldest beyond three is deleted; the `logging` settings (the Logging section of the Settings screen) change the level, the terminal format and those limits (see [Configuration](../advanced/reference/config.md#logging)). The `tools` service writes no file: its log is its container's ([Reading a container's log](../advanced/dev-setup.md#reading-a-container-s-log)).

### The `logs` folder or its files belong to root

- **Cause:** the containers run as root, so the log files they write are root's (mode 0644: you can read them, and only root can delete them). The app creates `logs` in the data folder as you before it starts any container; a Compose `up` run by hand with no `logs` folder there lets Docker create the folder as root, and programs you then run on your PC cannot write their log there. They warn once in the terminal and carry on without a file.
- **Fix:** `sudo chown -R "$USER" ~/.local/share/cohost/logs` gives the folder back to you. To remove container-written files, use `sudo rm ~/.local/share/cohost/logs/<file>`. With `XDG_DATA_HOME` set, the folder is `$XDG_DATA_HOME/cohost/logs`.

### Removing chat text from the logs

- **Cause:** the logs hold what passes through the co-host: chat messages, what it heard and what it said. A viewer's forget request removes their notes and memories, not log lines.
- **Fix:** delete the files under `logs/` in the data folder (with `sudo` for the ones containers wrote). Rotation also deletes old files on its own as new ones fill.

## Installing and starting the dashboard

### `@cohost/bus cannot load the native addon`

The full message continues `(...): looked for cohost-bus.linux-x64-gnu.node for platform ... at <path>.` and names the build that makes it.

- **Cause:** the [bus](../start/glossary.md#bus) client has a small compiled part, and it has not been built on this machine (or this machine is not 64-bit Linux, the only kind it supports). This happens only in a development checkout: the installer builds it, and `mise run app` builds it again when it is missing, so this message means a program of the checkout was started some other way, or the build failed.
- **Fix:** in the checkout, run `scripts/install.sh` again and read the error its build prints. The build uses the Rust and Zig that mise installs from `mise.toml`; if `mise install` reports a problem, fix that first. See [What you need](install/prerequisites.md).

### The dashboard will not start, mentioning `CONTROL_TOKEN`

The terminal shows `the dashboard cannot start:` followed by the reason.

- **Cause:** the environment of the shell that started the dashboard defines `CONTROL_TOKEN`, for example from a shell profile: the [control token](../start/glossary.md#control-token) belongs only in your password manager, so the dashboard refuses to start while a copy sits in its environment, and names the variable (never the value). A [settings store](../start/glossary.md#settings-store) that holds no control token yet is not a refusal: cohost starts on its setup screen, where you set one. The control plane refuses a `CONTROL_TOKEN` in its own environment the same way, before it starts any container.
- **Fix:** keep the token: save it in your password manager, then `unset CONTROL_TOKEN` in that shell and remove it from any shell profile that sets it. Start cohost again; when the store holds no token yet, choose "Use my own" on the setup screen and enter the one you kept.

### The dashboard shows Config recovery

The page shows **Config recovery** instead of the usual screens, and the terminal shows `config recovery mode: <cause>, <n> problems; fix them at http://127.0.0.1:3000`.

- **Cause:** the settings store cannot be used, so every other program would refuse to start; the dashboard starts in recovery mode to let you fix it instead of exiting. Launch, Rebuild and every service start or restart are refused until it is fixed. The cause is one of four:
  - `damaged store`: the store file fails its integrity check.
  - `newer store`: the store was made by a newer cohost build than this one.
  - `missing key`: the [master key](../start/glossary.md#master-key) file is missing, is not the key the store was encrypted with, or can be read by other users.
  - `invalid settings`: stored settings fail this build's checks, for example after an update changed a setting's rules.
- **Fix:** open the page at the address in the log (the usual one, or `http://localhost:3000` when the `dashboard` settings themselves fail). For a damaged store, restore one of the listed backups or import an export; the damaged file is kept aside as `cohost.db.damaged-<stamp>`. For a newer store, update cohost to the build that made it. For a missing key, enter your [recovery key](../start/glossary.md#recovery-key) (in the cohost window, or a browser on the same PC), or as a last resort discard the stored credentials and enter them again. For invalid settings, each failing setting has its own row: type a value and press **Set**, or press **Reset to default**; **Reset all failing keys** resets every one it can. If the stack is still running from before, **Stop the stack** stops it. When nothing is left to fix, the page says the dashboard is starting and reloads into the normal screens; there is nothing to restart.
- **The page asks for the token.** The cohost window never does. In a browser, every button asks for the control token unless the browser is unlocked. For a damaged store, a newer store or a missing key no unlock link works there: enter the control token from your password manager. If the store is too damaged even to check the token, the page says that it is repaired in the cohost app's window, on the PC cohost runs on. [Recovery mode](operate/settings.md#recovery-mode) has the details.

### The address is already in use

- **Cause:** something else on your PC uses port 3000 or 3001.
- **Fix:** cohost prints the port that is taken and stops. Close the program that holds it and start cohost again. To move cohost off those ports for good, change `dashboard.port` and `dashboard.lan_port` (3000 and 3001 by default, and they must differ) in the Settings screen's **Dashboard** section, then restart cohost. The startup log prints the URL it actually uses.

### The Access dialog rejects my token

- **Cause:** the token you typed is not the control token set in the settings store, or a new one was set since you saved yours.
- **Fix:** paste the whole token from your password manager, with no spaces or quotes. A rejected token is never kept, so you can try again in the same dialog. If the token is lost, see [I forgot the control token](#i-forgot-the-control-token).

### The unlock link says it is not valid

- **Cause:** each unlock link works once and only for 10 minutes, and a restart of the dashboard ends the links it printed before. The link was already opened, is older than 10 minutes, or came from an earlier start.
- **Fix:** make a new link in the cohost window or any unlocked browser (Access, **Unlock another browser**) and open it. With no window and no unlocked browser, restart cohost: it prints a new link in its terminal.

### I forgot the control token

- **Cause:** the settings store keeps only a check value of the token, never the token itself, so nothing on the PC can show it again.
- **Fix:** replace it in the cohost window, which needs no token: on the PC cohost runs on, open the Access panel there (the **Unlocked** button in the header), choose **Set a new control token** and save the new token in your password manager. Where cohost runs without a window, do it in the browser that opened the link the app printed in its terminal. This locks every other browser: unlock each again with the new token or a fresh unlock link (Access, **Unlock another browser**). The dialog then offers to restart `ears` and the desktop audio helper, so they get the listener key that goes with the new token. See [A lost control token](operate/settings.md#a-lost-control-token).

### I set a new control token and the page is locked again

- **Cause:** expected. Setting a new control token ends the session of every browser the unlock link unlocked; only the cohost window stays unlocked.
- **Fix:** enter the new token in the Access dialog, or open a fresh unlock link made in the cohost window (Access, **Unlock another browser**). Restart `ears` from the banner the Settings screen shows, and the desktop audio helper when the dialog offers it, so they get the audio listener key that goes with the new token.

### My settings are not being read

- **Cause:** the co-host reads the settings store, `store/cohost.db`, from your data folder: `~/.local/share/cohost` (or `cohost` under `XDG_DATA_HOME` when that is set), whether the app is installed or run from a checkout. A store in some other folder is ignored, and no environment variable or file overrides a setting. A service never opens the store: before it starts, cohost writes the unit's projection, `projections/<unit>/settings.json` in the data folder, and the service reads its settings from there, from the folder its `--config-dir` argument names. The example settings the app carries are only the seed of a new store: nothing changes them in a store that exists.
- **Fix:** change settings on the **Settings** screen, which shows each stored value marked `saved`. The data folder is always that per-user folder. A changed setting applies when the service that reads it next starts.

### A program on my PC cannot reach the voice service

- **Cause:** a program on your PC finds the voice service at `VOICE_URL`, which defaults to the loopback address `http://127.0.0.1:8700`, and the stack publishes that port only on your own PC; the containers reach it at `http://voice:8700` on the [Compose](../start/glossary.md#docker-compose) network. Both addresses are internal wiring, not settings.
- **Fix:** check the voice service is `up` on the Services screen, and start or restart it if it is not.

### Services say `waiting for credentials` after a reboot

- **Cause:** Docker restarted the containers, but a container gets its credentials only from the control plane, into memory that a restart empties. Until then each service reports `waiting for credentials` and shows as unhealthy.
- **Fix:** start cohost, which hands every waiting service its credentials when it starts and whenever one waits. See [after a reboot](operate/settings.md#after-a-reboot).

### The master key is lost

The dashboard starts in recovery mode with the cause `missing key`, naming the key file `~/.config/cohost/master.key`.

- **Cause:** the key that encrypts your stored credentials is missing (a new PC, a wiped home folder) or is not the key the store was made with. cohost never makes a new key over a store that holds credentials, because the credentials would be lost.
- **Fix:** on the **Config recovery** screen, in the cohost window or a browser on the same PC, paste the [recovery key](../start/glossary.md#recovery-key) from your password manager under **Restore the master key** and press **Save key**. A backup taken with the old key needs that key too. With no recovery key, **Discard the stored credentials** (type `delete credentials` to confirm) deletes every stored credential and makes a new key; enter the credentials again on the Settings screen and save the new recovery key, which the banner's **Show the recovery key** opens in the cohost window. See [the recovery key](operate/settings.md#the-recovery-key).

## Docker and Launch

### The stack status says `Docker unavailable`

- **Cause:** the dashboard could not run the `docker` command. On [WSL2](../start/glossary.md#wsl2) without Docker Desktop's WSL integration, there is no `docker` on the path; [Docker](../start/glossary.md#docker) lives in Windows as `docker.exe`.
- **Fix:** set `stack.docker_bin` to `docker.exe` on the Settings screen (**Stack** section), then press **Launch**. At its default, `auto`, cohost runs `docker` when it is on the path and `docker.exe` otherwise. The **Stack** card shows what Docker said, which usually names the real problem (for example, the Docker daemon is not running).

### Launch takes forever the first time

- **Cause:** the first Launch downloads every service image (in a development checkout, builds them) and the models, several gigabytes in all.
- **Fix:** wait. The **Stack** card shows the phase (**Pulling images** while it downloads them) and a timer. Later Launches reuse what they have.

### Launch fails while it reads Pulling images

- **Cause:** the installed app downloads cohost's images of its own version (`ghcr.io/codercoco-studios/cohost-<service>:<version>`) before it starts the stack, and a download failed, usually the network. The **Stack** card shows what Docker said.
- **Fix:** check your connection and disk space, then press **Launch** again. The images it already has are kept, and a download that was cut off carries on from where it stopped. The download may run for up to 6 hours before cohost gives up on it.

### Launch fails saying a port is already in use

- **Cause:** the stack publishes its own Redis, [Postgres](../start/glossary.md#postgres), [Ollama](../start/glossary.md#ollama) and speech servers on fixed ports of your machine (6379, 5432, 11434, 8880 and 8000), and another program already listens on one of them. The most common is an Ollama you installed on the machine itself, on 11434. The **Stack** card names the port.
- **Fix:** stop the other program (for a host Ollama, `sudo systemctl stop ollama`, and `sudo systemctl disable ollama` to keep it off), then press **Launch** again. cohost runs its own copy of each of these, so it does not need yours.

### Every Docker action refuses, naming a `.env` file

The **Stack** card says `<path> exists: cohost reads no .env and Compose would apply it; delete it`.

- **Cause:** a file named `.env` sits in the runtime copy, the folder the app runs [Docker Compose](../start/glossary.md#docker-compose) from: `runtime/<version>/.env` in the data folder (`runtime/checkout/.env` for a development checkout). Compose would apply it to every command, so cohost runs none while it is there. cohost reads no setting from a `.env` file.
- **Fix:** delete the file the message names, then press **Launch** again. Every setting is on the **Settings** screen.

### A model did not download

- **Cause:** the `models` one-shot exits with an error if the main, vision or [embedding](../start/glossary.md#embedding) model fails to download. The models are the ones the `llm.model`, `llm.embed_model` and `vision.model` settings name. A failed download of a hook model is only a warning.
- **Fix:** check disk space and your connection, then press **Launch** again to retry. The **Infrastructure** rows of the Services screen show whether `models` ended in an error.

### Launch, Stop or a restart answers `busy`

- **Cause:** one lock keeps two stack or service actions from colliding, and another action, started from this page or another browser, is still running.
- **Fix:** wait for it to finish. A lock left behind by a crashed process clears automatically.

## Services and health

### A service is `stale`, `down` or `crash-looping`

- **Cause:** it stopped, crashed, or cannot start. `crash-looping` means it restarted three times in a minute.
- **Fix:** read the row's **Why**, then the service's log (`logs/<service>.log` in the data folder, or its container's: [Reading a container's log](../advanced/dev-setup.md#reading-a-container-s-log)). Common finds are a missing account setting, a model server that is not running, or the native addon error above. See [Service health](operate/health.md) for what each state means.

### Everything is `unknown`

- **Cause:** nothing has been launched, or the dashboard cannot reach Redis, the system's [message bus](../start/glossary.md#redis).
- **Fix:** press **Launch**. If the **Stack** card says the bus is unreachable, that is the same fault.

### A service is `degraded` with a dependency `down`

- **Cause:** a thing it relies on is not answering. A name like `hook.cortex.critic` means a [hook](../start/glossary.md#hook) set to ask a model or your own server cannot reach it. The service carries on with its built-in rules meanwhile.
- **Fix:** fix or restart the named dependency, or set the hook back to `rules`.

### `ears` answers 401, or `deps.http` is `down` with the listener key missing

- **Cause:** the `http` audio listener checks every clip for a key derived from the control token, on loopback too. Either `ears` has not received its credentials (it says `waiting for credentials`; see above), the control token changed since `ears` started, or the client sending the clip holds an older key.
- **Fix:** start or restart `ears` on the Services screen; after setting a new control token, restart it too. Then start the client again with the current key: for the desktop audio helper, **Stop** and **Start** on its row under **Host helpers**, which gives it the key; for a program of your own, the key the Store page's **Ears listener key** card shows. See [Send audio to ears](../advanced/extend/audio-in.md).

### The `chat` service does nothing

- **Cause:** `chat.twitch.channel` is empty, so the chat service stays idle and logs a warning.
- **Fix:** set `chat.twitch.channel` on the **Settings** screen (Chat; see [Twitch chat](connect/twitch.md)) and restart `chat`. For scripted messages with no channel, start `chat` isolated (the **Isolated** switch in the **Start** dialog on the Services screen), or add `fake` to `chat.sources`.

### The `youtube` chat source stops with a reason

The `chat` log and the Services screen name the reason. Each one has one fix:

- `chat.youtube.video is not a YouTube video URL or id`: the value names no video. Use the watch link or the video id, not a channel or handle.
- `the API key was rejected` or `authentication failed`: the key is wrong or not set. Set the credential `chat.youtube.api_key` on the **Settings** screen, then restart `chat`.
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
- **Fix:** restart the services that read them; the **Settings** screen names them after a save and offers to restart them, and [Starting and stopping](operate/start-stop.md) shows how. A credential saved on the **Settings** screen applies the same way: restart the service that reads it. The **Stack** settings and the settings that turn an optional service on or off apply at the next **Launch**.

### A reflex never fires

- **Cause:** the pattern does not match the text (check the escaping: backslashes are doubled in YAML), the `on` sense is wrong, or the rule is still in its cooldown.
- **Fix:** test with **Would the co-host answer this?** in the dashboard's Attention lab, using a line that should match. See [When it talks](tune/talkativeness.md).

### The face never changes

- **Cause:** no avatar driver is configured, or the avatar app is not connected.
- **Fix:** follow [Avatar](connect/avatar.md). Meanwhile the **Avatar** section of the dashboard's Mouth lab still follows the mood.

## Memory

### The Viewers screen asks for the token or says 401

- **Cause:** this browser is locked. Viewer notes are personal data, so reading them needs the control token like every change does.
- **Fix:** enter the control token from your password manager in the Access dialog, or open an unlock link made in the cohost window (Access, **Unlock another browser**). See [Memory and viewer notes](tune/memory.md).

### The memory service will not start after I changed the embedding model

- **Cause:** the new model's vectors are a different size from the stored ones, so the service refuses to start.
- **Fix:** stop memory and press **Re-embed memory** under **Memory maintenance** on the Services screen's **Stack** card. See [Starting and stopping](operate/start-stop.md).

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
