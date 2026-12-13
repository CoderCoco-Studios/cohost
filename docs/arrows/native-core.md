# Arrow: native-core

The configuration loader, the settings store and the control plane's service and stack control as pure Rust crates, the first two with napi wrappers, so the Rust dashboard server and the TypeScript services share one implementation of the configuration and the store, and the app links the control plane.

## Status

**MAPPED.** 37 specs: 37 `[x]`, 0 `[ ]`, 0 `[D]`. The first of three epics for the desktop app (#365): these crates, then the Rust dashboard server (#417), then the app. Delivery order: config, store, control. The config and the store passes are built; the control pass is the crate, which the app links, and has no wrapper ([the desktop app is the only operator surface](../decisions/one-operator-surface.md)).

- **Config pass, built.** The crates `cohost-config` and `cohost-config-node`, the facade's addon loader and the generated constants. In Rust: paths and atomic writes; the schema (every section, default, bound and rule), `validate`-style parsing, the generated JSON Schema, types and constants; the YAML reader and a YAML writer in the style of the `yaml` package; the isolation overrides, the placeholder and unknown-key checks, the pipeline on a YAML text, the secret-path helpers, the unit declarations, the projection loader and the document readers; the egress judgement, the Ollama model list, the personality outbox and the presentation table (`crates/cohost-config/src/presentation.json`, the table's source); and the settings editor (the JSON Schema of a section, the key lists, the presentation join, reading and applying a section, the typed-input rules). The cache, the section guard and the logging of the loader's warnings are in the TypeScript facade. `ConfigSchema` and its relatives are the Rust schema behind `parseConfig`, `safeParseConfig` and `configSection`, and the bus builds its `Emotion` enum from the generated `EMOTIONS` (CORE-SCH-004). The gate's figures are below.
- **Store pass, built** (`cohost-store` and `cohost-store-node`, with Rust tests and the package's TypeScript tests running against the facade): the database module, the master key and AES-256-GCM values, the one write with its validation through `cohost-config`, the reads, recovery and backups, the control token with its scrypt verifier and bearer gate, projections, credentials messages, the reflection outbox, export, import and seeding, and `peekStore` and `checkStore`. The facade `@cohost/store` loads the addon from `build/native/`, passes JSON, rethrows `StoreError`s and writes the recovery-key notice and warnings the addon collected; there is no TypeScript store implementation. Calls on one handle run in the order they were made (`cohost_store::turns`), and the wrapper closes a store that was never closed when its environment is torn down and, through the C library's `atexit`, when the process exits another way. The store's gate figures are below and the gate passes.
- **Control pass, built.** The `cohost-control` crate holds the control plane (manifest, controller, Compose builder, exec, runtime, stack, lock, provisioner, build events, progress and terminal, health tracker, latency report, config gate and configuration helpers, and the bus link), and the dashboard server links it. Its `generate` program writes `build/native/control.manifest.json` on every `build:native` (CORE-SCH-009), and the TypeScript tests that need only the manifest read that file through `packages/config/test/helpers/control-manifest.ts`: the module contract's checks, the presentation test, the dashboard conformance suite's sources and the Services screen test. `packages/control` holds the container healthcheck and the unit runner alone (CORE-LAY-006, CORE-TS-002, CORE-PAR-003). The crate also still holds a copy of the container health test (`healthcheck.rs`), of which only the `waiting for credentials` constant stays (control-plane).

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
- docs/intent/native-core/native-core-specs.md (37 specs, prefix `CORE`: 37 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
- packages/config/test/native-core-layout.test.ts (layout and build: the crate list, the dependency edges, the one addon loader per facade and its path, the build tasks), packages/config/test/native-core-rules.test.ts (the rules read from the sources: what a wrapper does and what crosses it, the two live objects, which calls run off the Node thread, which Rust functions have a Rust test, what the facade packages hold), packages/config/test/native-boundary.test.ts (the config facade's rethrow, the warnings as data, where the rule across sections runs, the one validation), crates/cohost-config/tests/facade_api.rs and crates/cohost-store/tests/facade_api.rs (the functions the facades and the server call that no other Rust test names), crates/cohost-store/tests/turns.rs (the call order), packages/config/test/native-facade.test.ts (addon loading), packages/config/test/native-exports.test.ts (the facades' callable exports against the pre-port ones, with the drops named), packages/config/test/native-parity.test.ts (the specs the pre-port tests cited, each cited today or retired), packages/config/test/native-gate.test.ts (the gate: each benchmark's figures against its baseline table, the baselines' commits, the landed figures against the baselines), packages/config/test/native-numbers.test.ts (a number that is not finite across the boundary), packages/config/test/native-text.test.ts and crates/cohost-config/tests/json_text.rs (a text with an unpaired surrogate across the boundary), packages/config/test/native-schema.test.ts (the schema), packages/config/test/native-reflex-pattern.test.ts (a reflex's pattern), packages/config/test/native-yaml.test.ts (the YAML reader), packages/config/test/native-generated.test.ts (the generated files), packages/store/test/store-facade.test.ts (a closed handle, a call running at close, the call order, the close at collection and at exit, the store facade's rethrow, the one validation of a write), crates/cohost-config/tests/ (errors, paths, atomic, schema, pipeline, projection, the YAML reader's rules), crates/cohost-store/tests/json_api.rs (the store's JSON calls and errors)

### Code
- crates/cohost-config, crates/cohost-config-node, packages/config/src/native.ts; crates/cohost-store, crates/cohost-store-node, packages/store/src/native.ts (the facade's loader, the error rethrow and the notice outlets); crates/cohost-control (no wrapper)

## Architecture

**Purpose:** Give the configuration, the settings store and the control plane one Rust implementation each: the first two the Rust server links directly and TypeScript calls through a thin addon, the third the app alone links.

**Key components:** the three pure crates, the two wrappers and their facades, the Rust-owned schema with its generated JSON Schema and types, the generated control manifest file, the one validate call, the error and load rules of the boundary, and the measured gate of the two wrapped crates.

## Spec Coverage

| Category | Spec IDs | Specs | Implemented | Gaps |
|----------|----------|-------|-------------|------|
| Crates and wrappers | CORE-LAY-001 to CORE-LAY-006 | 6 | 6 | 0 |
| Schema and generated files | CORE-SCH-001 to CORE-SCH-009 | 9 | 9 | 0 |
| The napi boundary | CORE-BND-001 to CORE-BND-010 | 10 | 10 | 0 |
| What stays TypeScript | CORE-TS-001, CORE-TS-002 | 2 | 2 | 0 |
| The measured gate | CORE-GATE-001 to CORE-GATE-003 | 3 | 3 | 0 |
| Parity | CORE-PAR-001 to CORE-PAR-003 | 3 | 3 | 0 |
| Build | CORE-BLD-001 to CORE-BLD-004 | 4 | 4 | 0 |

**Summary:** 37 specs: 37 implemented, 0 open. A line is `[x]` only where a test that runs and can fail cites it. `node scripts/lid-check.mjs` finds no reverse orphans.

## Key Findings

1. **Partial coverage behind some `[x]` lines.** CORE-BND-006 and -007 are tested for the config facade and not the store's; CORE-SCH-004's test asserts the constants and not that the bus builds its enum from them (`packages/bus/src/events.ts` does); CORE-BLD-003's test asserts the bundled SQLite and not the compiler; CORE-BLD-004's test asserts `typecheck`, `build:ts`, `lint:ts` and `test:rust` and not every task that imports a facade.
2. **The source rules are read by name.** CORE-LAY-003 and CORE-PAR-002 are checked by `native-core-rules.test.ts`, which reads which functions of a pure crate a wrapper and the server name and fails when no Rust test names one. It reads names, not behavior: a test that names a function without asserting on it would satisfy it.
3. **Small TypeScript helpers remain in the store facade**: the paths under the data directory (`storeDir`, `storeFile`, `backupDir`, `projectionsDir`), `formatKey`, `getsMessage` and the size check of `messageText`. Each is a line of path or text arithmetic over values the crate also computes; CORE-TS-002's test checks the files a package holds and what they import, and does not catch these.
4. **Two napi objects.** The store wrapper exports `NativeChecker` beside the store handle, for `BearerChecker` of `@cohost/store`; no production TypeScript uses it (the dashboard server checks a bearer in Rust), and the package's tests of the bearer line do. CORE-BND-001 names both objects.

## Work Required

None: every line is implemented. The comparison with the pre-port commits (`2063891` for config, `1282363` for the store) is pinned in two fixtures: `packages/config/test/fixtures/pre-port-facade-surface.json` (the callable exports) and `packages/config/test/fixtures/pre-port-spec-ids.txt` (the CFG- and STORE- specs the tests cited). Of those specs, STORE-TASK-001, -003, -004 and STORE-PROJ-004 are no longer specs; every other one is cited by a test of today.
