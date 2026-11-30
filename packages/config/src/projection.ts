/**
 * The projection loader's facade: a unit's settings read from its projection, `settings.json` in the config directory (settings-store
 * STORE-PROJ-002), with the credentials its process received in memory (STORE-DLV-004) set at their secret paths. The loading, the
 * validation and the credential merge are the Rust crate `cohost-config`'s (native-core); this file holds the cache, the guard that
 * makes an undeclared section throw on access, and the logging of the warnings the crate returns (CORE-SCH-007).
 *
 * A projection holds only the sections and documents the unit's manifest entry declares, so the configuration this loader
 * returns throws, naming the section and the unit, when the unit reads a section the projection does not hold. A unit that
 * forgot a declaration fails loudly at the first read instead of running on defaults.
 */
import { ConfigSchema, type Config, type ExpressionMap } from "./schema.js";
import { SECTION_PATHS } from "./presentation.js";
import { ISOLATION_ENV } from "./pipeline.js";
import { configDir } from "./paths.js";
import { diag } from "./diag.js";
import { nativeLoadConfig, nativeLoadExpressions, nativeLoadPersonality, nativeReadProjection } from "./native.js";

/** The projection's file name in the config directory. */
export const PROJECTION_FILE = "settings.json";
/** The projection format this build reads. */
export const PROJECTION_FORMAT = 1;
/** The derived ears listener key: not a secret path, delivered to the `ears` unit alone (config CFG-SEC-020). */
export const EARS_VERIFIER_PATH = "ears.http.verifier";

/** A unit's projection as written by the settings store: `{format: 1, unit, revision, sections, documents}`. */
export interface Projection {
  format: 1;
  unit: string;
  revision: number;
  /** Each held section by its dotted path, as stored (sparse). */
  sections: Record<string, unknown>;
  /** The stored documents the unit declares. */
  documents: { personality?: unknown; expressions?: unknown };
}

export interface LoadOptions {
  /** The directory holding `settings.json` (default `configDir()`). */
  dir?: string;
  /** The calling unit: a projection written for another unit is refused (default: not checked). */
  unit?: string;
  /** The credentials the process received, by concrete secret path (default none). */
  credentials?: Readonly<Record<string, string>>;
  /** The `COHOST_ISOLATION` value to apply (default the process's own). */
  isolation?: string;
  /** Read the file again instead of returning the cached configuration. */
  force?: boolean;
}

/** What a cached configuration was loaded from: a call naming another directory, unit, isolation or credentials reloads. */
interface CacheKey { dir: string; unit: string | undefined; isolation: string; credentials: string }

/**
 * Reads and checks the projection in `dir`: a missing file, one that is not JSON, or one that is not an object with `format` 1,
 * a `unit`, a `revision` and a `sections` object fails with an error naming the file and who writes it.
 */
// @spec CFG-LOAD-007
export function readProjection(dir: string = configDir()): { file: string; projection: Projection } {
  return nativeReadProjection(dir);
}

const BRAIN = "brain.";
const brainShape = ConfigSchema.shape.brain.shape as Record<string, unknown>;

/** Wraps `target` so that reading a known section name it does not hold throws, naming the section and the unit. */
function guard<T extends object>(target: T, known: ReadonlySet<string>, held: ReadonlySet<string>, prefix: string, unit: string): T {
  return new Proxy(target, {
    get(t, p, r) {
      if (typeof p === "string" && known.has(p) && !held.has(p)) {
        throw new Error(`${unit} read the settings section ${prefix}${p}, which its projection does not hold: declare it in the unit's config list (UNIT_SETTINGS in @cohost/config) or stop reading it`);
      }
      return Reflect.get(t, p, r) as unknown;
    },
  });
}

let cached: { cfg: Config; key: CacheKey } | undefined;

/** Whether a call with `opts` may return the cached configuration: it names nothing the cache was not loaded from. */
function cacheFits(opts: LoadOptions, key: CacheKey): boolean {
  if (opts.dir !== undefined && opts.dir !== key.dir) return false;
  if (opts.unit !== undefined && opts.unit !== key.unit) return false;
  if (opts.isolation !== undefined && opts.isolation !== key.isolation) return false;
  if (opts.credentials !== undefined && JSON.stringify(opts.credentials) !== key.credentials) return false;
  return true;
}

/** Forget the cached configuration (tests that load several projections in one process). */
export function resetConfigCache(): void { cached = undefined; }

/**
 * The unit's configuration from its projection (see the crate's `load_config`), cached: a later call returns the same object
 * unless it passes `force`, or names a directory, unit, isolation value or credentials other than the cached load's.
 */
// @spec CFG-LOAD-001, CFG-LOAD-003, CFG-LOAD-005, CFG-LOAD-008, CFG-SCH-086, CFG-SEC-002, CFG-SEC-003, CFG-SEC-016, CFG-SEC-017, CFG-SEC-020, CFG-SEC-021, CFG-ISO-007
export function loadConfig(opts: LoadOptions = {}): Config {
  if (cached && !opts.force && cacheFits(opts, cached.key)) return cached.cfg;
  const dir = opts.dir ?? configDir();
  const isolation = opts.isolation ?? process.env[ISOLATION_ENV] ?? "";
  const loaded = nativeLoadConfig({ dir, isolation, ...(opts.unit === undefined ? {} : { unit: opts.unit }), ...(opts.credentials === undefined ? {} : { credentials: opts.credentials }) });
  for (const warning of loaded.warnings) diag().warn(warning);

  const topLevel = loaded.held.filter((s) => !s.startsWith(BRAIN));
  const heldBrain = loaded.held.filter((s) => s.startsWith(BRAIN)).map((s) => s.slice(BRAIN.length));
  const out = loaded.config;
  const knownTop = new Set(SECTION_PATHS.filter((s) => !s.includes(".")));
  const knownBrain = new Set(Object.keys(brainShape));
  out["brain"] = guard(out["brain"] as object, knownBrain, new Set(heldBrain), BRAIN, loaded.unit);
  const cfg = guard(out, knownTop, new Set(topLevel), "", loaded.unit) as unknown as Config;
  cached = { cfg, key: { dir, unit: opts.unit, isolation, credentials: JSON.stringify(opts.credentials ?? {}) } };
  return cfg;
}

/**
 * The ears listener key the loader set from ears' delivery (`ears.http.verifier`, CFG-SEC-020), or undefined when the delivery
 * carried none in its valid form. It is not a key of the schema: only ears' credentials message carries it.
 */
// @spec CFG-SEC-020
export function earsListenerVerifier(cfg: Config): string | undefined {
  const v = (cfg.ears.http as { verifier?: unknown }).verifier;
  return typeof v === "string" ? v : undefined;
}

/**
 * The `personality` document of the projection in `dir`, read on every call; throws naming the unit when the projection holds
 * none.
 */
// @spec CFG-USR-001
export function loadPersonality(dir?: string): string {
  return nativeLoadPersonality(dir);
}

/**
 * The `expressions` document of the projection in `dir`, read and validated on every call; an absent document is an empty map,
 * and one that fails validation throws `Invalid <file>:` with every failing key.
 */
// @spec CFG-USR-002
export function loadExpressions(dir?: string): ExpressionMap {
  return nativeLoadExpressions(dir) as ExpressionMap;
}
