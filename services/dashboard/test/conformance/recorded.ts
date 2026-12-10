/**
 * The answers the suite holds a server to that the Node server gave (dashboard-server DSRV-PAR-010 to DSRV-PAR-023): one JSON file per
 * test file under `recorded/`, an object whose keys are the record keys in sorted order, one key to a line.
 *
 * - Both servers run: the Node run records each value in memory and holds it to the file's value (a key the file lacks, or a value that
 *   differs, fails the case), the Rust run is held to the Node run's value, and a run that ends with a key in the file that no case
 *   recorded fails; with `bless` the file is rewritten from the Node run instead of being compared.
 * - The binary alone: the Rust run is held to the file's value, a key the file lacks fails the case, and a run that ends with a key in the
 *   file that no case read fails.
 *
 * A body that is the content of a source the suite computes without either server is recorded as a token naming the source, not as its
 * bytes (DSRV-PAR-021), so a rebuilt page, a changed schema or a changed example does not change the files. The table of sources:
 *
 * | Token                                                                  | The body that equals it                                                                    |
 * | ---------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
 * | `<file services/dashboard/dist-ui/**>`                                 | a file of the built UI as it is on disk (the page's assets, the avatar page, the icon)      |
 * | `<file services/dashboard/dist-ui/index.html as <name>>`               | the built page with `__COHOST_NAME__` replaced by the HTML-escaped name the suite gave it   |
 * | `<file config/*.example.*>`                                            | an example file of `config/` (the personality example is the text `GET /personality` gives) |
 * | `<generated config schema>`                                            | what `GET /config/schema` serialises: `@cohost/config`'s groups and section presentations   |
 * | `<generated services manifest>`                                        | what `GET /services/manifest` serialises: `@cohost/control`'s unit descriptors              |
 *
 * The token stands only for a body equal to the source byte for byte; any other body is recorded as itself, so a regression shows in the
 * recorded file. The texts of a library (zod's messages, `TypeError: Invalid URL`) are recorded as the Node server answered them.
 *
 * The module holds no state of its own beyond what a recorder reads, and reads and writes only the file it is given, so its behavior is
 * tested with files in a temporary directory (`conformance-record.test.ts`).
 */
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { GROUPS, sectionJsonSchema, sectionPresentation, sectionSecrets } from "@cohost/config";
import { SERVICE_MANIFEST, unitDescriptors } from "@cohost/control";
import type { Kind } from "./daemon.js";

export type RecordMode = "both" | "rust";

/** Whether the environment is a CI run's (`CI` set to anything but empty, `0` or `false`), where nothing is rewritten. */
// @spec DSRV-PAR-022
export const blessingRefused = (env: NodeJS.ProcessEnv): boolean => !["", "0", "false"].includes((env.CI ?? "").toLowerCase());

/** What the environment selects: the servers that run, and whether the recorded files are rewritten. */
export interface Selection {
  mode: RecordMode;
  kinds: readonly Kind[];
  bless: boolean;
}

/**
 * `COHOST_CONFORMANCE_ONLY=rust` runs the binary alone, with the recorded files as the Node server's answers; unset runs both servers;
 * any other value is an error. `COHOST_BLESS_CONFORMANCE=1` rewrites the files from the Node run, which only both servers can do.
 * `mise run test:conformance --only rust` and `--bless` arrive as the same two settings under mise's names, `usage_only` and `usage_bless`.
 */
// @spec DSRV-PAR-013, DSRV-PAR-014, DSRV-PAR-016, DSRV-PAR-022
export function select(env: NodeJS.ProcessEnv): Selection {
  const only = env.COHOST_CONFORMANCE_ONLY ?? env.usage_only;
  if (only !== undefined && only !== "" && only !== "rust") throw new Error(`COHOST_CONFORMANCE_ONLY is ${JSON.stringify(only)}: the only value is "rust"`);
  const bless = env.COHOST_BLESS_CONFORMANCE === "1" || env.usage_bless === "true";
  if (bless && blessingRefused(env)) throw new Error("the recorded files are not rewritten when CI is set: bless them on a developer's machine and review the diff");
  const alone = only === "rust";
  if (bless && alone) throw new Error("COHOST_BLESS_CONFORMANCE=1 rewrites the recorded files from the Node run: it cannot run with COHOST_CONFORMANCE_ONLY=rust");
  return alone ? { mode: "rust", kinds: ["rust"], bless } : { mode: "both", kinds: ["node", "rust"], bless };
}

export interface RecorderOptions {
  /** The file of this test file's keys. */
  file: string;
  mode: RecordMode;
  /** Rewrite the file from the Node run (only with both servers). */
  bless: boolean;
  /** The sources whose bodies are recorded as tokens (none: every body is recorded as itself). */
  sources?: readonly Source[];
}

/** What `JSON.stringify` keeps of `value`, parsed again: the value as the file holds it (an `undefined` member is dropped, as it is in the file). */
export const normalize = (value: unknown): unknown => {
  const text = JSON.stringify(value);
  if (text === undefined) throw new Error("a value that JSON cannot hold cannot be recorded");
  return JSON.parse(text) as unknown;
};


const once = <T>(f: () => T): (() => T) => { let v: { value: T } | undefined; return () => (v ??= { value: f() }).value; };

/** A body the suite can compute without asking either server: `token` stands for it in a recorded file. */
export interface Source {
  token: string;
  /** The body's text. */
  text(): string;
}

const REPO = fileURLToPath(new URL("../../../../", import.meta.url));

const escapeHtml = (s: string): string => s.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;").replaceAll("'", "&#39;");

/** The files below `dir` (paths relative to `REPO`, sorted). */
function filesBelow(dir: string): string[] {
  const out: string[] = [];
  for (const e of readdirSync(join(REPO, dir), { withFileTypes: true })) {
    const rel = `${dir}/${e.name}`;
    if (e.isDirectory()) out.push(...filesBelow(rel)); else if (e.isFile()) out.push(rel);
  }
  return out.toSorted();
}

/** The text of a file when it is valid UTF-8 (a body is compared as text); `undefined` for any other file. */
function textOf(rel: string): string | undefined {
  const bytes = readFileSync(join(REPO, rel));
  const text = bytes.toString("utf8");
  return Buffer.from(text, "utf8").equals(bytes) ? text : undefined;
}

/**
 * The sources of the table in this file's header. `names`: the co-host names the suite gives its servers, each under a label: the built page
 * is a template, and the page a server answers is the file with `__COHOST_NAME__` replaced by the HTML-escaped name it holds.
 */
export function knownSources(names: Readonly<Record<string, string>>): Source[] {
  const sources: Source[] = [];
  for (const rel of [...filesBelow("services/dashboard/dist-ui"), ...filesBelow("config").filter((f) => f.includes(".example."))]) {
    if (textOf(rel) === undefined) continue;
    sources.push({ token: `<file ${rel}>`, text: once(() => textOf(rel) ?? "") });
  }
  const page = "services/dashboard/dist-ui/index.html";
  for (const [label, name] of Object.entries(names)) sources.push({ token: `<file ${page} as ${label}>`, text: once(() => (textOf(page) ?? "").split("__COHOST_NAME__").join(escapeHtml(name))) });
  // The two generated bodies are what the Node server's routes write: `JSON.stringify` of the same functions' results.
  const sections = [...new Set(SERVICE_MANIFEST.flatMap((s) => s.config)), "dashboard", "renderer", "stack"];
  sources.push({
    token: "<generated config schema>",
    text: once(() => JSON.stringify({
      groups: GROUPS,
      sections: sections.map((path) => ({ path, ...sectionPresentation(path), services: SERVICE_MANIFEST.filter((s) => s.config.includes(path)).map((s) => s.id), schema: sectionJsonSchema(path), secrets: sectionSecrets(path) })),
    })),
  });
  sources.push({ token: "<generated services manifest>", text: once(() => JSON.stringify({ units: unitDescriptors() })) });
  return sources;
}

/** The token of the source whose text is `text`, byte for byte (the first, when two sources hold the same text). */
export function referenceFor(text: string, sources: readonly Source[]): string | undefined {
  return tokens(sources).get(text);
}

const tokenCache = new WeakMap<readonly Source[], Map<string, string>>();
/** The sources' texts, each to the token of the first source that holds it; a text under 16 characters is never replaced. */
function tokens(sources: readonly Source[]): Map<string, string> {
  let m = tokenCache.get(sources);
  if (!m) {
    m = new Map();
    for (const s of sources) {
      const t = s.text();
      if (t.length >= 16 && !m.has(t)) m.set(t, s.token);
    }
    tokenCache.set(sources, m);
  }
  return m;
}

/**
 * `value` with every string that equals a source's text, byte for byte, replaced by that source's token. A string one byte off is kept as
 * it is. Each source's text is computed once.
 */
// @spec DSRV-PAR-021
export function refer(value: unknown, sources: readonly Source[]): unknown {
  const byText = tokens(sources);
  const walk = (v: unknown): unknown => {
    if (typeof v === "string") return byText.get(v) ?? v;
    if (Array.isArray(v)) return v.map(walk);
    if (typeof v === "object" && v !== null) return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x)]));
    return v;
  };
  return walk(value);
}

/** The bytes of a file holding `entries`: keys in code-unit order, one `"key": value` to a line, values compact, a final newline. */
export function render(entries: ReadonlyMap<string, unknown>): string {
  const keys = [...entries.keys()].toSorted((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  if (keys.length === 0) return "{}\n";
  return `{\n${keys.map((k) => `  ${JSON.stringify(k)}: ${JSON.stringify(entries.get(k))}`).join(",\n")}\n}\n`;
}

/** The entries of a file's text; refuses text that is not one object, so a damaged file is not read as an empty one. */
export function parseRecord(text: string, file: string): Map<string, unknown> {
  const parsed: unknown = JSON.parse(text);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) throw new Error(`${file} does not hold one JSON object`);
  return new Map(Object.entries(parsed));
}

// @spec DSRV-PAR-010, DSRV-PAR-011, DSRV-PAR-012, DSRV-PAR-013, DSRV-PAR-014, DSRV-PAR-018, DSRV-PAR-019, DSRV-PAR-020
export class Recorder {
  private held: Map<string, unknown> | undefined;
  private readonly seen = new Map<string, unknown>();
  /** The keys the binary alone has consulted. */
  private readonly read = new Set<string>();

  constructor(private readonly o: RecorderOptions) {
    if (o.bless && o.mode === "rust") throw new Error("the recorded files are rewritten from the Node run: blessing needs both servers");
  }

  /** The file's entries: none when the file does not exist (every key is then missing). */
  private file(): Map<string, unknown> {
    this.held ??= existsSync(this.o.file) ? parseRecord(readFileSync(this.o.file, "utf8"), this.o.file) : new Map();
    return this.held;
  }

  /**
   * What the Node server gave under `key`: the Node run's own value while it runs, the file's value when the binary runs alone.
   * Throws when there is none, so a comparison is never silently skipped.
   */
  node(key: string): unknown {
    if (this.o.mode === "both") {
      if (!this.seen.has(key)) throw new Error(`the Node server recorded nothing under ${JSON.stringify(key)}`);
      return this.seen.get(key);
    }
    const file = this.file();
    this.read.add(key);
    if (!file.has(key)) throw new Error(`${this.o.file} holds nothing under ${JSON.stringify(key)}`);
    return file.get(key);
  }

  /** Whether `node(key)` has a value. */
  has(key: string): boolean {
    if (this.o.mode === "rust") this.read.add(key);
    return this.o.mode === "both" ? this.seen.has(key) : this.file().has(key);
  }

  /** `value` as the file holds it: JSON's view of it, with the bodies that equal a source as tokens. */
  private shown(value: unknown): unknown {
    return refer(normalize(value), this.o.sources ?? []);
  }

  /** The Node run's `value` under `key` (held to the file unless blessing); the Rust run's `value`, held to what the Node server gave. */
  same(kind: Kind, key: string, value: unknown): void {
    if (kind === "node") {
      this.record(key, value);
      return;
    }
    assert.deepEqual(this.shown(value), this.node(key), `the Rust server differs from the Node server on ${key}`);
  }

  /** Records the Node run's value; unless blessing, it must equal the file's. */
  record(key: string, value: unknown): void {
    const v = this.shown(value);
    this.seen.set(key, v);
    if (this.o.bless) return;
    const file = this.file();
    if (!file.has(key)) throw new Error(`${this.o.file} holds nothing under ${JSON.stringify(key)}: run the suite with COHOST_BLESS_CONFORMANCE=1 to record it`);
    assert.deepEqual(v, file.get(key), `the Node server's answer for ${key} is not the one in ${this.o.file}: run the suite with COHOST_BLESS_CONFORMANCE=1 to record it`);
  }

  /**
   * The keys of the file that no case recorded (with both servers) or read (the binary alone): the run fails on them, so a dropped case
   * shows in either mode. A file none of whose cases ran names none: that run has failed elsewhere.
   */
  stale(): string[] {
    if (this.o.bless) return [];
    if (this.o.mode === "both") return this.seen.size === 0 ? [] : [...this.file().keys()].filter((k) => !this.seen.has(k));
    return this.read.size === 0 ? [] : [...this.file().keys()].filter((k) => !this.read.has(k));
  }

  /** Writes the file from the Node run's values (blessing), and returns whether it wrote one. */
  bless(): boolean {
    if (!this.o.bless || this.seen.size === 0) return false;
    writeFileSync(this.o.file, render(this.seen));
    return true;
  }
}

/** What a test file's process does as it ends with `code`: a blessing run writes the file only when the process exited 0, that is, when every case passed. */
// @spec DSRV-PAR-013
export const blessWhenPassed = (r: Recorder, code: number): boolean => code === 0 && r.bless();
