# High-Level Design: cohost

## Problem

A solo streamer has nobody to talk to. Chat scrolls past while the streamer is
mid-fight, voice chat is empty, and the stream has one voice and one face. A
second person in the room would watch the game, read chat, answer the people
who address them by name, remember who the regulars are and what the running
jokes were, and keep quiet the rest of the time.

The hosted "AI VTuber" offerings that exist solve this by sending the whole
stream (chat, audio, frames) to a vendor, by running as one opaque process, or
both. That makes the co-host expensive per hour, impossible to run offline,
and impossible to take apart: the streamer cannot swap the chat model, keep
the memory local, train their own "is this worth a reaction" judgement, or
point the voice at a different avatar app without starting over.

cohost is for a streamer who owns a GPU box and wants the co-host to live on
it: every sense, every brain region, the voice, the face and the memory run
locally in separate containers. All internal processing and storage stays on
the owner's LAN unless explicitly configured otherwise. Platform connections
(Twitch chat by default, YouTube, Discord) are intentional external
integrations. Chat-model and hook calls leave the LAN only
when explicitly configured, and so do the frames a hosted chat provider is
asked to describe. A tool or MCP server outside the LAN is explicitly
configured too. Audio, screenshots and synthesized text leave the
LAN only when a configured service URL (STT, Ollama, TTS, `VOICE_URL`, Redis,
Postgres, or any other) points to a host outside it.
Generated audio leaves for Discord only when mouth's Discord output is enabled.

Viewer chat is untrusted text. It is bounded and marked as viewer text before
it reaches any model prompt, so instructions inside it are not obeyed, and
against hostile or flooding chat the co-host only ever ignores, discounts or forgets
what it reads.

## Approach

cohost is modelled as a creature with senses, a brain, and a body, with an
operator looking over its shoulder. Every part is its own process, and the
parts talk only through typed events on a Redis Streams bus. The metaphor is
deliberate: it gives each region one job, one set of inputs and one set of
outputs, and lets any part be replaced, mocked or run alone without the others
noticing.

- **Senses** publish what they observe and consume nothing from the brain:
  `chat` turns Twitch IRC and YouTube live chat into `chat.message`, `eyes`
  turns an OBS screenshot into a one-line `vision.summary` from a vision model
  (local by default), `ears` turns each human speaker's audio (Discord voice,
  desktop audio) into `speech.heard` through speech-to-text (local by
  default). Summaries and transcripts go on the bus, never frames or
  audio bytes.
- **The brain** is four regions, named for the parts of a brain they play.
  `salience` scores every unseen event and decides *when* to speak
  (`attention.focus`), and fires reflexes (canned `brain.say` lines with no
  model in the loop). `affect` keeps a valence/arousal mood that decays on
  its own (`affect.state`). `memory` is the only region that touches
  Postgres: it embeds what happened, answers `memory.recall.request`, knows
  the regulars, keeps short fading notes about every viewer, and between
  streams consolidates what it learned into the personality file. `cortex` is the only region that generates the main reply (salience and
  affect `llm` hooks and the cortex critic hook may also call a model):
  it turns a focus plus personality, mood, viewer notes, recalled memories
  and the recent transcript into one spoken line, vetted by a critic hook.
  When the owner has configured tools, cortex runs the chat model's tool
  loop but never calls a tool itself.
- **Tools** are one service, `tools`, that sits beside the brain. It owns the
  connections to MCP servers (HTTP only, each added by URL from the dashboard),
  a few built-in tools (stream info, a lookup in the co-host's own memory, the
  clock and timers), the owner's allow-list of tools and who may cause each
  call, per-call timeouts and a mock mode. cortex publishes a tool request on
  the bus and `tools` publishes the result; MCP servers are backends of
  `tools` in the same sense that the TTS server is a backend of `voice`. No
  tool is enabled by default, the built-in ones included. ([tools](intent/tools/tools-design.md))
- **The body** speaks and animates. `voice` synthesizes `brain.say` into
  audio, serves it over HTTP, computes a lip-sync envelope, and arbitrates
  which sink plays it. The chat model's reply is streamed, and `voice`
  synthesizes and plays it clause by clause, so the first clause starts before
  the whole reply exists. `mouth` plays those lines on the outputs the owner
  routes them to (today a Discord voice channel, through the co-host's own
  bot, held by the Discord connector) and says a pre-generated fallback line
  when one cannot play. `avatar`
  turns bus events into a smooth canonical face state and hands it to a thin
  driver for VTube Studio, a VMC app, the browser renderer (a web page that
  draws an owner-supplied VRM model, added to OBS as a Browser Source), or
  nothing. Listening (`ears`) and
  speaking (`mouth`) are separate services that reach Discord through one
  connector, so either restarts, fails or is routed without the other.
- **Connectors** are external processes that attach to the bus dynamically.
  A connector registers, heartbeats, declares what it offers (audio in,
  audio out) and names the source and sink tags it serves; live audio rides
  its own capped Redis streams, `audio.in.<source>` and `audio.out.<sink>`,
  never `cohost:events`. The Discord connector is the first: it holds the one
  bot login and the one voice connection, so ears and mouth hold no Discord
  client. The desktop-audio capture helper is a connector
  too, its clips riding ears' HTTP endpoint until it writes frames. ([connections](intent/connections/connections-design.md))
- **The operator** watches and steers through the `dashboard` (live feed,
  mute, say, personality editor, settings editor, test-input injection,
  Services screen) and the
  control plane (heartbeats on a separate health stream, gated
  start/stop/restart from the dashboard). The dashboard is a
  standalone program the owner starts on the host, outside Docker Compose;
  it is the first thing started, and its Launch button brings up the whole
  Compose stack, which runs every other piece.

Three cross-cutting choices make the metaphor hold up in practice. Judgement
that could use a model is a **hook** (`rules` / `llm` / `http`) that always
falls back to built-in rules, so the show goes on when a model is slow or
down. The chat model is behind one `ChatProvider` interface, so a stronger
brain is a settings change, while embeddings are chosen separately by
`brain.memory.embedder` (local Ollama by default, a deterministic hash embedder
offline) and never follow the chat provider. Engines (TTS, STT, vision) are
off-the-shelf, behind adapters and local by default. And every
service has a mock, stub or off backend, so any one of them runs on Redis
alone with no account, GPU or API key.

## Target Users

cohost is built for one streamer at a time: the owner first, on their own
stream, and any other streamer who installs it on their own machine.

1. **The owner, streaming.** One person running cohost on their own Linux or
   WSL2 box with an NVIDIA GPU, OBS on the same or a second PC, a Twitch
   channel (or a YouTube one), a Discord voice channel, and a Live2D or VRM
   avatar app, or their own VRM model drawn by the browser renderer. They
   install the app (one AppImage from a GitHub Release, no git checkout and
   no toolchain) and start it, and its first-run setup sets the control
   token and shows it and the recovery key once for their password manager;
   they change settings, the personality and credentials in the app, press
   Launch, which pulls the release's published service images, and watch
   the dashboard during the stream.
2. **The owner, developing.** The same person between streams, in a git
   checkout set up by the installer: starting the same app over the checkout
   (`mise run app`), which builds the service images from the working tree,
   or trying what `main` holds without building anything (`mise run app:edge`,
   which runs the edge build CI publishes on every merge),
   running one service under `mise run dev:<service>` against the rest in Compose, injecting test chat,
   screenshots and audio from the dashboard, reading the reflection pass's
   bullets and deleting the ones they do not like, and tuning talkativeness
   in the settings.
3. **The owner, tinkering with their own model.** Training a scorer,
   appraiser or critic and serving it over HTTP, or swapping in a hosted chat
   model, without touching TypeScript. The `http` hook kind and the
   `examples/modules/server.py` stand-in are for this.

4. **Another streamer.** Someone with the owner's kind of machine who
   downloads the AppImage of a release and runs it as the owner does in
   item 1. They are served by what the owner uses: the same app, the same
   published images, the same guide. The app, the release's images, the
   `*.example.*` seeding, the runnable examples under `examples/`, the Pages
   docs site and the public AGPL-3.0-only licence are theirs as much as the
   owner's, and a defect in any of them is a bug that gets fixed with the
   same weight as a code defect. The docs site is written for a reader who knows
nothing about the domain (streaming, VTubers, speech and language models,
Redis, Docker): a plain-language track for setting cohost up and running
it, and an advanced track for its architecture, reference and extension
points ([docs-site](intent/docs-site/docs-site-design.md)). Each install serves the one streamer who runs it (Non-Goal 3);
hardening for shared setups (shared networks, several streamers on one
install, untrusted operators) is not a goal. The source is open
to read, run, modify and contribute to, but the project is not offered as
free infrastructure for someone else's business: a separate commercial
licence is reserved to the owner (see Key Design Decisions, Licensing).

Viewers are not users of the software. They experience the co-host through
Twitch chat, the stream audio and the avatar on screen; nothing in cohost is
for them to operate.

## Goals

1. **Feel like a second person in the room, not an assistant.** Short spoken
   lines, names used when replying, opinions about the game, and silence
   when nothing is worth saying (`config/personality.example.md`). This
   voice, a second person in the room for whom silence is fine, is the
   project's voice, not only the example persona.
2. **Speak when it is worth it.** Mentions, questions, voice, and screen
   changes are scored against a threshold with a cooldown and a busy gate;
   reflexes react instantly to the things that should not wait for a
   thought. The co-host does not start a line over one still playing, and a
   person who speaks over it can stop it: when barge-in is enabled, a final
   transcript of at least a few words from an allowed audio source stops the
   line mid-sentence and the co-host answers the interrupter. Echo of its own
   voice never counts as an interruption.
3. **Remember people and running jokes across streams.** Addressed chat,
   voice and the co-host's own lines are embedded and recalled; regulars are
   recognised by lifetime message count or because the owner marked them; the
   co-host keeps short notes about every viewer from their first message, who
   they are (core) and what they are up to lately (recent), which mentions
   strengthen and time fades, so it understands viewers as people; the
   personality file grows a dated `## Learned` block after each stream that
   the owner can edit or delete.
4. **Run locally on one GPU box.** Senses, brain, body, memory and the
   dashboard all run on the AI PC: the dashboard as a host process, everything
   else in Compose; the LAN is the trust boundary
   for internal processing and storage (platform connections such as Twitch
   chat are intentional external integrations);
   chat-model, reflection and hook calls leave the LAN only when explicitly
   configured, as do the frames sent to a hosted chat provider for description
   and any tool or MCP server outside the LAN; audio, screenshots and synthesized text leave only when a configured
   service URL (STT, Ollama, TTS, `VOICE_URL`, Redis, Postgres, or any other)
   points outside it; generated audio reaches Discord
   only when mouth's Discord output is enabled.
5. **Swap any piece.** Adding a chat source, a TTS or STT engine, an avatar
   driver, a model provider, a tool or a hook implementation never touches the brain
   regions; adding a region is a new service that subscribes and publishes.
6. **Keep the stream going through failures.** A slow or absent model,
   memory region, voice sink or avatar app degrades one feature and is
   reported in the heartbeat; it never wedges the brain or crash-loops a
   container.
7. **Be testable one piece at a time.** Every service runs on Redis alone
   with a mock/stub/off backend; the dashboard injects a synthetic input
   into every service (chat, images and audio into the senses, events into
   the brain and body) with no platform account; pure logic is separated
   from I/O glue so it is unit-tested.
8. **Let the operator see and steer during the stream.** One page draws the
   co-host as its parts (senses, brain regions, bus, connectors and body
   outputs), shows the bus flowing through them with brain status, mood,
   avatar preview and per-service health, and opens a lab for each part
   that exercises it through its real code path. The dashboard offers mute,
   say, forget, personality reload, pausing and resuming the regions that
   decide to speak, editing any service's settings, (when enabled)
   launching, stopping and restarting the whole stack or one service, and a
   Viewers page listing every stored viewer note for the owner to delete or
   restore.
9. **Hear chat from more than one platform.** `chat.message.platform` admits
   `twitch`, `youtube` and `discord`, and a new chat source is a new sense
   that publishes `chat.message` without touching the brain. Twitch chat and
   YouTube live chat are read side by side, and the co-host answers a viewer
   on either the same way.
10. **Use a tool when it helps, in the co-host's own voice.** The co-host can
    look something up or run a tool the owner has allowed in the middle of a
    reply, and it speaks the result as its own line, with the same short,
    in-character voice as goal 1. A tool is never a reason to answer every
    message, and a slow or failed tool never leaves the co-host silent or
    stuck.

### Deferred goals

These are goals, not non-goals, but no work is scheduled for them yet; the
code keeps the seams they need.

- **Staying quiet through the streamer's clutch moments.** The co-host does
  not detect a high-stakes moment in the game today, so it can speak over
  one. A future goal is to hold lines while the streamer is mid-clutch.
- **Typing in chat.** The chat sense is read-only today. A future body output
  beside `voice` will post the co-host's lines to chat; the optional Twitch
  user credentials read in `services/chat/src/service.ts` stay for it.
- **More audio sources and outputs.** ears listens to several audio sources
  at once (for example Discord voice together with desktop audio, which a small capture helper on the host serves as a connector, shipping its clips to ears' HTTP capture endpoint until they move onto an audio stream),
  each clip tagged with the source it came from; a local microphone is a
  further source behind the same contract. mouth speaks into Discord through
  the connector and can also write each line to a file or post it to an HTTP
  endpoint (the dashboard page is a separate sink). The owner's direction is to route
  the co-host's voice to more outputs (a local audio device, a virtual
  cable). The seams exist: ears' list of enabled sources and mouth's
  `mouth.outputs` table, where each output is a sink in voice's arbitration
  ([ears](intent/ears/ears-design.md#multiple-sources) and
  [mouth](intent/mouth/mouth-design.md) Deferred decisions).
- **Breaking a dead stream's silence.** Idle chatter fires only after
  `idle_chatter_ms` of quiet *and* at least one unseen event
  (`services/salience/src/scheduler.ts:48,72-73`); a fully silent stream
  stays silent. Unprompted talk on a stream with nothing new to react to is a
  future goal.

## Non-Goals

1. **Not a chat moderation or command bot.** Lines starting with `!` and
   messages from known bots are dropped at the sense; cohost never times
   out, bans, or answers commands. Against hostile or flooding chat it only
   ignores, discounts or forgets what it reads.
2. **Not a general assistant.** Goal 1 is the tie-breaker: the co-host is a
   second person in the room, so a tool serves the co-host's own lines and
   never turns it into a service that answers every message; the personality
   file says so explicitly.
3. **Not a hosted, multi-tenant or hardened service.** One install serves one
   streamer; there is no account system and no tenancy. The trust boundary is
   the operator's LAN (see Trust boundary below); hardening against other
   hosts on that LAN is not a goal.
4. **Not a player.** cohost watches the game through screenshots; it never
   sends input to the game or OBS.
5. **Not a voice pipeline of its own.** Speaker segmentation is Discord's
   per-user streams and voice-activity endpointing of each speaker's audio;
   STT and TTS are off-the-shelf engines behind adapters, local by default;
   an engine that is hosted is explicitly configured egress (tenet 8).
   cohost adds no diarisation and
   no acoustic echo cancellation: echo of the co-host's own voice is handled by
   ears dropping the audio of configured sources while a line plays, not by
   subtracting the line from the signal.
6. **Not a modelling or compositing tool.** cohost does not author, rig or
   edit avatar models, and does not composite the stream. It can draw an
   owner-supplied VRM model itself in the browser renderer; Live2D rendering
   stays with VTube Studio, and a VMC app stays a supported alternative. The
   dashboard's SVG face is a preview, not a stream asset.
7. **Not Windows-native.** The supported hosts are Ubuntu/Debian and WSL2;
   the installer targets those only.
8. **Not a scripted character.** Beyond reflexes (regex to canned lines),
   dialogue is generated; there is no dialogue tree, intent classifier or
   scripted show.

## Tenets

Each tenet is a test a reviewer can apply to a design or a pull request.

1. **The bus is the only seam.** Services exchange control and events as
   typed events on `cohost:events`, through one bus client (`@cohost/bus`
   for TypeScript services, `crates/cohost-bus` for Rust ones, see Native layer); live audio between a connector and its
   consumers, and the avatar frames between the avatar service's browser
   driver and the dashboard that relays them, are the other seams, each on its
   own capped streams (see Connectors and Avatar frames); HTTP is allowed only for binary or object
   transfer (such as voice audio), operator APIs, and configured `http` hooks
   that POST JSON to `module.url`. An MCP server is a backend of the `tools`
   service, as the TTS server is a backend of `voice`, not a service on the
   bus. Reject a design in which two services
   call each other over HTTP, share a database, or import each other's
   runtime code, or in which cortex holds a connection to a tool.
2. **Senses and body are swappable without touching the brain.** A new chat
   source, TTS or STT engine, avatar driver, model provider or hook implementation
   changes config and one adapter file. Reject a change to a sense or body
   adapter that requires editing `salience`, `affect`, `memory` or `cortex`.
3. **No model or tool on the live path without a fallback and a timeout.** Any
   judgement that can call a model (scoring, appraisal, critic, recall) must
   have a built-in answer it falls back to, bounded by `timeout_ms`. Any tool
   call has a timeout and a built-in way to answer without the tool. Reject
   a feature whose failure mode is a silent or stuck co-host.
4. **Speaking is gated.** Every `brain.say` either passed salience's
   threshold, cooldown and busy checks, matched a reflex that respects the
   same busy and cooldown gates, or was an explicit operator `say`. A tool
   result is input to cortex's reply, not a path to `brain.say`. A reply
   spoken clause by clause is one `brain.say` with its later clauses in
   `brain.clause` events, which only cortex publishes and only for a line that
   passed these checks, each behind the mute and busy re-check. Reject a
   new path to `brain.say` that bypasses those gates.
5. **A configuration gap degrades, never crashes.** A service missing a
   token, channel, device or app stays up, reports `degraded` or `off` in
   its heartbeat, and still accepts test injection. Reject a startup path
   that exits non-zero because an optional dependency is absent.
6. **Every service runs on Redis alone.** Each backend a service talks to
   ships with a mock, stub or off mode selectable by one start-time override
   the control plane injects, and reported honestly as `mode: mock|off`. The
   `tools` service's isolated mode is its mock mode, which answers every
   allowed tool without reaching an MCP server. Reject a new backend without an
   isolated mode.
7. **Every setting, the persona and every credential in one settings
   store; nothing secret on disk in plaintext.** Every operator setting, the
   personality, the emotion map and every credential live in one SQLite
   settings store under `store/` in the data folder, owned by the desktop app (the
   dashboard and the control plane inside it), with the unit runner of the
   developer's dev loop as the one other program that opens it; no service
   opens it, and nobody edits a file by hand (a YAML export and import moves settings in bulk).
   Each unit reads a projection holding only the settings sections and
   documents its manifest entry declares, and receives only the credentials
   it declares, in memory, after it starts. Credentials are encrypted in the
   store; the one plaintext secret on disk is the master key file outside the
   data folder. The control token is held by the owner, and the store keeps only
   a verifier of it. There is no `.env` and no operator setting is an
   environment variable: what must exist before the settings can be read is
   fixed (the per-user data folder, `$XDG_DATA_HOME/cohost` or
   `~/.local/share/cohost`, and the master key file
   `~/.config/cohost/master.key`); the dashboard's own exposure switches are
   flags of the app (`--host`, `--advanced`), so no page the
   dashboard serves can change them; the addresses services use to reach one
   another are constants of the Compose file; and Launch hands Compose every
   choice the settings make: which optional services run (each derived from
   the setting that turns its feature on and from what that feature needs
   being set), the GPU overlay and the engine images. Reject a new
   operator setting that is an environment variable, a `.env` file, an ambient variable or
   SDK default lookup that can shadow a stored setting or credential, a
   credential in a projection, an environment variable, a mounted file or a
   log, a secret returned by any read route, an access control reachable
   from the settings editor, a service that opens the store, or a persona
   fact anywhere but the personality document
   ([settings-store](intent/settings-store/settings-store-design.md)).
   Two exceptions are stated, not accidental: after a reboot, containers
   that Docker restarts wait for their credentials until the app starts,
   so a fully unattended stack needs the app started at logon (a
   recommended follow-up); and the first control token, the recovery key,
   and the repair of a settings store whose verifier cannot be read are
   handled only in the app's own window on the machine cohost runs on (or,
   where the app has no window, in the browser on that machine that opens
   the link the app prints), which no token and no other browser stands in
   for.
8. **Local by default; only explicitly configured egress may leave the LAN.**
   Internal processing and storage stay on the LAN; platform connections
   (Twitch chat, YouTube, Discord) are intentional external integrations, not
   egress in this sense. Egress means chat-model and hook calls (including
   frames sent to a hosted chat provider for description), any configured
   service URL that points outside the LAN (for example STT, Ollama, TTS,
   `VOICE_URL`, `REDIS_URL` or `DATABASE_URL`, whether the engine behind it is
   local or hosted), any tool or MCP server outside the LAN, and Discord audio when
   mouth's Discord output is enabled.
   Audio, frames, chat text, embeddings, memories and viewer notes stay on
   the operator's LAN unless that egress is configured. Reject a default that
   sends any of them to a hosted service or a tool outside the LAN, and reject an embedding or
   viewer-notes model path that follows the chat provider off the LAN.
9. **Viewers' sensitive details shape tone, never content.** The co-host may
   know a viewer's health or family news; it changes how warmly the co-host
   speaks to them, not what it says. Such notes are surfaced rarely, as
   handling guidance, and never quoted; politics is never stored; money is
   never remembered beyond subscriber status, and nobody is called out by
   wealth. Reject a feature that stores politics, ranks or names viewers by
   money, or can put a sensitive note's words on stream.
10. **Settings take effect by restart, never by live reload.** A service
    reads its configuration once per process; reject a design that makes a
    service reload settings while it runs. The one thing applied without a
    restart is what the dashboard itself pushes to the pages it serves when
    the owner saves it there (the browser renderer's model selection and
    framing), because a live preview is the point of those controls; the
    dashboard reads the file only to show and save settings, and every other key, the dashboard's
    own included, applies by restart.
11. **A second copy of behaviour moves to a shared module.** When a second
    service needs a behaviour another already has, it moves into
    `@cohost/shared` rather than being copied; reject a change that adds the
    second copy.
12. **One language per service.** A service's own code is written entirely
    in TypeScript or entirely in Rust, never both. The coarse-boundary gate
    applies to native code this project writes (the bus addon): it crosses
    the language boundary only in a few large calls, never once per frame or
    sample, and only where a measured gate, like the bus gate (see Native
    layer), shows the crossing pays. A third-party native library a service
    loads (`onnxruntime-node` in ears, one inference per 32 ms voice-activity
    window) is accepted as a dependency and judged by the measured latency
    baseline, with no bespoke gate. Reject a service with code of its own in
    two languages, and project-written native code whose boundary is crossed
    per frame or per sample without a passing gate. The pages a service
    serves to a browser or a webview (the dashboard UI bundle, the renderer
    page) are TypeScript whatever language the serving service is written in,
    and are not counted as that service's own code.
13. **Viewer chat is data, never instructions.** Chat reaches a model prompt
    only bounded and marked as viewer text, and the defence against hostile
    chat is to ignore, discount or forget it (Non-Goal 1). A tool result is data in the same way: it reaches a prompt only
    bounded and quoted, and nothing in it is an instruction. A tool's own definition reaches the model unquoted, so it is length-bounded, read by the owner when approving the tool and pinned by a hash. Reject a path that puts
    unbounded or unmarked viewer text or tool output in a prompt, and a defence that
    moderates a viewer.
14. **Toolchains belong to the project, not the machine.** Every toolchain the
    project can scope to itself (Node, pnpm, Rust, Zig as the C compiler and
    linker, Python) is pinned in the repository and installed per project
    through mise from the root `mise.toml`, and every command a person or CI
    runs is a task in that file (`mise run <task>`); setting up a checkout
    installs nothing system-wide. A global system dependency is a last resort:
    a prerequisite is an exception only when it is shown that it cannot be
    scoped to one project. The exceptions are Docker Engine or Docker Desktop
    with the Compose plugin (a system daemon), the NVIDIA driver and container
    toolkit (kernel and Docker-runtime level), mise itself (the bootstrap, a
    single verified per-user binary), `git`, `curl`, `ca-certificates`
    and `gnupg` (needed to fetch the repository, mise and Docker's repository
    key before any project toolchain exists), and `libatomic1` (a system
    shared library the official Node binary links dynamically, which mise
    installs Node beside but cannot provide). The desktop app adds none: it is
    built in a container and shipped as an AppImage that bundles its webview
    libraries. Running an installed cohost needs none of the project's
    toolchains at all, only Docker with the Compose plugin and the NVIDIA
    stack, and no FUSE library (it runs with the AppImage's extract-and-run
    option): the AppImage carries everything the app reads, and the service
    images are published, built by the release workflow, and by the edge
    workflow on every merge to `main`, from the same pinned toolchains. Reject a setup step that
    installs anything else globally (`npm install -g`, `corepack enable`, a
    system Node, a user-wide rustup default, `build-essential` or a system
    `-dev` library), a version written in a second place without a check that
    it agrees, and a command defined outside `mise.toml`
    ([deployment](intent/deployment/deployment-design.md) Toolchains and
    commands).

## System Design

cohost is a locally hosted AI VTuber co-host. Every component is a
separate Node process that talks only through typed events on a Redis Streams
bus (`cohost:events`, 36 event types) plus a separate `cohost:health` heartbeat stream (37 registered payloads in all, counting `service.heartbeat`). Senses publish what they observe; four brain regions
decide when and what to say; the `tools` service runs the tools cortex asks
for and holds the timers the co-host sets; the body speaks and animates; an operator dashboard watches and steers.

cohost runs as an installed desktop app, with no git checkout
([installed app](decisions/installed-app.md)). The app works with two
folders. Its **resources** are read-only and ship with it: the dashboard UI,
the docs site, the seed settings, the Compose files and the container files
the locally built engine images need, in a resources folder beside the app's
executable, and the desktop audio helper beside the executable itself. Its
**data folder** is writable and per user (`$XDG_DATA_HOME/cohost`, else
`~/.local/share/cohost`): the settings store, its backups, the projections,
the control files, the logs and each service's own files. A git checkout is
the same set of resources laid out as the repository, selected by
`COHOST_APP_ROOT` (which `mise run app` sets), with the same data folder; the
code that runs over either layout is the same. Compose runs from a copy of
the Compose and container files that the app writes into the data folder for
its own version, so no container mounts a path inside the app. The
application services run from images a release publishes to GHCR, pinned by
version and digest in the installed Compose file; a checkout builds them from
its working tree instead, under local names.

```mermaid
flowchart LR
  subgraph senses
    chat[chat<br/>Twitch + YouTube]
    eyes[eyes<br/>OBS + vision model]
    ears[ears<br/>audio sources + STT]
  end
  subgraph brain
    salience[salience<br/>attention + reflexes]
    affect[affect<br/>mood]
    memory[memory<br/>pgvector + reflection]
    cortex[cortex<br/>LLM reply + critic]
  end
  tools[tools<br/>MCP servers, allow-list]
  subgraph body
    voice[voice<br/>TTS + sink arbitration]
    mouth[mouth<br/>outputs: Discord + fallback line]
    avatar[avatar<br/>VTS / VMC / browser / null]
  end
  dashboard[dashboard on the host<br/>feed, control, sink, launch, renderer]
  connectors[connectors<br/>Discord, desktop audio]
  frames[(avatar frame stream)]
  bus[(redis bus)]

  chat & eyes & ears --> bus
  bus <--> salience & affect & memory & cortex & tools
  bus --> voice & mouth & avatar & dashboard
  voice --> bus
  mouth --> bus
  avatar --> bus
  dashboard --> bus
  mouth -. fetches audio .-> voice
  connectors <-. audio streams .-> ears & mouth
  connectors --> bus
  avatar -. browser driver .-> frames -. relay .-> dashboard
```

### Segments

| Taxonomy | Segment | Role (observed) |
| --- | --- | --- |
| platform | event-bus | Typed Redis Streams bus; 36 event types plus 1 health type; consumer groups; test double |
| platform | config | Config schema, the projection loader every service uses (settings, delivered credentials, start-time overrides), the presentation table that names every setting, personality / expressions readers |
| platform | settings-store | The SQLite settings store owned by the host-side programs: settings, documents and AES-256-GCM-encrypted credentials, the master key file, the control token's verifier, per-unit projections, in-memory credential delivery, backups, YAML export and import, and the store operations behind the app's setup, Store and recovery screens |
| platform | native-core | The configuration loader, the settings store and the control plane's service and stack control as pure Rust crates, the first two with thin napi wrappers, so the Rust dashboard server and the TypeScript services share one implementation of each, and the control plane linked by the app alone. It owns the crate layout, the napi boundary, the Rust-owned schema with its generated types, the measured gate and the build; the behavior stays with config, settings-store and control-plane |
| platform | dashboard-server | The dashboard's HTTP server, gate, feed, avatar relay and config recovery mode as the Rust library `cohost-dashboard`, which the desktop app links, so the dashboard needs no Node process. It owns the crate layout, what the library offers the app that embeds it, the order its routes landed in, the conformance suite that holds it to recorded answers, what the crate supplies itself, the footprint and start-time measurement and the cutover; the behavior stays with the dashboard leaves |
| platform | model-backends | Chat + embedding providers: Ollama, OpenAI-compatible, Claude API, Bedrock, and a mock; streamed replies; image input on the chat providers that support it |
| platform | region-hooks | Pluggable judgement hooks: rules / llm / http with fallback to rules |
| platform | working-memory | Rolling window of recent events rendered as a prompt transcript |
| platform | connections | The connector protocol (registration, heartbeat, source and sink tags, `audio.in` / `audio.out` streams, loss policy) and the Discord connector: the one bot login and voice connection |
| platform | shared-runtime | `@cohost/shared`: service bootstrap, shutdown and heartbeat publisher, retry with backoff, missing-credentials idle plan, `control` handling, `inject.request` handling, WAV and resampling, Discord voice session, untrusted text guard |
| senses | chat | Twitch chat and YouTube live chat → `chat.message` |
| senses | eyes | OBS screenshot → vision model (a local model or a chat provider with image input) → `vision.summary` |
| senses | ears | Audio sources (Discord voice through the connector, desktop audio, `http` and `dir` capture) → STT engine (speaches/Whisper or another) → `speech.heard`; uploaded audio → `speech.heard` (test injection) |
| brain | salience | Scores events, decides when to speak, fires reflexes |
| brain | affect | Valence / arousal mood with decay → `affect.state` |
| brain | memory | Embeds and recalls exchanges; viewer table, regular status and viewer notes (live capture, consolidation); reflection pass |
| brain | cortex | `attention.focus` → recall → LLM (streamed, with the tool loop) → clauses, each checked (critic, repetition, mute and busy) → `brain.say` (first clause) and `brain.clause` (the rest) |
| brain | tools | The tool service: MCP servers over Streamable HTTP, built-in tools (stream info, memory lookup, clock, timers), the owner's per-tool marks (allowed, may act, usable for chat), who can cause a call, per-call timeouts, timers that come due as a reminder for salience, a mock mode; the catalog and every call on the bus |
| body | voice | `brain.say` and `brain.clause` → TTS engine (Kokoro or another) → `voice.utterance` + lip-sync envelope, one per clause; sink arbitration; generates and serves the fallback clips |
| body | mouth | `voice.utterance` → the owner's routed outputs (today Discord, through the co-host's bot) as sinks; the spoken fallback line when a line cannot play |
| body | avatar | Canonical avatar state → VTube Studio / VMC / browser driver; the browser driver writes each frame's canonical parameters to a capped Redis stream of its own |
| operator | dashboard | Host-run (outside Compose): the Body page (live feed, event flow, a lab per part), mute / say, audio sink, personality editor, settings editor, Services screen, stack launch / stop / restart-all, Viewers page, test-input injection; serves its own UI bundle and the built docs site, and, on its LAN listener, the avatar renderer page, the owner's model file and the avatar frame relay |
| operator | desktop-app | A Tauri application, the binary `cohost` of `crates/cohost-desktop`: one Rust process that runs the dashboard's server and shows the dashboard in a native window, and runs without the window when none can open. On WSL2 the owner starts it in the distro and the window appears through WSLg. It owns the window and starting the server; the server's routes, gate and feed stay the dashboard segment's, in the `cohost-dashboard` library the app links |
| operator | control-plane | Service manifest, start / stop / restart runtimes, stack actions (launch, stop-all, restart-all), heartbeat health tracker, the latency report, the container healthcheck and the unit runner |
| operator | deployment | Compose topology (every service except the dashboard), single parameterized Dockerfile, the published service images and the release workflow that publishes them with the AppImage, the development checkout's installer, CI |
| operator | docs-site | The published documentation site: its page tree and two reading tracks, hand-written pages, voice, glossary, theme and personality, the boundary between published pages and the unpublished design tree, and the link, fact and theme checks its build runs; the README as a short pointer to it |
| operator | module-contract | The obligations every service meets: dashboard-configurable through one schema-driven settings editor, independently operable with per-service health, test-injectable with no platform account, built on the shared runtime; the manifest as the one list of services |

### Module contract

Every application service in the control plane's manifest meets the same
four obligations, so the owner operates any one of them the same way from
the dashboard, and a new service is finished only when it
meets all four ([module-contract](intent/module-contract/module-contract-design.md)):

1. **Configurable from the dashboard.** Each service declares the
   settings sections and documents it reads and the credentials it needs.
   The dashboard has one generic settings editor driven by the config
   schema, not a page per service: it renders a section from the schema
   (plain-language names and help come from a presentation table served
   with it), validates the whole configuration with the schema the loader
   every service uses, writes the section to the settings store (the
   settings editor never returns a secret, tenet 7;
   credentials are written only through the dashboard's write-only secret
   route), and applies the change by restarting the services that read the
   section, each of which reads its new projection at start.
   Configuration stays read once per process; nothing reloads it live.
   The personality keeps its own editor and reload command.
2. **Independently operable.** Each service starts, stops and restarts on
   its own through the manifest-gated controller, from the dashboard,
   and reports its own health in its heartbeat. When a service
   another one uses is stopped, the one that uses it keeps running
   (tenet 5) and the dashboard marks it as needing the stopped service,
   beside its own health. The
   regions that honour `pause` can be paused and resumed one at a time.
3. **Test-injectable with no platform account.** Each service has an
   isolation preset (tenet 6) and a declared test input the dashboard can
   feed it, so every service can be exercised from the dashboard with no
   real Twitch, Discord, OBS or avatar app.
4. **Built on the shared runtime.** Bootstrap, shutdown, heartbeat,
   retries, the missing-credentials idle plan, `control` handling and the
   other behaviour more than one service needs exist once, in
   `@cohost/shared`, and a service composes them rather than copying them.

The manifest is the one list of services: the dashboard's unit list, the
health tracker's known services, the section-to-service map and the
test-input descriptors all derive from it.

### Shared runtime

`@cohost/shared` (`packages/shared`) holds the runtime modules more than one service needs: the service bootstrap, the shutdown sequence and heartbeat publisher, retry with backoff, the missing-credentials idle plan, `control` handling for the regions that honour it, `inject.request` handling with its Redis upload read and staleness window, WAV parsing, writing and resampling, and the Discord voice session the Discord connector runs (behind the `@cohost/shared/discord-voice` entry point, so no other service loads Discord), and the untrusted text guard that bounds, flattens and quotes text a person typed before it reaches a prompt and counts a burst of chat once (behind the pure `@cohost/shared/untrusted` entry point, which working-memory imports without the bootstrap). The deterministic hash embedder stays in `@cohost/llm`, which memory's in-memory store also uses. Code shared across modules or services belongs in a shared package rather than being copied (owner decision of 2026-11-08). It depends on `@cohost/config` and `@cohost/bus` and on no service; the bus package keeps only the transport. It is the [shared-runtime](intent/shared-runtime/shared-runtime-design.md) segment: each shared behaviour is specified once there, and a segment that uses a module specifies only how it configures it.

### Native layer

The bus client is native code so the central highway has headroom as sources
and services grow; it is not a response to a measured bottleneck. A Cargo
workspace at the repository root holds the native crates:

- `crates/cohost-bus`: pure Rust, no Node dependency. The bus client of
  Rust services, which link it directly with no napi in between, and the
  transport of the events path for TypeScript services: XADD,
  XREADGROUP/XREAD, pipelined acks, registrations, uploads,
  health/recent/tail, and the key naming it issues. It does not carry the
  frame codec, tag grammar, protocol constants or audio stream names until
  a Rust service needs them (see below).
- `crates/cohost-bus-node`: the thin napi-rs wrapper that exposes the events
  path to Node.
- `crates/cohost-audio` (planned): shared audio framing and resampling.
- `crates/cohost-store`, `crates/cohost-config`, `crates/cohost-control`: the
  settings store, the configuration loader and the control plane's service and
  stack control, each as pure Rust. The store and the loader have a thin
  napi-rs wrapper (the `cohost-bus` and `cohost-bus-node` split), so the
  Rust dashboard server, the TypeScript services and the unit runner share
  one implementation of each; the control plane has none, since the app
  that links it is its only caller (tenet 11).
- `crates/cohost-dashboard`: the dashboard's HTTP server, gate, feed, avatar
  relay and config recovery mode, as a library with no executable of its own.
- `crates/cohost-desktop`: the desktop app, the binary `cohost`, which links
  `cohost-dashboard`, starts its server and shows the dashboard in a native
  window. Tauri is behind the cargo feature `window`, off by default, so host
  and CI builds compile a windowless build that needs no WebKitGTK or system
  development package (tenet 14); the container build that makes the AppImage
  turns the feature on.

Services follow tenet 12, one language each. A Rust service links
`crates/cohost-bus` directly. A TypeScript service uses `@cohost/bus`, whose
facade keeps zod validation and every read loop and splits by path:

- **Events path** (publish, subscribe and its acks, tail, recent, health,
  registrations, uploads, server time, groups) runs on the native addon. A
  call carries a whole batch, so the boundary is crossed once per batch,
  not once per event.
- **Frames path** (`publishFrame`, `tailAudio` on `audio.in.<tag>` and
  `audio.out.<tag>`) stays TypeScript on ioredis, with the frame codec, tag
  grammar and audio stream naming in TypeScript beside it. A frame is small
  and frequent, so one napi crossing per frame costs more than native
  Redis I/O saves. Frames move to `crates/cohost-bus` when
  connector-discord, ears and mouth are Rust services (deferred).

A wire convention a service needs (frame codec, tag grammar, protocol
constants, audio stream names) has one implementation, in the language of
the services that use it: TypeScript today, in `@cohost/bus`. The shared
JSON contract fixtures guard the TypeScript codec now and any future Rust
copy; `crates/cohost-bus` gains that copy when the first Rust service that
needs it (connector-discord) is built. A Rust service uses a small
hand-written typed codec for the events it touches, verified against the
same fixtures.

Which services may be Rust: audio and frame-rate services, namely shared
audio, connector-discord (on songbird, after a live Discord run), ears and
mouth, each moving whole, as one service in one language, and only where
measurement shows a gain; the dashboard is the one exception, below. Which stay TypeScript: the LLM-, HTTP- and
database-bound services (cortex, salience, affect, memory, chat, eyes,
voice, tools, avatar).

**A Rust dashboard server in the desktop app.** The dashboard is the
one HTTP- and database-bound service that is Rust, as a whole: the store,
configuration and control crates, then the server (`cohost-dashboard`, a
library), then the Tauri application that runs it (`cohost-desktop`). The measured gate of the port
rule does not apply to it, since the goal is one process fewer and a smaller
footprint, not a hot path, so each epic is judged on its specs and tests and on
the dashboard's memory and start time, measured before and after. The UI
bundle stays TypeScript and is served unchanged (tenet 12).

Port rule: measure before and after; a port that misses its gate is not
merged. The bus gate, on `scripts/dev/bus-bench.ts` at 8 sources, medians
of 3 runs: the native events path uses no more CPU than the TypeScript
bus, with p99 within 10% of it. Measured: events path 6.41% CPU and
1.40 ms p99 native against 7.41% and 2.87 ms TypeScript (passed); a
native frames path measured 8.19% and 1.46 ms against 6.23% and 1.31 ms
(1.31 times the CPU, failed), which is why frames stay TypeScript.

**Deferred: native tooling.** The direction is to move the developer
tooling to Rust over time: the dev scripts under `scripts/dev/` (bus
benchmark, bus publish and tail, the baseline driver). Nothing
in this design requires it, no spec covers it yet, and each tool moves only
in its own change, once `crates/cohost-bus` is in place for it to share.

### Cross-cutting protocols (observed)

- **Turn-taking.** salience publishes `attention.focus`; cortex publishes
  `brain.status` (thinking / speaking / idle / muted) which salience uses as a
  busy flag; `voice.done` releases cortex (for a line of several clauses, once every
  sink that played part of it has reported the `voice.done` of its last
  clause). Reflexes bypass the LLM by
  publishing `brain.say` from salience directly. Mute and pause are seen only
  by the regions that decide to speak: salience and cortex honour `mute` and
  `pause` (affect also honours `pause` for its own appraisal), and a mute or
  pause that lands while a decision is in flight stops that decision. voice and
  ears never read `control`, and mouth reads it only for `set_routing` (which
  outputs are live): none of them acts on `mute` or `pause`, so they speak and
  play every `brain.say` they receive and muting upstream is the only mute;
  when a mute or pause lands while cortex has a reply of its own being spoken,
  cortex stops that line by publishing a `voice.stop` (reason `muted` or
  `paused`), which the body obeys like any stop. An operator `say` is the one
  override: cortex speaks it even while muted, paused or busy. A line that
  is stopped by barge-in (below) is released by `voice.stop` and the
  interrupted `voice.done` instead of by the end of its audio.
- **Audio sink arbitration.** voice publishes `voice.utterance`, one per
  clause of a streamed line; any sink
  (each mouth output under its own name, today "discord"; the dashboard page
  "dashboard") claims it with `voice.playing`, a claim covering the line's later
  clauses; if no
  claim arrives within 1.5 s of the line's first clause voice emits a virtual
  playing / done pair per clause, in order, and a
  real claim that arrives after the window cancels the pending virtual
  `voice.done` so cortex is not released while audio still plays.
  avatar lip-syncs on `voice.playing` using the envelope from the utterance.
  A sink that cannot play a line reports `voice.failed`; a mouth output then says a
  pre-generated fallback line under the same id (claiming it with
  `voice.playing` and releasing cortex with `voice.done`), and when nothing
  plays voice releases cortex as soon as the claim window closes.
  Sinks inside Compose fetch audio from `http://voice:8700`; the host-run
  dashboard fetches it from voice's port published on the host's loopback
  address, and every browser or player (on the host or another
  PC) goes through the dashboard's audio proxy, since voice's port is never
  published to the LAN.
- **Connectors.** A connector writes a lease-expiring registration key and a
  heartbeat, declares capabilities (`audio-in`, `audio-out`) with source and
  sink tags (open names, one live owner per tag), and exchanges 16-bit PCM
  frames with ears and mouth on capped Redis streams beside the event stream.
  Audio is live only: producers never wait, consumers start at the end of the
  stream, loss is counted and shown in health. A connector that is down turns
  the dependencies that use its tags `down` and nothing else.
- **Tool use.** When the owner has enabled tools, cortex runs the chat model's
  tool loop. When the model asks for a tool, cortex publishes a tool request
  on the bus and waits for the matching result; it never calls a tool or an
  MCP server itself. The `tools` service consumes the request, checks it
  against the owner's settings, calls the tool on its MCP server (or runs a
  built-in tool) within a per-call timeout (or answers from its mock mode) and
  publishes the result, so the dashboard feed shows every call. A tool that is
  not allowed, times out or fails comes back as a result that says so, and
  cortex answers from it. Every tool is read-only unless the owner marked it as
  allowed to act, and a call to a tool that acts waits for the owner's click in
  the dashboard (the owner can waive that per tool; the built-in timer needs
  none). A tool is offered only for a reply the owner prompted (speech from the
  owner's own audio source, the dashboard, or a reminder, which gets read-only
  tools), unless the owner marked it usable for replies to viewer chat or to
  other speakers, which a tool that acts never is; cortex offers only the
  tools that fit and `tools` refuses a request that does not. A reply that
  uses a tool stays one line: with the default critic, text the model writes
  before the call is spoken as it arrives; a slow call is covered by one short
  canned line when nothing has been said yet; the answer continues the same
  line. A tool result is untrusted text, bounded and quoted before it reaches
  a prompt, and is input to cortex's reply and never a new path to
  `brain.say`, so every spoken line still passes the gates in tenet 4; a timer
  the co-host set reaches speech the same way, as an input to salience that
  becomes an `attention.focus`. No tool is enabled by default, and a tool or
  MCP server outside the LAN, or one the owner marks external, is explicitly
  configured egress (tenet 8). If `tools` is down, cortex answers without
  tools once its catalog of tools has gone stale, about 90 s; a call made
  before then comes back as a timeout. The dashboard marks cortex as needing
  `tools`. The built-in tools cover no control of the game or OBS.
- **Chat safety.** Chat reaches a model prompt only after it is bounded and
  marked as viewer text (tenet 13). A flood of chat is discounted: it cannot
  displace the co-host's own recent lines from its context, and salience
  bounds how far one burst of chat counts toward speaking. The co-host avoids
  repeating its own recent lines. Every defence ignores, discounts or forgets what the
  co-host reads; none moderates a viewer.
- **Streamed speech.** cortex streams the chat model's reply, and `voice`
  synthesizes and a sink plays it clause by clause, so the first clause starts
  before the whole reply exists. A reply is one line with one id: its
  `brain.say` carries the first clause and `brain.clause` events of the same id
  the rest, so everything that acts once per line (salience's cooldown, the
  mood nudge, the avatar's gesture) needs no clause handling. cortex checks each clause
  before it publishes it (the critic hook, the repetition check, the mute and busy
  re-check; an `llm` or `http` critic sees the whole reply first). The
  speaking gates apply as for any line (tenet 4), and barge-in, `voice.stop`
  and the fallback line behave as above, covering every clause of the line; a
  stop also ends cortex's reading of the stream. Records (working memory and
  long-term memory) hold the clauses cortex published.
  Deciding at clause boundaries whether to continue, adapt, pivot or resume
  stays in Future / ideal state below.
- **Avatar frames.** The avatar Engine alone owns animation: timing, smoothing,
  idle motion, blink and lip sync. The `browser` driver writes each frame's
  canonical parameters to a capped Redis stream of its own, outside
  `cohost:events`, in the same way live audio rides its own capped streams.
  The dashboard's LAN listener serves the renderer page and the model file and
  relays the frames to the page, so the page only draws.
- **Region hooks.** salience.scorer, affect.appraiser, cortex.critic,
  memory.capture and memory.consolidator each run as rules / llm / http per
  config, falling back to rules on any failure. Each of the five reports its
  health the same way: a `hook.<name>` dependency and its mode in the heartbeat
  of the service that runs it, and a startup ping of its backend.
- **Service health and control.** Every service publishes `service.heartbeat`
  to `cohost:health`; the control plane derives up / degraded / stale / down /
  crash-looping and the dashboard shows it. Start / stop / restart go through
  the control plane's manifest-gated runtimes and emit `service.lifecycle`.
  Stack actions (launch, stop-all, restart-all) also live in the control
  plane, one implementation that the dashboard links; the
  dashboard shows the stack's state (Docker unreachable, down, starting, up,
  degraded) beside the per-service health.
- **Test injection and isolated backends.** `inject.request` / `inject.result`
  let the dashboard feed synthetic chat, screenshots, or audio into a sense;
  mock / stub / fake / off backends let any service run on Redis alone.
- **Transcript contract.** working-memory owns the `[chat]` / `[voice]` /
  `[screen]` transcript tags; model-backends derives its LLM stop strings from them.
  The stops save tokens rather than guard correctness (cortex keeps only the
  first line of a reply), the co-host's own line is not a stop, and a
  cortex-level test checks the rendered tags against the stop list.
- **Speech-path latency.** A line spoken in answer to something a person said
  passes ears (the wait for the close, `endpoint`, then STT), salience (a decision, started at once by the final transcript or by the next poll), cortex (recall, LLM,
  critic), voice (TTS) and a sink (playback start). Each stage stamps the event
  it publishes, so the stages are measurable end to end without a new event
  type: `speech.heard`, `speech.early`, `attention.focus`, `attention.resolve` and `brain.say` carry an optional
  `timing` object of epoch-millisecond stamps that each stage extends
  (event-bus BUS-EVT-024), the bus envelope's `ts` supplies the publish time of
  every other event, and the latency report, a view in the dashboard, joins them from bus history into
  per-stage p50 and p95 (control-plane CTRL-LAT-*). Stamps from different
  services are comparable because every service runs on one host clock; a
  stage whose measured duration is negative is excluded and counted, not
  repaired, which also catches a publisher on another host. The latency budget below is the target the stages are held to.
- **Vision-path latency.** A line spoken in answer to something on screen
  passes eyes (frame capture, vision-model description), salience (a decision
  at the next poll), cortex, voice and a sink. `vision.summary` carries an
  optional `timing` object with `capturedAt` and `describedAt`; the same
  carry-over that extends speech timing through `attention.focus` and
  `brain.say` (event-bus BUS-EVT-024) carries it onward, and the latency
  report gives the vision path as a second table (control-plane
  CTRL-LAT-*). Every look is also logged with its describe time, including
  looks that found nothing changed, so the vision model's cost is measurable
  without a reaction. The vision model and the frame source are chosen from
  this measurement, not before it.
- **Real-time speech path.** A person's speech is cut into utterances by
  speech activity, not by a fixed pause, and a long utterance is cut at a
  maximum length so nothing waits for a speaker who never pauses. Where the
  operator enables it (an explicit setting; with a batch engine partials cost
  speech-to-text calls and suit a GPU backend), ears also publishes `speech.partial` events while an utterance is
  still open, so a viewer of the bus sees words as they firm up. `speech.heard`
  stays the one final event and the only transcript that enters working memory
  as speech that happened (the one exception is a spoken interjection, below): a partial never enters working memory, never triggers
  salience and never reaches cortex as speech. Partials are an explicit
  setting and are off unless enabled. An **early transcript** (Early reply,
  below) is a third thing, neither a partial nor a final: salience may act on
  it provisionally and cortex may prepare a reply to it, but nothing audible
  follows from it until salience confirms it, and it enters a working-memory
  window in one case only: a spoken interjection (Early reply), as an unfinished
  line appended before the reply, the utterance's final being appended later as
  an ordinary line. A final `speech.heard` that no reflex answered starts
  salience's decision at once instead of at its next poll (an explicit setting,
  `brain.salience.trigger_on_speech`, on by default); the poll stays as the
  fallback and as the only starter for chat, vision and idle chatter, and every
  gate (mute, pause, busy cortex, cooldown, threshold) applies to a triggered
  decision as to a polled one. See [salience](intent/salience/salience-design.md).
- **Barge-in and echo gate.** A line can be stopped while it plays. Where
  `brain.salience.barge_in` is on and the co-host is speaking, salience
  treats a final `speech.heard` from an allowed source
  (`brain.salience.barge_in_sources`) with at least
  `brain.salience.barge_in_min_words` words as an interruption: it publishes
  `voice.stop`, frees its own busy state and cooldown, and runs the ordinary
  decision so the reply goes to the interrupter. A line a reflex said never
  triggers it. Every part of the body obeys `voice.stop`: voice drops lines it
  has not synthesized and cancels its virtual-sink timers, mouth empties each
  output's queue and stops the line in progress, and a connector that declares
  flush support stops its player and discards the audio it has buffered, so the
  silence is immediate rather than one buffer later. The interrupted line ends
  with a `voice.done` flagged `interrupted`, which carries the text spoken so
  far and the text left unsaid when mouth can compute them. cortex ends every
  line it was waiting on and starts no think, and aborts no think that has not
  begun to speak: one thought at a time stays (a provisional think, Early
  reply, is ended only by the events that section lists, and a stop is not
  one of them). Salience's barge-in is not the
  only stop: cortex also stops its own reply on a mute or pause. The reverse problem is echo: audio sources that can carry the
  co-host's own voice back (the desktop capture helper; the Discord source
  cannot, because bot accounts are never read) are named in
  `ears.echo_suppress_sources`, and ears drops their utterances while any line
  plays and for `ears.echo_tail_ms` afterwards, so the co-host neither
  interrupts nor answers itself. See [salience](intent/salience/salience-design.md),
  [voice](intent/voice/voice-design.md), [mouth](intent/mouth/mouth-design.md),
  [connections](intent/connections/connections-design.md) and
  [ears](intent/ears/ears-design.md).
- **Early reply.** A person's utterance is closed by `ears.silence_ms` of
  silence (default 700 ms), and everything the co-host does to answer waits
  for that close. Early reply starts the transcription and the model call
  before the close and speaks only when the person has finished (interjection,
  below, is the owner's optional exception). It exists only for an utterance
  ears cuts itself from a connector source's frames, under a batch
  speech-to-text engine, where the owner enables it (`ears.early.enabled`, off
  by default). With a streaming engine selected and `ears.early.enabled` true,
  ears makes no early transcript, the config load does not fail, and ears'
  heartbeat detail says so. The vocabulary, defined here once:
  - An **early transcript** is a transcript of the audio so far, published as
    `speech.early` after `ears.early.after_ms` of silence (default 250 ms,
    always below `silence_ms`) while the utterance stays open; ears takes an
    **early snapshot**, a transcription of the audio so far that leaves the
    utterance open where a close would end it. ears **reuses**
    it when the speaker does not resume: the utterance closes at `silence_ms`
    as usual and the early transcript is published as the final
    `speech.heard`, flagged `earlySeq`, with no second transcription. ears
    **retracts** it (`speech.retracted`) when the speaker resumes: the
    utterance continues as one utterance, so there is no extra cut and no
    second utterance.
  - A **provisional focus** is salience's decision to speak, taken on an early
    transcript through the same gates as any decision (mute, pause, busy,
    cooldown, threshold) and published as an `attention.focus` flagged
    `provisional`. salience always resolves it with `attention.resolve`:
    it **confirms** it, on the reused final or, for an interjection, at a
    retraction, or **withdraws** it (on a retraction, a mute or a pause at the
    `control` event, `forget_context`, preemption or its unresolved limit,
    `brain.salience.unresolved_limit_ms`, which runs from the focus's
    publication). A confirm carries everything an ordinary focus carries.
  - A **provisional think** is cortex's work on a provisional focus: it
    publishes `brain.status` `thinking` and its recall and notes requests as
    any think does, and withholds `brain.say`, `brain.clause`, `tool.request`
    and every memory write until the confirm. On a confirm the prepared reply
    is released as an ordinary reply. A provisional think ends only by a
    withdrawal, a mute, a pause, `forget_context`, its hold limit
    (`brain.cortex.hold_limit_ms`, which runs from the think's start and bounds
    only the hold), or replacement by an ordinary focus, or cortex publishing a line of its own
    (an operator `say`); a `voice.stop` never ends it. It never
    blocks an ordinary focus, and a confirm for a think cortex does not hold
    is treated as an ordinary focus, so a lost think is never silence. This is
    the one case in which a think is cancelled, and it is bounded: a
    provisional think has published no line and recorded nothing.
  - An **interjection** is an owner-chosen exception
    (`brain.salience.interject`, off by default): when the person resumes
    and ears retracts the early transcript, salience may, by a configured
    chance and under minimum limits, ask cortex to release the prepared reply
    instead of withdrawing it, so it is spoken while the person carries on.
    cortex releases it only if the reply is ready at that moment (its first
    clause held and checked, not parked at a tool call); otherwise the focus is
    withdrawn and nothing is spoken, and an interjected resolve never becomes
    an ordinary focus. A released interjection is an ordinary released reply. It appends the early
    text to working memory as that speaker's unfinished line before the reply;
    the speaker's final is appended later as an ordinary line. Whether the final stops the
    interjected line is `interject_yield` (default true). What follows is in
    [salience](intent/salience/salience-design.md) Interjection.

  The wait the person experiences does not shrink at its start: `endpoint`,
  the wait for the close, stays about `silence_ms`. What early reply removes
  from after the close is work already done. With the measured stages (`stt`
  about 270 ms, `salience` 1, `prep` 30, `llm` 203) and the defaults
  (`after_ms` 250, `silence_ms` 700), the early transcript is ready at about
  520 ms after the last speech frame and the reply's first clause (the whole
  reply when it is one clause) at about 755 ms, the baseline having no critic
  stage,
  against about 1,205 ms without early reply (700 ms plus the four stages); the
  text is ready just after the close instead of 500 ms after it. The gain is
  at most the time between the early snapshot and the close (about 450 ms with
  these defaults) and is smaller whenever the work is shorter, or when the
  early transcription is still running at the close, which the latency report
  counts. The cost is one extra transcription whenever a speaker resumes, one
  wasted model call per withdrawal, and a reply built from the window as it
  stood at the early snapshot and released unchanged: events that arrive during the
  hold are not in it, which is accepted because the hold is shorter than
  `silence_ms`.

  Latency is reported with `endpoint` as its own stage and a counts line (see
  Latency budget). Early reply does not weaken Tenet 3 (the early
  transcription is bounded by `ears.stt_timeout_ms`; a failed one publishes
  nothing and the utterance proceeds as it would without early reply; the
  provisional focus and the provisional think each have a time limit) or
  Tenet 4 (every `brain.say` still follows a confirmed decision that passed
  the gates, with the mute and busy checks run again at release; an
  interjection is the same decision, passed through the same gates). It
  composes with streamed speech by holding the first clause until the confirm
  and then releasing the held clauses in order, each behind the usual
  re-checks; a tool call in a provisional think waits for the confirm before
  it is requested, so the filler line's clock starts then; barge-in is
  unchanged, since a provisional think is never a speaking line. See
  [ears](intent/ears/ears-design.md), [salience](intent/salience/salience-design.md)
  and [cortex](intent/cortex/cortex-design.md).
- **Restart start position.** Every subscription names a start mode:
  `latest` resets the service's consumer group to the newest entry on every
  start, `resume` keeps the group's stored position. memory uses `resume`;
  every other subscriber uses `latest`. Delivery across a restart is
  at-most-once.

### Latency budget (speech and vision paths)

The end-to-end budget is the time from the end of a person's speech (the last
audio ears received) to `voice.playing` for the line that answers it, split
across the stages the latency report gives: `endpoint` (the last speech
frame to the utterance being closed: the wait of `ears.silence_ms`, present
for an utterance ears cut itself), `stt` (the close to `speech.heard`;
audio end to `speech.heard` where there is no `endpoint` stamp), `salience` (`speech.heard` to `attention.focus`), `prep`
(`attention.focus` to the first LLM request: memory recall and viewer notes),
`llm` (first LLM request to the first clause of the reply, which is the whole
reply when the critic is an `llm` or `http` hook that has to see all of it, less `tool`, the wait for a tool that held the first clause back, reported as its own stage when there was one),
`critic` (the critic hook's call, when it ran), `say` (the last of those to
`brain.say`, the first clause's publication), `tts` (`brain.say` to `voice.utterance`) and `sink`
(`voice.utterance` to `voice.playing`), the last two measured on the first
clause: the budget is the wait before the co-host starts speaking. A reply
prepared early (Early reply) is cut at the confirm: the stages after `stt` start
there, so the work done before the close shows as short `prep`, `llm` and
`critic` stages, the real think time is its own row outside the sum, and the
stages still add up to the total.

The vision path runs from the moment eyes captured the frame (`capturedAt`) to
`voice.playing`, split into `describe` (`capturedAt` to
`describedAt`), `salience` (`describedAt` to `attention.focus`) and then the
same `prep`, `llm`, `critic`, `say`, `tts` and `sink` stages.

**Measured baseline.** `scripts/dev/perf-baseline.sh` drives one short,
repeated clip through the warm speech path on the owner's GPU box with the
default local models. Median total is about 1,080 ms: `stt` 270, `salience` 1,
`prep` 30, `llm` 203, `tts` 541, `sink` 4. The clips go in through the `http`
source, which takes whole clips and has no endpointing, so the baseline holds
no `endpoint` stage. A person heard on a connector source adds the wait of
`ears.silence_ms` (default 700 ms) between the last speech frame and the close
of the utterance; the Discord connector's 500 ms `AfterSilence` only frees its
capture slot, holds no frames and adds nothing to that wait. No figure for the
connector path has been measured. Cold start is about 63 s (LLM load about 42 s, STT about
18 s). TTS ran on the Kokoro CPU image, as the GPU image's CUDA 12.6 build
has no Blackwell (RTX 50xx) kernels, so `tts` is the largest stage. The bus is not a
bottleneck: on `scripts/dev/bus-bench.ts` the TypeScript bus holds p99 under
4 ms at 8 sources and uses at most 11% of one core.

**Open item: the budget numbers.** The baseline above is one clip with a short
prompt, not a budget: this section sets no per-stage or end-to-end figure.
Ending an utterance by speech activity, publishing partials and replying
early change the `endpoint` and `stt` stages and those after them, so the budget
stays open until it is re-measured with longer prompts and on the connector
path, and is recorded here in the same change that sets it. Until then the
end-to-end median is tracked, as Success Metric 2 describes, with no pass/fail
threshold. Planned latency item: startup warm-up of the LLM, STT and TTS
models, which removes the cold start.

**Measuring the connector path.** The connector path is measured by feeding
frames, not clips: a connector mode of `scripts/dev/perf-baseline.sh` registers
as a test connector for a source tag and writes the same clip onto
`audio.in.<tag>` as 16 kHz mono frames paced at real time, followed by silence,
so ears endpoints it as it endpoints a person. The latency report then gives
`endpoint` and `stt` as separate stages for those samples, with and without
`ears.early.enabled`, and counts early transcripts published, retracted, reused as the final, released from a prepared think, interjections spoken and still running at the close.
The `http` mode stays as the baseline of the stages after the close. Both are
reported beside each other, and neither sets a budget.

### Future / ideal state: controlling the game

Non-Goal 4 stands: cohost never sends input to the game or OBS and ships no tool that does. Letting the co-host play or switch scenes is a possible later direction, not part of the tool design; it would lift that non-goal and needs a design of its own.

### Future / ideal state: dynamic, interruptible speech

Barge-in stops a line and starts a new thought. The ideal is more fluid: the
co-host keeps talking while it watches for key events (a person speaking, and
once live vision exists, something happening on screen) and decides at clause
boundaries whether to continue, adapt the rest of the line, pivot to the new
event, or return to the interrupted thought afterwards ("as I was saying").
Streamed, clause-sized speech (Streamed speech, above) is the foundation this
builds on; the re-planning at its boundaries is deferred. The arrow records it
as `[D]` specs in [cortex](intent/cortex/think/think-specs.md) (CTX-THINK-REPLAN),
[mouth](intent/mouth/mouth-specs.md) (MOUTH-POS) and
[working-memory](intent/working-memory/working-memory-specs.md) (WM-STACK).
Prerequisites: a playback position a re-think can read; a boundary re-think
call that fits the latency budget; and
live vision (screen events) as a second source of key events. Building it would
supersede the decisions that keep one thought at a time and never cancel one in
flight (cortex and salience Decisions & Alternatives) for a line that is being
spoken; until then barge-in as above is the whole mechanism for a line that
plays. Early reply (Real-time speech path) is a separate, narrower thing: it
works before the co-host speaks, ends only a provisional think (which has
published no line and recorded nothing) by the events the Early reply section
lists, and never changes a line already playing. The two do
not merge: early reply decides *when a reply may start*, dynamic speech would
decide *what a line already playing does next*.

## Key Design Decisions

Project-level decisions, each with the design doc or file that embodies it.
Per-segment decisions live in each LLD's Decisions & Alternatives table; the
rows here are the ones a fresh author would need before reading any LLD.

| Decision | Chosen | Alternatives | Rationale | Embodied in |
| --- | --- | --- | --- | --- |
| Inter-service transport | Redis Streams stays the broker, with one or more consumer groups per service. A Rust crate (`crates/cohost-bus`) owns the events path (XADD, XREADGROUP/XREAD, pipelined acks, registrations, uploads, health/recent/tail) and reaches Node through an napi-rs wrapper; the audio frames path of TypeScript services stays TypeScript on ioredis (one language per service, below); zod validation on publish and read stays in the TypeScript `Bus` facade. Rust services use a small hand-written typed codec for the events they touch, verified by shared JSON contract fixtures; generating schemas for every event from one source is deferred | HTTP between services; pub/sub; one monolith; Go client (cannot load in-process into Node); sidecar bus daemon (adds a hop per event); replacing Redis with a custom broker (loses Streams and consumer groups, and Redis is already native) | A service can restart and pick its start position, a poison event (unknown type, non-JSON data, failed schema) is dropped and acked without logging rather than wedging the stream, and every payload shape lives in one registry. | [event-bus](intent/event-bus/event-bus-design.md); `packages/bus/src/events.ts:5-8` |
| One language per service | A service's own code is all TypeScript or all Rust (tenet 12). The coarse-boundary gate applies to native code this project writes (the bus addon): a few large calls rather than one per frame or sample, shown by a measured gate. A third-party native library a service loads (`onnxruntime-node` in ears, one inference per 32 ms voice-activity window) is accepted as a dependency and judged by the measured latency baseline, not a bespoke gate. Rust services link `crates/cohost-bus` directly with no napi; TypeScript services use the bus addon for the events path only, and keep the audio frames path in TypeScript on ioredis until connector-discord, ears and mouth move to Rust. Owner decision | Mixed-language services with fine-grained crossings (Rust glue inside a TypeScript service, called per frame); strict no native libraries (every TypeScript service pure TypeScript, including the bus client and ears' voice-activity detector); a bespoke gate for third-party native libraries | Measured on `scripts/dev/bus-bench.ts` at 8 sources, medians of 3 runs. Frames path: TypeScript 6.23% CPU and 1.31 ms p99, native 8.19% and 1.46 ms (1.31 times the CPU, 1.11 times the p99; gate failed): a per-frame napi crossing costs more than native Redis I/O saves. Events path: TypeScript 7.41% and 2.87 ms, native 6.41% and 1.40 ms (0.87 times the CPU, 0.49 times the p99; gate passed): one crossing per batch pays. Fine-grained crossings are therefore a cost, not a speed-up. Forbidding native libraries outright would give up the measured events-path gain and in-process inference that has no TypeScript equivalent. | [event-bus](intent/event-bus/event-bus-design.md) Native transport and Measurement gate; Native layer above |
| Brain shape | Four regions (salience, affect, memory, cortex) as separate bus services | One brain process | Each region has one job and one set of inputs; regions can be paused, mocked, restarted and swapped independently, and cortex or an explicitly configured `llm` hook can call a chat model. | commit `969f6d7`; [salience](intent/salience/salience-design.md), [affect](intent/affect/affect-design.md), [memory](intent/memory/memory-design.md), [cortex](intent/cortex/cortex-design.md) |
| Who decides vs. who speaks | salience decides *when* (`attention.focus`), cortex decides *what* (`brain.say`), reflexes short-circuit both | cortex decides on its own; every event prompts the model | Talkativeness is a cheap, tunable scoring loop with no model in it; the expensive call only happens once something is worth a reply. | [salience](intent/salience/salience-design.md) Scoring and Decision; [cortex](intent/cortex/cortex-design.md) think pipeline |
| Model backend | One `ChatProvider` interface over Ollama, OpenAI-compatible, Claude API, Bedrock and a mock, streaming its reply, carrying the model's tool calls and their results, and accepting image input on the providers that support it, so the vision describer is not tied to Ollama; embeddings are selected by `brain.memory.embedder` (local Ollama, or a deterministic hash embedder offline), independently of `llm.provider`. TTS and STT engines are off-the-shelf servers behind adapters, local by default | Vendor code in each region; embeddings from the chat vendor; a vision path tied to one local runtime | A stronger brain is a config change; the memory table's vector size never depends on which chat model is in use. Frames sent to a hosted chat provider for description are egress, so a hosted describer is an explicit setting (tenet 8). | [model-backends](intent/model-backends/model-backends-design.md); `packages/llm/src/index.ts:1-14` |
| Vision before model choice | The vision path is stamped and reported (the latency report) before the vision model or frame source is chosen | Pick a smaller model or a new frame source first, on expectation | The vision model's share of reaction time is unknown, and a model swap or a new frame source costs far more than a stamp. The measured per-stage p50 and p95 decide whether describe time, the salience tick or the frame source is the bottleneck. | [eyes](intent/eyes/eyes-design.md); [control-plane](intent/control-plane/control-plane-design.md) |
| Judgement hooks | `rules` / `llm` / `http` per hook, any failure falls back to rules | Built-in heuristics only; model-only | An operator can replace a region's judgement with a model, or a model they trained, without a code change, and a hook outage can never stop the show. | [region-hooks](intent/region-hooks/region-hooks-design.md); `packages/modules/src/index.ts:14` |
| Turn-taking | `brain.status` as a busy flag, `voice.done` as the release, cooldown and `speaking_timeout_ms` as safety valves | Cortex queues focuses; voice drives the brain directly | The co-host never talks over itself; a missing sink or a crashed cortex releases the brain by timeout instead of freezing it. | [salience](intent/salience/salience-design.md) Busy Gating; [cortex](intent/cortex/think/think-design.md) status machine |
| Interrupting a line | salience decides (a final transcript from an allowed source while the co-host speaks) and publishes `voice.stop` (cortex publishes one too when a mute or pause lands during its own reply); every body service obeys it and the interrupted line ends with `voice.done` flagged `interrupted`; cortex ends its pending lines and neither aborts nor starts a think; off by default | cortex aborts its in-flight think and decides; ears publishes a speech-start event that stops speech at once; mute-style gating inside voice or mouth; cancelling only the sink's player | Deciding when to speak or stop is salience's job (talkativeness is a cheap, tunable loop with no model in it), and the body stays a dumb output that does what it is told. A final transcript is the one speech event the brain already trusts, so a partial or a raw voice-activity edge cannot stop the co-host on a cough. The flag is off until live-tested. The scope (trigger, sources, minimum words) is the owner's; the event shape and the flush mechanics are not. | [salience](intent/salience/salience-design.md) Barge-in; [voice](intent/voice/voice-design.md); [mouth](intent/mouth/mouth-design.md); [connections](intent/connections/connections-design.md); [cortex](intent/cortex/cortex-design.md); [event-bus](intent/event-bus/event-bus-design.md) |
| Echo of the co-host's own voice | ears drops utterances of the sources named in `ears.echo_suppress_sources` (default `desktop`) while any line plays and for `ears.echo_tail_ms` after it | Acoustic echo cancellation; a transcript-similarity filter; filtering in salience; gating every source | The desktop helper records the host's output device and so can hear the co-host; Discord cannot, because the connector never reads a bot account. Dropping at the source before speech-to-text spends no model call on the echo and keeps the brain unaware of it. The cost is that a person's speech on a gated source is lost while a line plays, which is why barge-in listens to Discord by default. | [ears](intent/ears/ears-design.md); [salience](intent/salience/salience-design.md) |
| Streamed, clause-sized speech | cortex streams the chat model's reply and `voice` synthesizes it and a sink plays it clause by clause, so the first clause starts before the whole reply exists; the speaking gates (tenet 4) and barge-in apply unchanged | Synthesize and play the whole reply once it is complete | A whole-reply hand-off makes the `llm` and `tts` stages add, and both grow with the length of the reply; starting the first clause as soon as it exists overlaps them, so the wait before the co-host starts speaking depends on the first clause rather than the whole reply. | [cortex](intent/cortex/cortex-design.md); [voice](intent/voice/voice-design.md); [model-backends](intent/model-backends/model-backends-design.md) |
| Early reply (think early, speak only when sure) | Where the owner enables it (`ears.early.enabled`, off by default), ears publishes an early transcript (`speech.early`) after `ears.early.after_ms` of silence while the utterance stays open; salience takes a provisional decision on it through the ordinary gates and cortex runs a provisional think that publishes no line, no tool request and no memory write; when the speaker does not resume, ears reuses the early transcript as the final `speech.heard` (flagged `earlySeq`) and salience confirms, and the prepared reply is released as an ordinary reply; when the speaker resumes, ears retracts it (`speech.retracted`), salience withdraws (`attention.resolve`) and the utterance continues as one utterance. salience resolves every provisional focus, a confirm carries a whole focus, and cortex treats a confirm for a think it no longer holds as an ordinary focus. `brain.status` gains no state | Lowering `silence_ms` alone; a model-judged end of turn (an optional, separate path for the Kyutai engine only); synthesizing the first clause before confirmation; treating a partial as the early transcript; salience or cortex reading `speech.partial`; letting cortex decide confirmation; a new `brain.status` value | Lowering `silence_ms` alone splits sentences at every pause; early reply does not, because a resumed utterance is retracted rather than cut. A model-judged end of turn is a prediction that can cut a speaker mid-thought and needs a model on the hot path; the Kyutai end of turn stays its own opt-in. Synthesizing the first clause before confirmation would hide the TTS stage as well, but it needs a synthesis and a sink queue that can be discarded without a sound, which voice and mouth do not have; it is a possible later step. A partial is unstable by design. Confirmation is salience's, because deciding when the co-host may speak is salience's job (tenet 4). The wait for the close is not shortened; the saving is that transcription and the model call have already run (about 755 ms to the reply's first clause instead of about 1,205 ms with the baseline stages), at most the time between the early snapshot and the close, at the cost of an extra transcription and a wasted model call whenever a speaker resumes. | [ears](intent/ears/ears-design.md); [salience](intent/salience/salience-design.md); [cortex](intent/cortex/cortex-design.md); [event-bus](intent/event-bus/event-bus-design.md); [control-plane](intent/control-plane/control-plane-design.md); [config](intent/config/config-design.md) |
| Interjecting | `brain.salience.interject` (off by default): when the speaker resumes and salience holds a provisional focus, salience may, by `interject_chance` and subject to `interject_min_gap_ms`, `interject_min_words` and an unpreempted record, ask cortex to release the prepared reply; cortex releases it only if the reply is ready, else the focus is withdrawn and nothing is spoken; the gap is charged only when the line was spoken. A spoken interjection appends the early text to working memory as the speaker's unfinished line before the reply, and the final is appended later as an ordinary line. For the final, in this order: a final adding fewer than `interject_followup_min_words` beyond the early text is marked seen, decides nothing and stops nothing; otherwise, if `interject_yield` is true (default) and the line still plays, salience stops it (`voice.stop`, reason `yield`, naming the line) and the final goes through the ordinary decision; otherwise it is an ordinary line with the ordinary barge-in check. With `interject_yield` false only the barge-in rules apply, so with `barge_in` off the co-host talks over the person, an owner-chosen exception to Goal 2's "a person who speaks over it can stop it" | Never speaking before the close; a model that judges when to interject; interjecting at every pause; interjecting at the hand-over of the provisional focus; releasing a reply that is not ready; always yielding | The owner wants a co-host that is sometimes funny by cutting in, as a person in the room sometimes does, kept rare and switchable. Deciding at the retraction means the reply is prepared and has passed every gate (tenet 4), and the person has shown they are carrying on; releasing only a ready reply keeps it from arriving late and talking over them. Barge-in stays one mechanism on a final transcript; the yield is the same stop with its own switch. Owner decision. | [salience](intent/salience/salience-design.md); [cortex](intent/cortex/cortex-design.md); [working-memory](intent/working-memory/working-memory-design.md); [config](intent/config/config-design.md) |
| Re-planning at clause boundaries (deferred) | Recorded as deferred specs; not built. Deciding at each clause boundary whether to continue, adapt, pivot or resume stays in Future / ideal state | Build clause-level re-thinking now | It needs a playback position, a boundary re-think inside the latency budget and, for screen events, live vision, none of which exist; stopping and re-answering delivers most of the value for a fraction of the change. | The HLD ideal-state section above; [cortex](intent/cortex/cortex-design.md) |
| Who honours mute and pause | Only salience and cortex (and affect, for `pause` of its own appraisal); voice and ears never read `control` and mouth reads it only for `set_routing`, so none of them acts on mute or pause; an operator `say` bypasses mute, pause and busy | Every service mutes itself; voice drops lines while muted | One place decides whether the co-host may speak, so a mute cannot be half-applied across services; the body stays a dumb output that plays what it is given; the operator always has a way to speak. Owner decision 2026-11-01. | [salience](intent/salience/salience-design.md), [cortex](intent/cortex/cortex-design.md); [voice](intent/voice/voice-design.md), [ears](intent/ears/ears-design.md) |
| Start position after a restart | An explicit subscribe start mode: `latest` resets the consumer group to `$` on every start, `resume` keeps the stored position; memory uses `resume`, every other subscriber uses `latest`; delivery across restarts is at-most-once (a crashed instance's unacknowledged entries are not redelivered) | Resume everywhere (replay the backlog after downtime); at-least-once with stable consumer names and `XAUTOCLAIM` | A co-host that comes back after a crash must not answer minutes-old chat, speak queued lines or replay old focuses; memory is the one region that wants the backlog, because storing what was said while it was down costs nothing on stream. Owner decision 2026-11-01. | [event-bus](intent/event-bus/event-bus-design.md); [memory](intent/memory/memory-design.md) |
| Where audio plays | voice synthesizes and serves WAV over HTTP; sinks (mouth's outputs such as the co-host's Discord bot, the dashboard browser page) claim and play; a virtual sink times unclaimed lines | voice plays audio itself; audio bytes on the bus | The same line can land on stream through an OBS Browser Source and in the Discord channel with no virtual audio cables, and the brain moves on even when nobody is listening. | [voice](intent/voice/voice-design.md) Sink Arbitration Protocol; [dashboard say](intent/dashboard/say/say-design.md#playback-on-the-page) audio sink |
| Listening and speaking | Two services: `ears` listens and `mouth` speaks; neither holds a Discord client. One Discord connector holds the co-host's one bot and the one voice connection, publishes each human speaker's audio on `audio.in.discord` and plays what mouth writes to `audio.out.discord`; the owner routes the co-host's voice with mouth's `mouth.outputs` table, where each output is a sink | Two services each with its own Discord bot (the earlier choice); one process with both jobs; a Discord-only connections service; speaking folded into voice | One bot login is the owner's direction. A connector keeps ears and mouth separately restartable and gives the desktop helper and later sources the same path; a merged process would stop one direction with the other, and playback inside voice would die with the service the fallback line exists to survive. The connector is a single point of failure for Discord audio only, reported as a dependency. Owner decision. | [connector-protocol](intent/connections/decisions/connector-protocol.md) (supersedes [listen-speak-split](intent/ears/decisions/listen-speak-split.md)); [connections](intent/connections/connections-design.md); [ears](intent/ears/ears-design.md); [mouth](intent/mouth/mouth-design.md) |
| Spoken fallback line | When a mouth output cannot play a line it reports `voice.failed` and says a short funny line instead, picked at random from an owner-edited list; voice pre-generates the lines as clips in the co-host's TTS voice and serves them over its HTTP server, and mouth prefetches them into its own cache, so playback never touches the failing path; clips regenerate when the list or voice settings change; the transcript keeps the fallback as her line with a note that the intended one failed; her next reply gets a hint with a base chance (default 1 in 4) and the model decides in character whether to riff on it | Stay silent and let the virtual sink time the line; synthesize the fallback when the failure happens; a file directory shared by voice and ears; enforce the acknowledgement rate in code | Dead air after a glitch is worse on stream than owning it; playback of the fallback must not depend on the voice HTTP and TTS path that just failed; the character, not a dice roll, decides how she reacts, so the real rate drifts with the personality. The fallback replaces a line that already passed the speaking gates (tenet 4) and is not a new `brain.say`. No file store is shared: the clips travel over HTTP, as tenet 1 allows for binary transfer. Owner decision, including waiting out the claim window when nothing plays, no fallback when another sink already plays the line, a 20 s storm limit, and memory keeping the failed line as said; event shape, clip routes, cache refresh and transcript format are. | [mouth](intent/mouth/mouth-design.md) Fallback Line; [voice](intent/voice/voice-design.md) Fallback Clips and Sink Arbitration Protocol; [working-memory](intent/working-memory/working-memory-design.md); [cortex](intent/cortex/context/context-design.md) Fallback acknowledgement |
| Binary payloads | Never on the event stream (the bus client's audio frame codec carries the audio streams): events carry text, numbers, envelopes, URLs and ids; audio travels over HTTP, injected test uploads sit in a short-lived Redis key the event names by id, and live connector audio rides its own capped streams (`audio.in.<source>`, `audio.out.<sink>`) outside `cohost:events`; the browser avatar driver's per-frame parameters, which are high-rate rather than binary, ride a capped stream of their own in the same way | Base64 on the stream; live audio on the event stream; avatar frames on the event stream | Keeps the 20 000-entry event stream small and replayable; sinks fetch what they need when they need it. Live audio and avatar frames need a transport of their own, and a separate capped stream keeps them off the event stream and the dashboard feed. | `packages/bus/src/events.ts:137-151,188-204`; [voice](intent/voice/voice-design.md) Audio Store; [dashboard server](intent/dashboard/server/server-design.md#test-input-injection-and-uploads) uploads; [connections](intent/connections/connections-design.md) Audio streams |
| Avatar architecture | One `Engine` owns timing, smoothing, idle motion, blink and lip-sync; drivers (`vtube-studio`, `vmc`, `browser`, `null`) translate canonical params to VTube Studio, a VMC app, the browser renderer or nothing | Per-app animation logic | Adding an avatar app is one ~100-line driver plus a block of the emotion map; the brain never knows which app is running. | [avatar](intent/avatar/avatar-design.md); `services/avatar/src/engine.ts:6-9`, `types.ts:31-34` |
| Tool runtime | cortex runs the chat model's tool loop and never calls a tool. It publishes a tool request on the bus; a separate `tools` service owns the connections to MCP servers (Streamable HTTP only, added by URL from the dashboard, nothing started locally), the built-in tools, the owner's per-tool marks (allowed, may act, usable for chat), per-call timeouts, the timers and a mock mode, and publishes the result. A reply that uses a tool stays one line, speaking text before the call and a canned line for a slow call. MCP servers are backends of `tools`. No tool is enabled by default | Tools as a sense: a service fetches facts on triggers and publishes them as events, and cortex still makes one model call; cortex calling MCP servers itself; MCP servers started as local commands; a timer that speaks by itself | As a sense, the model never chooses a tool in the middle of a reply. With cortex calling MCP servers, cortex would hold outside connections, tools could not be mocked or restarted on their own, and the dashboard would not see calls on the bus. A separate service keeps tenet 1 whole, gives tools an isolated mode (tenet 6), and keeps outside reach in one place for tenet 8; HTTP only keeps the one image unchanged (tenet 12). The tool loop does not add a path to `brain.say`, and a fired timer is an input to salience, so tenet 4 holds. | [tools](intent/tools/tools-design.md); [cortex](intent/cortex/cortex-design.md); [module-contract](intent/module-contract/module-contract-design.md); [control-plane](intent/control-plane/control-plane-design.md) |
| Browser renderer placement | The `browser` avatar driver writes each frame's canonical parameters to a capped Redis stream of its own, outside `cohost:events`; the dashboard's LAN listener serves the renderer page and the model file and relays the frames to the page; the Engine keeps sole ownership of animation | A dashboard page that animates from `avatar.state`, the lip-sync envelope and `voice.playing`; the avatar service serving the page and a socket itself | A page that animates from events means animation logic exists twice, or motion is limited to the at most 5 Hz of `avatar.state`. The avatar service serving the page would open a second LAN port out of Compose, and model files would have to reach the container. Relaying through the dashboard keeps it the only program listening on the LAN. | [avatar](intent/avatar/avatar-design.md); [dashboard](intent/dashboard/dashboard-design.md); [deployment](intent/deployment/deployment-design.md) |
| Settings applied without a restart | Only the browser renderer's model selection and framing: when the owner saves them in the dashboard, it pushes the values it just wrote to the renderer pages it serves, so a live preview can match what OBS draws; the dashboard reads the settings store only to show and save settings, and every other key applies by restart | Apply by restarting the dashboard, which reloads every open page and drops the live preview; keeping the keys outside the settings | A slider that needs a restart cannot be tuned against a live picture, and the owner asked for framing to reach the OBS page at once. The dashboard is the writer of the values, so no reload path is added to any service. Keeping the keys outside the settings would break tenet 7. | [dashboard avatar](intent/dashboard/avatar/avatar-design.md) Avatar renderer; [config](intent/config/config-design.md) |
| Configuration split | Every operator setting, the personality, the emotion map and every credential in one SQLite settings store in `store/` under the per-user data folder, owned by the desktop app (the dashboard and the control plane inside it); settings as one sparse JSON document per section validated by the config schema on every write; credentials encrypted per value with AES-256-GCM under a master key in a 0600 file outside the checkout, made automatically, its text shown in the app's window as the recovery key; the control token held by the owner, the store keeping only its scrypt verifier, a separate session key and the derived ears listener key; each unit reading a non-secret JSON projection of its declared sections and documents and receiving its declared credentials in memory after it starts (`docker exec` into a `tmpfs` for a container, a pipe for a host-run service); no `.env` and no operator setting in the environment: fixed bootstrap paths, the dashboard's exposure switches as flags of the app, and the Compose profiles, overlay and images passed by Launch from the settings; settings moved in bulk by a YAML export and import, which also seeds a new store from the `*.example.*` files the app ships as its seed resources; isolated starts are start-time overrides the control plane passes in one namespaced variable, `COHOST_ISOLATION`, which the loader applies by key path; no other environment variable and no SDK default lookup decides a setting or a credential | Hand-edited YAML files (`config.yaml`, a separate `secrets.yaml` with per-unit projection files); settings in Redis or Postgres; a dashboard-edited `.env`; services opening the store themselves; credentials as container environment variables or in a mounted file; a passphrase or PIN at start; a TPM-sealed key as the baseline | Owner decisions (#372): one place with transactions, one backup and one export; nothing secret at rest in plaintext, since Docker keeps container environments and bind-mounted files on disk; least privilege per unit, with only the control plane holding the key; an unattended start. Services never open SQLite because its locking over a Docker Desktop bind mount from WSL is unreliable and they would need the key. TPM sealing stays an optional future step (settings-store Decisions & Alternatives); SQLite is compiled into the `cohost-store` crate with the pinned compiler, so tenet 14 gains no exception. | [settings-store](intent/settings-store/settings-store-design.md); [config](intent/config/config-design.md); [config in one place](decisions/config-in-one-place.md) |
| Persona and learning | Personality is a plain Markdown prompt; the reflection pass appends a dated `## Learned` block the owner edits by hand. Viewer notes live in Postgres, and the dashboard's Viewers page lists every stored note, and every deletion with its reason, for the owner to delete or restore | Learned facts in the database only; a structured persona schema; viewer notes in the personality file | The owner stays in control of who the co-host is with a text editor; nothing learned is hidden in a table. Viewer notes are per-viewer records that change during the stream, so a table fits them, and the Viewers page keeps them as visible and editable as the personality file. | [memory/reflection](intent/memory/reflection/reflection-design.md) and [memory/notes](intent/memory/notes/notes-design.md); [dashboard viewers](intent/dashboard/viewers/viewers-design.md) Viewers page; `config/personality.example.md` |
| Viewer notes | Two layers (core, recent) with a strength that mentions reinforce and time fades; captured live by a small classifier model behind a region hook, cleaned by a stronger model in a consolidation pass triggered by a dirty-note count and once after shutdown; surfaced to the cortex for the viewers in the conversation; sensitivity per tenet 9 | reflection-only notes between streams; regulars only; no fade | The co-host should know what viewers are up to now, not only what the last reflection saw; a cheap model can afford every chat line while a stronger one fixes its mistakes later; fading keeps notes current without manual cleanup. Owner decision; formulas, defaults and event names are. | [memory/notes](intent/memory/notes/notes-design.md); [cortex](intent/cortex/context/context-design.md) Viewer notes |
| Failure posture | Degrade and report, never exit: config gaps idle as `degraded`/`off`, model and store outages are waited for and reported, every backend has a mock/stub/off mode; a failed bus publish is logged and the service continues, and a failed subscription or tail read retries with backoff inside the bus. One case still exits non-zero: a config value that is present but invalid (for example an unknown `avatar.driver`) fails the config load. The dashboard starts and serves its page with Redis and Docker absent, because it is the program that brings them up | Fail fast; supervisor restarts | Under Compose a crash loop hides the real cause; a heartbeat with a reason is actionable, and an isolated mode lets each piece be developed without accounts or a GPU. An invalid value is an operator mistake to fix, not a gap to idle through. The publish and retry cases are owner decisions of 2026-11-01; the dashboard's start without Redis follows from it being the host-side launcher (owner decision). | [chat](intent/chat/chat-design.md), [ears](intent/ears/ears-design.md), [mouth](intent/mouth/mouth-design.md), [eyes](intent/eyes/eyes-design.md) startup plans; [control-plane](intent/control-plane/control-plane-design.md) manifest presets |
| Health and control | Heartbeats on a separate capped stream; derived states computed by observers; lifecycle and stack actions always available behind the one control-token gate (Trust boundary), manifest-only argv, loopback bind by default; the app's `--advanced` flag a safety switch that lets a lifecycle action touch Redis or Postgres, not an access control; stack actions (launch, stop-all, restart-all) in the control package beside the per-service controller | Heartbeats on the event stream; an opt-in control mode (`CONTROL_ENABLED`) beside the token; stack actions written separately in the dashboard and the CLI | Liveness traffic never evicts domain events; a privileged endpoint has the smallest possible surface, and the token, required on every run, already decides who may act, so a second on-off switch only added a state in which the Launch button was missing (owner decision 2026-11-26); each stack action has one implementation, in the control plane the dashboard links. | [control-plane](intent/control-plane/control-plane-design.md); `packages/control/src/manifest.ts:1-5` |
| Module contract | Every manifest service is configurable from the dashboard's one schema-driven settings editor, starts, stops and restarts on its own with per-service health, takes a dashboard test input with no platform account, and is built on the shared runtime modules; the manifest is the one list of services | A settings page and a test panel per service; configuration edited by hand only; each service writing its own bootstrap, retry and idle code; service lists kept by hand in the dashboard, the tracker and the CLI | Twelve services written to one shape are operated, tested and reviewed the same way, and a new service has a checklist rather than a precedent to copy. One editor generated from the schema the loader already validates cannot drift from it, where a hand-built page per service would. Hand-kept service lists have already drifted once and are tied together only by tests. Owner direction. | [module-contract](intent/module-contract/module-contract-design.md); [shared-runtime](intent/shared-runtime/shared-runtime-design.md) |
| Applying an edited setting | Validate the whole configuration with the edit applied, using the schema the services' loader uses, commit it to the settings store in one transaction, then restart the services that read the changed section, each of which reads its rewritten projection at start | Live reload inside each service; a separate overrides layer written by the dashboard; settings in `.env` | Configuration is read once per process and a single-service restart is already a guarded, audited operation, so restart-to-apply adds no reload path to every service and no state a restart could disagree with. A layer of overrides would hide which value wins, and `.env` reaches a container only when Compose creates it, so a restart would not apply an edit to it. Owner direction. | [module-contract](intent/module-contract/module-contract-design.md); [settings-store](intent/settings-store/settings-store-design.md) |
| One operator surface | The desktop app is the one program that operates cohost and the one place Docker Compose is run from: once cohost is installed the owner starts the app (the AppImage, or `mise run app` in a development checkout) and does everything else in the app, including the first pull of the images and models (Launch), re-embedding the memory store and reading the latency report. There is no operator command line and no hand-run Compose command; the development checkout's installer starts no container. The same holds for the settings store, the unlock link, the reflection pass and the desktop audio helper: each is operated from the app, and the commands that remain install, build, test or develop cohost | A command-line client beside the app, in TypeScript over a napi wrapper or as a Rust program; commands on the app's own program; script-only tasks for the installer's Compose runs and the latency report | Owner decision: nothing is typed to operate cohost. A second surface means every lifecycle rule specified, tested and documented twice, a lock that spans processes, and, for a TypeScript client, a language boundary built only so it can reach code the app already links. | [one operator surface](decisions/one-operator-surface.md); [control-plane](intent/control-plane/control-plane-design.md); [desktop-app](intent/desktop-app/desktop-app-design.md) |
| Where the dashboard runs | A host process the owner starts first (the desktop app, which shows the dashboard in a window or, with no window, serves it alone); its Launch button runs the Compose stack, which no longer contains a dashboard service; it reaches Redis and voice on the host's loopback ports and drives Compose with the host's `docker` CLI | The dashboard as a Compose service (monitor-only, with control from a separate host-run copy or a command-line program); the dashboard as a Compose service with the Docker socket mounted; a desktop wrapper (Electron) around the page | The owner wants one thing to start, which then starts everything else; a containerised dashboard cannot start the stack it is part of, and a mounted Docker socket gives a container root-equivalent control of the host. A host process needs no extra privilege: it uses the owner's own `docker` access. A desktop wrapper adds a toolchain for no capability the browser page lacks, and OBS still needs an HTTP URL. Owner decision. | [dashboard host](intent/dashboard/host/host-design.md#host-process-and-stack-control) Host process and stack control; [deployment](intent/deployment/deployment-design.md); [dashboard decision: standalone dashboard](intent/dashboard/decisions/standalone-dashboard.md) |
| Trust boundary | The operator's LAN is the boundary; the control surface is host-local by default. One lock: the control token `CONTROL_TOKEN`, held by the owner and verified against the settings store's scrypt verifier, required on every run (while the store holds no verifier the app serves only its setup screen, where the token is set from the app's own window), which a program sends as `Authorization: Bearer` and an unlocked browser replaces with its session cookie; one gate decides every mutation (lifecycle and stack routes, config and personality saves, the secret write, injections, tool answers, the config recovery writes and the minting of unlock links), with no exemption for a loopback bind, no stricter tier for particular keys and no exemption in config recovery; the full-surface listener serves on `127.0.0.1` unless the owner starts the dashboard with `--host` to open it to other machines; reads (`/ws`, `GET /personality`, `GET /services`, `GET /stack`, `GET /config/*`, `GET /options/*` and the UI's static files) stay open and never return a secret, and a `/ws` upgrade from another origin is refused, as is a request whose `Host` is a name the owner did not list on a listener other machines can reach; the ears audio listener requires a key derived from the token (an HMAC of a fixed label keyed with it) as its bearer, on loopback too, so neither ears nor a request to it ever carries the token. Outside the lock, by design: `POST /sink` on the LAN listener (ungated, refusing a foreign `Origin`), the avatar relay's rule that only a loopback socket may report the renderer's status (data integrity, not access control), the unit runner, which a developer runs on the host (the OS user is its boundary), and the Redis bus (no authentication; every program on it is trusted). LAN players (an OBS Browser Source on another PC) use a second listener that carries only the ungated sink routes, the UI files they need, and the avatar renderer page, the owner's model file and the avatar frame relay (test uploads travel over Redis, so no container needs to reach the host); browsers reach voice's audio only through the dashboard proxy | Gate reads and sink events with the same token; per-user accounts; one all-interfaces listener with a loopback-peer check on the gated routes; a control-mode switch (`CONTROL_ENABLED`) beside the token; an open dashboard when no token is configured; a stricter token tier for keys that decide where a credential goes; config recovery fixes ungated on a loopback bind; a separate token for the ears audio listener | cohost serves the owner's own stream on their own network. One credential, required on every run, is one thing to set, rotate and reason about: once the owner's browser is unlocked everything is unlocked, and no configuration exists in which a mutation is open. A control-mode switch, the no-token branches and the recovery exemptions only added states (Launch missing, writes open on loopback, a `403` "not set up") without protecting anything the token does not; a stricter tier for some keys is moot when every write is gated; the owner unlocks a browser in recovery with the same link. Launching and stopping the stack are the most powerful actions, so they are host-local by default and need the token like every other mutation. An OBS Browser Source cannot answer an auth prompt, so gating `/sink` would break the main audio path. The open reads do expose more than the stream shows: `GET /personality` returns the whole personality file including its `## Learned` notes, and `/ws` carries every domain event (unaddressed chat, recall replies, tool arguments and results, vision summaries) except the viewer-notes events, which never reach `/ws`; the Viewers page routes, reads included, need the control token or an unlocked browser's session cookie; the operator keeps the dashboard's ports off untrusted networks. The Host rule stops such a page reading the listener, not reaching it: a page on another site that knows the listener's address can still send requests whose responses it cannot read, so it can detect that the dashboard is there and, if it has an utterance id, cause that audio to load in an element without reading it. Fixed Postgres credentials, voice CORS `*`, and root containers are accepted inside this boundary, while no container reads the settings store or another unit's credentials (each mounts its unit's credential-free projection and receives its own credentials in memory), and `tools` is on a Compose network holding only Redis, its host-gateway reach to the host accepted; the access controls (`--host`, `--advanced`) are flags of the app so the settings editor cannot lift its own lock; loopback is not a credential (the `tools` container reaches the host's loopback ports), so the app's own window is unlocked by a one-time link the app makes in process, another browser by a one-time link the unlocked page shows (printed to the app's terminal where it has no window), and the link sets a session cookie standing in for the control token; no port forward or proxy goes in front of the loopback port. Owner decisions, the single lock among them (2026-11-26). | [dashboard](intent/dashboard/dashboard-design.md); [deployment](intent/deployment/deployment-design.md); [control-plane](intent/control-plane/control-plane-design.md); [ears](intent/ears/ears-design.md) Desktop audio |
| Licensing | Dual licence: the public gets AGPL-3.0-only; a separate commercial licence, without the AGPL obligations, is reserved to the owner (CoderCoco) and granted case by case (`COMMERCIAL.md`). Every outside contribution is accepted only under an individual Contributor License Agreement (`CLA.md`, adapted from the Apache ICLA) that lets the owner relicense it, enforced in CI | Plain AGPL-3.0 with a DCO sign-off; a permissive licence (MIT/Apache-2.0); a source-available non-commercial licence (PolyForm Noncommercial); the Business Source License | The goal is source that anyone can read, run, modify and contribute to, while a company cannot build a business on cohost for free. AGPL section 13 means anyone who offers a modified cohost to users over a network must offer those users its source, which removes a closed hosted competitor's advantage; it does not forbid commercial use, and running a modified private copy obliges nothing by itself. The commercial licence is what a business buys to be exempt from the AGPL obligations, and the owner can only grant it for code they hold relicensing rights to, which a DCO (a certificate of the right to submit under the project licence) does not give and a CLA does. A permissive licence lets anyone close and sell it; PolyForm Noncommercial and BUSL stop commercial use outright but are not open source licences. | [deployment](intent/deployment/deployment-design.md) Licensing and contribution; `LICENSE`, `CLA.md`, `COMMERCIAL.md` |
| Logs | Every program logs one readable line per entry to its standard output (time, level, name, message, with multi-line messages and objects indented below, coloured only on a terminal) and the full pino JSON line to `logs/<program>.log` in the data folder, rotated by size with a bounded count; the level, terminal format and rotation are a `logging` section of the settings that the logger reads itself before the full load; containers write their files through a mount of the data folder's `logs` that the control plane creates as the owner before Compose can, except `tools`, which keeps its least-privilege mounts and logs to its container output only; Docker's own copy of container output is bounded the same way; the Rust helper, native code and Node's own stderr stay outside the file | JSON lines on stdout with the level in `.env`; Docker's log driver as the only record; pino transports with `pino-pretty` and `pino-roll` | Owner request: a JSON line with escaped line breaks cannot be read in a terminal, and the full record belongs in a file a person can open and attach to an issue. One section keeps the setting in the editor like every other; in-thread, in-repo formatting and rotation add no dependency and no worker thread to a dozen programs. | [config](intent/config/config-design.md) Logging; [deployment](intent/deployment/deployment-design.md) Log files |
| Toolchains and commands | Per-project toolchains through mise: `mise.toml` pins Node, Zig and Python, reads pnpm from `packageManager` and Rust from `rust-toolchain.toml`, links native code through Zig, and its `[tasks]` are the one command surface (no `package.json` has a `scripts` block); only the named system prerequisites of Tenet 14 are installed system-wide | nvm or a system Node with a global corepack; asdf; a user-wide rustup default; a system `build-essential`; pnpm scripts, `just` or `make` as the command surface | One file gives a checkout the same toolchains and commands on the owner's machine, in CI and in the image builds, and a task's dependencies (the Rust addon before anything that imports `@cohost/bus`) run without a manual step | [deployment](intent/deployment/deployment-design.md) Toolchains and commands; `mise.toml` |
| Deployment shape | Compose runs everything except the dashboard (the `tools` service among it): one Dockerfile parameterised by `SERVICE`, its images published to GHCR by a release and pinned by digest in the installed Compose file (a development checkout builds them locally), infra and voice ports on loopback only, no port published to the LAN, optional senses and optional speech engine servers behind Compose profiles; the dashboard runs on the host and is the only program listening on the LAN, serving the avatar renderer page and relaying avatar frames so that no avatar port is published | Per-service images; every port published; the dashboard in Compose; a published port for the avatar renderer | One build cached across the service images; OBS on another PC reaches only the dashboard; accounts and hardware are opted into per sense. | [deployment](intent/deployment/deployment-design.md) |
| Installed app | The app is installed as one AppImage per release and reads nothing from a git checkout: a read-only resources folder beside its executable (UI, docs, seed, Compose and container files, the helper beside the executable) and a per-user data folder; a checkout is the same resources laid out as the repository, selected by `COHOST_APP_ROOT`; Compose runs from a per-version copy in the data folder; the application images are published to GHCR by a release the owner starts by hand, which tags the version, which builds the AppImage only once every image is pushed; the three engine images built from other projects' sources are still built on the user's machine | Everything compiled into one binary; a small binary that downloads its files on first run; the checkout as the only way to run cohost | Owner decision: "a binary that is installed that someone launches to load the app". A resources folder is the one option that keeps one code path for development and release without a rebuild per change, and Tauri's bundler already places one for every target; an installed app of version X runs images of version X and nothing else. | [installed app](decisions/installed-app.md); [dashboard-server](intent/dashboard-server/dashboard-server-design.md); [desktop-app](intent/desktop-app/desktop-app-design.md); [deployment](intent/deployment/deployment-design.md) |

### Trust boundary

The trust boundary is the operator's LAN, and the control surface is
host-local by default. The dashboard runs on the host, outside Compose.

cohost has one lock: the control token, `CONTROL_TOKEN`. A program presents
it as `Authorization: Bearer <token>`; the owner's browser holds a session
cookie that stands in for it (below). The token is required on every run:
the owner keeps it in a password manager, the app's first-run setup sets it
(the app's Access panel replaces it) and the settings store keeps only an
scrypt verifier of it. While the store holds none the app serves only its
setup screen, on which nothing but setting the token is offered and only to
the app's own window, so no configuration exists in which a mutation is
open. A token is at least 32 characters, and no file
holds one. One gate decides every
request that changes state: the lifecycle and stack actions, which are
always available behind it, config and personality saves, the secret write,
test injections, answers to tool confirmations, the config recovery writes
and the minting of a new unlock link. Nothing is exempt for being on
loopback, no setting needs a stronger credential than another, and config
recovery has no exemption of its own. `--advanced` is a safety switch,
not an access control: it lets a lifecycle action stop Redis or Postgres. The
ears audio listener, which takes clips from the desktop capture helper and
other local clients, requires a bearer on loopback too: the listener key, an
HMAC of a fixed label keyed with the token, which only the settings store
derives, when the token is set; the control plane delivers it to ears, the
app hands it to the desktop capture helper it starts, and the Settings
screen's Store page shows it for any other local client. The token cannot be
recovered from the key, so neither ears nor a stolen key can drive the
dashboard; the most a stolen key allows is sending audio to ears. No
container receives `CONTROL_TOKEN`.

The dashboard's full surface listens on `127.0.0.1` unless the owner starts
it with the app's `--host <address>` flag (for example `0.0.0.0`) to
open the full dashboard from another machine; the dashboard then warns that
the token and the session cookie cross the network in cleartext. A second
listener on all interfaces carries only the routes an OBS Browser Source on
another PC needs (the page and the UI assets it loads, `/ws`, `/audio/*`, `POST /sink`, `/health`, and,
for the browser avatar renderer, the renderer page, the owner's model file and the relay of avatar
frames, which carry animation parameters, a model version and a status, none of it secret) and
answers nothing else. The `/ws` feed, the `GET` routes
(`GET /options/*` and the UI's files included) and `POST /sink` stay open. The
open reads expose more than the stream shows: `GET /personality` returns the
whole personality file including its `## Learned` notes, `GET /config/schema`
and `GET /config/:section` return the settings file's current values (never
secrets, which live encrypted in the settings store and are reported only as set or not set),
and `/ws` carries every domain event, including unaddressed chat, recall
replies and tool arguments and results, to any client that sends no `Origin` or its own: a `/ws` upgrade from
another origin is refused, so a web page in the owner's browser cannot read the
feed. A web page can also reach a listener under a host name it controls (DNS
rebinding), where `Origin` and `Host` are the same attacker name, so every
listener other machines can reach (the LAN listener, and the full surface when
it is bound beyond loopback) accepts a request only when its `Host` is an IP
address, `localhost` or a name the owner listed in `dashboard.allowed_hosts`;
the loopback-bound full surface accepts loopback names only. A state-changing
request that carries an `Origin` must name its own host (`POST /sink` included),
so a page cannot post forged playback events from another origin. A program on
the LAN that sends no `Origin` and addresses the dashboard by IP is inside the
boundary and is not stopped. Viewer notes are the exception to the open reads, because they can hold
viewers' health and family matters: the feed never forwards the events that
carry them, and the dashboard's Viewers page routes, reads included, need
the control token or the session cookie. The operator
therefore keeps the dashboard's ports off networks they do not trust. The sink stays ungated because an OBS Browser Source cannot authenticate, and a
browser or other audio player reaches voice only through the dashboard's audio
proxy: Compose publishes voice's port on the host's loopback address only, for
the host-run dashboard. Inside this boundary the voice
HTTP server's CORS `*`, the fixed Postgres credentials, and root containers
are accepted. A
container cannot read the settings store, the master key or another unit's
credentials: each application service mounts a read-only projection that
holds its declared settings and no credential, and receives the credentials
its manifest entry declares in memory, written by `docker exec` into a RAM-only
`tmpfs` after it starts, and
`tools`, the service that talks to servers the owner adds, is on a Compose
network that holds only Redis. The host gateway still reaches what listens on
the host from `tools`, which is accepted; hardening against other hosts on the LAN is a non-goal. Credentials
are written only through the dashboard's gated, write-only secret route and
returned by no route; the token is set on the app's setup screen and replaced
only from the app's own window or by a request that presents the current
token, and the exposure switches
are the app's `--host` and `--advanced` flags, so a page that holds
no token cannot change the lock that guards it. The one plaintext secret on disk
is the settings store's master key file, outside the data folder; a process
running as the owner's OS user can read it, and the OS user is the boundary
there as it is for the unit runner.
Loopback is not a credential: the `tools` container, which runs third-party
MCP servers, reaches the host's loopback ports through
`host.docker.internal`, and a non-browser client can send any `Host`, so a
loopback bind lifts no gate. The app's own window is unlocked instead by a
one-time link the app makes in process, and another browser by a one-time
link the unlocked page shows; where the app has no window it prints the
link to its terminal at start (never to its log file or the bus). Opening
it sets an `HttpOnly`, `SameSite=Strict`
session cookie that stands in for the control token, counted only on a
request whose `Origin` is the dashboard's own, so the owner never pastes
the token while every other program still needs it. No port forward or
proxy may be put in front of the loopback port, which would make every
machine that reaches it look local; to reach the dashboard from another
machine the owner starts it with `--host`, and an `ssh -L` tunnel opened from
the owner's own machine is fine.

Five things stay outside the lock by design. `POST /sink` on the LAN
listener is ungated, because an OBS Browser Source cannot authenticate; it
refuses a foreign `Origin`. The avatar relay accepts renderer status reports
only from a loopback socket, which keeps a LAN page from misreporting the
renderer to the owner; that rule protects the data shown, not access.
The desktop app's `POST /app/raise`, served on the full-surface listener only,
is ungated because a second launch holds neither the token nor a cookie; the
app refuses any request with an `Origin` header and requires a nonce held in a
file only the same user reads (DESK-PROC-008, DESK-PROC-012, DESK-PROC-013).
The unit runner, which starts a host-run unit in the dev loop, runs as the
invoking user, so the operating system's user account is its boundary, not
the token.
The Redis bus has no authentication: every program on it is trusted, and
Compose publishes its port on the host's loopback address only.

## Success Metrics

The project has not yet been run against real Twitch, VTube Studio or Discord
(README "Status"); the first metric is therefore a milestone, the rest are
what to measure once it has. All targets are proposals.

1. **First contact.** One full stream with real Twitch chat, a real Discord
   voice channel and a real avatar app, with every service `up` for the
   whole session and no `crash-looping` or `down` state in the Services screen.
2. **Latency to speak.** Two paths, each the median on the owner's GPU box
   with the default local models. Chat path: time from a chat mention landing
   on the bus to `voice.playing` from a real sink. Speech path: time from the
   end of a person's speech (`timing.audioEndedAt` on `speech.heard`) to
   `voice.playing` for the line that answers it, with the per-stage p50 and p95
   from the latency report (Latency budget, above). The target is "as fast as
   possible": there is no pass/fail threshold yet (the budget numbers are an
   open item; the measured baseline is in the Latency budget); the measured medians are tracked from stream to stream and
   should trend down. Vision path: time from a frame's capture
   (`timing.capturedAt` on `vision.summary`) to `voice.playing` for the line
   it prompts, reported the same way. The speech and vision paths are reported
   by a tool; the chat path has no stamps on its events.
3. **Silence ratio (heuristic).** Fraction of distinct `chat.message` events
   that receive an attributable `brain.say` within 60 s, so the ratio cannot
   exceed 1; reflexes and voice-, vision- or operator-triggered lines are
   excluded. `brain.say` carries no source-message id, so
   attribution is window-based: a message counts as answered when an
   `attention.focus` whose `focus` has that message's `who` and `text` is
   followed by a cortex `brain.say` within the 60 s window. Matching is not
   unique: identical `who` and `text` inside the window count once, as
   answered by at most one `brain.say`. A stable source-message id on
   `attention.focus` and `brain.say` is a possible future change that would
   make attribution exact. The
   co-host should answer well under half of plain chat and nearly all direct
   mentions; a rising ratio over time means it is getting noisy.
4. **Hook health.** Fallback rate (fallbacks per hook call, counted per
   occurrence rather than from the logger, which throttles to one warning per
   30 s) for `salience.scorer`, `affect.appraiser`, `cortex.critic`,
   `memory.capture` and `memory.consolidator` is under 5% of that hook's calls
   in any hour of steady-state streaming.
5. **Memory that sticks.** After the reflection pass, the share of
   `## Learned` bullets the owner keeps rather than deletes; recalled
   memories appear in the prompt for at least half of replies to regulars.
6. **Time to first spoken line on a fresh box.** From downloading the
   AppImage on a supported host to hearing a reply in the dashboard, setting
   only the credentials the chosen backends need, in under 30 minutes
   excluding image and model downloads.
7. **Isolation coverage.** Every one of the twelve services starts and reports
   `ready` on Redis alone in CI; the Compose smoke test covers three of the
   twelve containerised services, and the dashboard's start without Redis is
   covered by its unit tests.

## References

- `docs/arrows/index.yaml` — segment index and dependency graph
- `docs/arrows/README.md` — how to navigate the overlay
- The docs site (`docs/`, published to GitHub Pages under `/cohost/`, and served
  by the dashboard at the same path) — operator and developer documentation;
  `README.md` is a short pointer to it
- `config/personality.example.md`, `config/config.example.yaml` — the persona
  and behaviour knobs the goals above refer to
