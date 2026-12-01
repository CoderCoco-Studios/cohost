/**
 * Export and import (STORE-IO-*): the format, the sealing of credentials, the plans and the import are the Rust crate's; this file passes
 * plans as JSON and gives the callers the shapes they had.
 */
import { EXPORT_SCRYPT as GENERATED_EXPORT_SCRYPT, MIN_PASSPHRASE_LENGTH as GENERATED_MIN_PASSPHRASE } from "../../../build/native/store.constants.js";
import { dataDir } from "@cohost/config";
import type { StoreIssue } from "./errors.js";
import { keyFilePath } from "./paths.js";
import { binding, call, callAsync, json, type Output } from "./native.js";
import type { Store, StoreChange, StoreOptions, WriteResult } from "./store.js";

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

/** Reads an export (STORE-IO-003): the whole store, so a part it does not hold is removed by the import. */
// @spec STORE-IO-003
export function readExport(text: string): { plan: ImportPlan; issues: StoreIssue[] } { return json(call(() => binding.readExport(text))); }

/** The texts of an import given as parts (STORE-IO-004): any of the settings, the personality, the expressions and the secrets. */
export interface ImportParts { settings?: string; personality?: string; expressions?: string; secrets?: string }

/** Reads parts (STORE-IO-004). Only the parts given are replaced. */
// @spec STORE-IO-004
export function readParts(parts: ImportParts): { plan: ImportPlan; issues: StoreIssue[] } { return json(call(() => binding.readParts(JSON.stringify(parts)))); }

/** Opens an export's sealed credentials with the passphrase; a value that does not open is an issue naming its path. */
export function openSecrets(sealed: ExportSecrets, passphrase: string): { values: Record<string, string>; issues: StoreIssue[] } {
  return json(call(() => binding.openSecrets(JSON.stringify(sealed), passphrase)));
}

/** What an import would change: sections and documents added, changed or removed, and the credential paths set or removed. */
export interface ImportSummary { added: string[]; changed: string[]; removed: string[]; secretsSet: string[]; secretsRemoved: string[] }

/** The change a plan makes to `store`, and a summary of it, paths only. */
export function planChange(store: Store, plan: ImportPlan): { change: StoreChange; summary: ImportSummary } {
  return store.planChange(JSON.stringify(plan)) as { change: StoreChange; summary: ImportSummary };
}

/** Imports a plan (STORE-IO-003, STORE-DB-011): validated as a write is; with `dryRun` nothing is written; otherwise a backup is taken first. */
// @spec STORE-IO-003, STORE-DB-011
export async function importPlan(store: Store, plan: ImportPlan, opts: { dryRun?: boolean } = {}): Promise<{ result: WriteResult; summary: ImportSummary }> {
  return json(await store.importPlan(JSON.stringify(plan), opts.dryRun ?? false));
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
  const { dataDir: data, keyFile, profile, seedDir, notice } = opts;
  const options = JSON.stringify({ dataDir: data ?? dataDir(), keyFile: keyFile ?? keyFilePath(), profile, seedDir, isTTY: !!notice?.isTTY });
  const r = json<{ value: { result: WriteResult; summary: ImportSummary; moved?: string; damaged?: string }; out: Output[] }>(
    await callAsync(() => binding.importToStore(JSON.stringify(plan), options, dryRun)),
  );
  for (const o of r.out) {
    if (o.stream === "write") (notice ?? { write: (t: string) => process.stdout.write(t) }).write(o.text);
    else if (o.stream === "warn") (notice ?? { warn: (t: string) => process.stderr.write(t) }).warn(o.text);
    else (opts.warn ?? ((m: string) => { process.stderr.write(`${m}\n`); }))(o.text);
  }
  return r.value;
}
