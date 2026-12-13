// What crosses the config addon's boundary besides values (native-core CORE-BND-002, CORE-SCH-006 to CORE-SCH-008): a failure as the
// error class the callers catch, the loader's warnings as data, and where a rule across sections runs.
import { test, afterEach } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ConfigError, configSection, loadConfig, resetConfigCache, safeParseConfig, safeParseSectionAt, setConfigLogger, writeFileAtomic } from "../src/index.js";
import { nativeLoadConfig, nativeParseSection, nativeSha256Hex } from "../src/native.js";
import { MINIMAL_YAML, captureWarnings, projectionDir } from "./helpers/config-sandbox.js";
import { readRepo } from "./helpers/mise.js";

afterEach(() => { setConfigLogger(undefined); resetConfigCache(); });

/** A projection directory holding `sections` as stored, for the unit `test`. */
function projectionOf(sections: Record<string, unknown>): string {
  const dir = mkdtempSync(join(tmpdir(), "cohost-proj-"));
  writeFileSync(join(dir, "settings.json"), JSON.stringify({ format: 1, unit: "test", revision: 1, sections, documents: {} }));
  return dir;
}

// @spec CORE-BND-002
test("a failure of the addon is rethrown as the class the callers catch: ConfigError with its problems, a system error with its code, and anything else as kind internal", () => {
  // A fault of the settings: the loader's class, with the same message and the problem list as data.
  const dir = projectionDir(MINIMAL_YAML.replace("name: Coco", "name: ''"));
  let thrown: unknown;
  try { loadConfig({ dir, force: true }); } catch (e) { thrown = e; }
  assert.ok(thrown instanceof ConfigError, String(thrown));
  assert.equal(thrown.name, "ConfigError");
  assert.match(thrown.message, /^Invalid .*settings\.json:\n {2}cohost\.name: /);
  assert.deepEqual(thrown.problems.map((p) => [p.path, p.kind, p.file]), [["cohost.name", "schema", join(dir, "settings.json")]]);
  assert.doesNotMatch(thrown.message, /^\{/, "the message is the readable text, not the JSON that crossed");

  // A failed system call: a plain error with the kind and the system's code.
  let io: unknown;
  try { writeFileAtomic(join(tmpdir(), "cohost-no-such-directory", "deeper", "file.txt"), "text"); } catch (e) { io = e; }
  assert.ok(io instanceof Error && !(io instanceof ConfigError));
  assert.equal((io as Error & { code?: string }).code, "ENOENT");
  assert.equal(typeof (io as Error & { kind?: string }).kind, "string");
  assert.notEqual((io as Error & { kind?: string }).kind, "internal");
  assert.doesNotMatch(io.message, /^\{/);

  // A failure whose message is not the error JSON (napi refusing an argument): kind internal, carrying the raw message.
  let raw: unknown;
  try { nativeSha256Hex(7 as unknown as string); } catch (e) { raw = e; }
  assert.ok(raw instanceof Error && !(raw instanceof ConfigError));
  assert.equal((raw as Error & { kind?: string }).kind, "internal");
  assert.ok(raw.message.length > 0);
  assert.equal(raw.message, ((raw as Error & { cause?: Error }).cause as Error).message, "the raw message is kept");
});

// @spec CORE-SCH-007
test("the unknown keys of a projection come back from the addon as data with the result, and the facade logs the one warning through the config logger", () => {
  const dir = projectionDir(MINIMAL_YAML.replace("brain: {}", "brain: { tick_ms: 900 }").replace("voice: {}", "voice: { loudness: 3 }"));
  // The addon returns them; it writes nothing itself.
  const loaded = nativeLoadConfig({ dir, isolation: "" });
  assert.equal(loaded.warnings.length, 1);
  assert.match(loaded.warnings[0]!, /ignoring unknown keys: .*brain\.tick_ms/);
  assert.match(loaded.warnings[0]!, /voice\.loudness/);
  assert.equal(loaded.config["cohost"] !== undefined, true, "the result loaded");
  // The facade logs exactly that list, once, through the logger the caller set.
  const warnings = captureWarnings(() => { loadConfig({ dir, force: true }); });
  assert.deepEqual(warnings, loaded.warnings);
  // A projection with no unknown key gives no warning.
  assert.deepEqual(captureWarnings(() => { loadConfig({ dir: projectionDir(MINIMAL_YAML), force: true }); }), []);
});

// @spec CORE-SCH-008
test("the rule across two brain sections is run by the loader on the sections it holds, and not by the validation of one section", () => {
  // One section at a time: nothing to compare with, so each value is valid on its own.
  assert.equal(nativeParseSection("brain.working_memory_own_lines", 9).ok, true);
  assert.equal(nativeParseSection("brain.working_memory_events", 4).ok, true);
  assert.equal(safeParseSectionAt("brain.working_memory_own_lines", 9).success, true);
  // The loader holds both: the rule runs, and the failure names the key.
  const base = { cohost: { name: "Coco", streamer: "Chris" } };
  let thrown: unknown;
  try { loadConfig({ dir: projectionOf({ ...base, "brain.working_memory_events": 4, "brain.working_memory_own_lines": 9 }), force: true }); } catch (e) { thrown = e; }
  assert.ok(thrown instanceof ConfigError, String(thrown));
  assert.deepEqual(thrown.problems.map((p) => p.path), ["brain.working_memory_own_lines"]);
  assert.match(thrown.problems[0]!.message, /less than brain\.working_memory_events/);
  // The loader holds one of the two: the rule cannot run, and the load succeeds.
  const cfg = loadConfig({ dir: projectionOf({ ...base, "brain.working_memory_own_lines": 9 }), force: true });
  assert.equal(cfg.brain.working_memory_own_lines, 9);
  // Values that satisfy the rule load where both are held.
  assert.equal(loadConfig({ dir: projectionOf({ ...base, "brain.working_memory_events": 12, "brain.working_memory_own_lines": 9 }), force: true }).brain.working_memory_events, 12);
});

// @spec CORE-SCH-006
test("the loader and the editor validate through the crate's one function, and no TypeScript file holds a rule or a bound of its own", () => {
  // The facade's parse functions are that function: the same issue for the same value, whichever entry point is used.
  const viaSection = configSection("voice").safeParse({ speed: -1 });
  const viaNative = nativeParseSection("voice", { speed: -1 });
  const viaWhole = safeParseConfig({ voice: { speed: -1 } });
  assert.equal(viaSection.success, false);
  assert.equal(viaNative.ok, false);
  assert.equal(viaWhole.success, false);
  const message = viaNative.issues.find((i) => i.path.join(".") === "speed")?.message;
  assert.ok(message);
  assert.ok(JSON.stringify(viaSection).includes(message), "configSection reports the crate's issue");
  assert.ok(JSON.stringify(viaWhole).includes(message), "safeParseConfig reports the crate's issue");
  // The editor's apply calls the crate (`applySection`), which validates there; the loader calls `loadConfig`.
  assert.match(readRepo("packages/config/src/editor.ts"), /nativeApplySection\(/);
  assert.match(readRepo("packages/config/src/projection.ts"), /nativeLoadConfig\(/);
  // No TypeScript source of the two packages states a bound, a default or a cross-key rule: none names a schema builder or a rule's text.
  for (const dir of ["packages/config/src", "packages/store/src"]) for (const f of ["schema.ts", "editor.ts", "pipeline.ts", "projection.ts", "store.ts", "codec.ts"]) {
    let text: string;
    try { text = readRepo(`${dir}/${f}`); } catch { continue; }
    assert.doesNotMatch(text, /\.refine\(|\.superRefine\(|z\.object\(|must be less than|must be at least|must be at most/, `${dir}/${f} validates on its own`);
  }
  // The store validates a write inside Rust, with the config crate's function, and its facade passes the change through unchecked.
  assert.match(readRepo("crates/cohost-store/src/store.rs"), /use cohost_config::schema::\{[^}]*\bparse_section\b[^}]*\};/);
  assert.doesNotMatch(readRepo("packages/store/src/store.ts"), /safeParseConfig|parseConfig\(|configSection\(/);
});
