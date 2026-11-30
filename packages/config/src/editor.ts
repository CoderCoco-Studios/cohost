/**
 * The settings editor's facade: reads a section of the stored settings as a list of keys with their source, and applies edited
 * values to the section's stored document. The engine is the Rust crate `cohost-config` (`src/editor.rs`); the settings store
 * validates and writes the result (settings-store STORE-SET-002), and the dashboard routes (module-contract MOD-CFG-*) are thin
 * wrappers over this module and the store.
 */
import { z } from "zod";
import { ConfigSchema } from "./schema.js";
import type { KeyPresentation, SectionPresentation } from "./presentation.js";
import type { ConfigIssue } from "./pipeline.js";
import {
  nativeApplySection, nativeCanSetKey, nativeInputValue, nativePathSegments, nativeReadSection, nativeResetPathOf, nativeSectionJsonSchema, nativeSectionKeyPaths,
  nativeSectionPresentation, nativeSectionSecrets,
} from "./native.js";

type Json = Record<string, unknown>;

/**
 * The zod schema at a dotted path of `ConfigSchema` (e.g. `brain.salience`), or undefined when there is no such path. It stays while
 * the zod schema does: the control plane's and the unit contract's checks ask only whether a section exists.
 */
// @spec MOD-CFG-001, MOD-MAN-008
export function schemaAt(path: string): z.ZodType | undefined {
  let cur: z.ZodType = ConfigSchema;
  for (const seg of path.split(".")) {
    let u: z.ZodType = cur;
    while (u instanceof z.ZodDefault || u instanceof z.ZodPrefault || u instanceof z.ZodOptional) u = u.def.innerType as z.ZodType;
    if (!(u instanceof z.ZodObject)) return undefined;
    const shape = u.shape as Record<string, z.ZodType>;
    const next = Object.hasOwn(shape, seg) ? shape[seg] : undefined;
    if (!next) return undefined;
    cur = next;
  }
  return cur;
}

/**
 * JSON Schema for the section at `section`, generated from its schema; secret keys carry `"x-secret": true`, sensitive
 * keys `"x-sensitive": true`, and each key's `description` is its presentation help.
 */
// @spec MOD-CFG-001, MOD-CFG-002, CFG-PRES-008, CFG-PRES-009, CFG-PRES-010
export function sectionJsonSchema(section: string): Json {
  return nativeSectionJsonSchema(section);
}

/** The keys of a section as dotted paths from the config root (a scalar or an array is one key; an array is not descended into). */
// @spec CFG-PRES-001, CFG-PRES-004
export function sectionKeyPaths(section: string): string[] {
  return nativeSectionKeyPaths(section);
}

/** What `GET /config/schema` serves for one section besides its schema: the section's own presentation and each key's, by relative name. */
export interface SectionPresentationJoined extends SectionPresentation {
  keys: Record<string, KeyPresentation>;
}

/**
 * The presentation table joined for one section: `title`, `group`, `about` and, where the table gives one, `page`, plus
 * `keys`, a map from each key's relative name (the names `readSection` uses) to its `{ help, label?, unit?, widget?, items?,
 * sensitive? }`. A key without an entry is left out, so the page falls back to deriving a label from the path.
 */
// @spec MOD-CFG-019, MOD-CFG-020, MOD-CFG-021, MOD-CFG-022, CFG-PRES-010
export function sectionPresentation(section: string): SectionPresentationJoined {
  return nativeSectionPresentation(section) as unknown as SectionPresentationJoined;
}

/** The secret keys of a section, relative to the section like the keys of `readSection`. */
// @spec MOD-CFG-002
export function sectionSecrets(section: string): string[] {
  return nativeSectionSecrets(section);
}

/** `literal` when the stored section holds the key, `default` when it does not. */
export type KeySource = "literal" | "default";

export interface KeyInfo {
  /** Absent for a secret. */
  source?: KeySource;
  /** True for every key except a secret. */
  editable: boolean;
  /** The effective value: the stored value or the schema default. Absent for a secret. */
  value?: unknown;
  /** The stored value of a `literal` key written as YAML. Absent for a secret. */
  raw?: string;
  /** Present (true) only on a secret key, with `set` saying whether the settings store holds a credential for it. */
  secret?: true;
  set?: boolean;
  /** On a key that an isolation override selects: the override's name and the ids of the running units started with it. */
  isolation?: { name: string; overriddenBy: string[] };
}

export interface SectionRead { keys: Record<string, KeyInfo>; unknown: string[] }

/**
 * The running units whose container was started with each isolation override: override name (`ISOLATION_OVERRIDES`) to unit
 * ids. The caller keeps to the units that declare the section; the control plane's stack status is its source.
 */
export type RunningOverrides = Readonly<Record<string, readonly string[]>>;

/**
 * Reads one section of the stored settings `tree` (the settings store's sections nested as the schema nests them, sparse): each
 * key's source and effective value, the stored keys the schema does not know, and for each secret only whether `secretsSet`
 * (the secret paths the store holds a credential for) names it. `running` says which units run with each isolation override.
 */
// @spec MOD-CFG-004, MOD-CFG-005, MOD-CFG-006, MOD-CFG-018
export function readSection(tree: Readonly<Json>, section: string, secretsSet: readonly string[] = [], running: RunningOverrides = {}): SectionRead {
  return nativeReadSection(tree, section, secretsSet, running) as unknown as SectionRead;
}

/** A section edit: the section's new stored document (`null` when nothing is left in it) and the warnings, or the issues. */
export type ApplyResult = { ok: true; doc: unknown; warnings: string[] } | { ok: false; issues: ConfigIssue[] };

/**
 * Applies `values` (key of the section, relative as `readSection` names it, to its new value) and `remove` (dotted paths from
 * the config root under the section, a key the schema does not define included) to the section's stored document in `tree`.
 * Returns the section's new stored document and warnings, or the issues that stopped it. The whole configuration is validated
 * by the settings store's write (settings-store STORE-SET-002).
 */
// @spec MOD-CFG-009, MOD-CFG-010, MOD-CFG-011, MOD-CFG-015
export function applySection(
  tree: Readonly<Json>, section: string, values: Record<string, unknown>, remove: readonly string[] = [], secretsSet: readonly string[] = [], running: RunningOverrides = {},
): ApplyResult {
  return nativeApplySection(tree, section, values, remove, secretsSet, running) as unknown as ApplyResult;
}

/** A dotted path with `[i]` list indexes as segments of their own: `a.b[0].c` is `["a", "b", 0, "c"]`. */
export function pathSegments(path: string): (string | number)[] {
  return nativePathSegments(path);
}

/** The key a problem at `path` is reset through: the path before its first list index (a list is reset whole). */
export const resetPathOf = (path: string): string => nativeResetPathOf(path);

/** True when a value its schema accepts can be set at `path` on its own: a key the schema defines, or a single-value list entry. */
export const canSetKey = (path: string): boolean => nativeCanSetKey(path);

/**
 * What an operator typed for the key at `path`, as the value to set: the text read as YAML when that satisfies the key's schema
 * (`3000` a number, `[a, b]` a list), else the text itself (`qwen2.5:7b`, `null` for a string key).
 */
export function inputValue(path: string, input: string): unknown {
  return nativeInputValue(path, input);
}
