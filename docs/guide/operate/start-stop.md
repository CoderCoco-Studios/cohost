---
title: Starting and stopping
description: Start the whole co-host with Launch, stop it cleanly, restart one part, switch optional services on, and bring the stack up to a newer version of the app.
track: simple
verified: a86e930
---

# Starting and stopping

You start, stop and restart the co-host from the app's **Services** screen with a click. This page covers that, plus how to switch the optional parts (Discord, ears, mouth, eyes) on so they stay on.

## What you need

- A finished install: [Install for real](../install/real-install.md), or [Try it with no accounts](../install/first-run.md) for [mock mode](../../start/glossary.md#mock-mode).
- cohost running on your PC: its AppImage, or `mise run app` in a development checkout. The app is not part of the stack it controls, so it is the one thing you start by hand.

## Start everything

1. Start cohost: run its AppImage from the folder you keep it in, typing the file's real name (in a development checkout, run `mise run app` instead).

   ```bash
   ~/Applications/cohost-<version>-x86_64.AppImage --appimage-extract-and-run
   ```

2. Open the **Services** screen in the window that opens, which is already unlocked. With no window, open the unlock link the terminal prints (`Unlock this browser: http://127.0.0.1:3000/unlock?n=...`), or `http://localhost:<dashboard.port>` (3000 by default) in a browser that is already unlocked. A browser that is not unlocked asks for the control token from your password manager in the [Access dialog](dashboard.md#the-access-dialog), or takes a link made in an unlocked one (Access, **Unlock another browser**).
3. Press **Launch** and confirm.

Launch first gets the stack's images. The installed app pulls cohost's published images of its own version that it does not have yet (the phase reads **Pulling images**; a quick no-op when it has them all), and builds a speech engine image that is built on your machine (`tts-pocket`, `stt-nemotron`, `stt-kyutai`) the first time your settings select that engine. In a development checkout, Launch instead builds cohost's images from the checkout and rebuilds any service whose code changed (a quick no-op when nothing did, several minutes when something did). Then it hands each service its settings from the [settings store](settings.md#where-your-settings-live), starts every [container](../../start/glossary.md#container) of the stack, passes each one its credentials, and waits until they are ready. The **Stack** card shows the phase and a timer while it works. A progress window opens over the dashboard, on whichever screen you are on, with a row per image being pulled or built (pulling or pulled, building, cached or built, its current step and the steps done; a finished image reads `complete`) and a **Build log** you can open: a terminal that shows the build as it runs, in colour, with the steps running now and their progress bars at the bottom. Its **Copy** and **Download .log** buttons take the whole log as text, and **Text view** shows it as plain text, which a screen reader can read. If a build fails, the window names the image and shows its last error lines. The window cannot be closed while Launch runs, and it comes back if you reload the page or open the dashboard in another tab. It has its own **Mute** button (the `m` key works too), and a tool call waiting for your answer shows inside it, so you can still mute the co-host or answer during a long build. When Launch finishes or fails it shows the outcome and gets a **Close** button; afterwards **Last launch: details** on the Stack card opens it again, until the next Launch, Rebuild or Restart all. The same output goes to the dashboard's log, `logs/dashboard.log` in the data folder (`~/.local/share/cohost`). While images are pulled or built, a container left over from the previous run reads as "from the previous run" in the **Infrastructure** rows of the Services table rather than `exited`: Launch recreates it once the images are ready. The very first Launch is the slowest, because the images and the models are downloaded. The `models` job downloads the configured models and stops: after a good Launch its row reads `completed`.

**Launch** shows while the stack is down; while it is up, **Rebuild** gets the images afresh and brings the stack up again. In the installed app it pulls every published image again and rebuilds the speech engine images built on your machine; in a development checkout it rebuilds the images from the checkout's current code.

### A stack of another version

The stack keeps running when the app closes, so after you [update cohost](../install/real-install.md#updating-cohost) its containers can still be of the earlier version. The **Stack** card then says so, for example "The stack runs cohost version 0.1.0; this app is 0.2.0. Launch brings it to 0.2.0.", with a **Launch** button. Launch pulls the app's version and recreates the containers on it. cohost recreates nothing until you press it.

## Stop everything

Press **Stop stack** on the **Stack** card and confirm. Every container stops, including the database and the [bus](../../start/glossary.md#bus). Nothing is deleted, so Launch brings it all back, memories included.

After a successful Stop, a **Run consolidation pass** button appears. It tidies the co-host's viewer notes and is optional; see [After a stream](after-stream.md).

Stopping the stack leaves cohost running; stop it by closing its window (it asks first when a page is connected through the LAN listener) or with Ctrl+C in its terminal. After a reboot, [Docker](../../start/glossary.md#docker) starts the containers again on its own, but they wait for their credentials until you start cohost again, which hands them over as it starts; see [After a reboot](settings.md#after-a-reboot).

## Restart one part, or all of them

On the **Services** screen each service row has **Start** or **Restart** and **Stop** buttons (**Start** while the service is down, **Restart** and **Stop** otherwise). **Stop** asks you to confirm; **Start** and **Restart** open a dialog. **Restart all** on the **Stack** card restarts every running co-host service. Restarting is the way to apply a change you saved on the **Settings** screen, because services read their settings when they start.

The **Start** and **Restart** dialog holds two options that change how a start behaves:

- **Start mode:** `resume` picks up the backlog of unread [events](../../start/glossary.md#event) where the service left off; `fresh` skips the backlog and starts from now. The default is `fresh` for every co-host service except memory, so a restart never makes the co-host answer chat from five minutes ago. Memory resumes, so it does not miss anything it should store.
- **Isolated:** starts only that service, with its pretend backends (the isolation overrides for that unit) and no accounts. It is for testing one piece. See [One service on its own](../../advanced/testing/isolated.md).

The three brain parts [salience](../../start/glossary.md#salience), [affect](../../start/glossary.md#affect) and [cortex](../../start/glossary.md#cortex) also have **Pause** and **Resume**. Pausing idles one in place without stopping its container.

The [Redis](../../start/glossary.md#redis) and [Postgres](../../start/glossary.md#postgres) rows are read-only unless cohost was started with the `--advanced` flag (after `--appimage-extract-and-run`, or `mise run app --advanced` in a checkout); acting on them still needs the control token in a browser. The dashboard can never stop itself.

## The desktop audio helper

One program runs on your PC beside the app, in no container: the desktop audio helper, which sends this PC's desktop audio to `ears`. The Services table lists it under **Host helpers** as **Desktop audio**, with **Start** and **Stop**. The row says what the next start captures and whether the helper starts with the app, and its **Change** link opens the helper's settings. If a start fails, the row says why and keeps the helper's **Last output**.

## Switch the optional parts on

The core of the co-host starts with Launch. Some parts are optional: each Launch works out from your settings which of them to run, so you switch one on by filling in its settings and pressing **Launch** again.

| Service | Switches on | Runs when |
| --- | --- | --- |
| `discord` | The Discord [connector](../../start/glossary.md#connector), which holds the bot's one voice connection. | `connections.discord.enabled` is on, the bot token is set and the server and voice channel are filled in; see [Discord setup](../connect/discord.md) |
| `ears` | The listener that turns voice into text. | A source of `ears.sources` needs it: `http` always, `dir` when `ears.dir.path` is set, `discord` when the connector runs; see [Discord](../connect/discord.md) |
| `mouth` | The speaker that sends the co-host's voice to its outputs. | An enabled output of `mouth.outputs` needs it: `discord` when the connector runs, `dryrun` and `file` always, `http` when its URL is set |
| `eyes` | The screenshot sense that looks at your game. | `vision.enabled` is on; see [OBS](../connect/obs.md) |

The speech engine servers follow the engine you select: `tts-pocket` runs when `voice.engine` is `pocket`, and `stt-nemotron` or `stt-kyutai` when `ears` runs and `ears.stt_engine` is `nemotron` or `kyutai`. The first build of one takes minutes. The one-shot jobs `consolidate`, `reembed` and `reflect` never start with Launch: they are the **Run consolidation pass**, **Re-embed memory** and **Run reflection pass** buttons of the **Stack** card.

A service your settings leave off shows on the Services screen as an `Off` row with the reason; its **Start** still offers an isolated test start. A settings change that turns one of these on or off applies at the next Launch, and Launch removes the containers of the optional services the settings leave off (their data is kept).

## Change the embedding model

If you change the `llm.embed_model` setting to one that produces a different vector size (from `nomic-embed-text` to `mxbai-embed-large`, say), the memory service refuses to start, because the stored vectors no longer fit. Stop memory (**Stop** on its row), then re-embed every stored row in place: on the **Services** screen, press **Re-embed memory** under **Memory maintenance** in the **Stack** card and confirm. The Long-term memory lab's **Re-embed** section has the same button. It can take up to 30 minutes.

An interrupted run changes nothing, and running it again resumes where it stopped. Start memory again afterwards.

## How you know it worked

- After **Launch**, the header reads `Stack: Up` and the **Services** screen shows each row `up`. See [Service health](health.md).
- After **Stop stack**, the header reads `Stack: Down`.
- After **Restart**, the row is `up` again within a few seconds.

## If it didn't

- **Launch** is disabled or the header says `Stack: Docker unavailable`: the dashboard cannot reach Docker. See [Troubleshooting](../troubleshooting.md).
- The stack buttons are disabled and the card says stack actions are locked: another action is still running. Wait for it.
- A service stays `degraded` with `waiting for credentials`: nothing has handed it its credentials since it started. Stop cohost and start it again; it hands them over as it starts.
- A service stays `down` or `crash-looping`: see [Troubleshooting](../troubleshooting.md).
