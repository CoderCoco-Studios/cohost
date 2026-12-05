# Arrow: config

`@cohost/config`: configuration schema and loader, service URL helpers, logger, and the user-owned personality and expressions files, plus the shipped example files.

## Status

**Reported version, built:** 282 specs: 280 `[x]`, 2 `[ ]`, 0 `[D]`; no cohost source reads `COHOST_VERSION`, which is not among the variables of CFG-ENV-012 or the internal wiring of CFG-ENV-013: a service reports the root `package.json`'s `version` (shared-runtime SHARED-LIFE-006). Open: CFG-SCH-054 and CFG-RCV-001.

**`--config-dir`, built:** 282 specs: 280 `[x]`, 2 `[ ]`, 0 `[D]`; the folder of a unit's projection is the `--config-dir` argument of the process, read by `configDir()` from `process.argv` and parsed by `config_dir_arg` in `crates/cohost-config/src/paths.rs` (CFG-DIR-001, -010); a malformed argument is an error, never a fallback (CFG-DIR-009); `CONFIG_DIR` names the folder only in the test environment, below the argument (CFG-DIR-008), and is no longer internal wiring (CFG-ENV-012, -013). Open: CFG-SCH-054 and CFG-RCV-001.

**#416 texts, built:** 282 specs: 280 `[x]`, 2 `[ ]`, 0 `[D]`; a text with an unpaired UTF-16 surrogate is refused at its key by the schema (CFG-SCH-120), a map key or an emotion name that holds one too (CFG-SCH-121), so no write of the store produces a projection with one, and a `settings.json` that holds one fails the load naming that cause (CFG-LOAD-009). The check is `parse_str` in `crates/cohost-config/src/schema/engine.rs`; the crate reads the escape from boundary JSON in `crates/cohost-config/src/json_text.rs`. Open: CFG-SCH-054 and CFG-RCV-001.

**#416 reflex pattern limits, built:** 282 specs: 280 `[x]`, 2 `[ ]`, 0 `[D]`; a reflex's `match` longer than 4096 UTF-16 code units, or with groups nested more than 255 deep, is refused with a problem that names the limit (CFG-SCH-118, CFG-SCH-119), checked in `crates/cohost-config/src/schema/js_regex.rs`. Open: CFG-SCH-054 and CFG-RCV-001.

**#393 no `.env`, built (steps 1, 3 and 4):** 274 specs: 272 `[x]`, 2 `[ ]`, 0 `[D]`; no cohost source reads the dashboard's former exposure variables, and the CFG-ENV-012 scan tolerates no pending read (CFG-ENV-008, -009, -012); the internal wiring is no setting anywhere an owner reads (CFG-ENV-013); no `.env.example` ships (CFG-USR-012 retired). Open: CFG-SCH-054 and CFG-RCV-001.

**#372 settings-store design (docs only, not built):** 268 specs: 236 `[x]`, 32 `[ ]`, 0 `[D]`; the loader reads the unit's projection and the delivered credentials; the YAML and secrets-file specs are retired (still `[ ]` while the code has them) ([settings-store.md](settings-store.md)). The status paragraphs below describe the code before that design.

Built since the one-place configuration design ([decision](../decisions/config-in-one-place.md)): the secrets file (CFG-SEC-*), the presentation table (CFG-PRES-*), the models list (CFG-MODEL-*), the override map (CFG-ISO-006) and the literal-only loader; CFG-ENV-012 is enforced by a test that scans cohost source for environment reads. The specs added since the last audit are not covered by it.

**MAPPED.** 282 specs: 280 implemented, 0 deferred, 2 gaps. Services read their unit's projection through `loadConfig` (CFG-LOAD-*) with the credentials delivered in memory (CFG-SEC-*); the YAML files, `secrets.yaml`, `COHOST_SECRETS_FILE` and their readers are gone (the CFG-DIR, CFG-SEC, CFG-RCV and CFG-USR lines that described them are retired). Every settings write of the store refuses a `${NAME}` placeholder (CFG-ENV-011, `placeholderIssues`); the settings editor (`editor.ts`) reads and edits the stored settings tree. Gaps: CFG-SCH-054 (a `chat.twitch` default test) and CFG-RCV-001's clause on a store write, which reports issues as a write result, not a `ConfigError`.

Orientation:

- Design: LLD § Files, directory resolution and seeding; Loading pipeline; Schema key groups; Environment variables; Decisions & Alternatives.
- Keys owned by other segments live in the config schema and are specified here (CFG-SCH-*), but the behaviour that reads them is the reader's: salience (SAL-*), affect (AFF-*), eyes (EYES-*), ears (EARS-*), mouth (MOUTH-*, see [mouth.md](mouth.md)), voice (VOICE-*), model-backends (LLM-*), connections (CONN-*).
- No operator setting is an environment variable: the one environment input to a setting is `COHOST_ISOLATION` (CFG-ISO-007), the service addresses are internal wiring (CFG-ENV-013), and the dashboard's exposure switches are `mise run dashboard` flags (CFG-ENV-008); CFG-ENV-012 lists every variable cohost source reads.

## References

### HLD
- docs/high-level-design.md (Segments table, platform / config)

### LLD
- docs/intent/config/config-design.md

### EARS
- docs/intent/config/config-specs.md (282 specs, prefix `CFG`: 280 `[x]`, 2 `[ ]`, 0 `[D]`; CFG-URL-003 is a retired placeholder, CFG-USR-005 does not exist, and no number is reused)

### Tests
`@spec CFG-` annotations are in:
- packages/config/test/config-clauses.test.ts
- packages/config/test/config.test.ts
- packages/config/test/config-c3.test.ts
- packages/config/test/config-barge-in.test.ts
- packages/config/test/config-connections.test.ts
- packages/config/test/config-ears-sources.test.ts
- packages/config/test/config-ears-vad.test.ts
- packages/config/test/config-mouth-outputs.test.ts
- packages/config/test/config-salience-trigger.test.ts
- packages/config/test/editor.test.ts
- packages/config/test/config-tools.test.ts (CFG-SCH-075 to CFG-SCH-096, CFG-USR-020)
- packages/config/test/config-renderer.test.ts (CFG-SCH-006, CFG-SCH-097 to CFG-SCH-101, CFG-ISO-005, CFG-ISO-011, CFG-USR-021, CFG-LOAD-008)
- packages/config/test/config-early.test.ts (CFG-SCH-102 to CFG-SCH-112)
- packages/config/test/config-secrets.test.ts (CFG-SEC-016 to CFG-SEC-018, CFG-USR-016)
- services/voice/test/kokoro-request.test.ts (CFG-SCH-029)
- packages/config/test/native-reflex-pattern.test.ts, crates/cohost-config/tests/schema.rs (CFG-SCH-004, CFG-SCH-118, CFG-SCH-119)
- crates/cohost-config/tests/yaml_read.rs (CFG-SCH-040)
- packages/config/test/native-text.test.ts, packages/config/test/native-schema.test.ts, packages/store/test/store-text.test.ts, crates/cohost-config/tests/schema.rs, crates/cohost-config/tests/projection.rs (CFG-SCH-120, CFG-SCH-121, CFG-LOAD-009)

### Code
`@spec CFG-` annotations are in:
- packages/config/src/index.ts (helpers, urls), packages/config/src/projection.ts (the projection loader), packages/config/src/logging.ts (logger)
- packages/config/src/errors.ts (`ConfigError`, CFG-RCV-001)
- packages/config/src/pipeline.ts (placeholder rejection, null dropping, isolation overrides, `parseConfigText`)
- packages/config/src/schema.ts (the facade of the Rust schema, `Emotion`)
- crates/cohost-config/src/schema/engine.rs, crates/cohost-config/src/schema/sections.rs (CFG-SCH-120, CFG-SCH-121), crates/cohost-config/src/projection.rs (CFG-LOAD-009)
- services/dashboard/src/control.ts (CFG-ENV-009)
- packages/config/src/editor.ts, packages/config/package.json, packages/config/tsconfig.json (no `CFG-` annotations)
- config/config.example.yaml, config/expressions.example.yaml, config/personality.example.md (realize CFG-ISO-004, CFG-ISO-005, CFG-USR-*; no annotations: the settings store imports them as its seed, settings-store STORE-IO-005)

## Architecture

**Purpose:** Single place that defines what a valid cohost configuration is and how it is found, seeded, interpolated, validated and cached. Dependency root of the workspace (no workspace deps; everything imports it).

**Key Components:**
1. `configDir()` / `dataDir()` / `findWorkspaceRoot()` — the `--config-dir` argument (and, in the test environment only, the `CONFIG_DIR` and `COHOST_DATA_DIR` overrides), else the nearest `pnpm-workspace.yaml` ancestor's `config/` and `data/`, else the current directory (`paths.ts`).
2. `loadConfig()` — reads the unit's projection (`settings.json` in the config directory), takes its declared sections, merges the delivered credentials at the secret paths, applies the isolation overrides by key path from `COHOST_ISOLATION` (CFG-ISO-007), validates with the schema in the config crate, and caches; an undeclared section throws on access (`projection.ts`, `pipeline.ts`). `placeholderIssues` (CFG-ENV-011) is what every settings write of the store refuses.
3. `ConfigSchema` / `ModuleSchema` / `ExpressionMapSchema` / `Emotion` — shape, defaults, backend-selection enums with blank-to-default preprocessing (`schema.ts`).
4. `loadPersonality`, `loadExpressions` — the projection's documents (`projection.ts`); the store holds and writes them.
5. `env`, `envOr`, `urls.*`, `createLogger`, `setConfigLogger` — runtime helpers used by every service (`index.ts`, `logging.ts`); `createLogger` builds the process's logging sink: the readable terminal form or JSON on stdout, and the rotated JSON file `data/logs/<program>.log`, from the `logging` section it reads itself (`logging.ts`, `log-pretty.ts`, `log-file.ts`; LLD § Logging). `findWorkspaceRoot`, `configDir` and `dataDir` live in `paths.ts`.
6. `editor.ts` — the settings editor's JSON Schema export, secret marks, the section reader and the section edit over the stored settings tree (the store validates and writes it).
7. Example files — the `config/*.example.*` files, which the settings store imports as its seed (settings-store STORE-IO-005); tests load them as fixtures.

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Config directory and seeding | CFG-DIR-001 to CFG-DIR-010 | 10 | 0 | 0 |
| Environment handling | CFG-ENV-001 to CFG-ENV-013 | 13 | 0 | 0 |
| Loading and validation pipeline | CFG-LOAD-001 to CFG-LOAD-009 | 9 | 0 | 0 |
| Credentials | CFG-SEC-001 to CFG-SEC-021 | 21 | 0 | 0 |
| Presentation table | CFG-PRES-001 to CFG-PRES-014 | 14 | 0 | 0 |
| Renderer presentation | CFG-PRES-018 to CFG-PRES-020 | 3 | 0 | 0 |
| Tools presentation | CFG-PRES-016 to CFG-PRES-017 | 2 | 0 | 0 |
| Clause settings presentation | CFG-PRES-015 | 1 | 0 | 0 |
| Models list | CFG-MODEL-001 to CFG-MODEL-002 | 2 | 0 | 0 |
| Egress destinations | CFG-EGR-001 to CFG-EGR-013 | 13 | 0 | 0 |
| Tools egress | CFG-EGR-014 to CFG-EGR-016 | 3 | 0 | 0 |
| Schema | CFG-SCH-001 to CFG-SCH-071 | 70 | 0 | 1 |
| Renderer section | CFG-SCH-097 to CFG-SCH-101 | 5 | 0 | 0 |
| Streamed-line clause settings | CFG-SCH-072 to CFG-SCH-074 | 3 | 0 | 0 |
| Tools section and reminder expiry | CFG-SCH-075 to CFG-SCH-096 | 22 | 0 | 0 |
| Backend selection and isolation presets | CFG-ISO-001 to CFG-ISO-011 | 11 | 0 | 0 |
| Logger | CFG-LOG-001 to CFG-LOG-025 | 25 | 0 | 0 |
| Logging settings | CFG-SCH-113, CFG-SCH-114, CFG-USR-022, CFG-PRES-021 | 4 | 0 | 0 |
| Service URLs | CFG-URL-001 to CFG-URL-004 | 4 | 0 | 0 |
| User-owned files | CFG-USR-001 to CFG-USR-021 (CFG-USR-005 does not exist) | 20 | 0 | 0 |
| Early-reply settings | CFG-SCH-102 to CFG-SCH-112 | 11 | 0 | 0 |
| Stack settings | CFG-SCH-115 to CFG-SCH-117, CFG-PRES-022, CFG-USR-023 | 5 | 0 | 0 |
| Reflex pattern limits | CFG-SCH-118 to CFG-SCH-119 | 2 | 0 | 0 |
| Texts | CFG-SCH-120 to CFG-SCH-121 | 2 | 0 | 0 |
| Structured errors and recovery editing | CFG-RCV-001 to CFG-RCV-006 | 5 | 0 | 1 |

**Summary:** 282 specs: 280 implemented, 2 gaps (CFG-SCH-054, CFG-RCV-001), 0 deferred. The logging design of #349 (readable terminal lines, a rotated JSON log file per program, the `logging` section replacing `LOG_LEVEL`) is built and pinned by packages/config/test/logging.test.ts, with the owner's case (an invalid config.yaml under the dashboard) in services/dashboard/test/logging.test.ts (#318 built: CFG-SEC-001, CFG-SEC-019, CFG-ENV-012). CFG-SEC-018 (a wildcard clear always works) is held by the dashboard's secret route (DASH-SET-SECRET-014); the early-reply settings (CFG-SCH-102 to 112) are built and pinned by packages/config/test/config-early.test.ts. The `live` flag is carried by `sectionPresentation` and the `GET /config/schema` answer only (CFG-PRES-019, MOD-CFG-022).

## Coverage notes

Annotated tests that cover only part of their spec line: CFG-SCH-001 (only `cohost.name`), CFG-SCH-004 (regex only), CFG-SCH-005 (only `salience.cooldown_ms`), CFG-SCH-006 (only negative `voice.speed`), CFG-URL-001 (only `urls.redis`), CFG-USR-002 (no empty-file case), CFG-ISO-001 (omitted `chat.fake.interval_ms` not asserted), CFG-ISO-003 (through `ConfigSchema`, not `loadConfig`) and CFG-LOAD-005 (one test exercises `unknownKeys` directly).

## Work Required

- Chat sources (YouTube chat design 2026-11-16): built for `chat.sources`, the `chat.youtube` section and its ranges, the `CHAT_SOURCES` override, the `chat.youtube.api_key` secret path and the example file (CFG-SCH-010, CFG-SCH-048 to CFG-SCH-054, CFG-ISO-003, CFG-ISO-007, CFG-PRES-006, CFG-USR-018). The `tools.servers.*.token` secret path (CFG-SEC-003) and the fourteen-name override map (CFG-ISO-006) are built; CFG-SEC-018's dashboard clause waits on DASH-SET-SECRET-014.
