/**
 * The facade's loader for the `cohost-config-node` addon, and the only file that loads it (CORE-LAY-005). It loads
 * `<repository root>/build/native/cohost-config-node.<platform>-<arch>-gnu.node` and nothing else, resolved from this file's
 * own location: no search path, environment override or fallback (CORE-BND-005). A missing or unloadable addon, or one whose
 * version differs from the `constants.js` this package was built against, throws at import (CORE-BND-006, CORE-BND-007).
 */
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { COHOST_CONFIG_VERSION } from "../../../build/native/constants.js";

/** What `crates/cohost-config-node` exports. */
interface Binding {
  version: () => string;
  findWorkspaceRoot: (start?: string) => string | null;
  configDir: () => string;
  dataDir: () => string;
  writeFileAtomic: (file: string, text: string, mode?: number) => void;
  parseSection: (section: string, json: string) => string;
  parseExpressionMap: (json: string) => string;
}

// @spec CORE-BND-005, CORE-BND-006, CORE-BND-007
function load(): Binding {
  const { platform, arch } = process;
  const file = `cohost-config-node.${platform}-${arch}-gnu.node`;
  const path = fileURLToPath(new URL(`../../../build/native/${file}`, import.meta.url));
  const fail = (why: string, cause?: unknown): never => {
    throw new Error(`@cohost/config cannot load its native addon (${why}): looked for ${path}. Build it with \`mise run build:native\`.`, { cause });
  };
  let binding: Binding;
  try {
    binding = createRequire(import.meta.url)(path) as Binding;
  } catch (err) {
    return fail(err instanceof Error ? err.message : String(err), err);
  }
  const built = binding.version();
  if (built !== COHOST_CONFIG_VERSION) return fail(`the addon is version ${built} but this package was built against ${COHOST_CONFIG_VERSION}`);
  return binding;
}

const binding = load();

/** The failure the addon throws: its message is JSON holding `kind`, `message` and, where there are any, `code` and `problems`. */
interface CoreErrorJson { kind: string; message: string; code?: string; problems?: unknown[] }

/** Runs an addon call and rethrows its failure as the error class the TypeScript code threw (CORE-BND-002). */
// @spec CORE-BND-002
function call<T>(fn: () => T): T {
  try {
    return fn();
  } catch (err) {
    const raw = err instanceof Error ? err.message : String(err);
    let parsed: Partial<CoreErrorJson> | undefined;
    try {
      parsed = JSON.parse(raw) as Partial<CoreErrorJson>;
    } catch {
      parsed = undefined;
    }
    if (typeof parsed?.kind !== "string" || typeof parsed.message !== "string") {
      throw Object.assign(new Error(raw, { cause: err }), { kind: "internal" });
    }
    throw Object.assign(new Error(parsed.message, { cause: err }), { kind: parsed.kind }, parsed.code === undefined ? {} : { code: parsed.code });
  }
}

export const nativeFindWorkspaceRoot = (start?: string): string | undefined => call(() => binding.findWorkspaceRoot(start)) ?? undefined;
export const nativeConfigDir = (): string => call(() => binding.configDir());
export const nativeDataDir = (): string => call(() => binding.dataDir());
export const nativeWriteFileAtomic = (file: string, text: string, mode?: number): void => call(() => binding.writeFileAtomic(file, text, mode));

/** One problem of a parse: zod's issue code, the path of the key and the message. */
export interface NativeIssue { code: string; path: (string | number)[]; message: string }
export interface NativeParse { ok: boolean; value?: unknown; issues: NativeIssue[] }

/**
 * Parses `input` as the settings section `section` (a dotted path, or `""` for the whole settings) with the Rust schema
 * (CORE-SCH-005). `undefined` input is an absent section.
 */
export function nativeParseSection(section: string, input: unknown): NativeParse {
  return JSON.parse(call(() => binding.parseSection(section, input === undefined ? "undefined" : JSON.stringify(input)))) as NativeParse;
}

/** Parses `input` as the emotion map with the Rust schema. */
export function nativeParseExpressionMap(input: unknown): NativeParse {
  return JSON.parse(call(() => binding.parseExpressionMap(input === undefined ? "undefined" : JSON.stringify(input)))) as NativeParse;
}
