/**
 * The settings store's facade. The store itself (the SQLite tables, the one write, the reads, the master key, backups and recovery) is the
 * Rust crate `cohost-store` (native-core, STORE-PKG-*): this file opens it through the addon and is the API its TypeScript callers use.
 * Calls cross the boundary as JSON; a failure is rethrown as a `StoreError`; what the recovery-key notice and the warnings write is
 * collected by the addon and written here to the outlets the caller named, so no callback crosses (CORE-BND-001).
 */
import { dataDir, parseExpressionMap, type Config, type ExpressionMap } from "@cohost/config";
import {
  BUSY_RETRY_MS as GENERATED_BUSY_RETRY_MS, BUSY_TIMEOUT_MS as GENERATED_BUSY_TIMEOUT_MS, PERSONALITY_MAX_BYTES as GENERATED_PERSONALITY_MAX_BYTES,
  SCHEMA_VERSION as GENERATED_SCHEMA_VERSION, SEED_FILES as GENERATED_SEED_FILES,
} from "../../../build/native/store.constants.js";
import { StoreError, type StoreIssue } from "./errors.js";
import type { NoticeOut } from "./keys.js";
import { binding, call, callAsync, json, toJson, type NativeHandle, type Output } from "./native.js";
import { keyFilePath } from "./paths.js";

/** The newest schema version this build knows (STORE-DB-007). */
export const SCHEMA_VERSION: number = GENERATED_SCHEMA_VERSION;
/** The longest personality the store holds, in bytes of UTF-8, as the personality route allows. */
export const PERSONALITY_MAX_BYTES: number = GENERATED_PERSONALITY_MAX_BYTES;
/** The busy timeouts of STORE-DB-003: the dashboard's short one (it retries asynchronously) and everyone else's. */
export const BUSY_TIMEOUT_MS = GENERATED_BUSY_TIMEOUT_MS;
/** The dashboard's retry delays for a write blocked past its timeout (STORE-SET-004). */
export const BUSY_RETRY_MS = GENERATED_BUSY_RETRY_MS;
/** The examples a new store is seeded from (STORE-IO-005). */
export const SEED_FILES = GENERATED_SEED_FILES;

export interface StoreOptions {
  /** The data directory; `dataDir()` by default. */
  dataDir?: string;
  /** The master key file; `keyFilePath()` by default. */
  keyFile?: string;
  /** Which program opens the store: the dashboard's busy timeout is 250 ms, every other program's 5000 ms (STORE-DB-003). */
  profile?: "dashboard" | "other";
  /** Where the seed examples are: `config/` under the workspace root by default (STORE-IO-005). */
  seedDir?: string;
  /** Whether a store this call creates is seeded; false for the new store that replaces a damaged one (STORE-TASK-006). */
  seed?: boolean;
  /** Where the recovery-key notice goes: standard output by default, never a logger (STORE-KEY-002). */
  notice?: NoticeOut;
  /** Where the store's warnings go (a loose file mode); standard error by default. */
  warn?: (message: string) => void;
  /**
   * Open even when the master key is missing, wrong or readable by others: `keyProblem` then says why, and every operation
   * that needs the key throws it. The recovery tasks and `checkStore` open this way.
   */
  keyOptional?: boolean;
  /** Whether a missing key file may be created (STORE-KEY-002); true by default. */
  createKey?: boolean;
  /** The workspace root `config:project` writes `data/projections/` under; the root found from the working directory by default. */
  workspaceRoot?: string;
}

/** A change for `write`: sections, documents and credentials to set (a value) or remove (`null`). */
export interface StoreChange {
  /** Section documents by section path, sparse; `null` removes the section's row. */
  sections?: Readonly<Record<string, unknown>>;
  /** Remove every section `sections` does not name (an import of settings). */
  replaceSections?: boolean;
  /** The personality's Markdown; `null` removes it. */
  personality?: string | null;
  /** The emotion map (the emotion map's schema); `null` removes it. */
  expressions?: unknown;
  /** Credentials by concrete secret path; `null` clears one. */
  secrets?: Readonly<Record<string, string | null>>;
  /** Remove every credential `secrets` does not name (an import of credentials). */
  replaceSecrets?: boolean;
}

export interface WriteOptions {
  /** The revision the writer last read (the settings editor's etag); a different current revision applies nothing (STORE-SET-003). */
  expectedRevision?: number;
  /** The keys this write sets or removes; while the stored settings already fail the schema, only issues at or under these stop it (STORE-RCV-002). */
  only?: readonly string[];
  /** Validate and report as a write would, then roll back. */
  dryRun?: boolean;
}

export type WriteResult =
  | { ok: true; revision: number }
  | { ok: false; conflict: true; revision: number }
  | { ok: false; conflict?: false; issues: StoreIssue[] };

/** A problem that stops the store's use (STORE-RCV-001). */
export interface StoreProblem { cause: "damaged" | "newer" | "key" | "settings"; message: string; path?: string }

/** The process's own outlets for the recovery-key notice: the key to a terminal on standard output, the pointer to standard error. */
const defaultNotice = (): NoticeOut => ({
  isTTY: process.stdout.isTTY,
  write: (t: string) => process.stdout.write(t),
  warn: (t: string) => process.stderr.write(t),
});
const defaultWarn = (m: string): void => { process.stderr.write(`${m}\n`); };

/** Writes what a call collected to the outlets the caller named. */
function flush(text: string, notice: NoticeOut, warn: (message: string) => void): void {
  for (const o of json<Output[]>(text)) {
    if (o.stream === "write") notice.write(o.text);
    else if (o.stream === "warn") notice.warn(o.text);
    else warn(o.text);
  }
}

/** Writes what a failed call had already written to the outlets, then rethrows the failure. */
function flushThenThrow(e: unknown, notice: NoticeOut, warn: (message: string) => void): never {
  if (e instanceof StoreError) flush(JSON.stringify(e.out), notice, warn);
  throw e;
}

/** The options as the addon reads them (CORE-BND-001). */
export function nativeOptions(opts: StoreOptions): { text: string; notice: NoticeOut; warn: (m: string) => void } {
  const notice = opts.notice ?? defaultNotice();
  const text = JSON.stringify({
    dataDir: opts.dataDir ?? dataDir(), keyFile: opts.keyFile ?? keyFilePath(), profile: opts.profile, keyOptional: opts.keyOptional, createKey: opts.createKey,
    seed: opts.seed, seedDir: opts.seedDir, isTTY: !!notice.isTTY,
  });
  return { text, notice, warn: opts.warn ?? defaultWarn };
}

/** Runs a call that returns `{value, out}` and writes `out` to the outlets. */
async function withOutlets<T>(run: (options: string) => Promise<string>, opts: StoreOptions): Promise<T> {
  const o = nativeOptions(opts);
  const r = json<{ value: T; out: Output[] }>(await callAsync(() => run(o.text)).catch((e: unknown) => flushThenThrow(e, o.notice, o.warn)));
  flush(JSON.stringify(r.out), o.notice, o.warn);
  return r.value;
}

/** Opens the store, creating and seeding it when it does not exist (STORE-DB-002 to -004, -007, -009; STORE-KEY-002 to -005). */
// @spec STORE-DB-002, STORE-DB-003, STORE-DB-004, STORE-DB-007, STORE-DB-009, STORE-KEY-002, STORE-KEY-003, STORE-KEY-004, STORE-IO-005
export function openStore(opts: StoreOptions = {}): Promise<Store> {
  return Promise.resolve().then(() => {
    const o = nativeOptions(opts);
    let handle: NativeHandle;
    try {
      handle = call(() => new binding.StoreHandle(o.text));
    } catch (e) {
      return flushThenThrow(e, o.notice, o.warn);
    }
    try {
      flush(handle.takeOutput(), o.notice, o.warn);
      return new Store(handle, o.notice, o.warn);
    } catch (e) {
      handle.close();
      throw e;
    }
  });
}

/** A section or credential given as `undefined` removes it: JSON would drop the key, so it crosses to the addon as `null`. */
function nullUndefined(change: StoreChange): StoreChange {
  const fix = <T,>(m: Readonly<Record<string, T | undefined>> | undefined): Record<string, T | null> | undefined =>
    m === undefined ? undefined : Object.fromEntries(Object.entries(m).map(([k, v]) => [k, v === undefined ? null : v]));
  return { ...change, ...(change.sections === undefined ? {} : { sections: fix(change.sections) }), ...(change.secrets === undefined ? {} : { secrets: fix(change.secrets) }) };
}

interface Info { file: string; keyFile: string; dataDir: string; storeId: string; busyTimeoutMs: number; keyProblem: { kind: string; message: string } | null }

/** An open settings store. Every write goes through `write` (STORE-SET-001). */
export class Store {
  private readonly info: Info;

  constructor(private readonly handle: NativeHandle, private readonly notice: NoticeOut, private readonly warn: (m: string) => void) {
    this.info = json<Info>(call(() => handle.info()));
    this.lastStoreId = this.info.storeId;
  }

  get file(): string { return this.info.file; }
  get keyFile(): string { return this.info.keyFile; }
  get dataDir(): string { return this.info.dataDir; }
  /** `meta.store_id`, read at each access: a restore from another store's backup changes it (STORE-DB-011). After close the last answer stands. */
  get storeId(): string {
    try {
      this.lastStoreId = json<Info>(call(() => this.handle.info())).storeId;
    } catch (e) {
      if (!(e instanceof StoreError) || e.kind !== "closed") throw e;
    }
    return this.lastStoreId;
  }
  private lastStoreId: string;

  /** Why the master key cannot be used, when the store was opened with `keyOptional`. */
  get keyProblem(): StoreError | undefined {
    let p: Info["keyProblem"];
    try {
      p = json<Info>(call(() => this.handle.info())).keyProblem;
      this.lastProblem = p;
    } catch (e) {
      // After close the last answer stands.
      if (!(e instanceof StoreError) || e.kind !== "closed") throw e;
      p = this.lastProblem;
    }
    return p === null ? undefined : new StoreError(p.kind as StoreError["kind"], p.message);
  }
  private lastProblem: Info["keyProblem"] = null;

  /** Closes the store; a second close does nothing (CORE-BND-008). */
  close(): void { this.handle.close(); }

  private out(): void { flush(this.handle.takeOutput(), this.notice, this.warn); }

  /** `meta.revision`: incremented by every committed write (STORE-DB-006); the settings editor's etag. */
  revision(): number { return call(() => this.handle.revision()); }

  /** The stored section documents by section path, sparse (STORE-DB-005). */
  sections(): Record<string, unknown> { return json(call(() => this.handle.sections())); }

  /** The stored settings nested as the schema nests them, sparse. */
  settingsTree(): Record<string, unknown> { return json(call(() => this.handle.settingsTree())); }

  /**
   * The configuration (STORE-DB-010): every stored section assembled and validated with the settings schema, null values dropped, no
   * isolation override and no credential. Throws an `invalid` error listing every issue when the stored settings fail the schema.
   */
  // @spec STORE-DB-005, STORE-DB-010
  config(): Config { return json<Config>(call(() => this.handle.config())); }

  /** Every issue of the stored settings and documents against this build's schemas (STORE-RCV-001). */
  issues(): StoreIssue[] { return json(call(() => this.handle.issues())); }

  /** The personality's Markdown, or undefined when none is stored. */
  personality(): string | undefined { return call(() => this.handle.personality()) ?? undefined; }

  /** The emotion map, or undefined when none is stored. */
  expressions(): ExpressionMap | undefined {
    const raw = this.expressionsRaw();
    return raw === undefined ? undefined : parseExpressionMap(raw);
  }

  /** The stored emotion map as written (no defaults filled in), for an export. */
  expressionsRaw(): unknown {
    const raw = call(() => this.handle.expressionsRaw());
    return raw === null ? undefined : JSON.parse(raw);
  }

  /**
   * The stack read (STORE-SET-008): from one read transaction, the validated configuration and the secret paths that hold a
   * credential, never a value. Fails as `checkStore` reports when the store cannot be used.
   */
  // @spec STORE-SET-008
  stackRead(): { config: Config; credentials: string[] } { return json(call(() => this.handle.stackRead())); }

  /**
   * The stack read and every unit's projection from one read transaction (STORE-PROJ-003): writes `data/projections/` under `root` and
   * returns the stack read.
   */
  // @spec STORE-PROJ-003, STORE-SET-008
  projectStack(root: string): { config: Config; credentials: string[] } { return json(call(() => this.handle.projectStack(root))); }

  /** The secret paths the store holds a credential for, sorted. */
  secretPaths(): string[] { return json(call(() => this.handle.secretPaths())); }

  /** The credential at `path`, or undefined when none is stored. */
  secret(path: string): string | undefined { return call(() => this.handle.secret(path)) ?? undefined; }

  /** Every stored credential by path. */
  secretValues(): Record<string, string> { return json(call(() => this.handle.secretValues())); }

  /** Decrypts every row of `secrets` and `keys`, throwing a `damaged` error naming the first that fails (STORE-KEY-006). */
  verifyRows(): void { call(() => { this.handle.verifyRows(); }); }

  /**
   * The one write operation for settings, documents and credentials (STORE-SET-001): one `BEGIN IMMEDIATE` transaction that compares the
   * expected revision, applies the change, validates the whole assembled configuration and the documents, and commits only when
   * everything passes, incrementing `meta.revision` (STORE-SET-002, -003, -005, -006; STORE-DB-006).
   */
  // @spec STORE-SET-001, STORE-SET-002, STORE-SET-003, STORE-SET-005, STORE-SET-006, STORE-SET-007, STORE-DB-006, STORE-RCV-002, CFG-ENV-011
  write(change: StoreChange, opts: WriteOptions = {}): WriteResult {
    return json<WriteResult>(call(() => this.handle.write(toJson(nullUndefined(change)), JSON.stringify(opts))));
  }

  /**
   * `write` for the dashboard (STORE-SET-004): a write blocked past the 250 ms busy timeout is retried after 50, 100, 200, 400 and
   * 800 ms, yielding the event loop between tries, before it fails naming the store.
   */
  // @spec STORE-SET-004
  async writeWithRetry(change: StoreChange, opts: WriteOptions = {}): Promise<WriteResult> {
    for (let i = 0; ; i++) {
      try {
        return this.write(change, opts);
      } catch (e) {
        if (!(e instanceof StoreError) || e.kind !== "busy" || i >= BUSY_RETRY_MS.length) throw e;
        await new Promise((r) => setTimeout(r, BUSY_RETRY_MS[i]));
      }
    }
  }

  /** Sets one setting (a whole section when `path` is a section) through `write` (STORE-TASK-002). */
  setKey(path: string, value: unknown, opts: WriteOptions = {}): WriteResult {
    return json<WriteResult>(call(() => this.handle.setKey(path, toJson(value ?? null), JSON.stringify(opts))));
  }

  /** Removes one setting so its default applies (a whole section when `path` is a section) (STORE-TASK-002, STORE-RCV-002). */
  resetKey(path: string, opts: WriteOptions = {}): WriteResult {
    return json<WriteResult>(call(() => this.handle.resetKey(path, JSON.stringify(opts))));
  }

  /** Removes several settings in one write, so each default applies (STORE-RCV-002): the dashboard's recovery "reset all". */
  resetKeys(paths: readonly string[], opts: WriteOptions = {}): WriteResult {
    return json<WriteResult>(call(() => this.handle.resetKeys(JSON.stringify(paths), JSON.stringify(opts))));
  }

  // ---------------------------------------------------------------- the control token and generated keys

  /** Whether the store holds a token verifier. */
  hasVerifier(): boolean { return call(() => this.handle.hasVerifier()); }

  /**
   * Sets the control token (STORE-TOK-002): in one transaction the scrypt verifier, a new session key and the ears listener key derived
   * from it. The token itself is stored nowhere. Refuses one shorter than 32 characters after trimming, never naming it.
   */
  // @spec STORE-TOK-002
  setToken(token: string): number { return call(() => this.handle.setToken(token)); }

  /**
   * Checks a presented bearer value against the verifier (STORE-TOK-003), on the checker's own thread (STORE-TOK-006). When it verifies
   * while the store holds no ears listener key (after the credentials were discarded), the key is derived from it and stored.
   */
  // @spec STORE-TOK-003, STORE-TOK-006
  checkBearer(value: string): Promise<"ok" | "bad" | "busy"> {
    return callAsync(() => this.handle.checkBearer(value)).then((r) => r as "ok" | "bad" | "busy");
  }

  /** The session key (`keys.session`), re-read when `meta.revision` changed since it was read (STORE-TOK-004). */
  // @spec STORE-TOK-004
  sessionKey(): Buffer | undefined {
    const k = call(() => this.handle.sessionKey());
    return k === null ? undefined : Buffer.from(k, "base64url");
  }

  /** The ears listener key (`keys.ears-listener`) as 64 lowercase hex, or undefined when none is stored. */
  earsListenerKey(): string | undefined { return call(() => this.handle.earsListenerKey()) ?? undefined; }

  /** The state key of `unit` (`keys.state:<unit>`, STORE-STATE-001): 32 bytes, created at random when the store holds none. */
  // @spec STORE-STATE-001
  stateKey(unit: string): Buffer { return Buffer.from(call(() => this.handle.stateKey(unit)), "base64url"); }

  /**
   * Runs `fn`. Reads that must see one revision are single calls (`stackRead`, `projectStack`, `writeProjections`, `credentialsMessage`),
   * each one read transaction inside the addon (STORE-PROJ-003).
   */
  snapshot<T>(fn: () => T): T { return fn(); }

  // ---------------------------------------------------------------- the master key

  /** The key file's text, which is the recovery key (STORE-KEY-008 `--show`). */
  recoveryKey(): string { return call(() => this.handle.recoveryKey()); }

  /** Whether `meta.recovery_key_unconfirmed` is set (STORE-KEY-002, -010). */
  recoveryKeyUnconfirmed(): boolean { return call(() => this.handle.recoveryKeyUnconfirmed()); }

  /** Clears `meta.recovery_key_unconfirmed` (STORE-KEY-010). */
  confirmRecoveryKey(): void { call(() => { this.handle.confirmRecoveryKey(); }); }

  /**
   * Rotates the master key (STORE-KEY-007): every row of `secrets` and `keys` re-encrypted under a new key, the old key file kept as
   * `master.key.rotated-<stamp>`. The new recovery key is shown as STORE-KEY-002 shows one. Returns it.
   */
  // @spec STORE-KEY-007
  rotateKey(notice: NoticeOut): string {
    try {
      return call(() => this.handle.rotateKey(!!notice.isTTY));
    } finally {
      flush(this.handle.takeOutput(), notice, this.warn);
    }
  }

  /** Restores the key file from a recovery key (STORE-KEY-008). */
  // @spec STORE-KEY-008
  restoreKey(text: string): void { call(() => { this.handle.restoreKey(text); }); }

  /**
   * Discards every credential and generated key (STORE-KEY-009): after a backup, every row of `secrets` and `keys` is deleted and a new
   * key file made, with a new session key under it.
   */
  // @spec STORE-KEY-009
  resetCredentials(notice: NoticeOut): Promise<void> {
    return Promise.resolve().then(() => {
      try {
        call(() => { this.handle.resetCredentials(!!notice.isTTY); });
      } finally {
        flush(this.handle.takeOutput(), notice, this.warn);
      }
    });
  }

  /**
   * Replaces every row of every table with a checked backup's (STORE-TASK-005, STORE-DB-011); `meta.revision` becomes the current
   * revision plus one. Returns the new revision.
   */
  replaceFrom(source: string): number { return call(() => this.handle.replaceFrom(source)); }

  // ---------------------------------------------------------------- backups

  /** Takes a backup with SQLite's online backup to `<dataDir()>/store/backups/cohost-<yyyymmddThhmmssZ>.db`, keeping the ten newest (STORE-DB-008). */
  // @spec STORE-DB-008
  backup(opts: { keep?: string } = {}): Promise<string> { return callAsync(() => this.handle.backup(opts.keep)); }

  /** The day's first backup, or undefined when today already has one (STORE-DB-008). */
  dailyBackup(now: Date = new Date()): string | undefined {
    return call(() => this.handle.dailyBackup(Math.floor(now.getTime() / 1000))) ?? undefined;
  }

  // ---------------------------------------------------------------- projections, delivery, outbox, export

  /** The projection of a unit (STORE-PROJ-001). */
  projectionOf(unit: { id: string; composeName: string; config: readonly string[]; documents: readonly string[] }): unknown {
    return json(call(() => this.handle.projectionOf(JSON.stringify(unit))));
  }

  /** Writes the projections of `only` (default every projected unit) under the workspace root `root` (STORE-PROJ-002, STORE-PROJ-003). */
  writeProjections(root: string, only?: readonly unknown[]): void {
    call(() => { this.handle.writeProjections(root, only === undefined ? undefined : JSON.stringify(only)); });
  }

  /** The credentials message of a unit, or undefined for a unit that gets none (STORE-DLV-002). */
  credentialsMessage(unit: string): unknown {
    const m = call(() => this.handle.credentialsMessage(unit));
    return m === null ? undefined : JSON.parse(m);
  }

  /** The Pocket engine's token (STORE-DLV-006). */
  pocketToken(): string { return call(() => this.handle.pocketToken()); }

  /** Applies the reflection pass's personality outbox (STORE-OUT-002). */
  applyPersonalityOutbox(data: string): unknown { return json(call(() => this.handle.applyPersonalityOutbox(data))); }

  /** The export (STORE-IO-001, -002). */
  exportText(passphrase?: string): string { return call(() => this.handle.exportStore(passphrase)); }

  planChange(plan: string): { change: StoreChange; summary: unknown } { return json(call(() => this.handle.planChange(plan))); }

  importPlan(plan: string, dryRun: boolean): Promise<string> { return callAsync(() => this.handle.importPlan(plan, dryRun)); }
}

/** Takes the day's first backup (STORE-DB-008): a backup when the store holds none named for today's UTC date. */
export async function dailyBackup(store: Store, now: Date = new Date()): Promise<string | undefined> {
  const made = store.dailyBackup(now);
  return made;
}

/** Moves a damaged store aside as `cohost.db.damaged-<stamp>`, with its WAL and shared-memory files (STORE-TASK-006). */
// @spec STORE-TASK-006
export function moveDamagedAside(data: string = dataDir()): string { return call(() => binding.moveDamagedAside(data)); }

/** The section a dotted path belongs to (`brain.salience.cooldown_ms` → `brain.salience`), or undefined. */
export function sectionOf(path: string): string | undefined { return binding.sectionOf(path) ?? undefined; }

/**
 * Splits a settings tree, nested as the schema nests it, into section documents (STORE-DB-005). A top-level key or `brain` key that
 * names no section is an issue, as is a section that is not a mapping; values at secret paths are removed and listed.
 */
export function splitSettings(tree: unknown): { sections: Record<string, unknown>; issues: StoreIssue[]; credentials: string[] } {
  return json(call(() => binding.splitSettings(toJson(tree ?? null))));
}

/** The nested settings tree of section documents, sparse: what an export's `settings` holds. */
export function assembleSettings(sections: Readonly<Record<string, unknown>>): Record<string, unknown> {
  return json(call(() => binding.assembleSettings(toJson(sections))));
}

/**
 * Restores a backup into the live store (STORE-TASK-005, -006; STORE-DB-011): checks it on a private copy, backs up a readable live store,
 * moves a damaged one aside, replaces every table in one transaction and installs a kept key file the backup needs. Returns the new revision.
 */
// @spec STORE-TASK-005, STORE-DB-011
export function restoreBackup(source: string, opts: StoreOptions = {}): Promise<number> {
  return withOutlets<number>((o) => binding.restoreBackup(source, o), opts);
}

/**
 * The problems that stop the store's use (STORE-RCV-001), of one cause, the first that applies in the order damaged store, newer store,
 * missing or wrong key (or a key file others can read), invalid settings; an empty list when the store can be used. A store that does
 * not exist has no problem: it is created and seeded when a program opens it.
 */
// @spec STORE-RCV-001
export function checkStore(opts: StoreOptions = {}): Promise<StoreProblem[]> {
  return withOutlets<StoreProblem[]>((o) => binding.checkStore(o), opts);
}

/**
 * What a read-only look at the store finds, whatever else is wrong with it: the token verifier's text, the stored `dashboard` section and
 * the revision.
 */
export interface StorePeek { verifier: string | undefined; dashboard: unknown; revision: number | undefined }

/** Reads the token verifier, the stored `dashboard` section and the revision through a read-only connection; undefined when the file cannot be read. */
export function peekStore(opts: Pick<StoreOptions, "dataDir"> = {}): StorePeek | undefined {
  const raw = call(() => binding.peekStore(opts.dataDir ?? dataDir()));
  if (raw === null) return undefined;
  const p = JSON.parse(raw) as { verifier: string | null; dashboard: unknown; revision: number | null };
  return { verifier: p.verifier ?? undefined, dashboard: p.dashboard ?? undefined, revision: p.revision ?? undefined };
}

/** One backup file (STORE-DB-008): its name and the UTC time its name records. */
export interface BackupFile { name: string; time: string }

/** The backups of the store under `data`, newest first (STORE-DB-008); none when the directory is missing. */
export function listBackups(data: string = dataDir()): BackupFile[] { return json(call(() => binding.listBackups(data))); }
