---
title: Try it with no accounts
description: Download the cohost app, start it in mock mode and watch a talking co-host on the dashboard, with no Twitch, Discord, OBS, GPU or API key.
track: simple
verified: a86e930
---

# Try it with no accounts

By the end of this page you will have the whole co-host running on your machine, answering scripted fake chat on the dashboard page, with no accounts, no graphics card and no API keys. This is [mock mode](../../start/glossary.md#mock-mode): every outside dependency gets a fake stand-in, so you can see the whole loop work before you connect anything real.

::: aside
Mock mode means my answers are canned echoes and my voice is silence. Think of it as my first day of rehearsal. I am already insufferable.
:::

## What you need

- A machine that meets [What you need](prerequisites.md), with [Docker](../../start/glossary.md#docker) and its [Compose](../../start/glossary.md#docker-compose) plugin installed, and the NVIDIA driver and [container](../../start/glossary.md#container) toolkit if you have an NVIDIA [GPU](../../start/glossary.md#gpu). You need no checkout of the code and no toolchain.
- About half an hour the first time. The first Launch downloads cohost's images, the infrastructure images and the models, which is several gigabytes even in mock mode.
- A browser on the same machine. On [WSL2](../../start/glossary.md#wsl2), a browser on the Windows side works, because WSL forwards `localhost`. The [Single-PC checklist](../../advanced/testing/single-pc.md) walks the whole run on one WSL2 machine.

## Steps

1. Download the app. Open the [latest release of cohost](https://github.com/CoderCoco-Studios/cohost/releases/latest) on GitHub and, under **Assets**, download the file `cohost-<version>-x86_64.AppImage`, where `<version>` is the release's version, such as `0.1.0`. Keep it in a folder of your own; the commands below assume your `Downloads` folder.

2. Make it executable and start it. Type the file's real name in place of `cohost-<version>-x86_64.AppImage` (the Tab key completes it).

   ```bash
   cd ~/Downloads
   chmod +x cohost-<version>-x86_64.AppImage
   ./cohost-<version>-x86_64.AppImage --appimage-extract-and-run
   ```

   `--appimage-extract-and-run` unpacks the app to a temporary folder and runs it from there, so it needs no FUSE library. This is the one program you start yourself; it takes a few seconds, then a window opens.

3. Finish first-run setup in the window. The first start creates cohost's data folder, `~/.local/share/cohost`, with the [settings store](../../start/glossary.md#settings-store) in it, holding the default settings, and the [master key](../../start/glossary.md#master-key) that protects your credentials, in `~/.config/cohost`. The window shows **Set up cohost** with two parts:

   - **Control token.** The [control token](../../start/glossary.md#control-token) is cohost's one lock: what a browser other than this window needs before it may change anything. Leave **Generate a token** chosen and press **Set**; the token is shown once, with a **Copy** button. Or choose **Use my own** and type one of at least 32 characters, twice.
   - **Recovery key.** The [recovery key](../../start/glossary.md#recovery-key) is the only way to read your stored credentials again if the key file is lost. Copy it, then press **I have saved it**.

   Save both in your password manager now, then press **Finish**. The dashboard starts in the same window, already unlocked, so you never type the control token there. The try-out needs neither again, but the real install does.

   If no window opens (your PC has no display, or the window cannot open), cohost warns you, keeps running without one, and prints a line `Unlock this browser: http://127.0.0.1:3000/unlock?n=...`. Open that [unlock link](../../start/glossary.md#unlock-link) in a browser on the same machine: it works once, within 10 minutes, and that browser then stands in for the window, setup included. If the link has expired, stop cohost with Ctrl+C and start it again for a fresh one.

4. Press **Launch**. This pulls cohost's published images and starts everything else; the **Stack** card reads **Pulling images** while it downloads them. Be patient: the first time it downloads the images and, through the `models` service, the language models.

5. Switch the outside dependencies to their stand-ins with an isolated start, which edits no file. On the Services screen, press **Start** (or **Restart**) on `chat`, `memory`, `cortex` and `voice`, switch on **Isolated** in each dialog and confirm (starting `cortex` isolated also starts `salience` and `affect`). In order, they now run on: scripted fake chat, one message every eight seconds; memory kept in the program and lost when it stops, with simple offline [embeddings](../../start/glossary.md#embedding); canned echo replies from the [LLM](../../start/glossary.md#llm); and a voice that returns silent audio. The avatar is off by default.

6. When the Services screen settles, press **Audio off** in the header (it then reads **Audio on**) so your browser is allowed to play sound.

## From a development checkout

To work on cohost's code, run the same app from a development checkout instead of the AppImage. A checkout needs [mise](https://mise.jdx.dev/) and the system prerequisites: Docker with Compose, the NVIDIA driver and container toolkit if you have an NVIDIA GPU, `git` and `curl`. The installer sets these up (see [what the installer does](prerequisites.md#what-the-installer-does)). Node, pnpm, Rust, Zig and Python come from `mise.toml` through `mise install`, and `mise run doctor` checks the rest. Install no Node, pnpm, Rust or C toolchain of your own.

```bash
git clone https://github.com/CoderCoco-Studios/cohost.git
cd cohost
./scripts/install.sh
```

The installer takes no option and starts nothing. If it installs Docker for you, it asks you to log out and back in and run it again. When it finishes, open a new terminal, so mise is active there, and start cohost from the checkout:

```bash
mise run app
```

It builds the dashboard page and the documentation first, and the first time (and the first time after the app's code changes) it also builds the app in a container, which takes minutes. Run no separate build: it builds what is missing before it starts anything. Then follow the steps above from first-run setup. In a checkout, Launch builds cohost's images from the checkout's code instead of pulling them, and the data folder is the same `~/.local/share/cohost`.

## How you know it worked

- The Services screen shows every service as `up`, with the mode `mock` on the ones you started isolated. The infrastructure ([Redis](../../start/glossary.md#redis), [Postgres](../../start/glossary.md#postgres), [Ollama](../../start/glossary.md#ollama), [text-to-speech](../../start/glossary.md#tts) and [speech-to-text](../../start/glossary.md#stt)) shows in the **Stack** card rather than the table.
- The live feed starts filling with fake viewers' messages every few seconds, then with the co-host's replies after them.
- The preview face on the dashboard moves its mouth in time with each reply. The audio is silent, so the face is all you get.
- A line you type in **Pretend to be a viewer** (the dashboard's Nerves lab) takes the same road and gets an echoed reply.

Optional pieces (`eyes`, `ears`, `mouth` and the Discord [connector](../../start/glossary.md#connector)) run only when your settings call for them, so with the default settings the Services screen shows them as `Off` rows with the reason. You do not need them to see a healthy stack.

## If it didn't

- **The file does not start, or says it is not executable or cannot mount.** Run `chmod +x` on it (step 2), and start it with `--appimage-extract-and-run`, which needs no FUSE library.
- **Launch says Docker is not found, or permission is denied.** Docker is not installed, or your user is not in the `docker` group yet. Install it as [What you need](prerequisites.md#what-you-install) says, then log out and back in and press Launch again.
- **Launch fails while it reads Pulling images.** The download of an image failed, usually the network. Check your connection and press Launch again; the images it already has are kept.
- **In a checkout, the installer stopped after installing Docker.** That is expected: it needs you to log out and back in so your user is in the `docker` group. Run it again.
- **In a checkout, `mise run app` says a tool is missing or `mise` is not found.** Open a new terminal so the mise activate line the installer added takes effect, or run `mise install` in the checkout. `mise run doctor` lists any system prerequisite that is missing and how to fix it.
- **The dashboard says `docker` is not found on WSL2.** Docker Desktop's WSL integration is probably off for your distribution. Either turn it on in Docker Desktop (Settings, Resources, WSL integration) or set `stack.docker_bin` to `docker.exe` (Settings screen, **Stack** section) so cohost runs every Docker command through the Windows program, and press Launch again. At its default, `auto`, it runs `docker.exe` when `docker` is not on the WSL path. The [Single-PC checklist](../../advanced/testing/single-pc.md) walks a whole run on one WSL2 machine.
- **A service stays `degraded` or `down`.** Open the Services screen, read its note, and see [service health](../operate/health.md).
- **The first Launch seems stuck.** It is probably downloading models. That can take a long time on a slow connection.

More cases are on the [troubleshooting page](../troubleshooting.md).

## Next

When this works, move on to [Install for real](real-install.md).
