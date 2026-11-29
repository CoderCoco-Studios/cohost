---
parent: memory
prefix: MEM-VWR
---

# memory/viewers

Describes the intended design of memory's viewers leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [viewers-specs.md](viewers-specs.md). Parent: the [memory](../memory-design.md) sub-HLD, which holds the region's bus contract, its consumer groups and the principles the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The viewers leaf keeps who is on stream: one row per viewer, keyed by the shared `viewerKey`, so a viewer is a platform and a user id and never a display name, with the lifetime message count that makes a viewer new or a regular, the owner's regular flag and the subscriber flag. It announces a viewer to the cortex with `memory.viewer` before the line is embedded, so the cortex has it when it builds the reply. A Discord voice speaker has an identity of its own, a voice row keyed by the Discord id, until the owner links that id to a chat viewer.

The notes kept about a viewer are the [notes](../notes/notes-design.md) leaf's; this leaf decides which row they belong to. Two rules shape it. Notes about a person must never land on someone else, so an identity that cannot be told apart (a chat line with no user id and no usable name, the same name on two platforms, a Discord display name) never resolves to another person's row. And counts and the regular rule are about chat lines only: an utterance never counts as a message.

## Viewer rows and identity

Every non-skipped chat line upserts `viewers` keyed by `viewerKey` of its platform, user id and name (`store.ts`; below). A new row starts at `msg_count` 1 (the INSERT sets it
explicitly; the column default is 0) and each later
message adds 1, so `msgCount` is the number of messages seen and `isNew`
(`msg_count <= 1`) is true for the first message only, in both
stores (`MEM-VWR-VIEWER-001`, in-memory: `fake-store.ts`). On conflict the row's
`display` is replaced, `last_seen` refreshed and `msg_count` incremented
(`store.ts`). `first_seen` is
selected but unused; `last_seen` orders the lookups that pick the most recent of several
viewers (a display-name match, a placeholder claim).

A viewer is a platform and a user id, never a display name. The key is the shared guard's `viewerKey` ([shared-runtime](../../shared-runtime/shared-runtime-design.md), SHARED-GUARD-025..027): with a user id, the id exactly as the platform wrote it; with no user id (a test-injected line), the platform and the normalised name, so it is still separated by platform. The id form and the name form carry distinct prefixes, so no user id can collide with a name key. A YouTube channel id is case-sensitive, so no key that holds an id is case-folded (`MEM-VWR-VIEWER-008`); the name form is folded by `normalizeKey`, as the shared guard defines it (`MEM-VWR-VIEWER-009`). A Twitch and a YouTube viewer with the same display name are two rows, and `display` is for rendering only. Lookups read only rows keyed in the `viewerKey` format (`MEM-VWR-VIEWER-011`), with two readings recorded here: voice rows keyed `discord:<speakerId>` (`MEM-VWR-VOICE-001`) are a separate namespace read by the voice rules and are not converted, so they remain readable; and owner placeholders keyed by lowercased name (`MEM-VWR-REG-003`) remain readable until chat claims them (`MEM-VWR-REG-004`), since the placeholder key is specified as-is. The in-memory store counts per `viewerKey` too (`MEM-RT-BACKEND-005`). Memory treats every platform's viewer the same: rows, memories and notes are kept across streams with no platform-specific expiry (the [memory](../memory-design.md#decisions--alternatives) sub-HLD's Decisions & Alternatives, Retention of YouTube viewers).

## Regular status

A viewer is a **regular** when the owner has flagged them as one or when their
lifetime `msg_count` is above `brain.memory.regular_messages` (default 25)
(`MEM-VWR-REG-001`). `msg_count` is never reset. Regular status decides only how the
co-host frames a viewer ("a regular"); it does not decide whether notes are
captured or shown: notes are kept for every viewer from their first message
(the [notes](../notes/notes-design.md) leaf). `memory.viewer` carries `{user, platform, userId?, isNew,
msgCount, regular}` (`MEM-VWR-VIEWER-002`; `userId` only when the message has one); the threshold is a config value rather than a
literal in the cortex. Viewer notes live only in `viewer_notes`; the `viewers`
table has no notes column.

**Owner placeholders.** A name that looks like a viewer key (`<text>:` prefix, any
letter case) is refused when the owner sets the regular flag, so a placeholder is
never keyed like a voice or chat row (`MEM-VWR-REG-006`). The refusal also covers a
display name that contains a colon after its first character (`Dr: Who`): such a
name cannot be an owner placeholder.

## Storage

Postgres (created by `init`, `MEM-RT-STORE-001`):

- `viewers(user_key, display, first_seen, last_seen, msg_count, regular_manual, is_sub, placeholder)`:
  `regular_manual boolean` is the owner's flag, `is_sub boolean` the subscriber flag and
  `placeholder boolean` marks a row the owner created before the viewer ever chatted.

A voice speaker's link lives in `viewer_links` (Voice speakers, below). The in-memory store keeps the same rows and flags in process (`MEM-RT-BACKEND-005`).

## Voice speakers

A person who talks in the Discord voice channel accrues notes exactly as a chat
viewer does: the same two layers, strength and fade, categories, capture hook,
consolidation pass, surfacing and owner controls. Nothing about notes is
voice-specific except how the speaker's identity is found.

**Identity.** [ears](../../ears/ears-design.md) publishes each transcript with the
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

Storage: a `viewer_links(discord_id, user_key, discord_display, created_at, updated_at)` table,
created by `init` (`MEM-VWR-VOICE-010`). Its `user_key` follows the viewer
row on a re-key and the link is dropped with its viewer.

## Owner operations on viewers

The owner manages viewers from the dashboard's Viewers page through `memory.viewers.request` and `memory.viewers.reply`; the request, the reply and the operations on notes are the [notes](../notes/notes-design.md#owner-operations) leaf's. Three operations change a viewer rather than its notes:

| `op` | Effect | Spec |
|---|---|---|
| `set_regular` | set or clear the owner's regular flag, by key or by a name with no row yet | `MEM-VWR-ADMIN-006` |
| `link_discord` | link a Discord user id to a chat viewer (by key or name): the voice viewer's notes move over | `MEM-VWR-VOICE-005` |
| `unlink_discord` | remove a Discord id's link | `MEM-VWR-VOICE-006` |

**Regular flag before any message.** Setting the flag on a name with no viewer row
creates a placeholder row keyed by the lower-cased name with `msg_count` 0
(`MEM-VWR-REG-003`). Twitch rows are keyed by user id, so when the first
`chat.message` arrives from a key with no row and a placeholder's display matches
the message's `user` case-insensitively, memory re-keys the placeholder to the
message's key and counts the message on it, keeping the flag (`MEM-VWR-REG-004`).

## Edge cases

How the design handles the identity cases a cold reader is likely to ask about:

| Case | Handling | Spec |
|---|---|---|
| Manual regular flag for a viewer with no row | placeholder row, claimed by the first matching chat line | `MEM-VWR-REG-003`, `MEM-VWR-REG-004` |
| Viewer renames | rows are keyed by user id; `display` follows the latest message; notes follow the key; name lookups use the current display | `MEM-VWR-VIEWER-001`, `MEM-NOTES-SURF-002` |
| Subscriber status changes | the flag follows the latest `chat.message`; no history is kept | `MEM-VWR-REG-005` |
| Voice speaker never seen in chat | a voice viewer keyed `discord:<id>`, notes kept like any viewer's | `MEM-VWR-VOICE-001`, `MEM-NOTES-VOICE-003` |
| Voice line with no `speakerId` (injected clip) | remembered as a memory; no viewer row, no note | `MEM-VWR-VOICE-002`, `MEM-NOTES-VOICE-003` |
| Owner links a Discord id after notes accrued | the voice viewer's notes and deletions move to the chat viewer, dirty; the voice row goes | `MEM-VWR-VOICE-005` |

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Viewer key | The shared guard's `viewerKey` (SHARED-GUARD-025..027): the id form with the id as written, never case-folded; the name form when a line has no user id | The lowercased `userId ?? user` (a bare id, folded); the display name | Owner decision 2026-11-16: a viewer is a platform and a user id. A YouTube channel id is case-sensitive, so folding a key that holds one could merge two channels; Twitch ids are digits and a key with them is unchanged by folding rules. The prefix gives each platform its own namespace, as `discord:<speakerId>` already does for a voice speaker. A name fallback keeps an injected line separated by platform. `MEM-VWR-VIEWER-001`, `MEM-VWR-VIEWER-008` |
| Viewer count | A new viewer row starts at `msg_count` 1 in both stores | keep Postgres at 0 | owner decision 2026-11-01: `isNew` once and `msgCount` equal to messages seen, matching the in-memory store; `MEM-VWR-VIEWER-001` |
| Announce viewer before embed | publish `memory.viewer` then `remember` | after | Comment `region.ts`: "before the slow embed so the cortex has it when the reply is built." |
| Voice speakers and viewer notes | A voice speaker accrues notes like a chat viewer: an unlinked Discord id is its own viewer keyed `discord:<speakerId>`; the owner can link an id to a chat viewer from the Viewers page; a name-only entry never resolves through a linked id's Discord display name (`MEM-NOTES-VOICE-007`) | Voice speakers get no notes; require a link before any note is kept; guess a link by matching display names; count utterances as chat messages | Owner decision (final): voice speakers get viewer notes. Ears already carries the Discord user id, which is a stable identity, so no external identity source is needed to keep notes; requiring a link first would silently discard everything a person says until the owner configures them; matching names would merge strangers who share a name, and notes about a person must never land on someone else. Utterances are not chat messages, so counts and the regular rule stay about chat. Merging on link moves the notes and lets the consolidator deduplicate. `MEM-VWR-VOICE-*`, `MEM-NOTES-VOICE-*` |

## Open Questions & Future Decisions

- **A placeholder claim from another platform.** The owner's regular flag set on a name with no row creates a placeholder with no platform, and the first chat line whose display name matches claims it, from any platform (`MEM-VWR-REG-004`). The claim cannot tell a Twitch `Sam` from a YouTube `Sam`. Readings: keep the claim by name (the placeholder carries only the flag); or let the owner name the platform when setting the flag, and claim only from it. Not decided.

## References

Files in leaf:
- `services/memory/src/region.ts` (`touchViewer`, `touchSpeaker` and `memory.viewer`), `services/memory/src/admin.ts` (`set_regular`, `link_discord`, `unlink_discord`), and the viewer, link and placeholder parts of `services/memory/src/{store,fake-store}.ts`
- Tests: `services/memory/test/{region,memory,admin,fake-store}.test.ts` and the shared `store-contract.ts`

Other segments (direction):
- shared-runtime: `viewerKey` and `normalizeKey` (SHARED-GUARD-025..027), `boundText` for names.
- event-bus: `chat.message` and `speech.heard` in, `memory.viewer` out; `memory.viewers.request` and `memory.viewers.reply` for the owner operations.
- ears: publishes `speaker` and `speakerId` on each transcript.
- config: `brain.memory.regular_messages`, `viewer_text.max_name_chars`.
- cortex reads `memory.viewer` for the familiarity line; the dashboard's Viewers page sends the owner operations.
