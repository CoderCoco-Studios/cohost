---
parent: dashboard
prefix: DASH-SAY
---

# dashboard/say

Describes the intended design of the dashboard's say leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [say-specs.md](say-specs.md). Parent: the [dashboard](../dashboard-design.md) sub-HLD, which holds what the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The say leaf is how an operator line reaches the stream and how the dashboard's pages play it. An operator line goes through the co-host's real code and nothing else: the dashboard publishes `control {cmd: "say"}`, cortex speaks it as a `brain.say`, voice synthesizes it, and the sinks play it. The dashboard never synthesizes or plays a line by another path, so what the operator tests is what the stream hears. A dashboard page is itself one of those sinks: the full page with audio on and the sink view an OBS Browser Source loads at `/?sink=1` play the co-host's voice and report `voice.playing` and `voice.done` back, which puts the voice on stream without virtual audio cables.

The Mouth lab that sends a line is the [body](../body/body-design.md) leaf's; the `/sink` and `/audio/*` routes the page uses are the [server](../server/server-design.md) leaf's. The shared model is the [dashboard](../dashboard-design.md) sub-HLD's.

## The say path

An operator line goes through the co-host's real code and nothing else: the dashboard publishes `control {cmd: "say"}`, cortex speaks it as a `brain.say`, voice synthesizes it, and the sinks play it. The dashboard never synthesizes or plays a line by another path, so what the operator tests is what the stream hears. This section is the dashboard's side of that contract; what the other segments must do for it is listed under Depends on, below, and each such item shows as Needs backend in the Mouth lab's Wiring list until its segment builds it. The Mouth lab offers Preview only once its dependencies exist, and shows the per-line voice and speed disabled with a "Needs backend" note until then ([The Body page](../body/body-design.md#the-body-page), Labs).

- **Line id.** The page mints the line id, a random UUID version 4, and registers it in its timeline store before it sends `POST /control {cmd: "say", id, text, route?, voice?, speed?, preview?}`, so an event of the line that arrives on `/ws` before the HTTP answer already matches. The dashboard checks that `id` is a UUID version 4 and answers `400` with nothing published when it is missing or malformed; otherwise it publishes the `control` with the `id` unchanged (event-bus BUS-EVT-062) and answers `202 {id}`. Cortex publishes the line's `brain.say` under that id (cortex CTX-THINK-CTRL-008). An operator line is one `brain.say` with no `brain.clause` and one `voice.utterance` with `seq` 0 (cortex CTX-THINK-CTRL-006; voice VOICE-UTT-001, VOICE-SYN-004), whose `voice.playing`, `voice.failed`, `voice.done` and any `voice.stop` carry the same id.
- **Per-line overrides.** `voice` (a voice name or blend, as the `voice` setting takes) and `speed` (0.25 to 4, the range of `voice.speed`) apply to this line only and change no setting; absent, the saved settings apply.
- **Preview.** A preview is a say with `preview: true`; the Mouth lab sends it from Preview in this tab. The dashboard publishes it with `route: ["dashboard"]`, setting that route when the body has none. The route names no mouth output, so mouth queues it on no output and publishes nothing for it (Depends on), and among dashboard pages only the page that minted its id plays it (Playback on the page, below); the sink view (`?sink=1`), which is what an OBS Browser Source shows, never plays one. A preview must be invisible to the stream: every part that reacts to the co-host's speech ignores a line marked `preview` (Depends on). The page posts `playing` and `done` for a preview with `preview: true`, so the `voice.playing` and `voice.done` the dashboard publishes for it carry the flag too.
- **Validation.** The id check and the say-body rules below are rejected with `400`, answered before anything is published, as DASH-SAY-SINK-005 is; schema rejections stay as DASH-SRV-HTTP-004. The say-body rules: a `say` with no non-blank `text`; a `say` with a `target` other than `cortex`; a `preview: true` with a `route` other than `["dashboard"]`; a `route` of `["dashboard"]` without `preview: true` (the dashboard pages play every line that is not a preview, so naming them selects nothing); `voice`, `speed`, `preview` or `id` on any `cmd` other than `say`. A value the event schema rejects (a `speed` out of range, a `cmd` it does not list) is a failure as in DASH-SRV-HTTP-004, like every other schema rejection of `POST /control`. Every other `cmd` is published and answered `204`.
- **Muted.** An operator line is spoken while the co-host is muted or paused, Preview and Say on stream alike (cortex CTX-THINK-CTRL-006, CTX-LINE-CTRL-010).
- **Correlation.** The id is the key of the Mouth lab's timeline and of the event flow's route highlight ([The Body page](../body/body-design.md#the-body-page)).

**Depends on (other segments).** The dashboard side above needs these changes, each specified in the segment that owns it:

| Segment | Change |
|---|---|
| event-bus | `control` gains `voice`, `speed` and `preview` for `say`; `brain.say` gains `voice`, `speed` and `preview`; `voice.utterance`, `voice.playing`, `voice.done` and `voice.failed` gain `preview`; `route` admits `dashboard` beside the mouth output ids (BUS-EVT-023 names mouth output ids only) |
| cortex | Carry `voice`, `speed` and `preview` onto the operator line's `brain.say`. For a preview: do not hold it pending (CTX-THINK-SAY-005), do not count it as someone else's line at the busy re-check (CTX-LINE-STREAM-023), publish no `speaking` `brain.status` for it, and do not end a held provisional think for it (CTX-PROV-027) |
| voice | Synthesize a line with its `voice` and `speed` when present (VOICE-SYN-002 uses the settings only); carry `preview` onto its `voice.utterance`; for a preview, publish no virtual `voice.playing` or `voice.done` when no sink claims it (VOICE-SINK-002) |
| mouth | For a `voice.utterance` marked `preview`, publish no `voice.playing` or `voice.done` (MOUTH-ROUTE-008 would publish them with `sink` `mouth`), and do not report `dashboard` as an unknown output id in the heartbeat detail (MOUTH-ROUTE-007) |
| salience | A preview `brain.say` starts no speaking cooldown and does not set the cortex state to `speaking` (SAL-BUSY-003), and a preview is never the line a barge-in interrupts |
| avatar | For a preview, set no emotion from its `brain.say` (AVATAR-BUS-002) and do not lip-sync its `voice.playing` |
| affect | Do not nudge the mood for a preview `brain.say` (AFF-IN-006) |
| working-memory | Keep a preview line out of every region's transcript |
| memory | Do not remember a preview `brain.say` as a `self` memory (MEM-EPI-WRITE-003) |
| ears | Ignore a preview's `voice.playing` and `voice.done` in the echo gate (EARS-ECHO-001) |

## Playback on the page

**Sink mode.** With the `sink` query parameter present (any value) the bundle renders the sink view only: the brand, the audio state and a one-line status. It makes no request except the `/ws` socket, `GET /audio/<id>-<seq>.wav` and `POST /sink`, because on the LAN listener every other route answers `404` (DASH-SAY-UI-011). Audio starts on without a click.

**Audio.** A live `voice.utterance` the page sees while audio is on is queued and its audio, `GET /audio/<id>-<seq>.wav`, is played one at a time in the order the utterances arrived, posting `playing` on start and `done` on end or error, each with the clause's `id` and `seq`; the clauses of a streamed line arrive in order, so they play in order, and the page plays utterances in arrival order and never waits for a clause that has not arrived, so a pause between two clauses of a line is a pause in the audio and another line's clause that arrives meanwhile plays next; utterances in the connect replay are shown and never played; an event id is handled once; turning audio on, from the header or the Mouth lab, starts a silent clip within that press so the browser's autoplay rule lets the later clips start; a refused `play()` turns audio off, drops the queued clauses of that clause's line and keeps the other utterances queued, and posts `done` for the refused clause flagged `final` only when the line was open on the page (a page that had not played the line posts nothing); turning audio off by hand empties it (DASH-SAY-UI-012 to 014, DASH-SAY-UI-022). A line is open on the page from its `voice.playing` for clause 0 (event-bus Streamed lines). When the page stops taking the clauses of a line open on it (audio switched off by hand, a refused `play()`, or the page being unloaded, where the browser lets it send), it posts a `done` flagged `final` with the `seq` of the first clause it will not play, once per such line; this ends the line on this page only. A page that had not played the line, because audio was off, it joined mid-line, or clause 0 came in the connect replay, skips all its later clauses and posts nothing: an autoplay refusal or a closed tab there does not affect the reply or the other sinks. Two pages with audio on both play every utterance and both post `voice.playing`; voice accepts that (voice segment, Sink Arbitration Protocol).
**Which lines a page plays.** Every dashboard page, the full page with audio on and the sink view (`?sink=1`) alike, plays every line that is not a preview, whatever its `route` says: `route` selects mouth outputs, and a line routed to some outputs still plays on the sink page OBS captures, as it does when it has no route. A line marked `preview` is played only by the page that minted its id, and only when that page registered the id before sending (The say path); it plays whatever the header's Audio switch says, since pressing Preview is the request to hear it here, and the page posts `playing` and `done` for it with `preview: true`. The sink view never plays a preview, and no other page does. A preview whose `voice.utterance` arrives while the page's socket is down, or only in a connect replay, is not played.

**What the page reports.** The page posts `playing` and `done` to `POST /sink` for each clause it plays, with the line's `id` and the clause's `seq`; a missing `seq`, or one that is not a non-negative integer, is answered `400` and publishes nothing (DASH-SAY-SINK-005). A `done` carries the page's optional flags onto the `voice.done` the dashboard publishes: `interrupted: true` with the `spokenText` and `unsaidText` of a clause a stop cut (DASH-SAY-SINK-006), and `final: true` when the page stops taking the clauses of a line open on it, with the `seq` of the first clause it will not play (DASH-SAY-SINK-007, DASH-SAY-UI-051); a preview's reports carry `preview: true` (DASH-SAY-SINK-008). The route itself, its gating and its `event` check are the [server](../server/server-design.md#http-surface) leaf's.

**Stop.** On any dashboard page that is playing audio (the sink view or the full page with audio on), a live `voice.stop`, from whichever service published it (never one in the connect replay) empties the queue of the lines it names (every line when it names none) and stops the clip that is playing if it belongs to one of them; for that clip the page posts `done` with `interrupted: true` and the line's `spokenText` and `unsaidText`, so cortex, avatar and ears' echo gate see the line end. The page estimates the split from the clip's `currentTime` over its duration and the texts of the clauses it received, as mouth does (clauses played, the part of the current one, then the clauses still queued as unsaid). When the stop falls between two clauses of a line the page had started, it posts the same `done` for the last clause it played. It posts nothing for the clips it dropped from the queue, and nothing for a line it never started. The page applies to a line the same open and end rules as a mouth output (event-bus Streamed lines; it reads the closing `brain.clause` from the same socket): a line is open on it from its own `voice.playing` post for clause 0, ends when the closing clause has been read and the clause `through` has finished or been passed, on a stop, on its own `final`, or after 300 s with no clause activity, and an ended line gets nothing. The page drops any later clause of a stopped line that arrives after the stop.

## Failure and edge behaviour

| Situation | Behaviour | Spec |
|---|---|---|
| The sink page loads from the LAN listener | It requests only `/ws`, `/audio/*` and `POST /sink`, plus the bundle's own files | DASH-SAY-UI-011, DASH-HOST-002 |

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Sink mode | The same bundle renders only the sink view, which makes no request but `/ws`, `/audio/*` and `POST /sink` | Hide the full UI with CSS; a separate sink page | On the LAN listener every other route is `404`; a sink that mounted the full UI would fire requests that fail, and a hidden UI would still run. One bundle keeps one build. |
| Replay into the audio sink | The page shows replayed events but never plays a replayed utterance or acts on a replayed `voice.stop`, recognising replay by the server's `replay: true` marker and de-duplicating by bus event id | Leave `voice.utterance` out of the server backfill; compare publisher `ts` with the socket-open time | Owner decision 2026-11-01: page-side keeps the feed's history intact; a clock comparison would replay old speech or drop new speech under skew. |
| A streamed line in the feed | One Co-host row per line that grows with each `brain.clause`; a cut shows as a suffix; utterance rows stay one per clause | A row per clause; a row only when the line is complete; hide `brain.clause` | The operator reads one line the co-host is saying, not fragments of it, and sees it as it is produced; a row per clause breaks a sentence across rows, and a row at the end hides the line while it is spoken. Utterance rows are audio events and stay as they are. |
| The sink page obeys `voice.stop` | The page empties its queue and stops its clip on a live stop, posting an interrupted `done` for the clip that was playing | Leave the page to play out; stop the clip without a report | Every part of the body obeys a stop (HLD, Barge-in and echo gate), and a reply of several clauses would otherwise keep playing in the browser after the person talked over it. The report is what releases ears' echo gate for a page opened on the host, which would otherwise stay shut until its entry expires. |
| Sink-mode trigger | Presence of a `sink` query parameter, any value | Read the value (`?sink=1` only) | Owner decision 2026-11-01: presence semantics are simple and the documented `?sink=1` still works. |
| Audio sink location | Browser page plays audio and reports `voice.playing` / `voice.done` | Server-side playback | An OBS Browser Source with "control audio via OBS" puts the voice on stream "with no virtual cables" (`index.ts`). |
| Autoplay refusal | The clause that could not start is reported `done` flagged `final` when its line was open on the page (and nothing when it was not), with the rest of its line dropped from the queue, audio goes back to off, and the lines still queued wait for the operator to switch audio on again (DASH-SAY-UI-012) | Clear the whole queue with no `done` | A line dropped without `done` leaves cortex and the avatar waiting on a sink that will never report; the lines behind it are still wanted once the browser allows sound. Chosen by recommendation. |
| Voice preview | A `say` with per-line `voice` and `speed`, marked `preview` and routed to the requesting tab only (The say path) | A Kokoro side-proxy: a dashboard route that asks the TTS server for a sample directly | Owner ruling 2026-11-28: a side path tests code the co-host never runs, would miss voice's clause cutting, engine selection and failures, and would only work for one engine. The real path previews exactly what the stream would hear. |
| Who mints a line id | The page, a UUID version 4 registered in its timeline before `POST /control` is sent; the dashboard checks the format and passes it through, and cortex publishes the line under it | The dashboard server mints it and answers `202 {id}`; cortex mints it and the page matches the line by its text | An id minted by the server reaches the page only with the HTTP answer, and the line's first events can arrive on `/ws` before it, so they would match nothing. A page-minted id is known before anything is sent. Matching by text fails on two equal lines. |
| Which lines the sink page plays | Every line that is not a preview, whatever its `route`; a preview only in the tab that minted it | Make the dashboard a route target that a present `route` must name | Owner ruling 2026-11-28: the OBS Browser Source on `?sink=1` is the stream's audio, and narrowing a line to some mouth outputs must not silence it. `route` keeps selecting mouth outputs only; `dashboard` in a route exists only as a preview's route, which is why the dashboard refuses it without `preview`. |
| What a preview must not touch | Every consumer of the co-host's speech ignores a line marked `preview` (The say path, Depends on) | Let a preview behave as any operator line; route it away from mouth only | Owner ruling 2026-11-28: a preview is for the operator's ears and must be invisible to the stream; without the flag the avatar would move its mouth on stream, the line would enter the transcript and memory, the mood would move, and cortex would count the co-host as speaking. |

## Open Questions & Future Decisions

None open.

## Manual verification

An emulated DOM covers behaviour, roles and names; the checks below need a real browser and are checked in the first run that opens the page, and again when the bundle's styling changes.

1. **Autoplay in a real browser.** The refusal path (DASH-SAY-UI-022) is tested against a fake `Audio`; that a real browser's autoplay policy rejects `play()` the way the fake does is confirmed in a normal tab and in an OBS Browser Source.
2. **OBS Browser Source.** `?sink=1` loads and plays in the OBS version in use: the bundle needs `<dialog>`, `:has()`, `color-mix()` and `<meter>`, and the sink view must start audio without a click.
3. **A preview stays off stream.** With an OBS Browser Source on `?sink=1` and Discord connected, Preview in this tab plays in that tab only: the sink page and Discord stay silent; the avatar neither changes emotion nor moves its mouth; the mood does not move; the line is absent from the next reply's transcript and from long-term memory; cortex reports no `speaking` status, holds nothing pending, and cuts no reply of its own as busy; voice publishes no virtual playing or done when the tab is closed before playing; and ears does not gate its listening on the preview.
4. **The say timeline.** Say on stream with Discord and the sink page both playing shows both sinks' playing and done steps; with Discord disconnected, its `voice.failed` and the fallback line appear.

## References

Files in leaf:
- `services/dashboard/src/routes.ts` (the `say` command of `POST /control` and the `/sink` route)
- `services/dashboard/ui/src/state/audio.ts`, `services/dashboard/ui/src/app/SinkView.tsx`
- `services/dashboard/ui/src/state/say.ts` (the line id and the timeline store), `services/dashboard/ui/src/screens/body/labs/SayTimeline.tsx` (the Mouth lab's What happened)
- `services/dashboard/test/say-body.test.ts`, `routes.test.ts`, and `services/dashboard/test/ui/audio.test.tsx`, `sink.test.tsx`, `feed-card.test.tsx`, `say-timeline.test.tsx`

Other segments (direction):
- cortex: speaks a `say` as a `brain.say`.
- voice: synthesizes the line; source of `/audio/<id>-<seq>.wav`, `voice.utterance` and `voice.stop`; consumer of `voice.playing` / `voice.done` with `sink: "dashboard"`.
- mouth: the outputs a line's `route` selects.
- event-bus: streamed lines (`brain.clause`) and the `preview` flag.

Browser APIs: `Audio`.
