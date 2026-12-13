---
title: Single-PC checklist
description: A tick-off checklist for one Windows PC running WSL2 with Docker Desktop and no second machine, from Launch to the consolidation pass.
track: advanced
verified: a86e930
---

# Single-PC checklist for WSL2 with Docker Desktop

A checklist for one machine and no second PC. The [dashboard](../../guide/operate/dashboard.md) runs inside your [WSL2](../../start/glossary.md#wsl2) distro, [Docker](../../start/glossary.md#docker) Desktop runs the [containers](../../start/glossary.md#container), and a Windows browser and [OBS](../../start/glossary.md#obs) are the clients. Work through it in order; each step says what you should see.

## What you need

- Docker Desktop with the WSL2 backend, and WSL integration switched on for your distro (Settings, Resources, WSL integration). Without the integration, `docker` is not on the distro's path; step 1 covers that.
- mise inside the distro, with the toolchains from `mise install`; `mise run app` builds the workspace itself. See [Developer setup](../dev-setup.md) and [What you need](../../guide/install/prerequisites.md).
- For the real Discord and OBS steps, a Discord bot and OBS on the same PC. Do those after the mock path below is healthy.

## The checklist

1. In the distro, run the installer, which installs the toolchain and builds cohost and its app, then start the app. Its first start creates the settings store and the master key, and its window shows the setup screen: set the control token, save it and the recovery key in your password manager, and press **Finish**.

   ```bash
   ./scripts/install.sh
   mise run app
   ```

   Leave `stack.docker_bin` at `auto`: when `docker` is not on the distro's path, the app runs every [Compose](../../start/glossary.md#docker-compose) command through `docker.exe`. To force it, set `stack.docker_bin` to `docker.exe` on the Settings screen (**Stack** section) before you press Launch.

   You should see the dashboard log the URL it listens on.

2. Use the window the app opens, already unlocked, or in a Windows browser open the unlock link the app printed when it ran without a window (`http://127.0.0.1:3000/unlock?n=...`), or open <http://localhost:3000> (the setting `dashboard.port`) and enter the control token from your password manager when the page asks. WSL forwards `localhost` to the distro.

3. Press **Launch** and wait for the stack to reach `up` on the Services screen.

4. Load <http://localhost:3001/?sink=1> (`dashboard.lan_port`) in a second browser tab, or add it as an OBS [Browser Source](../../start/glossary.md#browser-source) on the same PC, and press **Turn audio on** if the page says audio is off. Send a chat line from **Pretend to be a viewer** in the dashboard's Nerves lab and hear a reply.

5. Inject an image from the dashboard and see `eyes` answer; it runs when `vision.enabled` is on. Then inject an audio clip and see `ears` answer; it runs when a source of `ears.sources` needs it, such as `http`. A service your settings leave off shows as an `Off` row with the reason; turn on its setting and press Launch. Uploads travel over [Redis](../../start/glossary.md#redis), so nothing on the host has to be reachable from a container.

6. Once the steps above are healthy, bring in real Discord and OBS. [Real hardware and accounts](real-backends.md#discord-one-bot) lists the Discord checks and [the OBS checks](real-backends.md#obs) follow it. That is the only place the native voice dependencies and the OBS WebSocket path are confirmed.

7. Press **Stop**, then press **Run consolidation pass** on the Services screen.

8. Check the reach of the tool service. `tools` sits on a network that holds only Redis, so it should not reach the other containers. Start the stack, then from inside `tools` try the address of the [Postgres](../../start/glossary.md#postgres) container (a container on the default network only):

   ```bash
   pg=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$(docker compose -p cohost ps -q postgres)")
   docker compose -p cohost exec -T tools node -e 'const s=require("node:net").connect(5432,process.argv[1]);s.on("connect",()=>{console.log("reachable");process.exit(0)});s.on("error",()=>{console.log("not reachable");process.exit(1)});setTimeout(()=>{console.log("not reachable");process.exit(1)},3000)' "$pg"
   ```

   It should print `not reachable`. Then, with the same command against `host.docker.internal` and each port Compose publishes on `127.0.0.1` (Redis 6379, Postgres 5432, [Ollama](../../start/glossary.md#ollama) 11434, voice 8700, [TTS](../../start/glossary.md#tts) 8880, [STT](../../start/glossary.md#stt) 8000) and the dashboard's two ports, write down which answer. The host gateway is not filtered, so some of those may be reachable; the point is to record which. Repeat the whole step on a native Linux Docker Engine if you have one. This is the manual check DEPLOY-NET-006 holds (tracked in [#330](https://github.com/CoderCoco-Studios/cohost/issues/330)).

## Optional: the speech engine servers

Run these after step 7 with an engine selected in the settings: `voice.engine: pocket` runs the `tts-pocket` server, and `ears.stt_engine: nemotron` or `kyutai` runs `stt-nemotron` or `stt-kyutai` when `ears` runs. Launch starts the server the settings select. Its first build takes minutes.

| Check | You should see |
| --- | --- |
| Press **Launch** while the engine is still downloading its weights (first start, or a cleared cache) and it has not passed its healthcheck within the 180 s readiness wait | Launch reports the engine not ready by name (for example `tts-pocket (running, starting)`). Nothing is stopped or restarted: the Services screen's **Infrastructure** group (or `docker compose -p cohost ps`) still shows the container, and it turns `healthy` when the download ends (DEPLOY-ENG-018). |
| The same window | `voice` (for `pocket`) or `ears` (for `nemotron` or `kyutai`) is `up` and reports `deps.tts` or `deps.stt` `down` until the engine serves; neither is restarted (DEPLOY-ENG-020). |
| Inside the `stt-kyutai` container (`docker compose -p cohost exec stt-kyutai bash`) run `ldd /usr/local/bin/moshi-server`; inside the `stt-nemotron` container run `ldd` on `/opt/nemo-speech/bin/nemo-speech` and on each shared library under `/opt/nemo-speech/lib` | No library is reported `not found`; `libcuda.so.1` resolves because the GPU overlay mounts it (DEPLOY-ENG-034). |
| After the weights have downloaded, send the engine a short spoken clip over the route `ears` uses (select the engine and speak where `ears` is listening) | The container passes its healthcheck and `ears` publishes a transcript of what was said (DEPLOY-ENG-035). |

## How you know it worked

- Step 3: every service on the Services screen shows `up`, and the **Stack** card shows the infrastructure containers running.
- Step 4: the feed shows `brain.say`, `voice.utterance` and `voice.done`, and you hear the reply on the [sink](../../start/glossary.md#sink) page.
- Step 5: `inject.result` answers with `ok: true` for each upload, and the feed shows `vision.summary` and `speech.heard`.
- Step 7: the command exits 0. Viewer notes are tidied; skipping it loses nothing, because `memory` catches up at its next start.
- Step 8: the Postgres address prints `not reachable` from inside `tools`, and you have a written list of what `host.docker.internal` reaches.

## If it didn't

- **`docker: command not found` in the distro.** Turn on Docker Desktop's WSL integration for this distro, or set `stack.docker_bin` to `docker.exe` on the Settings screen and press Launch.
- **Windows `docker.exe` and a [GPU](../../start/glossary.md#gpu).** The GPU comes from the Windows NVIDIA driver; install only the container toolkit in Linux. `stack.gpu` chooses the GPU overlay (`auto` uses it when Docker reports an NVIDIA runtime).
- **The browser cannot reach port 3000.** Check the dashboard's startup log for the URL it actually uses: the port is the setting `dashboard.port`, and the address differs when the dashboard was started with `--host`.
- **Launch hangs.** The first Launch pulls infrastructure images and models, several gigabytes even in [mock mode](../../start/glossary.md#mock-mode). Watch the **Stack** card on the Services screen and its **Build log**.
- **Anything else.** See [Troubleshooting](../../guide/troubleshooting.md).
