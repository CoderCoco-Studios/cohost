/**
 * The facade's loader for the `cohost-store-node` addon, and the only file that loads it (CORE-LAY-005). It loads
 * `<repository root>/build/native/cohost-store-node.<platform>-<arch>-gnu.node` and nothing else, resolved from this file's own
 * location: no search path, environment override or fallback (CORE-BND-005). A missing or unloadable addon, or one whose version differs
 * from the `store.constants.js` this package was built against, throws at import (CORE-BND-006, CORE-BND-007).
 */
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { fromBoundaryJson, toBoundaryJson } from "@cohost/config";
import { COHOST_STORE_VERSION } from "../../../build/native/store.constants.js";
import { StoreError, type StoreErrorKind, type StoreIssue } from "./errors.js";

/** The open store as the addon holds it: every call takes and returns JSON text, scalars or nothing. */
export interface NativeHandle {
  takeOutput(): string;
  close(): void;
  info(): string;
  revision(): number;
  sections(): string;
  settingsTree(): string;
  config(): string;
  issues(): string;
  personality(): string | null;
  expressionsRaw(): string | null;
  secretPaths(): string;
  secret(path: string): string | null;
  secretValues(): string;
  verifyRows(): void;
  stackRead(): string;
  write(change: string, options: string): string;
  setKey(path: string, value: string, options: string): string;
  resetKey(path: string, options: string): string;
  resetKeys(paths: string, options: string): string;
  hasVerifier(): boolean;
  setToken(token: string): number;
  checkBearer(value: string): Promise<string>;
  sessionKey(): string | null;
  earsListenerKey(): string | null;
  stateKey(unit: string): string;
  recoveryKey(): string;
  recoveryKeyUnconfirmed(): boolean;
  confirmRecoveryKey(): void;
  rotateKey(isTTY: boolean): string;
  restoreKey(recovery: string): void;
  resetCredentials(isTTY: boolean): void;
  replaceFrom(source: string): number;
  backup(keep?: string): Promise<string>;
  dailyBackup(nowUnixSecs: number): string | null;
  projectionOf(unit: string): string;
  writeProjections(root: string, only?: string): void;
  projectStack(root: string): string;
  credentialsMessage(unit: string): string | null;
  pocketToken(): string;
  applyPersonalityOutbox(data: string): string;
  exportStore(passphrase?: string): string;
  planChange(plan: string): string;
  importPlan(plan: string, dryRun: boolean): Promise<string>;
}

interface NativeChecker {
  check(verifier: string | undefined, value: string): Promise<string>;
  computed(): number;
}

/** What `crates/cohost-store-node` exports. */
interface Binding {
  version(): string;
  StoreHandle: new (options: string) => NativeHandle;
  NativeChecker: new () => NativeChecker;
  checkStore(options: string): Promise<string>;
  restoreBackup(source: string, options: string): Promise<string>;
  importToStore(plan: string, options: string, dryRun: boolean): Promise<string>;
  peekStore(data: string): string | null;
  listBackups(data: string): string;
  moveDamagedAside(data: string): string;
  readExport(source: string): string;
  readParts(parts: string): string;
  openSecrets(sealed: string, passphrase: string): string;
  generateToken(): string;
  makeVerifier(token: string): string;
  parseVerifier(verifier: string): string | null;
  earsListenerKey(token: string): string;
  keyId(key: string): string;
  parseKey(text: string): string | null;
  createKeyFile(file: string): string;
  keyFilePath(testEnv: boolean, named: string | undefined, home: string): string;
  sectionOf(path: string): string | null;
  splitSettings(tree: string): string;
  assembleSettings(sections: string): string;
  projectedUnits(): string;
  personalityUnits(): string;
  expressionsUnits(): string;
}

// @spec CORE-BND-005, CORE-BND-006, CORE-BND-007
function load(): Binding {
  const { platform, arch } = process;
  const file = `cohost-store-node.${platform}-${arch}-gnu.node`;
  const path = fileURLToPath(new URL(`../../../build/native/${file}`, import.meta.url));
  const fail = (why: string, cause?: unknown): never => {
    throw new Error(`@cohost/store cannot load its native addon (${why}): looked for ${path}. Build it with \`mise run build:native\`.`, { cause });
  };
  let binding: Binding;
  try {
    binding = createRequire(import.meta.url)(path) as Binding;
  } catch (err) {
    return fail(err instanceof Error ? err.message : String(err), err);
  }
  const built = binding.version();
  if (built !== COHOST_STORE_VERSION) return fail(`the addon is version ${built} but this package was built against ${COHOST_STORE_VERSION}`);
  return binding;
}

export const binding = load();

interface StoreErrorJson { kind: string; message: string; issues?: StoreIssue[]; out?: Output[] }

/** Rethrows an addon failure as the error class the TypeScript code threw (CORE-BND-002). */
// @spec CORE-BND-002
function rethrow(err: unknown): never {
  const raw = err instanceof Error ? err.message : String(err);
  let parsed: Partial<StoreErrorJson> | undefined;
  try {
    parsed = JSON.parse(raw) as Partial<StoreErrorJson>;
  } catch {
    parsed = undefined;
  }
  if (typeof parsed?.kind !== "string" || typeof parsed.message !== "string") {
    throw new StoreError("internal", raw);
  }
  const e = new StoreError(parsed.kind as StoreErrorKind, parsed.message, parsed.issues ?? []);
  e.out = parsed.out ?? [];
  throw e;
}

/** Runs an addon call and rethrows its failure as a `StoreError`. */
export function call<T>(fn: () => T): T {
  try {
    return fn();
  } catch (err) {
    return rethrow(err);
  }
}

/** Runs an asynchronous addon call and rethrows its failure as a `StoreError`. */
export async function callAsync<T>(fn: () => Promise<T>): Promise<T> {
  try {
    return await fn();
  } catch (err) {
    return rethrow(err);
  }
}

// @spec CORE-BND-001
// oxlint-disable-next-line typescript/no-unnecessary-type-parameters -- the caller names the type the addon's JSON has (CORE-BND-001)
export const json = <T>(text: string): T => fromBoundaryJson(text) as T;

/** A value that holds settings as the JSON text the addon takes: a number that is not finite as its marker, as `json` reads it back. */
// @spec CORE-BND-001
export const toJson = toBoundaryJson;

/** What a call wrote to the notice and warning outlets: `{stream, text}`, in order. */
export interface Output { stream: "write" | "warn" | "warning"; text: string }
