import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { accessSync, constants, statSync } from "node:fs";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { randomBytes } from "node:crypto";
import { controlManifest } from "../../../packages/config/test/helpers/control-manifest.js";
import { openStore } from "@cohost/store";

// MOD-TEST-007 end to end: the whole stack under Docker with every unit's isolation preset, a real dashboard process
// in front of it, and each unit's declared input answered by that unit. Heavy (the first run pulls images), so it runs
// only through `mise run test:live` (COHOST_LIVE_STACK=1), where Docker answers, and ports 3000 and 3001 are free (the dashboard under test binds them).
// The dashboard opens the test environment's temporary settings store (scripts/test-env.sh), seeded from the examples. Before
// it starts, the test sets there a control token of its own (sent as the bearer; the dashboard refuses a CONTROL_TOKEN in its
// own environment, settings-store STORE-TOK-005) and the settings of STAND_INS: each unit's stand-in backends (the values of
// its isolation preset, control-plane CTRL-MANIFEST-003) with ears (the http source) and mouth (the dryrun sink) on, and vision
// and Discord off. A Launch passes no isolation preset, so the stand-ins are settings here. Launch derives the optional
// services from them (control-plane CTRL-STACK-025 to CTRL-STACK-030): ears and mouth on, eyes, connector-discord and the
// engine servers off; the test checks that derivation, that every unit it turns on is up and that no container of one it turns
// off exists. It then starts eyes and connector-discord isolated (their presets; the start adds the named service's profile,
// CTRL-STACK-032), waits for them, and injects into each unit that runs.
//
// The test is marked `todo` (TODO below): it has never run against the Rust binary. Under `scripts/test-env.sh` the binary is a test
// run (COHOST_TEST_ENV is set) and refuses every location it was not given under a temporary directory, and the stack it would start is
// the owner's own Compose project (`name: cohost`, fixed host ports), which a test must not touch. The design question is in
// module-contract-design.md (Decisions & Alternatives, "Live isolated-stack run"). The child's standard error is part of the failure
// message, so a refusal is read from the report.

const root = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const env: NodeJS.ProcessEnv = { ...process.env };
delete env.CONTROL_TOKEN;
/** This run's control token, set in the test environment's store before the dashboard starts: never the owner's. */
const TOKEN = randomBytes(24).toString("hex");
const BASE = "http://127.0.0.1:3000";
/** True when `name` is an executable file in a directory of the test's `PATH`. */
function onPath(name: string): boolean {
  return (env.PATH ?? "").split(delimiter).some((dir) => {
    try { const p = join(dir, name); if (!dir || !statSync(p).isFile()) return false; accessSync(p, constants.X_OK); return true; } catch { return false; }
  });
}
/** The Docker executable the test's own commands run: the first of the manifest's Docker programs on `PATH`, as the setting `auto` picks one. */
const dockerBin = controlManifest().dockerPrograms.find(onPath);
const docker: { ok: true; bin: string } | { ok: false; detail: string } = dockerBin === undefined
  ? { ok: false, detail: `Docker not found: none of ${controlManifest().dockerPrograms.join(", ")} is on PATH` }
  : { ok: true, bin: dockerBin };

const sh = (args: string[]) => new Promise<string>((resolve, reject) => {
  if (!docker.ok) return reject(new Error(docker.detail));
  // oxlint-disable-next-line typescript/prefer-promise-reject-errors -- `err` is node's ExecFileException, an Error
  execFile(docker.bin, args, { env, cwd: root, timeout: 30_000, maxBuffer: 64 << 20 }, (err, stdout) => (err ? reject(err) : resolve(stdout)));
});
/** Why the test cannot pass yet; see the header. */
const TODO = "the binary refuses the test environment's locations and the stack is the owner's own Compose project: needs an owner decision (module-contract-design.md)";
const skip = process.env.COHOST_LIVE_STACK !== "1" ? "set COHOST_LIVE_STACK=1 to run the live stack test"
  : !process.env.COHOST_TEST_ENV ? "run through scripts/test-env.sh (mise run test:live), so the store is a temporary one"
  : !docker.ok ? docker.detail
  : await sh(["info"]).then(() => undefined, () => "no reachable Docker daemon");

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
async function api(method: string, path: string, body?: unknown, headers: Record<string, string> = {}) {
  const r = await fetch(BASE + path, { method, headers: { authorization: `Bearer ${TOKEN}`, ...headers }, ...(body === undefined ? {} : { body: body instanceof Uint8Array ? new Uint8Array(body) : JSON.stringify(body) }) });
  const text = await r.text();
  let json: unknown; try { json = JSON.parse(text); } catch { json = text; }
  return { status: r.status, json: json as any };
}
const redis = (...a: string[]) => sh(["compose", "exec", "-T", "redis", "redis-cli", ...a]);
const lastId = async () => (await redis("XREVRANGE", "cohost:events", "+", "-", "COUNT", "1")).split("\n")[0]!;
async function observe(since: string, types: string[], pred: (data: string) => boolean = () => true, ms = 30_000): Promise<string[]> {
  const end = Date.now() + ms;
  for (;;) {
    const lines = (await redis("XRANGE", "cohost:events", `(${since}`, "+")).split("\n");
    const hits: string[] = [];
    for (let i = 0; i + 8 < lines.length; i += 9) if (types.includes(lines[i + 2]!) && pred(lines[i + 8]!)) hits.push(`${lines[i + 2]} ${lines[i + 8]}`);
    if (hits.length || Date.now() > end) return hits;
    await sleep(1000);
  }
}
const wav = () => { const n = 4800; const b = Buffer.alloc(44 + n * 2); b.write("RIFF", 0); b.writeUInt32LE(36 + n * 2, 4); b.write("WAVEfmt ", 8); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22); b.writeUInt32LE(16000, 24); b.writeUInt32LE(32000, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write("data", 36); b.writeUInt32LE(n * 2, 40); return b; };
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");
const CASE_DEADLINE_MS = 90_000;
const ATTEMPT_MS = 8000;
/** Resolves once cortex's newest brain.status is not "speaking" (its voice-busy gate is open), or at the deadline. */
async function waitSpeakingGateOpen(deadline: number): Promise<void> {
  while (Date.now() < deadline) {
    const lines = (await redis("XREVRANGE", "cohost:events", "+", "-", "COUNT", "200")).split("\n");
    for (let i = 0; i + 8 < lines.length; i += 9) {
      if (lines[i + 2] === "brain.status") { if (!lines[i + 8]!.includes('"speaking"')) return; break; }
    }
    await sleep(1000);
  }
}
/** The stand-in settings of the stack under test: each unit's isolation preset as settings, ears and mouth on. */
const STAND_INS: Record<string, unknown> = {
  "chat.sources": ["fake"],
  "brain.memory.store": "memory",
  "brain.memory.embedder": "hash",
  "llm.provider": "mock",
  "tools.mode": "mock",
  "voice.engine": "stub",
  "avatar.driver": "null",
  "vision.enabled": false,
  "vision.provider": "stub",
  "ears.sources": ["http"],
  "ears.stt_engine": "stub",
  "mouth.outputs.discord.enabled": false,
  "mouth.outputs.dryrun.enabled": true,
  "connections.discord.enabled": false,
};
/** The optional services STAND_INS turns on and off (control-plane CTRL-STACK-025). */
const DERIVED_ON = ["ears", "mouth"];
const DERIVED_OFF = ["eyes", "connector-discord", "tts-pocket", "stt-nemotron", "stt-kyutai"];
/** Derived off, started isolated after Launch: eyes needs no OBS and the connector no Discord under their presets. */
const ISOLATED = ["eyes", "connector-discord"];
const chat = (text: string) => ({ platform: "twitch", user: "live_verify", text, mentionsCohost: true });

// @spec MOD-TEST-007, MOD-TEST-008
test("every unit of the isolated stack answers its declared input", { skip, todo: TODO, timeout: 900_000 }, async () => {
  const store = await openStore({ profile: "other" });
  try {
    store.setToken(TOKEN);
    for (const [path, value] of Object.entries(STAND_INS)) {
      const r = store.setKey(path, value);
      assert.ok(r.ok, `${path}: ${JSON.stringify(r)}`);
    }
  } finally { store.close(); }
  const dash: ChildProcess = spawn(join(root, "target/release/cohost"), [], { env, cwd: root, stdio: ["ignore", "ignore", "pipe"] });
  let stderr = "";
  dash.stderr?.on("data", (chunk: Buffer) => { stderr += chunk.toString(); });
  const exited = new Promise<number | null>((resolve) => dash.once("exit", (code) => resolve(code)));
  const child: { exit: number | null | undefined } = { exit: undefined };
  void exited.then((code) => { child.exit = code; });
  const dashboardSays = () => `the dashboard process exited with ${String(child.exit)}; its standard error:\n${stderr}`;
  let launchedHere = false;
  try {
    for (let i = 0; ; i++) {
      assert.ok(child.exit === undefined, dashboardSays());
      assert.ok(i < 60, `the dashboard did not come up; its standard error so far:\n${stderr}`);
      if (await fetch(`${BASE}/health`).then((r) => r.ok, () => false)) break;
      await sleep(1000);
    }
    // /health answers before the controller has its first snapshot: wait until /stack answers too.
    for (let i = 0; ; i++) {
      assert.ok(child.exit === undefined, dashboardSays());
      assert.ok(i < 60, `the dashboard's /stack did not answer; its standard error so far:\n${stderr}`);
      if ((await api("GET", "/stack").catch(() => ({ status: 0 }))).status === 200) break;
      await sleep(1000);
    }
    const derived: { service: string; on: boolean; reason?: string }[] = (await api("GET", "/stack")).json.derived ?? [];
    assert.deepEqual(derived.filter((d) => d.on).map((d) => d.service), DERIVED_ON, `the derivation: ${JSON.stringify(derived)}`);
    assert.deepEqual(derived.filter((d) => !d.on).map((d) => d.service), DERIVED_OFF);
    // Launch always, so the stack runs this store's settings whatever was running before.
    launchedHere = true;
    let status = 0;
    for (let i = 0; i < 30 && status !== 202; i++) {
      status = (await api("POST", "/stack/launch")).status;
      if (status !== 202) await sleep(2000);
    }
    assert.equal(status, 202, "the stack launch was not accepted");
    for (let i = 0; ; i++) {
      assert.ok(i < 120, "the stack did not reach up");
      const s = (await api("GET", "/stack")).json;
      if (s.state === "up" && !s.action) break;
      await sleep(5000);
    }
    for (const off of DERIVED_OFF) {
      assert.equal((await sh(["ps", "-aq", "--filter", `label=com.docker.compose.service=${off}`])).trim(), "", `${off} is derived off: no container`);
    }
    for (const unit of ISOLATED) {
      const r = await api("POST", `/services/${unit}/start`, { isolated: true }, { "content-type": "application/json" });
      assert.ok((r.status === 200 || r.status === 202) && r.json?.ok === true, `${unit}: isolated start answered ${r.status} ${JSON.stringify(r.json)}`);
    }
    // every unit the settings run is up before injecting
    for (let i = 0; ; i++) {
      const states: Record<string, string> = Object.fromEntries((await api("GET", "/services")).json.services.map((s: any) => [s.service, s.state]));
      const bad = Object.entries(states).filter(([u, st]) => (!DERIVED_OFF.includes(u) || ISOLATED.includes(u)) && st !== "up");
      if (bad.length === 0) break;
      assert.ok(i < 60, `units not up: ${bad.map((b) => b.join("=")).join(", ")}`);
      await sleep(3000);
    }

    const cases: { unit: string; send: () => Promise<{ status: number; json: any }>; types: string[]; pred?: (d: string) => boolean; also?: string }[] = [
      { unit: "chat", send: () => api("POST", "/inject/text", { level: "service", text: "live verify chat", user: "live_verify" }), types: ["inject.result"], pred: (d) => d.includes('"ok":true') },
      // MOD-TEST-008: the isolated tools unit (TOOLS_MODE=mock) answers a text injection naming a tool with an inject.result and a tool.result, whatever the status.
      { unit: "tools", send: () => api("POST", "/inject/text", { level: "service", as: "tool", text: JSON.stringify({ tool: "live_verify__noop", arguments: {} }) }), types: ["inject.result"], pred: (d) => d.includes('"ok":true'), also: "tool.result" },
      { unit: "eyes", send: () => api("POST", "/inject/image?level=service", PNG, { "content-type": "image/png" }), types: ["inject.result"], pred: (d) => d.includes('"ok":true') },
      { unit: "ears", send: () => api("POST", "/inject/audio?level=service", wav(), { "content-type": "audio/wav" }), types: ["inject.result"], pred: (d) => d.includes('"ok":true') },
      { unit: "connector-discord", send: () => api("POST", "/inject/audio?level=service&target=connector-discord", wav(), { "content-type": "audio/wav" }), types: ["inject.result"], pred: (d) => d.includes('"ok":true') && d.includes("Discord is off") },
      { unit: "salience", send: () => api("POST", "/inject/event", { unit: "salience", type: "chat.message", data: chat("hey Coco, salience check?") }), types: ["attention.focus"], pred: (d) => d.includes("salience check") },
      { unit: "affect", send: () => api("POST", "/inject/event", { unit: "affect", type: "chat.message", data: chat("this is awesome and amazing!!") }), types: ["affect.state"], pred: (d) => d.includes("live_verify") },
      { unit: "memory", send: () => api("POST", "/inject/event", { unit: "memory", type: "memory.recall.request", data: { id: "lv-recall", query: "live verify" } }), types: ["memory.recall.reply"], pred: (d) => d.includes("lv-recall") },
      { unit: "cortex", send: () => api("POST", "/inject/event", { unit: "cortex", type: "attention.focus", data: { reason: "mentioned", score: 0.9, focus: { kind: "chat", who: "live_verify", text: "hello cortex", mention: true } } }), types: ["brain.say"], pred: (d) => d.includes("\"injected\":true") },
      { unit: "voice", send: () => api("POST", "/inject/event", { unit: "voice", type: "brain.say", data: { id: "lv-voice", text: "voice verify", emotion: "happy" } }), types: ["voice.utterance"], pred: (d) => d.includes("lv-voice") },
      { unit: "mouth", send: () => api("POST", "/inject/event", { unit: "mouth", type: "brain.say", data: { id: "lv-mouth", text: "mouth verify", emotion: "happy" } }), types: ["voice.playing", "voice.done"], pred: (d) => d.includes("lv-mouth") },
      { unit: "avatar", send: () => api("POST", "/inject/event", { unit: "avatar", type: "affect.state", data: { valence: -0.8, arousal: 0.9, mood: "angry", cause: "live-verify" } }), types: ["avatar.state"], pred: (d) => d.includes('"emotion":"angry"') },
    ];
    // Each unit's injection is judged by its own answering event. A unit may legitimately drop one (cortex while its
    // speaking gate is closed, affect/avatar while a background tick overtakes it), so an injection is re-sent, each
    // attempt observed on its own for a bounded window, until the case's deadline; the case fails only when no attempt
    // in the deadline was answered. Cortex's gate is open once its status is not "speaking", so its retries wait for it.
    for (const c of cases) {
      const deadline = Date.now() + CASE_DEADLINE_MS;
      let hit: string[] = [];
      for (let a = 0; hit.length === 0 && (a === 0 || Date.now() < deadline); a++) {
        if (c.unit === "cortex") await waitSpeakingGateOpen(deadline);
        const since = await lastId();
        const r = await c.send();
        assert.equal(r.status, 202, `${c.unit}: injection answered ${r.status} ${JSON.stringify(r.json)}`);
        hit = await observe(since, c.types, c.pred, ATTEMPT_MS);
        if (hit.length > 0 && c.also) assert.ok((await observe(since, [c.also], () => true, ATTEMPT_MS)).length > 0, `${c.unit}: no ${c.also} followed its injection`);
      }
      assert.ok(hit.length > 0, `${c.unit}: no ${c.types.join("/")} answered its injection within ${CASE_DEADLINE_MS / 1000} s`);
    }
  } finally {
    dash.kill();
    if (launchedHere && docker.ok) await sh(["compose", "stop"]).catch(() => undefined);
  }
});
