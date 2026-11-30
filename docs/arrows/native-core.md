# Arrow: native-core

The configuration loader, the settings store and the control plane's service and stack control as pure Rust crates with napi wrappers, so the Rust dashboard server and the TypeScript services share one implementation of each.

## Status

**MAPPED** — 33 specs: 0 implemented, 32 gaps, 1 deferred. Design and specs are written (#416); there is no code and there are no tests. The first of three epics for the desktop app: these crates, then the Rust dashboard server (#417), then the app (#365). Delivery order: config, store, control.

## Orientation

- Design: [native-core-design.md](../intent/native-core/native-core-design.md), with the HLD's Native layer and tenets 11, 12 and 14.
- Cross-segment edges: the behavior stays with config (`CFG-*`), settings-store (`STORE-*`) and control-plane (`CTRL-*`); this segment owns layout, the boundary, generated types and build wiring. Those three segments' documents still describe the TypeScript implementation (zod, `node:sqlite`, the package layout); each crate's pass updates its segment's design and specs for the language change, and that cascade has not been made.
- The gate baseline: the TypeScript figures of CORE-GATE-002 are recorded here before each crate's code lands. None yet.

## References

### HLD
- docs/high-level-design.md (Segments table, platform: native-core; Native layer; tenets 11, 12 and 14)

### LLD
- docs/intent/native-core/native-core-design.md

### EARS
- docs/intent/native-core/native-core-specs.md (33 specs, prefix `CORE`: 0 `[x]`, 32 `[ ]`, 1 `[D]`)

### Tests
- None yet.

### Code
- None yet.

## Architecture

**Purpose:** Give each of the three TypeScript packages one Rust implementation that the Rust server links directly and TypeScript calls through a thin addon.

**Key components:** the three pure crates, the three wrappers and their facades, the Rust-owned schema with its generated JSON Schema and types, the one validate call, the error and load rules of the boundary, and the measured gate.
