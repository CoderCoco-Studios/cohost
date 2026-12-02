---
parent: high-level-design
prefix: CORE
---

# native-core

The configuration loader, the settings store and the control plane's service and stack control each get one Rust implementation, a pure Rust crate with a thin napi wrapper for Node. The Rust dashboard server links the crates directly; the TypeScript services, `cohostctl` and the `mise run config:*` tasks call the same code through the wrappers. This segment owns how the crates are laid out, what crosses the napi boundary, how the TypeScript side gets its types, and how the crates build. It owns no behavior of its own: what the settings, the store and the control plane do stays specified by the config, settings-store and control-plane segments (`CFG-*`, `STORE-*`, `CTRL-*`), and the Rust crates must satisfy those specs.

## Context and Design Philosophy

The dashboard server is becoming a Rust server (dashboard design, "Server language and shell"; desktop-app design, "Delivery order"). It uses the settings store, the config schema and loader, and the control plane's service and stack control on almost every request. Today those are the TypeScript packages `@cohost/config`, `@cohost/store` and `@cohost/control`. A Rust server that reimplemented them would hold a second copy of each, which HLD tenet 11 rejects, and a server that called Node for them would keep the Node process the desktop app is meant to remove. So each moves to Rust once, and the TypeScript side calls the Rust.

This is the `cohost-bus` and `cohost-bus-node` pattern (HLD, Native layer) applied three times. The reason here is one implementation shared by a Rust server and many TypeScript callers (tenet 11), not speed. Tenet 12 still governs the boundary: the crossing is coarse and its cost is measured (Boundary and gate).

Design philosophy: one source for each piece of behavior, in Rust; the TypeScript package that used to implement it becomes a thin typed facade over the wrapper and keeps only what is genuinely TypeScript.

## Crates and wrappers

| Crate | Kind | Holds | Replaces |
|---|---|---|---|
| `crates/cohost-config` | pure Rust | The settings schema and its defaults and rules, the secret paths, the unit declarations, the projection loader and pipeline, the settings editor's reads and writes of a document, the presentation table, egress destinations, models to pull, paths, YAML and atomic file writes | `packages/config` except the TypeScript helpers below |
| `crates/cohost-config-node` | napi wrapper | The loader and the editor calls a TypeScript service or task makes | |
| `crates/cohost-store` | pure Rust | The SQLite database, its tables, keys and encryption, the control token, projections, credential delivery, export and import, backups and recovery | `packages/store` |
| `crates/cohost-store-node` | napi wrapper | The store handle for the dashboard's TypeScript tools, `cohostctl` and the `config:*` tasks | |
| `crates/cohost-control` | pure Rust | The service manifest, the runtime and controller, the stack controller and the Compose command with the optional-services derivation, the lifecycle lock, the health tracker and the container health test, the build progress and the build terminal, the latency report, the config gate | `packages/control` except the TypeScript parts below |
| `crates/cohost-control-node` | napi wrapper | The controller, stack and job calls, the tracker handle and the report calls `cohostctl`, the unit runner and the Node dashboard make | |

`cohost-store` depends on `cohost-config`, and `cohost-control` on both and on `cohost-bus`, which the controller needs for its consumer-group reset and its audit record; no crate depends on a wrapper, and no wrapper contains logic.

Each wrapper is its own addon, so a service that needs only the configuration loads only `cohost-config-node` and not the SQLite engine or the Compose code. The three Node packages keep their names and import paths.

## Reading rules of the config crate

The rules below are where a reader of the crate would otherwise have to guess: what a text or a value means before the schema sees it.

**Paths.** A directory named by `CONFIG_DIR` or `COHOST_DATA_DIR`, and the directory a workspace-root search starts from, is resolved as text: made absolute against the working directory, with its `.` and `..` segments removed and the file system not read, so `..` names the parent in the path as written.

**YAML.** The crate reads YAML with `serde_yaml_ng`. A key written twice is refused. A number written with a leading zero (`010`) is text, not a number. A syntax error is reported by its line and column alone (`not valid YAML at line 3, column 5`). A number that is not finite (`.inf`, `-.inf`, `.nan`) is read as that number and not as an absent value, so the schema refuses it (Numbers, below). `packages/config/test/native-yaml.test.ts` pins these readings over a corpus of texts.

**Unknown keys.** The unknown-key report (CFG-LOAD-005) judges a key against the schema: a key the schema defines is known whatever its value parsed to, so a key whose value parsed to nothing (`llm.provider: ""` under a hook's `module`) is not reported.

**Numbers.** JSON text cannot write `Infinity`, `-Infinity` or `NaN`, and the crate's value tree is JSON. Such a number is held in the tree, and crosses the napi boundary in both directions, as one of three marker texts: a NUL character followed by `number:Infinity`, `number:-Infinity` or `number:NaN`. The YAML reader writes the marker, the facade writes it for a JavaScript number and reads it back as the number, and the schema engine reads it as the number it stands for: a problem of its key under every type (`Invalid input: expected number, received Infinity`), except where the key takes any empty value as its default, which `NaN` is. A setting's text can therefore not be one of the three markers; a text that is one is refused as the number. A whole-number key refuses a value outside the range a double holds exactly, ±9007199254740991 (`Too big: expected int to be <=9007199254740991`), and reports that before the key's own bounds.

**A reflex's pattern.** Salience compiles `brain.salience.reflexes[].match` as `new RegExp(match, "i")`, and the schema accepts a pattern exactly when that compiles (CFG-SCH-004). The crate checks it with `regress`, an ECMAScript regular-expression engine, given the pattern as UTF-16 code units with the `i` flag and without the `u` flag, so the legacy syntax JavaScript accepts in that mode is accepted (`\1` with no group, `\cA`, `[\d-a]`, `\k<n>` with no named group) and the syntax of other dialects is refused (`(?i)hello`, `a++`, `(?>a)`, `(?P<n>a)`). Two readings of that mode are applied before the engine, which reads them as the `u` flag would: `\u{` is the letter `u` followed by a brace, and a quantifier cannot follow `\b` or `\B`. Two limits refuse a pattern JavaScript would compile, both far past a hand-written pattern: one longer than 4096 UTF-16 code units, and one with groups nested more than 255 deep. The first bounds the stack the engine needs, since it recurses once per alternative; the compile runs on a thread of its own with a stack sized for the pattern, so it does not depend on the caller's thread. `packages/config/test/native-reflex-pattern.test.ts` runs a corpus of patterns through this check and through `new RegExp`.

## What stays in TypeScript

`@cohost/config` keeps the pino logger and its log files and pretty printing, `env`, `envOr` and the `urls` service-address functions, and the generated types. These are TypeScript's own concerns: a log line is written per event and a call into Rust per line would cross the boundary far too often, and the helpers read the process environment of the TypeScript process. The Rust server writes its own logs. The facade functions `loadPersonality` and `loadExpressions` call the wrapper.

Under the control pass, `@cohost/control` keeps `cohostctl`'s argument parsing, usage text, exit codes and printing, the entry scripts of the container healthcheck and the unit runner, and the facade; the rest is the crate (CORE-TS-003). The Redis traffic of the controller (the group reset, the `service.lifecycle` audit record) is the crate's, through `cohost-bus`; the tracker's feed (`recentHealth`, `tailHealth`) stays with the caller that owns a bus, which hands each heartbeat to the tracker.

## Schema ownership and generated types

The Rust crate owns the schema. A Rust struct per section, with serde and a JSON Schema derive, defines each key with its type, default, bounds and rules. The `build:native` task writes its outputs under `build/native/`, git-ignored and never committed: `config.schema.json`, a JSON Schema with a definition per section, which the settings editor serves with the presentation table; `config.d.ts`, the types that `@cohost/config` re-exports; and `constants.js` with its `constants.d.ts`, the small runtime constants TypeScript needs (the nine `Emotion` values, from which the bus builds its zod enum, and the crate's version). Every build regenerates all four, so they cannot be stale, and type-checking the TypeScript needs the Rust build first. Every importer keeps `import { ... } from "@cohost/config"`, with types that follow the Rust. zod leaves the config package.

Rules a JSON Schema cannot express (the cross-key checks that are `refine` calls in the zod schema today) are Rust functions in the crate, each named in the specs. The config wrapper exposes one `validate(section, json)` call that runs the schema and every rule within that section and returns the problem list (a rule that reads two sections, `working_memory_own_lines` today, is run by the loader where the unit holds both, as the TypeScript loader does); the store crate calls the same function itself on every write, so a write is checked once, inside Rust; the loader, the editor and the store's writes all use it. Nothing in TypeScript validates a setting on its own and no TypeScript copy of a rule exists: the JSON Schema is for display (labels, bounds, hints). A route that lets the dashboard UI call `validate` is the dashboard segment's to add if the UI needs it.

## The napi boundary

A wrapper function takes JSON text and returns JSON text or a value described by a generated type: plain data in both directions, no live Rust object that Node holds beyond the store handle and the control wrapper's health tracker handle (Long actions). Node keeps a handle and closes it explicitly. An error crosses as a plain error whose message is JSON (`kind`, `message`, and the problem list where there is one); the TypeScript facade catches it and rethrows the same `ConfigError`, store and control error classes as today, so `instanceof` and every existing handler keep working.

The facade keeps the name, the sync or async nature and the parsed return type of every former export: the facade parses the JSON, and a caller changes nothing. Calls that were asynchronous (the store's and the control plane's) stay asynchronous and run off the Node thread; the configuration loader and the pure helpers stay synchronous.

The loader's warnings (unknown keys) cross as data with its result, and the facade logs them through the config logger; the Rust server logs the same list through its own logger. A failure whose message is not the JSON above (a Rust panic or an napi error) is rethrown by the facade as an error of kind `internal` with the raw message. Calls on one store handle that overlap run one at a time in call order, and a call still running when the handle is closed finishes first.

A package whose addon cannot be loaded (the file is missing, built for another platform, or out of step with the facade) throws at import, one error naming the file and the fix (`mise run build:native`); there is no fallback. Each addon reports its crate version, and a mismatch with the version the facade was built against fails the same way.

A store handle used after `close` throws a clear error, and a second `close` does nothing. A handle that is never closed is closed when it is garbage-collected and when the process exits, so no write lock is left behind.

### Long actions

A control action that reports progress while it runs (a launch builds images for many minutes) crosses as a job (CORE-BND-011): the wrapper starts the action on a thread of its own and returns a job id; `pollJob(id, after)` returns the phases and decoded build events produced after a cursor, a new cursor and, once the action ended, its result; `cancelJob(id)` asks it to stop. The facade polls, calls the caller's `onPhase` and `onOutput` in order and resolves with the result, so a caller keeps its callbacks and no callback crosses. The Rust server links the crate and reads the events from the job directly. The controller and stack take the Redis URL where the TypeScript took a `Bus` (CORE-BND-013). The health tracker is the second live object, a handle with the store handle's rules (CORE-BND-012).

### Boundary and gate

Calls are coarse by construction: the loader once at a service's start; the store and the control plane per operator action or per dashboard request; never per bus event, frame or sample. The gate (HLD tenet 12) is measured: each crate has a benchmark task that records a service's start time and each wrapper call's latency against the TypeScript baseline taken before the crate lands. The crate lands when it stays within the bound stated in the specs (Open Questions: the bound). The TypeScript figures (median and 95th percentile over at least 30 runs on one machine, with the commit they were measured at) are recorded in this segment's arrow document before the crate's code lands, and the benchmark compares the Rust figures with those recorded ones, so the TypeScript implementation is deleted without losing the baseline.

## Behavior parity

The CFG, STORE and CTRL specs stay the source of truth. The existing TypeScript tests of each package are kept and run against the facade, which now calls the wrapper, so the same assertions exercise the Rust code through the same API. Tests of behavior that the Rust server reaches without Node (the schema's rules, the store's transactions, the control plane's Compose commands) are also written as Rust tests in the crate. A spec's behavior is verified in the layer where a defect would show: the Rust test for the logic, the facade test for the boundary.

## Build

The workspace `Cargo.toml` already takes every `crates/*` member. The build adds the six crates, the JSON Schema and declaration generation, and the three wrappers' release builds to the `build:native` task, with no system-wide install (tenet 14): the Rust toolchain and the Zig linker come from the repository as for the bus. New build output goes under `build/` (desktop-app design, "Build and distribution"): each addon is written to `build/native/<crate>.<platform>-<arch>-gnu.node`, and each package loads its addon from that one path with no search path, as `@cohost/bus` does. The existing bus addon keeps its place until the build-output move (desktop-app, Deferred 5). The store's SQLite is compiled into its crate; no system SQLite or its headers are needed.

## Delivery order

Config, then store, then control, one pass through the arrow each, following the dependencies above. A crate's pass ends when its specs are met, its facade tests pass against the wrapper, its benchmark is within the bound, and the TypeScript implementation it replaces is deleted in the same change: no TypeScript copy stays beside the Rust one (pre-alpha, no compatibility shim).

## Test plan

Tests cite their specs with `@spec`. A crate's pass writes its tests first, and the existing TypeScript tests of the package it replaces are the parity suite (CORE-PAR-001).

| Specs | Layer | What the tests do |
|---|---|---|
| CORE-LAY-001, CORE-LAY-002, CORE-LAY-004, CORE-LAY-005, CORE-SCH-001, CORE-SCH-002, CORE-BND-005, CORE-BND-006, CORE-TS-001, CORE-BLD-001 to CORE-BLD-004 | `node:test`, `packages/config/test/native-core-layout.test.ts` | Written (todo until each crate's pass): the crate layout and dependency edges, where an addon may be loaded, what stays in the config package, the build tasks and their order. The addon check (CORE-LAY-005) reads every script of the checkout, tests and benchmarks included, and its rule is tested now on example files. |
| CORE-LAY-003, CORE-PAR-002 | Rust, each pure crate | Every public function the wrappers and the Rust server call has a test of its behavior; the error-to-JSON function is tested with each error kind. |
| CORE-SCH-003, CORE-SCH-004 | TypeScript, the config package | The re-exported types compile against the generated file; the bus's `Emotion` enum equals the nine generated values and the crate version in `constants.js` equals the addon's. |
| CORE-SCH-005 to CORE-SCH-007 | Rust (`cohost-config`, `cohost-store`) and the facade tests | `validate` returns the problem list `parseConfig` gave for the same inputs (the CFG test fixtures run through both until the TypeScript is deleted, then from stored expectations), throws `unknown-section`; a store write validates once, inside Rust; the loader's unknown-key paths come back as data and the facade logs the one warning. |
| CORE-BND-001 to CORE-BND-004, CORE-BND-007 to CORE-BND-010 | Facade tests against the built addon | JSON in and out, no callbacks; each error kind round-trips to its class, a non-JSON failure becomes `internal`; each export keeps its shape; an async call leaves the event loop free; overlapping calls on one handle keep call order; a closed handle throws `closed`, a second close is a no-op, a running call finishes before close; a version mismatch throws at import; an unclosed handle is closed at exit with its transaction rolled back. |
| CORE-TS-002 | `node:test` | No production TypeScript file implements a behavior the crate implements, checked by the list of files each package may hold. |
| CORE-GATE-001, CORE-GATE-002 | Benchmark tasks, one per crate | Report median and 95th-percentile start time and call latency against the recorded TypeScript figures. |

## Decisions & Alternatives

| Decision | Chosen | Alternatives Considered | Rationale |
|---|---|---|---|
| Order of the three crates | config, store, control | The issue's order (store first); a small config core first, then the rest of config last | Owner decision: the store imports the config schema, secret paths, unit declarations and YAML, and control imports both, so each crate builds on a finished one. Splitting config would design it twice. |
| Where the schema lives | In Rust; the TypeScript types and the JSON Schema are generated | zod stays the source and Rust reads an exported JSON Schema; two schemas kept equal by tests | Owner decision: one source for a schema that a Rust server and every TypeScript importer of `@cohost/config` share (tenet 11). A zod source leaves the 20 custom rules to be written twice; two sources can drift. |
| What stays TypeScript in config | The logger, `env`, `urls` and the generated types | Port the logger too | Owner decision: a log line is per event, so a call into Rust per line crosses the boundary far too often, and the helpers read the TypeScript process's environment. |
| Where the new intent lives | This one segment | A section in each of the three existing LLDs; one segment per crate | Owner decision: the layout, boundary and build rules are the same for all three, and the three existing documents keep to behavior. |
| Addons | One per crate | One addon for all three | Services other than the dashboard use only the configuration; one addon would load SQLite and Compose code into each of them. The store wrapper needs nothing of config across the boundary, since the store crate links the config crate in Rust. |
| What crosses the boundary and how types arrive | JSON text and generated types | napi-rs object mapping with its own declaration file | napi's generated types cannot express the schema's bounds and defaults, and the editor needs the JSON Schema anyway, so the JSON path carries both. |
| Runtime constants and loader warnings | A generated `constants.js`; warnings returned as data and logged by the facade | The addon serves the constants; a TypeScript constant checked by a test; a log callback into TypeScript | The bus needs the `Emotion` list without loading the config addon, and a generated file cannot drift from Rust. A callback would cross the boundary per message. |
| Generated files | Built under `build/native/` and never committed | Committed, with a CI check that regenerates and diffs them | Owner decision: a built file cannot go stale, and the repository holds no generated source. TypeScript tooling needs the Rust build first. |
| Checking a value against the cross-key rules | One Rust `validate` call; the JSON Schema is display only | A TypeScript mirror of the rules in the UI | Owner decision: one copy of each rule (tenet 11), and the UI does not validate today. A mirror would be a second copy nothing uses. |
| What a YAML syntax error reports | Its line and column | The parser's own message or reason code | A parser's message can quote the source line, which may hold a credential. |
| What the unknown-key report compares a key with | The schema | The parsed tree | A key whose value parsed to nothing is absent from the parsed tree and would be reported as unknown, and a tree that has crossed the napi boundary as JSON cannot show it either. |
| How a number that is not finite is carried | A marker text in the value tree and across the boundary, read by the schema engine as the number | Written as `null`, as `JSON.stringify` does; a list of the paths beside the tree | A `null` is an absent key (CFG-LOAD-002), so the bad value would save as the default without a problem. A list beside the tree must follow every step that moves a key, and every boundary call would carry a second argument. |
| The dialect a reflex's `match` is checked in | JavaScript's, with an ECMAScript engine in the crate (`regress`) | The Rust dialect (`fancy_regex`), with salience guarding its own compile; compiling the pattern in the TypeScript facade | Owner decision: the load accepts exactly what salience compiles, so a bad pattern fails at load and a good one is never refused. A Rust-dialect check passes patterns that fail when salience starts and refuses patterns it runs. A check in the facade is one the Rust server does not run (tenet 11). |
| Errors, API shape, load failure, handle lifecycle | Facade rethrows the existing classes from JSON errors; every export keeps its shape; throw at import on a load or version failure; strict handle with cleanup on collection and exit | The addon throws classes itself; redesign each API in its pass; throw at first call; no cleanup of a leaked handle | Owner decision: callers change nothing, a broken build fails at start and not mid-run, and a leaked handle cannot hold the SQLite write lock. |
| How progress crosses | Job id and polling, the facade rebuilding the callbacks | One threadsafe callback per long call, amending CORE-BND-001 | Owner decision: the no-callback rule stays whole, and the Rust server, which links the crate, never polls. |
| How the controller reaches the bus | `cohost-control` depends on `cohost-bus` and takes the Redis URL | Rust returns a plan and the facade runs the bus steps | Owner decision: the order of reset, stop and start is one piece of Rust, not split across two languages; the callers pass a URL where they passed a `Bus`. |
| How tenet 12's gate is met | A measured gate per crate: start time and call latency against the TypeScript baseline | Amend tenet 12 to allow a shared-implementation reason; a tenet 11 carve-out | Owner decision: tenet 12 stays as written, and a measured cost shows the crossing does no harm. The bus and the latency baseline already work this way. |

## Open Questions & Future Decisions

1. The gate's bound: how much start time and per-call latency the wrapper may add to the TypeScript baseline. It is set from the baseline once measured, before each crate's code lands.
2. The SQLite binding and the encryption and YAML crates the store and config use, decided in each crate's own pass.
3. Whether the Rust server's logging (its own crate or `tracing` in the server) shares log-file rules with the TypeScript logger; the Rust server epic decides.
4. The job's event buffer limit and what polling returns when a caller falls behind. Decided in the control pass.
5. Two processes on one SQLite file (the Rust dashboard server beside `cohostctl` and the `config:*` tasks): who writes, the busy timeout and who runs recovery. STORE-DB-003 already states the timeouts per process; the store pass confirms them for the Rust implementation.
6. Versioning of the three crates and wrappers beyond the version check at load: whether they release together. Decided in the config pass.
7. Which crate owns `loadPersonality` and `loadExpressions`: the file parsing is `cohost-config`'s and the facade calls it. Confirmed in the config pass.
8. The supported platforms: the addon name carries `-gnu`, as the bus addon's does; other targets are not built until the app needs them. Confirmed in the config pass.
9. Who measures the gate baseline, on which workload, and what counts as a pass; the first part of the config pass.

## References

- Issue #416; the config ([config](../config/config-design.md)), settings-store ([settings-store](../settings-store/settings-store-design.md)) and control-plane ([control-plane](../control-plane/control-plane-design.md)) segments; the event-bus segment's native layer ([event-bus](../event-bus/event-bus-design.md)); the desktop-app segment ([desktop-app](../desktop-app/desktop-app-design.md)); HLD tenets 11, 12 and 14, and the Native layer.
