---
title: Install for real
description: Run the installer, start cohost, finish first-run setup in its window (the control token and the recovery key), enter your settings and credentials on the Settings screen and launch the real stack with real models.
track: simple
verified: a86e930
---

# Install for real

By the end of this page you will have the real stack running: a language model answering, real speech, and the dashboard ready for you to plug in Twitch, Discord, OBS and an avatar one at a time.

## What you need

- A working [mock-mode run](first-run.md), or at least a machine that meets [What you need](prerequisites.md).
- If you did the mock run, there is nothing to undo: the real run starts every service without the **Isolated** option, so each one uses its real backend.
- Good internet and patience. The first Launch downloads the [container](../../start/glossary.md#container) images and the default models, several gigabytes in all.

## Steps

1. If you have not already, clone the repository and step into it.

   ```bash
   git clone https://github.com/CoderCoco-Studios/cohost.git
   cd cohost
   ```

2. Run the installer. It takes no option.

   ```bash
   ./scripts/install.sh
   ```

   This installs [Docker](../../start/glossary.md#docker) and mise if they are missing, installs the project's Node, pnpm, Rust, Zig and Python through mise, and builds the code, the connection to the [bus](../../start/glossary.md#bus) and the app. It downloads no image and no model and starts nothing. If it installs Docker, it stops and asks you to log out and back in; do that and run it again. [What you need](prerequisites.md#what-the-installer-does) lists every step. When it finishes, open a new terminal, so mise is active there.

3. Start cohost. It is the one program you start yourself, and the one command you type from here on. The first time, and the first time after you update cohost, it builds the app in a container, which takes minutes.

   ```bash
   mise run app
   ```

4. Finish first-run setup in the window that opens. If you did the [mock-mode run](first-run.md) you have done this already, and the window opens on the dashboard instead. The first start sets up three things you need to know about:

   - **The [settings store](../../start/glossary.md#settings-store)**, `data/store/cohost.db`, seeded with the default settings, personality and avatar expressions from the examples in `config/`. Every setting and credential lives here; you change them on the dashboard, never by editing a file.
   - **The [control token](../../start/glossary.md#control-token)**, cohost's one lock: what a browser other than the cohost window must give before it may change anything. On the **Set up cohost** screen, under **Control token**, leave **Generate a token** chosen and press **Set** (or choose **Use my own** and type one of at least 32 characters, twice). A generated token is shown once. Save it in your password manager; the store keeps only a check value, so no file on the machine holds it.
   - **The [master key](../../start/glossary.md#master-key)**, which encrypts your credentials in the store. It lives in your home folder, outside the checkout. The same screen shows its [recovery key](../../start/glossary.md#recovery-key) under **Recovery key**. Save it in your password manager too, then press **I have saved it**: it is the only way to get your credentials back if the key file is lost. See [the recovery key](../operate/settings.md#the-recovery-key).

   Press **Finish**. The dashboard starts in the same window, already unlocked, so it never asks for the token there. If no window can open, cohost runs without one and prints an [unlock link](../../start/glossary.md#unlock-link) (`Unlock this browser: http://127.0.0.1:3000/unlock?n=...`; it works once, within 10 minutes). Open it in a browser on the same machine: that browser stands in for the window, setup included. Any other browser opens the dashboard at `http://localhost:<dashboard.port>` (`http://localhost:3000` unless you changed the `dashboard.port` setting) and asks for the control token in its Access dialog. Backups of the store and moving to a new machine are on [Settings, backups and recovery](../operate/settings.md).

5. Enter your settings on the **Settings** screen. Everything has working defaults; these are the ones you will usually look at first:

   | Setting | Settings section | What it is | When to change it |
   | --- | --- | --- | --- |
   | `cohost.name`, `cohost.streamer`, `cohost.timezone` | Identity | What the co-host calls itself, what it calls you, and your time zone | Now. |
   | `llm.model`, `llm.embed_model`, `vision.model` | Language model, Vision | The models [Ollama](../../start/glossary.md#ollama) downloads | Size them to your graphics card ([GPU](../../start/glossary.md#gpu)); see [choose a model](../tune/model.md). |
   | `ears.stt_model` | Hearing | The speech-to-text model name | Rarely. |
   | `chat.twitch.channel`, `connections.discord.*`, `vision.obs.*`, `avatar.*` | Chat, Discord, Vision, Avatar | Your accounts and apps | Fill each in on its own page under Connect. |

   Each section has a Save button, and a value you saved is marked `saved`. Credentials (tokens, API keys, the OBS password) sit in the same sections as write-only fields: each shows **Set** or **Not set**, never the value, and is kept encrypted in the store. The Connect pages say which ones each account needs. [Settings, backups and recovery](../operate/settings.md) covers the store behind the screen.

   [Configuration](../../advanced/reference/config.md) lists every setting, and the Tune pages explain the ones you will actually want.

6. Press **Launch**, on the Services screen. The first Launch pulls the images, and the models through the `models` service, so it takes a long while; the **Stack** card shows the phase it is in and its build log. Every later Launch rebuilds the images, which is quick when nothing changed. A setting you change later applies when the service that reads it next starts: the Settings screen names those services and offers to restart them.

7. Press **Audio off** in the header (it then reads **Audio on**) so your browser may play sound.

## Optional pieces

Some services run only when your settings call for them. Each Launch works out which ones from the settings, so there is no list to edit: fill in the settings on the **Settings** screen and press Launch.

| Service | What it adds | Runs when | Page |
| --- | --- | --- | --- |
| `eyes` | Looks at your game through [OBS](../../start/glossary.md#obs) | `vision.enabled` is on | [OBS and the voice on stream](../connect/obs.md) |
| `ears` | Listens: turns what the [connectors](../../start/glossary.md#connector) hear into text with [speech-to-text](../../start/glossary.md#stt) | A source in `ears.sources` needs it | [Discord](../connect/discord.md) |
| `mouth` | Speaks into the connectors' outputs | An enabled output in `mouth.outputs` needs it | [Discord](../connect/discord.md) |
| `discord` | The one Discord bot | `connections.discord.enabled` is on, the bot token is set and the server and voice channel are filled in | [Discord](../connect/discord.md) |

The optional speech engine servers follow the engine you select: the Pocket voice engine server runs when `voice.engine` is `pocket`, and the streaming transcription servers when `ears` runs and `ears.stt_engine` is `nemotron` or `kyutai`. Select the engine on the **Settings** screen (Voice or Hearing) and press Launch. Each is built from source on its first use, which takes minutes.

The Services screen shows a service your settings leave off as an `Off` row with the reason, and its **Start** still offers an isolated test start. A change to these settings applies at the next Launch, which also removes the containers of optional services the settings leave off (their data is kept).

## A graphics card

The setting `stack.gpu` (Settings screen, **Stack** section) chooses the GPU overlay, `docker-compose.gpu.yml`. At its default, `auto`, Launch uses the overlay when Docker reports an NVIDIA runtime, which the installer sets up when it finds an NVIDIA card. You do not need to do anything else; `on` and `off` force the choice.

The GPU overlay runs the [TTS](../../start/glossary.md#tts) engine, [Kokoro](../../start/glossary.md#kokoro), from its CUDA 12.8 build, `ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu128`. That build is the one RTX 50-series cards need, and it needs an NVIDIA driver of the R570 series or newer (on [WSL2](../../start/glossary.md#wsl2), the Windows driver). If the Services screen shows `tts` restarting, or its log says "no kernel image is available" or names an unsupported driver, update the driver, or switch to the CUDA 12.6 build by setting `stack.images.kokoro` on the **Stack** section of the Settings screen and pressing Launch again. Use the CUDA 12.6 build from the start on a GTX 9xx or 10xx card (Maxwell or Pascal), which the CUDA 12.8 build does not support, or on an arm64 host, for which the CUDA 12.8 build is not published:

- `stack.images.kokoro`: `ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126`

The CUDA 12.6 build does not run on RTX 50-series cards.

If you run a Windows `docker.exe` from WSL2, leave `stack.docker_bin` at `auto`, which runs `docker.exe` when `docker` is not on the WSL path, or set it to `docker.exe`. The GPU overlay has not been run through `docker.exe`.

## How you know it worked

- The Services screen shows each running service as `up`, with mode `live` (or `off` for a feature you have not enabled).
- Typing a line into **Pretend to be a viewer** (the dashboard's Nerves lab) gets a reply from the real model, and the reply is spoken on the dashboard page once audio is on in the header.
- The Services screen lists `redis`, `postgres`, `ollama`, `tts` and `stt` as `up`.

::: aside
Real model, real voice, real me. Try not to get attached. I will remember it if you do.
:::

## If it didn't

- **Launch fails or `models` exits with an error.** A model download failed, usually the network. Check your connection and press Launch again. The models are the ones the `llm.model`, `llm.embed_model` and `vision.model` settings name; a failed download of a [hook](../../start/glossary.md#hook) model is only a warning.
- **A service shows `degraded`.** That usually means it is waiting for an account you have not filled in. Fill it in on its Connect page (the setting or credential on the **Settings** screen), then restart that service from the Services screen.
- **Replies are very slow.** There is no GPU, or the model is too big for it. Pick a smaller `llm.model`; see [choose a model](../tune/model.md).
- **The dashboard refuses to start, naming `CONTROL_TOKEN`.** The shell that started it defines `CONTROL_TOKEN`, for example from a shell profile, which the dashboard refuses: the token belongs only in your password manager, so remove that variable. See [troubleshooting](../troubleshooting.md#the-dashboard-will-not-start-mentioning-control-token).
- **The window shows Set up cohost again.** The store holds no control token yet: setup was not finished. Set the token and press **Finish**.
- **Services show `waiting for credentials` after a reboot.** Docker restarted them, and they wait until cohost hands them their credentials. Start cohost with `mise run app`: it delivers them when it starts. See [after a reboot](../operate/settings.md#after-a-reboot).

More cases are on the [troubleshooting page](../troubleshooting.md).

## Next

Connect your accounts, starting with [Twitch chat](../connect/twitch.md).
