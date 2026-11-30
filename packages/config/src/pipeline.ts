/**
 * The settings pipeline's facade: the isolation overrides, the placeholder check, null dropping, the unknown-key report and the
 * pipeline on a YAML settings text. Every function here is a call into the Rust crate `cohost-config` (native-core CORE-TS-001);
 * the behavior is specified by CFG-LOAD-*, CFG-ISO-*, CFG-ENV-011 and CFG-SEC-*.
 */
import { ISOLATION_OVERRIDES as GENERATED_OVERRIDES } from "../../../build/native/constants.js";
import type { Config } from "./schema.js";
import {
  nativeCoerceEmptyNumbers, nativeDecodeIsolation, nativeEncodeIsolation, nativeIsolationOverriddenKeys, nativeParseConfigText, nativePlaceholderIssues,
} from "./native.js";

/** The one environment variable that can change a setting: set by the control plane for an isolated start of one unit. */
export const ISOLATION_ENV = "COHOST_ISOLATION";

/**
 * The fourteen override names `COHOST_ISOLATION` may carry, each mapped to the key path it overrides. They are labels in
 * that JSON object, not environment variables: a variable named `AVATAR_DRIVER` is read by nothing.
 */
// @spec CFG-ISO-006
export const ISOLATION_OVERRIDES = GENERATED_OVERRIDES;
export type IsolationName = keyof typeof ISOLATION_OVERRIDES;

/** A set of overrides: override name to the string value to apply. */
export type IsolationOverrides = Readonly<Record<string, string>>;

/**
 * Parses a `COHOST_ISOLATION` value: nothing for an unset or empty one, else a JSON object from override name to string.
 * Anything else, or a name `ISOLATION_OVERRIDES` does not hold, throws an error naming `COHOST_ISOLATION`.
 */
// @spec CFG-ISO-007, CFG-ISO-010
export function decodeIsolation(value: string | undefined): IsolationOverrides {
  return nativeDecodeIsolation(value);
}

/** The value for `COHOST_ISOLATION` that carries `overrides`: a JSON object, and the empty string for none. Throws for an unknown name. */
// @spec CFG-ISO-007
export function encodeIsolation(overrides: IsolationOverrides): string {
  return nativeEncodeIsolation(overrides);
}

/**
 * The overrides a `COHOST_ISOLATION` value carries, as override name and the key it overrides, in the order written (the value
 * is the process's own by default). An empty, absent or malformed value reports none.
 */
// @spec CFG-ISO-007
export function isolationOverriddenKeys(value: string | undefined = process.env[ISOLATION_ENV]): { name: IsolationName; key: string }[] {
  return nativeIsolationOverriddenKeys(value) as { name: IsolationName; key: string }[];
}

/**
 * One issue per `${NAME}` or `${NAME:-default}` placeholder in a string value, at the key's dotted path (an array entry as
 * `path[index]`): no placeholder is ever substituted, so every settings write refuses one (CFG-ENV-011).
 */
// @spec CFG-ENV-011
export function placeholderIssues(raw: unknown): ConfigIssue[] {
  return nativePlaceholderIssues(raw);
}

// @spec CFG-LOAD-002
export function coerceEmptyNumbers(raw: unknown): unknown {
  return nativeCoerceEmptyNumbers(raw);
}

/**
 * Keys present in the yaml that the schema doesn't know (typos, retired settings), including inside array entries as `path[index].key`,
 * judged against a tree the zod schema parsed. It stays TypeScript while the settings store validates through zod: a tree that came
 * through JSON cannot show a key whose value parsed to nothing, so the loader finds its unknown keys in Rust against the schema itself.
 */
export function unknownKeys(raw: unknown, parsed: unknown, path = ""): string[] {
  const isObj = (x: unknown): x is Record<string, unknown> => !!x && typeof x === "object" && !Array.isArray(x);
  if (Array.isArray(raw) && Array.isArray(parsed)) return raw.flatMap((v, i) => unknownKeys(v, parsed[i], `${path}[${i}]`));
  if (!isObj(raw) || !isObj(parsed)) return [];
  const out: string[] = [];
  for (const [k, v] of Object.entries(raw)) {
    const here = path ? `${path}.${k}` : k;
    if (!(k in parsed)) out.push(here);
    else out.push(...unknownKeys(v, parsed[k], here));
  }
  return out;
}

export interface ConfigIssue { path: string; message: string }

/** Credentials by secret path (CFG-SEC-003), each a non-empty string, as a credentials message delivers them. */
export type SecretValues = Readonly<Record<string, string>>;

export type ParsedConfigText =
  | { ok: true; config: Config; raw: unknown; ignoredSecrets: string[]; unmergedSecrets: string[] }
  | { ok: false; kind: "syntax" | "placeholder" | "schema"; issues: ConfigIssue[]; raw: unknown; ignoredSecrets: string[]; unmergedSecrets: [] };

/**
 * The pipeline on a YAML settings text (the seed example the contract tests check, settings-store STORE-IO-005): YAML parse,
 * the placeholder check, null dropping, the discarding of any value the text holds at a secret path, schema validation,
 * the merge of `secrets` and the isolation `overrides`.
 *
 * `raw` is the text's tree with the secret paths removed, and `ignoredSecrets` lists the secret paths the text held a value at.
 * Secrets are merged after validation, so a credential can never supply a section the text lacks (CFG-SEC-002).
 */
// @spec CFG-LOAD-001, CFG-LOAD-007, CFG-ENV-011, CFG-SEC-002, CFG-SEC-004, CFG-SEC-011, CFG-SEC-016, CFG-SEC-017, CFG-ISO-007, MOD-CFG-012
export function parseConfigText(text: string, secrets: SecretValues = {}, overrides: IsolationOverrides = {}): ParsedConfigText {
  return nativeParseConfigText(text, secrets, overrides) as ParsedConfigText;
}
