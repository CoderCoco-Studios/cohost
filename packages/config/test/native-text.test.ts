// A text with an unpaired UTF-16 surrogate (config Schema: key groups, Texts; native-core Reading rules of the config crate,
// Texts): the schema refuses it at its key, the same in zod and in Rust (CFG-SCH-120, CFG-SCH-121); it crosses the napi
// boundary as an escape in JSON text and returns as the code unit (CORE-BND-001); a projection that holds one is refused as
// that (CFG-LOAD-009).
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ConfigSchema, ExpressionMapSchema, coerceEmptyNumbers, loadConfig, loadExpressions, loadPersonality, parseYaml } from "../src/index.js";
import { nativeParseExpressionMap, nativeParseSection, nativePlaceholderIssues } from "../src/native.js";
import { readFileSync } from "node:fs";
import { repoRoot } from "./helpers/mise.js";

const UNPAIRED = "holds an unpaired UTF-16 surrogate, which is not valid text";
const HIGH = "\ud83d";
const LOW = "\udc00";
const example = parseYaml(readFileSync(`${repoRoot}config/config.example.yaml`, "utf8")) as Record<string, Record<string, unknown>>;

type Problem = { path: PropertyKey[]; message: string };
const problems = (issues: readonly Problem[] | undefined): Problem[] => (issues ?? []).map((i) => ({ path: i.path, message: i.message }));
/** The problems of the whole settings in zod and in Rust, which must be the same list. */
function both(input: unknown): Problem[] {
  const z = problems(ConfigSchema.safeParse(input).error?.issues);
  assert.deepEqual(problems(nativeParseSection("", input).issues), z);
  return z;
}
/** The same for the emotion map. */
function bothMap(input: unknown): Problem[] {
  const z = problems(ExpressionMapSchema.safeParse(input).error?.issues);
  assert.deepEqual(problems(nativeParseExpressionMap(input).issues), z);
  return z;
}
const withSection = (name: string, keys: Record<string, unknown>): unknown => ({ ...example, [name]: { ...example[name], ...keys } });

// @spec CFG-SCH-120
test("a text with an unpaired surrogate is one problem of its key, the same in zod and in Rust", () => {
  for (const half of [HIGH, LOW, `a${HIGH}b`, `${LOW}${HIGH}`, `${HIGH}${HIGH}${LOW}`]) {
    // A plain text, a text with a default, one with a pattern and a list entry.
    assert.deepEqual(both(withSection("cohost", { name: half })), [{ path: ["cohost", "name"], message: UNPAIRED }]);
    assert.deepEqual(both(withSection("cohost", { timezone: half })), [{ path: ["cohost", "timezone"], message: UNPAIRED }]);
    assert.deepEqual(both(withSection("renderer", { model: `${half}.vrm` })), [{ path: ["renderer", "model"], message: UNPAIRED }]);
    assert.deepEqual(both(withSection("dashboard", { allowed_hosts: ["ok", half] })), [{ path: ["dashboard", "allowed_hosts", 1], message: UNPAIRED }]);
    assert.deepEqual(bothMap({ vmc: { happy: half } }), [{ path: ["vmc", "happy"], message: UNPAIRED }]);
    assert.deepEqual(bothMap({ vmc: { gestures: { wave: half } } }), [{ path: ["vmc", "gestures", "wave"], message: UNPAIRED }]);
  }
});

// @spec CFG-SCH-120
test("a text with an unpaired surrogate runs no other check of its key and no rule of the object that holds it", () => {
  // `voice.voice` is judged by a rule of the `voice` object; a reflex's `match` by the pattern check; a filler line by its length.
  assert.deepEqual(both(withSection("voice", { engine: "kokoro", voice: `af${HIGH}` })), [{ path: ["voice", "voice"], message: UNPAIRED }]);
  const salience = { ...(example.brain!.salience as object), reflexes: [{ match: `(${HIGH}`, say: [`x${LOW}`] }] };
  assert.deepEqual(both(withSection("brain", { salience })), [
    { path: ["brain", "salience", "reflexes", 0, "match"], message: UNPAIRED },
    { path: ["brain", "salience", "reflexes", 0, "say", 0], message: UNPAIRED },
  ]);
  const reply = { filler_lines: [`${"x".repeat(250)}${HIGH}`] };
  assert.deepEqual(both(withSection("tools", { reply })), [{ path: ["tools", "reply", "filler_lines", 0], message: UNPAIRED }]);
});

// @spec CFG-SCH-120
test("a text whose surrogates are all paired is judged by its key's own rules", () => {
  assert.deepEqual(both(withSection("cohost", { name: "😀", streamer: `a${HIGH}${LOW}` })), []);
  assert.deepEqual(bothMap({ vmc: { happy: "😀", gestures: { "😀": "😀" } } }), []);
  assert.equal(both(withSection("renderer", { model: "😀.vrm" })).length, 1);
});

// @spec CFG-SCH-121
test("a key of a map with an unpaired surrogate is refused, the same in zod and in Rust", () => {
  assert.deepEqual(both(withSection("tools", { servers: { [`a${HIGH}`]: { url: "http://h" } }, allow: { [`t${LOW}`]: {} } })), [
    { path: ["tools", "servers", `a${HIGH}`], message: "Invalid key in record" },
    { path: ["tools", "allow", `t${LOW}`], message: "Invalid key in record" },
  ]);
  assert.deepEqual(bothMap({ [`d${HIGH}`]: {} }), [{ path: [`d${HIGH}`], message: "Invalid key in record" }]);
  assert.deepEqual(bothMap({ vmc: { gestures: { [`g${HIGH}`]: "x" } } }), [{ path: ["vmc", "gestures", `g${HIGH}`], message: "Invalid key in record" }]);
  assert.deepEqual(bothMap({ vmc: { [`h${LOW}`]: "x", happy: "y" } }), [{ path: ["vmc", `h${LOW}`], message: UNPAIRED }]);
});

// @spec CORE-BND-001
test("a tree with an unpaired surrogate goes through the crate and returns as it was given", () => {
  const tree = { cohost: { name: `a${HIGH}`, gone: null, [`k${LOW}`]: [`${LOW}${HIGH}`, "😀", `${HIGH}${LOW}`] } };
  assert.equal(`${HIGH}${LOW}`, "\u{1f400}");
  assert.deepEqual(coerceEmptyNumbers(tree), { cohost: { name: `a${HIGH}`, [`k${LOW}`]: [`${LOW}${HIGH}`, "😀", "\u{1f400}"] } });
  assert.deepEqual(nativeParseSection("cohost", { name: `a${HIGH}`, streamer: "x" }).value, { name: `a${HIGH}`, streamer: "x", timezone: "UTC" });
  assert.deepEqual(nativePlaceholderIssues({ [`k${HIGH}`]: "${HOME}" }), [{ path: `k${HIGH}`, message: nativePlaceholderIssues({ k: "${HOME}" })[0]!.message }]);
});

// @spec CFG-LOAD-009
test("a settings.json with an unpaired surrogate fails naming the file and the cause, and not as a file that is not JSON", () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-text-"));
  const text = JSON.stringify({ format: 1, unit: "chat", revision: 1, sections: { cohost: { name: `a${HIGH}`, streamer: "x" } }, documents: { personality: "p", expressions: {} } });
  assert.match(text, /\\ud83d/);
  writeFileSync(join(dir, "settings.json"), text);
  const expected = /settings\.json holds a text with an unpaired UTF-16 surrogate, which no write of the settings store produces: .*written by the dashboard, cohostctl or the unit runner/;
  assert.throws(() => loadConfig({ dir, force: true }), expected);
  assert.throws(() => loadPersonality(dir), expected);
  assert.throws(() => loadExpressions(dir), expected);
});
