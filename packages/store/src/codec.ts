/**
 * Export and import (STORE-IO-*): the format, the sealing of credentials, the plans and the import are the Rust crate's; this file passes
 * plans as JSON and gives its callers typed shapes.
 */
import { EXPORT_SCRYPT as GENERATED_EXPORT_SCRYPT, MIN_PASSPHRASE_LENGTH as GENERATED_MIN_PASSPHRASE } from "../../../build/native/store.constants.js";
import { StoreError, type StoreIssue } from "./errors.js";
import type { NoticeOut } from "./keys.js";
import { binding, call, callAsync, json, toJson, type Output } from "./native.js";
import { nativeOptions, type Store, type StoreChange, type StoreOptions, type WriteResult } from "./store.js";

/** The scrypt parameters of an export's passphrase key (STORE-IO-002). */
export const EXPORT_SCRYPT = GENERATED_EXPORT_SCRYPT;
/** The shortest passphrase an export of credentials takes. */
export const MIN_PASSPHRASE_LENGTH: number = GENERATED_MIN_PASSPHRASE;

/** The `secrets` block of an export: the key derivation and each credential sealed under it. */
export interface ExportSecrets { kdf: { alg: "scrypt"; N: number; r: number; p: number; maxmem: number; salt: string }; values: Record<string, string> }

/** The export format (STORE-IO-001, -002). */
// @spec STORE-IO-001, STORE-IO-002
export function exportStore(store: Store, opts: { passphrase?: string } = {}): string { return store.exportText(opts.passphrase); }

/** What an import replaces: each part present is replaced whole; an absent part is left as it is. */
export interface ImportPlan {
  /** Every section, replacing the stored ones. */
  sections?: Record<string, unknown>;
  personality?: string | null;
  expressions?: unknown;
  /** Credentials in plaintext, replacing every stored one. */
  secrets?: Record<string, string>;
  /** Credentials still sealed under a passphrase (an export's `secrets`), opened by `openSecrets`. */
  sealed?: ExportSecrets;
  /** Notes that are not problems: values dropped from the settings, paths in a secrets part that are not credentials. */
  notes: string[];
}

/**
 * Reads an export (STORE-IO-003): the whole store, so a part it does not hold is removed by the import. The text crosses as JSON
 * text, so one that holds an unpaired UTF-16 surrogate reaches the crate, which reports it as an issue of the file (STORE-IO-007).
 */
// @spec STORE-IO-003, STORE-IO-007
export function readExport(text: string): { plan: ImportPlan; issues: StoreIssue[] } { return json(call(() => binding.readExport(toJson(text)))); }

/** The texts of an import given as parts (STORE-IO-004): any of the settings, the personality, the expressions and the secrets. */
export interface ImportParts { settings?: string; personality?: string; expressions?: string; secrets?: string }

/** Reads parts (STORE-IO-004). Only the parts given are replaced; a part with an unpaired UTF-16 surrogate is an issue at its name (STORE-IO-007). */
// @spec STORE-IO-004, STORE-IO-007
export function readParts(parts: ImportParts): { plan: ImportPlan; issues: StoreIssue[] } { return json(call(() => binding.readParts(toJson(parts)))); }

/** Opens an export's sealed credentials with the passphrase; a value that does not open is an issue naming its path. */
export function openSecrets(sealed: ExportSecrets, passphrase: string): { values: Record<string, string>; issues: StoreIssue[] } {
  return json(call(() => binding.openSecrets(JSON.stringify(sealed), passphrase)));
}

/** What an import would change: sections and documents added, changed or removed, and the credential paths set or removed. */
export interface ImportSummary { added: string[]; changed: string[]; removed: string[]; secretsSet: string[]; secretsRemoved: string[] }

/** The change a plan makes to `store`, and a summary of it, paths only. */
export function planChange(store: Store, plan: ImportPlan): { change: StoreChange; summary: ImportSummary } {
  return store.planChange(toJson(plan)) as { change: StoreChange; summary: ImportSummary };
}

/** Imports a plan (STORE-IO-003, STORE-DB-011): validated as a write is; with `dryRun` nothing is written; otherwise a backup is taken first. */
// @spec STORE-IO-003, STORE-DB-011
export async function importPlan(store: Store, plan: ImportPlan, opts: { dryRun?: boolean } = {}): Promise<{ result: WriteResult; summary: ImportSummary }> {
  return json(await store.importPlan(toJson(plan), opts.dryRun ?? false));
}

/**
 * Imports a plan into the store at `opts` (STORE-IO-003, STORE-TASK-006): a damaged store is never written, but moved aside (`moved`
 * names where) for a new, unseeded store that takes the import; a dry run never moves anything.
 */
// @spec STORE-IO-003, STORE-TASK-006
export function importToStore(plan: ImportPlan, opts: StoreOptions = {}, o: { dryRun?: boolean } = {}): Promise<{ result: WriteResult; summary: ImportSummary; moved?: string; damaged?: string }> {
  return importToStoreNative(plan, opts, o.dryRun ?? false);
}

async function importToStoreNative(plan: ImportPlan, opts: StoreOptions, dryRun: boolean): Promise<{ result: WriteResult; summary: ImportSummary; moved?: string; damaged?: string }> {
  const o = nativeOptions(opts);
  const r = json<{ value: { result: WriteResult; summary: ImportSummary; moved?: string; damaged?: string }; out: Output[] }>(
    await callAsync(() => binding.importToStore(toJson(plan), o.text, dryRun)).catch((e: unknown) => {
      if (e instanceof StoreError) writeOut(e.out, o.notice, o.warn);
      throw e;
    }),
  );
  writeOut(r.out, o.notice, o.warn);
  return r.value;
}

function writeOut(out: readonly Output[], notice: NoticeOut, warn: (message: string) => void): void {
  for (const o of out) {
    if (o.stream === "write") notice.write(o.text);
    else if (o.stream === "warn") notice.warn(o.text);
    else warn(o.text);
  }
}
