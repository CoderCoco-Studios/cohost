# Arrow: native-core

The configuration loader, the settings store and the control plane's service and stack control as pure Rust crates with napi wrappers, so the Rust dashboard server and the TypeScript services share one implementation of each.

## Status

**MAPPED** — 38 specs: 0 implemented, 38 gaps, 0 deferred; code has started. Config pass slice 1 is built: the crates `cohost-config` and `cohost-config-node`, the facade's addon loader and the generated constants, with paths and atomic writes running in Rust (their CFG-DIR and STORE-PROJ-002 behavior is covered by Rust tests and the existing TypeScript tests). Slice 2 is built: the Rust schema (every section, default, bound and rule of the zod schema), `validate`-style parsing, the generated JSON Schema, types and constants, and a differential test that runs the same inputs through Rust and zod. The zod schema stays until slice 5, because the editor, presentation and loader (slices 3 and 4) still read it; the bus takes `Emotion` from `constants.js` when zod leaves (CORE-SCH-004). Slice 3 is built: the YAML reader, the isolation overrides, the placeholder and unknown-key checks, the pipeline on a YAML text, the secret-path helpers, the unit declarations, and the projection loader and document readers in Rust, with the cache, the section guard and the logging of the loader's warnings left in the TypeScript facade. Slice 4a is built: the egress judgement, the Ollama model list, the personality outbox and the presentation table (kept as `crates/cohost-config/src/presentation.json`, now the table's source) run in Rust. Slice 4b is built: the settings editor (the JSON Schema of a section, the key lists, the presentation join, reading and applying a section, the typed-input rules) and a YAML writer in the style of the `yaml` package, both in Rust. Slice 5 is built: zod is gone from the repository's config package, `ConfigSchema` and its relatives are the Rust schema behind `parseConfig`, `safeParseConfig` and `configSection`, the bus builds its `Emotion` enum from the generated `EMOTIONS`, and the config segment's design describes the Rust implementation. The gate's figures are below. The store pass has started: its design and specs name the crate, and slice 1 is built (`cohost-store`: the database module with `rusqlite` and bundled SQLite, the pragmas, the integrity check, transactions and the online backup, and the master key file and the AES-256-GCM encryption of a value, with 19 Rust tests). Slices 2 to 5 of the store pass and the control pass are not started; the CORE specs stay `[ ]` until a crate's pass is complete. The first of three epics for the desktop app (#365): these crates, then the Rust dashboard server (#417), then the app. Delivery order: config, store, control.

## Orientation

- Design: [native-core-design.md](../intent/native-core/native-core-design.md), with the HLD's Native layer and tenets 11, 12 and 14.
- Cross-segment edges: the behavior stays with config (`CFG-*`), settings-store (`STORE-*`) and control-plane (`CTRL-*`); this segment owns layout, the boundary, generated types and build wiring. Those three segments' documents still describe the TypeScript implementation (zod, `node:sqlite`, the package layout); each crate's pass updates its segment's design and specs for the language change, and that cascade has not been made.
- The gate baseline (CORE-GATE-002): the TypeScript figures recorded here before each crate's code lands.

  **Config** (`@cohost/config`), measured at commit `2063891` on Node 26.13.1, x86_64 Linux, 4 cores; the projection is `config/config.example.yaml` split into the 23 sections of `SECTION_PATHS`, unit `dashboard`:

  | Figure | Median | 95th percentile | Runs |
  |---|---|---|---|
  | Empty `node -e 0` process, for reference | 31.3 ms | 36.6 ms | 30 |
  | Process start to the first `loadConfig` returning, importing `@cohost/config` | 194.2 ms | 218.5 ms | 30 |
  | `loadConfig` with `force`, in process | 0.585 ms | 1.067 ms | 300 |
  | `parseConfigText` on the example file, in process | 4.818 ms | 7.124 ms | 300 |

  The benchmark is `mise run bench:config` (`scripts/dev/config-bench.ts`): it measures the same three figures and exits 1 when a median or a 95th percentile is greater than the row above (CORE-GATE-003). The config crate's figures at the end of its pass (commit `b577ca4`, zod gone from the package, same machine and Node):

  | Figure | Median | 95th percentile |
  |---|---|---|
  | Process start to the first `loadConfig` returning, importing `@cohost/config` | 79.1 ms | 98.3 ms |
  | `loadConfig` with `force`, in process | 0.540 ms | 0.656 ms |
  | `parseConfigText` on the example file, in process | 0.956 ms | 1.164 ms |

  The gate passes. The in-process `loadConfig` median has the smallest margin (0.540 against 0.585 ms), so a loaded machine can push one run over it; rerun on a quiet one before reading a failure as a regression.

## References

### HLD
- docs/high-level-design.md (Segments table, platform: native-core; Native layer; tenets 11, 12 and 14)

### LLD
- docs/intent/native-core/native-core-design.md

### EARS
- docs/intent/native-core/native-core-specs.md (38 specs, prefix `CORE`: 0 `[x]`, 38 `[ ]`, 0 `[D]`)

### Tests
- packages/config/test/native-core-layout.test.ts (layout and build; todo tests until each crate's pass), packages/config/test/native-facade.test.ts (addon loading), packages/config/test/native-numbers.test.ts (a number that is not finite across the boundary), packages/config/test/native-text.test.ts and crates/cohost-config/tests/json_text.rs (a text with an unpaired surrogate across the boundary), packages/config/test/native-schema.test.ts (the schema), packages/config/test/native-reflex-pattern.test.ts (a reflex's pattern), packages/config/test/native-yaml.test.ts (the YAML reader), packages/config/test/native-generated.test.ts (the generated files), crates/cohost-config/tests/ (errors, paths, atomic, schema, pipeline, projection, the YAML reader's rules)

### Code
- crates/cohost-config, crates/cohost-config-node, packages/config/src/native.ts (paths, atomic writes, the error JSON, the version check, the schema and its generated files, the YAML reader, the pipeline, the unit declarations and the projection loader)

## Architecture

**Purpose:** Give each of the three TypeScript packages one Rust implementation that the Rust server links directly and TypeScript calls through a thin addon.

**Key components:** the three pure crates, the three wrappers and their facades, the Rust-owned schema with its generated JSON Schema and types, the one validate call, the error and load rules of the boundary, and the measured gate.
