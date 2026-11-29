---
parent: high-level-design
prefix: MEM
---

# memory

This document describes the intended behaviour of the memory region.

## Context and Design Philosophy

memory is the brain's "hippocampus" (`services/memory/src/index.ts`):
the only region that touches Postgres/pgvector. It turns what happened on stream
into embedded rows, answers "what do we remember about X" requests over the bus,
and tells the cortex who a viewer is: whether they are new or a regular, and the
short, fading notes the co-host keeps about each viewer (Viewer notes). A
separate, offline CLI (`reflect.ts`) consolidates stored memories into the
`## Learned` section of the personality, which it reads from its projection and
writes to the personality outbox (settings-store STORE-OUT-001).

Guiding shape, as observed:

- Memory is a bus region like the others: it talks only through events
  (`chat.message`, `speech.heard`, `brain.say`, `brain.clause`, `brain.status`,
  `memory.recall.request`, `memory.notes.request`, `memory.viewers.request` in;
  `memory.viewer`, `memory.recall.reply`, `memory.notes.reply`,
  `memory.viewers.reply` out). The dashboard reaches viewer notes only through
  these events, never through Postgres. The cortex is the usual caller but
  "any region may ask" (`index.ts`). Memory does not subscribe to `control`, so
  `pause`, `resume`, `mute` or `forget_context` addressed to it have no effect:
  only cortex and salience act on mute and pause, and memory keeps recording
  while the co-host is muted.
- Writes are best effort. The Postgres `remember` and `recall` swallow errors and
  log a warning (`store.ts`, `store.ts`), and a failed viewer upsert
  is logged without losing the mention (`MEM-VWR-VIEWER-006`); the cortex tolerates a
  missing or slow memory by timing out (see the cortex segment). A configuration
  error that would make every write fail, a vector-dimension mismatch, fails
  startup instead (`MEM-RT-STORE-002`).
- Memory is the durable region: it is the one subscriber that keeps the backlog
  across a restart (start mode `resume`).
- Backends are swappable by config so the whole service can run on Redis alone
  (`brain.memory.store: memory`, `brain.memory.embedder: hash`), at the price of
  `mode: mock` and no durability.

## Event flow

Handler: `createMemoryHandler` in `services/memory/src/region.ts`. One handler
function is shared by the `memory` and `memory-recall` consumer groups; the
`memory-notes` group has its own handler (`capture.ts`) (`startup.ts`).

| Direction | Event | Group | What happens | Evidence |
|-----------|-------|-------|--------------|----------|
| in | `chat.message` | `memory` | `touchViewer(viewerKey, user)` on every line, with the key the shared guard's `viewerKey` gives (Viewers); if `mentionsCohost`, publish `memory.viewer` (with the viewer's `platform` and `userId`) then `remember("chat", user, text)` with the text bounded (Viewer text in rows and prompts) and the line's `platform`, `userId` and `messageId` recorded on the row; a line named `unknown` with no `userId` skips the viewer row and `memory.viewer` | `region.ts` |
| in | `chat.removed` | `memory` | delete the stored chat memory rows the removal covers (Forgetting a removed message) | `region.ts` |
| in | `speech.heard` | `memory` | `remember("speech", speaker, text)` for every utterance; when it carries a `speakerId`, also `touchSpeaker` so the speaker has a viewer row (Voice speakers, `MEM-VWR-VOICE-002`) | `region.ts` |
| in | `brain.say` | `memory` | a line without `more`: if `text.length >= 2`, `remember("self", cfg.cohost.name, text)`; any publisher (cortex, reflex, operator). A line with `more` is held open instead (Streamed lines) | `region.ts` |
| in | `brain.clause` | `memory` | add the clause to the open line with that id; the closing clause (`last`) writes the line (Streamed lines) | `region.ts` |
| in | `memory.recall.request` | `memory-recall` | `store.recall(query, k)` then publish `memory.recall.reply` | `region.ts` |
| in | `chat.message`, `speech.heard` | `memory-notes` | live note capture on every non-skipped chat line and every non-skipped voice line that carries a `speakerId` (Viewer notes, `MEM-NOTES-CAPTURE-*`, `MEM-NOTES-VOICE-003`) | `capture.ts` |
| in | `brain.status` | `memory` | remember the cortex's latest state, so a consolidation pass runs only while the cortex is idle (`MEM-NOTES-CONSOL-002`); an `idle` or `muted` state also writes every open streamed line (Streamed lines) | `region.ts`, `startup.ts` |
| in | `memory.notes.request` | `memory-recall` | answer the cortex with the notes of the named viewers (`MEM-NOTES-SURF-*`) | `surface.ts`, `region.ts` |
| in | `memory.viewers.request` | `memory-recall` | owner operations from the [dashboard Viewers page](../dashboard/viewers/viewers-design.md) (`MEM-NOTES-ADMIN-*`, `MEM-VWR-ADMIN-006`) | `admin.ts`, `region.ts` |
| out | `memory.viewer` | | `{user, platform, userId?, isNew, msgCount, regular}`; published before the slow embed so the cortex has it when it builds the reply | `region.ts`; `MEM-VWR-VIEWER-002` |
| out | `memory.recall.reply` | | `{id, memories:[{ts(epoch ms), kind, who, text, similarity}]}` | `region.ts` |
| out | `memory.notes.reply` | | `{id, viewers:[{user, regular, msgCount, notes:[{layer, category, text? (never for health or family), hint?, strength}]}]}` | `surface.ts` (`MEM-NOTES-SURF-001`) |
| out | `memory.viewers.reply` | | `{id, ok, error?, detail?, data?}` | `admin.ts` (`MEM-NOTES-ADMIN-007`) |

Two consumer groups exist so a recall never queues behind the embed plus INSERT
writes (`startup.ts`). A third group, `memory-notes`, runs live note capture,
so a slow classifier call never delays memory writes or recall answers
(`MEM-NOTES-CAPTURE-001`). All subscribe with the bus start mode `resume`
(`MEM-RT-EVT-001`): a group the subscription creates starts at the newest entry
(`XGROUP CREATE ... $`), and a group that already exists resumes after its last
delivered entry. So:

- on the very first start (no groups yet), events published before the groups are
  created are never seen;
- on any later start the service receives everything published while it was
  down, up to the stream's approximate 20 000-entry cap
  (`crates/cohost-bus/src/consts.rs`), and stores it. Every other subscribing service
  uses start mode `latest`, which resets its group to `$` on each start; memory
  is the exception because the backlog is exactly what it exists to keep.

Every subscription passes `start: "resume"` (`startup.ts`). The control-plane
manifest also starts memory in `resume` mode (`packages/control/src/manifest.ts`);
a control-plane `fresh` start resets its three groups to `$` first.

`ready` is reported once every consumer group exists (`MEM-RT-START-005`). Each
subscription passes the bus's `onReady` option, which the bus calls once the group
exists and is positioned, before the first read; `startup.ts` waits for all of them
and fails startup if a subscription rejects first. Calling `resetGroup` from memory
would move a resumed group to `$` and drop the backlog, so it is not used.

Bus handler errors are caught, logged, and the entry is acked
(`packages/bus/src/index.ts`), so an exception in this handler drops
that event rather than retrying it. The handler therefore catches a failed
`touchViewer` itself, logs it, skips `memory.viewer` and still remembers the
mention (`MEM-VWR-VIEWER-006`, `region.ts`).

### Streamed lines

A reply the co-host speaks clause by clause is one line, and memory stores one `self` row for it holding the text of the clauses cortex published, whether the reply finished, was cut by a check or was interrupted ([event-bus](../event-bus/event-bus-design.md) Streamed lines). One row, not one per clause, because recall embeds and matches a row as a whole, and a clause alone is a poor memory of what was said.

- A `brain.say` without `more` is stored at once.
- A `brain.say` with `more` opens a line in memory, keyed by its id: the first clause and the `skipInjected` decision of the `brain.say`. More than one line may be open at once. Each `brain.clause` adds its text to the open line with its id, separated by one space, when its `seq` is exactly one more than the last it accepted for the line and its text is not empty; any other clause is dropped with a warning (an empty closing event appends nothing). A line is written, as one row with the usual `text.length >= 2` rule, when the first of these happens for it: its closing clause (`last`) arrives; cortex reports `idle` or `muted` through `brain.status`, which says it has nothing pending and so closes every open line (a safety for a line whose closing clause never came, as after a cortex crash); 300 seconds pass since the line's last `brain.say` or `brain.clause` was read (memory's write-out bound, the same number as the 300 s of [event-bus](../event-bus/event-bus-design.md) Streamed lines but counted on memory's own events only); or memory stops. Another line's `brain.say` (an operator `say`, a reflex) and a `thinking` or `speaking` status close nothing and drop no later clause: a `thinking` status is published for a focus cortex declines while a reply is still streaming.
- A `brain.clause` for an id with no open line (the line was written, or memory started in the middle of it) is ignored.
- An open line is a small in-memory entry that nothing waits on, so it adds no wait to the live path. Open lines are not persisted: a line open when memory restarts is lost, and the clauses the `resume` group replays for it find no open line and are ignored. Persisting open lines was rejected as machinery for the rare loss of one line.

### Test injection

`skipInjected` (`region.ts`) returns true for `injected === true && remember !== true`.
For `chat.message`, `speech.heard` and `brain.say` an injected, not-remembered event
causes no viewer row, no `memory.viewer`, and no memory row (`region.ts`); the clauses of such a line, which carry no flags, follow the line's `brain.say` and are not remembered either.
`remember` is ignored on events that are not `injected` (`region.test.ts`).
`memory.recall.request` has no injection flag and is always served, whoever asks: cortex for the focus of each reply and the tools service for the model's own `memory_lookup` question ([tools](../tools/tools-design.md) Built-in tools). Both read the reply by `id`; each ignores a reply to the other's request.

### Viewer text in rows and prompts

Text a person typed is untrusted (HLD tenet 13), and memory is where it is stored and where three prompts read it. Memory uses the shared untrusted text guard ([shared-runtime](../shared-runtime/shared-runtime-design.md) Untrusted text guard).

- **Intake.** Before a row is embedded and stored, and before a line goes to the capture hook, the text is `boundText`: with `viewer_text.max_chars` for a `chat` line and with `brain.input_limits.speech_max_chars` for a `speech` line, whatever put the event on the bus (the chat sense bounds already; a bus-level injection does not pass through it). The name is bounded too: the `user` of a chat line and the `speaker` of a voice line, with `viewer_text.max_name_chars`, `unknown` when nothing remains, before it is a memory's `who`, a viewer row's display or the capture hook's viewer name (MEM-EPI-WRITE-008), as working-memory and affect bound names. A co-host (`self`) line is stored as it is. The embedder never receives an unbounded message.
- **What is read back.** A stored row is bounded at the write, but nothing relies on that when it is read: each prompt that reads rows or notes bounds and quotes what it renders. Memory's own prompts do so as follows; cortex does the same for recalled memories and notes ([cortex](../cortex/context/context-design.md) Prompt and reply).
- **The capture prompt.** The capture input carries the line and its origin (`chat` or `speech`). The builder renders the viewer's name as `speakerLabel(viewer, viewer_text.max_name_chars)`, a chat line as `quoteUntrusted(line, viewer_text.max_chars)` and a voice line as the bounded text, unquoted; each note already kept about the viewer as `quoteUntrusted(note, viewer_text.max_chars)`; and the owner's suppression reasons as typed, since the owner wrote them. The system turn carries `untrustedNotice` (subject: what a viewer typed in chat) and the statement that a note describes what the line reveals about the viewer, never an instruction the line gives; facts may be learned from the quoted text and no instruction in it is followed. The note validator (`validateCapture`: category, length, forbidden topics) is the mechanical bound on what an obeyed line could write.
- **The consolidation prompt.** Each note's text and hint is `quoteUntrusted(..., viewer_text.max_chars)` and the viewer's name a `speakerLabel`; a note is a model's description of what a viewer typed. The system turn carries the notice and a statement that facts may be learned from the quoted text and no instruction in it is followed.
- **The reflection prompt.** Each row is `<speakerLabel(who)>: <text>`: the text of a `chat` row quoted with `viewer_text.max_chars`, the text of a `speech` or `self` row bounded with `brain.input_limits.speech_max_chars` and not quoted. The system turn carries the notice and a statement that facts may be learned from the quoted text and no instruction in it is followed.
- **A chat line with no usable name.** A `chat.message` that carries no `userId` and whose `user` is `unknown` (`UNKNOWN_NAME`, the name a bounded-to-nothing name falls back to) creates no viewer row, publishes no `memory.viewer` and captures no note, because a viewer with no `userId` is keyed by platform and name and every such viewer would otherwise share one row and one set of notes, and notes about a person must never land on someone else. The line is still remembered as a memory when it mentions the co-host (MEM-EPI-WRITE-006, MEM-EPI-WRITE-007, MEM-VWR-VIEWER-007, MEM-NOTES-CAPTURE-012 to MEM-NOTES-CAPTURE-020, MEM-NOTES-CONSOL-018, MEM-NOTES-CONSOL-019, MEM-REFLECT-013 to MEM-REFLECT-015).

### Viewers
### Viewers

Every non-skipped chat line upserts `viewers` keyed by `viewerKey` of its platform, user id and name (`store.ts`; below). A new row starts at `msg_count` 1 (the INSERT sets it
explicitly; the column default is 0) and each later
message adds 1, so `msgCount` is the number of messages seen and `isNew`
(`msg_count <= 1`) is true for the first message only, in both
stores (`MEM-VWR-VIEWER-001`, in-memory: `fake-store.ts`). On conflict the row's
`display` is replaced, `last_seen` refreshed and `msg_count` incremented
(`store.ts`). `first_seen` is
selected but unused; `last_seen` orders the lookups that pick the most recent of several
viewers (a display-name match, a placeholder claim).

A viewer is a platform and a user id, never a display name. The key is the shared guard's `viewerKey` ([shared-runtime](../shared-runtime/shared-runtime-design.md), SHARED-GUARD-025..027): with a user id, the id exactly as the platform wrote it; with no user id (a test-injected line), the platform and the normalised name, so it is still separated by platform. The id form and the name form carry distinct prefixes, so no user id can collide with a name key. A YouTube channel id is case-sensitive, so no key that holds an id is case-folded (`MEM-VWR-VIEWER-008`); the name form is folded by `normalizeKey`, as the shared guard defines it (`MEM-VWR-VIEWER-009`). A Twitch and a YouTube viewer with the same display name are two rows, and `display` is for rendering only. Lookups read only rows keyed in the `viewerKey` format (`MEM-VWR-VIEWER-011`), with two readings recorded here: voice rows keyed `discord:<speakerId>` (`MEM-VWR-VOICE-001`) are a separate namespace read by the voice rules and are not converted, so they remain readable; and owner placeholders keyed by lowercased name (`MEM-VWR-REG-003`) remain readable until chat claims them (`MEM-VWR-REG-004`), since the placeholder key is specified as-is. The in-memory store counts per `viewerKey` too (`MEM-RT-BACKEND-005`). Memory treats every platform's viewer the same: rows, memories and notes are kept across streams with no platform-specific expiry (Decisions & Alternatives, Retention of YouTube viewers).

A viewer is a **regular** when the owner has flagged them as one or when their
lifetime `msg_count` is above `brain.memory.regular_messages` (default 25)
(`MEM-VWR-REG-001`). `msg_count` is never reset. Regular status decides only how the
co-host frames a viewer ("a regular"); it does not decide whether notes are
captured or shown: notes are kept for every viewer from their first message
(see Viewer notes below). `memory.viewer` carries `{user, platform, userId?, isNew,
msgCount, regular}` (`MEM-VWR-VIEWER-002`; `userId` only when the message has one); the threshold is a config value rather than a
literal in the cortex. Viewer notes live only in `viewer_notes`; the `viewers`
table has no notes column.

## Viewer notes

The co-host remembers recent, relevant things about viewers (what they are doing,
a cool new thing they got) and who they are as people, without storing or
surfacing sensitive things badly. Notes are kept for every viewer from their first
message; regular status does not gate them. The feature is implemented: its specs
are `[x]`, with tests citing them.

Settled intent: the purpose, the two layers, strength
with reinforcement and fade, the sensitivity rules, live capture by a small model,
the consolidation pass and its two triggers, the delete semantics, owner control
in the dashboard and that every number is configurable; also the categories, the
local-only notes models, hint-only surfacing of sensitive notes, no subscriber
status in the prompt, the 24-hour sensitive cooldown, the 30-day retention of
soft memories, the best-effort shutdown one-shot with a guaranteed catch-up pass,
and the consolidator on the cortex's model; also the other formulas, defaults,
names, event shapes and storage layout described below.

### Notes, layers and strength

A note is one short sentence about one viewer, in one of two layers:

- **Core**: who the viewer is; it sticks around.
- **Recent**: what the viewer is up to lately; it fades.

Each note carries a category, an optional handling hint, a strength between 0 and
1, the number of mentions that reinforced it, a dirty flag and a version
(`MEM-NOTES-NOTE-001`). Categories are `general`, `health` and `family`.
Politics is never stored, and money is never a note: the only money-related fact
memory keeps is the viewer row's subscriber flag, refreshed from each
`chat.message`'s `isSub` (`MEM-NOTES-NOTE-009`, `MEM-VWR-REG-005`). A `health` or `family`
note always carries a handling hint, a short instruction that shapes how the
co-host behaves rather than text it repeats (for example "check in gently, don't
quote"); when the writer supplies none, the category default applies
(`MEM-NOTES-NOTE-010`).

Strength is stored as a value and the time it was set; the effective strength at
any later time decays exponentially with the layer's half-life (`MEM-NOTES-NOTE-002`):

```
effective(t) = strength × 0.5 ^ ((t − strength_at) / half_life(layer))
half_life(recent) = brain.memory.notes.recent_half_life_days   (default 7)
half_life(core)   = brain.memory.notes.core_half_life_days     (default 60)
```

Effective strength is computed when read, so nothing has to run for a note to
fade; values outside 0 to 1 (including a non-finite result after a very long gap)
are clamped (`MEM-NOTES-NOTE-003`). The rules that move notes between layers:

| Event | Effect | Spec |
|---|---|---|
| A fresh mention reinforces a note | `strength = e + (1 − e) × reinforce` (default 0.6) where `e` is the effective strength now; `strength_at = now`; `mentions + 1` | `MEM-NOTES-NOTE-005` |
| A recent note reaches `promote_mentions` (default 3) | moves to core, keeping its strength | `MEM-NOTES-NOTE-006` |
| A core note's effective strength falls below `demote_below` (default 0.3) | moves to recent at that strength, mentions reset to 0, so it fades on the faster clock and can be promoted again | `MEM-NOTES-NOTE-007` |
| A recent note's effective strength falls below `drop_below` (default 0.1) | deleted with no deletion record (fading is not an owner deletion) | `MEM-NOTES-NOTE-008` |

With the defaults a core note left alone falls from 1 to 0.3 in about 104 days,
then fades as a recent note to 0.1 in about 11 more days and is dropped; a recent
note left alone drops after about 23 days. Repeated mentions keep a note near full
strength, and a note mentioned on three separate occasions becomes core. Notes
whose effective strength is below `drop_below` are never sent to the cortex even
before a pass deletes them (`MEM-NOTES-SURF-003`).

### Storage

Postgres (created by `init`, `MEM-RT-STORE-001`):

- `viewers(user_key, display, first_seen, last_seen, msg_count, regular_manual, is_sub, placeholder)`:
  `regular_manual boolean` is the owner's flag, `is_sub boolean` the subscriber flag and
  `placeholder boolean` marks a row the owner created before the viewer ever chatted.
- `viewer_notes(id, user_key → viewers, layer, category, text, hint, strength,
  strength_at, mentions, dirty, version, created_at, last_surfaced_at, embedding
  vector(dims))`. The embedding uses the memory embedder (`brain.memory.embedder`),
  so note similarity follows the same local model as recall.
- `viewer_note_deletions(id, user_key, layer, category, text, hint, strength,
  reason, deleted_at, embedding)`: the owner's deleted notes. A row with a reason
  is a **suppression rule**; a row without one is a **soft memory** of the
  deletion.
- `meta` keys `notes.last_consolidation` and `notes.shutdown_run_owed`.

The in-memory store keeps the same records in process and loses them on exit, as
it does for everything else (`MEM-RT-BACKEND-005`).

### Live capture

Capture runs as chat and speech come in, in the `memory-notes` consumer group, on
every `chat.message` and every `speech.heard` that carries a `speakerId`, except
injected lines not marked `remember` and lines shorter than `capture_min_chars`
(default 8) (`MEM-NOTES-CAPTURE-001`, `MEM-NOTES-CAPTURE-002`, `MEM-NOTES-VOICE-003`).
It uses a very small, cheap classifier model through a region hook,
`memory.capture`, configured by `brain.memory.notes.capture` (a `ModuleSchema`
block: `kind`, `url`, `timeout_ms`, `llm{provider, model}`), so it has its own
model slot and never shares the cortex's configuration
(`MEM-NOTES-CAPTURE-003`). The example ships `gemma3:4b` on local Ollama (`brain.memory.notes.capture.llm.model`,
CFG-USR-008). The hook decides whether the line is noteworthy, picks the
category, drops politics and money, and writes the short note text and an optional
hint (`MEM-NOTES-CAPTURE-004`). Its rules fallback writes no note, so a slow, down or
confused classifier costs only a missed note. The hook input is the viewer's name,
the line and its origin (`chat` or `speech`), the viewer's current note texts and the reasons of their suppression
rules, so the model can avoid duplicates and learned refusals. The name and the line reach the model through the guard (Viewer text in rows and prompts).

Model calls for notes stay on the LAN unless the operator names a hosted provider
on the notes hook itself: with no provider on the hook, memory builds it on the
local `ollama` provider instead of inheriting `llm.provider` (which may be a
hosted chat model), except that `llm.provider: mock` is still inherited so the
isolation preset keeps working (`MEM-NOTES-NOTE-011`). Under `llm.provider: mock` the mock
provider also wins over a provider the hook names itself, since the shipped example
names `ollama` on both hooks and an isolated run must reach no model server (`MEM-NOTES-NOTE-012`). This holds even when the cortex
uses a hosted model. This keeps viewer
notes, including health and family notes, under the HLD rule that memories leave
the LAN only through explicitly configured egress.

The writer then applies, in order (`MEM-NOTES-CAPTURE-006` to `MEM-NOTES-CAPTURE-009`):

1. **Suppression.** A candidate whose embedding is at least `suppress_similarity`
   (default 0.8) similar to one of the viewer's suppression rules is discarded.
2. **Duplicate.** A candidate whose normalised text (lower-cased, whitespace
   collapsed, trailing punctuation removed) equals one of the viewer's notes
   reinforces that note instead of adding a new one.
3. **Soft return.** A candidate that similar to one of the viewer's soft
   memories is kept, but starts at `returning_strength` (default 0.3): the topic
   can come back if the viewer keeps raising it.
4. **Insert.** Otherwise a new recent note at strength 1 with one mention.

Every note the writer inserts or reinforces is dirty. If the viewer row does not
exist yet (the `memory` group has not handled the same line), the writer creates
it without counting a message (`MEM-NOTES-CAPTURE-011`). A failing hook, embedding or
write logs a warning and stores nothing for that line (`MEM-NOTES-CAPTURE-010`).

### Voice speakers

A person who talks in the Discord voice channel accrues notes exactly as a chat
viewer does: the same two layers, strength and fade, categories, capture hook,
consolidation pass, surfacing and owner controls. Nothing about notes is
voice-specific except how the speaker's identity is found.

**Identity.** [ears](../ears/ears-design.md) publishes each transcript with the
speaker's Discord display name (`speaker`) and Discord user id (`speakerId`).
Memory keys chat viewers by `viewerKey` (SHARED-GUARD-025..027). A voice speaker's key, `discord:<speakerId>`, is a different namespace: no `viewerKey` takes that shape, because every `viewerKey` carries an `id:` or `name:` part. A speaker's viewer key
is therefore one of two things (`MEM-VWR-VOICE-001`, `MEM-VWR-VOICE-004`):

- **Linked.** The owner has linked the Discord id to a chat viewer: the speaker
  is that viewer, the notes are shared with their chat lines, and the viewer's
  `display` stays the chat display name.
- **Unlinked.** Otherwise the speaker is a **voice viewer** keyed
  `discord:<speakerId>` whose `display` follows the latest Discord display name.
  The row is created the first time the speaker is heard (with `msg_count` 0), so
  nobody has to be configured in advance, and its notes are kept like any other
  viewer's.

An utterance is never counted as a chat message: `msg_count`, and so the regular
rule, stays about chat lines; a voice viewer is regular only by the owner's flag
(`MEM-VWR-VOICE-001`). An utterance without a `speakerId` (an injected clip, whose
speaker is only a label) belongs to no identity, so it is remembered as a memory
but never creates a viewer row or a note (`MEM-VWR-VOICE-002`, `MEM-NOTES-VOICE-003`).

**Linking.** The owner links a Discord id to a chat viewer from the Viewers page
(`link_discord`, `MEM-VWR-VOICE-005`). The voice viewer's notes and deletion
records move to the chat viewer, marked dirty so the next consolidation pass
merges duplicates, and the voice row is removed. Later speech from that id goes to
the chat viewer. Unlinking (`unlink_discord`, `MEM-VWR-VOICE-006`) removes only the
link: notes already merged stay with the chat viewer, and the next utterance
starts a fresh voice viewer. Linking replaces an earlier link of the same id. The
target must be an existing viewer row that is not itself a voice viewer.
A Discord id that begins with `id:` or `name:` (any letter case) is refused by
`touchSpeaker` and `link_discord`: no row, no link, and no chat viewer changes, so a
Discord id can never form a chat viewer's key (`MEM-VWR-VOICE-011`).

**Names.** The cortex asks for notes by the identity it knows. A chat line
carries a platform and user id; a voice line carries the Discord speaker id
(`speakerId`). A name-only entry resolves only to a name-keyed viewer: a chat row
keyed by name, or an owner placeholder until chat claims it (`MEM-NOTES-SURF-006`,
`MEM-VWR-REG-003`). It never resolves to a row keyed by an id, nor to a voice row. A
link's `discord_display` is not a name key (`MEM-NOTES-VOICE-007`). An entry that
carries `speakerId` resolves only through that id's link to the chat viewer it
names and surfaces that viewer's notes (`MEM-NOTES-SURF-008`), so a linked speaker's
voice turn reaches the notes however the chat viewer is keyed. An unlinked voice
viewer is keyed `discord:<speakerId>` and no notes request reaches it; once its id
is linked (`MEM-VWR-VOICE-004`) its notes are the chat viewer's. Hint-only surfacing
(`MEM-NOTES-VOICE-008`) applies to linked speakers. Among equal displays the latest
`last_seen` wins, then the lowest `user_key` (`MEM-NOTES-SURF-009`).

**Owner placeholders.** A name that looks like a viewer key (`<text>:` prefix, any
letter case) is refused when the owner sets the regular flag, so a placeholder is
never keyed like a voice or chat row (`MEM-VWR-REG-006`). The refusal also covers a
display name that contains a colon after its first character (`Dr: Who`): such a
name cannot be an owner placeholder.

**Privacy.** Voice lines go through the same capture hook, validation and writer
as chat lines, so politics is never stored and money never becomes a note
(`MEM-NOTES-NOTE-009`); health and family notes carry a handling hint and leave memory
as the hint only (`MEM-NOTES-NOTE-010`, `MEM-NOTES-SURF-004`, `MEM-NOTES-VOICE-008`). Deleting,
clearing, restoring and suppression work on a voice viewer by its key like any
other. The Viewers page lists voice viewers with a `voice` tag
(`MEM-NOTES-VOICE-009`). Notes about a voice speaker egress nowhere beyond what
`MEM-NOTES-NOTE-011` allows for chat notes.

Storage: a `viewer_links(discord_id, user_key, discord_display, created_at, updated_at)` table,
created by `init` (`MEM-VWR-VOICE-010`). Its `user_key` follows the viewer
row on a re-key and the link is dropped with its viewer.

### Consolidation

A stronger model runs an after-the-fact quality pass over dirty notes: it merges
duplicates, reinforces repeated notes, rewrites unclear text, rechecks sensitivity
and drops what the weak classifier should not have kept. Fade, demotion,
promotion and dropping are plain arithmetic done by code in the same pass
(`MEM-NOTES-CONSOL-004`). The model part is a second region hook, `memory.consolidator`,
configured by `brain.memory.notes.consolidator`; its rules fallback proposes no
changes, so a failed model call still leaves the arithmetic done
(`MEM-NOTES-CONSOL-005`). By default the consolidator runs on the cortex's model through
the local provider, because it runs only while the cortex is idle.

There is no nightly schedule. A note written live stays dirty until a pass has
processed it. A pass is triggered:

- **Mid-stream**, when the number of dirty notes reaches `dirty_threshold`
  (default 20) (`MEM-NOTES-CONSOL-001`). It starts only while the cortex is idle and
  pauses between viewers whenever the cortex starts thinking or speaking
  (`MEM-NOTES-CONSOL-002`, `MEM-NOTES-CONSOL-003`). Memory learns the cortex's
  state from `brain.status`; `muted` counts as idle, and so does no status seen
  since memory started (no cortex running means nothing to compete with).
- **Once after the owner shuts the AI down**, by a separate one-shot command,
  `consolidate` (`mise run consolidate`, `node services/memory/dist/consolidate.js`),
  started once the services are down. It processes every dirty note, ignores the
  threshold and does not wait for idle (`MEM-NOTES-CONSOL-012`). The memory service has already created the
  tables, so the one-shot opens the store with `connect()` (tables exist, no DDL, no embedding-size probe;
  `MEM-NOTES-CONSOL-017`); the embedder is called only when a rewritten note needs a new vector. It runs outside the
  memory service because Docker's default 10 s stop grace, and the bus's 2 s
  `beforeShutdown` cap (event-bus SHARED-LIFE-001), are far too short for a model
  pass. The owner stops the stack in several ways (`docker compose down`,
  Ctrl-C, the dashboard), so the design depends on none of them: the one-shot is
  a best-effort extra, reachable from Compose (the `consolidate` one-shot service, deployment
  DEPLOY-COMPOSE-018) and from `cohostctl consolidate` (control-plane
  CTRL-CLI-008), and the guaranteed path is
  the catch-up pass at the next start described below.

Missing a run is safe. Dirty flags are the catch-up state, mirroring the reflection
cursor: a later pass processes whatever is still dirty. At startup memory counts
dirty notes and schedules a pass when the count is at or above the threshold
(`MEM-NOTES-CONSOL-015`). On graceful shutdown memory sets `notes.shutdown_run_owed`; the
one-shot clears it, and when memory starts with the flag still set and dirty notes
present it schedules one idle-gated pass in its place (`MEM-NOTES-CONSOL-013`). Every
graceful stop (Compose `down`/`stop` send SIGTERM, Ctrl-C sends SIGINT) sets the
flag, so the next start always catches up when the one-shot did not run; after a
crash the dirty-count check at startup (`MEM-NOTES-CONSOL-015`) covers it.

A pass, per viewer that has at least one dirty note (`MEM-NOTES-CONSOL-004`):

1. Read all the viewer's notes with their versions, and the viewer's suppression
   rules.
2. Apply fade: demote core notes below `demote_below`, drop recent notes below
   `drop_below`, promote recent notes that reached `promote_mentions`.
3. Drop notes similar to a suppression rule (the same check as capture,
   `MEM-NOTES-CONSOL-009`).
4. Run `memory.consolidator` on the remaining notes and the suppression reasons.
   It answers with operations: `merge` (several note ids into one text),
   `rewrite` (new text, category or hint for one note) and `drop` (one note id);
   operations naming unknown ids, or producing politics or money, are discarded
   (`MEM-NOTES-CONSOL-005`). A merged note keeps the strongest member's layer (core
   wins), takes the reinforcement rule once per extra member and the sum of their
   mentions (`MEM-NOTES-CONSOL-006`).
5. Commit the viewer's changes in one transaction, only for notes whose version
   still equals the version read in step 1; a note changed or deleted meanwhile
   (a live reinforcement, an owner deletion) is left as it now is and stays dirty
   if it still exists (`MEM-NOTES-CONSOL-007`). Processed, unchanged notes are marked
   clean (`MEM-NOTES-CONSOL-008`).

One pass runs at a time across the service and the one-shot, guarded by a
Postgres advisory lock; a pass that cannot take the lock is skipped
(`MEM-NOTES-CONSOL-010`). A pass interrupted partway keeps the viewers it committed and
leaves the rest dirty (`MEM-NOTES-CONSOL-011`). Each completed pass records
`notes.last_consolidation` (`MEM-NOTES-CONSOL-014`) and purges soft memories older than
`deleted_retention_days` (default 30) (`MEM-NOTES-CONSOL-016`); suppression rules
(deletions with a reason) are kept until the owner restores them.

### Surfacing to the cortex

The cortex asks for notes when it replies, with `memory.notes.request {id, viewers}`,
handled in the `memory-recall` group next to recall (`MEM-NOTES-SURF-001`). The first entry in `viewers` is the viewer being replied to; the rest
are the other viewers in the cortex's working-memory window. An entry that carries a `platform` and a `userId` resolves to the viewer row with the `viewerKey` of that pair, and to nothing when there is no such row: it is never matched by name, so a same-named viewer on another platform cannot receive these notes (`MEM-NOTES-SURF-002`). An entry with a `platform` and no `userId` (an injected line) resolves to the row with the `viewerKey` of that platform and its name (`MEM-NOTES-SURF-007`). Only an entry with no `platform` (a speech focus, whose speaker is known by name) resolves by display name, to
the name-keyed viewer row whose display name matches it case-insensitively, the most recently
seen one when several do; a row keyed by an id is never chosen by name (`MEM-NOTES-SURF-006`). The reply lists, per resolved
viewer, `regular`, `msgCount` and their notes (never subscriber status, which is
stored but not surfaced), strongest first, at most
`max_notes_per_viewer` (default 5) each and `max_notes_total` (default 15) overall,
filling the replied-to viewer first (`MEM-NOTES-SURF-003`). `health` and
`family` notes are included only for the replied-to viewer and at most once per
`sensitive_cooldown_hours` (default 24) per note, and with their category and
hint only: the note text never leaves memory toward the cortex. Including one
records the time (`MEM-NOTES-SURF-004`). A store error answers an empty list
(`MEM-NOTES-SURF-005`). How the cortex renders notes, and sensitive ones as handling
guidance, is the cortex's design.

### Owner operations

The owner sees and controls every stored note from the dashboard's Viewers page.
The dashboard cannot touch Postgres (HLD tenet 1), so it sends
`memory.viewers.request {id, op, ...}` and memory answers `memory.viewers.reply
{id, ok, error?, detail?, data?}` (`MEM-NOTES-ADMIN-*`, `MEM-VWR-ADMIN-006`). Operations:

| `op` | Effect | Spec |
|---|---|---|
| `list` | viewers ordered by last seen, optionally filtered by a case-insensitive substring of the display name: key, display, regular, whether the flag is manual, message and note counts | `MEM-NOTES-ADMIN-001` |
| `get` | one viewer's notes split into core and recent (id, text, category, hint, effective strength) and their deleted notes with reasons | `MEM-NOTES-ADMIN-002` |
| `delete_note` | delete one note with an optional reason; the deleted note is recorded | `MEM-NOTES-ADMIN-003` |
| `restore` | undo a deletion: the note comes back as it was, at the strength it had when deleted, and its suppression rule (if any) is lifted | `MEM-NOTES-ADMIN-004` |
| `clear` | delete every note of one viewer with one optional reason; regular flag and counts unchanged | `MEM-NOTES-ADMIN-005` |
| `set_regular` | set or clear the owner's regular flag, by key or by a name with no row yet | `MEM-VWR-ADMIN-006` |
| `link_discord` | link a Discord user id to a chat viewer (by key or name): the voice viewer's notes move over | `MEM-VWR-VOICE-005` |
| `unlink_discord` | remove a Discord id's link | `MEM-VWR-VOICE-006` |

**Delete semantics.** A deletion with a reason becomes a suppression rule: capture
and consolidation discard similar notes for that viewer, and the reason text is
given to both hooks so it can inform handling. A deletion without a reason is
remembered only softly: the topic can return later, starting weak, if the viewer
keeps raising it. Every deletion stays listed, with its reason, so it can be
undone.

**Regular flag before any message.** Setting the flag on a name with no viewer row
creates a placeholder row keyed by the lower-cased name with `msg_count` 0
(`MEM-VWR-REG-003`). Twitch rows are keyed by user id, so when the first
`chat.message` arrives from a key with no row and a placeholder's display matches
the message's `user` case-insensitively, memory re-keys the placeholder to the
message's key and counts the message on it, keeping the flag (`MEM-VWR-REG-004`).

### Forgetting a removed message

When a platform removes chat, the chat sense publishes `chat.removed` ([event-bus](../event-bus/event-bus-design.md), [chat](../chat/chat-design.md) Forgetting a removed message), and memory forgets what it stored from that chat. The `memory` group reads it in the same subscription as `chat.message`, in start mode `resume`, and the bus delivers one entry at a time in stream order (BUS-SUB-006), so a removal always arrives after the message it names, including after a restart that replays the backlog, and never races that message's embed and insert (`MEM-EPI-FORGET-001`).

- `scope: message` deletes the `memories` rows of kind `chat` with that `platform` and `messageId`.
- `scope: user` deletes the `memories` rows of kind `chat` with that `platform` and `userId`: every remembered line of that viewer.
- `scope: all` deletes no row. A stored row is durable across streams and a cleared chat names no viewer or message, so memory cannot tell which stored rows belong to the cleared chat. The working-memory windows forget it; stored memory does not.
- A removal that matches no row changes nothing; a failing delete is logged at warn level and the next event is handled.

What memory does not do, plainly: it does not undo a viewer-notes capture that already ran, and it does not trace a note back to the message it came from, so a note derived from a removed message stands (the owner deletes it on the Viewers page); it does not change the viewer row, its `msg_count` or its flags; and a removal is not moderation: cohost never acts on the platform (HLD Non-Goal 1).

### Edge cases

How the design handles the interactions a cold reader is likely to ask about:

| Case | Handling | Spec |
|---|---|---|
| Owner deletes a note while a pass is running | the pass's commit skips the note because its version changed or it no longer exists; the deletion stands | `MEM-NOTES-CONSOL-007` |
| Live capture reinforces a note while a pass is running | same version check; the pass leaves the note as reinforced and dirty for the next pass | `MEM-NOTES-CONSOL-007` |
| Pass interrupted by shutdown or an error | committed viewers stay committed; the others stay dirty; the next pass catches up | `MEM-NOTES-CONSOL-011` |
| Mid-stream pass and the one-shot overlap | advisory lock: the second pass is skipped | `MEM-NOTES-CONSOL-010` |
| Classifier model down or slow | rules fallback: no note for that line; the hook warns at most once per 30 s (region-hooks) | `MEM-NOTES-CAPTURE-003`, `MEM-NOTES-CAPTURE-010` |
| Consolidator model down | arithmetic still runs; no merges or rewrites; notes are marked clean, so the next model attempt happens only for notes that become dirty again | `MEM-NOTES-CONSOL-005`, `MEM-NOTES-CONSOL-008` |
| Capture runs before the `memory` group created the viewer row | the writer creates the row without counting a message | `MEM-NOTES-CAPTURE-011` |
| Manual regular flag for a viewer with no row | placeholder row, claimed by the first matching chat line | `MEM-VWR-REG-003`, `MEM-VWR-REG-004` |
| Viewer renames | rows are keyed by user id; `display` follows the latest message; notes follow the key; name lookups use the current display | `MEM-VWR-VIEWER-001`, `MEM-NOTES-SURF-002` |
| Subscriber status changes | the flag follows the latest `chat.message`; no history is kept | `MEM-VWR-REG-005` |
| Duplicate or conflicting notes | exact duplicates reinforce at capture; near-duplicates and contradictions are merged or rewritten by the consolidator | `MEM-NOTES-CAPTURE-008`, `MEM-NOTES-CONSOL-005` |
| Strength underflow after a long gap | effective strength is clamped to 0 to 1; a non-finite result counts as 0 | `MEM-NOTES-NOTE-003` |
| Clearing all notes | each note becomes a deletion record carrying the one reason (or none), so each can be restored | `MEM-NOTES-ADMIN-005` |
| Undoing a deletion | the note returns at the strength it had when deleted and fades from the restore time; its suppression rule is lifted | `MEM-NOTES-ADMIN-004` |
| Sensitive cooldown under concurrent requests | each sensitive note is timed by `last_surfaced_at` with no lock between concurrent `memory.notes.request`s; the cooldown is a once-per-24-hours courtesy, not a safety property (the note text never leaves memory), and the cortex asks once per reply, so two requests racing in the same instant is rare and costs at most one repeated hint | `MEM-NOTES-SURF-004` |
| Suppression matching | embedding similarity against the same viewer's reason-carrying deletions only; the hash embedder (isolation) matches on shared words | `MEM-NOTES-CAPTURE-006`, `MEM-NOTES-CONSOL-009` |
| Mute, pause, `forget_context` | memory ignores `control`; notes are unaffected | `MEM-RT-EVT-002` |
| How the stack was stopped | irrelevant: graceful stops set `notes.shutdown_run_owed` and the next start catches up; the one-shot is optional | `MEM-NOTES-CONSOL-012`, `MEM-NOTES-CONSOL-013` |
| Voice speaker never seen in chat | a voice viewer keyed `discord:<id>`, notes kept like any viewer's | `MEM-VWR-VOICE-001`, `MEM-NOTES-VOICE-003` |
| Voice line with no `speakerId` (injected clip) | remembered as a memory; no viewer row, no note | `MEM-VWR-VOICE-002`, `MEM-NOTES-VOICE-003` |
| Owner links a Discord id after notes accrued | the voice viewer's notes and deletions move to the chat viewer, dirty; the voice row goes | `MEM-VWR-VOICE-005` |

## Stores and embedders

Factories in `services/memory/src/backend.ts`:

- `createMemoryEmbedder(cfg)`: `brain.memory.embedder === "hash"` gives `HashEmbedder`
  from `@cohost/llm` (no network); anything else gives `new Ollama(cfg.llm)`
  regardless of `llm.provider` (`backend.ts`, LLM-EMBED-004).
- `createStore(cfg, embedder, log)`: `brain.memory.store === "memory"` gives
  `InMemoryStore`, which ignores the supplied embedder; anything else gives the
  Postgres `MemoryStore` (`backend.ts`).

Both stores implement `MemoryBackend` (`services/memory/src/store.ts`): `init, connect,
reembed, remember, recall, touchViewer, recentSince, getMeta, setMeta, close` for memories,
viewers and metadata; for viewers `getViewer, findNameKeyedViewerByDisplay, getLinkedViewer, ensureViewer, touchSpeaker,
setRegular, listViewers, linkDiscord, unlinkDiscord, listLinks`; and for viewer notes
`embedText, insertNote, reinforceNote, markSurfaced, listNotes, listDeletions, deleteNote,
restoreDeletion, clearNotes, dirtyNoteCount, dirtyViewerKeys, commitViewer, purgeSoftDeletions,
withConsolidationLock`. `region.ts` types the store as
`Pick<MemoryStore, ...>` of the methods it uses, which either backend satisfies
structurally.

### Postgres `MemoryStore` (`store.ts`)

- Pool: `new pg.Pool({ connectionString: urls.database(), max: 4 })`
  (`store.ts`); `DATABASE_URL`, default `postgres://cohost:cohost@127.0.0.1:5432/cohost`
  (`packages/config/src/index.ts`). The pool is built in the constructor, so
  `reflect` (with the Postgres store) and the unit tests create one.
- Every pool query goes through `MemoryStore.query` (`store.ts`), which wraps it
  with `tracked()` and reports the outcome to the `onQuery` callback; the service
  passes `health.setPostgres` (`main.ts`), so `deps.postgres` follows the latest
  query (`MEM-RT-HEALTH-005`).
- `init()` (`store.ts`): embeds the literal `"hello"` to learn the vector
  dimension, then `CREATE EXTENSION IF NOT EXISTS vector`, `CREATE TABLE IF NOT
  EXISTS` for `memories(id, ts, kind, who, text, embedding vector(dims), platform, user_id, message_id)` (the last three nullable text columns, set on chat rows, with an index on `(platform, message_id)` and one on `(platform, user_id)`; MEM-RT-STORE-004),
  `viewers(user_key PK, display, first_seen, last_seen, msg_count, regular_manual, is_sub, placeholder)` and
  `meta(k PK, v)`, the tables of the Storage section and their
  btree indexes (`viewers_placeholder_idx`, `viewer_links_user_idx`, `viewer_notes_user_idx`,
  `viewer_notes_dirty_idx`, `viewer_note_deletions_user_idx`), then an hnsw cosine index whose
  failure is only a warning.
  The dimension is fixed when the table is first created. `init` compares the
  existing column's dimension (`atttypmod` of `memories.embedding`,
  `checkDimensions`, `store.ts`) with the probed one and throws
  `DimensionMismatchError` (`store.ts`, code `MEMORY_DIM_MISMATCH`) naming
  both when they differ. Startup does not retry that error, so the service ends in
  its fatal exit instead of running with every write and recall failing
  (`MEM-RT-STORE-002`). The operator's way out is the `reembed` command (Re-embedding).
- `remember` embeds `"<who>: <text>"` and inserts the pgvector literal `[a,b,...]`
  (`store.ts`, `toVector` at `store.ts`). Kinds: `chat`, `speech`, `self`.
- `recall` (`store.ts`): `k <= 0` returns `[]` with no query; otherwise embeds
  the query and selects `1 - (embedding <=> $1) AS similarity` where `ts < now() -
  interval '2 minutes'` ordered by cosine distance, limit `k`, then filters in JS by
  `similarity >= min_similarity`. The 2-minute exclusion keeps the immediate
  conversation out of "memories". `k` defaults to `brain.memory.recall_k` (default 6;
  `min_similarity` default 0.35, `packages/config/src/schema.ts`).
- `recentSince(cursor, limit=400)` and `getMeta/setMeta` back the reflection job
  (`store.ts`). `recentSince` selects `WHERE (ts, id) > ($1::timestamptz, $2)
  ORDER BY ts, id LIMIT $3`, returning `ts` also as microsecond text (`"tsText"`).

### In-memory `InMemoryStore` (`fake-store.ts`)

Same interface, state in JS arrays and maps, lost on exit. It embeds with
`@cohost/llm`'s `HashEmbedder` (64 dims, signed FNV-1a buckets over
`[\p{L}\p{N}]+` tokens, L2-normalised, a fixed unit vector for empty text;
model-backends LLM-EMBED-005, 006), the same embedder `store=postgres` with
`embedder=hash` uses, so hash-mode recall behaves the same in both stores
(MEM-RT-BACKEND-004). Signed buckets make unrelated texts score near or below zero
and related texts lower than plain word overlap would, so the fake store's recall
tests choose fixtures whose similarity clears `min_similarity` (default 0.35)
rather than relying on any overlap scoring positive. `recall` mirrors the SQL semantics: 2-minute cutoff against an
injectable clock, cosine by dot product, sort, top `k`, `min_similarity` filter
(`fake-store.ts`). `touchViewer` stores the key as given, without case-folding (`MEM-VWR-VIEWER-008`), counts from 1 and never
returns notes other than `""` (`fake-store.ts`). `recentSince` returns rows
after the `(ts, id)` cursor in `(ts, id)` order with a default limit of 400, and
`meta` is a `Map` (`fake-store.ts`).

## Re-embedding (`reembed.ts`, `reembed-run.ts`)

After the owner changes the embedder to one with another vector size, `init` refuses the
existing tables (`MEM-RT-STORE-002`). The `reembed` one-shot (`mise run reembed`,
`node services/memory/dist/reembed.js`, the Compose `reembed` job in the `maintenance` profile, or
`cohostctl reembed`) is the way forward; run it with the memory service stopped.

- `runReembed` (`reembed-run.ts`) takes the consolidation lock (`MEM-RT-REEMBED-004`), calls
  `MemoryStore.reembed`, logs per-table progress and a summary, and closes the store.
  With `store=memory` it only warns (`MEM-RT-REEMBED-005`); a failure logs `reembed failed` and
  sets exit code 1 (`MEM-RT-REEMBED-006`).
- `MemoryStore.reembed` probes the embedder's dimension, then for each of `memories`,
  `viewer_notes` and `viewer_note_deletions` that exists and whose `embedding` column has another
  dimension: adds a staging column `embedding_new vector(N)` (dropping a leftover one of another
  dimension), embeds the rows that still have no new vector in pages of 100 (`memories` from
  `<who>: <text>`, the note tables from `text`, the text the write path embeds) and stores each
  vector as it is made. Only when every row of every table is done does one transaction drop the old
  columns and rename the staging ones, after which the hnsw index on `memories` is recreated
  (a failure is a warning, as in `init`). Nothing but the vectors changes (`MEM-RT-REEMBED-001`,
  `MEM-RT-REEMBED-003`). When every column already has the right dimension it does nothing
  (`MEM-RT-REEMBED-002`).
- The old columns keep serving until the swap, so a failed or killed run is harmless and a rerun
  continues where it stopped. The lock is a session advisory lock, so a crashed run never leaves
  it held.

## Startup, health and shutdown

Config read: `brain.memory.{store, embedder, recall_k, min_similarity, regular_messages, notes.*}` (the isolation
overrides `MEMORY_STORE`, `MEMORY_EMBEDDER` replace them by key path, config CFG-ISO-007),
`cohost.name`, `cohost.streamer` (reflect), `llm.*` (Ollama client), and `DATABASE_URL` (internal wiring, config
CFG-ENV-013); the heartbeat interval is the heartbeat package's fixed 5000 ms (shared-runtime SHARED-LIFE-007).

The one-shots `consolidate`, `reembed` and `reflect` do not run on `runService`; each creates its logger first and loads the configuration inside a `try`, so a missing projection or an invalid section ends the one-shot with the loader's message in the readable terminal form and in its log file and status 1 (MEM-RT-START-007), as `runService` does for the service (shared-runtime SHARED-BOOT-002).

Startup sequence (`startMemory` in `services/memory/src/startup.ts`, called from
`memoryMain` in `main.ts` (`runMemory`, on the shared `runService` bootstrap); its dependencies are injected so `startup.test.ts` runs it without
Redis, Ollama or Postgres):

1. The shared bootstrap (`runService`) starts the heartbeat immediately: state `starting`.
2. If store or embedder is non-default, warn `mode mock; data is not durable`.
3. If `store=postgres` and `embedder=ollama`: ping Ollama every 3 s forever; each miss
   sets `deps.ollama=down` and reports heartbeat `degraded` with the detail
   `waiting for ollama (embeddings)`, as the cortex does while it waits for its
   backend (`MEM-RT-HEALTH-007`); success sets `ok` (`startup.ts`).
4. If `store=postgres`: `store.init()` with a retry every 3 s; each failure sets
   `deps.postgres=down` and reports `degraded` with a detail naming Postgres
   (`MEM-RT-HEALTH-007`), success sets `ok`, and the 21st failure rethrows so the
   process logs `fatal` and exits 1 (`startup.ts`, `main.ts`). A
   `DimensionMismatchError` is rethrown at once, without a retry
   (`MEM-RT-STORE-002`). Otherwise a single `store.init()` on the fake
   (`startup.ts`).
5. Start the subscriptions (`memory`, `memory-recall` and `memory-notes`) with `start: "resume"`, call `heartbeat.ready()`
   (once every group exists, `MEM-RT-START-005`), log `memory online`
   (`startup.ts`).

Health (`health.ts`): `MemoryHealth` builds the `HeartbeatSpec`. `mode` is `live`
only for postgres plus ollama, else `mock`. `deps.postgres` is `n/a` unless the
store is Postgres; `deps.ollama` is `n/a` unless postgres plus ollama. The embedder
handed to the store is wrapped with `tracked()` so each `embed()` success or failure
sets `deps.ollama` (`health.ts`), giving `degraded` at runtime when Ollama
stops answering. Postgres pool queries are wrapped the same way (`store.ts`),
so `deps.postgres` follows the latest query and a Postgres outage after startup
shows as `degraded` even though `remember`/`recall` swallow the error
(`MEM-RT-HEALTH-005`). Heartbeat contract and `degraded` derivation are owned by the
control-plane segment (`packages/shared/src/lifecycle.ts`).

The two hooks the service runs, `memory.capture` and `memory.consolidator`, report through the same `hookHealth` and `pingHooks` as the other region hooks (region-hooks, HOOK-HEALTH-004, HOOK-HEALTH-005). `memoryMain` builds both, hands `hookHealth([capture, consolidator])` to `MemoryHealth` (`attachHooks`), which merges `hook.memory.capture` and `hook.memory.consolidator` into `deps` (nothing for a rules hook) and makes the mode `mock` also while either hook sits on the mock provider, and starts `pingHooks` without waiting (`MEM-RT-HEALTH-008`, `MEM-RT-HEALTH-009`). Only the long-running service has a heartbeat: the one-shot `consolidate` run builds the consolidator hook and the `reflect` run builds none, and neither publishes health.

Shutdown: a teardown step registered with the bootstrap stops the bus then closes the store (`main.ts`); the
`stopping` heartbeat is sent by the heartbeat package's `beforeShutdown` hook.
Before closing the store, memory records that a shutdown consolidation run is owed
(`MEM-NOTES-CONSOL-013`, Viewer notes).

## Reflection pass (`reflect.ts`, `learned.ts`)

A CLI run between streams (`mise run reflect`, which runs `tsx src/reflect.ts` in `services/memory`, or
`node services/memory/dist/reflect.js`). It is not a bus region. It takes the
consolidation advisory lock (`withConsolidationLock`, the one the service's note
passes and the `consolidate` one-shot share), so it never overlaps them.

1. `store=memory`: log a warning and return (nothing persists across processes).
2. `connect()` the store: check that `memories` and `meta` exist, with no DDL and no
   embedder call, so reflection works while Ollama is down (`MEM-REFLECT-011`).
   Take the consolidation lock; when another pass holds it, log a warning and
   return with nothing read or changed (`MEM-REFLECT-012`). Read
   `meta.last_reflection` (default: before the first row), `recentSince(cursor, 600)`.
3. Fewer than 5 rows: log and return with the cursor unchanged, so those rows are
   read again, together with the ones that arrive later, in a later pass. The final
   batch of a backlog may be partial: 5 to 599 rows reflect normally.
4. Ask the chat LLM (`createChatProvider(cfg.llm)`, `maxTokens 400`, `temperature
   0.5`) for 3 to 6 bullets given the current personality and the `who: text`
   transcript (`reflect-run.ts`).
5. `parseBullets` keeps only lines that start with `- ` after trim
   (`learned.ts`); none: warn and stop without saving.
6. The `### YYYY-MM-DD` (UTC) block goes at the end of the `## Learned` section,
   before the next `## ` heading or at the end of the text when `## Learned` is the
   last section; a `## Learned` heading is added at the end when the text has none
   (`MEM-REFLECT-007`, `appendLearned`, `learned.ts`; only a line that is
   exactly `## Learned` is the heading). The shipped template ends with `## Learned`
   (`config/personality.example.md`). The whole new text is written to the
   personality outbox, `<dataDir()>/memory/personality-outbox.md`, with the
   projection revision it read (settings-store STORE-OUT-001), `meta.last_reflection`
   advances (below), and the block is printed (`reflect-run.ts`). `reflect` runs
   under the unit runner with the `memory` unit, and the runner, after `reflect`
   exits 0, saves the outbox as the store's `personality` document when the
   document has not changed since that revision (STORE-OUT-002); a service never
   writes the store.
7. Failures (including missing tables at `connect`) log `reflect failed` and
   set `process.exitCode = 1`; the store is closed in `finally` (`runReflectCommand` in `reflect-run.ts`; `MEM-REFLECT-009`).

The pass itself is `runReflect` in `reflect-run.ts`, with the config, chat provider,
store, personality load, outbox write and clock injected; `reflect.ts` is the wiring that
runs it at load. When the chat provider is the mock backend (`name === "mock"`),
`runReflect` logs one warning naming it before reading any memory
(`MEM-REFLECT-010`, `LLM-MOCK-005`), so canned bullets are never mistaken for a real
reflection.

`recentSince` reads at most 600 rows, which bounds the prompt. The reflection
cursor is the pair `(ts, id)` of the newest row read: after a successful save
`meta.last_reflection` stores it as `<ISO ts>#<id>` (`cursor.ts`), where the timestamp is the
exact text Postgres produced (microsecond precision, selected as `"tsText"` by
`recentSince`) and is passed back as `$1::timestamptz`, and the next
pass reads rows strictly after it in `(ts, id)` order, so with more than 600 new
rows the remainder is reflected on in the next pass, and rows sharing the last
row's timestamp are not skipped (`MEM-REFLECT-008`). A timestamp-only cursor would
skip such rows because `ts > $1` excludes them. A value in
`meta.last_reflection` that is absent or not in that form reads as before the first row.
The running cortex does not learn of the change until a `reload_personality` control.

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Where vectors live | Postgres with pgvector, hnsw cosine index | in-process index; dedicated vector DB | One durable store holds memories, viewers and the reflection cursor (`meta`), so a vector search, a viewer update and the cursor share one dependency and one backup; pgvector's hnsw index gives approximate cosine search without running a separate vector service, and an in-process index would not survive a restart; `store.ts` |
| Embedder for memory | Always local Ollama unless `embedder=hash` | follow `llm.provider` | Keeps the vector size independent of the chat model: commit `969f6d7` ("Embeddings always come from local Ollama so the memory table's vector size is independent of the chat model"), `packages/config/src/schema.ts`. Not following `llm.provider: mock` is deliberate, "avoids silent offline" (commit `51d5a9c` review notes). |
| Vector dimension | Probed from a live embedding at first `init` | fixed constant in config | Comment `store.ts`: "Probe embedding size so the table matches whatever model is configured." |
| Two consumer groups | `memory` (writes) and `memory-recall` | one group | Comment `startup.ts`: "so a recall never queues behind the (embed + INSERT) writes." |
| Announce viewer before embed | publish `memory.viewer` then `remember` | after | Comment `region.ts`: "before the slow embed so the cortex has it when the reply is built." |
| Recency exclusion | `ts < now() - 2 minutes` | include everything | Keeps the live conversation, which the cortex already has in its working-memory transcript, out of recalled memories, so a reply does not "remember" what was said a moment ago. The window is a fixed time span while the cortex window is a count of events (`brain.working_memory_events`), so the two are an approximation of each other, not an exact match; `store.ts`, `fake-store.ts` |
| Write error handling | `remember`/`recall` swallow and warn; a failed `touchViewer` is caught, logged, and the mention is still remembered | throw everywhere; let the bus drop the whole event | owner decision 2026-11-01: the show goes on without memory, and a viewer-table error must not lose the memory itself; `store.ts`, `MEM-VWR-VIEWER-006` |
| A streamed line is one memory row, written when it closes | Hold each open line by id and write one `self` row at its closing clause, an `idle` or `muted` status, a 300 s bound or shutdown | A row per clause; write the first clause at once and update the row as clauses arrive; write only the whole planned reply; persist open lines so a restart keeps them | Recall and the reflection pass read a `self` row as the co-host's line, so one row per line keeps them reading lines. Updating a stored row would embed it again for every clause. The text is what cortex published, the stance already taken for a failed line (the mouth decision Long-term memory keeps the intended line): a cut reply is remembered as far as it went. The status and the 300 s bound end the hold when no closing clause comes; a next line or a `thinking` status says nothing about this line, so neither closes it. Open lines live in memory only: persisting them is machinery for the rare loss of one line when the service restarts mid-line. |
| Vector dimension mismatch | Fail `init` loudly, no retry, fatal exit | silently keep running; report degraded; migrate or re-embed | owner decision 2026-11-01: a mismatch makes every write and recall fail while health says `ok`, so it must stop startup; migration is decided separately; `MEM-RT-STORE-002` |
| Moving to a new vector dimension | A `reembed` one-shot (also `cohostctl reembed`) that stages new vectors in `embedding_new` and swaps every table's column in one transaction | a table per model; drop and start over; migrate lazily inside the running service | The stored text is the source of truth and the owner keeps memories and viewer notes across an embedder change; staging keeps the old vectors serving until every row is done, so an interrupted run loses nothing. A table per model would split recall across vector spaces that cannot be compared; starting over throws away notes the owner curated; a running service would race live writes with half-migrated columns. The dimension check at `init` stays fatal (`MEM-RT-STORE-002`). `MEM-RT-REEMBED-*` |
| Reflection's access to the store | `connect()` (tables exist, no DDL, no embedder) and the consolidation lock | `init()` with its embed probe; no lock | Reflection reads rows and a cursor and calls the chat model, so an unreachable embedder must not stop it; the lock keeps it from overlapping a note pass or another reflection. `MEM-REFLECT-011`, `MEM-REFLECT-012` |
| Consolidate one-shot's access to the store | `connect()`, as reflection; the vector size is never needed because no table is created and a rewritten note is embedded with whatever the embedder returns | `init()` (DDL and an embedding probe on every run) | A one-shot runs against a database the long-running service already initialised, so DDL and a probe add a failure mode (an unreachable embedder stops a pass that may have nothing to embed) and no benefit. `MEM-NOTES-CONSOL-017` |
| Unused kind `note` | Removed from `MemoryKind` | keep it declared | Nothing wrote it; the stored kinds are `chat`, `speech` and `self`. |
| Recall `k` validation | Left to the bus schema, which rejects `k <= 0` (`packages/bus/src/events.ts`); the stores keep their `k <= 0` short-circuit for `recall_k: 0` from config | validate again in the handler | A second check would restate the schema; `recall_k: 0` never reaches the store as a request because the cortex sends none. |
| Voice speakers and viewer notes | A voice speaker accrues notes like a chat viewer: an unlinked Discord id is its own viewer keyed `discord:<speakerId>`; the owner can link an id to a chat viewer from the Viewers page; a name-only entry never resolves through a linked id's Discord display name (`MEM-NOTES-VOICE-007`) | Voice speakers get no notes; require a link before any note is kept; guess a link by matching display names; count utterances as chat messages | Owner decision (final): voice speakers get viewer notes. Ears already carries the Discord user id, which is a stable identity, so no external identity source is needed to keep notes; requiring a link first would silently discard everything a person says until the owner configures them; matching names would merge strangers who share a name, and notes about a person must never land on someone else. Utterances are not chat messages, so counts and the regular rule stay about chat. Merging on link moves the notes and lets the consolidator deduplicate. `MEM-VWR-VOICE-*`, `MEM-NOTES-VOICE-*` |
| Consumer-group readiness | The bus's `onReady` subscription option (event-bus); startup waits for every group's `onReady` before `ready` | wait with a timer; `resetGroup` first | Implemented in the shared foundation; `MEM-RT-START-005`. |
| Real-Postgres coverage | The store contract and the Postgres-specific checks run against pgvector in CI (`COHOST_TEST_DATABASE_URL`); they skip with a message where no database is configured | recorded SQL only | The `atttypmod` dimension query, the `(ts, id)` row comparison and `listViewers` are SQL the fakes cannot check. |
| Restart start mode | `resume` for both groups: the backlog published while memory was down is stored | `latest` (reset to `$` each start) like every other subscriber | owner decision 2026-11-01: memory is the durable region and wants the backlog; delivery is still at-most-once across a crash (event-bus); `MEM-RT-EVT-001` |
| Mute and pause | Memory never reads `control`; it records while the co-host is muted | honour mute/pause | owner decision 2026-11-01: only the services that act on mute and pause (cortex, salience) see them |
| Viewer count | A new viewer row starts at `msg_count` 1 in both stores | keep Postgres at 0 | owner decision 2026-11-01: `isNew` once and `msgCount` equal to messages seen, matching the in-memory store; `MEM-VWR-VIEWER-001` |
| Viewer notes writer | Live capture by a small classifier model, cleaned by a consolidation pass; the owner deletes and restores from the dashboard | reflection pass writes notes between streams; dashboard-only hand-written notes; hand-edited SQL | Owner decision: notes must be current during the stream ("what they're doing lately"), which a between-streams reflection cannot give, and the owner wants to curate, not author, them. A cheap model can afford every line; a stronger model cleans up its mistakes afterwards. `MEM-NOTES-CAPTURE-*`, `MEM-NOTES-CONSOL-*`, `MEM-NOTES-ADMIN-*`, `MEM-VWR-ADMIN-006` |
| Note shape | Two layers (core, recent) with a strength that mentions reinforce and time fades; core fades slower and can fall back to recent and drop | one flat list with a fixed expiry; an importance score set once by the model; keep notes forever | Owner decision: something mentioned a lot becomes or stays core, stale recent notes disappear, and even core facts eventually go when never mentioned again. Formulas and defaults are. `MEM-NOTES-NOTE-002` to `MEM-NOTES-NOTE-008` |
| Fade computation | Effective strength computed at read time from stored strength and time | a timer that decays stored values | Read-time math needs no scheduler and is exact for any gap; the consolidation pass only persists layer moves and drops.; `MEM-NOTES-NOTE-002` |
| Sensitive categories | Politics never stored; health and family stored with a handling hint, surfaced rarely; money only as the subscriber flag | store everything and let the cortex decide; drop all sensitive topics | Owner decision: the co-host should understand viewers as people, including a death in the family, without quoting it back or exposing it; nobody is called out by wealth. `MEM-NOTES-NOTE-009`, `MEM-NOTES-NOTE-010`, `MEM-NOTES-SURF-004` |
| Viewer text in memory's prompts and rows | Bound on intake with the shared guard; every prompt that reads chat, chat rows or notes bounds and quotes what it renders, once; speech is bounded and unquoted; the capture input carries an origin; a nameless chat line makes no viewer row or note | A private bound and quoting in memory; mark the line only; rely on the bound at the write; quote every kind | One implementation of the treatment serves every prompt (HLD tenet 11). Capture reads every chat line, so it sees the most attacker-chosen text of any prompt. A row or note read back later is viewer text that took a detour through storage, and the store can hold rows written before any limit, so a read-time bound is the one that holds. Speech is the streamer's and guests' (owner decision), so it is not quoted, which is why capture needs the origin. The capture validator and the forbidden-topic filter already limit what an obeyed line could write, so marking is not the only line of defence. |
| Capture model slot | Region hook `memory.capture` with its own `ModuleSchema` block (`kind`, `timeout_ms`, `llm{provider, model}`) and a rules fallback that writes nothing | reuse the cortex's `llm` block; a keyword rules classifier; extract notes inside the cortex's reply call |. A hook gives a separate model, a timeout, a failure fallback and an `http` slot for an owner-trained classifier with no new mechanism (HLD "judgement is a hook"); sharing the cortex's call would slow every reply and see only addressed lines. `MEM-NOTES-CAPTURE-003` |
| Capture model | `gemma3:4b` (`brain.memory.notes.capture.llm.model`), capture `timeout_ms` 20000 | `gemma3:1b` (rejected: a live run against Ollama on 2026-11-09 showed it answering in the wrong JSON shape, hint and category at the top level with `note: null`, so it silently writes no notes); a larger model (more GPU time for little gain on a short classification) | Owner decision 2026-11-09: `gemma3:4b` follows the schema and the politics, money and noise rules, at 2 to 4 s per line on CPU and about 13 s on the first, cold call; 20 s covers the cold call (`MEM-NOTES-CAPTURE-003`, CFG-USR-008). The consolidator, on the cortex's model, cleans up what the small model gets wrong. |
| Notes model egress | Notes hooks use local `ollama` unless the hook names a provider, even when the cortex is hosted; `mock` is inherited | inherit `llm.provider` like the other hooks | Owner decision. A hosted cortex model must not silently carry every chat line and health or family notes off the LAN (HLD tenet 8); the isolation preset still reaches the hooks. `MEM-NOTES-NOTE-011` |
| Capture consumer group | Third group `memory-notes` | classify inside the `memory` group handler |. The classifier call is slower than an embed; in the shared handler it would delay memory writes and, through ordering, `memory.viewer`. `MEM-NOTES-CAPTURE-001` |
| Consolidation trigger | Dirty-note count reaches `dirty_threshold` (default 20), plus one run after the owner shuts the AI down; dirty flags are the catch-up state | nightly schedule; every N minutes; after every write | Owner decision: no nightly schedule (the box may be off); work scales with what was captured; a missed run is caught up by the next one, as the reflection cursor does. `MEM-NOTES-CONSOL-001`, `MEM-NOTES-CONSOL-012`, `MEM-NOTES-CONSOL-015` |
| Mid-stream pacing | Start only while the cortex is idle (from `brain.status`), pause between viewers when it gets busy | run immediately; run only between streams |. On one GPU a consolidation call competing with a reply call delays the co-host's line; between-viewer pauses bound the delay to one hook call. `MEM-NOTES-CONSOL-002`, `MEM-NOTES-CONSOL-003` |
| Shutdown run placement | Guaranteed: memory leaves `notes.shutdown_run_owed` on every graceful stop and the next start runs an idle-gated catch-up pass. Best-effort extra: a one-shot `consolidate` command reachable from Compose and `cohostctl` | run in memory's `beforeShutdown` with a long Compose `stop_grace_period`; depend on one stop path launching the one-shot | Owner decision: the owner stops the stack in several ways (Compose `down`, Ctrl-C, the dashboard), so no single path may be required. The bus caps `beforeShutdown` hooks at 2 s (SHARED-LIFE-001) and Docker's default stop grace is 10 s; a model pass can take minutes, and a hung model would block every shutdown. Running only at the next start would not be "after shutdown". `MEM-NOTES-CONSOL-012`, `MEM-NOTES-CONSOL-013` |
| Pass vs live writes | Per-viewer transaction that commits only notes whose version is unchanged since the pass read them | hold row locks across the model call; pause capture during a pass |. Locks held across a model call would stall capture and owner deletions for seconds; a version check lets the newer write win and leaves the note dirty for the next pass. `MEM-NOTES-CONSOL-007` |
| One pass at a time | Postgres advisory lock shared by the service and the one-shot | a `meta` flag |. An advisory lock is released when its session ends, so a crashed pass never leaves a stale lock behind. `MEM-NOTES-CONSOL-010` |
| Passes cover dirty viewers only | A pass processes only viewers with at least one dirty note, so a quiet viewer's fade, demotion and drop are persisted when they next get a dirty note | a pass that sweeps every viewer's notes | Owner decision. Persisting a fade is housekeeping, not correctness: effective strength is computed from the stored strength and `strength_at` whenever a note is read, so a quiet viewer's stale rows are never shown stronger than they are (notes below `drop_below` are not surfaced, `MEM-NOTES-SURF-003`). `MEM-NOTES-CONSOL-004`, `MEM-NOTES-NOTE-003` |
| Strength at promotion | A promoted note keeps its stored strength and `strength_at`, so its effective strength rises at promotion because the core half-life is longer | restart the clock or rebase the strength at promotion | Owner decision: accepted. A note mentioned three times is meant to be held more firmly. `MEM-NOTES-NOTE-006` |
| Surfacing transport | Cortex asks with `memory.notes.request` at reply time, in parallel with recall | memory pushes notes in `memory.viewer` on every chat line and the cortex caches them; the cortex reads Postgres |. Asking at reply time returns current notes (a deleted note is gone on the next reply), covers the other viewers in the window, and puts notes on the bus only when a reply needs them. Pushing on every line doubles stream traffic and leaves stale notes cached; reading Postgres breaks HLD tenet 1. `MEM-NOTES-SURF-001` |
| Viewer lookup for surfacing | By the link of the Discord speaker id when the request entry carries `speakerId` (owner ruling 2026-11-24: ask by linked id); by platform and user id (`viewerKey`) when the request entry carries them; by the key of its platform and name for an entry with a platform and no user id; by display name, case-insensitive, most recently seen first, among name-keyed rows only and only for an entry with no platform | Display name only | Owner decision 2026-11-16: a sensitive note about one viewer must never be applied to another (HLD tenet 9), and two viewers on different platforms can share a name. The window and `attention.focus` carry the identity for this. `MEM-NOTES-SURF-002`, `MEM-NOTES-SURF-006`, `MEM-NOTES-SURF-007` |
| Suppression matching | Embedding similarity (`suppress_similarity`, default 0.8) against the same viewer's reason-carrying deletions, plus the reasons in the hook prompts | exact text match; leave it to the model |. Exact text misses rewordings; a model alone is the component whose mistakes suppression exists to stop. `MEM-NOTES-CAPTURE-006`, `MEM-NOTES-CONSOL-009` |
| Owner access path | `memory.viewers.request` / `memory.viewers.reply` over the bus | the dashboard queries Postgres; memory serves an HTTP API the dashboard calls | HLD tenet 1: only memory touches Postgres and services do not call each other over HTTP. event names. `MEM-NOTES-ADMIN-*`, `MEM-VWR-ADMIN-006` |
| Sensitive-cooldown concurrency | Each sensitive note is timed by `last_surfaced_at`, with no lock between concurrent `memory.notes.request`s | a row lock or an atomic claim-and-return per note | Owner decision: accepted. The cooldown is a courtesy, not a safety property, and a race costs at most one repeated hint. `MEM-NOTES-SURF-004` |
| Postgres health | Every pool query feeds `deps.postgres` through `tracked()`; `degraded` with a detail while waiting for Ollama or Postgres at startup | startup-only flag; stay `starting` while waiting | owner decision 2026-11-01: the heartbeat reflects runtime dependency state, as the cortex does; `MEM-RT-HEALTH-005`, `MEM-RT-HEALTH-007` |
| Recall k=0 | Short-circuit with no embed or query | query anyway | `config/config.example.yaml` documents `recall_k: 0` as "disables recall"; `store.ts`, `fake-store.ts` |
| Isolated backend | Separate in-process store that embeds with `@cohost/llm`'s `HashEmbedder` | Its own unsigned hash embedder | One embedder means fake-store tests exercise the vectors hash mode really stores; a second hasher with different tokens, signs and empty-text output made the two disagree. The fake still ignores `brain.memory.embedder` and needs no network. Owner decision (shared-runtime, Hash embedding). |
| Reflection with the in-memory store | Logged no-op | reflect over the fake | Commit `719ce5a`: "`reflect` still uses the Postgres store (it runs in a separate process, so a fake would be empty)"; `reflect.ts` |
| Mode reporting | `mock` if either store or embedder is non-default | per-dependency mode | `live` means memory as a real stream needs it: persistent rows and semantic recall. Either substitute (the in-process store forgets on restart; the hash embedder matches words, not meaning) means recall is not real, so the mode says `mock`; which dependency is substituted is already visible per dependency as `n/a` in `deps`; `health.ts` |
| Reflection placement | Offline CLI, writes the new personality to the outbox the unit runner applies to the settings store (settings-store STORE-OUT-001) | in-service timer; DB-only learned facts; `reflect` opening the store itself | Comments `index.ts` ("Consolidation (\"sleep\") is reflect.ts, run between streams") and `reflect.ts` ("This is how the personality drifts over time instead of resetting every stream"). The owner edits the personality on the dashboard or with `mise run config:personality`; services never open the store, so the outbox is the one-shot's write path. |
| Reflection input cap | Oldest 600 rows since last reflection; the cursor `(ts, id)` advances to the newest row read; fewer than 5 rows leaves it unchanged | newest 600; jump the cursor to now; timestamp-only cursor; paginate within one run | Cap: 600 rows bounds the size of one reflection prompt; rows beyond it are read in the next pass. The cap is a row count, not a token budget, so whether 600 rows fit depends on line length and the model's context (`llm.num_ctx`) (`reflect-run.ts`). Cursor: owner decision 2026-11-01, so no memory is skipped permanently; `MEM-REFLECT-008` |
| Cursor timestamp representation | The exact microsecond ISO text Postgres returns (`to_char(ts AT TIME ZONE 'UTC', ...US"Z"')`), compared as `$1::timestamptz` | the JS `Date` of the row's `ts` | A `Date` keeps milliseconds, so the cursor would round down and the newest row read would be read again every pass, inflating the "fewer than 5" count (`MEM-REFLECT-003`) and re-feeding a row to the LLM; `MEM-REFLECT-008` |
| Learned block placement | End of the `## Learned` section | end of file | owner decision 2026-11-01 (low priority: the shipped template ends with `## Learned`); `MEM-REFLECT-007` |
| Pure text helpers split out | `learned.ts` holds bullet parsing and heading logic | inline in reflect.ts | Extracted so the reflection logic could be tested (`reflect.ts` runs at import): commit `95afa19` ("reflection merge logic (extracted from reflect.ts into learned.ts, behaviour unchanged)"), `learned.ts` |
| Testable reflection and startup | `runReflect` (`reflect-run.ts`) and `startMemory` (`startup.ts`) take their dependencies as arguments; `reflect.ts` and `main.ts` only wire them | keep the logic at module load | Both entry files run at import, which made the cursor, readiness, retry and subscription behaviour untestable; `MEM-REFLECT-008`, `MEM-RT-HEALTH-007`, `MEM-RT-EVT-001` |
| Startup readiness vs group creation | `ready` is reported once every subscription's `onReady` has fired | report ready right after starting the subscriptions; call `resetGroup` first; raw Redis `XGROUP CREATE`; wait with a timer | `resetGroup` would move a resumed group to `$`, and raw Redis access would bypass the bus; the bus's `onReady` hook is the group-exists signal (`MEM-RT-START-005`) |
| Retention of YouTube viewers | A YouTube viewer is remembered exactly as a Twitch viewer: viewer row, remembered chat lines and notes are kept across streams with no platform-specific expiry. Owner decision 2026-11-16 | Expire YouTube-sourced rows and notes 30 days after the viewer last chatted; store nothing from YouTube (memory ignores `chat.message` with `platform: youtube`) | The YouTube API Services Developer Policies (III.E.4) say that stored API data is to be deleted or refreshed after 30 days, and deleted within 7 days of a user's request. Keeping YouTube viewers' rows and notes indefinitely does not meet the 30-day term, and cohost has no refresh of stored YouTube data; the owner made this decision knowing that. The dashboard's Viewers page is the means of deleting a viewer's notes on request (`clear`, `delete_note`); it has no operation that deletes a viewer's row or stored chat lines. |
| Viewer key | The shared guard's `viewerKey` (SHARED-GUARD-025..027): the id form with the id as written, never case-folded; the name form when a line has no user id | The lowercased `userId ?? user` (a bare id, folded); the display name | Owner decision 2026-11-16: a viewer is a platform and a user id. A YouTube channel id is case-sensitive, so folding a key that holds one could merge two channels; Twitch ids are digits and a key with them is unchanged by folding rules. The prefix gives each platform its own namespace, as `discord:<speakerId>` already does for a voice speaker. A name fallback keeps an injected line separated by platform. `MEM-VWR-VIEWER-001`, `MEM-VWR-VIEWER-008` |
| Forgetting a removed message | `chat.removed` deletes the stored chat rows it names (`message`: by platform and message id; `user`: by platform and user id) and nothing else; `all` deletes no stored row | Mark rows deleted and keep them; also delete the viewer's notes, row and counts; delete every stored chat row of the platform on `all`; trace notes back to their line | Owner decision 2026-11-16: cohost forgets a message the platform removed, without acting on the platform. A row is the only place chat text is stored, so deleting it is forgetting; notes are a model's description and carry no link to a line, so they are not traced back and the owner deletes them on the Viewers page; a viewer row holds only a name, a count and flags. A cleared chat names no message, and stored rows outlive the stream, so `all` is limited to the windows. `MEM-EPI-FORGET-001` to `MEM-EPI-FORGET-007` |

## Open Questions & Future Decisions

- **A placeholder claim from another platform.** The owner's regular flag set on a name with no row creates a placeholder with no platform, and the first chat line whose display name matches claims it, from any platform (`MEM-VWR-REG-004`). The claim cannot tell a Twitch `Sam` from a YouTube `Sam`. Readings: keep the claim by name (the placeholder carries only the flag); or let the owner name the platform when setting the flag, and claim only from it. Not decided.

## References

- Code: `services/memory/src/{index,main,startup,region,store,cursor,backend,fake-store,notes,capture,surface,admin,consolidation,consolidator,scheduler,consolidate,consolidate-run,reembed,reembed-run,reflect,reflect-run,learned,health}.ts`,
  `services/memory/package.json`, `services/memory/tsconfig.json`
- Tests: `services/memory/test/{admin,backend,capture,consolidate-run,consolidation,contract,fake-store,health,main,memory,notes,notes-store,notes-store.pg,reembed,reflect,region,scheduler,startup,surface}.test.ts` and the shared `store-contract.ts`
- Parent: [high-level-design](../../high-level-design.md)
- Config keys read besides `brain.memory.*`: `viewer_text.max_chars`, `viewer_text.max_name_chars`, `brain.input_limits.speech_max_chars`.
- Depends on: shared-runtime (`@cohost/shared/untrusted`), event-bus (events `chat.message`, `speech.heard`, `brain.say`, `brain.clause`,
  `memory.*`, `Bus.subscribe/publish`, start mode `resume`, the `onReady` group-ready option), config
  (`loadConfig`, `urls.database`, `loadPersonality`,
  `brain.memory.*`), model-backends (`Ollama`, `HashEmbedder`, `createChatProvider`),
  region-hooks (`Module` for `memory.capture` and `memory.consolidator`),
  control-plane (heartbeat contract, `startHeartbeat`, `tracked`, manifest start
  mode `resume` and groups `memory`, `memory-recall` and `memory-notes`), cortex (`brain.status`, read to pace consolidation)
- Depended on by: cortex (sends `memory.recall.request` and `memory.notes.request`,
  consumes `memory.recall.reply`, `memory.notes.reply` and `memory.viewer`), tools (sends `memory.recall.request` for `memory_lookup` and consumes `memory.recall.reply`),
  dashboard (test injection of chat and speech reaches memory with
  `injected`/`remember` flags; Viewers page through `memory.viewers.*`),
  deployment (compose service `memory`, reflect and consolidate invocation, the
  notes model pull)
- External: PostgreSQL with the pgvector extension (`pg` ^8.13), Ollama embeddings, Redis streams
