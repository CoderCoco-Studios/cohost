---
parent: dashboard
prefix: DASH-VIEWERS
---

# dashboard/viewers

Describes the intended design of the dashboard's viewers leaf and the code that realizes it. Each row in Decisions & Alternatives cites the evidence for its rationale, or gives the engineering reason the design rests on where no recorded source exists. Specs: [viewers-specs.md](viewers-specs.md). Parent: the [dashboard](../dashboard-design.md) sub-HLD, which holds what the leaves share; see the [high-level design](../../../high-level-design.md).

## Context and Design Philosophy

The viewers leaf is the page through which the owner sees and controls the co-host's notes about viewers. The co-host keeps short, fading notes about viewers (memory/notes) in Postgres; nothing the co-host learns is hidden in a table, so every stored note is visible and deletable here, every deletion is listed with its reason and can be restored, and the regular flag is set here. Viewer notes are the one read the dashboard protects: they never travel on `/ws`, and every `/viewers` route, reads included, needs the control token or an unlocked browser's session cookie.

Memory owns the notes and answers the page over a bus request and reply; this leaf owns the routes, their protection and the screen. The shared model is the [dashboard](../dashboard-design.md) sub-HLD's.

## Viewers page

The owner's requirements are settled (`DASH-VIEWERS-*`, `DASH-SRV-FEED-007`): every stored viewer note is
visible and deletable here, the regular flag is set here, the layout is
master and detail (below), and every `/viewers` route requires the dashboard's one
token, the control token, or an unlocked browser's session cookie.

### Layout (master and detail)

The Viewers screen of the UI app:

- **Left: viewer list.** A search box filters by display name (the request is debounced by 200 ms and an answer to a superseded search is ignored). Each row is a `<button>` showing the display name (wrapping), a `REGULAR` badge when the viewer is a regular, "set by you" when the owner's flag (not the message count) makes them one, a `VOICE` tag for a voice speaker, and the message and note counts (DASH-VIEWERS-010). A name field above the list, with a Mark regular button, marks a viewer as regular before they have ever chatted (DASH-VIEWERS-013).
- **Right: detail panel** for the selected viewer: an "Always a regular" switch (DASH-VIEWERS-013), the memory-strength explainer (DASH-VIEWERS-022), the notes split into **Core** (long-lived) and **Recent** (fade unless repeated), each note showing its text, a category tag, a labelled strength meter and a Delete button (DASH-VIEWERS-011, DASH-VIEWERS-012), a "Clear all notes" button (DASH-VIEWERS-014), and the viewer's deleted notes with their reasons and an Undo button (DASH-VIEWERS-015).
- **Voice speakers.** A person who spoke in the voice channel is listed like any viewer, with a `VOICE` tag (memory `MEM-NOTES-VOICE-009`). A voice viewer's panel has a "Link to a chat viewer" button that opens a dialog asking for the chat viewer's name and sends the link, moving its notes over; a chat viewer's panel lists the Discord ids linked to it, each with an Unlink button that asks for confirmation (DASH-VIEWERS-020, DASH-VIEWERS-021).
- **Narrow widths.** The list and the panel become one stacked view: selecting a viewer shows the panel with a Back button.

**Memory strength.** A note's strength is a percentage the panel explains in words and shows with a labelled meter: a `<meter>` of fixed width with its value as text on one line, "Strong · 90%" (a word, then the percent); the meter's low and high are the thresholds below, and its fill is drawn from the `--ok`, `--warn` and `--bad` tokens so it follows the theme, the word carrying the meaning. The words are Strong at 70% or more, Fading from 30% up to 70%, and Weak below 30%. Beside the word the meter says what happens next: "halves every 60 days" for a core note; "drops to recent under 30%" for a core note near the floor; "forgotten under 10%, in about 3 days" for a weak recent note, the days computed from the note's strength and its layer's half-life. The explainer above the notes says what the percentage means: how firmly the co-host remembers a note, from 0 to 100%; that a new note starts at 100%; that it fades with time (a recent note loses half its strength every 7 days, a core note every 60); that it jumps back up each time the viewer brings the topic up again, and after 3 mentions a recent note becomes core; and that it decides what is used (the co-host is given a viewer's strongest notes first, 5 at most; a recent note under 10% is forgotten and a core note under 30% drops back to recent). The numbers are `brain.memory.notes.recent_half_life_days`, `core_half_life_days`, `promote_mentions`, `max_notes_per_viewer`, `drop_below` and `demote_below`, read from `GET /config/brain.memory`; when that read fails the explainer keeps its sentences and leaves the figures out (DASH-VIEWERS-022).

Delete opens a dialog with a labelled optional reason and the explanation beside it: with a reason, the co-host stops re-learning similar notes about this viewer; with none, the topic can come back, weakly, if they keep raising it (memory `MEM-NOTES-ADMIN-003`, `MEM-NOTES-CAPTURE-006`, `MEM-NOTES-CAPTURE-007`). Its buttons are Keep note and Delete note.

### Routes

The dashboard holds no notes and cannot read Postgres (HLD tenet 1). Each route
publishes `memory.viewers.request {id, op, ...}` and waits up to 3000 ms for the
`memory.viewers.reply` with the same `id`, which it receives from the feed's
existing main-stream tail (DASH-VIEWERS-008).

| Route | `op` sent to memory | Spec |
|---|---|---|
| `GET /viewers?q=` | `list` | DASH-VIEWERS-001 |
| `GET /viewers/:key` | `get` | DASH-VIEWERS-002 |
| `POST /viewers/:key/notes/:id/delete` `{reason?}` | `delete_note` | DASH-VIEWERS-003 |
| `POST /viewers/deletions/:id/restore` | `restore` | DASH-VIEWERS-004 |
| `POST /viewers/:key/clear` `{reason?}` | `clear` | DASH-VIEWERS-005 |
| `POST /viewers/regular` `{key? , name?, regular}` | `set_regular` | DASH-VIEWERS-006 |
| `POST /viewers/links` `{discordId, key? , name?}` | `link_discord` | DASH-VIEWERS-018 |
| `POST /viewers/links/:discordId/delete` | `unlink_discord` | DASH-VIEWERS-019 |

A reply with `ok: true` answers 200 with its `data`; `error: "not_found"` answers
404; any other failure 500; no reply in time answers 504 "memory did not answer"
(DASH-VIEWERS-008). Bodies are capped at 64 KiB like the other JSON routes
(DASH-VIEWERS-009). The order of the checks is fixed: the gate (DASH-VIEWERS-007), then,
for a POST, the body and its `reason`, then the path and the fields the route needs,
then the request (DASH-VIEWERS-009, DASH-VIEWERS-024, DASH-VIEWERS-027). A deletion id that is empty is published as it is and memory answers it `not_found` (DASH-VIEWERS-026); the other ids and keys a route needs are refused when empty (DASH-VIEWERS-024).

### Access protection

Health and family notes must not leak to anyone who can reach the dashboard port.
Two paths would leak them: the open `/ws` feed (it forwards every bus event)
and any open read route. The design closes both:

1. The feed never forwards the viewer-notes events (DASH-SRV-FEED-007). This holds
   whatever option below is chosen.
2. Every `/viewers` route, reads included, passes the control-token gate every
   other gated route uses (DASH-SRV-CTRL-011): `Authorization: Bearer <control token>`
   or a valid session cookie from the unlock link, the cookie counting on a read
   with a same-origin `Origin` or none and on a write with a same-origin `Origin`
   (DASH-VIEWERS-007). The dashboard does not start without a control-token
   verifier in the settings store (DASH-SRV-CTRL-002), so the routes have no
   unguarded state. The page sends a
   `/viewers` request like any gated request, with the token it holds or with
   none and the browser's session cookie, and opens the one Access dialog on a
   401 (DASH-VIEWERS-016).

The options considered (the owner chose A):

| Option | What it is | Cost |
|---|---|---|
| **A. The control token or the session cookie on all `/viewers` routes (chosen)** | the same gate as every other gated route, on reads and writes | the notes are only as secret as the control token, which also drives Docker |
| B. A dedicated `VIEWERS_TOKEN` on all `/viewers` routes | a second bearer token, always on; page locked until it is set | a second secret to generate, paste and keep; a browser the unlock link unlocked would still be asked for another token on the Viewers page |
| C. Loopback-only Viewers routes | answer only requests from `127.0.0.1` / `::1` | the owner could not use the page from another machine, which is how an owner on a dedicated PC works; loopback is no credential either (the `tools` container reaches it) |
| D. `/ws` exclusion only, routes open like `GET /personality` | rely on the LAN boundary | anyone on the LAN can read health and family notes with one `curl`; consistent with the open reads, but those reads expose stream-adjacent text, not viewers' private matters |
| E. Never put notes on the bus; dashboard reads them another way | e.g. the dashboard queries Postgres | breaks HLD tenet 1 (only memory touches Postgres); rejected outright |

A was chosen because the owner wants one token: a browser that is unlocked is
unlocked everywhere, the Viewers page included, and the gate is the one every
other gated route already uses. The Viewers routes are not on the LAN listener
([Listeners](../host/host-design.md#listeners); DASH-VIEWERS-025), so with the full surface on loopback they are host-local as well.
Notes still cross the Redis stream, which the trust boundary already covers
(Compose publishes Redis on the host's loopback only, deployment segment).

## Viewers screen states

The Viewers screen has these states beyond the loaded list (DASH-VIEWERS-023): loading ("Loading viewers…", `aria-busy`), no viewers ("No viewers yet. The co-host adds one the first time someone chats or speaks."), no match for the search ("No viewer matches <q>"), no selection ("Select a viewer"), failure (an alert with Retry, keeping earlier data), and one access state, locked (the Access dialog, DASH-VIEWERS-016).

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|----------|--------|------------------------|-----------|
| Viewers page access | One token: every `/viewers` route, reads included, behind the control-token gate (the control token or the unlock link's session cookie, DASH-SRV-CTRL-011) | a dedicated `VIEWERS_TOKEN`; loopback-only; open like `GET /personality` | Owner decision (#366): there is one token, and a browser that is unlocked is unlocked everywhere, so the Viewers page never asks an unlocked browser for a second secret; see Access protection. |
| Viewers page transport | Bus request/reply with memory, correlated by id from the feed tail, 3000 ms timeout | query Postgres; call memory over HTTP | HLD tenet 1. Reusing the feed's tail avoids a second Redis reader. |

## Open Questions & Future Decisions

None open.

## References

Files in leaf:
- `crates/cohost-dashboard/src/viewers.rs`
- `services/dashboard/ui/src/screens/viewers/`
- `crates/cohost-dashboard/tests/viewers.rs`, `services/dashboard/test/ui/viewers.test.tsx`

Other segments (direction):
- memory: owns the viewer notes and answers `memory.viewers.request` / `memory.notes.request` with their replies ([memory/notes](../../memory/notes/notes-design.md#owner-operations); `set_regular` and the Discord links: [memory/viewers](../../memory/viewers/viewers-design.md#owner-operations-on-viewers)).
- event-bus: the request and reply events, correlated by id.
