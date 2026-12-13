# Arrow: native-core

The configuration loader, the settings store and the control plane's service and stack control as pure Rust crates, the first two with napi wrappers, so the Rust dashboard server and the TypeScript services share one implementation of the configuration and the store, and the app links the control plane.

## Status

**MAPPED.** 37 specs: 8 `[x]`, 29 `[ ]`, 0 `[D]`. The first of three epics for the desktop app (#365): these crates, then the Rust dashboard server (#417), then the app. Delivery order: config, store, control. The config and the store passes are built; the control pass is the crate, which the app links, and has no wrapper ([the desktop app is the only operator surface](../decisions/one-operator-surface.md)). What each open line waits for is under Work Required.

- **Config pass, built.** The crates `cohost-config` and `cohost-config-node`, the facade's addon loader and the generated constants. In Rust: paths and atomic writes; the schema (every section, default, bound and rule), `validate`-style parsing, the generated JSON Schema, types and constants; the YAML reader and a YAML writer in the style of the `yaml` package; the isolation overrides, the placeholder and unknown-key checks, the pipeline on a YAML text, the secret-path helpers, the unit declarations, the projection loader and the document readers; the egress judgement, the Ollama model list, the personality outbox and the presentation table (`crates/cohost-config/src/presentation.json`, the table's source); and the settings editor (the JSON Schema of a section, the key lists, the presentation join, reading and applying a section, the typed-input rules). The cache, the section guard and the logging of the loader's warnings are in the TypeScript facade. `ConfigSchema` and its relatives are the Rust schema behind `parseConfig`, `safeParseConfig` and `configSection`, and the bus builds its `Emotion` enum from the generated `EMOTIONS` (CORE-SCH-004). The gate's figures are below.
- **Store pass, built** (`cohost-store` and `cohost-store-node`, with Rust tests and the package's TypeScript tests running against the facade): the database module, the master key and AES-256-GCM values, the one write with its validation through `cohost-config`, the reads, recovery and backups, the control token with its scrypt verifier and bearer gate, projections, credentials messages, the reflection outbox, export, import and seeding, and `peekStore` and `checkStore`. The facade `@cohost/store` loads the addon from `build/native/`, passes JSON, rethrows `StoreError`s and writes the recovery-key notice and warnings the addon collected; there is no TypeScript store implementation. The store's gate figures are below and the gate passes.
- **Control pass, in progress.** The `cohost-control` crate holds the control plane (manifest, controller, Compose builder, exec, runtime, stack, lock, provisioner, build events, progress and terminal, health tracker, latency report, config gate and configuration helpers, and the bus link), and the dashboard server links it. Its `generate` program writes `build/native/control.manifest.json` on every `build:native` (CORE-SCH-009), and the TypeScript tests that need only the manifest read that file through `packages/config/test/helpers/control-manifest.ts`: the module contract's checks, the presentation test, the dashboard conformance suite's sources and the Services screen test. Not built: the deletion of the TypeScript implementation in `packages/control`, which today still holds the command line and a copy of the control plane, with the tests of that copy, beside the healthcheck and the unit runner (CORE-LAY-006, CORE-TS-002, CORE-PAR-003). The crate also still holds a copy of the container health test (`healthcheck.rs`), of which only the `waiting for credentials` constant stays (control-plane).

## Orientation

- Design: [native-core-design.md](../intent/native-core/native-core-design.md), with the HLD's Native layer and tenets 11, 12 and 14.
- Cross-segment edges: the behavior stays with config (`CFG-*`), settings-store (`STORE-*`) and control-plane (`CTRL-*`); this segment owns layout, the boundary, generated types and build wiring. Each crate's pass updates its segment's design and specs for the language change: the designs of config, settings-store and control-plane describe the Rust implementation.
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

  `cohost-control` has no wrapper and so no baseline and no gate.

## References

### HLD
- docs/high-level-design.md (Segments table, platform: native-core; Native layer; tenets 11, 12 and 14)

### LLD
- docs/intent/native-core/native-core-design.md

### EARS
- docs/intent/native-core/native-core-specs.md (37 specs, prefix `CORE`: 8 `[x]`, 29 `[ ]`, 0 `[D]`)

### Tests
- packages/config/test/native-core-layout.test.ts (layout and build; the tests of the crate list, the dependency edges, the addon loaders and the wrapper builds are `todo` and name three wrappers), packages/config/test/native-facade.test.ts (addon loading), packages/config/test/native-numbers.test.ts (a number that is not finite across the boundary), packages/config/test/native-text.test.ts and crates/cohost-config/tests/json_text.rs (a text with an unpaired surrogate across the boundary), packages/config/test/native-schema.test.ts (the schema), packages/config/test/native-reflex-pattern.test.ts (a reflex's pattern), packages/config/test/native-yaml.test.ts (the YAML reader), packages/config/test/native-generated.test.ts (the generated files), packages/store/test/store-facade.test.ts (a closed handle), crates/cohost-config/tests/ (errors, paths, atomic, schema, pipeline, projection, the YAML reader's rules), crates/cohost-store/tests/json_api.rs (the store's JSON calls and errors)

### Code
- crates/cohost-config, crates/cohost-config-node, packages/config/src/native.ts; crates/cohost-store, crates/cohost-store-node, packages/store/src/native.ts (the facade's loader, the error rethrow and the notice outlets); crates/cohost-control (no wrapper)

## Architecture

**Purpose:** Give the configuration, the settings store and the control plane one Rust implementation each: the first two the Rust server links directly and TypeScript calls through a thin addon, the third the app alone links.

**Key components:** the three pure crates, the two wrappers and their facades, the Rust-owned schema with its generated JSON Schema and types, the generated control manifest file, the one validate call, the error and load rules of the boundary, and the measured gate of the two wrapped crates.

## Spec Coverage

| Category | Spec IDs | Specs | Implemented | Gaps |
|----------|----------|-------|-------------|------|
| Crates and wrappers | CORE-LAY-001 to CORE-LAY-006 | 6 | 1 | 5 |
| Schema and generated files | CORE-SCH-001 to CORE-SCH-009 | 9 | 4 | 5 |
| The napi boundary | CORE-BND-001 to CORE-BND-010 | 10 | 2 | 8 |
| What stays TypeScript | CORE-TS-001, CORE-TS-002 | 2 | 0 | 2 |
| The measured gate | CORE-GATE-001 to CORE-GATE-003 | 3 | 0 | 3 |
| Parity | CORE-PAR-001 to CORE-PAR-003 | 3 | 0 | 3 |
| Build | CORE-BLD-001 to CORE-BLD-004 | 4 | 2 | 2 |

**Summary:** 37 specs: 9 implemented, 28 open. A line is `[x]` only where a test that runs and can fail cites it: CORE-LAY-004, CORE-SCH-002, -004, -005 and -009, CORE-BND-006 and -007, CORE-BLD-003 and -004. `node scripts/lid-check.mjs` finds no reverse orphans.

## Key Findings

1. **Partial coverage behind the `[x]` lines.** CORE-BND-006 and -007 are tested for the config facade and not the store's; CORE-SCH-004's test asserts the constants and not that the bus builds its enum from them (`packages/bus/src/events.ts` does); CORE-BLD-003's test asserts the bundled SQLite and not the compiler; CORE-BLD-004's test asserts `typecheck`, `build:ts`, `lint:ts` and `test:rust` and not every task that imports a facade.
2. **Much of what is open is built and lacks only a test that can fail.** The config and the store passes meet the lines of group B below in code; their layout tests are `todo`, which cannot fail, and were written for three wrappers.

## Work Required

Each open line and what closes it.

A. Waits for code that does not exist:

- CORE-LAY-006, CORE-TS-002, CORE-PAR-003: the deletion of the TypeScript control plane and the command line from `packages/control`, with the TypeScript tests of that copy, leaving the healthcheck and the unit runner.

B. Built, and closes when its test can fail and states two wrappers:

- CORE-LAY-001, CORE-LAY-002, CORE-LAY-005, CORE-BND-005, CORE-BLD-001, CORE-BLD-002: the `todo` tests of `native-core-layout.test.ts` (the crate list, the dependency edges, the one addon loader per facade and its path, `build:native` building the wrappers in release mode, the addons written under `build/native/`) made ordinary tests over the two wrappers and the three pure crates.
- CORE-SCH-001, CORE-TS-001: the layout test asserts that the config package holds no zod and that its former implementation files call the addon; it closes them when it also asserts that no other package depends on zod for the settings and that the package implements nothing else.

C. Built, with no test that cites the whole line:

- CORE-LAY-003: a check that each wrapper function only converts (today a review, with the error encoding tested in `crates/cohost-config/tests/errors.rs`).
- CORE-SCH-003: a test that the package's exported types are re-exports of `build/native/config.d.ts`.
- CORE-SCH-006, CORE-SCH-007, CORE-SCH-008: tests citing them for the one validation inside Rust on a store write, the unknown-key paths returned as data and logged once, and the cross-section rule run by the loader.
- CORE-BND-001: the marker texts are tested (`native-numbers.test.ts`, `native-text.test.ts`, `json_text.rs`, `json_api.rs`); no test asserts that no wrapper function takes a callback, a stream or a buffer and that the store handle is the only live object.
- CORE-BND-002: the error JSON is tested in Rust (`errors.rs`, `json_api.rs`); the facades' rethrow as the same class, and as `internal` for a message that is not that JSON, has no test citing it.
- CORE-BND-003, CORE-BND-004, CORE-BND-009, CORE-BND-010: no test cites the unchanged export shapes, the worker pool, the close at collection and exit, or the call order on one handle.
- CORE-BND-008: `store-facade.test.ts` tests the `closed` error and the second close; a call still running at `close` is not tested.
- CORE-GATE-001 to CORE-GATE-003: met by `mise run bench:config` and `mise run bench:store` and the tables above, which are a record and not a test; they close when the owner accepts the record as the verification, or a test asserts that each benchmark task exists and compares with its recorded rows.
- CORE-PAR-001, CORE-PAR-002: the packages' tests run against the facades and the crates have Rust tests; no test asserts the rule itself (every public function the server calls has a Rust test).
