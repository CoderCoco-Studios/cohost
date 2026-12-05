# Arrow: settings-store

`@cohost/store`: the SQLite settings store on the host (settings, personality and expressions documents, AES-256-GCM-encrypted credentials, generated keys, the control token's verifier), the master key file, per-unit projections, in-memory credential delivery to containers and host-run services, unit state keys, the reflection outbox, backups, YAML export and import, and the `mise run config:*` tasks.

## Status

**MAPPED.** 77 specs: 76 `[x]`, 1 `[ ]`, 0 `[D]`. The gap is STORE-DB-007, which has its mechanism but no migration until schema version 2.

- **Package and tasks.** The package and its tasks (`config:project` and `deliver` included) are built. The store-opening `mise` tasks are raw, so the recovery key and the hidden prompts reach the terminal (STORE-KEY-002, deployment DEPLOY-TOOL-024), and under the test environment (`COHOST_TEST_ENV`) the key file has no default path (STORE-KEY-001). `mise run config:listener-key` prints the stored ears listener key alone on standard output, for a pipe into a program that sends audio to ears, and its task sends its build output to standard error (STORE-TASK-007; `listenerKey` in `packages/store/src/cli/run.ts`). A `config:*` task decodes a file, the edited personality and standard input strictly and refuses bytes that are not valid UTF-8, naming the file (STORE-TASK-008; `utf8Text` and `nextLine` in `packages/store/src/cli/io.ts`, `importCmd` and `personality` in `packages/store/src/cli/run.ts`).
- **Starts.** The projections and the delivery around every start (`packages/control/src/provision.ts`), the unit runner, the boot order, the state files and the reflection outbox are built, with re-delivery to waiting units (STORE-DLV-005). An emotion map save from the dashboard rewrites the projections of the units that declare the `expressions` document (STORE-PROJ-007, `expressionsUnits()`).
- **Dashboard.** Its settings, personality and secret routes, the bearer check against the verifier with its bounded queue and cache, the session key, recovery mode for the four causes with the recovery-key banner, and the outbox and the day's backup at its start. `CONTROL_TOKEN` in the process environment is refused, by the unlock task too, and no program is exempt or reads it as a credential (STORE-TOK-005).
- **Texts.** The write refuses a personality or a credential that holds an unpaired UTF-16 surrogate at `personality` or the credential's path (STORE-SET-009, `text_issue` in `crates/cohost-store/src/store.rs`); a settings tree, a map of sections and an import plan cross the facade with such a text as given, an import of a plan that holds one is refused at its key, and an export's or a part's text that holds one is an issue of that file (STORE-SET-010, STORE-IO-007; `crates/cohost-store/src/codec.rs`, `crates/cohost-store-node/src/lib.rs`). The reflection outbox's write refuses such a text and writes nothing, the two texts crossing the facade as JSON text (STORE-OUT-003; `write_personality_outbox` in `crates/cohost-config/src/outbox.rs`, `nativeWritePersonalityOutbox` in `packages/config/src/native.ts`). Tests: `packages/store/test/store-text.test.ts`, `packages/store/test/store-cli.test.ts`, `packages/config/test/projection.test.ts`, `crates/cohost-store/tests/store.rs`, `codec.rs`, `crates/cohost-config/tests/data.rs`.
- **Docs.** The docs site describes the store, with the Settings, backups and recovery page.

## Orientation

- Design: LLD § The database (library, tables, transactions, backups), Keys (master key, encryption, the control token), Projections, Credential delivery (the carrier comparison), Unit state keys, The reflection pass's write, Seeding, export and import, The `config:*` tasks, Recovery, Decisions & Alternatives (TPM sealing recorded, not built).
- Only the dashboard, `@cohost/control` and the task entry points import the package (STORE-PKG-001); services read `settings.json` through `@cohost/config` (CFG-LOAD-001).
- The ears listener key's label stays in control-plane CTRL-RUNTIME-017; the store derives and keeps the key (STORE-TOK-002) and hands it to the owner-run audio clients through `config:listener-key` (STORE-TASK-007; ears EARS-SRC-021, EARS-EX-002).

## References

### HLD
- docs/high-level-design.md (Tenet 7, Segments table, Key Design Decisions: Configuration split, Trust boundary)

### LLD
- docs/intent/settings-store/settings-store-design.md

### EARS
- docs/intent/settings-store/settings-store-specs.md (77 specs, prefix `STORE`: 76 `[x]`, 1 `[ ]`, 0 `[D]`)

### Tests
- packages/store/test/store-db.test.ts, store-keys.test.ts, store-token.test.ts, store-write.test.ts, store-io.test.ts, store-cli.test.ts, store-boundary.test.ts, store-outbox.test.ts, store-text.test.ts
- packages/store/test/store-project.test.ts, store-peek.test.ts
- packages/config/test/projection.test.ts; packages/shared/test/credentials.test.ts, state.test.ts; packages/control/test/manifest-contract.test.ts, provision.test.ts, run-unit.test.ts, cli-deliver.test.ts, healthcheck.test.ts
- services/dashboard/test/recovery.test.ts, recovery-start.test.ts, settings.test.ts, secrets.test.ts, expressions.test.ts, routes.test.ts, service.test.ts, deliver.test.ts, unlock.test.ts

### Code
- crates/cohost-store/src/ (`db.rs`, `store.rs`, `keys.rs`, `token.rs`, `recovery.rs`, `codec.rs`, `outbox.rs`, `projection.rs`, `delivery.rs`), crates/cohost-store-node/, packages/store/src/ (the facade: `native.ts`, `store.ts`, `keys.ts`, `token.ts`, `paths.ts`, `errors.ts`, `codec.ts`, `outbox.ts`, `project.ts`, `deliver.ts`, `cli/`); the `config:*` tasks of `mise.toml`
- packages/config/src/units.ts, projection.ts, outbox.ts; packages/shared/src/credentials.ts, state.ts
- packages/control/src/provision.ts, run-unit.ts; services/dashboard/src/recovery.ts, settings.ts, secrets.ts, expressions.ts, access.ts, deliver.ts

## Architecture

**Purpose:** one place for every setting and credential, with no credential on disk in plaintext and no service touching the store.

**Key Components:**
1. `db.rs`: the one module of the crate that opens a database.
2. `keys.rs`, `token.rs`: the master key file, AES-256-GCM values, the scrypt verifier, the session and listener keys.
3. `projection.rs`, `delivery.rs`: projections and the credentials message (`docker exec` into `/run/cohost`, or a pipe from the unit runner).
4. `codec.rs`, and the facade's `cli/*.ts`: export, import and the `config:*` tasks.
