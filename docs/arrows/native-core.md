# Arrow: native-core

The configuration loader, the settings store and the control plane's service and stack control as pure Rust crates with napi wrappers, so the Rust dashboard server and the TypeScript services share one implementation of each.

## Status

**MAPPED** — 38 specs: 0 implemented, 38 gaps, 0 deferred; code has started. Config pass slice 1 is built: the crates `cohost-config` and `cohost-config-node`, the facade's addon loader and the generated constants, with paths and atomic writes running in Rust (their CFG-DIR and STORE-PROJ-002 behavior is covered by Rust tests and the existing TypeScript tests). Slice 2 is built: the Rust schema (every section, default, bound and rule of the zod schema), `validate`-style parsing, the generated JSON Schema, types and constants, and a differential test that runs the same inputs through Rust and zod. The zod schema stays until slice 5, because the editor, presentation and loader (slices 3 and 4) still read it; the bus takes `Emotion` from `constants.js` when zod leaves (CORE-SCH-004). Slice 3 is built: the YAML reader, the isolation overrides, the placeholder and unknown-key checks, the pipeline on a YAML text, the secret-path helpers, the unit declarations, and the projection loader and document readers in Rust, with the cache, the section guard and the logging of the loader's warnings left in the TypeScript facade. Slice 4a is built: the egress judgement, the Ollama model list, the personality outbox and the presentation table (kept as `crates/cohost-config/src/presentation.json`, now the table's source) run in Rust. Slice 4b is built: the settings editor (the JSON Schema of a section, the key lists, the presentation join, reading and applying a section, the typed-input rules) and a YAML writer in the style of the `yaml` package, both in Rust. Slice 5 is built: zod is gone from the repository's config package, `ConfigSchema` and its relatives are the Rust schema behind `parseConfig`, `safeParseConfig` and `configSection`, the bus builds its `Emotion` enum from the generated `EMOTIONS`, and the config segment's design describes the Rust implementation. The gate's figures are below. The store pass is built (`cohost-store` and `cohost-store-node`, with 100 Rust tests and the package's existing TypeScript tests running against the facade): the database module, the master key and AES-256-GCM values, the one write with its validation through `cohost-config`, the reads, recovery and backups, the control token with its scrypt verifier and bearer gate, projections, credentials messages, the reflection outbox, export, import and seeding, and `peekStore` and `checkStore`. The facade `@cohost/store` loads the addon from `build/native/`, passes JSON, rethrows `StoreError`s and writes the recovery-key notice and warnings the addon collected; the TypeScript store implementation is deleted. The store's gate figures are below and the gate passes. The control pass has its design and specs (jobs and polling for long actions, the controller linking `cohost-bus`, the tracker handle, CORE-BND-011 to 013 and CORE-TS-003). The `cohost-control` crate holds the pure ports (manifest, controller, Compose builder, exec, runtime, stack, lock, provisioner, build events, progress and terminal, health tracker and healthcheck, latency report, config gate and configuration helpers, and the bus link); the wrapper, the facade swap, the deletion of the TypeScript and the crate's gate figures are not built, and wait for the Rust dashboard server's cutover (the Node dashboard, the package's main caller, is deleted there). The CORE specs stay `[ ]` until it is complete. The first of three epics for the desktop app (#365): these crates, then the Rust dashboard server (#417), then the app. Delivery order: config, store, control.

## Orientation

- Design: [native-core-design.md](../intent/native-core/native-core-design.md), with the HLD's Native layer and tenets 11, 12 and 14.
- Cross-segment edges: the behavior stays with config (`CFG-*`), settings-store (`STORE-*`) and control-plane (`CTRL-*`); this segment owns layout, the boundary, generated types and build wiring. Each crate's pass updates its segment's design and specs for the language change: the designs of config, settings-store and control-plane describe the Rust implementation, control-plane's with the facade over the wrapper, which is not built yet (Status).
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

  **Store** (`@cohost/store`), the TypeScript implementation on `node:sqlite` as it stood at commit `1282363` (the config package already running the Rust schema), Node 26.13.1, same machine; two runs of 60 start-time launches and 200 calls each, the two runs averaged:

  | Figure | Median | 95th percentile | Runs |
  |---|---|---|---|
  | Process start to the first `config()` on an existing store returning, importing `@cohost/store` | 97.9 ms | 132.0 ms | 60 |
  | `config()` in process | 0.780 ms | 1.050 ms | 200 |
  | `setKey` of one setting, in process | 1.120 ms | 1.680 ms | 200 |
  | `stackRead()` in process | 1.810 ms | 2.700 ms | 200 |
  | `credentialsMessage` of the chat unit, in process | 0.230 ms | 0.380 ms | 200 |

  The benchmark is `mise run bench:store` (`scripts/dev/store-bench.ts`); it exits 1 when a median or a 95th percentile of the Rust-backed package is greater than its row (CORE-GATE-003). `--index <file>` benchmarks another build, which is how the baseline was taken.

  The store's figures at the end of its pass (same machine and Node; `mise run bench:store`):

  | Figure | Median | 95th percentile |
  |---|---|---|
  | Process start to the first `config()` on an existing store returning, importing `@cohost/store` | 95.3 ms | 111.2 ms |
  | `config()` in process | 0.328 ms | 0.400 ms |
  | `setKey` of one setting, in process | 1.035 ms | 1.146 ms |
  | `stackRead()` in process | 0.896 ms | 1.392 ms |
  | `credentialsMessage` of the chat unit, in process | 0.083 ms | 0.107 ms |

  The gate passes. A write is dominated by SQLite's commit, so `setKey` has the smallest margin (1.035 against 1.12 ms); rerun on a quiet machine before reading a failure as a regression. A test that needs another program to hold the store's lock or change it runs that program as a child process: the addon's SQLite and `node:sqlite` are two library copies, and their file locks do not see each other inside one process.

  **Control** (`@cohost/control`), the TypeScript implementation as it stands at commit `500d454` (the config and store packages already running Rust), Node 26.13.1, x86_64 Linux, 4 cores (Intel Xeon, 2.10 GHz), Redis on the same host; six consecutive runs of `scripts/dev/control-bench.ts`, each of 30 start-time launches, 50 `cohostctl latency` calls and 200 of each other call, and the table is one of the six, the one with the largest start-time median:

  | Figure | Median | 95th percentile | Runs |
  |---|---|---|---|
  | Process start to the first Compose observe command built, importing `@cohost/control` | 178.2 ms | 208.9 ms | 30 |
  | `cohostctl latency` over 5000 events read from Redis, in process | 49.558 ms | 57.508 ms | 50 |
  | `ComposeBuilder.observe` in process | 0.016 ms | 0.041 ms | 200 |
  | `deriveOptionalServices` on the example configuration, in process | 0.003 ms | 0.006 ms | 200 |
  | `HealthTracker` ingest of 20 services and one snapshot, in process | 0.020 ms | 0.041 ms | 200 |
  | `unitDescriptors()` in process | 0.002 ms | 0.006 ms | 200 |

  The benchmark is `mise run bench:control` (`scripts/dev/control-bench.ts`), which needs a reachable Redis. The first two rows gate: it exits 1 when a median or a 95th percentile of either is greater than its row (CORE-GATE-003). It prints the other four beside their rows and they do not fail it. Which figures gate and why, and how the `cohostctl latency` row is measured, are in the design ([Boundary and gate](../intent/native-core/native-core-design.md#boundary-and-gate)). `--index <file>` benchmarks another build without comparing. Across the six runs the start-time median was 169.6 to 178.2 ms and its 95th percentile 186.5 to 221.5 ms, and the `cohostctl latency` median 47.5 to 49.9 ms and its 95th percentile 53.7 to 57.5 ms, so the TypeScript implementation run against its own row can land on either side of it. The two rows stand as recorded, with no tolerance, and the gate judges the Rust-backed package against them; a run of the TypeScript implementation over a row is not a failure of the gate.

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
- crates/cohost-config, crates/cohost-config-node, packages/config/src/native.ts; crates/cohost-store, crates/cohost-store-node, packages/store/src/native.ts (the facade's loader, the error rethrow and the notice outlets)

## Architecture

**Purpose:** Give each of the three TypeScript packages one Rust implementation that the Rust server links directly and TypeScript calls through a thin addon.

**Key components:** the three pure crates, the three wrappers and their facades, the Rust-owned schema with its generated JSON Schema and types, the one validate call, the error and load rules of the boundary, and the measured gate.
