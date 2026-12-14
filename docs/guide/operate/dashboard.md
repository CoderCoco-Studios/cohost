---
title: Dashboard tour
description: A screen-by-screen tour of the cohost dashboard, the web page where you watch, steer and test your co-host.
track: simple
verified: a86e930
glossary-skip: [affect]
---

# Dashboard tour

The dashboard is a page that runs on your own PC, in the cohost window or in a browser. It is where you watch what the co-host is thinking, make it say things, start and stop the whole system, tune its settings and look at what it remembers. This page walks through every part of it.

## What you need

- cohost running. If you followed [Try it with no accounts](../install/first-run.md) or [Install for real](../install/real-install.md), you started it from its AppImage (or with `mise run app` in a development checkout).
- To use the dashboard in a browser instead of the window: a browser pointed at `http://localhost:3000` (the port is the `dashboard.port` setting, in the Settings screen's **Dashboard** section).
- Your control token, kept in your password manager, for anything that changes something in a browser, or the unlock link that unlocks a browser without the token. The cohost window needs neither. See [The Access dialog](#the-access-dialog).

## Open it

Start cohost, the one program that starts everything else, from its AppImage, typing the file's real name:

```bash
~/Applications/cohost-<version>-x86_64.AppImage --appimage-extract-and-run
```

In a development checkout, `mise run app` starts the same app. It builds the page before it starts. If the page's build fails, it prints the error and stops without starting cohost, so you never get an old or missing page; fix the error it printed and run it again. (A failed build of the documentation alone does not stop it: it prints a warning and starts anyway.) The first time, and the first time after the app's code changes, it also builds the app in a container, which takes minutes; otherwise it starts at once.

A window opens with the dashboard in it, already unlocked, so you never paste the control token there. The window is the dashboard at `http://127.0.0.1:3000` (the number is the `dashboard.port` setting; the startup log prints the address it actually uses); a link in it that leads somewhere else opens in your own browser instead.

- **No window.** If your PC has no display, or the window cannot open, cohost warns you and runs without one. It then prints an unlock link, and you open the dashboard in a browser:

  ```text
  Unlock this browser: http://127.0.0.1:3000/unlock?n=...
  ```

  Opening that link unlocks the browser, so you never paste the control token. Everything below works the same in a browser as in the window.
- **A second launch.** Starting cohost while it is already running does not start a second one: it brings the first one's window to the front, if it has one, and exits.
- **Closing the window** stops cohost. If a page is connected through the LAN listener, such as an OBS [browser source](../../start/glossary.md#browser-source) on a second PC, it asks first whether to stop and cut those pages; choose no and the window stays open. Stopping cohost never stops the containers: the next start picks them up again.
- **Flags.** `--host <address>` and `--advanced` are the only flags it takes, and you give them to the same command, after `--appimage-extract-and-run` (or `mise run app --advanced` in a checkout). Any other argument makes it print how to use it and stop, starting nothing.

The dashboard listens only on your own PC by default. To reach it from another machine, start cohost with `--host <address>`, such as `--host 0.0.0.0` (see [Environment and ports](../../advanced/reference/env.md#ports)): the control token and the unlock cookie then cross the network in cleartext, so do it only on a network you trust; never put a port forward or a proxy in front of its port on your PC, because that makes every machine that reaches it look local. An `ssh -L` tunnel you open from your own machine is fine. It is separate from the other pieces of cohost, which run in [containers](../../start/glossary.md#container); the dashboard sits outside them and starts them for you.

The address after the `#` picks the screen: `#body` (with `#body/<part>` or `#body/brain/<lobe>` for a lab), `#services`, `#viewers`, `#settings` and `#settings/<section>`. The browser's back and forward buttons move between screens, and you can bookmark any of them.

## The header

The strip across the top is the same on every screen. On a narrow window the navigation drops to its own row.

| Item | What it tells you |
| --- | --- |
| Name and `cohost` | The co-host's name (`cohost.name`) beside the product name. |
| Navigation | **Body**, **Services**, **Viewers** and **Settings**; the one you are on is marked as current (**Body** in every lab too). **Services** shows a count, such as `2`, when services are down, crash-looping or stale. |
| **Docs** | Last in the navigation, with an arrow-out icon. It opens, in a new tab, the documentation your dashboard serves at `/cohost/`: the same pages you are reading now, built from the copy of cohost on your PC, so they match the version you run and work offline. It is not shown on the [sink](../../start/glossary.md#sink) page. |
| Co-host status | What the co-host is doing: `Idle`, `Thinking`, `Speaking` or `Muted`, with a shape as well as a colour. It reads `Waiting for the co-host` until the first status arrives. |
| Stack status | `Stack: Up`, `Starting`, `Stopping`, `Degraded`, `Down` or `Docker unavailable`. |
| **Audio on** / **Audio off** | Whether this browser tab plays the co-host's voice. Browsers insist you press it once; the OBS sink page turns it on by itself. |
| **Mute co-host** / **Unmute co-host** | Silences the co-host, or lets it speak again. There is one Mute button, here, on every screen. After it works the header says `Muted`. |
| **Locked** / **Unlocked** | Whether this page can act with your control token: **Unlocked** when it holds the token or this browser was unlocked by the unlock link. It opens the [Access panel](#the-access-dialog). |
| **Theme** | **Auto** follows your system's light or dark setting; **Light** and **Dark** override it. Your choice other than Auto is remembered in this browser. |

### The recovery-key banner

When the [master key](../../start/glossary.md#master-key) that protects your credentials is new and its [recovery key](../../start/glossary.md#recovery-key) has not been confirmed as saved, a banner above every screen says that a recovery key was created and has not been saved. In the cohost window it has **Show the recovery key**, which opens the Settings screen's **Store** page with the key shown; in any other browser it says that the key is shown in the cohost app's window. Save the key in your password manager and press **I have saved it**. See [The recovery key](settings.md#the-recovery-key).

### When the connection drops

If the connection to the dashboard drops, a banner says that live updates stopped and when the next attempt is; the page reconnects by itself every two seconds, and the lists and feeds are dimmed until it does.

## The Access dialog

Anything that changes something needs your control token, or a browser unlocked by the unlock link.

### The unlock link

The cohost window is unlocked when it opens. An [unlock link](../../start/glossary.md#unlock-link) unlocks one more browser, such as a phone or a second PC, without the token being pasted there. In the window, or in any unlocked browser, open the Access panel and press **Unlock another browser**: the panel shows the link with a **Copy** button and counts down the time it has left. Open the link in the other browser. It works once and only for 10 minutes, and it leaves that browser unlocked: every action that needs the control token works there without the token, saving secrets and answering tool confirmations included. When it has expired the panel says so and **Make another link** makes a fresh one.

When cohost runs without a window, it prints one line to its terminal when it starts: `Unlock this browser: http://127.0.0.1:3000/unlock?n=...`. Open that link in a browser on the same machine; that browser then does what the window does, with no token. The line is printed once, as plain text, whether the output goes to a terminal or is piped or redirected, and only in the terminal, never in the log file `logs/dashboard.log` of the data folder. When it has expired, stop cohost and start it again for a fresh one.

A browser a link unlocked stays unlocked for 90 days, through restarts, until you press **Lock** in its Access panel, a new control token is set (which locks every unlocked browser) or you clear the browser's cookies for the dashboard. Opening the link again in the browser it already unlocked (clicking it a second time, or a restored tab) just opens the dashboard. In any other browser, a link that is used, expired or from an earlier start opens a page that says so, how to get a new one and links to the dashboard.

### Pasting the token

When you press a button that needs the token and the browser is not unlocked, a dialog opens naming what is waiting ("Restart voice", say), and the action runs once the token is accepted. Cancelling does nothing and the control reports `not done: locked`. You can also press **Locked** or **Unlocked** in the header to see the token's state at any time. There is one token: a browser that is unlocked is unlocked everywhere, the Viewers screen included.

| Token | Where it comes from | What it unlocks |
| --- | --- | --- |
| Control token (`CONTROL_TOKEN`) | You set it on the setup screen at first run, where a generated one was shown once for your password manager; **Set a new control token** in the Access panel replaces it. Or open an unlock link, which unlocks this browser without the token. | Muting, saying lines, saving settings, saving secrets, test inputs, controlling services, and reading and editing viewer notes on the Viewers screen. |

The dialog has a masked field with **Show**, **Hide** and **Paste** buttons. The token is checked with the dashboard before it is kept; a wrong one is refused and the dialog says what to check (the whole value, with no spaces or quotes, and that a token set after the one you copied replaces it). **Stay unlocked** chooses **This tab** (the default; forgotten when the tab closes) or **This browser** (kept until you lock it). The Access panel shows the token's state: **Unlocked** with where it is kept, **Unlocked (this browser)** when the unlock link unlocked this browser and no token is held, or **Locked**. **Change token** replaces the token this page holds and **Lock** forgets it; a browser unlocked by the link stays unlocked until you press **Lock**, its cookies are cleared or the token changes. The dialog also explains that the app's `--advanced` and `--host` flags (given to `mise run app` in a development checkout) are read once when the dashboard starts, so a change takes effect after you restart the dashboard, while a new control token takes effect at once. The token itself is never in a file or a shell profile: the dashboard does not start when the environment of the shell that started it defines `CONTROL_TOKEN`. [The control token and the unlock link](settings.md#the-control-token-and-the-unlock-link) covers the rest.

### Setting a new control token

**Set a new control token**, in the Access panel, replaces the token: for one that may have leaked, or one you lost. The dialog offers **Generate a token** (the default) or **Use my own**, typed twice and at least 32 characters. In the cohost window it asks for nothing else, so a lost token is replaced there; in any other browser it also asks for the **Current control token**, because a browser session alone cannot replace it. Before it sends, it says what replacing does and asks you to confirm with **Replace the token**: every browser is locked and needs the new token or a new unlock link (the window stays unlocked), and `ears` and the desktop audio helper must be restarted before a program with the new listener key is accepted. A generated token is shown once, with **Copy**; save it in your password manager and press **I have saved it**.

## The Body page

The home page, and where you spend a stream. It draws the co-host as a holographic robot bust. Every part of the bust opens a **lab** for that part, where you try it out through its real code path and watch what it did.

### The overview

- **The figure.** The bust, on its own dark field in both themes. The organs are **Eyes**, **Ears**, **Mouth**, **Spine** (the [bus](../../start/glossary.md#bus) every part talks over), **Nerves** (chat and the Discord [connector](../../start/glossary.md#connector)) and the **Brain**, which has six lobes: **Thinking**, **Attention**, **Mood**, **Persona**, **Short-term memory** and **Long-term memory**. Each part is labelled and has a status dot. Click a part, or tab to it and press Enter, to open its lab; a lobe opens its own lab directly. Every [event](../../start/glossary.md#event) on the bus travels through the body as a coloured dot (a **packet**) from the part that sent it to the part it reaches, which flashes when it arrives. Hover a packet to see its whole route. Under the figure, **Slow-mo** plays packets at a quarter of their speed and **Freeze** holds them where they are; neither stops the feed. If your system asks for reduced motion, routes are drawn still instead.
- **The status strip.** One tile per organ, then one per lobe, each with the part's status and one number: events in the last 5 minutes for Eyes, Ears, Nerves, Thinking and Attention, lines spoken for Mouth, events per second for the Spine, lobes that are ok for the Brain, the current mood for Mood, how long ago the personality was last reloaded for Persona, how many events the co-host keeps in view for Short-term memory, and how many viewers it remembers for Long-term memory (`locked` until you unlock the page). A tile opens the same lab as the figure.
- **Activity** shows every event passing on the bus: chat lines, things heard, replies, voice. Filter it by **All**, **Conversation**, **Vision** or **System**. It keeps the last 300 rows and shows times in your local time. It follows the newest row until you scroll up; **Jump to latest** brings you back. Click a row to send its packet through the body again; a co-host line or voice row has a **Follow** button that opens the Spine lab on that line.
- **Tool confirmations** appear as a bar under the header on every screen when the co-host asks to run a tool that changes something. The bar names the tool, shows its arguments as plain text (each value cut at 200 characters), says who asked ("your voice" or "the dashboard") and counts down the seconds left. **Allow** runs the call; **Deny** stops it. Both buttons are off while the answer is sent. On a connection that is not the loopback full surface the arguments are hidden, the bar says so, and Allow is off, because you cannot see what it would run. If the answer fails, the bar stays and says why; a call with no answer when the countdown ends does not run. Answering needs the control token, as the secret write does, so the Access dialog asks for it first when you have not given it.

### The labs

A lab opens beside the figure, which zooms to the part; the **Activity** feed under it shows only that part's events, including details the overview leaves out (the ears' running guesses, mood changes, memory recalls). **Back** goes up one level, as `Esc` does. Each lab ends with a **Wiring** list: every call the lab uses, marked **Exists today** or **Needs backend**. A control whose call needs a backend is shown switched off.

- **Mouth**: **Pick a voice** (a voice from the voice server's list, or **Custom mix** for a blend such as `af_bella(2)+af_sky`, and a **Speed** from 0.25 to 4; both start at your saved settings and apply only to the lines you send from this lab, changing no setting. When the voice server cannot list its voices, as with the `openai` and `pocket` engines, the list holds only the configured voice. Under `pocket` the speed is switched off, because that engine ignores it. If the voice settings cannot be read, both are switched off and your lines use the saved settings. **Pitch** is planned), **Give it a line** (type a line and press **Say on stream** or Enter, or **Preview in this tab** to hear it here first: a preview plays in this tab only, even with this tab's audio off, never on Discord, the OBS sink page or any other output, and the avatar, mood, memory and the co-host's own conversation ignore it; if the browser still blocks it, What happened says so and the Audio switch stays as it was; the feed marks its rows Preview; **Send to specific outputs** lists the outputs (`discord`, `dryrun`, `file`, `http`), each with whether it is on, switched off or not running; tick the ones that should get the line, or none for every enabled output; **Audio in this tab** turns this tab's audio on or off, the same switch as the header's Audio button, and says when the browser blocked playback; while the co-host is muted, a line you send here is still spoken), **What happened** (each line you sent from here, newest first, the last 10: a sentence saying whether it was spoken and where, then its steps: sent, taken by the brain, made into audio, and played, failed or finished on each output (this tab when this tab played it, or another dashboard page or the OBS sink page), each timed after the brain took the line; it says when the connection is lost, and that a line ended without a report after 5 minutes with no news of it; the list is lost when you reload the page), **Outputs** (each running output with a live on and off switch, and the Discord gain) and **Avatar** (a simple face that follows the co-host's emotion, with the avatar driver and whether it is connected).
- **Ears**: **Where to listen** shows the listening sources and sends a test clip, an audio file or, where your browser allows it, **Record from microphone**, with an optional source tag. **What the ears heard** shows the running guess and each finished line.
- **Eyes**: **Show it a frame** sends a PNG, JPEG or WebP image; **What the eyes saw** shows each description and whether the screen changed, with the vision prompt and model settings.
- **Spine**: the feed shows everything, each row with a plain sentence saying what it is. **Send a raw event to one part** publishes one event a service declares as a test input; a service's **Test** panel on the Services screen links here with that service and event chosen. **Follow one line** lists every event of one co-host line. **On the bus** shows whether the bus is reachable and which services are on it. **Latency** shows how long each stage of an answer took, from the end of someone's speech (or the captured frame) to the first audio, as a table per path (**Speech path** and **Vision path**) with the samples, the median (p50) and the 95th percentile (p95) of each stage in milliseconds; **Events** is how many of the newest bus events it reads (5000 unless you change it) and **Refresh** reads the report again.
- **Nerves**: **Connections to the outside** shows chat and the Discord connector. **Pretend to be a viewer** feeds a fake chat message (a viewer name, a platform, **Moderator** and **Subscriber**) or a clip as if spoken in the Discord channel. **Store in memory** is off by default. Everything you send is treated as real and may be answered aloud. Under **Advanced: skip perception and publish straight to the bus**, **Bus only** lands the message straight in the brain as chat, speech or vision.
- **Brain**: what the lobes are, and one tile per lobe.
- **Thinking**: the language-model settings, a test input, and **What the brain did**: its status, each line with why it spoke, and how long each stage took.
- **Attention**: a test input, and what attention did with it: the `attention.focus` that named the event your input put on the bus, such as "Focused (mentioned, score 0.90) on chat from injected_viewer: hey", or **none followed** when [salience](../../start/glossary.md#salience) did not focus on it within 10 seconds. Then the **Barge-in** settings.
- **Mood**: the mood right now, what moved it, and the mood settings.
- **Persona**: the personality editor, the same as Settings › Personality, and **Reflection**, with **Run reflection pass** ([After a stream](after-stream.md)).
- **Short-term memory**: the working-memory settings, and **Wipe context**, which makes the co-host forget the conversation it is holding in mind after you confirm. Viewer notes are kept.
- **Long-term memory**: search what it knows about a viewer (it opens the Viewers screen), a recall test, **Run consolidation pass** after the stack is stopped, and **Re-embed**, with **Re-embed memory**, for after you change the embedder.

## The Services screen

The control room. The top card, **Stack**, shows the state of the whole system in words and holds the whole-system buttons:

| Button | What it does |
| --- | --- |
| **Launch** | Shown while the stack is down. Gets the images (the installed app pulls the ones it does not have; a development checkout builds anything that changed), starts every container and waits until they are ready. |
| **Restart all** | Restarts every running co-host service. |
| **Rebuild** | Gets the images afresh (the installed app pulls every image again and rebuilds the speech engine images built on your PC; a development checkout rebuilds them from the current code), then brings the stack up. |
| **Stop stack** | Stops every container. Nothing is deleted. |
| **Run consolidation pass** | Appears after a successful stop. Tidies the viewer notes; optional. See [After a stream](after-stream.md). |

Each asks you to confirm. When the running stack is of another cohost version than the app, after an [update](../install/real-install.md#updating-cohost), the card says so and offers **Launch**, which brings it to the app's version; nothing is recreated until you press it. While one runs, the buttons are disabled and the card shows the phase and elapsed time and, afterwards, how it ended; **Last launch: details** opens the progress of the last Launch again, with its **Build log**, which you can copy or download.

Under the buttons, **Memory maintenance** holds **Re-embed memory** and **Run reflection pass**, shown while [Docker](../../start/glossary.md#docker) answers. Both wait until the `memory` service is stopped (the card says **Stop the memory service first**) and each asks you to confirm. [After a stream](after-stream.md) covers them.

Below it, a table lists every service with its state, a one-sentence **Why**, when it was **Last seen** and its actions; services that are down, crash-looping or stale come first. Above the table, **How to read these states** opens [Service health](health.md) in a new tab, at the table of states. When you open Service health from the dashboard's own **Docs** link, it also shows a small live table of your services. Each row that is a cohost service has a **Test** button and **Start**, **Restart** and **Stop** buttons and, for the brain parts that can be paused, **Pause** and **Resume**. **Start** and **Restart** open a dialog with a **start mode** (service default, resume keeping the backlog of events, or fresh skipping it) and an **Isolated** switch, which starts only that service with pretend backends. **Test** opens a side panel for feeding just that service one input, starting it isolated, and watching the events it reacts to. A text, image or audio input has its form in the panel; for an event a service takes straight from the bus, the panel has a link that opens the Spine lab's **Send a raw event to one part** with that service and event chosen. Under the services the table has two more groups. **Infrastructure** lists the containers that send no [heartbeat](../../start/glossary.md#heartbeat), such as [Redis](../../start/glossary.md#redis), [Postgres](../../start/glossary.md#postgres) and the model and speech servers, with Docker's state for each. **Host helpers** lists the programs the app runs on your PC beside itself: **Desktop audio**, which sends this PC's desktop audio to `ears`, with **Start** and **Stop**, what the next start captures, whether it starts with the app, and a **Change** link to its settings. [Starting and stopping](start-stop.md) goes into detail.

## The Viewers screen

Everything the co-host remembers about people, one viewer at a time: pick someone from the list (or search by name) to see their core and recent notes with how strong each memory is, a **Always a regular** switch, and the buttons to **Delete** a note, **Undo** a deletion and **Clear all notes**. **Mark regular** at the top marks a name as a regular before they have chatted. It needs the same token as every other control, reading included, so a browser that is unlocked opens it without asking, and a locked one asks for the token or the unlock link. See [Memory and viewer notes](../tune/memory.md).

## The Settings screen

A form for the [settings store](settings.md#where-your-settings-live), where cohost keeps every setting and credential. The list on the left groups the sections under **Identity**, **Brain**, **Senses**, **Voice and body** and **System**; the number beside a section counts your unsaved edits. **Personality** is the first entry under Identity: an editor for the co-host's [personality](../tune/personality.md), saved with **Save** or Ctrl+S, which the co-host picks up at once without a restart.

For the other sections, change values, press **Check** to validate them without saving, and **Save** to store them; **Discard** drops your edits. Beside each key the screen says where its value comes from: `saved` for a value you stored, `default` for one you never changed, `secret` for a credential. Saving refuses if the settings changed since you loaded the section, from another browser, say (press **Reload**). A stored key this build does not know is listed in an **Unrecognised keys** note, with **Remove**. Settings apply when the services that read them restart, and after a save a banner names those services with a **Restart** button. A few keys, such as an address a credential is sent to, show a warning that they decide where a credential or private data goes, or who may reach the dashboard; the warning is only a hint, and saving them needs the control token like every other save. Every key is explained on the [configuration reference](../../advanced/reference/config.md).

**Store**, the last entry under System, holds the store's own tools: **Check**, **Backups**, **Export**, **Import**, **Recovery key**, **Master key**, **Credentials** and **Ears listener key**. [Settings, backups and recovery](settings.md) walks through each.

The **Avatar** page also has the **Emotion map** card, which edits the names each avatar driver shows for the co-host's emotions, with its own **Save** and **Discard**; see [Editing the emotion map](../connect/avatar.md#editing-the-emotion-map).

Beside the engine and provider keys (`voice.engine`, `ears.stt_engine`, `ears.stt_fallback_engine`, `vision.provider` and `llm.provider`) the screen shows an egress note for any destination that leaves your LAN, such as "spoken text goes to speech.example.com" or "the conversation goes to chat.example.com". It appears before you restart the service, so you can see where audio, text or frames will go. The Services screen marks the same destinations on each service's row.

**Tools** (the `tools` section) has two parts. **MCP servers** lists each server you configured with its URL (without any user name, password or query string), its state and detail from the latest tool catalog, a note `tool requests go to <host>` for an external one, and how many of its tools were left out by the limits. **Add server** takes a name, a URL, an optional header name, an optional token and the External switch; the server and its token are saved in that order, and a token that fails to save is reported as `server added without a token`. A name that is already used, a name the configuration does not accept and a URL with a user name are refused before anything is saved. Each server's token shows **Set** or **Not set** and is never shown again; **Remove** clears the token and then removes the server. The **Tools** list groups the tools under their server or **Built in**. Each has **Allowed**, which lets the co-host use it at all; **May act**, which lets it change things (a tool with no mark is not offered until you allow it to act); **Usable for viewer chat**, which lets viewers' chat use it (it excludes May act); and, for a tool that acts, **Ask me before it runs**, on by default. The page says when the tools service is not running: the saved servers and tools stay editable, and descriptions and states wait for the service to come back. Changed marks apply when the tools service restarts; the page says so beside each.

Credentials are set here too. A key such as an API key shows **Set** or **Not set** and a masked field, and never shows the saved value: type the value and press **Save secret** to store it, encrypted, in the settings store, or **Clear** (after confirming) to remove it. The two Amazon Bedrock keys are saved together, so one is never set without the other. Writing a credential needs the control token, like every other save, and applies at the next start of the services that use it.

## The sink page

The dashboard has a second face for streaming: the same address with `?sink=1` on the end (`http://localhost:3000/?sink=1`) shows only the name, whether audio is on and a one-line status, with no navigation. Audio starts on without a click. That is the page [OBS](../../start/glossary.md#obs) plays on stream. It is covered on [OBS and the voice on stream](../connect/obs.md).

On another PC, load it from the LAN port with the AI PC's **IP address**, `http://192.168.1.20:3001/?sink=1`. To load it by the computer's name (`http://streampc:3001/?sink=1`), add the name to the `dashboard.allowed_hosts` setting and restart the dashboard (it reads the list when it starts); a name that is not listed is refused outright, because a page reached by a name could be a web page you visited acting as the dashboard, and an IP address cannot be. On the same PC, `localhost` is fine.

A streamed reply plays clause by clause in this browser, and the feed shows it as one **Co-host** row that grows as the clauses arrive, with one **Voice** row per clause. A `voice.stop` (a barge-in, for example) cuts the clip that is playing and reports how much was said; a browser that refuses to start a clip turns **Audio on** back to **Audio off** and says so.

## Avatar models

The browser renderer draws a `.vrm` model from the dashboard's model store, a folder in the data folder: `dashboard/avatar-models/` under `~/.local/share/cohost`. Copy a model in there and it is listed the next time the list is read. A file is listed only when its name follows the rule of `renderer.model` (at most 80 characters: letters, digits, spaces, `_`, `.` and `-`, starting with a letter or digit, ending in a lower-case `.vrm`) and its head is a [VRM](../../start/glossary.md#vrm) file the renderer can load; a file that fails the head check is listed with an error and cannot be selected. Links in the folder are never followed.

Choose the model in `renderer.model` (blank draws the built-in placeholder). A save that names a model not in the store, or one listed with an error, is refused, and a save takes effect at once without a restart. The largest file the store accepts is `dashboard.models.max_bytes` (default 100 MiB, between 1 MiB and 1 GiB). The store holds at most 20 models and 2 GiB in all; a model that is applied cannot be deleted until another is selected.

The model is served to anyone who can reach the LAN listener, without a token, so keep that listener off networks you do not trust if the model is under a licence that forbids redistribution. The terms a model carries are its author's; cohost enforces none of them.

On the Settings screen's Avatar page, the **Avatar renderer** group does the same work without the file. Its model list has None and one row per stored model, with each model's size, VRM version, title, authors, licence, usage and expressions as plain text; the applied model is badged and its Delete is disabled until you select another model and save. Upload takes a `.vrm` file up to the limit the group states; a name already stored asks before it is replaced, and a control token is asked for through the Access dialog. Choosing a row, or moving a framing slider, shows in the live preview at once without saving; Save writes the section and Discard drops the choices, and the preview's aspect (16:9, square or tall) is kept in this browser. Zoom, vertical position and turn are sliders with exact boxes, and Reset framing sets them to their defaults as an unsaved edit. The status line above the preview says how many OBS pages are drawing and at what frame rate, and when the stored renderer values differ from the ones the renderer applies, a note asks you to restart the dashboard. The group links to the third-party notices of the build.

The renderer page itself is at `/avatar` (for OBS, see [OBS and the avatar renderer](../connect/obs.md#steps-the-avatar-renderer-in-obs)). It is a separate page of the build, with its own script, and it loads the 3D libraries it draws with only there; the sink page and the dashboard do not carry them. The libraries' licence notices are written beside the build as `assets/third-party-notices-<hash>.txt`, and the build fails if a bundled library has a licence the owner has not allowed.

## Keyboard shortcuts

Press `?` anywhere to see this list.

| Key | What it does |
| --- | --- |
| `/` | Open the Mouth lab and focus its line field |
| `1` to `4` | Open Body, Services, Viewers or Settings |
| `m` | Mute or unmute the co-host |
| `Esc` | Close the open dialog; with none open, go up one level in a lab |
| `?` | Show the list of shortcuts |

Shortcuts do nothing while you are typing in a field, with Ctrl, Alt or Meta held, or while a dialog is open (except `Esc`).

::: aside
The dashboard has a lot of buttons. Only one of them says **Mute co-host**. Learn where it is before you go live.
:::

## How you know it worked

- The header shows the co-host status and a `Stack:` status, and the **Activity** feed scrolls.
- Typing a line into the Mouth lab's **Give it a line** and pressing **Say on stream** makes the co-host speak it (after you turn audio on), and its packets travel from Thinking to the Mouth.

## Config recovery

When the dashboard starts and the [settings store](settings.md#where-your-settings-live) cannot be used, it still starts, but only to fix the store. The page shows **Config recovery** in place of the usual screens: a sentence naming the cause, a **Check again** button, a **Stop the stack** button, and the fixes for that cause.

- **Invalid settings** (a stored setting fails this build's checks, typically after an update): one row per failing key with the reason, **Set** and **Reset to default** on each, and **Reset all failing keys**.
- **Damaged store**: the backups, each with **Restore**, and an import of an export file.
- **Missing key**: a field for your recovery key with **Save key**, in the cohost window or a browser on the same PC, and **Discard the stored credentials**.
- **Newer store**: nothing to press; update cohost.

The cohost window needs no token for any of this. A browser needs the control token: for invalid settings the unlock link works as usual; for the other causes it accepts only the token from your password manager, and when the store is too damaged to check a token the page says that it is repaired in the cohost app's window. Until the store can be used, Launch and every service start are refused; **Stop the stack** still works. Once nothing is wrong, the dashboard starts normally in the same process and the page reloads. [Recovery mode](settings.md#recovery-mode) explains each cause and its fix.

## If it didn't

- The page shows **Config recovery**: the settings store cannot be used; fix it there ([Config recovery](#config-recovery)).
- The page does not load, or a banner says live updates stopped: the dashboard is not running. Start cohost again. If `mise run app` in a development checkout stops with a build error instead of starting, the dashboard is deliberately not started; fix the error and run it again.
- The dashboard does not start and names `CONTROL_TOKEN`: the shell that started it defines it, for example from a shell profile; remove it. See [The control token and the unlock link](settings.md#the-control-token-and-the-unlock-link).
- The window shows **Set up cohost**: no control token is set yet. Finish [first-run setup](../install/real-install.md).
- The Access dialog asks for a token you do not know: it is the one in your password manager. If it is lost, open the Access panel in the cohost window, which needs no token, and choose **Set a new control token**. Or unlock this browser with an unlock link from the window's Access panel (**Unlock another browser**).
- The unlock link says it is not valid: it was used, it is older than 10 minutes, or it came from an earlier start. Make a new one in the cohost window or an unlocked browser (Access, **Unlock another browser**); with no window, start cohost again and open the link it prints.
- The Viewers screen asks for the token: this browser is locked. Enter the control token from your password manager, or open the unlock link.
- No sound: turn audio on in the header first, and see [Troubleshooting](../troubleshooting.md).
