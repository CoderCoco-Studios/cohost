import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";
import { parseConfigText, placeholderIssues, parseYaml, loadConfig } from "../src/index.js";
import { MINIMAL_YAML, isolateEnv, captureWarnings, repo } from "./helpers/config-sandbox.js";

isolateEnv();

/** The placeholder issues a settings write of the YAML settings `yaml` is refused with, one `path: message` line each. */
const message = (yaml: string): string => {
  const issues = placeholderIssues(parseYaml(yaml));
  assert.ok(issues.length > 0, "expected the write to be refused");
  return issues.map((i) => `${i.path}: ${i.message}`).join("\n");
};

// @spec CFG-ENV-011
test("a ${VAR} or ${VAR:-default} placeholder refuses the write, naming the key (an array entry as path[index]), the variable and the literal to write", () => {
  const yaml = MINIMAL_YAML
    .replace("chat: { twitch: {} }", "chat: { twitch: { channel: \"${TWITCH_CHANNEL}\" }, ignore_users: [ok, \"${BOT_NAME:-nightbot}\"] }")
    .replace("llm: { model: m, embed_model: e }", "llm: { model: \"${LLM_MODEL:-qwen}\", embed_model: e, openai: { api_key: \"${LLM_API_KEY}\" } }");
  const m = message(yaml);
  assert.equal(m.split("\n").length, 4, m);
  assert.match(m, /chat\.twitch\.channel: .*TWITCH_CHANNEL.*literal/);
  assert.match(m, /chat\.ignore_users\[1\]: .*BOT_NAME.*literal/);
  assert.match(m, /llm\.model: .*LLM_MODEL.*literal/);
  assert.match(m, /llm\.openai\.api_key: .*LLM_API_KEY.*credential/, "a secret key says to set it as a credential");
});

// @spec CFG-ENV-011
test("a placeholder is never substituted, a placeholder in a comment is not checked, and lower-case or malformed ones are literal text", () => {
  process.env.TWITCH_CHANNEL = "from-env";
  const text = `# channel: \${TWITCH_CHANNEL}\n${MINIMAL_YAML.replace("chat: { twitch: {} }", "chat: { twitch: { channel: \"literal-${lower_case}-${A-B}\" } } # \\${COMMENTED}")}`;
  assert.deepEqual(placeholderIssues(parseYaml(text)), []);
  const r = parseConfigText(text);
  assert.ok(r.ok);
  assert.equal(r.config.chat.twitch.channel, "literal-${lower_case}-${A-B}");
  const e = parseConfigText(MINIMAL_YAML.replace("brain: {}", "brain: { salience: { barge_in_sources: [\"${X}\"] } }"));
  assert.equal(e.ok, false);
  assert.ok(!e.ok && e.issues.some((i) => i.path === "brain.salience.barge_in_sources[0]" && /\bX\b/.test(i.message)));
});

// ---- CFG-ENV-012: cohost source reads only the permitted environment variables

const ALLOWED = new Set([
  "COHOST_ISOLATION", "CONFIG_DIR", "COHOST_TEST_ENV", "COHOST_DATA_DIR", "COHOST_KEY_FILE", "COHOST_CREDENTIALS_FD",
  "REDIS_URL", "DATABASE_URL", "OLLAMA_URL", "TTS_URL", "STT_URL", "VOICE_URL", "VOICE_PORT",
  "CONTROL_TOKEN", "EDITOR", "PATH", "HOME", "HOSTNAME", "WSLENV", "NO_COLOR",
]);

function sourceFiles(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    // dist-ui is the UI build output (minified third-party code, not source): the scan reads source only.
    if (name === "node_modules" || name === "dist" || name === "dist-ui" || name === "test" || name === "models" || name.startsWith(".")) continue;
    const p = join(dir, name);
    if (statSync(p).isDirectory()) sourceFiles(p, out);
    else if (/\.(ts|tsx|mjs|js)$/.test(name) && !name.endsWith(".d.ts")) out.push(p);
  }
  return out;
}

/** `<file>::<NAME>` of every environment read the text of a source file makes. */
function envReads(file: string, text: string): string[] {
  const code = text.replace(/\/\*[\s\S]*?\*\//g, "").split("\n").filter((l) => !/^\s*\/\//.test(l)).join("\n");
  const names = new Set<string>();
  for (const m of code.matchAll(/\b(?:process\.env|env|e|ENV)\??\.([A-Z][A-Z0-9_]+)\b/g)) names.add(m[1]!);
  for (const m of code.matchAll(/\benv\??\[\s*["']([A-Z][A-Z0-9_]*)["']\s*\]/g)) names.add(m[1]!);
  for (const m of code.matchAll(/\b(?:env|envOr)\(\s*["']([A-Z][A-Z0-9_]*)["']/g)) names.add(m[1]!);
  if (/\benv\[[a-z]/.test(code)) for (const m of code.matchAll(/["']([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+)["']/g)) names.add(m[1]!);
  return [...names].map((n) => `${file}::${n}`);
}

// @spec CFG-ENV-012
test("cohost source reads only the permitted environment variables", () => {
  const found: string[] = [];
  for (const top of ["packages", "services"]) {
    for (const pkg of readdirSync(join(repo, top))) {
      const src = join(repo, top, pkg);
      if (!statSync(src).isDirectory()) continue;
      for (const f of sourceFiles(src)) found.push(...envReads(relative(repo, f).split(sep).join("/"), readFileSync(f, "utf8")));
    }
  }
  const unexpected = found.filter((r) => !ALLOWED.has(r.split("::")[1]!));
  assert.deepEqual(unexpected, [], "an environment variable that is not in the permitted set; operator settings live in the settings store");
});

// @spec CFG-ENV-008
test("CONTROL_TOKEN is read only by the function that refuses it, and neither the capture helper nor an example audio client names it; no cohost source reads CONTROL_ENABLED", () => {
  const found: string[] = [];
  for (const top of ["packages", "services"]) {
    for (const pkg of readdirSync(join(repo, top))) {
      const src = join(repo, top, pkg);
      if (!statSync(src).isDirectory()) continue;
      for (const f of sourceFiles(src)) found.push(...envReads(relative(repo, f).split(sep).join("/"), readFileSync(f, "utf8")));
    }
  }
  const token = found.filter((r) => r.endsWith("::CONTROL_TOKEN")).map((r) => r.split("::")[0]!);
  assert.ok(token.length > 0, "the scan sees the CONTROL_TOKEN reads");
  // The unlock-link CLI imports only the store and config packages (dashboard-server DSRV-CUT-003), so it carries its own copy of the refusal's text.
  assert.deepEqual(token, ["packages/control/src/provision.ts", "services/dashboard/src/unlock-link.ts"], "CONTROL_TOKEN is read by controlTokenRefusal and the unlock-link CLI's copy of it alone: every other program calls one of them, and none reads the token as a credential");
  // The Rust crates: the control plane's refusal is the one place that names the variable.
  const rust: string[] = [];
  for (const crate of readdirSync(join(repo, "crates"))) {
    const src = join(repo, "crates", crate, "src");
    if (!existsSync(src)) continue;
    for (const f of readdirSync(src, { recursive: true, encoding: "utf8" })) {
      if (f.endsWith(".rs") && /"CONTROL_TOKEN"/.test(readFileSync(join(src, f), "utf8"))) rust.push(`crates/${crate}/src/${f.split(sep).join("/")}`);
    }
  }
  assert.deepEqual(rust, ["crates/cohost-control/src/deliveries.rs"], "CONTROL_TOKEN is read by control_token_refusal alone");
  // The owner-run audio clients take the listener key on standard input (ears EARS-SRC-021, EARS-EX-002): they do not name the token's variable at all.
  const named = (dir: string): string[] => readdirSync(join(repo, dir), { recursive: true, encoding: "utf8" }).filter((f) => statSync(join(repo, dir, f)).isFile() && readFileSync(join(repo, dir, f), "utf8").includes("CONTROL_TOKEN")).map((f) => `${dir}/${f}`);
  assert.deepEqual(named("crates/cohost-desktop-audio/src"), []);
  assert.deepEqual(named("examples/audio-in"), []);
  assert.deepEqual(found.filter((r) => r.endsWith("::CONTROL_ENABLED")), []);
  assert.deepEqual(found.filter((r) => r.endsWith("::HEARTBEAT_INTERVAL_MS")), [], "the heartbeat interval is fixed (shared-runtime SHARED-LIFE-007)");
  assert.deepEqual(found.filter((r) => /::(CONTROL_ADVANCED|DASHBOARD_HOST|COHOST_DOCKER_BIN)$/.test(r)), [], "the exposure switches are flags of mise run dashboard (dashboard DASH-SRV-CTRL-012)");
});

// @spec CFG-ENV-012
test("the environment-read scan finds property, call, index and dynamic reads and ignores comments", () => {
  const text = [
    "// env.IN_LINE_COMMENT", "/* process.env.IN_BLOCK */",
    "const a = process.env.ONE; const b = env.TWO; const c = e?.THREE; const d = process.env[\"FOUR\"]; const f = envOr(\"FIVE\", \"x\"); const g = env(\"SIX\");",
    "const n = (k: string) => env[k]; const names = [\"SEVEN_EIGHT\"];",
  ].join("\n");
  assert.deepEqual(envReads("x.ts", text).map((r) => r.split("::")[1]).toSorted(), ["FIVE", "FOUR", "ONE", "SEVEN_EIGHT", "SIX", "THREE", "TWO"]);
});

// @spec CFG-LOAD-007, CFG-SEC-010
test("a settings syntax error is reported by line, column and reason code only: no text of the source reaches the message, the issues or the log", () => {
  const MARKER = "sk-LEFTOVER-CREDENTIAL-MARKER";
  const broken = `${MINIMAL_YAML}\nnote: a: ${MARKER}\n`;
  const r = parseConfigText(broken);
  assert.equal(r.ok, false);
  const issues = JSON.stringify(!r.ok ? r.issues : []);
  assert.match(issues, /line \d+, column \d+/);
  assert.doesNotMatch(issues, /LEFTOVER|MARKER/);
  // A projection that is not JSON fails naming the file and who writes it, quoting none of its text.
  const dir = mkdtempSync(join(tmpdir(), "cohost-proj-"));
  writeFileSync(join(dir, "settings.json"), `{"format": 1, "note": ${MARKER}`);
  let thrown = "";
  const warnings = captureWarnings(() => { try { loadConfig({ dir, force: true }); } catch (e) { thrown = (e as Error).message; } });
  assert.match(thrown, /settings\.json is not JSON: .*dashboard, cohostctl or the unit runner/);
  assert.doesNotMatch(thrown + warnings.join("\n"), /LEFTOVER|MARKER/);
});

// @spec CFG-ENV-011
test("the placeholder failure says ${...} is not supported and how to keep the text literal", () => {
  const m = message(MINIMAL_YAML.replace("chat: { twitch: {} }", "chat: { twitch: { channel: \"say ${NAME} now\" } }"));
  assert.match(m, /chat\.twitch\.channel: /);
  assert.match(m, /\$\{\.\.\.\} is not supported/);
  assert.match(m, /no escape/);
  assert.match(m, /lower-case/);
});

const WIRING = ["REDIS_URL", "DATABASE_URL", "OLLAMA_URL", "TTS_URL", "STT_URL", "VOICE_URL", "VOICE_PORT", "COHOST_CREDENTIALS_FD"];

/** Every key name at any depth of a parsed settings object. */
function keyNames(v: unknown, out = new Set<string>()): Set<string> {
  if (Array.isArray(v)) for (const x of v) keyNames(x, out);
  else if (v && typeof v === "object") for (const [k, x] of Object.entries(v)) { out.add(k.toLowerCase()); keyNames(x, out); }
  return out;
}

/** A line that presents an internal-wiring variable as a value to set: an assignment `NAME=`, a YAML key `NAME:`, or "set `NAME`". */
const presentsAsSetting = (line: string): string | undefined =>
  WIRING.find((n) => new RegExp(`(^|[\\s\`"'])${n}=|^\\s*${n}\\s*:|\\bset\\s+\`?${n}\\b`, "i").test(line));

// @spec CFG-ENV-013
test("the internal-wiring variables are no settings: ConfigSchema has no key for them and no example, task or docs page presents one as a value to set", () => {
  const r = parseConfigText(MINIMAL_YAML);
  assert.ok(r.ok, JSON.stringify(!r.ok && r.issues));
  const keys = keyNames(r.config);
  assert.ok(keys.size > 50, "the scan sees the settings");
  assert.deepEqual(WIRING.map((n) => n.toLowerCase()).filter((n) => keys.has(n)), [], "a settings key named after internal wiring");
  const pages = (dir: string): string[] => readdirSync(join(repo, dir), { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".md")).map((f) => join(dir, f));
  const docs = pages("docs").filter((f) => !/^docs\/(intent|decisions|arrows|plans|project)\//.test(f.split(sep).join("/")));
  assert.ok(docs.some((f) => f.includes("advanced")) && docs.some((f) => f.includes("guide")), "every docs page outside the design records");
  const files = ["config/config.example.yaml", "config/secrets.example.yaml", "mise.toml", "README.md", ...docs];
  const offenders = files.flatMap((f) => readFileSync(join(repo, f), "utf8").split("\n").map((l, i) => [i + 1, presentsAsSetting(l)] as const).filter(([, n]) => n).map(([i, n]) => `${f}:${i} ${n}`));
  assert.deepEqual(offenders, []);
  for (const bad of ["export REDIS_URL=redis://x", "set `VOICE_URL` in your settings", "  TTS_URL: http://x", "VOICE_PORT=1 mise run dev:voice"]) assert.ok(presentsAsSetting(bad), bad);
  for (const fine of ["Compose sets `REDIS_URL` for containers", "process.env.REDIS_URL", "reads `<TTS_URL>/v1/audio/voices`"]) assert.equal(presentsAsSetting(fine), undefined, fine);
});
