# Arrow: dashboard

The operator's web UI and HTTP/WebSocket API: the React UI (live feed, controls, services screen with gated start/stop/restart and the stack card, test-input injection, the Viewers screen, the schema-driven Settings screen with the personality editor, the Access dialog, the browser audio sink), mouth routing, the secret write and pick-list routes, and the built docs site served at `/cohost/`. It runs as a standalone host process, outside Docker Compose, on two listeners.

## Status

**#372 settings-store design (docs only, not built):** 465 specs: 395 `[x]`, 70 `[ ]`, 0 `[D]`; the token check against the store's verifier, the store's session key, personality and secret writes to the store, recovery for three causes ([settings-store.md](settings-store.md)). The status paragraphs below describe the code before that design.

**#393 no `.env`, step 3 built:** 520 specs: 509 `[x]`, 11 `[ ]`, 0 `[D]`. The dashboard takes `--host <address>`, `--advanced` and `--open` as its own arguments and reads no environment variable for them (DASH-SRV-CTRL-003, -007, -008, -012); `mise run dashboard:unlock --host` finds it (DASH-SHELL-UNL-007); the stack snapshot carries each optional service's `derived` decision from one store read per `GET /stack`, probe and settings or secret write (DASH-HOST-STACK-018, DASH-SRV-FEED-008), the Services table shows the services the settings turn off as Off rows (DASH-HOST-UI-071), the stack card names the `removing` phase (DASH-HOST-UI-020), and the `stack` section has its page line (DASH-SET-035, MOD-CFG-001); the Access dialog and the HTTP routes page name the flags (DASH-SHELL-ACC-010, DASH-SRV-DOCS-016).

**Build log terminal (built):** The launch progress record keeps a headless terminal fed by the control plane's `BuildTerminal` (DASH-HOST-STACK-019) and a 2 MiB plain-text log (DASH-HOST-STACK-020) served at `GET /stack/log` (DASH-HOST-STACK-021, -022); `/ws` carries it as `stack-log` snapshots and 100 ms deltas (DASH-HOST-FEED-014 to -018), `stack-progress` loses its lines and gains `logLines` (DASH-HOST-FEED-013); the dialog's Build log is an xterm.js terminal with Copy, Download .log and Text view (DASH-HOST-UI-057, DASH-HOST-UI-072 to 077), with a plain line for the readiness wait and a fixed end order (DASH-HOST-STACK-023, -024) in the terminal tokens of both themes (DASH-SHELL-THEME-001, -007 to -009). Revised in place: DASH-HOST-STACK-011 to 014, -017.

**MAPPED.** 520 specs: 509 implemented, 11 gaps, 0 deferred. Launch, rebuild and restart-all progress shows in a launch progress dialog over every operator screen, driven by the `stack-progress` record and not dismissible while the action runs (DASH-HOST-UI-055 to 057, DASH-HOST-UI-060 to 064, DASH-SHELL-A11Y-005), with mute, tool confirmations and the connection state kept in reach inside it (DASH-HOST-UI-069, -070), the result beside the stack buttons follows the outcome (DASH-HOST-UI-068), and the containers without a heartbeat are Infrastructure rows of the Services table with the one-shot `models` read as completed (DASH-HOST-STACK-001, DASH-SRV-FEED-008, DASH-HOST-UI-058, DASH-HOST-UI-065 to 067). The Services screen shows one Docker restart count per row in a fixed-width table (DASH-HOST-UI-059). The dashboard runs over the settings store (#372): its entry opens the store, registers its `logging` section and refuses a `CONTROL_TOKEN` in its environment and a store with no token verifier (DASH-SRV-CTRL-002); the one gate checks a bearer against the store's verifier and a session cookie against the store's session key (DASH-SRV-CTRL-011, DASH-SHELL-UNL-005); the settings, personality and secret routes read and write the store (MOD-CFG-*, DASH-SRV-HTTP-005, -006, DASH-SECRET-*); config recovery mode covers a damaged store, a newer store, a missing key and stored settings that fail the schema, with backups, an import, the recovery key and the discard of credentials (DASH-HOST-RCV-001 to -029; the raw editor, the placeholder fallback and the secret-path rows are retired); a banner asks the owner to confirm a new recovery key (DASH-HOST-RCV-029). Eleven gaps are the renderer page specs that need a browser or GPU (DASH-AV-AVP-006 to -008, -016 to -019, -025, -031, -034, -037). Thirteen are #393 (no .env, docs only, not built): the `--host`, `--advanced` and `--open` arguments in place of environment variables (DASH-SRV-CTRL-002, -003, -007, -008, -012, DASH-SHELL-ACC-010, DASH-SHELL-UNL-007, DASH-SRV-DOCS-016), the `derived` field of the stack snapshot and the Off rows (DASH-HOST-STACK-018, DASH-SRV-FEED-008, DASH-HOST-UI-071), the `removing` launch phase (DASH-HOST-UI-020) and the `stack` page line (DASH-SET-035).

**Egress marks.** `GET /egress` answers the engine and chat-model destinations of the saved config (DASH-HOST-EGR-001 to 004), the Services screen marks the rows that leave the LAN and the Settings screen repeats the note beside the engine keys (DASH-HOST-UI-037, DASH-SET-034); `GET /options/voices` is a Kokoro list only (DASH-SET-OPT-001, DASH-SET-OPT-005).

Orientation:

- Design: LLD § The UI (technology, build and serving, theme tokens, structure, screens, access, settings screen, tests), Failure and edge behaviour, Settings routes (secret write, pick lists), Host process and stack control (starting it, listeners, stack routes), Docs site, Feed and health, Test-input injection and uploads, Viewers page; decision docs: [standalone dashboard](../intent/dashboard/decisions/standalone-dashboard.md), [UI rebuild](../intent/dashboard/decisions/dashboard-revamp.md) (options, selections and the audit of the old page).
- Cross-segment edges: stack and lifecycle actions are control-plane's (CTRL-STACK-*, CTRL-LOCK-*), uploads are read by eyes and ears (SHARED-INJ-005), the settings editor's routes, the manifest's pause and test descriptors are module-contract's (MOD-CFG-*, MOD-PAUSE-*, MOD-TEST-*), and the settings screen's presentation metadata and `secrets/secrets.yaml` are the config segment's, and `POST /mouth/routing` feeds mouth (MOUTH-LIVE-*). The served docs are docs-site's build (DOCS-*), rebuilt when they changed by deployment's `mise run dashboard` (DEPLOY-HOST-001); docs-site's live health component reads `GET /services` and keeps the `#the-states` anchor the Services screen links (DOCS-LIVE-*).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard; Cross-cutting: audio sink arbitration, service health and control, test injection)

### LLD
- docs/intent/dashboard/dashboard-design.md
- docs/intent/dashboard/decisions/standalone-dashboard.md
- docs/intent/dashboard/decisions/dashboard-revamp.md

### EARS
- docs/intent/dashboard/dashboard-specs.md (520 specs, prefix `DASH`: 509 `[x]`, 11 `[ ]`, 0 `[D]`; DASH-SRV-CTRL-009, -010, DASH-HOST-007, DASH-SHELL-UI-029, DASH-SET-SECRET-004 and DASH-SHELL-ACC-009 are retired (#370); DASH-SRV-DOCS-009, -014, DASH-SRV-BUILD-001, -005 and DASH-AV-AVP-001 name the mise tasks of deployment #344; DASH-CTRL-006 is retired, and DASH-SRV-INJ-007 and DASH-SHELL-UI-016 are retired placeholders, no number is reused)

### Tests
`@spec DASH-` annotations are in:
- services/dashboard/test/applied-view.test.ts, models.test.ts, models-upload.test.ts, models-applied.test.ts, models-transport.test.ts (the avatar model store, DASH-MDL and the applied view), body.test.ts, control.test.ts, dev-proxy.test.ts, docs-script.test.ts, docs.test.ts, egress.test.ts, feed.test.ts, host-docs.test.ts, host.test.ts, inject-connector.test.ts, inject-event.test.ts, inject.test.ts, options.test.ts, root-scripts.test.ts, routes.test.ts, routing.test.ts, secrets.test.ts, service.test.ts, stack-lock.test.ts, stack-progress.test.ts, stack-rebuild.test.ts, stack.test.ts, static.test.ts, uploads.test.ts, viewers.test.ts, ws-origin.test.ts
- services/dashboard/test/ui/*.test.tsx (the React UI on `happy-dom` and Testing Library, and the renderer page's pure modules: `avatar-pose`, `avatar-motion`, `avatar-loader`, `avatar-session`, `notices`, `build`; `access`, `access-dialog`, `api`, `audio`, `components-display`, `components-form`, `dialog`, `egress-note`, `feed`, `live-avatar`, `live-feed`, `live-inject`, `live-say`, `personality`, `pickers`, `routes`, `services`, `services-infra`, `services-stack`, `services-table`, `launch-modal`, `services-test-sheet`, `settings-model`, `settings-page`, `settings-real`, `settings-secrets`, `shell`, `sink`, `stylesheet`, `theme`, `tokens`, `viewers`)
- packages/control/test/derived-lists.test.ts
- Out of segment, cited only: packages/config/test/config.test.ts (DASH-SRV-SINK-004 via `urls.voice()`)

### Code
`@spec DASH-` annotations are in:
- services/dashboard/src/recovery.ts and services/dashboard/ui/src/app/RecoveryScreen.tsx (config recovery mode, DASH-RCV-*)
- services/dashboard/src/applied.ts, model-routes.ts, models.ts (the avatar model store, its routes and the applied view), args.ts, body.ts, control.ts, docs.ts, egress.ts, feed.ts, health.ts, host.ts, index.ts, inject.ts, options.ts, routes.ts, routing.ts, secrets.ts, service.ts, settings.ts, stack.ts, static.ts, uploads.ts, viewers.ts
- services/dashboard/ui/ (the renderer page under `src/avatar/` (pure modules plus the thin WebGL layer in `scene.ts` and the entry `main.ts`), `avatar.html`, `notices.ts` (the third-party notices, used by the Vite plugin), the React app: `src/app` shell and Access dialog, `src/screens` Body, Services, Viewers and Settings, `src/components`, `src/state`, `src/styles`, `index.html`, `vite.config.ts`, `dev-proxy.ts`, `tsconfig.json`)
- services/dashboard/package.json, services/dashboard/tsconfig.json (no annotations)

## Architecture

**Purpose:** Give the operator one place to watch the stack, steer it, and feed it test inputs, and let a browser (or OBS Browser Source) play the co-host's voice.

**Key Components:**
1. `index.ts` — one call to the shared bootstrap `runService`; `service.ts` supplies `main`: tracker, control setup, upload limits, the stack service, the feed, both listeners and the shutdown step.
2. `host.ts` — the full-surface and LAN listeners, the LAN allow-list, the Host and Origin checks, port resolution.
3. `routes.ts` — `createDashboardHandler`: all HTTP routes, the bearer gate, the audio proxy, lifecycle body parsing and refusal mapping; `body.ts` is the shared body reader.
4. `feed.ts` — `createFeed`: shared `bus.tail`, 60-event backfill per client, health stream seeding and tailing, `services` and `stack` pushes, the 1 s staleness tick, bus reachability.
5. `stack.ts` — `StackService`: the stack probe, the one action slot, the last result, and the launch progress record (rows, the build terminal with its headless `@xterm/headless` replica, the plain-text log, the failure) pushed as `stack-progress` and `stack-log` (DASH-HOST-STACK-011 to 017, -019 to 024, DASH-HOST-FEED-013 to 018).
6. `args.ts` and `control.ts` — the start flags `--host`, `--advanced`, `--open` (DASH-SRV-CTRL-012) and `setupControl`, which takes the first two: builds `ServiceController` (from `@cohost/control`) with a `service.lifecycle` audit publisher.
7. `inject.ts` + `uploads.ts` — `/inject/*`; the upload size caps and TTL, with the bytes written to Redis through `Bus.putUpload`.
8. `routing.ts`, `settings.ts`, `viewers.ts` — `POST /mouth/routing`, the settings editor routes, the `/viewers` routes.
9. `health.ts` — constant heartbeat spec (live, no deps).
10. `ui/` — the React app built by Vite into `dist-ui/`: shell (header, hash routes, shortcuts, dialogs), the Body page, the Services, Viewers and Settings screens, the Access dialog, the audio sink and sink view, the theme tokens; served through `static.ts`, the static-file helper it shares with `docs.ts`.
11. `docs.ts` — `handleDocs`: serves `docs/.vitepress/dist` under `/cohost/` on the full surface (resolution, path guard, MIME types, caching, not-built page); tests in `test/docs.test.ts`.
12. `secrets.ts`, `options.ts`, `settings.ts` — `PUT /secrets/:path` and `PUT /secrets`, `GET /options/voices` and `GET /options/models`, and the settings editor routes.
13. `egress.ts` — `GET /egress`: `egressDestinations` over the config the loader reads per request.
14. `models.ts`, `model-routes.ts`, `applied.ts` — the avatar model store (`<dataDir>/dashboard/avatar-models/`: listing, the glTF head checks and metadata, derived upload names), its HTTP routes (`GET /avatar/model`, `GET`/`POST /avatar/models`, `GET`/`DELETE /avatar/models/<name>`: the streamed upload with its temporary file, idle timer, limits and commit under one lock) and the applied view (the model and framing set at start and after each `renderer` save; `settings.ts` runs the DASH-AV-MDL-037 check and sets the view).
15. `avatar-relay.ts` — the renderer relay: `/avatar/ws` on both listeners (admission with the 503 caps, the frame reader started by the first socket and stopped by the last, one slot per message type per socket with a 5 s stuck-send rule, ping and silence, the state of the Engine's `avatar.state` and frames, the inbound model report from loopback only, the rate limit), `GET /avatar/renderer`, and the applied-view push; its clock is injected. `static.ts` serves `GET`/`HEAD /avatar` with the Content-Security-Policy. Tests: `test/relay-rig.ts`, `relay-socket.test.ts`, `relay-messages.test.ts`, `relay-status.test.ts`, `relay-routes.test.ts`, and `packages/control/test/config.test.ts` for `isLoopbackPeer`.

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| HTTP routes | DASH-SRV-HTTP-001 to DASH-SRV-HTTP-017 | 17 | 0 | 0 |
| Audio proxy and sink | DASH-SRV-SINK-001 to DASH-SAY-SINK-008 | 7 | 1 | 0 |
| WebSocket feed | DASH-SRV-FEED-001 to DASH-HOST-FEED-018 | 18 | 0 | 0 |
| Control gating | DASH-SRV-CTRL-001 to DASH-SRV-CTRL-012 (006 retired) | 11 | 0 | 0 |
| Service lifecycle | DASH-SRV-SVC-001 to DASH-SRV-SVC-004 | 4 | 0 | 0 |
| Mouth routing | DASH-SRV-ROUTE-001 to DASH-SRV-ROUTE-003 | 3 | 0 | 0 |
| Test-input injection | DASH-SRV-INJ-001 to DASH-SRV-INJ-012 | 12 | 0 | 0 |
| Upload store (Redis) | DASH-SRV-UPL-001 to DASH-SRV-UPL-003 | 3 | 0 | 0 |
| Web page | DASH-SHELL-UI-001 to DASH-HOST-UI-037 (016 retired), DASH-BODY-UI-078 to DASH-BODY-UI-080 | 39 | 1 | 0 |
| Streamed lines on the page | DASH-SAY-UI-038 to DASH-SAY-UI-054 | 17 | 0 | 0 |
| Launch progress dialog and Infrastructure rows | DASH-HOST-UI-055 to DASH-HOST-UI-077 | 23 | 0 | 0 |
| Host process and listeners | DASH-HOST-001 to DASH-HOST-010 | 10 | 0 | 0 |
| Stack control and launch progress record | DASH-HOST-STACK-001 to DASH-HOST-STACK-024 | 24 | 0 | 0 |
| Docs site | DASH-SRV-DOCS-001 to DASH-SRV-DOCS-016 | 16 | 0 | 0 |
| Viewers page | DASH-VIEWERS-001 to DASH-VIEWERS-023 | 23 | 0 | 0 |
| Build and serving | DASH-SRV-BUILD-001 to DASH-AV-BUILD-011 | 11 | 0 | 0 |
| Secret write | DASH-SET-SECRET-001 to DASH-SET-SECRET-015 | 15 | 0 | 0 |
| Pick lists | DASH-SET-OPT-001 to DASH-SET-OPT-005 | 5 | 0 | 0 |
| Egress marks | DASH-HOST-EGR-001 to DASH-HOST-EGR-004 | 4 | 0 | 0 |
| Access dialog | DASH-SHELL-ACC-001 to DASH-SHELL-ACC-012 | 12 | 0 | 0 |
| Unlock link | DASH-SHELL-UNL-001 to DASH-SHELL-UNL-015 | 15 | 0 | 0 |
| Navigation and shortcuts | DASH-SHELL-NAV-001 to DASH-SHELL-NAV-004 | 4 | 0 | 0 |
| Theme | DASH-SHELL-THEME-001 to DASH-SHELL-THEME-011 | 11 | 0 | 0 |
| Accessibility and layout | DASH-SHELL-A11Y-001 to DASH-SHELL-A11Y-008 | 8 | 0 | 0 |
| Settings screen | DASH-SET-001 to DASH-SET-035 | 35 | 0 | 0 |
| Health | DASH-SRV-HEALTH-001 | 1 | 0 | 0 |
| Tools settings and confirmation | DASH-SET-TOOL-001 to DASH-SET-TOOL-026 | 26 | 0 | 0 |
| Avatar renderer: applied view and relay | DASH-AV-AVR-001 to DASH-AV-AVR-035 (022, 025 absent) | 33 | 0 | 0 |
| Avatar renderer: model files | DASH-AV-MDL-001 to DASH-AV-MDL-037 | 37 | 0 | 0 |
| Avatar renderer: the page | DASH-AV-AVP-001 to DASH-AV-AVP-040 | 29 | 0 | 11 |
| Avatar renderer: settings and visibility | DASH-AV-AVS-001 to DASH-AV-AVS-011 | 11 | 0 | 0 |
| Config recovery mode | DASH-HOST-RCV-001 to DASH-HOST-RCV-029 | 29 | 0 | 0 |
| Body page | DASH-BODY-001 to DASH-BODY-046 | 44 | 0 | 2 |
| Event flow | DASH-BODY-FLOW-001 to DASH-BODY-FLOW-021 | 21 | 0 | 0 |
| Labs | DASH-BODY-LAB-001 to DASH-BODY-LAB-132 (42 IDs) | 35 | 7 | 0 |
| Say path | DASH-SAY-001 to DASH-SAY-023 | 7 | 16 | 0 |



**Summary:** 650 specs: 612 implemented, 25 deferred (the say timeline, Preview and the per-line voice and speed, which wait on event-bus and cortex; the Attention lab's focus match; the Services test sheet's Spine link), 13 gaps (11 renderer checks that need a browser or GPU; the figure's Holo Classic look DASH-BODY-011 and its parallax DASH-BODY-044, checked by eye). The Body page (`services/dashboard/ui/src/screens/body/`) is the dashboard's home: the part map `parts.ts`, the event flow `flow.ts` and `packets.ts`, the feed's scoping `feedScope.ts`, the status strip's `tiles.ts`, the Wiring lists `wiring.ts`, the figure `Figure.tsx` and one module per lab under `labs/`; the say-body checks are `sayRefusal` in `services/dashboard/src/routes.ts`. The secret route writes `secrets/secrets.yaml` and offers restarts by the manifest `secrets` lists (DASH-SET-SECRET-001, -002, -008, -009, -012, -013; #318; `services/dashboard/src/secrets.ts`). The avatar model store, its routes and the applied view (DASH-AV-MDL-001 to 037, the applied lines DASH-AV-AVR-023, 024, 026 to 029, and DASH-SRV-HTTP-015) are implemented in `services/dashboard/src/models.ts`, `model-routes.ts` and `applied.ts`. The avatar relay (`services/dashboard/src/avatar-relay.ts`: DASH-AV-AVR-001 to 021 and 030 to 035, `GET /avatar/renderer`, `GET`/`HEAD /avatar`, and the relay's listener and shutdown steps of DASH-HOST-002, DASH-SRV-CTRL-005, DASH-SRV-HTTP-010 and -016) is implemented and tested by `services/dashboard/test/relay-*.test.ts`. The renderer page (DASH-AV-AVP-003 to 040) is built under #218 in `services/dashboard/ui/src/avatar/`, and its browser and GPU checks are the owner's manual list. The settings and Mouth-lab status (DASH-AV-AVS-001 to 011, #219) are implemented in `services/dashboard/ui/src/screens/settings/` (`AvatarRenderer.tsx`, `AvatarModels.tsx`, `AvatarPreview.tsx`, `RendererStatus.tsx`) and `screens/body/labs/AvatarSection.tsx`, tested by `test/ui/settings-avatar.test.tsx` and `mouth-avatar.test.tsx`; the Settings and Mouth-lab specs DASH-SET-002, DASH-SET-018 and DASH-SAY-UI-054 are implemented under the same issue. The streamed-line page specs (DASH-SAY-UI-038 to DASH-SAY-UI-054) are implemented. The clause specs of the streamed-speech design (CLAUSE, STREAM, REL and the per-segment streamed-line sections) are gaps. `node scripts/lid-check.mjs` finds no reverse orphans.

## Coverage notes

DASH-AV-AVR-014 is met with a bound: the bus gives no callback for a failed frame read, so the relay cannot observe the failure; it sends no frame, and the state reads `live` for at most 1 s after the last frame and `waiting` or `off` from then on. Implemented without a test `@spec` annotation: the plain-text half of DASH-AV-AVR-017 (the screens show `detail` through `textContent`; the cut at 200 characters is annotated and tested), DASH-SRV-SINK-004 (its behaviour is `urls.voice()`, tested in `packages/config/test/config.test.ts`) and DASH-SRV-DOCS-013 to 016 (docs-page content, checked by the docs build). Manual checks for what an emulated DOM cannot cover (autoplay, OBS, 320 px layout, keyboard and screen-reader passes) are listed in the LLD's Manual verification and on the docs site's Single-PC checklist (`docs/advanced/testing/single-pc.md`).
