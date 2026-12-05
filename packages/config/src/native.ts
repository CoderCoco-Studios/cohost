/**
 * The facade's loader for the `cohost-config-node` addon, and the only file that loads it (CORE-LAY-005). It loads
 * `<repository root>/build/native/cohost-config-node.<platform>-<arch>-gnu.node` and nothing else, resolved from this file's
 * own location: no search path, environment override or fallback (CORE-BND-005). A missing or unloadable addon, or one whose
 * version differs from the `constants.js` this package was built against, throws at import (CORE-BND-006, CORE-BND-007).
 */
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { COHOST_CONFIG_VERSION } from "../../../build/native/constants.js";
import { ConfigError } from "./errors.js";

/** What `crates/cohost-config-node` exports. */
interface Binding {
  version: () => string;
  findWorkspaceRoot: (start?: string) => string | null;
  configDir: (args: string[]) => string;
  dataDir: () => string;
  writeFileAtomic: (file: string, text: string, mode?: number) => void;
  parseSection: (section: string, json: string) => string;
  parseExpressionMap: (json: string) => string;
  loadConfig: (opts: string) => string;
  readProjection: (dir: string) => string;
  loadPersonality: (dir: string) => string;
  loadExpressions: (dir: string) => string;
  parseConfigText: (text: string, secrets: string, overrides: string) => string;
  decodeIsolation: (value?: string) => string;
  encodeIsolation: (overrides: string) => string;
  isolationOverriddenKeys: (value?: string) => string;
  placeholderIssues: (raw: string) => string;
  coerceEmptyNumbers: (raw: string) => string;
  unitSettings: () => string;
  parseYaml: (text: string) => string;
  secretPathMatches: (path: string, pattern: string) => boolean;
  secretPathOf: (path: string) => string | null;
  isSecretPrefix: (path: string) => boolean;
  unitsReadingSection: (section: string) => string[];
  egressDestinations: (config: string, urls: string) => string;
  offLanHost: (host: string, lan: string) => boolean;
  isLanEntry: (entry: string) => boolean;
  ollamaModels: (config: string) => string;
  sha256Hex: (text: string) => string;
  outboxPath: (data?: string) => string;
  writePersonalityOutbox: (readTextJson: string, textJson: string, data?: string) => string;
  readPersonalityOutbox: (data?: string, file?: string) => string;
  presentation: () => string;
  sectionJsonSchema: (section: string) => string;
  sectionKeyPaths: (section: string) => string;
  sectionPresentation: (section: string) => string;
  sectionSecrets: (section: string) => string;
  readSection: (tree: string, section: string, secretsSet: string, running: string) => string;
  applySection: (tree: string, section: string, values: string, remove: string, secretsSet: string, running: string) => string;
  pathSegments: (path: string) => string;
  resetPathOf: (path: string) => string;
  canSetKey: (path: string) => boolean;
  inputValue: (path: string, input: string) => string;
  dumpYaml: (value: string) => string;
  sectionExists: (path: string) => boolean;
  unknownKeysOfConfig: (raw: string) => string;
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
interface CoreErrorJson { kind: string; message: string; code?: string; problems?: ConfigError["problems"] }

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
    if (parsed.kind === "config") throw new ConfigError(parsed.message, parsed.problems ?? []);
    throw Object.assign(new Error(parsed.message, { cause: err }), { kind: parsed.kind }, parsed.code === undefined ? {} : { code: parsed.code });
  }
}

export const nativeFindWorkspaceRoot = (start?: string): string | undefined => call(() => binding.findWorkspaceRoot(start)) ?? undefined;
export const nativeConfigDir = (args: readonly string[]): string => call(() => binding.configDir([...args]));
export const nativeDataDir = (): string => call(() => binding.dataDir());
export const nativeWriteFileAtomic = (file: string, text: string, mode?: number): void => call(() => binding.writeFileAtomic(file, text, mode));

/**
 * The numbers JSON text cannot write, by the marker text each crosses the boundary as (CORE-BND-001). The crate holds the same
 * three markers and its schema reads each as the number, so a value that is not finite fails validation where `JSON.stringify`
 * alone would write `null`, which the pipeline drops as an absent key (CFG-LOAD-002).
 */
const NON_FINITE: ReadonlyMap<string, number> = new Map([Infinity, -Infinity, NaN].map((n) => [`\u0000number:${n}`, n]));

/** A value as the JSON text an addon takes: a number that is not finite as its marker. */
// @spec CORE-BND-001
export const toJson = (value: unknown): string => JSON.stringify(value, (_key, v: unknown) => (typeof v === "number" && !Number.isFinite(v) ? `\u0000number:${v}` : v));

/**
 * The marker the crate holds an unpaired UTF-16 surrogate as, which no Rust string can hold: a NUL character, `surrogate:` and
 * the code unit's four hexadecimal digits (CORE-BND-001). The crate writes it for the escape `JSON.stringify` writes such a code
 * unit as, so nothing is marked on the way in.
 */
const SURROGATE_MARK = /\u0000surrogate:(d[89a-f][0-9a-f]{2})/g;
const unmarked = (text: string): string => (text.includes("\u0000surrogate:") ? text.replace(SURROGATE_MARK, (_m, hex: string) => String.fromCharCode(parseInt(hex, 16))) : text);

/** The value of JSON text an addon returned: a number's marker as the number, a surrogate's marker as the code unit, in values and in keys. */
// @spec CORE-BND-001
export const json = (text: string): unknown => JSON.parse(text, (_key, v: unknown) => {
  if (typeof v === "string") return NON_FINITE.get(v) ?? unmarked(v);
  if (v === null || typeof v !== "object" || Array.isArray(v) || !Object.keys(v).some((k) => k.includes("\u0000surrogate:"))) return v;
  return Object.fromEntries(Object.entries(v).map(([k, child]) => [unmarked(k), child]));
});

/** One problem of a parse: zod's issue code, the path of the key and the message. */
export interface NativeIssue { code: string; path: (string | number)[]; message: string }
export interface NativeParse { ok: boolean; value?: unknown; issues: NativeIssue[] }

/**
 * Parses `input` as the settings section `section` (a dotted path, or `""` for the whole settings) with the Rust schema
 * (CORE-SCH-005). `undefined` input is an absent section.
 */
export function nativeParseSection(section: string, input: unknown): NativeParse {
  return json(call(() => binding.parseSection(section, input === undefined ? "undefined" : toJson(input)))) as NativeParse;
}

/** Parses `input` as the emotion map with the Rust schema. */
export function nativeParseExpressionMap(input: unknown): NativeParse {
  return json(call(() => binding.parseExpressionMap(input === undefined ? "undefined" : toJson(input)))) as NativeParse;
}

/** What `loadConfig` returns: the validated sections with the delivered credentials set, and what the facade needs to guard and log it. */
export interface NativeLoaded { config: Record<string, unknown>; unit: string; file: string; held: string[]; warnings: string[] }
export interface NativeLoadOptions { dir: string; unit?: string; credentials?: Readonly<Record<string, string>>; isolation: string }
export const nativeLoadConfig = (o: NativeLoadOptions): NativeLoaded => json(call(() => binding.loadConfig(JSON.stringify(o)))) as NativeLoaded;

export interface NativeProjection { file: string; projection: { format: 1; unit: string; revision: number; sections: Record<string, unknown>; documents: { personality?: unknown; expressions?: unknown } } }
export const nativeReadProjection = (dir: string): NativeProjection => json(call(() => binding.readProjection(dir))) as NativeProjection;
export const nativeLoadPersonality = (dir: string): string => call(() => binding.loadPersonality(dir));
export const nativeLoadExpressions = (dir: string): Record<string, unknown> => json(call(() => binding.loadExpressions(dir))) as Record<string, unknown>;

export const nativeParseConfigText = (text: string, secrets: object, overrides: object): unknown => json(call(() => binding.parseConfigText(text, JSON.stringify(secrets), JSON.stringify(overrides)))) as unknown;
export const nativeDecodeIsolation = (value?: string): Record<string, string> => json(call(() => binding.decodeIsolation(value))) as Record<string, string>;
export const nativeEncodeIsolation = (overrides: object): string => call(() => binding.encodeIsolation(JSON.stringify(overrides)));
export const nativeIsolationOverriddenKeys = (value?: string): { name: string; key: string }[] => json(call(() => binding.isolationOverriddenKeys(value))) as { name: string; key: string }[];
export const nativePlaceholderIssues = (raw: unknown): { path: string; message: string }[] => json(call(() => binding.placeholderIssues(toJson(raw ?? null)))) as { path: string; message: string }[];
export const nativeCoerceEmptyNumbers = (raw: unknown): unknown => (raw === undefined ? undefined : json(call(() => binding.coerceEmptyNumbers(toJson(raw)))));
export const nativeUnitSettings = (): unknown => json(call(() => binding.unitSettings())) as unknown;
export const nativeParseYaml = (text: string): unknown => json(call(() => binding.parseYaml(text))) as unknown;
export const nativeSecretPathMatches = (path: string, pattern: string): boolean => call(() => binding.secretPathMatches(path, pattern));
export const nativeSecretPathOf = (path: string): string | undefined => call(() => binding.secretPathOf(path)) ?? undefined;
export const nativeIsSecretPrefix = (path: string): boolean => call(() => binding.isSecretPrefix(path));
export const nativeUnitsReadingSection = (section: string): string[] => call(() => binding.unitsReadingSection(section));

export const nativeEgressDestinations = (config: unknown, urls: { tts: string; stt: string; ollama: string }): unknown[] => json(call(() => binding.egressDestinations(JSON.stringify(config), JSON.stringify(urls)))) as unknown[];
export const nativeOffLanHost = (host: string, lan: readonly string[]): boolean => call(() => binding.offLanHost(host, JSON.stringify(lan)));
export const nativeIsLanEntry = (entry: string): boolean => call(() => binding.isLanEntry(entry));
export const nativeOllamaModels = (config: unknown): { required: string[]; optional: string[] } => json(call(() => binding.ollamaModels(JSON.stringify(config)))) as { required: string[]; optional: string[] };
export const nativeSha256Hex = (text: string): string => call(() => binding.sha256Hex(text));
export const nativeOutboxPath = (data?: string): string => call(() => binding.outboxPath(data));
/** Writes the outbox; each text crosses as its JSON text, so an unpaired UTF-16 surrogate reaches the crate, which refuses it (STORE-OUT-003). */
// @spec STORE-OUT-003
export const nativeWritePersonalityOutbox = (readText: string, text: string, data?: string): string => call(() => binding.writePersonalityOutbox(JSON.stringify(readText), JSON.stringify(text), data));
export const nativeReadPersonalityOutbox = (data?: string, file?: string): { base: string; text: string } | undefined => {
  const text = call(() => binding.readPersonalityOutbox(data, file));
  return text === "undefined" ? undefined : (JSON.parse(text) as { base: string; text: string });
};
export const nativePresentation = (): { groups: string[]; sectionPaths: string[]; sections: Record<string, unknown>; keys: Record<string, unknown> } =>
  json(call(() => binding.presentation())) as { groups: string[]; sectionPaths: string[]; sections: Record<string, unknown>; keys: Record<string, unknown> };

type Json = Record<string, unknown>;
export const nativeSectionJsonSchema = (section: string): Json => json(call(() => binding.sectionJsonSchema(section))) as Json;
export const nativeSectionKeyPaths = (section: string): string[] => json(call(() => binding.sectionKeyPaths(section))) as string[];
export const nativeSectionPresentation = (section: string): Json => json(call(() => binding.sectionPresentation(section))) as Json;
export const nativeSectionSecrets = (section: string): string[] => json(call(() => binding.sectionSecrets(section))) as string[];
export const nativeReadSection = (tree: unknown, section: string, secretsSet: readonly string[], running: object): Json =>
  json(call(() => binding.readSection(toJson(tree), section, JSON.stringify(secretsSet), JSON.stringify(running)))) as Json;
export const nativeApplySection = (tree: unknown, section: string, values: object, remove: readonly string[], secretsSet: readonly string[], running: object): Json =>
  json(call(() => binding.applySection(toJson(tree), section, toJson(values), JSON.stringify(remove), JSON.stringify(secretsSet), JSON.stringify(running)))) as Json;
export const nativePathSegments = (path: string): (string | number)[] => json(call(() => binding.pathSegments(path))) as (string | number)[];
export const nativeResetPathOf = (path: string): string => call(() => binding.resetPathOf(path));
export const nativeCanSetKey = (path: string): boolean => call(() => binding.canSetKey(path));
export const nativeInputValue = (path: string, input: string): unknown => json(call(() => binding.inputValue(path, input)));
export const nativeDumpYaml = (value: unknown): string => call(() => binding.dumpYaml(toJson(value)));
export const nativeSectionExists = (path: string): boolean => call(() => binding.sectionExists(path));
export const nativeUnknownKeysOfConfig = (raw: unknown): string[] => json(call(() => binding.unknownKeysOfConfig(toJson(raw ?? null)))) as string[];
