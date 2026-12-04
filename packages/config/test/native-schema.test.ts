// The Rust settings schema against the zod schema it replaces (CORE-SCH-001, CORE-SCH-005): the same inputs go through both,
// and the normalized value and the problem list (path, message) must be equal. The zod schema stays in the package until the
// config pass's last slice, so this comparison is the proof that the port is faithful.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";
import { ConfigSchema, ExpressionMapSchema, SECTION_PATHS, parseYaml } from "../src/index.js";
import { nativeParseExpressionMap, nativeParseSection } from "../src/native.js";
import { repoRoot } from "./helpers/mise.js";

type Zod = { safeParse(v: unknown): { success: boolean; data?: unknown; error?: { issues: { code: string; path: PropertyKey[]; message: string }[] } } };
const example = parseYaml(readFileSync(`${repoRoot}config/config.example.yaml`, "utf8")) as Record<string, unknown>;
const getIn = (root: unknown, segs: string[]): unknown => segs.reduce<unknown>((o, k) => (o && typeof o === "object" ? (o as Record<string, unknown>)[k] : undefined), root);
const zodAt = (path: string): Zod => path.split(".").reduce<unknown>((s, k) => (s as { shape: Record<string, unknown> }).shape[k], ConfigSchema) as Zod;

/** The problems as (path, message) pairs: the code is zod's and differs for the same fault between versions of a check. */
const problems = (issues: { path: PropertyKey[]; message: string }[]) => issues.map((i) => ({ path: i.path.map((p) => (typeof p === "symbol" ? String(p) : p)), message: i.message }));

function compare(label: string, zod: Zod, section: string, input: unknown): void {
  const z = zod.safeParse(input);
  const n = nativeParseSection(section, input);
  assert.equal(n.ok, z.success, `${label}: ok differs (rust ${n.ok}, zod ${z.success}): ${JSON.stringify(n.issues)} / ${JSON.stringify(z.error?.issues)}`);
  if (z.success) assert.deepEqual(n.value, JSON.parse(JSON.stringify(z.data)), `${label}: value differs`);
  else assert.deepEqual(problems(n.issues), problems(z.error!.issues), `${label}: problems differ`);
}

const WHOLE = ConfigSchema as unknown as Zod;

// @spec CORE-SCH-001, CORE-SCH-005
test("the example settings parse to the same value in Rust and in zod", () => {
  compare("whole example", WHOLE, "", example);
});

// @spec CORE-SCH-001, CORE-SCH-005
test("every section of the example parses to the same value in Rust and in zod", () => {
  for (const path of SECTION_PATHS) compare(path, zodAt(path), path, getIn(example, path.split(".")));
});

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

// @spec CORE-SCH-001, CORE-SCH-005, CFG-SCH-120, CFG-SCH-121
test("each key of the example, replaced by each probe value, gives the same problems in Rust and in zod", () => {
  const diffs: string[] = [];
  for (const path of paths(example)) {
    for (const probe of PROBES) {
      const input = withValue(example, path, probe);
      const z = WHOLE.safeParse(input);
      const n = nativeParseSection("", input);
      const same = n.ok === z.success && (z.success ? isDeepStrictEqual(n.value, JSON.parse(JSON.stringify(z.data))) : isDeepStrictEqual(problems(n.issues), problems(z.error!.issues)));
      if (!same) diffs.push(`${path.join(".")} = ${JSON.stringify(probe)}\n   rust ${n.ok ? "ok" : JSON.stringify(problems(n.issues))}\n   zod  ${z.success ? "ok" : JSON.stringify(problems(z.error!.issues))}`);
    }
  }
  assert.equal(diffs.length, 0, `${diffs.length} differences, first ${Math.min(12, diffs.length)}:\n${diffs.slice(0, 12).join("\n")}`);
});

// @spec CORE-SCH-001, CORE-SCH-005
test("the emotion map parses the same in Rust and in zod", () => {
  const map = parseYaml(readFileSync(`${repoRoot}config/expressions.example.yaml`, "utf8"));
  const cases: unknown[] = [map, {}, { browser: { gestures: { wave: "x" }, happy: "y".repeat(65) } }, { vmc: 3 }, [], "x", { browser: { gestures: 3 } }];
  for (const c of cases) {
    const z = ExpressionMapSchema.safeParse(c);
    const n = nativeParseExpressionMap(c);
    assert.equal(n.ok, z.success, JSON.stringify(c));
    if (z.success) assert.deepEqual(n.value, JSON.parse(JSON.stringify(z.data)));
    else assert.deepEqual(problems(n.issues), problems(z.error.issues));
  }
});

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

// @spec CORE-SCH-001, CORE-SCH-005
test("the maps, lists and rules the example leaves at their defaults give the same problems in Rust and in zod", () => {
  const diffs: string[] = [];
  for (const [path, values] of TARGETED) {
    for (const value of values) {
      const input = overlay(path, value);
      const z = WHOLE.safeParse(input);
      const n = nativeParseSection("", input);
      const same = n.ok === z.success && (z.success ? isDeepStrictEqual(n.value, JSON.parse(JSON.stringify(z.data))) : isDeepStrictEqual(problems(n.issues), problems(z.error!.issues)));
      if (!same) diffs.push(`${path} = ${JSON.stringify(value)}\n   rust ${n.ok ? `ok ${JSON.stringify(n.value && getIn(n.value, path.split(".")))}` : JSON.stringify(problems(n.issues))}\n   zod  ${z.success ? `ok ${JSON.stringify(getIn(z.data, path.split(".")))}` : JSON.stringify(problems(z.error!.issues))}`);
    }
  }
  assert.equal(diffs.length, 0, `${diffs.length} differences, first ${Math.min(14, diffs.length)}:\n${diffs.slice(0, 14).join("\n")}`);
});

// @spec CORE-SCH-001, CORE-SCH-005
test("a missing or mistyped top-level section gives the same problems in Rust and in zod", () => {
  const diffs: string[] = [];
  const inputs: unknown[] = [undefined, null, [], "x", 1, {}];
  for (const key of Object.keys(example)) { const c = structuredClone(example); delete c[key]; inputs.push(c); }
  for (const input of inputs) {
    const z = WHOLE.safeParse(input);
    const n = nativeParseSection("", input);
    const same = n.ok === z.success && (z.success ? isDeepStrictEqual(n.value, JSON.parse(JSON.stringify(z.data))) : isDeepStrictEqual(problems(n.issues), problems(z.error!.issues)));
    if (!same) diffs.push(`${JSON.stringify(input)?.slice(0, 60)}\n   rust ${JSON.stringify(problems(n.issues))}\n   zod  ${JSON.stringify(z.error && problems(z.error.issues))}`);
  }
  assert.equal(diffs.length, 0, diffs.slice(0, 8).join("\n"));
});
