---
parent: high-level-design
prefix: CONN
---

# connections

> The connector protocol, and the Discord connector that is its first connector. Specs: [connections-specs.md](./connections-specs.md). Decision record: [connector-protocol](decisions/connector-protocol.md). HLD: [high-level-design](../../high-level-design.md).

## Context and Design Philosophy

A **connector** is an external process that attaches to the bus dynamically. It speaks to something the rest of cohost should not know how to reach (Discord's gateway and voice servers, a Windows audio API), and it exposes that thing to the stack as audio sources and audio sinks. It registers itself, heartbeats, declares what it offers, and exchanges live audio with the services that use it. ears consumes sources; mouth writes to sinks; neither knows which connector, process or host stands behind a tag.

This segment owns two things:

1. **The protocol**: how a connector registers and stays alive, how source and sink tags are named, which Redis streams carry live audio and in what frame format, and what happens when frames are lost or a peer is gone.
2. **The Discord connector** (`services/connector-discord`): the process that logs in as the co-host's one Discord bot, holds the one voice connection, publishes each human speaker's audio as a source and plays a sink's audio into the channel.

ears and mouth are the protocol's consumers and keep their own segments: ears turns source audio into `speech.heard`, mouth plays `voice.utterance` lines to sinks. Neither holds a Discord client, reads a Discord token, or joins voice.

Design leanings:

- **Audio never rides `cohost:events`.** Live audio is on dedicated capped streams beside it. The event stream stays small, replayable and cheap to tail, which is why the HLD kept binary data off it ([connector-protocol](decisions/connector-protocol.md), Decision Elements).
- **Loss is chosen, not accidental.** Live audio that arrives late is worse than audio that is missing. Producers never wait, consumers read live only, and every gap is counted and visible in health (CONN-BP-*).
- **Presence is a lease.** A connector's registration expires unless refreshed, so a crashed connector disappears from the registry without anyone cleaning up after it.
- **Failure stays where it happens.** A connector going away turns the dependencies that use its tags `down` and nothing else; consumers going away never block the connector (CONN-ISO-*).
- **The protocol is language-neutral.** A connector is anything that can write a Redis key and a Redis stream; the desktop helper does not have to be Node.
- **Same posture as every service.** A missing token idles the Discord connector with an honest heartbeat; a login failure exits 1; a failed join is retried with the shared backoff.

Ownership notes: the Redis key layout and stream names are specified here, and the `<prefix>` of every key and stream is the bus prefix of event-bus BUS-STREAM-008 (default `cohost`), so tests keep their traffic off production keys. The heartbeat contract belongs to [control-plane](../control-plane/control-plane-design.md), the Discord voice session (join loop, rejoin) to [shared-runtime](../shared-runtime/shared-runtime-design.md) (SHARED-DVS-*), the consumers' behaviour to [ears](../ears/ears-design.md) and [mouth](../mouth/mouth-design.md), the manifest unit and Compose service to control-plane and [deployment](../deployment/deployment-design.md), and the `connections` config section's schema to [config](../config/config-design.md).

## Registration and liveness

A connector owns one Redis string, the **registration**, at `<prefix>:connector:<id>`. Its value is JSON:

```json
{
  "v": 1,
  "id": "discord",
  "kind": "discord",
  "version": "0.1.0",
  "instance": "<uuid>",
  "pid": 1234,
  "startedAt": 1731400000000,
  "intervalMs": 5000,
  "state": "ready",
  "detail": "",
  "capabilities": [
    { "cap": "audio-in",  "tag": "discord", "format": { "rate": 16000, "channels": 1 }, "ready": true, "transport": "stream", "flush": false },
    { "cap": "audio-out", "tag": "discord", "format": { "rate": 48000, "channels": 2 }, "ready": true, "transport": "stream", "flush": true }
  ]
}
```

- **`version`** is the version of the program that wrote the registration. The Discord connector writes the workspace version, the root `package.json`'s, which it takes from `@cohost/shared` and never writes itself (CONN-DISC-014); the desktop helper writes its crate's, which the workspace holds equal to it (deployment DEPLOY-REPO-009).
- **`id`** names the connector in the registry and in its heartbeat; it matches the tag grammar below and is unique among live connectors. A connector that starts under an `id` that is already registered replaces that registration (a restarted process takes over at once rather than waiting out the old lease); the displaced instance stops registering when it sees a different `instance` under its key.
- **Lease.** The connector writes the key at start and rewrites it every `intervalMs` (default 5000) with an expiry of three intervals. A connector that stops, crashes or loses Redis disappears from the registry within three intervals. On orderly shutdown it deletes its key.
- **Capabilities.** Each entry names a capability (`audio-in`: the connector publishes a source; `audio-out`: the connector plays a sink), the tag it serves, the audio format of the stream, `ready`: whether audio flows right now (the Discord connector is registered while its voice join is still retrying, with `ready: false`), and, on an `audio-out` entry, an optional `flush: true` that says the connector obeys a flush frame (Flush below; absent means it does not). A consumer that finds an unknown capability ignores it, so the vocabulary can grow (a chat capability is the obvious next one, deferred).
- **Discovery.** There is no registry service. A consumer reads the key space: it lists `<prefix>:connector:*` (`SCAN`) and re-reads on a short period, and treats a tag as available while a live registration offers it with `ready: true`. A consumer never needs to restart to notice a connector coming or going.
- **Health.** The registration answers "is this tag usable"; the connector also publishes the standard `service.heartbeat` on `<prefix>:health` under its service name `connector-discord`, so the Services tab and the control plane's health tracker treat it like any service. The two are written by the same timer.

### Tags

A tag names a source (`audio.in.<tag>`) or a sink (`audio.out.<tag>`). Tags are **open**: any connector may register any tag that matches the grammar `[a-z][a-z0-9-]{0,31}` and is not reserved; nothing in cohost enumerates them. Sources and sinks are separate namespaces, so `discord` is both a source and a sink without ambiguity.

- **Reserved tags**, which a connector may not register because they already name something else: `http`, `dir` (ears' in-process capture sources), `dashboard`, `mouth`, `dryrun`, `file` (sink names in voice's arbitration protocol).
- **Ownership.** A tag in one direction is served by one live connector. A registration naming a tag that another live registration (a different `id`) already serves is refused: the connector keeps retrying each interval, reports `degraded` with the conflict in its detail, and offers no capability for that tag meanwhile.
- **Meaning to consumers.** A source tag is what ears' `ears.sources` lists and what `speech.heard.source` carries; a sink tag is a mouth output's name and the `sink` mouth reports in `voice.playing` / `voice.done` (so the Discord sink keeps the name `discord`).

## Audio streams

| Stream | Direction | Producer | Consumer |
| --- | --- | --- | --- |
| `<prefix>:audio.in.<source>` | external world to cohost | the connector serving the source tag | ears (any other reader may also read it) |
| `<prefix>:audio.out.<sink>` | cohost to external world | mouth's output for the sink | the connector serving the sink tag |

Each is a Redis Stream, written with `XADD ... MAXLEN ~ <cap>` and given an expiry that every write refreshes (60 s), so a stream nobody writes to disappears.

**Frame.** One stream entry is one frame, with these fields (all strings except `pcm`, which is binary):

| Field | Direction | Meaning |
| --- | --- | --- |
| `v` | both | Frame format version, `1` |
| `epoch` | both | The producer's start time in ms; a changed epoch means the producer restarted and `seq` began again |
| `seq` | both | Frame counter, starting at 0 within an epoch; a consumer detects loss from gaps |
| `rate`, `ch` | both | Sample rate and channel count of `pcm`; they equal the format in the registration |
| `pcm` | both | Signed 16-bit little-endian interleaved PCM, nominally 20 ms (the producer may send any whole number of sample frames up to 64 KiB) |
| `spk` | in | Speaker id: opaque, stable per speaker within the source (the Discord user id) |
| `name` | in | Speaker display name, for labels only |
| `utt` | out | The utterance the frame belongs to: for a clause of a line, its key `<id>-<seq>` (the `voice.utterance` id, a hyphen and its `seq`, 0 for a line that is not streamed), the name of the clause's audio |
| `last` | out | `1` on the final frame of that utterance |
| `flush` | out | `1` on a flush frame, which carries no `pcm` (Flush below) |

**Producer validation.** `publishFrame` refuses a frame whose `pcm` is longer than 64 KiB or has an odd byte count: it rejects with `BUS_INVALID` and writes nothing (CONN-AUD-002), so the producer learns of a bad frame at its source. Consumers still drop such a frame if another writer puts one on the stream (CONN-BP-006).

**Formats.** `audio.in` is what speech-to-text takes without further work: 16 kHz mono. `audio.out.discord` is what Discord's player takes: 48 kHz stereo. A connector declares each stream's format in its registration; a producer writes exactly that format and a consumer that meets another rate or channel count drops the frame and counts it (CONN-AUD-003). Conversion belongs to the side that owns the foreign format: the Discord connector decodes Opus and resamples to 16 kHz mono on the way in; mouth converts a line's WAV to the sink's declared format on the way out, with the shared `resample` (SHARED-AUDIO-005, SHARED-AUDIO-006).

**Speakers and utterances.** `audio.in` has no utterance boundary: frames flow only while somebody is transmitting, tagged with `spk`. The consumer owns where an utterance ends: ears cuts each speaker's frames with the speech-activity detector of `ears.vad.engine` `silero` (the default), which closes an utterance after `ears.silence_ms` of audio since the last frame classified as speech, or with `ears.vad.engine` `gap`, which closes it when no frame from that `spk` has arrived for `ears.silence_ms`; the frame-gap rule closes an utterance under both ([ears Utterance endpointing](../ears/ears-design.md#utterance-endpointing), EARS-VAD-001 to 008). `ears.silence_ms` and its latency trade-off stay with ears. A source that cannot tell speakers apart uses one constant `spk` and `name`.

### Flush

A line that mouth stops while it plays (`voice.stop`, [mouth](../mouth/mouth-design.md) Stopping a line) has frames in three places: not yet written (mouth stops writing them), in the stream, and in the connector's buffer ahead of the player. mouth writes at real time with a one-second lead, and a connector's playout holds more than that; without a way to discard the stream and buffer contents the person who interrupted would hear the co-host go on for the better part of a second or longer. The **flush frame** is that way.

- **Shape.** A flush frame is an ordinary stream entry on `audio.out.<sink>` with the next `seq` of the producer's epoch, `v`, `epoch`, `rate` and `ch` as any frame, `flush` `1`, `utt` set to the stopped line's `brain.say` id (it names the line, not one clause, and a flush discards every frame held whatever clause it belongs to), and no `pcm` (CONN-AUD-006). It is a frame, not a side channel, so it keeps its place among the frames: a consumer reading the stream in order meets it after every frame mouth wrote for the line and before every frame of a later line.
- **Effect.** A consumer that reads a flush frame stops what it is playing and discards every frame it holds that was written before it (the Discord connector stops its player whenever the player is not idle, so a line whose `last` frame has been read but whose buffered tail is still playing is cut too), then plays frames after it normally (CONN-FLUSH-002, CONN-FLUSH-003). The frames after belong to the next line, which starts from a clean player. A flush with nothing playing changes nothing.
- **Declaring support.** The Discord connector declares `flush: true` on its `audio-out` capability (CONN-DISC-012). mouth writes a flush frame only to a sink whose live registration declares it (CONN-FLUSH-001): a consumer that does not know the frame would drop it as malformed (it has no `pcm`), which is harmless, but the declaration lets mouth and the operator know whether a stop is immediate.
- **A connector without flush.** The line is still stopped on mouth's side: mouth stops writing and reports the line interrupted at once. The frames already written and buffered play out, a tail of at most the one-second lead plus the connector's own buffer; the stop is then late by that much instead of immediate (CONN-FLUSH-004). Nothing fails and no extra delivery is attempted.
- **Loss accounting.** A flush frame occupies a `seq` like any frame, so it does not look like loss, and the frames a flush makes a consumer discard are not counted as loss: they were deliberately thrown away.

### Loss and back-pressure

Live audio cannot be paused, so the policy is to bound memory and to lose the oldest first.

- **Producers never wait.** A write does not depend on any consumer being present or fast. The cap on the stream (`audio.in`: about 3000 entries, a minute of one speaker; `audio.out`: about 1500 entries, thirty seconds) is the entire buffer: past it Redis evicts the oldest frames.
- **Consumers read live.** A consumer starts at the stream's end (`$`) when it connects and never replays: a plain blocking `XREAD`, no consumer group, no acknowledgement. Frames written while a consumer was away are not heard late. Several consumers each see every frame.
- **Gaps are counted.** A consumer compares `seq` within an epoch; each missing frame adds to a loss counter that its heartbeat reports in its detail, and a missing frame neither closes nor resets an open utterance (EARS-VAD-008). A new epoch resets the counter's baseline without counting loss.
- **Output is paced.** Eviction would cut the start off a long line written all at once, so mouth writes an utterance's frames at real time with a lead of one second, not as a burst. The connector keeps a short jitter buffer and plays frames in `seq` order; a gap is played as the frames that are there (a click, not a stall). A sink whose connector is not registered `ready` is not ready for mouth (the ordinary skip of MOUTH-ROUTE-003), and frames reaching a connector that has no player are discarded.
- **Malformed frames** (wrong version, rate, channel count, size or no `pcm`) are dropped and counted, never raise.

## Discord connector

`services/connector-discord` is the Discord connector. It reads `connections.discord.token` (the one Discord credential in the stack, set on the dashboard's Settings screen and delivered to the connector in memory) and the rest of the `connections.discord` config section, and registers as connector `discord` serving source `discord` and sink `discord`.

1. **Login and intents.** `Guilds`, `GuildVoiceStates` and `GuildMembers` (the privileged Server Members intent, for display names). A failed login exits 1; a missing token idles `degraded` with `connections.discord.token is not set`, through the shared idle plan, and registers nothing; a disabled connector (`connections.discord.enabled` false) idles `off`, ready, and registers nothing.
2. **One voice connection.** On the client's `ready` the connector joins `connections.discord.voice_channel_id` of `connections.discord.guild_id` through the shared Discord voice session, **not self-deafened and not self-muted**: the same connection must hear the channel (ears) and speak into it (mouth), and a deafened connection receives no audio. This is the voice-state setting that lets one bot do both. The bot permissions are Connect and Speak.
3. **Rejoin ownership.** The connector alone joins, rejoins and leaves. A failed join is retried with the shared backoff (5 s doubling to 60 s, SHARED-DVS-004); a disconnect that does not recover within 5 s rejoins (SHARED-DVS-003). Throughout, the registration stays and both capabilities report `ready: false`; ears and mouth do not join, ask for a join or notice anything except that the tags are not ready, and recover without restart when they become ready again.
4. **Listening.** For every speaker that is not a bot account (judged by the user's `bot` flag, fetched when not cached, before any subscription), the connector subscribes to that user's Opus stream, decodes it, converts 48 kHz stereo to 16 kHz mono with the shared `resample`, and writes 20 ms frames to `audio.in.discord` with the speaker's user id as `spk` and the guild display name (user id when unknown) as `name`. Bot accounts' audio is never read, which excludes the co-host itself, a music bot and any other TTS bot. A speaker already being captured is not subscribed twice; a decoder error removes the speaker from the set and logs a warning.
5. **Speaking.** The connector reads `audio.out.discord` live, feeds the frames in order through a short jitter buffer to one audio player subscribed to the connection, and discards frames while it has no ready connection. It has no notion of lines, queues, gain or fallbacks: those are mouth's. It does obey a flush frame: it stops the player and empties the buffered stream so the line ends at once (CONN-DISC-012), and it declares that on its registration.
6. **Shutdown.** One sequence: delete the registration, destroy the voice connection and the client, then stop the bus.

The connector publishes no domain event. Its one event subscription is `inject.request` (Test input, below). It is not a sense: it holds the connection, and ears and mouth decide what the audio means.

One bot means one guild and one channel for listening and speaking together. Ears and mouth cannot sit in different channels, and the keys are the connector's (`connections.discord.guild_id`, `connections.discord.voice_channel_id`).

## Test input

The module contract asks every unit for a test input the dashboard can inject with no platform account and something observable that shows the unit handled it. The connector's input is an audio clip played on its sink path.

The unit declares `audio` as its test input and `inject.result` as what it observes. The dashboard's audio route takes the target `connector-discord` (`POST /inject/audio?target=connector-discord`) and stores the upload in Redis as for ears; the `inject.request` carries `target` `connector-discord`, kind `audio`. The connector takes it through the shared inject handler (consumer group `connector-discord`, 25 MiB cap) in every plan, so the answer does not depend on a Discord session.

1. **Convert.** The clip must be a 16-bit PCM WAV of at most 10 s (the playout's buffer cap), parsed with the shared `parseWav`. It is converted to the sink's 48 kHz stereo with the shared `writeUtterance` as one utterance (fresh id, no pacing) and pushed through the same `Playout` that plays `audio.out.discord`. The clip is a line like any other: a flush frame stops it.
2. **Play.** While the voice connection is Ready the clip plays in the voice channel and the answer reports the frames and duration played.
3. **Discord off.** Where `connections.discord.enabled` is false the playout runs against a player that sends nothing, and the answer reports what it would have played. The connector still registers nothing in that mode, so ears and mouth see no `discord` source or sink; it takes injected clips and reports heartbeat mode `off`, state `ready`.
4. **No session.** With the token unset or the voice connection not Ready the clip is not played and the answer says why, with the reason the heartbeat shows.

## Failure isolation

| Situation | Effect |
| --- | --- |
| Connector down, restarting or never started | Its registration lapses within three intervals. ears reports `deps.discord` `down` and keeps every other source; mouth's `discord` output is not ready and skips lines (the dashboard sink or the virtual sink covers them); injection, chat, the brain and the avatar are unaffected. After it returns, both resume without restart |
| Discord unreachable or the join failing | The connector is up, registered, `degraded`, capabilities `ready: false`; consumers see the same as above |
| ears down | Frames accumulate to the stream's cap and the oldest are evicted; the connector's memory and behaviour are unchanged; mouth is unaffected |
| mouth down | `audio.out.discord` gets no frames; the connector idles its player; ears is unaffected |
| Redis down | The connector cannot register or move audio; it keeps its Discord connection and retries, like every service on the bus |
| Two connectors claim one tag | The second is refused and reports the conflict; the first is unaffected |
| A connector writes malformed frames | Consumers drop and count them; no consumer exits |

## Health

The Discord connector's `service.heartbeat` has `service` `connector-discord` (the process name, equal to its Compose service and manifest unit id), mode `live` (or `off` when `connections.discord.enabled` is false, `mock` is not used: there is no stub Discord), and `deps` `discord` (the gateway and voice connection: `ok` only while the voice connection is Ready), `audio-in` and `audio-out` (`ok` while the capability is registered `ready` and, for `audio-in`, the connector is capturing; `down` otherwise). State is `starting` until the first join resolves, `ready` on Ready, `degraded` with a detail while a join fails or a tag conflicts. The detail includes the loss counters of frames it dropped. ears and mouth report the connector as a dependency of their own (`deps.discord`), not by reading the connector's heartbeat: they read the registration.

## Desktop audio helper

The desktop capture helper is a connector with the source tag `desktop` ([ears Desktop audio](../ears/ears-design.md#desktop-audio)). It registers connector `desktop` with an `audio-in` capability (16 kHz mono) and keeps its registration lease fresh like any connector, so its liveness is the registry's, not a request of its own (CONN-DESK-001). A capability carries a `transport`: `stream` (the default) means frames ride `audio.in.<tag>`; `http` means the connector offers presence only and its clips reach ears' HTTP listener, which is how the helper ships first (CONN-DESK-003). The helper then moves to frames on `audio.in.desktop` with `transport` `stream`, and the helper's silence cut and maximum clip length become ears' own silence rule (CONN-DESK-002, deferred). The helper has no code yet, so it is built on the registration from the start; the helper may reach Redis through `--redis-url` or `REDIS_URL`, and Redis is already published on the host loopback (DEPLOY-COMPOSE-006). The app starts and stops it, handing it the ears listener key on its standard input, and it shows on the app's Services screen as a host-run helper; whether it starts with the app and which device it captures are the settings `desktop_audio.autostart` and `desktop_audio.device` (config CFG-SCH-122; [ears](../ears/ears-design.md#desktop-audio) Starting and stopping). It runs on the host that owns the audio, and is written in Rust on `crates/cohost-bus` directly: the crate gives it the registration codec, tag grammar, key names and (for CONN-DESK-002) the frame codec, each held by the contract fixtures to the behaviour of the TypeScript ones every TypeScript connector uses, with no Node and no addon, which is built for linux-x64-gnu only (event-bus Build, CI and Docker). Its build is deferred (event-bus Deferred).

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
| --- | --- | --- | --- |
| Where Discord lives | One connector process holds the bot and the one voice connection; ears and mouth hold none | Two bots; ears and mouth merged; a Discord-only service | Full comparison: [connector-protocol](decisions/connector-protocol.md). One login, independent restarts of ears and mouth, and the same path for non-Discord sources. |
| Segment shape | A leaf with the protocol and the Discord connector together | A leaf for the protocol and a leaf per connector; the protocol inside event-bus | The protocol has one implementation and one connector today, so one leaf is enough. Promote a connector to its own segment when it grows design of its own (the desktop helper is the likely first). Event-bus owns typed events on `cohost:events`; this protocol is deliberately outside them. |
| Where the client library lives | `@cohost/bus` for TypeScript connectors and services: the frame codec (`encodeFrame`, `decodeFrame`), the tag grammar, the audio stream names, the protocol constants, registration parsing, the registrar, the registry watcher and frame accounting are TypeScript, and `Bus.publishFrame` and `Bus.tailAudio` are the write and read paths, on ioredis; `crates/cohost-bus` carries no Rust copy of the codec, grammar, names or constants until a Rust connector needs one, and the contract fixtures guard the TypeScript ones now and a later Rust copy (event-bus BUS-NAT-RS-003 to BUS-NAT-RS-007, BUS-NAT-FIX-001) | `@cohost/shared`; a new `@cohost/connector` package; one Rust implementation that TypeScript calls through the bus addon | The bus already owns the prefix and the streams beside its own. The conventions stay TypeScript because a call into the addon per frame costs more than it saves (event-bus Measurement gate; HLD tenet 12), and a Rust copy waits for a Rust connector; the shared fixtures keep any later copy identical. Specs for the frame format and its rules stay here; the code that implements them is annotated under both segments' IDs where it is the entry point. |
| Presence | A TTL-leased registration key per connector, plus the ordinary heartbeat | A typed `connector.*` event on `cohost:events`; a registry service; the health stream alone | A lease expires on its own after a crash and can be read at any time, which a consumer that restarts needs; a start-mode-`latest` event would be missed by it. The heartbeat stays so the existing health tracker and Services tab work unchanged. A registry service would be one more process to fail. |
| Audio transport | Dedicated capped Redis streams, one per tag and direction, outside the event stream | Audio on `cohost:events`; HTTP between services; a WebSocket from the connector | Redis is the one infrastructure every service already reaches and the connector can be remote; HTTP or sockets would add ports and direct service-to-service calls (tenet 1). A separate stream keeps the 20 000-entry event stream replayable and the dashboard feed readable. |
| Delivery semantics | Live only: capped stream, plain `XREAD` from `$`, no group, no acknowledgement | Consumer groups with replay; at-least-once with acknowledgement | Late audio is worse than missing audio, and replaying seconds of old speech after a restart would produce transcripts of a conversation that ended. Plain reads also let several consumers share a stream. |
| Frame format | 16-bit PCM in a binary field, declared rate and channels, 20 ms nominal, `seq` and `epoch`; 16 kHz mono in, 48 kHz stereo out | Opus packets; base64 text; one fixed format for all streams | PCM needs no codec in ears or mouth and lets the desktop helper and any future connector send what it already has. Declaring the format keeps the protocol open without a negotiation round-trip. 16 kHz mono in is what STT consumes, at about a sixth of Discord's decoded size. |
| Utterance boundary | The consumer cuts: ears runs a Silero voice-activity detector over each speaker's frames by default and offers the frame-gap rule as the alternative mode (`ears.vad.engine`, EARS-VAD-001), with the frame-gap rule in force under both; the connector sends frames only while someone transmits and no end marker | The connector sends end-of-utterance markers; the connector runs a VAD; the consumer cuts on the frame gap alone | A detector in the consumer measures where speech ended and also cuts a source that never stops sending frames (desktop), so a source with no notion of an utterance fits; the gap mode suits a connector that sends frames only while someone transmits. `ears.silence_ms` stays ears' own latency lever, and a lost end marker cannot hang an utterance open. A VAD in each connector would duplicate the detector and its tuning. |
| Stopping a played line | A flush frame in the audio stream; consumers that declare `flush` stop their player and drop buffered audio | A control key or event the connector watches; an acknowledgement stream in both directions; stop only mouth's writer and let the buffer play out | The frame keeps its order against the frames it cancels, so a consumer cannot flush a later line by reading a side signal late; it needs no new channel, key or subscription for the connector, which publishes and reads no domain event (CONN-DISC-010). Stopping only the writer leaves up to a second and more of speech after the person interrupted, which is the failure barge-in exists to remove. An acknowledgement stream would also fix `voice.done` timing (Open Questions 1) but is a larger protocol change than the stop needs. |
| Flush declaration | An optional `flush: true` on the `audio-out` capability; absent means unsupported | Always send it; version the frame format | A consumer written before the frame existed need not understand it, and mouth can report an immediate or a late stop. A format version bump would break every consumer for an additive frame. |
| Output pacing | mouth writes at real time with a one-second lead | Burst the whole line; a feedback channel from the connector | A burst is evicted by the cap on a long line; real-time writing needs no ack channel. The cost is that `voice.done` is timed from the write schedule, not from the player going idle (open question). |
| Bot accounts | The Discord connector reads no bot account's audio | ears drops bot audio; a configured list of ids | The connector must fetch the account before subscribing anyway, and transporting audio only to discard it wastes the stream. Ignoring bots as a class needs no configuration. |
| Voice state | Undeafened, unmuted | Self-deafened for speaking, self-muted for listening | One connection must do both. |
| Tag namespace | Open grammar with a short reserved list; sources and sinks are separate; one live owner per tag | A closed enum; one namespace for sources and sinks | An enum would make every new connector an edit to cohost; separate namespaces let `discord` be both. The reserved list prevents a connector colliding with names that already mean something (sink names in voice's protocol, ears' in-process sources). |
| Desktop helper language | Rust, linking `crates/cohost-bus` directly; build deferred | A Node program on `@cohost/bus`; C# or another Windows-native language speaking the protocol by hand | The helper runs on the Windows host, and the bus addon is built for linux-x64-gnu only, so a Node helper would need a Windows addon build and CI leg nothing else uses. The crate has no Node dependency and carries the bus client; the helper's build adds the Rust frame codec and tag grammar to the crate (event-bus Deferred), held to the contract fixtures, so the protocol is implemented once in Rust. |
| Connector test input | An `audio` clip injected with target `connector-discord`, played on the sink path through the shared inject handler; where Discord is off it plays against a player that sends nothing and the answer reports what it would have played | A frame the dashboard publishes on `audio.in.discord`; exempting connector units from the test-input obligation | A frame on `audio.in.discord` exercises ears, not the connector, and a connector with no test input leaves its unit unexercisable from the dashboard. Playing the clip on the sink path exercises the connector's own conversion and playout and reuses the `audio` input kind and its upload path. |
| Process naming | The service name `connector-discord` names the process: directory, Compose service and build argument, heartbeat `service`, manifest unit id and logger name. The connector id `discord` names the platform: the registration id, the `audio.in.discord` and `audio.out.discord` streams, the source and sink tag, the `connections.discord` config section, `CONNECTIONS_DISCORD_ENABLED` and the `discord` Compose profile | One name `discord` for both; `connections` for the process | The segment is named for the protocol and each connector for what it connects. A heartbeat `service` that differs from the Compose service name leaves the container healthcheck and the restart-count overlay with no entry (MOD-MAN-012), so the process has one name everywhere a process is named, and the platform name stays where the platform is meant. |
| Optional services and the connector | No Compose `depends_on` between ears, mouth and `connector-discord`; the control plane's derivation turns ears and mouth off when their only source or output is `discord` and the connector is off (control-plane CTRL-STACK-026 to CTRL-STACK-028), and a connector that goes away at run time is a dependency `down` (CONN-ISO-001) | `depends_on` the connector in Compose; ears and mouth always on beside the connector | A Compose dependency would start the connector for an ears that listens only to `http`, and hold ears back while the bot logs in; the derivation decides at Launch from the same settings, and run-time absence is already reported per source. |

## Open Questions & Future Decisions

1. **`voice.done` timing for the Discord sink.** With paced writing, mouth times `voice.done` from its own schedule (last frame's scheduled play time). An acknowledgement stream from the connector (`audio.out.<sink>` played-up-to markers) would make it exact. Needs the owner's choice between exactness and a second stream.
2. **Consumer presence.** The connector publishes `audio.in.discord` whether or not ears runs, which costs a bounded stream write rate. Whether consumers should announce themselves so a connector can idle its capture is open.
3. **Heartbeat and registration as one write.** Registration and heartbeat carry overlapping data; folding one into the other (for example the registration key carrying the heartbeat and the health tracker reading keys) removes a duplicate but changes control-plane's contract.
4. **Compose dependency of ears and mouth on the connector.** Settled: Decisions & Alternatives, Optional services and the connector.
5. **A bot moved or kicked from the channel.** Discord can move or disconnect a bot administratively. Today it is a disconnect handled by SHARED-DVS-003; whether the connector should rejoin the configured channel when moved elsewhere is undecided.
6. **Several guilds or channels.** One connector, one channel. More than one means more than one connector instance (each with its own `id` and tags) or a multi-channel connector; deferred.
7. **A chat capability.** The capability vocabulary admits it; its design (chat in, chat out, how it meets the `chat` segment) is deferred.
8. **Authentication.** Any process that reaches Redis can register and write audio, consistent with the HLD's trust boundary (the operator's LAN); a connector on another host reaches Redis the way every service does. A per-connector secret is not designed.

## Manual verification

1. **Native dependencies and DAVE.** `@discordjs/voice` loads `libsodium-wrappers`, `@snazzah/davey` (DAVE end-to-end encryption) and `opusscript` itself; the connector carries them without importing them. Whether receive, decode and send work against a real guild is checked by a first run: one bot in the channel, a human speaks and `speech.heard` appears with `source: discord`, a line is spoken and heard, and killing and restarting the connector rejoins with ears and mouth running throughout.
2. **Undeafened voice state.** Confirm in a real channel that the single connection both hears and speaks.

## References

Files in this segment:

- `services/connector-discord/src/*` (the Discord connector), `services/connector-discord/test/*.test.ts`
- the connector client library: `@cohost/bus` (`connector.ts`, `registrar.ts`, `frames.ts`, `Bus.publishFrame`, `Bus.tailAudio`, the registration calls), with no Rust copy of the frame codec, tag grammar, constants or audio stream naming in `crates/cohost-bus` until a Rust connector needs one ([event-bus Wire conventions](../event-bus/event-bus-design.md#wire-conventions))

Other segments (arrow shows direction):

- connections -> [event-bus](../event-bus/event-bus-design.md): uses the bus prefix (BUS-STREAM-008) for its keys and streams and publishes its heartbeat on the health stream; publishes no domain event.
- connections -> [shared-runtime](../shared-runtime/shared-runtime-design.md): `runService`, `startIdle`, `createDiscordVoiceSession` (the only user), `resample`, `retryWithBackoff`.
- connections -> [config](../config/config-design.md): `loadConfig` (`connections.discord.*`), `env()`.
- connections -> [control-plane](../control-plane/control-plane-design.md): heartbeat contract; manifest unit `connector-discord`.
- connections -> [deployment](../deployment/deployment-design.md): Compose service `connector-discord`, profile `discord`.
- connections -> [control-plane](../control-plane/control-plane-design.md): the Discord connector runs when `connections.discord.enabled` is true, its token is set and its guild and voice channel are named (CTRL-STACK-026); ears' `discord` source and mouth's `discord` output count as met only while it does (CTRL-STACK-027, CTRL-STACK-028).
- ears -> connections: consumes `audio.in.<source>`; reads registrations ([ears](../ears/ears-design.md)).
- mouth -> connections: writes `audio.out.<sink>`; reads registrations ([mouth](../mouth/mouth-design.md)).
- connections <- [ears](../ears/ears-design.md#desktop-audio): the desktop capture helper becomes a connector.

External: discord.js 14, `@discordjs/voice`, `prism-media` (Opus decode), Redis Streams.

CONN specs: [connections-specs.md](./connections-specs.md).
