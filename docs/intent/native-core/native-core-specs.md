# native-core specs

Prefix `CORE`. Design: [native-core-design.md](native-core-design.md). These specs cover how the configuration loader, the settings store and the control plane's service and stack control are laid out as Rust crates with napi wrappers: the crates and their dependencies, the schema's one source and what is generated from it, what crosses the napi boundary and how it fails, what stays TypeScript, the measured gate and the build. What those three parts do stays specified by the config, settings-store and control-plane segments (`CFG-*`, `STORE-*`, `CTRL-*`).

In these specs, a *pure crate* is one of `cohost-config`, `cohost-store` and `cohost-control`; a *wrapper* is the napi crate beside it (`cohost-config-node`, `cohost-store-node`, `cohost-control-node`); an *addon* is the `.node` file a wrapper builds; a *facade* is the TypeScript package (`@cohost/config`, `@cohost/store`, `@cohost/control`) that loads an addon.

## Crates and wrappers

- [ ] **CORE-LAY-001**: The Cargo workspace shall hold the pure crates `crates/cohost-config`, `crates/cohost-store` and `crates/cohost-control` and the wrappers `crates/cohost-config-node`, `crates/cohost-store-node` and `crates/cohost-control-node`, and no pure crate shall depend on `napi`, `napi-derive` or any wrapper.
- [ ] **CORE-LAY-002**: `cohost-store` shall depend on `cohost-config`, `cohost-control` shall depend on `cohost-config` and `cohost-store`, and each wrapper shall depend on its own pure crate and on no other pure crate.
- [ ] **CORE-LAY-003**: Every behavior a wrapper exposes shall be a public function of its pure crate with a Rust test, and a wrapper's functions shall only convert between napi values and that function's arguments and results.
- [ ] **CORE-LAY-004**: The packages `@cohost/config`, `@cohost/store` and `@cohost/control` shall keep their names and import paths.
- [ ] **CORE-LAY-005**: Only the facade of a crate shall load its addon.

## Schema and generated files

- [ ] **CORE-SCH-001**: The settings schema, the defaults, the bounds and the cross-key rules shall be defined once, in `cohost-config`, and no package of the workspace shall depend on `zod` for the settings.
- [ ] **CORE-SCH-002**: When `build:native` runs, it shall write a JSON Schema of the settings and a TypeScript declaration file of the same types to `build/native/`, and neither file shall be committed.
- [ ] **CORE-SCH-003**: `@cohost/config` shall re-export every type it exports today, taken from the generated declaration file.
- [ ] **CORE-SCH-004**: The generated declaration file shall give the nine values of the `Emotion` enum as a constant, and the bus event schemas shall take their `Emotion` values from it.
- [ ] **CORE-SCH-005**: The config wrapper shall expose `validate(section, json)`, which runs the section's schema and every cross-key rule that applies to it and returns the list of problems, the same list for the same input as `parseConfig` returns today.
- [ ] **CORE-SCH-006**: The configuration loader, the settings editor and the settings store's writes shall each validate a setting through the function behind `validate`, and no TypeScript code shall validate a setting on its own or hold a copy of a cross-key rule.

## The napi boundary

- [ ] **CORE-BND-001**: A wrapper function shall take and return JSON text or values of the generated types, and the only object that stays live across the boundary shall be the store handle.
- [ ] **CORE-BND-002**: When a wrapper function fails, it shall throw an error whose message is JSON holding `kind`, `message` and, where there is one, the problem list, and the facade shall rethrow it as the error class the replaced TypeScript code threw (`ConfigError` and the store's and the control plane's classes) with the same kind and message.
- [ ] **CORE-BND-003**: Every function a facade exports shall keep the name, the sync or async nature and the parsed return type it has today.
- [ ] **CORE-BND-004**: A facade function that is asynchronous today shall run its addon call off the Node thread, so a long call does not block the event loop.
- [ ] **CORE-BND-005**: When an addon is loaded, the facade shall load it only from `build/native/<crate>.<platform>-<arch>-gnu.node` through `createRequire(import.meta.url)`, with no search path, environment override or fallback.
- [ ] **CORE-BND-006**: If the addon file is missing, is built for another platform, or cannot be loaded, then importing the facade shall throw one error that names the file and `mise run build:native`.
- [ ] **CORE-BND-007**: Each addon shall report the version of its crate, and if that version differs from the one its facade was built against, then importing the facade shall throw the error of CORE-BND-006.
- [ ] **CORE-BND-008**: When a store handle is used after it was closed, the call shall throw an error that says the store is closed, and a second close shall do nothing.
- [ ] **CORE-BND-009**: When a store handle that was never closed is garbage-collected, and when the process exits, the addon shall close it.

## What stays TypeScript

- [ ] **CORE-TS-001**: `@cohost/config` shall implement in TypeScript only the logger and its log files and pretty printing, `env`, `envOr`, the `urls` functions and the facade functions, and every other behavior of the package shall be a call into the addon.
- [ ] **CORE-TS-002**: When a crate's behavior is implemented in Rust, the repository shall hold no TypeScript implementation of that behavior.

## The measured gate

- [ ] **CORE-GATE-001**: Each pure crate shall have a benchmark task that reports a TypeScript service's start time with its addon and the latency of each wrapper function, and the same figures for the TypeScript implementation it replaces.
- [ ] **CORE-GATE-002**: The figures of the TypeScript implementation shall be recorded in this segment's arrow document before the crate's code lands.
- [D] **CORE-GATE-003**: The crate shall land only when its benchmark figures stay within the bound this segment states for start time and for each call's latency; the bound is set from the recorded figures (design, Open Questions 1).

## Parity

- [ ] **CORE-PAR-001**: When a crate lands, every test that cites a `CFG-`, `STORE-` or `CTRL-` spec for the behavior it implements shall pass against the Rust implementation, through the facade or as a Rust test of the same behavior.
- [ ] **CORE-PAR-002**: Behavior that the Rust dashboard server reaches without Node shall have a Rust test in its pure crate.

## Build

- [ ] **CORE-BLD-001**: When `build:native` runs, it shall build the three wrappers in release mode and generate the files of CORE-SCH-002, and it shall install no package on the host system.
- [ ] **CORE-BLD-002**: Each wrapper shall write its addon to `build/native/<crate>.<platform>-<arch>-gnu.node`.
- [ ] **CORE-BLD-003**: `cohost-store` shall compile its SQLite into the crate and shall need no system SQLite library or header.
- [ ] **CORE-BLD-004**: Every task that runs `build:native` today shall also build the three wrappers, and the Rust tests of the three pure crates shall run in `test:rust`.
