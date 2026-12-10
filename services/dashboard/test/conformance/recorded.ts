/**
 * The answers the suite holds a server to that the Node server gave (dashboard-server DSRV-PAR-010 to DSRV-PAR-015): one JSON file per
 * test file under `recorded/`, an object whose keys are the record keys in sorted order, one key to a line.
 *
 * - Both servers run: the Node run records each value in memory and holds it to the file's value (a key the file lacks, or a value that
 *   differs, fails the case), the Rust run is held to the Node run's value, and a run that ends with a key in the file that no case
 *   recorded fails; with `bless` the file is rewritten from the Node run instead of being compared.
 * - The binary alone: the Rust run is held to the file's value, and a key the file lacks fails the case.
 *
 * The module holds no state of its own and reads and writes only the file it is given, so its behavior is tested with files in a
 * temporary directory (`conformance-record.test.ts`).
 */
import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import type { Kind } from "./daemon.js";

export type RecordMode = "both" | "rust";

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
// @spec DSRV-PAR-013, DSRV-PAR-014, DSRV-PAR-016
export function select(env: NodeJS.ProcessEnv): Selection {
  const only = env.COHOST_CONFORMANCE_ONLY ?? env.usage_only;
  if (only !== undefined && only !== "" && only !== "rust") throw new Error(`COHOST_CONFORMANCE_ONLY is ${JSON.stringify(only)}: the only value is "rust"`);
  const bless = env.COHOST_BLESS_CONFORMANCE === "1" || env.usage_bless === "true";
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
}

/** What `JSON.stringify` keeps of `value`, parsed again: the value as the file holds it (an `undefined` member is dropped, as it is in the file). */
export const normalize = (value: unknown): unknown => {
  const text = JSON.stringify(value);
  if (text === undefined) throw new Error("a value that JSON cannot hold cannot be recorded");
  return JSON.parse(text) as unknown;
};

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

// @spec DSRV-PAR-010, DSRV-PAR-011, DSRV-PAR-012, DSRV-PAR-013, DSRV-PAR-014
export class Recorder {
  private held: Map<string, unknown> | undefined;
  private readonly seen = new Map<string, unknown>();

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
    if (!file.has(key)) throw new Error(`${this.o.file} holds nothing under ${JSON.stringify(key)}`);
    return file.get(key);
  }

  /** Whether `node(key)` has a value. */
  has(key: string): boolean {
    return this.o.mode === "both" ? this.seen.has(key) : this.file().has(key);
  }

  /** The Node run's `value` under `key` (held to the file unless blessing); the Rust run's `value`, held to what the Node server gave. */
  same(kind: Kind, key: string, value: unknown): void {
    if (kind === "node") {
      this.record(key, value);
      return;
    }
    assert.deepEqual(normalize(value), this.node(key), `the Rust server differs from the Node server on ${key}`);
  }

  /** Records the Node run's value; unless blessing, it must equal the file's. */
  record(key: string, value: unknown): void {
    const v = normalize(value);
    this.seen.set(key, v);
    if (this.o.bless) return;
    const file = this.file();
    if (!file.has(key)) throw new Error(`${this.o.file} holds nothing under ${JSON.stringify(key)}: run the suite with COHOST_BLESS_CONFORMANCE=1 to record it`);
    assert.deepEqual(v, file.get(key), `the Node server's answer for ${key} is not the one in ${this.o.file}: run the suite with COHOST_BLESS_CONFORMANCE=1 to record it`);
  }

  /** The keys of the file that no case recorded: with both servers and not blessing, the run fails on them. */
  stale(): string[] {
    if (this.o.mode !== "both" || this.o.bless || this.seen.size === 0) return [];
    return [...this.file().keys()].filter((k) => !this.seen.has(k));
  }

  /** Writes the file from the Node run's values (blessing), and returns whether it wrote one. */
  bless(): boolean {
    if (!this.o.bless || this.seen.size === 0) return false;
    writeFileSync(this.o.file, render(this.seen));
    return true;
  }
}
