# Arrow: config

`@cohost/config`: configuration schema and loader, service URL helpers, logger, and the user-owned personality and expressions files, plus the shipped example files.

## Status

**MAPPED.** 286 specs: 281 `[x]`, 5 `[ ]`, 0 `[D]`. The gaps are CFG-SCH-054 (a `chat.twitch` default test), CFG-RCV-001's clause on a store write, which reports issues as a write result, not a `ConfigError`, and the one-operator-surface work ([decision](../decisions/one-operator-surface.md)): three texts and lists that still name a removed program (CFG-ENV-012's `EDITOR`, CFG-LOAD-007's message, CFG-PRES-022's `about`). The specs added since the last audit are not covered by it.

- **Loading.** Services read their unit's projection through `loadConfig` (CFG-LOAD-*) with the credentials delivered in memory (CFG-SEC-*); the loader reads literals only, and no YAML file or credentials file is read at run time (the CFG-DIR, CFG-SEC, CFG-RCV and CFG-USR lines that described them are retired). The folder of a unit's projection is the `--config-dir` argument of the process, read by `configDir()` from `process.argv` and parsed by `config_dir_arg` in `crates/cohost-config/src/paths.rs` (CFG-DIR-001, -010); a malformed argument is an error, never a fallback (CFG-DIR-009), and `CONFIG_DIR` names the folder only in the test environment, below the argument (CFG-DIR-008).
- **Texts and patterns.** A text with an unpaired UTF-16 surrogate is refused at its key by the schema (CFG-SCH-120), a map key or an emotion name that holds one too (CFG-SCH-121), so no write of the store produces a projection with one, and a `settings.json` that holds one fails the load naming that cause (CFG-LOAD-009); the check is `parse_str` in `crates/cohost-config/src/schema/engine.rs`, and the crate reads the escape from boundary JSON in `crates/cohost-config/src/json_text.rs`. A reflex's `match` longer than 4096 UTF-16 code units, or with groups nested more than 255 deep, is refused with a problem that names the limit (CFG-SCH-118, CFG-SCH-119; `crates/cohost-config/src/schema/js_regex.rs`).
- **Environment.** CFG-ENV-012 lists every variable cohost source reads and is enforced by a test that scans the source for environment reads, with no pending read tolerated; the internal wiring is no setting anywhere an owner reads (CFG-ENV-013); no source reads `COHOST_VERSION` (a service reports the root `package.json`'s `version`, shared-runtime SHARED-LIFE-006) or a variable for the dashboard's exposure (CFG-ENV-008, -009); no `.env.example` ships.
- **Editor and presentation.** Every settings write of the store refuses a `${NAME}` placeholder (CFG-ENV-011, `placeholderIssues`); the settings editor (`editor.ts`) reads and edits the stored settings tree; the presentation table (CFG-PRES-*), the models list (CFG-MODEL-*) and the override map (CFG-ISO-006) are built.

Orientation:

- Design: LLD § Files, directory resolution and seeding; Loading pipeline; Schema key groups; Environment variables; Decisions & Alternatives.
- Keys owned by other segments live in the config schema and are specified here (CFG-SCH-*), but the behaviour that reads them is the reader's: salience (SAL-*), affect (AFF-*), eyes (EYES-*), ears (EARS-*), mouth (MOUTH-*, see [mouth.md](mouth.md)), voice (VOICE-*), model-backends (LLM-*), connections (CONN-*).
- No operator setting is an environment variable: the one environment input to a setting is `COHOST_ISOLATION` (CFG-ISO-007), the service addresses are internal wiring (CFG-ENV-013), and the dashboard's exposure switches are `mise run app` flags (CFG-ENV-008); CFG-ENV-012 lists every variable cohost source reads.

## References

### HLD
- docs/high-level-design.md (Segments table, platform / config)

### LLD
- docs/intent/config/config-design.md

### EARS
- docs/intent/config/config-specs.md (286 specs, prefix `CFG`: 281 `[x]`, 5 `[ ]`, 0 `[D]`; CFG-URL-003 is a retired placeholder, CFG-USR-005 does not exist, and no number is reused)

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
- crates/cohost-dashboard/src/start.rs (CFG-ENV-009)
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
| Environment handling | CFG-ENV-001 to CFG-ENV-013 | 12 | 0 | 1 |
| Loading and validation pipeline | CFG-LOAD-001 to CFG-LOAD-009 | 8 | 0 | 1 |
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
| Stack settings | CFG-SCH-115 to CFG-SCH-117, CFG-PRES-022, CFG-USR-023 | 4 | 0 | 1 |
| Desktop audio helper settings, the help of the listener's address | CFG-SCH-122, CFG-PRES-023, CFG-PRES-024, CFG-USR-024 | 4 | 0 | 0 |
| Reflex pattern limits | CFG-SCH-118 to CFG-SCH-119 | 2 | 0 | 0 |
| Texts | CFG-SCH-120 to CFG-SCH-121 | 2 | 0 | 0 |
| Structured errors and recovery editing | CFG-RCV-001 to CFG-RCV-006 | 5 | 0 | 1 |

**Summary:** 286 specs: 281 implemented, 5 gaps (CFG-SCH-054, CFG-RCV-001, CFG-ENV-012, CFG-LOAD-007, CFG-PRES-022), 0 deferred. The desktop audio helper's section `desktop_audio` (`autostart`, `device`) is built: the schema in `crates/cohost-config/src/schema/sections.rs`, its presentation entry and its block in `config/config.example.yaml`, pinned by packages/config/test/config-desktop-audio.test.ts and crates/cohost-config/tests/schema.rs (CFG-SCH-122, CFG-PRES-023, CFG-USR-024, CFG-PRES-007). Logging (readable terminal lines, a rotated JSON log file per program, the `logging` section) is built and pinned by packages/config/test/logging.test.ts and crates/cohost-dashboard/tests/logging.rs. CFG-SEC-018 (a wildcard clear always works) is held by the dashboard's secret route (DASH-SET-SECRET-014); the early-reply settings (CFG-SCH-102 to 112) are built and pinned by packages/config/test/config-early.test.ts. The `live` flag is carried by `sectionPresentation` and the `GET /config/schema` answer only (CFG-PRES-019, MOD-CFG-022).

## Coverage notes

Annotated tests that cover only part of their spec line: CFG-SCH-001 (only `cohost.name`), CFG-SCH-004 (regex only), CFG-SCH-005 (only `salience.cooldown_ms`), CFG-SCH-006 (only negative `voice.speed`), CFG-URL-001 (only `urls.redis`), CFG-USR-002 (no empty-file case), CFG-ISO-001 (omitted `chat.fake.interval_ms` not asserted), CFG-ISO-003 (through `ConfigSchema`, not `loadConfig`) and CFG-LOAD-005 (one test exercises `unknownKeys` directly).

## Work Required

- CFG-SCH-054: a test that an absent `chat.twitch` is filled with every default.
- CFG-RCV-001: the clause on a store write, which reports the issues of the settings as a write result, not a `ConfigError`.
