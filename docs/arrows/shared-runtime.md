# Arrow: shared-runtime

The `@cohost/shared` package as a segment: the one implementation of each runtime concern more than one service needs (bootstrap, shutdown and heartbeat publisher, retry with backoff, missing-credentials idle plan, `control` handling, `inject.request` handling (uploads read from Redis, SHARED-INJ-004 to SHARED-INJ-013), WAV and resampling, the Discord voice session).

## Status

**Reported version:** 116 specs: 116 `[x]`, 0 `[ ]`, 0 `[D]`. A heartbeat's `version` is the workspace version, the root `package.json`'s `version` read once at module load, `unknown` when the file gives none; no environment variable sets it (SHARED-LIFE-006).

**`--config-dir`:** 116 specs: 116 `[x]`, 0 `[ ]`, 0 `[D]`. `runService` ends a start whose `--config-dir` argument is malformed with one error line and status 1 before it opens the bus or waits for credentials (SHARED-BOOT-013, config CFG-DIR-009).

**#372 settings-store:** 113 specs: 113 `[x]`, 0 `[ ]`, 0 `[D]`. Built and not yet used by `runService`: `receiveCredentials` and `checkCredentialsMessage` (`credentials.ts`, SHARED-BOOT-010) and the state-file helpers `writeStateFile` and `readStateFile` (`state.ts`, settings-store STORE-STATE-002). Open: SHARED-BOOT-002, 008, 009 and 011, the boot order for a unit that waits for its credentials, which the cut-over wires into `runService` ([settings-store.md](settings-store.md)). The status paragraphs below describe the code before that design.

**AUDITED** for the specs marked `[x]`. Spec file: 116 specs, 116 `[x]`, 0 `[ ]`, 0 `[D]`. The heartbeat interval is a fixed 5000 ms that no environment variable sets (SHARED-LIFE-007, #393). `@cohost/shared` holds the bootstrap (`runService`, which for a unit that gets a credentials message waits for it before loading its projection, SHARED-BOOT-009 to -011, for a caller that supplies its own loader waits for none, and for a program that is no unit reads no projection, SHARED-BOOT-012), lifecycle (`onShutdown`, `beforeShutdown`, `startHeartbeat`, `tracked`), `retryWithBackoff` and `singleFlight`, `startIdle`, `controlFor`, the inject handler and `subscribeInject`, `receiveCredentials` and the state-file helpers, `parseWav` / `wavWrap` / `resample`, (at the `discord-voice` subpath) `createDiscordVoiceSession`, (at the `untrusted` subpath) the untrusted text guard, and (at the package root) `parseVideoValue`.

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps | Test-annotated |
|----------|----------|-------------|----------|------|----------------|
| Service bootstrap | SHARED-BOOT-001 to SHARED-BOOT-013 | 13 | 0 | 0 | 13 |
| Lifecycle: shutdown and heartbeat | SHARED-LIFE-001 to SHARED-LIFE-015 | 15 | 0 | 0 | 15 |
| Retry with backoff | SHARED-RETRY-001 to SHARED-RETRY-007 | 7 | 0 | 0 | 7 |
| Missing-credentials idle plan | SHARED-IDLE-001 to SHARED-IDLE-006 | 6 | 0 | 0 | 6 |
| Control handling | SHARED-CTRL-001 to SHARED-CTRL-008 | 8 | 0 | 0 | 8 |
| Test injection | SHARED-INJ-001 to SHARED-INJ-014 | 14 | 0 | 0 | 14 |
| Audio | SHARED-AUDIO-001 to SHARED-AUDIO-008 | 8 | 0 | 0 | 8 |
| Discord voice session | SHARED-DVS-001 to SHARED-DVS-007 | 7 | 0 | 0 | 7 |
| Behaviour that stays in a service | SHARED-BOUND-001 to SHARED-BOUND-002 | 2 | 0 | 0 | 2 |
| Untrusted text guard | SHARED-GUARD-001 to SHARED-GUARD-031 | 31 | 0 | 0 | 31 |
| Video value | SHARED-VID-001 to SHARED-VID-002 | 2 | 0 | 0 | 2 |
| Head rotation | SHARED-ROT-001 to SHARED-ROT-003 | 3 | 0 | 0 | 3 |

**Summary:** 116 of 116 specs `[x]`; 0 `[ ]`; 0 `[D]`. `node scripts/lid-check.mjs`: 0 problems.

## References

### HLD
- docs/high-level-design.md (System Design: Module contract, Shared runtime; Segments table)

### LLD
- docs/intent/shared-runtime/shared-runtime-design.md

### EARS
- docs/intent/shared-runtime/shared-runtime-specs.md (116 specs: 116 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests (files carrying `@spec SHARED-` annotations)
- packages/shared/test/: audio, boot, boundary, control-routing, control, discord-voice, idle, inject-handler, lifecycle, retry, shutdown, untrusted, wav (`*.test.ts`)
- packages/shared/test/youtube-video.test.ts (SHARED-VID-001, -002)
- services/chat/test/inject.test.ts, services/ears/test/audio.test.ts, services/ears/test/inject.test.ts, services/eyes/test/inject.test.ts

### Code (files carrying `@spec SHARED-` annotations)
- packages/shared/src/: audio.ts, boot.ts, control.ts, discord-voice.ts, idle.ts, inject.ts, lifecycle.ts, retry.ts, untrusted.ts
- packages/shared/src/utterance.ts (`writeUtterance`, owned by shared-runtime and specified by the connections specs CONN-AUD-005 and CONN-BP-004; tested in packages/shared/test/utterance.test.ts)

## Work Required

- Untrusted guard totality and tool notice: the totality rule (SHARED-GUARD-003) and `untrustedToolNotice` (SHARED-GUARD-028 to SHARED-GUARD-030) belong to #202.

### Must Fix
None outstanding for the untrusted text guard's built surface (SHARED-GUARD-001, 002, 004 to 027).
