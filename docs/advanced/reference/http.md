---
title: HTTP routes
description: Every HTTP route of the dashboard, the voice service and the ears capture endpoint, with methods, bodies, status codes and who may call them.
track: advanced
verified: a86e930
---

# HTTP routes

Three services speak HTTP: the [dashboard](../../guide/operate/dashboard.md) (the operator's surface), `voice` (the audio) and `ears` (an optional capture endpoint). Everything else talks over the [bus](../../start/glossary.md#bus). The dashboard's ports are settings in [Configuration](config.md); the other addresses are on [Environment and ports](env.md).

## Who may call what

- **The dashboard does not start without the control token.** The [control token](../../start/glossary.md#control-token) is cohost's one lock, and the settings store keeps only its verifier. When the store holds no verifier, or the dashboard's own environment defines `CONTROL_TOKEN`, the dashboard binds nothing and exits with status 1, in normal mode and in [config recovery mode](#config-recovery-mode), with a message that says which and names `mise run config:token` (never a token). The installer sets one; `mise run config:token` generates one and prints it once, and `mise run config:token -- --stdin` takes your own of at least 32 characters. Below, `<token>` is that token: a script or `curl` takes it at a hidden prompt or from standard input and sends it as a header, as the example under [Dashboard: operator controls](#dashboard-operator-controls) does. No command reads the token from an environment variable.
- **Every route that changes something needs the control token or the session cookie.** Every route marked "token" below needs `Authorization: Bearer <token>` or an unlocked browser's session cookie, and answers `401` with `www-authenticate: Bearer` without them. One check decides every one of them, so no route has a stricter tier: a key marked sensitive only shows a warning on the Settings screen. The only routes that change state without the token are `POST /sink` (the sink page's playback reports, under the `Origin` rule below), `GET /unlock` (which spends its one-time nonce) and `POST /unlock/forget` (which only removes access). A `PUT /config/<section>?dryRun=1` writes nothing and needs no token.
- **An unlocked browser's session cookie stands in for the control token.** Wherever a route needs `Authorization: Bearer <token>`, in normal mode and in [config recovery mode](#config-recovery-mode), a valid `cohost_session` cookie counts in its place. The cookie comes from the one-time unlock link (see [Dashboard: unlock](#dashboard-unlock)). A request that carries an `Authorization` header is judged by that header alone, so a wrong token fails even from an unlocked browser. On a request whose method is not `GET`, `HEAD` or `OPTIONS`, the cookie counts only when the request carries an `Origin` header naming its own host, as a browser sends it; a script that sends the cookie without an `Origin` is refused. A program on the same machine is not trusted for being local: the `tools` container reaches the host's loopback through `host.docker.internal`, so the token or the cookie is needed whatever address a request comes from. A browser sends a cookie to every port of the host it was set for, so the session cookie also travels with the browser's requests to the other services on `127.0.0.1` (voice, the speech servers, Ollama, a dev server); they do not use it. The `__Host-` prefix and `Secure`, which would narrow that, need HTTPS, which the dashboard does not serve; the 90-day lifetime, [`POST /unlock/forget`](#dashboard-unlock) and setting a new control token limit it.
- **Viewers routes, reads included, need the control token or an unlocked browser's session cookie**: viewer notes are personal data, so they are never open. On a read the cookie counts with a same-origin `Origin` or none.
- **Browser requests are checked.** A request whose method is not `GET`, `HEAD` or `OPTIONS` (`POST`, `PUT`, `DELETE` and `PATCH` among them), and a `/ws` upgrade, that carries an `Origin` header must be an `http` origin matching the request's own host (a `null`, unparsable or `https` `Origin` fails too); a request without an `Origin` header, as from `curl`, passes. While the full dashboard is bound to loopback, which is the default, it also requires the `Host` header to name a loopback address as a browser writes it: `localhost`, `127.0.0.1` (or another `127.x.y.z` in four decimal parts) or `[::1]`, with or without a port. Another spelling of the same address, such as `127.1`, `0x7f.1` or `localhost.`, is refused with `403 forbidden`; only a program that sets its own `Host` can send one. On the second (LAN) listener, and on the full dashboard when it is not bound to loopback, every request, a `/ws` upgrade included and with or without an `Origin`, is refused with `403 forbidden` unless the name in its `Host` header is an IPv4 address, a bracketed IPv6 address, `localhost` or a name listed in the [`dashboard.allowed_hosts`](config.md#dashboard) key (compared without regard to case or a trailing dot; the port is not checked): a web page that reaches the dashboard through a host name it controls (DNS rebinding) sends an `Origin` equal to its `Host`, so comparing the two cannot stop it, and it cannot have an address-literal `Host`. `POST /sink` follows the `Origin` rule above too. These checks answer `403` and stop a web page you visit from steering your dashboard, posting to the sink or reading its feed. They do not stop a program on your network that sends no `Origin` and uses the IP address: the LAN is the trust boundary.
- **The token and the session cookie travel in cleartext.** The dashboard serves plain HTTP, so on a dashboard opened to other machines with `mise run app --host <address>` both cross the network readable; use it on a network you trust, or reach it through an `ssh -L` tunnel.
- **Never put a port forward or a proxy in front of the loopback port.** A forward or proxy that relays other machines' requests to `127.0.0.1:<dashboard.port>` makes every machine that reaches it look local to the dashboard, and passes the loopback `Host` check. To reach the full dashboard from another machine, start it with `mise run app --host <address>` instead (the address of one of its network interfaces, or `0.0.0.0` for all of them). An `ssh -L` tunnel that you open from your own machine is fine: only you reach its end.
- **Bodies are capped.** A body over a route's limit answers `413`.
- **Text bodies are UTF-8.** A text or JSON body that is not valid UTF-8 answers `400 {"ok": false, "issues": [{"path": "", "message": "the body is not valid UTF-8"}]}` and changes nothing; no byte is replaced.

The full dashboard listens on `dashboard.port` (3000 by default). A second listener on `dashboard.lan_port` (3001 by default, all interfaces) serves only `GET /` (a redirect to `/?sink=1` when the request has no `sink` parameter), `GET` and `HEAD` for the UI's files (`/assets/*` and `/favicon.svg`), `GET /audio/<id>-<seq>.wav`, `POST /sink`, `/health` and the `/ws` upgrade, and answers `404` to everything else, so a second PC can host the [OBS](../../start/glossary.md#obs) [Browser Source](../../start/glossary.md#browser-source) without reaching the controls.

## Dashboard: page, audio and feed

`GET /`, `/assets/*`, `/favicon.svg`, `/ws`, `/audio/<id>-<seq>.wav`, `POST /sink`, `/health`, `GET` and `HEAD /avatar`, `GET` and `HEAD /avatar/model` and the `/avatar/ws` upgrade are served on both listeners; every other route below is on the full dashboard only, `GET /avatar/renderer` included.

| Route | Auth | What it does |
| --- | --- | --- |
| `GET /` | none | The dashboard page: the built UI's `index.html`, with the co-host's name filled in, read on every request, so a rebuild shows without a restart. While the UI is not built it answers `503` with a page that says so and names `mise run build`. The [sink](../../start/glossary.md#sink) page is the same page with `?sink=1` (any value) |
| `GET /assets/*`, `HEAD /assets/*`, `GET /favicon.svg`, `HEAD /favicon.svg` | none | The UI's files (its script, stylesheet and icon), served from the built UI with a content type, an `etag` and a long cache lifetime for the hashed files under `assets/`; `304` when `If-None-Match` names the etag, `404` for anything not in the build |
| `GET /ws` | none | The WebSocket live feed of bus [events](../../start/glossary.md#event) (the memory note and viewer events are not sent). A browser's upgrade request carries an `Origin` header, and it must be an `http` origin naming the same host and port as the request's `Host`; a different, `https` or `null` origin is refused with `403`, so another web page cannot read the feed. On the second listener the [Host rule](#who-may-call-what) applies, so the sink page on another PC is opened by the AI PC's IP address (`http://192.168.1.20:3001/?sink=1`) or by a machine name listed in `dashboard.allowed_hosts`. A client that sends no `Origin`, such as a script, is accepted. Tool events to a socket that is on the LAN listener, or on a full surface bound beyond loopback, are redacted: `tool.request` and `tool.confirm` arrive with `arguments` `{}`, `tool.result` with an empty `content`, an `inject.request` for the tools unit with an empty `text`, and a `tool.timer` with an empty `note`; an event that emptied something carries `redacted: true` (a `/ws` member only, never on the bus). On the full dashboard bound to loopback, the feed also carries the last Launch, Rebuild or Restart all in two kinds of message. `{"type":"stack-progress",...}` has the kind, start and finish times, whether it is running and how it ended, a row per service, `logLines` (how many lines of build log it has produced) and, after a failure, the failing service and its error lines; one comes on connect when there is a record, and at most one every 250 ms while it changes. `{"type":"stack-log","run":<startedAt>,"seq":<n>,"data":"..."}` carries the build log as terminal output for a terminal 120 columns by 20 rows (text with ANSI colour and cursor sequences): on connect, and when a new record starts, a snapshot with `"reset": true` that redraws the whole screen and its scrollback, then a delta every 100 ms while the action runs, `seq` counting up by one; write the snapshot and then each delta in `seq` order to a terminal of that size. Sockets whose tool events are redacted never get either |
| `GET /audio/<id>-<seq>.wav` | none | The audio of one clause of an utterance, fetched from `voice` and sent without caching |
| `POST /sink` | none | A sink page reports playback of one clause: body `{"event": "playing" or "done", "id": "...", "seq": N}`, `seq` a non-negative integer. A `done` may also carry `"interrupted": true` with `spokenText` and `unsaidText` (a `voice.stop` cut the clip), or `"final": true` (the page stops taking the line). Either report of a preview carries `"preview": true`. Publishes `voice.playing` or `voice.done` with `seq`, sink `dashboard` and any `preview`. Answers `204`, `400` for any other `event` or a missing or invalid `seq` (nothing is published), or `403` for an `Origin` that is not the request's own host (a page on another site cannot post events) |
| `GET /health` | none | `ok`, for any method |
| `GET /avatar`, `HEAD /avatar` | none | The renderer page, `avatar.html` of the built UI, read on each request, with `content-security-policy` (`default-src 'self'`, `blob:` and `data:` for images and fetches only, `worker-src 'none'`, `frame-ancestors 'self'`) and `cache-control: no-cache`. While it is not built, `503` with a page titled "Avatar renderer not built" that loads nothing and names `mise run build`. The page is for an OBS Browser Source, `http://<ai-pc-ip>:3001/avatar`, or a browser tab on the owner's machine |
| `GET /ws` upgrade on `/avatar/ws` | none | The renderer relay, a WebSocket of its own, separate from `/ws`. It carries the connect pair `view` then `status`, then `frame` messages (the newest frame, never a replay) from the server, and from a loopback socket only one `model` report (`{"type":"model","version","state":"loading" or "ready" or "failed","detail"}`, `detail` cut at 200 characters). A `preview=1` query makes a settings preview, which the full surface alone accepts. The Origin and Host rules of `/ws` apply, a refused upgrade is `403`, and a cap is `503` with `retry-after: 5`: 4 renderer pages per listener, 2 previews, and 2 pages from one non-loopback address across both listeners. A message over 4096 bytes closes the socket with `1009`; more than 20 messages in a second close it with `1008`, and terminate it one second later if the close is not completed. The server pings every 10 s and closes a socket silent for 20 s, and closes one whose send has stayed buffered for 5 s. A loopback address is the owner's machine. A NAT or port-forwarding layer that makes a remote client arrive from loopback makes it look local; the dashboard cannot see that, so keep such a layer off the LAN port |
| `GET /avatar/renderer` | none, full surface only (`404` on the LAN listener) | `200` with `cache-control: no-store` and `{state, driver, fps, applied, pages, previews, maxPages, maxPreviews}`: `state` `live`, `waiting` or `off` and `driver` as the relay's status, `fps` the frames received in the last 2 s over 2 (null unless `live`), `applied` `{model, configuredModel, zoom, offsetY, turn}`, and one entry per renderer page in `pages` as `{sentFps, model, since}`, `since` the connect time in epoch milliseconds and `model` the page's last `{state, detail}` report (null for a socket that is not on loopback or has reported nothing). `maxPages` is 4 and `maxPreviews` is 2 |
| `GET /cohost/…`, `HEAD /cohost/…` | none | The built documentation site, served on the full-surface listener only (not on the second listener). It answers with the pages built by `mise run docs:build`, or, while the site is not built, with a page that says so, names `mise run docs:build` and says that `mise run app` builds the site when it starts. See [Service health](../../guide/operate/health.md) for the one page that reads `GET /services` live |
| `GET /personality` | none | The personality: the settings store's `personality` document, as `text/plain` |
| `PUT /personality` | token | Saves the request body as the `personality` document, rewrites the projections of the units that read it, and publishes `control` with `reload_personality`, so `cortex` re-reads it without a restart. Answers `204`; when the projections could not be rewritten it still answers `204` and carries the warning in an `x-cohost-warning` header. `400` with `issues` for a body the store refuses (at most 64 KiB) |

## Dashboard: operator controls

| Route | Auth | Body | What it does |
| --- | --- | --- | --- |
| `POST /control` | token | `{"cmd": "...", "id": "...", "text": "...", "target": "...", "route": ["..."], "voice": "...", "speed": 1, "preview": true}` | Publishes a `control` event. `cmd` is `mute`, `unmute`, `say`, `forget_context`, `reload_personality`, `pause`, `resume` or `set_routing`. `target` addresses one service. A `say` needs `text` (not blank) and `id`, a new UUID version 4 for each line, which becomes the line id of every event of the line (`brain.say`, `voice.*`); never reuse one, because the sinks skip a line whose id belongs to a line that already ended; `route` names the mouth outputs for it, `voice` (a voice name or blend, as the `voice.voice` setting takes) and `speed` (0.25 to 4) give that line its own voice and speed without changing a setting, `"preview": true` makes it a preview that only the dashboard tab that sent it plays and nothing else on the stream reacts to (its `route`, when given, must be `["dashboard"]`, and is set to that when absent), and its `target`, when given, is `cortex`. A `say` is answered `202` with `{"id": "..."}`, every other `cmd` `204`; a `say` without a valid `id` or `text`, a preview with any other `route`, a `route` of `["dashboard"]` without `"preview": true`, or `id`, `voice`, `speed` or `preview` on another `cmd`, is answered `400` with the reason and publishes nothing; a value the event schema refuses (a blank `voice`, a `speed` out of range, a `preview` other than `true`) is answered `500` with the error |
| `POST /mouth/routing` | token | `{"outputs": {"discord": {"enabled": true, "gain_db": 0}}}` | Re-routes `mouth` outputs without a restart by sending it a `set_routing` command. At least one output is required; `gain_db` is -40 to 12. Answers `204`, or `400` with the reason |

```bash
read -rs -p 'control token: ' token; echo
printf 'authorization: Bearer %s\n' "$token" | curl -XPOST localhost:3000/control -H @- -H 'content-type: application/json' -d "{\"cmd\":\"say\",\"id\":\"$(uuidgen)\",\"text\":\"hi\"}"
unset token
```

`read -rs` takes the token at a hidden prompt, and `curl` reads the header from its standard input (`-H @-`), so the token is in no command's arguments, where the process list would show it, and in no environment variable. A password manager's command-line tool can take the place of the prompt: pipe its output through `sed 's/^/authorization: Bearer /'` into the same `curl`.

In PowerShell, mint the id with `[guid]::NewGuid()`:

```powershell
$token = [System.Net.NetworkCredential]::new('', (Read-Host -AsSecureString 'control token')).Password
Invoke-RestMethod -Method Post http://localhost:3000/control -Headers @{ Authorization = "Bearer $token" } -ContentType 'application/json' -Body (@{ cmd = 'say'; id = [guid]::NewGuid().ToString(); text = 'hi' } | ConvertTo-Json)
```

## Dashboard: services and stack

| Route | Auth | What it does |
| --- | --- | --- |
| `GET /services` | none | `{"services": [...]}`: the derived health of each service: state, mode and dependencies, from [heartbeats](../../start/glossary.md#heartbeat) |
| `GET /services/manifest` | none | `{"units": [...]}`: each unit's config sections, the units it uses and requires, whether it honours `pause`, its test inputs and the event types that show its reaction |
| `GET /services/control` | none | `{"runtime": "compose", "advanced": false, "unlocked": false}`. `advanced` is `true` only when the dashboard was started with `mise run app --advanced`; `unlocked` is `true` when the request carries a valid session cookie (an [unlocked browser](#dashboard-unlock)); it is answered the same way in config recovery mode |
| `POST /services/<id>/start`, `/stop`, `/restart` | token | Runs the action on one service. An optional body `{"mode": "resume" or "fresh", "isolated": true}` picks the start mode and the isolation presets. Answers `200 {"ok": ...}`, `404` for an unknown service (the dashboard itself is not one), `403` for `redis` or `postgres` unless the dashboard was started with `--advanced`, `409` while another action holds the lock, `400` for a malformed body |
| `GET /stack` | none | The stack's state: [Docker](../../start/glossary.md#docker) reachability, the [containers](../../start/glossary.md#container) and the running action |
| `GET /stack/log` | token, reads included | The build log of the last Launch, Rebuild or Restart all as plain text (`text/plain; charset=utf-8`, as an attachment named `cohost-<kind>-<startedAt>.log`), while it runs and after it ends: the build output as the dashboard's build log shows it, without colours, up to the last 2 MiB, with a first line counting the earlier lines dropped when there were more. `404` when there has been none since the dashboard started. Full dashboard only. The dashboard's log, `data/logs/dashboard.log`, keeps every line |
| `POST /stack/launch`, `/rebuild`, `/stop`, `/restart`, `/consolidate` | token | Starts a whole-stack action and answers `202 {"ok": true, "action": "..."}` at once; progress shows in `GET /stack`. Answers `409` while another action runs |

Only service ids in the manifest are accepted, and nothing from a request reaches a command line except by choosing one of them. The dashboard and `cohostctl` share one lock, so while one runs an action the other refuses. See [Commands](commands.md).

## Dashboard: settings

| Route | Auth | What it does |
| --- | --- | --- |
| `GET /config/schema` | none | Every settings section with the services that read it, its JSON Schema and its secret keys |
| `GET /config/<section>` | none | `{etag, keys, unknown}`: each key's effective value and its `source` (`literal` when the store holds it, shown as `saved` on the Settings screen, or `default`), `unknown` the stored keys this build's schema does not define, and `etag` the settings store's revision. A credential is reported only as `secret: true` with `set`; its value is never returned |
| `PUT /config/<section>` | token; none for `?dryRun=1` | Body `{"etag": "...", "values": {...}, "remove": [...]}`, `remove` optional: the stored keys to remove so their defaults apply. Validates the whole configuration with the edit, writes the section to the settings store in one transaction and answers `200 {"ok": true, "etag": "...", "restart": [...], "warnings": [...]}`, where `etag` is the new revision and `restart` lists the running services that read the section. `400` carries the schema `issues` (a credential's key in `values` is one); `409` means the store changed since the `etag` was read and carries the current one. Add `?dryRun=1` to validate without writing; a dry run needs no token. A save that changes a key marked sensitive (one that decides where a credential or private data goes, such as `llm.openai.base_url`) is gated like any other save: the Settings screen shows a warning beside such a key, and the route asks for nothing more |
| `PUT /secrets/<path>` | token | Body `{"value": "..."}` sets one credential in the settings store, trimmed of surrounding whitespace and encrypted under the master key; `{"value": null}` deletes it, so every read reports it not set. `<path>` is the secret's dotted config path, for example `llm.openai.api_key`. Answers `200 {"ok": true, "set": true, "restart": [...]}`, where `restart` lists the running services that declare the credential. The value is never returned or logged. See the order of refusals below |
| `PUT /secrets` | token | Body `{"values": {"llm.bedrock.access_key_id": "...", "llm.bedrock.secret_access_key": "..."}}` (a value is a string or `null`) applies several changes in one write, all or nothing. Answers `200 {"ok": true, "set": {"<path>": true}, "restart": [...]}`. A set for `tools.servers.<name>.token` is accepted only when the stored `tools` section holds a `tools.servers` entry of that name; otherwise the whole request is answered `404 {"ok": false, "detail": "unknown secret", "paths": [...]}` naming those paths and nothing is applied. A clear (`null`) for such a path always applies, so the token of a removed server can be cleared |
| `POST /tools/answer` | token; a foreign `Origin` is `403` | Body `{"id": "...", "allow": true or false}`, where `id` is the `id` of a pending `tool.confirm` (1 to 256 characters). Publishes `tool.answer` and answers `202`; `400` for any other body, `401` with `www-authenticate: Bearer` for a missing or wrong token. The answer to a call that has already ended is published and ignored by the tools service. Full surface only |
| `GET /options/voices` | none | `{"voices": [...]}`: the voice ids [Kokoro](../../start/glossary.md#kokoro) offers, sorted, read from `<TTS_URL>/v1/audio/voices`. Only while `voice.engine` is `kokoro`; with any other engine it answers `502 {"ok": false, "detail": "no voice list for engine <name>"}` and contacts no voice server |
| `GET /options/models` | none | `{"models": [...]}`: the models installed in [Ollama](../../start/glossary.md#ollama), sorted, read from `<OLLAMA_URL>/api/tags` |
| `GET /egress` | none | `{"destinations": [...]}`: every destination private data is sent to under the stored settings, read on each request with `network.lan` applied. Each entry is `{service, data, engine, host, hosted, offLan}`: `service` is `voice`, `ears`, `eyes`, `cortex` or `tools`, `data` is `text`, `audio` or `frames`, `host` is the bare host name (or `hosted` names a hosted provider with no host), and `offLan` says whether it leaves the LAN. No secret value is ever returned. Settings that fail to load answer `500 {"ok": false, "detail": "..."}` naming the loader's error, never cached. Full dashboard only: the LAN listener answers `404` |

`PUT /config/<section>` never writes a credential and never starts or restarts a service; the change applies at each reading unit's next start. See [Configuration](config.md) for the keys.

The secret routes are served on the full dashboard only, never on the second listener. They refuse in this order: `403` for a foreign `Host` or `Origin`; `401` with `www-authenticate: Bearer` for a missing or wrong token; `413` for a body over 64 KiB; `404 {"ok": false, "detail": "unknown secret"}` for a path that is not one of the secret paths (`PUT /secrets` lists them in `paths`); `400 {"ok": false, "detail": "..."}` for a body that is not `{"value": ...}` (or `{"values": {...}}`) or a value that is empty after trimming or holds a line break or NUL. The token is checked before the path, so `PUT /secrets/access-check` with `{"value": null}` answers `404` for the right token and `401` for a wrong one and writes nothing. A failed write answers `500 {"ok": false, "detail": "..."}` and leaves the store as it was. The secret routes never start, stop or restart a service and never change a setting.

`llm.bedrock.access_key_id` and `llm.bedrock.secret_access_key` are set or cleared together: a request that would leave exactly one of them set answers `400 {"ok": false, "detail": "...", "paths": ["llm.bedrock.access_key_id", "llm.bedrock.secret_access_key"]}` and writes nothing. Use `PUT /secrets` to set or clear both in one request.

The two `GET /options/...` routes are served on the full dashboard only. They fetch the addresses `TTS_URL` and `OLLAMA_URL` name (nothing in the request changes them), read at most 1 MiB, wait at most 3 seconds, never cache, and answer `502 {"ok": false, "detail": "..."}` naming the cause (unreachable, a non-2xx status, no answer in time, too large, or a body of the wrong shape) when the server is down or answers badly.

## Dashboard: unlock

The unlock link lets the owner's browser act with the control token without the token being pasted into it. When cohost runs without a window (no display, or a window that cannot open), in normal mode and in config recovery mode for invalid settings, `mise run app` prints one line to its terminal (its standard output, never `data/logs/dashboard.log` and never the bus); when the window opens, no line is printed and the window is already unlocked:

```text
Unlock this browser: http://127.0.0.1:3000/unlock?n=<nonce>
```

The host is the full dashboard's address (`127.0.0.1` when it listens on every address) and the port `dashboard.port`. Each link works once, within 10 minutes of being made, and lives only in the dashboard's memory, so a restart ends the links it printed before. `mise run dashboard:unlock` asks the running dashboard for a fresh one, taking the control token at a hidden prompt, or from its standard input when something is piped in (see [Commands](commands.md)). In recovery mode for a damaged store, a newer store or a missing key, no link is printed and no session cookie counts: only the bearer token passes.

| Route | Auth | What it does |
| --- | --- | --- |
| `GET /unlock?n=<nonce>` | the nonce | Spends the nonce and answers `303` to `/` with `set-cookie: cohost_session=...; HttpOnly; SameSite=Strict; Path=/; Max-Age=7776000` (90 days; no `Secure`, because the dashboard serves plain HTTP), `cache-control: no-store` and `referrer-policy: no-referrer`. A missing, unknown, used or expired nonce from a browser that already holds a valid session cookie (the link opened a second time, a restored tab) answers the same `303` to `/` and sets no new cookie. Otherwise a missing, unknown, used or expired nonce answers `400` with a small HTML page that says the link is not valid (used, expired or from an earlier start), how to get a new one (`mise run dashboard:unlock`, or restart the dashboard) and links to `/`, and sets no cookie. Full surface only: the LAN listener answers `404` |
| `POST /unlock/link` | token | Makes a fresh nonce and answers `200 {"ok": true, "url": "http://127.0.0.1:3000/unlock?n=..."}` with `cache-control: no-store`, the address being the dashboard's own (`127.0.0.1` when it listens on every address); neither is logged. An unlocked browser's session cookie counts here like anywhere else, so an unlocked browser can make a link for another browser. `401` with `www-authenticate: Bearer` for a missing or wrong token. Full surface only |
| `POST /unlock/forget` | none (it only removes access); the `Origin` rule applies | Answers `204` with `set-cookie: cohost_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0`, so this browser is locked again. The Access panel's **Lock** sends it. Full surface only |

The session in the cookie is signed with the settings store's session key, which is replaced every time the control token is set, and the dashboard keeps no list of sessions: a session holds across dashboard restarts and in config recovery mode for invalid settings, and setting a new token with `mise run config:token` ends every session at once. A browser holding the cookie is unlocked for every route that needs the control token, the secret write and tool confirmations included. To lock one browser, press **Lock** in its Access panel (or clear its cookies for the dashboard's address); a copy of the cookie elsewhere stays valid until the control token is set again.

### Config recovery mode

When the dashboard starts and the settings store cannot be used, it does not exit: it runs one listener (the stored `dashboard.port`, or 3000 when the store or its `dashboard` section cannot be read) that serves the page, `/health`, `GET /services/control`, the [unlock routes](#dashboard-unlock) and the routes below, and logs `config recovery mode: <cause>, <n> problems; fix them at <url>`. The cause is the first that applies of these four:

| Cause | `cause` | What fixes it |
| --- | --- | --- |
| Damaged store (the integrity check fails, or a row does not decrypt) | `damaged-store` | Restore a listed backup or import an export; the damaged file is kept aside as `cohost.db.damaged-<stamp>` |
| Newer store (made by a newer cohost build) | `newer-store` | Update cohost; nothing on the page changes the store |
| Missing key (the master key file is missing, wrong, or readable by group or other) | `missing-key` | Enter the recovery key (from this machine only), or discard the credentials; a key file with group or other permissions is fixed with `chmod 600` and **Check again** |
| Invalid settings (stored settings fail this build's schema, as after an update) | `invalid-settings` | Set or reset each failing key |

`POST /stack/stop` stops the stack (below); the other stack routes and the service routes answer `409 {"ok": false, "detail"}` with the control plane's refusal whatever the token; every other route answers `503`. For a damaged store, a newer store or a missing key the session key cannot be read, so no unlock link is printed, no session cookie counts and every recovery write needs `Authorization: Bearer <token>`. When even the token verifier cannot be read, every recovery write answers `409` naming the host commands that fix it (`mise run config:restore`, `mise run config:import`, `mise run config:key -- --restore`), and the page shows those commands instead of controls.

| Route | Auth | What it does |
| --- | --- | --- |
| `GET /recovery` | none | In normal mode `{"active": false}`, with `"recoveryKeyUnconfirmed": true` while a recovery key made without a terminal has not been confirmed as saved. In recovery mode `{"active": true, "cause", "etag", "problems", "backups", "gated"}`: `etag` the store's revision (absent while the store cannot be read), `backups` the backup files newest first, each `{name, time}`, `gated` false when the token verifier cannot be read, and each problem `{path, message, section?, sensitive, actions: {set, reset}}`; for a cause other than invalid settings `path` is empty and both actions are false. Answers `{"active": false}` and starts the normal dashboard once nothing fails |
| `PUT /secrets/<path>` | token | The Access dialog's token check; it writes nothing and reads no body. `401` with `www-authenticate: Bearer` when it is missing or wrong, otherwise `404 {"ok": false, "detail": "unknown secret"}` for any path. Set a credential on the Settings screen once the dashboard is back |
| `POST /recovery/set` | token | Invalid settings only. Body `{"etag", "path", "value"}`. Sets one key (a string value is read as YAML when the key accepts that). `400 {"ok": false, "issues"}` for a value the key refuses; a single-value list entry `key[i]` can be set |
| `POST /recovery/reset` | token | Invalid settings only. Body `{"etag", "path"}`. Removes the stored key (a whole list for a path inside one) so its default applies |
| `POST /recovery/reset-all` | token | Invalid settings only. Body `{"etag"}`. Removes every failing key that can be reset, in one write |
| `POST /recovery/restore` | token | Damaged store, missing key or invalid settings. Body `{"backup"}`, the name of a listed backup. Restores it as `mise run config:restore` does. `404` for a name that is not listed, `400 {"ok": false, "detail"}` for a backup that fails the checks |
| `POST /recovery/import` | token | Damaged store, missing key or invalid settings. Body `{"text", "passphrase"?}`, at most 1 MiB, `text` an export. Imports it as `mise run config:import` does, `passphrase` opening its credentials. `400 {"ok": false, "issues"}` for a file that does not parse or validate, or a wrong passphrase |
| `POST /recovery/key` | token, from a loopback peer only | Missing key only. Body `{"recoveryKey"}`. Writes the key file as `mise run config:key -- --restore` does when the key matches the store; `400` naming the mismatch otherwise. From any other machine `403`, saying to restore the key on the host. No answer or log line carries the key |
| `POST /recovery/discard-credentials` | token | Missing key only. Body `{"confirm": "delete credentials"}`. Deletes every stored credential and makes a new master key, as `mise run config:reset-credentials` does; the new recovery key is printed only to the dashboard's terminal (otherwise the banner asks you to run `mise run config:key -- --show`), never sent to the page |
| `POST /recovery/key-confirmed` | token | Normal mode. Marks the recovery key as saved, which clears the banner. Answers `204` |
| `POST /stack/stop` | token | Runs `docker compose stop` for the project without reading the settings, under the lifecycle lock, and waits for it: `200 {"ok": true, "action": "stop"}`, `502 {"ok": false, "detail"}` when the command fails, `409` while another stack action holds the lock. When the store becomes usable meanwhile, the normal dashboard starts only after this answer |

Every recovery write answers `200 {"ok": true, "etag", "problems", "valid", "moved"?, "port"?}` with the problems still left (`moved` and `port`, once valid, say the normal dashboard listens on another port than the recovery listener), `409 {"ok": false, "etag"}` when the store changed since the `etag` was read, or `409 {"ok": false, "detail"}` for an action that does not apply to the current cause; when `valid` is true the normal dashboard starts in the same process. In normal mode every `POST /recovery/*` other than `key-confirmed` answers `409`.

Without the token, every recovery write answers `401` with `www-authenticate: Bearer`, whatever address the dashboard is bound to, and writes nothing; no recovery write is exempt. For invalid settings an unlocked browser's session cookie counts as the token.

## Dashboard: avatar models

The model store holds the `.vrm` files the browser renderer draws. Its files live in the dashboard's data folder, `dashboard/avatar-models/`, and the store lists only regular files whose names follow the `renderer.model` grammar (at most 80 characters, letters, digits, space, `_`, `.` and `-`, starting with a letter or digit, ending in a lower-case `.vrm`). Names compare without regard to ASCII case.

| Route | Auth | What it does |
| --- | --- | --- |
| `GET /avatar/model`, `HEAD /avatar/model` | none | The applied model's file, `model/gltf-binary`, with `etag: W/"<size hex>-<modified ms hex>"`, `cache-control: no-cache` and `x-content-type-options: nosniff`; `304` when `If-None-Match` names the etag or is `*`. `404 {"ok": false, "detail"}` when no model is applied or its file is gone. Served on both listeners |
| `GET /avatar/models` | none | `200` with `cache-control: no-store` and `{models, active, maxBytes, maxModels, maxTotalBytes}`: the stored models sorted by name, each `{name, bytes, modified, active, vrm, title, authors, license, usage, expressions}` or, for a file whose head fails the checks, the same with `error`. `active` is the applied model's name or null. `maxModels` is 20 and `maxTotalBytes` 2147483648. Full surface only |
| `GET /avatar/models/<name>`, `HEAD /avatar/models/<name>` | none | One listed model without an `error`, served as `/avatar/model` serves the applied one. `404` for a name outside the grammar, an unknown name or a model with an `error`. Full surface only |
| `POST /avatar/models?name=<name>[&replace=1]` | token; a foreign `Origin` is `403` | Stores the request body, a glTF binary [VRM](../../start/glossary.md#vrm). The name is the last path segment of `name`, reduced to the grammar (`.vrm` removed, other characters as `_`, the stem cut to 76 characters). `201 {"ok": true, "model": <entry>}`. `409` when the name is stored (without `replace=1`; the answer names it), when 20 models are stored or the total would pass 2 GiB, or when another upload is running. `413` when `Content-Length` or the body passes `dashboard.models.max_bytes`. `400` when the head is not a VRM (magic, version 2, JSON chunk first and at most 16 MiB, `VRMC_vrm` or `VRM` in `extensionsUsed`, a supported `extensionsRequired`, no Draco, KTX2 or meshopt compression, no external buffer or image) or the length differs from the header's. `408` when no byte arrives for 30 s. `507` on a full disk, `500` on other write failures. The body is streamed to a temporary `.incoming-*` file that is linked or renamed into place and removed on every failure. Full surface only |
| `DELETE /avatar/models/<name>` | token; a foreign `Origin` is `403` | Removes one stored model: `200 {"ok": true}`. `404` for a name outside the grammar or no stored model of that name, `409 {"ok": false, "detail"}` for the applied model, which stays. Full surface only |

The emotion map, the settings store's `expressions` document, has a route pair of its own. Both are served on the full surface only; the LAN listener answers them `404`.

| Route | Auth | What it does |
| --- | --- | --- |
| `GET /avatar/expressions` | none | `200` with `cache-control: no-store` and `{etag, expressions}`: the document as stored (`{}` when the store holds none) and the store's revision as the etag, the same etag `GET /config/<section>` returns |
| `PUT /avatar/expressions` | token; a foreign `Origin` is `403` | `{"etag": "<etag>", "expressions": {...}}` replaces the whole document, validated with the schema `config:import -- --expressions` uses. `200 {"ok": true, "etag", "restart", "warnings"}`: the new etag, the running units that read the document (`avatar`) to restart, and a warning when the projections could not be rewritten. `400 {"ok": false, "issues": [{"path", "message"}]}` for a body of another shape (path `""`) or a document the schema refuses (paths such as `expressions.browser.happy`); `409 {"ok": false, "etag"}` when the etag is not the current one; `413` over 64 KiB; `500 {"ok": false, "detail"}` when the store cannot be written. Never starts or restarts a unit |

A `PUT /config/renderer` (dry run included) that would leave `renderer.model` naming no stored model that loads answers `400` with an issue on `renderer.model`. A successful save sets the applied model at once, with no restart. Uploading a stored model changes no setting; replacing the applied model's file changes what `/avatar/model` serves, under a new etag.

## Dashboard: test inputs

All inject routes need the token (or a session cookie). Each answers `202 {"id": "..."}`, or `409` when the service the input is for is not running (`service not running: <unit>`).

| Route | Body or query | What it does |
| --- | --- | --- |
| `POST /inject/text` | JSON `{"level": "service" or "bus", "as": "chat", "speech", "vision" or "tool", "text": "...", "user", "platform", "isMod", "isSub", "remember", "source"}` | `service` level asks `chat` to publish the line through its real path and supports `as: chat`. `as: tool` (service level only) takes `text` as the JSON `{"tool": "...", "arguments": {...}}` of one call and asks the tools service to run it as origin `dashboard`; it answers `409` while `tools` is not running, ignores the chat fields and never remembers. `bus` level publishes `chat.message`, `speech.heard` or `vision.summary` directly with `injected: true`. `source` names a listening source and is only for `level: bus` with `as: speech`. `text` must be non-blank |
| `POST /inject/image` | The image as the body, with `Content-Type` of `image/png`, `image/jpeg` or `image/webp`. Query `user`, `remember` | Stores the upload in [Redis](../../start/glossary.md#redis) and asks `eyes` to describe it. `415` for another type, `413` over `dashboard.inject.max_image_bytes`, `400` for an empty body, `503` if the upload store is unavailable |
| `POST /inject/audio` | The clip as the body, with `Content-Type` of `audio/wav`, `audio/x-wav`, `audio/mpeg`, `audio/ogg`, `audio/webm` or `audio/mp4`. Query `target` (`ears`, the default, or `connector-discord`), `source` (a source tag, for `ears` only), `user`, `remember` | Stores the upload in Redis and asks the target to treat it as heard audio. `413` over `dashboard.inject.max_audio_bytes` |
| `POST /inject/event` | JSON `{"unit": "...", "type": "...", "data": {...}}`, at most 64 KiB | Publishes one bus event that the unit declares as a test input, after checking the unit, the type and the payload against the event's schema. `400` otherwise, with the schema `issues` |

Results of the service-level routes arrive later as `inject.result` events. See [Fake inputs](../testing/inject.md).

## Dashboard: viewers

Every route, the reads included, needs `Authorization: Bearer <token>` or an unlocked browser's session cookie, and answers `401` with `www-authenticate: Bearer` without them. `{key}` is a viewer's key as the list returns it, URL-encoded.

| Route | Body | What it does |
| --- | --- | --- |
| `GET /viewers` | Query `q` (optional) | Lists viewers, filtered by `q` |
| `GET /viewers/{key}` | | One viewer with every stored note |
| `POST /viewers/{key}/notes/{noteId}/delete` | Optional `{"reason": "..."}` | Deletes a note. A reason stops the co-host re-learning similar notes |
| `POST /viewers/deletions/{deletionId}/restore` | | Undoes a deletion |
| `POST /viewers/{key}/clear` | Optional `{"reason": "..."}` | Clears all of a viewer's notes |
| `POST /viewers/regular` | `{"regular": true, "key": "..." or "name": "..."}` | Marks someone as a regular, even before they have chatted |
| `POST /viewers/links` | `{"discordId": "...", "key": "..." or "name": "..."}` | Links a Discord user id to a chat viewer |
| `POST /viewers/links/{discordId}/delete` | | Removes the link |

Each route sends a `memory.viewers.request` and answers with the matching `memory.viewers.reply`.

## Voice

The `voice` service answers `GET` and `HEAD` only (`405` otherwise) on port 8700.

| Route | What it does |
| --- | --- |
| `GET /audio/<id>-<seq>.wav` | The WAV of one clause (`<id>` is the `brain.say` id, `<seq>` the clause number), `200` with `audio/wav`, or `404` once it has expired |
| `GET /fallback/manifest.json` | The list of spoken fallback clips |
| `GET /fallback/<name>` | One fallback clip |
| `GET /health` | `ok` |

## Ears: capture endpoint

Active when `ears.sources` includes `http`. It listens on `ears.http.host` and `ears.http.port` (`127.0.0.1:8765` by default) and answers one clip at a time.

`POST /audio` carries one clip. The body is a 16-bit WAV (`audio/wav`, `audio/x-wav` or `audio/wave`) or raw 16-bit PCM (`audio/L16` or `audio/pcm`) whose `rate` and `channels` parameters default to 16000 and 1, such as `audio/L16; rate=24000; channels=1`. Bodies are capped at 25 MiB. Query parameters: `speaker` (a name; defaults to the source) and `source` (a [connector](../../start/glossary.md#connector) tag that takes audio over HTTP; defaults to `http`). Every request needs `Authorization: Bearer <listener key>`, on loopback too. The listener key is HMAC-SHA256 keyed with the trimmed control token of the label `cohost/ears-listener/v1`, written as 64 lowercase hex digits. The settings store derives it whenever the token is set and keeps it encrypted, and the control plane delivers it to `ears` alone after the container starts, so ears never holds the token and no request carries it. A client is given the key, never the token: `mise run config:listener-key` prints it, alone on standard output, for a pipe into the client (see [Audio in](../extend/audio-in.md)). Without a delivered key every clip is answered `401`, ears logs one warning that a start through the control plane delivers the key, and `deps.http` is down. After the token is set again, **Restart all** gives ears the new key.

| Status | Meaning |
| --- | --- |
| `200 {"heard": true, "text": "..."}` | The clip was transcribed and published as `speech.heard` |
| `200 {"heard": false, "reason": "..."}` | The clip was dropped, for example as a known silence phrase |
| `400` | An unknown `source`, or audio that does not decode |
| `401` | The listener key is missing or wrong, or ears was given none |
| `404`, `405` | A path other than `/audio`, or a method other than `POST` |
| `408`, `413` | The body arrived too slowly, or is over the size cap |
| `415` | An unsupported content type |
| `502` | The [STT](../../start/glossary.md#stt) server failed |
| `503` | Too many clips are waiting |

```bash
mise run config:listener-key | sed 's/^/Authorization: Bearer /' | curl -X POST -H @- -H 'Content-Type: audio/wav' --data-binary @clip.wav 'http://127.0.0.1:8765/audio?speaker=Chris'
```
