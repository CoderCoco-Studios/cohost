// The Rust settings schema over a corpus of inputs (CORE-SCH-001, CORE-SCH-005). Each input's result (the normalized value and the
// problem list with their paths and messages) is compared with the digest recorded in `fixtures/schema-golden.json`. The digests
// were recorded when the Rust schema had been shown equal to the zod schema it replaced on this same corpus (the example settings,
// each of its keys replaced by each probe value, the cases the example leaves at defaults, a missing or mistyped section and the
// emotion map), so a change of any normalized value or message shows here by the case's label. `UPDATE_GOLDEN=1` re-records them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { SECTION_PATHS, parseYaml } from "../src/index.js";
import { nativeParseExpressionMap, nativeParseSection, type NativeParse } from "../src/native.js";
import { repoRoot } from "./helpers/mise.js";

const example = parseYaml(readFileSync(`${repoRoot}config/config.example.yaml`, "utf8")) as Record<string, unknown>;
const getIn = (root: unknown, segs: string[]): unknown => segs.reduce<unknown>((o, k) => (o && typeof o === "object" ? (o as Record<string, unknown>)[k] : undefined), root);
const GOLDEN = `${repoRoot}packages/config/test/fixtures/schema-golden.json`;

const digest = (r: NativeParse): string =>
  createHash("sha1").update(JSON.stringify({ ok: r.ok, value: r.value, issues: r.issues.map((i) => ({ path: i.path, message: i.message })) })).digest("hex").slice(0, 16);

/** Every labelled input of the corpus with the digest of its Rust result. */
function corpus(): Record<string, string> {
  const out: Record<string, string> = {};
  const add = (label: string, section: string, input: unknown) => { out[label] = digest(nativeParseSection(section, input)); };
  add("whole example", "", example);
  for (const path of SECTION_PATHS) add(`section ${path}`, path, getIn(example, path.split(".")));
  for (const path of paths(example)) for (const [i, probe] of PROBES.entries()) add(`${path.join(".")} = probe ${i}`, "", withValue(example, path, probe));
  for (const [path, values] of TARGETED) for (const [i, value] of values.entries()) add(`${path} case ${i}`, "", overlay(path, value));
  const inputs: unknown[] = [undefined, null, [], "x", 1, {}];
  for (const key of Object.keys(example)) { const c = structuredClone(example); delete c[key]; inputs.push(c); }
  for (const [i, input] of inputs.entries()) add(`top-level case ${i}`, "", input);
  const map = parseYaml(readFileSync(`${repoRoot}config/expressions.example.yaml`, "utf8"));
  const maps: unknown[] = [map, {}, { browser: { gestures: { wave: "x" }, happy: "y".repeat(65) } }, { vmc: 3 }, [], "x", { browser: { gestures: 3 } }];
  for (const [i, m] of maps.entries()) out[`expression map ${i}`] = digest(nativeParseExpressionMap(m));
  return out;
}

/**
 * Values to try in place of a key's own: a wrong type of each kind, an empty string, null, a negative, a fraction, a huge number,
 * the first whole number past the safe range and numbers far past it on both sides, the numbers that are not finite, and a
 * text, a list entry and a key and value with an unpaired surrogate (CFG-SCH-120, CFG-SCH-121).
 */
const PROBES: unknown[] = [null, "", " ", "x", "http://x", "ftp://x", 0, -1, 1.5, 1e9, 70000, true, false, [], {}, ["a"], { a: 1 }, 2 ** 53, 1e21, -1e300, Infinity, -Infinity, NaN, "\ud83d", "a\udc00b", ["\ud83d"], { "\ud83d": "\udc00" }];

/** Every dotted path of the example's leaves and objects, to replace one at a time with each probe. */
function paths(v: unknown, prefix: string[] = [], out: string[][] = []): string[][] {
  if (v && typeof v === "object" && !Array.isArray(v)) {
    for (const [k, c] of Object.entries(v)) { out.push([...prefix, k]); paths(c, [...prefix, k], out); }
  }
  return out;
}

function withValue(root: Record<string, unknown>, path: string[], value: unknown): Record<string, unknown> {
  const copy = structuredClone(root);
  let cur = copy;
  for (const k of path.slice(0, -1)) cur = cur[k] as Record<string, unknown>;
  cur[path.at(-1)!] = value;
  return copy;
}

const HEX = "a".repeat(64);
/** Cases the example does not exercise: the maps, lists and rules that the example leaves at their defaults. */
const TARGETED: [string, unknown[]][] = [
  ["tools.servers", [{ ok: { url: "https://x.example/mcp" } }, { Bad: { url: "http://h" } }, { a: { url: "ftp://x" } }, { a: { url: "http://u:p@h" } }, { a: { url: "http://h", header: "bad header" } }, { a: { url: "http://h", token: 5, external: "yes" } }, { a: { url: "http://h", header: "X-Api-Key", token: "t", external: true } }, { ["x".repeat(33)]: { url: "http://h" } }, [], "x", { a: null }]],
  ["tools.allow", [{ t: { acts: true, chat: true } }, { "a b": {} }, { t: { effect: "x" } }, { t: { enabled: true, acts: true, hash: "h", effect: "acts", confirm: false } }, { t: 1 }, { ["x".repeat(65)]: {} }]],
  ["tools.owner_sources", ["all", ["twitch"], ["X"], 5, [1], "", null, [], ["a", "a"], { a: 1 }, "twitch"]],
  ["tools.reply.filler_lines", [[""], ["x".repeat(201)], ["ok", 3], [], "x"]],
  ["tools.mode", ["", "live", "mock", "x", 0, null]],
  ["brain.salience.reflexes", [[{ match: "[", say: ["a"] }], [{ match: "a", say: [] }], [{ match: "ok", say: ["a"], on: ["x"], emotion: "x", gesture: 3 }], [{ match: "(?<n>a)", say: ["a"] }], [{ match: "(?<=a)b", say: ["a"] }], [{ match: "a(", say: ["a"] }], [{ match: "\\", say: ["a"] }], [{ match: "x", say: ["a"], cooldown_ms: -1 }], [1], "x", [{ match: "", say: [""] }], [{ match: "ok", say: ["a"], on: [] }]]],
  ["brain.salience.module", [{ kind: "llm", llm: { provider: "openai" } }, { kind: "llm", llm: { provider: "openai", model: "m" } }, { kind: "x" }, { llm: { provider: "x" } }, { kind: 0 }, {}, { url: 5, timeout_ms: 0 }, "x", null, { llm: { model: "m" } }, { llm: { provider: "", model: "" } }]],
  ["brain.affect.module", [{ kind: "http", url: "http://x" }, { kind: "" }]],
  ["brain", [{ working_memory_events: 5, working_memory_own_lines: 5 }, { cortex: { clause_min_chars: 50, clause_max_chars: 10 } }, { working_memory_events: "x", working_memory_own_lines: 99 }, { working_memory_events: 5, working_memory_own_lines: 5, cortex: { clause_min_chars: 50, clause_max_chars: 10 } }, { cortex: { clause_max_chars: 1.5, clause_min_chars: 50 } }, { cortex: { max_clauses: 17 } }, {}, null]],
  ["voice", [{ engine: "kokoro", voice: "" }, { engine: "kokoro", voice: "af_bella(2)+af_sky" }, { engine: "kokoro", voice: "bad voice!" }, { engine: "kokoro", voice: "a b" }, { engine: "pocket", voice: "" }, { engine: "pocket", voice: "alba" }, { engine: "pocket", voice: "http://x/v" }, { engine: "pocket", voice: "bad voice!" }, { engine: "openai", voice: "" }, { engine: "openai", voice: "anything at all" }, { engine: "stub", voice: "" }, { engine: "stub", voice: "bad voice!" }, { engine: "nope", voice: "x" }, { engine: "", voice: "af_heart" }, { engine: "pocket", voice: "bad!", timeout_ms: -1 }, { lang_code: "a" }, { lang_code: "" }, { lang_code: "q" }, { volume_multiplier: 11 }, { volume_multiplier: "x" }, { speed: 0.1 }, { normalization: { normalize: "yes" } }, { normalization: { remove_emoji: true, extra: 1 } }, { fallback: { lines: ["", "  ", "ok"] } }, { fallback: { lines: ["x".repeat(201)] } }, { sample_rate: 0 }]],
  ["voice.openai", [{ base_url: "http://x///" }, { base_url: "ftp://x" }, { base_url: "x" }, { base_url: "" }, { base_url: "https://x/v1/" }, { base_url: 5 }, { base_url: "http:" }, { base_url: "http://" }, { base_url: "HTTP://X" }]],
  ["voice.pocket", [{ url: "" }, { url: "ftp://x" }, { url: "http://a:1" }, {}, { url: null }]],
  ["avatar.driver", ["", "vmc", "browser", "null", "x", 0, null, "vtube-studio"]],
  ["renderer.model", ["a.vrm", "a b.vrm", ".vrm", "x".repeat(77) + ".vrm", "x".repeat(78) + ".vrm", "a.txt", "", " a.vrm", "a_b-c.vrm", "é.vrm", 3, null]],
  ["ears", [{ sources: ["http", "dir", "discord"] }, { sources: ["X"] }, { sources: [1] }, { sources: null }, { sources: [] }, { silence_ms: 200, early: { after_ms: 200 } }, { silence_ms: 200, early: { after_ms: 199 } }, { silence_ms: 0, early: { after_ms: 100 } }, { kyutai: { end_of_turn_threshold: 0 } }, { kyutai: { end_of_turn_threshold: 1 } }, { kyutai: { end_of_turn_threshold: 0.5, url: "x" } }, { nemotron: { url: "" } }, { openai: { base_url: "http://x//" } }, { http: { host: "", port: 0 } }, { http: { port: 65536 } }, { stt_engine: "", stt_fallback_engine: "none" }, { early: { max_per_utterance: 6 } }, { echo_suppress_sources: [] }, { vad: { engine: "x" } }, { partials: "on" }, { drop_phrases: [1] }]],
  ["mouth.outputs.file", [{ dir: "" }, { dir: "/abs" }, { dir: "C:x" }, { dir: "c:\\x" }, { dir: "a/../b" }, { dir: "a\\..\\b" }, { dir: "ok/dir" }, { dir: "..a" }, { dir: ".." }, { max_files: 0 }, { enabled: "yes" }]],
  ["mouth.outputs.http", [{ url: "http://x y" }, { url: "ftp://x" }, { url: "http://" }, { url: "https://x/a" }, { url: "" }, { url: "HTTP://x" }, { retries: -1 }]],
  ["connections.discord", [{ guild_id: 123 }, { guild_id: "123", voice_channel_id: "" }, { guild_id: true }, { token: 1 }, { enabled: 0 }]],
  ["network", [{ lan: ["nas.local", "192.168.1.0/24", "10.0.0.1", ".ts.net", "::1", "fe80::/10", "1.2.3.4/33", "a b", "", ".", "/", "1.2.3.4/", "256.1.1.1", "::ffff:1.2.3.4", "1.2.3.4/32", "::/0", "::/129", "a/24", "x.", ".x.", "-a", "a-", "1.2.3", "01.2.3.4", "1.2.3.4.5", "::1/64", "2001:db8::/32", "[::1]", "host_name", "UPPER.Case"] }, { lan: "x" }, { lan: [1] }, {}, null]],
  ["stack", [{ gpu: "" }, { gpu: "on" }, { gpu: "x" }, { docker_bin: "docker.exe" }, { docker_bin: "podman" }, { images: { kokoro: "ghcr.io/a/b:v1" } }, { images: { kokoro: "a:latest" } }, { images: { kokoro: "A/b:v1" } }, { images: { speaches: `a@sha256:${HEX}` } }, { images: { speaches: "a:v1@sha256:" + HEX } }, { images: { kokoro: "a@sha256:abc" } }, { images: { kokoro: "x".repeat(256) } }, { images: { kokoro: "localhost:5000/a:v1" } }, { images: { kokoro: "a" } }, { images: { kokoro: 3 } }, null]],
  ["dashboard", [{ port: 3000, lan_port: 3000 }, { port: 0 }, { port: 65536 }, { port: 3000.5 }, { allowed_hosts: ["a.b", "http://x", "x:1", "", "a/b", "_a", "a."] }, { allowed_hosts: "x" }, { inject: { ttl_ms: 0 } }, { models: { max_bytes: 1048575 } }, { models: { max_bytes: 1073741825 } }, { port: "x", lan_port: "x" }, { lan_port: 3000 }]],
  ["chat", [{ sources: null }, {}, { sources: "twitch" }, { sources: ["twitch", "twitch", "fake"] }, { sources: [] }, { sources: ["x"] }, { sources: ["youtube", "twitch", "youtube"] }, { youtube: { transport: "" } }, { youtube: { transport: "x", poll_floor_ms: 999, recheck_ms: 29999 } }, { ignore_users: [1] }, { ignore_prefixes: [] }, { twitch: { channel: 3 } }, { fake: { interval_ms: 0 } }]],
  ["llm", [{ provider: "mock" }, { provider: 0 }, { provider: false }, { provider: null }, { claude: { effort: "" } }, { claude: { effort: "x", max_tokens: 255 } }, { claude: { fallbacks: "x" } }, { temperature: 2.1 }, { temperature: -0.1 }, { openai: { base_url: "" } }, { model: "" }, { embed_model: "" }, { bedrock: { region: 3 } }]],
  ["vision", [{ prompt: "  " }, { prompt: 5 }, { prompt: "ok" }, { prompt: "" }, { provider: "stub" }, { provider: "x" }, { jpeg_quality: 0 }, { jpeg_quality: 101 }, { obs: { port: 1.5 } }, { obs: { host: "" } }, { obs: null }, { enabled: "true" }]],
  ["logging", [{ level: "" }, { level: "trace" }, { level: "x" }, { terminal: "json" }, { terminal: "x" }, { file: { max_size_mb: 0 } }, { file: { max_files: 51 } }, { file: null }, null, "x"]],
  ["viewer_text", [{ max_chars: 15 }, { max_name_chars: 7 }, {}, null, { max_chars: 1.5 }]],
];

function overlay(path: string, value: unknown): Record<string, unknown> {
  const copy = structuredClone(example);
  const segs = path.split(".");
  let cur = copy;
  for (const k of segs.slice(0, -1)) cur = cur[k] as Record<string, unknown>;
  cur[segs.at(-1)!] = value;
  return copy;
}


// @spec CORE-SCH-001, CORE-SCH-005, CFG-SCH-120, CFG-SCH-121
test("the Rust schema gives the recorded result for every input of the corpus", () => {
  const got = corpus();
  if (process.env["UPDATE_GOLDEN"] === "1" || !existsSync(GOLDEN)) writeFileSync(GOLDEN, `${JSON.stringify(got, null, 0)}\n`);
  const want = JSON.parse(readFileSync(GOLDEN, "utf8")) as Record<string, string>;
  const changed = Object.keys({ ...want, ...got }).filter((k) => want[k] !== got[k]);
  assert.equal(changed.length, 0, `${changed.length} inputs changed, first ${Math.min(10, changed.length)}: ${changed.slice(0, 10).join("; ")}`);
});

// @spec CORE-SCH-005
test("a parse of the example is ok and every default of a missing section is applied", () => {
  const r = nativeParseSection("", example);
  assert.equal(r.ok, true);
  const v = nativeParseSection("viewer_text", undefined);
  assert.deepEqual(v.value, { max_chars: 500, max_name_chars: 40 });
});
