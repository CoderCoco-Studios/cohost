---
title: What you need
description: The computer, operating system, what cohost needs installed beside it (Docker, the NVIDIA container toolkit and your system's graphics libraries), and the optional accounts; and what a development checkout adds.
track: simple
---

# What you need

Before you install anything, check that your machine and your accounts line up with this page. It is short, and it will save you an evening.

## The machine

| Need | Details |
| --- | --- |
| A 64-bit Linux system | Ubuntu or Debian on an x86-64 processor is what cohost is tested on. The app is one Linux x86-64 file, so macOS, native Windows and ARM machines are out. |
| Or Windows with [WSL2](../../start/glossary.md#wsl2) | WSL2 is a real Linux that runs inside Windows. Install an Ubuntu distribution in it and do everything below inside that distribution. |
| Disk space | Room for several gigabytes of downloads. The first Launch pulls cohost's [container](../../start/glossary.md#container) images, the infrastructure images and the language, vision and [embedding](../../start/glossary.md#embedding) models, even in the no-accounts try-out. |
| An NVIDIA graphics card (optional) | A [GPU](../../start/glossary.md#gpu) makes the models much faster. Without one cohost runs on the processor, slowly but correctly. |

::: aside
I run best with a graphics card. I run adequately without one. I am very good at pretending the pause is a dramatic beat.
:::

On WSL2 the GPU comes from the normal NVIDIA Windows driver, which exposes it to Linux. You do not install a GPU driver inside Linux; you add only the container toolkit.

## What you install

cohost itself is one file you download: the app, an AppImage from the project's GitHub Releases. It needs no checkout of the code, no toolchain and no FUSE library. [Try it with no accounts](first-run.md) downloads it and starts it.

Beside it, your machine needs these, which you install yourself, once:

| Tool | Why cohost needs it |
| --- | --- |
| [Docker](../../start/glossary.md#docker) with the Compose plugin | Almost every cohost service runs in a container. Docker runs them and [Docker Compose](../../start/glossary.md#docker-compose) starts the whole set. Install Docker Engine with the Compose plugin by [Docker's own instructions](https://docs.docker.com/engine/install/), and add your user to the `docker` group (then log out and back in) so cohost can run Docker without `sudo`. On WSL2 you can use Docker Desktop for Windows with its WSL integration turned on for your distribution, or Docker installed inside the distribution. |
| The NVIDIA driver and container toolkit | Only if you have an NVIDIA GPU: the driver runs the card and the [NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html) lets containers use it. |
| The graphics, display and font libraries of your system | The app's window is drawn through your machine's own graphics driver and desktop, so the AppImage leaves these libraries to the host, and the app does not start without them. A desktop installation already has them. A fresh WSL distribution or a server may not: on Ubuntu, `sudo apt install libegl1 libgles2 libgl1 libgbm1 libdrm2 libx11-6 libx11-xcb1 libxcb1 libwayland-client0 libfontconfig1 libfreetype6 libharfbuzz0b libfribidi0 libexpat1` installs them all, and does nothing for the ones you have. |

## From a development checkout

A development checkout is the source code of cohost, cloned from GitHub, which runs the same app over the checkout's files with `mise run app`. You need one only to change cohost; [Developer setup](../../advanced/dev-setup.md) covers working in it. A checkout needs a few more things of its own, the system prerequisites:

| Tool | Why a checkout needs it |
| --- | --- |
| [mise](https://mise.jdx.dev/) | The tool manager and task runner. It installs the exact versions of Node, pnpm, Rust, Zig and Python that `mise.toml` names, for this project only, with `mise install`, and it runs the app of the checkout, `mise run app`. The installer installs it for you. |
| Docker with the Compose plugin, and the NVIDIA driver and container toolkit for a GPU | As for the app above. The installer installs Docker and the toolkit when they are missing. |
| `git` and `curl` | To get the code and to download mise. |

Node, pnpm, Rust, Zig and Python come from `mise.toml` through `mise install`; `mise run doctor` checks the rest and prints the command that fixes anything missing. Install no Node, pnpm, Rust or C toolchain of your own: the project's versions live in their own directory and never touch, or depend on, any you already have.

cohost's connection to the shared message channel (the [bus](../../start/glossary.md#bus)) is a small compiled program. You never build it as a separate step: the installer builds it, and `mise run app` builds it again when it is missing or out of date.

### What the installer does

`scripts/install.sh` is the one script that sets up a development checkout on an Ubuntu, Debian or WSL2 machine. Run it from the checkout, after `git clone https://github.com/CoderCoco-Studios/cohost.git`. In order, it:

1. Detects WSL2 and whether you have an NVIDIA GPU.
2. Installs Docker if it is missing. If it had to install Docker, it stops and asks you to log out and back in, then run it again.
3. Installs the NVIDIA container toolkit when it finds a GPU.
4. Installs `curl`, `gnupg` and the CA certificates if any is missing, then mise itself, to `~/.local/bin/mise`, checking its signature and checksum.
5. Runs `mise install`, which installs the project's Node, pnpm, Rust, Zig and Python, and adds the mise activate line to your shell's startup file so a new terminal has them.
6. Runs `mise run build`, which builds the packages, the bus connection, the code and the dashboard page, then builds the desktop app in a container of its own, so no package for it lands on your PC, and this documentation for the app to serve.
7. Prints what to do next: open a new terminal and run `mise run app`.

It takes no option. It downloads no image of the stack and no model (only the base image of the container the app is built in), starts nothing and never opens the [settings store](../../start/glossary.md#settings-store): the first `mise run app` sets cohost up in its window, as the app does on its first start. It writes no file of per-machine settings: whether the stack uses the GPU is the setting `stack.gpu`, which at its default, `auto`, follows whether Docker reports an NVIDIA runtime. It is safe to run more than once. In a checkout, Launch builds cohost's images from the checkout instead of pulling the published ones.

## Accounts and apps

None of these is needed to try cohost. You add each one later, on its own page, when you want it.

| Account or app | Used for | Page |
| --- | --- | --- |
| Twitch channel | Reading your chat. Reading needs no login. | [Twitch chat](../connect/twitch.md) |
| Discord server and a bot | Hearing a voice channel and speaking in it | [Discord](../connect/discord.md) |
| [OBS](../../start/glossary.md#obs) 28 or newer | Putting the voice on stream, and optionally letting the co-host see your game | [OBS and the voice on stream](../connect/obs.md) |
| [VTube Studio](../../start/glossary.md#vtube-studio) or a [VRM](../../start/glossary.md#vrm) app | Showing an avatar | [Avatar](../connect/avatar.md) |

## Next

Try cohost with no accounts first. If that works, everything after it is just plugging things in: [Try it with no accounts](first-run.md).
