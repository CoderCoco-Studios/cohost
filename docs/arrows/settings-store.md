# Arrow: settings-store

The settings store: the Rust crate `cohost-store` that the app links, with `@cohost/store` as its TypeScript facade for the unit runner and tests. The SQLite store on the host (settings, personality and expressions documents, AES-256-GCM-encrypted credentials, generated keys, the control token's verifier), the master key file, per-unit projections, in-memory credential delivery to containers and host-run services, unit state keys, the reflection outbox, backups, YAML export and import, and the place each operation has in the app.

## Status

**MAPPED.** 78 specs: 78 `[x]`, 0 `[ ]`, 0 `[D]`. The store's operations are built, and the app is where the owner performs them ([one operator surface](../decisions/one-operator-surface.md)). The migration runner of STORE-DB-007 is built and tested with steps of the test's own (`crates/cohost-store/tests/migrate.rs`); the build's list of migrations stays empty until schema version 2.

- **The store's calls for the app (built).** The store prints no recovery key and always sets the unconfirmed flag, at creation, rotation and a reset of the credentials, and reports and clears it for its caller (STORE-KEY-002, -007, -009, -010); its refusal for a missing key names the app's recovery screen (STORE-KEY-003). Setting the token is one operation that returns a generated token once (STORE-TOK-001), and replacing it changes the verifier, the session key and the listener key alone (STORE-TOK-008). Backups are taken on request and listed from their directory without opening the database (STORE-DB-008, STORE-DB-012); an export refuses a short passphrase in the store (STORE-IO-008). A start with no store creates and seeds one, and a store that can be used and holds no verifier starts the app in setup mode, where the app sets no token of its own (STORE-APP-002). The app's store routes show three values and no other: the generated control token, the recovery key and the ears listener key (STORE-APP-003; dashboard DASH-SET-STORE-001 to -013).
- **One operator surface.** The store has no command-line program and `mise.toml` no task that runs one, and the facade's callers are the unit runner, tests and `scripts/dev/` (STORE-PKG-001, STORE-PKG-003, STORE-APP-001). The store's read of the listener key is the app's; the facade and the wrapper offer it to tests only (STORE-TOK-007). `CONTROL_TOKEN` in the environment is refused by the app alone, with a text that says the token is set in the app, and no TypeScript program asks for the token (STORE-TOK-005). The outbox is written 0644 and the store's one function returns `applied`, `kept` or `none`; the app creates `<dataDir()>/memory` before a reflect and alone applies the outbox, at its Reflect action's end and its start (STORE-OUT-001, STORE-OUT-002, both built: the control crate's `ensure_memory_dir` and the dashboard crate's `outbox_after_reflect`); the unit runner applies no outbox, serves the `dev:<service>` tasks only and sets up no store: with no store, or a store with no control-token verifier, it exits 1 saying that cohost is set up in the app (STORE-DLV-007).
- **Starts.** The projections and the delivery around every start (`crates/cohost-control/src/provision.rs`), the unit runner, the boot order, the state files and the reflection outbox are built, with re-delivery to waiting units (STORE-DLV-005). An emotion map save from the dashboard rewrites the projections of the units that declare the `expressions` document (STORE-PROJ-007, `expressionsUnits()`).
- **Dashboard.** Its settings, personality and secret routes, the bearer check against the verifier with its bounded queue and cache, the session key, recovery mode for the four causes with the recovery-key banner, and the outbox and the day's backup at its start. `CONTROL_TOKEN` in the process environment is refused and no program reads it as a credential (STORE-TOK-005).
- **Texts.** The write refuses a personality or a credential that holds an unpaired UTF-16 surrogate at `personality` or the credential's path (STORE-SET-009, `text_issue` in `crates/cohost-store/src/store.rs`); a settings tree, a map of sections and an import plan cross the facade with such a text as given, an import of a plan that holds one is refused at its key, and an export's or a part's text that holds one is an issue of that file (STORE-SET-010, STORE-IO-007; `crates/cohost-store/src/codec.rs`, `crates/cohost-store-node/src/lib.rs`). The reflection outbox's write refuses such a text and writes nothing, the two texts crossing the facade as JSON text (STORE-OUT-003; `write_personality_outbox` in `crates/cohost-config/src/outbox.rs`, `nativeWritePersonalityOutbox` in `packages/config/src/native.ts`). Tests: `packages/store/test/store-text.test.ts`, `packages/config/test/projection.test.ts`, `crates/cohost-store/tests/store.rs`, `codec.rs`, `crates/cohost-config/tests/data.rs`.
- **Docs.** The docs site describes the store, with the Settings, backups and recovery page.

## Orientation

- Design: LLD § The database (library, tables, transactions, backups), Keys (master key, encryption, the control token), Projections, Credential delivery (the carrier comparison), Unit state keys, The reflection pass's write, Seeding, export and import, Operations and where the app offers them, First run, Replacing the token, The recovery key in the app, Recovery, Decisions & Alternatives (TPM sealing recorded, not built).
- The app links the crate; only `@cohost/control`'s unit runner, tests and `scripts/dev/` import the package (STORE-PKG-001); services read `settings.json` through `@cohost/config` (CFG-LOAD-001).
- The ears listener key's label stays in control-plane CTRL-RUNTIME-017; the store derives and keeps the key (STORE-TOK-002) and gives it to the app, which writes it to the desktop audio helper's standard input and shows it on the Store screen (STORE-TOK-007; dashboard DASH-HOST-HELPER-004, DASH-SET-STORE-012; ears EARS-SRC-021, EARS-EX-002).
- Cross-segment edges of the pass: setup mode, the owner session and the Store screen are the dashboard's (DASH-HOST-SETUP-*, DASH-SHELL-OWN-*, DASH-SET-STORE-*); the window's owner session is the desktop app's (DESK-UNL-*).

## References

### HLD
- docs/high-level-design.md (Tenet 7, Segments table, Key Design Decisions: Configuration split, Trust boundary)

### LLD
- docs/intent/settings-store/settings-store-design.md

### EARS
- docs/intent/settings-store/settings-store-specs.md (78 specs, prefix `STORE`: 77 `[x]`, 1 `[ ]`, 0 `[D]`)

### Tests
- packages/store/test/store-db.test.ts, store-keys.test.ts, store-token.test.ts, store-write.test.ts, store-io.test.ts, store-boundary.test.ts, store-outbox.test.ts, store-text.test.ts
- packages/store/test/store-project.test.ts, store-peek.test.ts
- packages/config/test/projection.test.ts; packages/shared/test/credentials.test.ts, state.test.ts; packages/control/test/manifest-contract.test.ts, run-unit.test.ts, healthcheck.test.ts
- crates/cohost-dashboard/tests/recovery.rs, start.rs, config.rs, secrets.rs, settings.rs, routes.rs, deliver.rs, access.rs

### Code
- crates/cohost-store/src/ (`db.rs`, `store.rs`, `keys.rs`, `token.rs`, `recovery.rs`, `codec.rs`, `outbox.rs`, `projection.rs`, `delivery.rs`), crates/cohost-store-node/, packages/store/src/ (the facade: `native.ts`, `store.ts`, `keys.ts`, `token.ts`, `paths.ts`, `errors.ts`, `codec.ts`, `outbox.ts`, `project.ts`, `deliver.ts`)
- packages/config/src/units.ts, projection.ts, outbox.ts; packages/shared/src/credentials.ts, state.ts
- crates/cohost-control/src/provision.rs; packages/control/src/run-unit.ts; crates/cohost-dashboard/src/recovery.rs, settings.rs, secrets.rs, access.rs, deliver.rs

## Architecture

**Purpose:** one place for every setting and credential, with no credential on disk in plaintext and no service touching the store.

**Key Components:**
1. `db.rs`: the one module of the crate that opens a database.
2. `keys.rs`, `token.rs`: the master key file, AES-256-GCM values, the scrypt verifier, the session and listener keys.
3. `projection.rs`, `delivery.rs`: projections and the credentials message (`docker exec` into `/run/cohost`, or a pipe from the unit runner).
4. `codec.rs`: export and import.
