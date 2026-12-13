/**
 * The settings schema's facade. The schema itself (every key with its type, default, bound and rule) is defined once, in the Rust
 * crate `cohost-config` (`src/schema/sections.rs`), and what TypeScript sees of it is generated from there at build time
 * (`build/native/config.d.ts` for the types, `build/native/constants.js` for the constants); parsing a value calls the crate
 * (native-core CORE-SCH-001, CORE-SCH-005).
 */
import {
  BRAIN_SECTIONS as GENERATED_BRAIN_SECTIONS, BROWSER_EXPRESSION_MAX as GENERATED_BROWSER_EXPRESSION_MAX, CONFIG_SECTIONS as GENERATED_CONFIG_SECTIONS,
  CREDENTIAL_QUERY_NAMES as GENERATED_CREDENTIAL_QUERY_NAMES, DEFAULT_VISION_PROMPT as GENERATED_DEFAULT_VISION_PROMPT, EMOTIONS as GENERATED_EMOTIONS,
  IMAGE_REFERENCE as GENERATED_IMAGE_REFERENCE, LOG_LEVELS as GENERATED_LOG_LEVELS, RENDERER_MODEL_NAME as GENERATED_RENDERER_MODEL_NAME, SECRET_PATHS as GENERATED_SECRET_PATHS,
} from "../../../build/native/constants.js";
import type { Config, Emotion, ExpressionMap, LoggingSettings, ModuleConfig } from "../../../build/native/config.js";
import {
  nativeIsSecretPrefix, nativeParseExpressionMap, nativeParseSection, nativeSecretPathMatches, nativeSecretPathOf, nativeSectionExists, nativeUnknownKeysOfConfig, type NativeIssue,
} from "./native.js";

export type { Config, Emotion, ExpressionMap, LoggingSettings, ModuleConfig };

// @spec CFG-SCH-007
export const EMOTIONS = GENERATED_EMOTIONS;

/**
 * Dotted paths (from the config root) of the credentials (CFG-SEC-003): the sixteen wildcard-free keys and
 * `tools.servers.*.token`, where one `*` segment matches exactly one key of the stored map there (CFG-SEC-016). They are
 * kept encrypted in the settings store and reach a unit in its credentials message (the loader merges them at these paths), the
 * settings editor never shows or writes them, and a section's `secrets` list is derived from this one list.
 */
// @spec CFG-SEC-003, CFG-SEC-016, MOD-CFG-002
export const SECRET_PATHS: readonly string[] = GENERATED_SECRET_PATHS;

/** Whether a dotted path matches a secret path: a `*` segment matches one non-empty key, and the segment counts are equal. */
// @spec CFG-SEC-016
export const secretPathMatches = (path: string, pattern: string): boolean => nativeSecretPathMatches(path, pattern);

/** The secret path (CFG-SEC-003) a dotted path matches, or undefined when it is not a credential. */
// @spec CFG-SEC-016
export const secretPathOf = (path: string): string | undefined => nativeSecretPathOf(path);

/** Whether a dotted path is a proper prefix of some secret path, so a mapping may sit there (`llm`, `tools.servers`, ...). */
export const isSecretPrefix = (path: string): boolean => nativeIsSecretPrefix(path);

/** Default `vision.prompt`: one sentence for a co-host, and the exact `SAME` reply eyes parses as "nothing changed". */
export const DEFAULT_VISION_PROMPT: string = GENERATED_DEFAULT_VISION_PROMPT;

/** The name of a `.vrm` model file (CFG-SCH-098). The model store reuses it. */
export const RENDERER_MODEL_NAME = new RegExp(GENERATED_RENDERER_MODEL_NAME);

/** Query parameter names that suggest a credential; a server URL holding one loads with a warning (CFG-SCH-086). */
export const CREDENTIAL_QUERY_NAMES: readonly string[] = GENERATED_CREDENTIAL_QUERY_NAMES;

/** The log levels `logging.level` accepts, most severe first; `silent` logs nothing. */
export const LOG_LEVELS = GENERATED_LOG_LEVELS;

/** A Docker image reference with an explicit tag or digest (CFG-SCH-116). */
export const IMAGE_REFERENCE = new RegExp(GENERATED_IMAGE_REFERENCE);

export const BROWSER_EXPRESSION_MAX: number = GENERATED_BROWSER_EXPRESSION_MAX;

/** The top-level sections of the settings, in schema order. */
export const CONFIG_SECTIONS: readonly string[] = GENERATED_CONFIG_SECTIONS;

/** The parts of the `brain` section, in schema order. */
export const BRAIN_SECTIONS: readonly string[] = GENERATED_BRAIN_SECTIONS;

/** One problem of a parse: the path of the key, the message, and the kind of fault. */
export type SettingsIssue = NativeIssue;

/** The failure of a `parse*` call: its message lists every problem as `path: message`, and `issues` holds them as data. */
export class SettingsError extends Error {
  override readonly name = "SettingsError";
  constructor(readonly issues: SettingsIssue[]) {
    super(issues.map((i) => `${i.path.join(".") || "(root)"}: ${i.message}`).join("; "));
  }
}

export type SafeParse<T> = { success: true; data: T; error?: never } | { success: false; data?: never; error: SettingsError };

function run<T>(section: string, input: unknown): SafeParse<T> {
  const r = nativeParseSection(section, input);
  return r.issues.length === 0 ? { success: true, data: r.value as T } : { success: false, error: new SettingsError(r.issues) };
}

/** The settings sections `configSection` parses: each with the type its parse gives. */
export interface SectionTypes {
  cohost: Config["cohost"]; llm: Config["llm"]; vision: Config["vision"]; chat: Config["chat"]; brain: Config["brain"]; viewer_text: Config["viewer_text"];
  voice: Config["voice"]; avatar: Config["avatar"]; renderer: Config["renderer"]; ears: Config["ears"]; mouth: Config["mouth"]; connections: Config["connections"];
  network: Config["network"]; tools: Config["tools"]; logging: Config["logging"]; stack: Config["stack"]; desktop_audio: Config["desktop_audio"]; dashboard: Config["dashboard"];
  "brain.salience": Config["brain"]["salience"]; "brain.affect": Config["brain"]["affect"]; "brain.memory": Config["brain"]["memory"]; "brain.cortex": Config["brain"]["cortex"];
  "brain.input_limits": Config["brain"]["input_limits"]; "brain.salience.module": ModuleConfig;
}

export interface SectionParser<T> {
  parse(input?: unknown): T;
  safeParse(input?: unknown): SafeParse<T>;
}

/** A parser of one section of the settings by its dotted path, calling the Rust schema (CORE-SCH-005). */
export function configSection<P extends keyof SectionTypes>(path: P): SectionParser<SectionTypes[P]> {
  const safeParse = (input?: unknown): SafeParse<SectionTypes[P]> => run<SectionTypes[P]>(path, input);
  return {
    safeParse,
    parse(input?: unknown) {
      const r = safeParse(input);
      if (!r.success) throw r.error;
      return r.data;
    },
  };
}

/** Parses the whole settings: the value with every default applied, or a thrown `SettingsError`. */
export function parseConfig(input: unknown): Config {
  const r = safeParseConfig(input);
  if (!r.success) throw r.error;
  return r.data;
}

export const safeParseConfig = (input: unknown): SafeParse<Config> => run<Config>("", input);

/** A parse of the section at a dotted path (a path `configSection` does not type), with the problems as data. */
export const safeParseSectionAt = (path: string, input?: unknown): SafeParse<unknown> => run<unknown>(path, input);

/** A hook's settings (`brain.salience.module`) with every default applied. */
export const parseModule = (input?: unknown): ModuleConfig => configSection("brain.salience.module").parse(input);

/** Parses the emotion map (`expressions.yaml`). */
export function safeParseExpressionMap(input: unknown): SafeParse<ExpressionMap> {
  const r = nativeParseExpressionMap(input);
  return r.issues.length === 0 ? { success: true, data: r.value as ExpressionMap } : { success: false, error: new SettingsError(r.issues) };
}

export function parseExpressionMap(input: unknown): ExpressionMap {
  const r = safeParseExpressionMap(input);
  if (!r.success) throw r.error;
  return r.data;
}

/** Whether the settings schema has a section at the dotted path. */
export const sectionExists = (path: string): boolean => nativeSectionExists(path);

/** The keys of a settings tree that the schema does not define, as dotted paths (array entries as `path[index].key`). */
export const unknownConfigKeys = (raw: unknown): string[] => nativeUnknownKeysOfConfig(raw);

export function earsSources(ears: Pick<Config["ears"], "sources">): string[] {
  return [...new Set(ears.sources ?? ["discord"])];
}
