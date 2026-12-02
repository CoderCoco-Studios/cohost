# Arrow: native-core

The configuration loader, the settings store and the control plane's service and stack control as pure Rust crates with napi wrappers, so the Rust dashboard server and the TypeScript services share one implementation of each.

## Status

**MAPPED** — 38 specs: 0 implemented, 37 gaps, 1 deferred. Design and specs are written (#416); there is no code. The layout and build tests are written and are `todo` tests until each crate's pass, except the package names of CORE-LAY-004 and the addon check of CORE-LAY-005, which run now. The first of three epics for the desktop app: these crates, then the Rust dashboard server (#417), then the app (#365). Delivery order: config, store, control.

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

  The benchmark scripts are not yet in the repository; the config pass's benchmark task (CORE-GATE-001) reproduces these figures from the TypeScript at that commit before it is deleted.

## References

### HLD
- docs/high-level-design.md (Segments table, platform: native-core; Native layer; tenets 11, 12 and 14)

### LLD
- docs/intent/native-core/native-core-design.md

### EARS
- docs/intent/native-core/native-core-specs.md (38 specs, prefix `CORE`: 0 `[x]`, 37 `[ ]`, 1 `[D]`)

### Tests
- packages/config/test/native-core-layout.test.ts (layout and build; todo tests until each crate's pass)

### Code
- None yet.

## Architecture

**Purpose:** Give each of the three TypeScript packages one Rust implementation that the Rust server links directly and TypeScript calls through a thin addon.

**Key components:** the three pure crates, the three wrappers and their facades, the Rust-owned schema with its generated JSON Schema and types, the one validate call, the error and load rules of the boundary, and the measured gate.
