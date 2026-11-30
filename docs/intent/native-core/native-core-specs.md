# native-core specs

Prefix `CORE`. Design: [native-core-design.md](native-core-design.md). These specs cover how the configuration loader, the settings store and the control plane's service and stack control are laid out as Rust crates with napi wrappers: the crates and their dependencies, the schema's one source and what is generated from it, what crosses the napi boundary and how it fails, what stays TypeScript, the measured gate and the build. What those three parts do stays specified by the config, settings-store and control-plane segments (`CFG-*`, `STORE-*`, `CTRL-*`).

In these specs, a *pure crate* is one of `cohost-config`, `cohost-store` and `cohost-control`; a *wrapper* is the napi crate beside it (`cohost-config-node`, `cohost-store-node`, `cohost-control-node`); an *addon* is the `.node` file a wrapper builds; a *facade* is the TypeScript package (`@cohost/config`, `@cohost/store`, `@cohost/control`) that loads an addon.

## Crates and wrappers

- [ ] **CORE-LAY-001**: The Cargo workspace shall hold the pure crates `crates/cohost-config`, `crates/cohost-store` and `crates/cohost-control` and the wrappers `crates/cohost-config-node`, `crates/cohost-store-node` and `crates/cohost-control-node`, and no pure crate shall list `napi`, `napi-derive` or any wrapper among its dependencies, its build dependencies or its development dependencies.
- [ ] **CORE-LAY-002**: `cohost-config` shall depend on no other crate of the workspace, `cohost-store` on `cohost-config` alone, `cohost-control` on `cohost-config`, `cohost-store` and `cohost-bus` alone, and each wrapper on its own pure crate alone, counting development and build dependencies.
- [ ] **CORE-LAY-003**: Every behavior a wrapper exposes shall be a public function of its pure crate with a Rust test of that behavior, and a wrapper's functions shall only convert between napi values and that function's arguments and results; the encoding of an error as the JSON of CORE-BND-002 is a public function of the pure crate.
- [ ] **CORE-LAY-004**: The packages `@cohost/config`, `@cohost/store` and `@cohost/control` shall keep their names and import paths.
- [ ] **CORE-LAY-005**: Only the facade of a crate shall load its addon, and a test shall fail when any other file of the repository, a test or a benchmark included, loads an addon.

## Schema and generated files

- [ ] **CORE-SCH-001**: The settings schema, the defaults, the bounds and the cross-key rules shall be defined once, in `cohost-config`, and no package of the workspace shall depend on `zod` for the settings; the bus keeps `zod` for its event schemas.
- [ ] **CORE-SCH-002**: When `build:native` runs, it shall regenerate and overwrite, in `build/native/`, `config.schema.json` (one JSON Schema document with a definition per section), `config.d.ts` (the settings types), `constants.js` and `constants.d.ts` (the constants of CORE-SCH-004), and none of these files shall be committed.
- [ ] **CORE-SCH-003**: `@cohost/config` shall re-export every type it exports today from `build/native/config.d.ts`, by relative path, and every task that type-checks or lints TypeScript shall run `build:native` first (CORE-BLD-004).
- [ ] **CORE-SCH-004**: `build/native/constants.js` shall hold the nine values of the `Emotion` enum and the crate's version (CORE-BND-007) as constants, and the bus event schemas shall build their `Emotion` enum from it.
- [ ] **CORE-SCH-005**: The config wrapper shall expose `validate(section, json)`, which runs the section's schema and every rule within that section and returns the list of problems as objects with a `path` and a `message`, in the order and with the wording `parseConfig` gives today for the same input; for a section name the schema does not define it shall throw an error of kind `unknown-section`.
- [ ] **CORE-SCH-006**: The configuration loader and the settings editor shall validate a setting through the function behind `validate`; `cohost-store` shall call that function itself on every write, so a write is checked once and inside Rust; and no TypeScript code shall validate a setting on its own or hold a copy of a cross-key rule.
- [ ] **CORE-SCH-007**: When the configuration loader finds keys the schema does not define, the wrapper shall return the dotted paths with the result as data, and the facade shall log the one warning of CFG-LOAD-005 through the config logger.
- [ ] **CORE-SCH-008**: When the configuration loader holds every section that a rule across sections reads (CFG-LOAD-001; today the rule `working_memory_own_lines` over `brain.working_memory_events` and `brain.working_memory_own_lines`), it shall run that rule on the loaded sections, and `validate` shall not run it, since it sees one section.

## The napi boundary

- [ ] **CORE-BND-001**: A wrapper function shall take and return JSON text, whose parsed value has the generated type, and the only objects that stay live across the boundary shall be the store handle and the health tracker handle (CORE-BND-012); no function shall take or return a callback, a stream or a buffer.
- [ ] **CORE-BND-002**: When a wrapper function fails, it shall throw an error whose message is JSON holding `kind`, `message` and, where there are any, the system error `code` of a failed system call and the problem list, and the facade shall rethrow it as the error class the replaced TypeScript code threw (`ConfigError` and the store's and the control plane's classes) with the same kind and message; when the message is not that JSON (a Rust panic or an napi error), the facade shall rethrow it as an error of kind `internal` carrying the raw message.
- [ ] **CORE-BND-003**: Every function a facade exports shall keep the name, the sync or async nature and the TypeScript return type it has today, and a returned value that was JSON-serializable shall have the same runtime shape.
- [ ] **CORE-BND-004**: A facade function that is asynchronous today shall run its addon call on napi's worker pool, so a long call does not block the event loop.
- [ ] **CORE-BND-010**: While calls on one store handle overlap, the addon shall run them one at a time in the order they were made.
- [ ] **CORE-BND-005**: When an addon is loaded, the facade shall load it only from `<repository root>/build/native/<wrapper crate>.<platform>-<arch>-gnu.node`, resolved from the facade file's own location through `createRequire(import.meta.url)`, `<platform>` and `<arch>` being those of the running process, with no search path, environment override or fallback.
- [ ] **CORE-BND-006**: If the addon file is missing, is built for another platform, or cannot be loaded, then importing the facade shall throw, at import and not at the first call, one error that names the file by its absolute path and `mise run build:native`.
- [ ] **CORE-BND-007**: Each addon shall report the version of its crate, and if that version is not exactly equal to the one in `build/native/constants.js` that the facade was built against, then importing the facade shall throw the error of CORE-BND-006.
- [ ] **CORE-BND-008**: When a store handle is used after it was closed, the call shall throw a store error of kind `closed` whose message says the settings store is closed, a second close shall do nothing, and a call still running when `close` is called shall complete before the close does.
- [ ] **CORE-BND-009**: When a store handle that was never closed is garbage-collected, and when the Node process exits by any path Node handles (a normal exit, `process.exit`, or a signal that Node turns into an exit), the addon shall close it and roll back any transaction it has open.
- [ ] **CORE-BND-011**: When a control-plane action that reports progress while it runs (`launch`, `rebuild`, `consolidate`, `reembed` and the stack's other long actions) is started through the control wrapper, the wrapper shall return at once a job id and run the action on a thread of its own; the wrapper shall expose `pollJob(id, after)`, which returns the events the job has produced after the cursor `after` (its phases and its decoded build events, in order), a new cursor and, once the action has ended, its result, and `cancelJob(id)`, which asks the action to stop as its timeout does (CTRL-STACK-021); the facade shall poll until the result arrives and call the caller's `onPhase` and `onOutput` for each event in order, so the facade keeps its callbacks (CORE-BND-003) and no callback crosses the boundary (CORE-BND-001). A job whose result was returned is released, and a job nobody polls for 10 minutes after it ended is released.
- [ ] **CORE-BND-012**: The control wrapper shall hold the health tracker as a handle that the facade creates, feeds with heartbeats and snapshots; a tracker handle used after it was released shall throw a control error of kind `closed`, a second release shall do nothing, and a tracker that was never released shall be freed when it is garbage-collected.
- [ ] **CORE-BND-013**: Where a control-plane entry point took a `Bus` or an audit callback (the controller, `cohostctl`'s factories, the stack's restart-all), the facade shall take the Redis URL instead, and the crate shall open its own connection through `cohost-bus` for the group reset and the `service.lifecycle` audit record, fail-fast as `cohostctl`'s bus is (CTRL-CLI-017); this is the one change of shape CORE-BND-003 allows.

## What stays TypeScript

- [ ] **CORE-TS-001**: `@cohost/config` shall implement in TypeScript only the logger and its log files and pretty printing, `env`, `envOr`, the `urls` functions and the facade functions, and every other function, class or value it exports shall be generated, a re-export of generated code, or a call into the addon.
- [ ] **CORE-TS-002**: When a crate's behavior is implemented in Rust, the repository's production code shall hold no TypeScript implementation of that behavior.
- [ ] **CORE-TS-003**: `@cohost/control` shall implement in TypeScript only `cohostctl`'s argument parsing, usage text, exit codes and printing, the entry scripts of the container healthcheck and the unit runner, and the facade functions, and every other function, class or value it exports shall be a call into the addon.

## The measured gate

- [ ] **CORE-GATE-001**: Each pure crate shall have a benchmark task that reports, over at least 30 runs on one machine, the median and 95th-percentile time from a Node process starting to the first call of its facade returning, and of each wrapper function's latency, and that compares them with the recorded figures of CORE-GATE-002 without running the TypeScript implementation again.
- [ ] **CORE-GATE-002**: Before a crate's code lands, the median and 95th-percentile figures of the TypeScript implementation it replaces, and the commit they were measured at, shall be recorded in this segment's arrow document.
- [D] **CORE-GATE-003**: The crate shall land only when its benchmark figures stay within the bound this segment states for start time and for each call's latency; the bound is set from the recorded figures (design, Open Questions 1).

## Parity

- [ ] **CORE-PAR-001**: When a crate lands, every test that cites a `CFG-`, `STORE-` or `CTRL-` spec for the behavior it implements shall pass against the Rust implementation, through the facade or as a Rust test asserting the same behavior; a test may move from TypeScript to Rust, or be deleted, only when the facade no longer exposes the behavior it asserts.
- [ ] **CORE-PAR-002**: Every public function of a pure crate that the Rust dashboard server calls shall have a Rust test, whether or not a facade test covers the same behavior.

## Build

- [ ] **CORE-BLD-001**: When `build:native` runs, it shall build the three wrappers in release mode and regenerate the files of CORE-SCH-002, fetching crates through Cargo but installing no package through a system package manager.
- [ ] **CORE-BLD-002**: Each wrapper shall write its addon to `build/native/<wrapper crate>.<platform>-<arch>-gnu.node`, `<wrapper crate>` being the wrapper's own name (`cohost-config-node`).
- [ ] **CORE-BLD-003**: `cohost-store` shall compile its SQLite into the crate with the repository's pinned C compiler and shall need no system SQLite library or header.
- [ ] **CORE-BLD-004**: Every task that runs `build:native` today, every task that type-checks or lints TypeScript, and every task or test that imports a facade shall run `build:native` first, and `test:rust` shall run the Rust tests of the three pure crates.
