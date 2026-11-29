import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, mkdtempSync, readFileSync, symlinkSync, writeFileSync, mkdirSync } from "node:fs";
import { openStore, StoreError } from "@cohost/store";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseConfigText, parseYaml, type Config } from "@cohost/config";
import { repo } from "./workspace.js";
import {
  ComposeBuilder, COMPOSE_PROFILES, GpuState, StoreStackReader, OPTIONAL_SERVICES, STACK_DEFAULTS, deriveOptionalServices, startPlan,
  type ExecFile, type StackRead, type StackSettings,
} from "../src/index.js";

const BASE_YAML = `cohost: { name: Coco, streamer: Chris }
llm: { model: m, embed_model: e }
vision: { model: v, obs: {} }
chat: { twitch: {} }
brain: {}
voice: {}
avatar: { vtube_studio: {}, vmc: {} }
ears: {}
dashboard: {}
`;

/** A validated configuration: the minimal settings with each top-level section `extra` (YAML lines) gives replacing its own. */
function config(extra = ""): Config {
  const keys = new Set(extra.split("\n").map((l) => /^([a-z_]+):/.exec(l)?.[1]).filter(Boolean));
  const base = BASE_YAML.split("\n").filter((l) => !keys.has(/^([a-z_]+):/.exec(l)?.[1])).join("\n");
  const r = parseConfigText(`${base}\n${extra}`);
  assert.ok(r.ok, r.ok ? "" : JSON.stringify(r.issues));
  return r.config;
}

const read = (extra = "", credentials: string[] = []): StackRead => ({ config: config(extra), credentials });
const on = (r: StackRead): string[] => deriveOptionalServices(r).filter((d) => d.on).map((d) => d.service);
const reason = (r: StackRead, service: string): string | undefined => deriveOptionalServices(r).find((d) => d.service === service)!.reason;

const DISCORD_ON = `connections: { discord: { enabled: true, guild_id: "1", voice_channel_id: "2" } }\n`;
const TOKEN = ["connections.discord.token"];

// ---- the derivation

// @spec CTRL-STACK-025
test("the derivation covers exactly the seven optional services, in manifest order, each with its Compose profile", () => {
  assert.deepEqual(OPTIONAL_SERVICES.map((s) => [s.service, s.profile]), [
    ["eyes", "eyes"], ["ears", "ears"], ["mouth", "mouth"], ["connector-discord", "discord"],
    ["tts-pocket", "pocket"], ["stt-nemotron", "nemotron"], ["stt-kyutai", "kyutai"],
  ]);
  const d = deriveOptionalServices(read());
  assert.deepEqual(d.map((x) => x.service), OPTIONAL_SERVICES.map((s) => s.service));
  for (const x of d) assert.equal(x.on ? x.reason === undefined : typeof x.reason === "string" && x.reason !== "", true, x.service);
});

// @spec CTRL-STACK-025
test("the derivation is a pure function of the read: it reads no environment variable and the same read gives the same answer", () => {
  const r = read(DISCORD_ON, TOKEN);
  const before = JSON.stringify(deriveOptionalServices(r));
  process.env.COMPOSE_PROFILES = "eyes,ears,mouth,discord,pocket,nemotron,kyutai";
  process.env.VISION_ENABLED = "true";
  try {
    assert.equal(JSON.stringify(deriveOptionalServices(r)), before);
  } finally {
    delete process.env.COMPOSE_PROFILES;
    delete process.env.VISION_ENABLED;
  }
});

// @spec CTRL-STACK-026
test("connector-discord is on exactly when enabled, the token set and both ids non-empty; the reason names the first failing condition", () => {
  assert.ok(on(read(DISCORD_ON, TOKEN)).includes("connector-discord"));
  assert.equal(reason(read(`connections: { discord: { enabled: false, guild_id: "", voice_channel_id: "" } }\n`), "connector-discord"), "connections.discord.enabled is false");
  assert.equal(reason(read(DISCORD_ON), "connector-discord"), "connections.discord.token is not set");
  assert.equal(reason(read(`connections: { discord: { guild_id: "", voice_channel_id: "2" } }\n`, TOKEN), "connector-discord"), "connections.discord.guild_id is empty");
  assert.equal(reason(read(`connections: { discord: { guild_id: "1" } }\n`, TOKEN), "connector-discord"), "connections.discord.voice_channel_id is empty");
});

// @spec CTRL-STACK-027
test("ears is on when one effective source has its need: http always, dir with a path, discord with the connector on, any other tag always", () => {
  assert.ok(on(read(`ears: { sources: [http] }\n`)).includes("ears"));
  assert.ok(on(read(`ears: { sources: [desktop] }\n`)).includes("ears"), "a connector outside Compose");
  assert.ok(on(read(`ears: { sources: [dir], dir: { path: clips } }\n`)).includes("ears"));
  assert.ok(!on(read(`ears: { sources: [dir] }\n`)).includes("ears"));
  assert.ok(on(read(DISCORD_ON, TOKEN)).includes("ears"), "unset sources are [discord]");
  assert.ok(!on(read(DISCORD_ON)).includes("ears"));
  assert.equal(reason(read(`ears: { sources: [] }\n`), "ears"), "ears.sources is empty");
  const r = reason(read(`ears: { sources: [dir, discord] }\n`), "ears")!;
  assert.match(r, /dir: ears\.dir\.path is empty/);
  assert.match(r, /discord: connections\.discord\.enabled is false|discord: connections\.discord\.token is not set/);
});

// @spec CTRL-STACK-028
test("mouth is on when one enabled output has its need: discord with the connector on, dryrun and file always, http with a URL", () => {
  assert.ok(on(read(DISCORD_ON, TOKEN)).includes("mouth"), "discord output enabled by default");
  assert.ok(!on(read(DISCORD_ON)).includes("mouth"));
  assert.ok(on(read(`mouth: { outputs: { discord: { enabled: false }, dryrun: { enabled: true } } }\n`)).includes("mouth"));
  assert.ok(on(read(`mouth: { outputs: { discord: { enabled: false }, file: { enabled: true } } }\n`)).includes("mouth"));
  assert.ok(on(read(`mouth: { outputs: { discord: { enabled: false }, http: { enabled: true, url: "http://x:1/" } } }\n`)).includes("mouth"));
  assert.equal(reason(read(`mouth: { outputs: { discord: { enabled: false } } }\n`), "mouth"), "no mouth output is enabled");
  const r = reason(read(`mouth: { outputs: { http: { enabled: true } } }\n`), "mouth")!;
  assert.match(r, /http: mouth\.outputs\.http\.url is empty/);
  assert.match(r, /discord: connections\.discord\.token is not set/);
});

// @spec CTRL-STACK-029
test("eyes is on exactly when vision.enabled is true", () => {
  assert.ok(on(read(`vision: { enabled: true, model: v, obs: {} }\n`)).includes("eyes"));
  assert.equal(reason(read(), "eyes"), "vision.enabled is false");
});

// @spec CTRL-STACK-030
test("an engine server is on when its engine is chosen and its URL addresses the Compose service: host by name (any case), port by default, any path", () => {
  const pocket = (url: string, engine = "pocket") => read(`voice: { engine: ${engine}, pocket: { url: "${url}" } }\n`);
  for (const url of ["http://tts-pocket:8000", "http://TTS-Pocket:8000/", "http://tts-pocket:8000/v1/speak"]) assert.ok(on(pocket(url)).includes("tts-pocket"), url);
  assert.equal(reason(pocket(""), "tts-pocket"), "voice.pocket.url is blank");
  for (const url of ["http://tts-pocket", "http://otherhost:8000", "https://tts-pocket:8000", "http://tts-pocket:9000"]) {
    assert.match(reason(pocket(url), "tts-pocket")!, /outside Compose/, url);
  }
  assert.match(reason(pocket("http://tts-pocket:8000", "kokoro"), "tts-pocket")!, /voice\.engine/);

  const stt = (engine: string, extra = "") => read(`ears: { sources: [http], stt_engine: ${engine}${extra} }\n`);
  assert.deepEqual(on(stt("nemotron")).filter((s) => s.startsWith("stt-")), ["stt-nemotron"]);
  assert.deepEqual(on(stt("kyutai")).filter((s) => s.startsWith("stt-")), ["stt-kyutai"]);
  assert.match(reason(stt("speaches"), "stt-nemotron")!, /ears\.stt_engine/);
  assert.equal(reason(stt("kyutai", `, kyutai: { url: "" }`), "stt-kyutai"), "ears.kyutai.url is blank");
  assert.match(reason(stt("nemotron", `, nemotron: { url: "http://gpu-box:8080" }`), "stt-nemotron")!, /outside Compose/);
  assert.ok(!on(read(`ears: { sources: [], stt_engine: nemotron }\n`)).includes("stt-nemotron"), "ears off: no STT server");
  assert.match(reason(read(`ears: { sources: [], stt_engine: nemotron }\n`), "stt-nemotron")!, /ears\.stt_engine/);
});

// ---- the builder

type Call = { file: string; args: string[]; env: NodeJS.ProcessEnv; timeoutMs?: number };

function harness(o: { settings?: StackSettings | undefined; runtimes?: string; nvidiaSmi?: boolean; onPath?: (n: string) => boolean; env?: NodeJS.ProcessEnv; root?: string } = {}) {
  const calls: Call[] = [];
  const exec: ExecFile = async (file, args, opts) => {
    calls.push({ file, args, env: opts.env, ...(opts.timeoutMs !== undefined ? { timeoutMs: opts.timeoutMs } : {}) });
    if (args[0] === "info") return { stdout: o.runtimes ?? '{"runc":{}}', stderr: "" };
    if (file.startsWith("nvidia-smi")) { if (o.nvidiaSmi) return { stdout: "", stderr: "" }; throw new Error("no gpu"); }
    return { stdout: "", stderr: "" };
  };
  const root = o.root ?? mkdtempSync(join(tmpdir(), "cohost-builder-"));
  const gpu = new GpuState();
  const b = new ComposeBuilder({
    exec, cwd: root, env: o.env ?? { BASE: "1" }, onPath: o.onPath ?? ((n) => n === "docker" || n.startsWith("nvidia-smi")), gpu,
    observeRead: async () => ("settings" in o ? o.settings : { ...STACK_DEFAULTS, gpu: "off" }),
  });
  return { b, calls, gpu, root };
}

const PROFILES_ALL = COMPOSE_PROFILES.flatMap((p) => ["--profile", p]);
const OFF: StackSettings = { ...STACK_DEFAULTS, gpu: "off" };

// @spec CTRL-STACK-031, CTRL-STACK-032
test("observe scope: the executable, compose, the base file, every profile, then the command; no --env-file, no -p", async () => {
  const { b } = harness();
  const c = await b.observe(["ps", "--all", "--format", "json"]);
  assert.ok(c.ok);
  assert.equal(c.bin, "docker");
  assert.deepEqual(c.args, ["compose", "-f", "docker-compose.yml", ...PROFILES_ALL, "ps", "--all", "--format", "json"]);
  assert.ok(!c.args.includes("--env-file") && !c.args.includes("-p"));
});

// @spec CTRL-STACK-032
test("start scope: one --profile per service derived on, plus the named service's profile when it is not among them", async () => {
  const { b } = harness();
  const plan = startPlan({ config: config(`vision: { enabled: true, model: v, obs: {} }\nears: { sources: [http] }\n`), credentials: [] });
  plan.stack = OFF;
  const up = await b.start(plan, ["up", "-d"]);
  assert.ok(up.ok);
  assert.deepEqual(up.args, ["compose", "-f", "docker-compose.yml", "--profile", "eyes", "--profile", "ears", "up", "-d"]);
  const named = await b.start(plan, ["up", "-d", "connector-discord"], { named: "connector-discord" });
  assert.ok(named.ok);
  assert.deepEqual(named.args, ["compose", "-f", "docker-compose.yml", "--profile", "eyes", "--profile", "ears", "--profile", "discord", "up", "-d", "connector-discord"]);
  const already = await b.start(plan, ["up", "-d", "eyes"], { named: "eyes" });
  assert.ok(already.ok && already.args.filter((a) => a === "eyes").length === 2, "eyes's profile once, then the service");
  const job = await b.start(plan, ["run", "-d", "--rm", "--name", "n", "consolidate"], { named: "consolidate" });
  assert.ok(job.ok && job.args.join(" ").includes("--profile maintenance run"));
  const redis = await b.start(plan, ["up", "-d", "redis"], { named: "redis" });
  assert.ok(redis.ok);
  assert.deepEqual(redis.args.slice(3, -3), ["--profile", "eyes", "--profile", "ears"], "an unprofiled service adds no profile");
});

// @spec CTRL-STACK-053
test("from a workspace root named for a worktree, every command carries no project flag and no COMPOSE_PROJECT_NAME, so the project is the Compose file's cohost", async () => {
  const declared = parseYaml(readFileSync(join(repo, "docker-compose.yml"), "utf8")) as { name?: unknown };
  assert.equal(declared.name, "cohost", "the Compose file names the project (deployment DEPLOY-COMPOSE-036)");
  const root = join(mkdtempSync(join(tmpdir(), "cohost-builder-")), "anatomy-lab");
  mkdirSync(root);
  const { b } = harness({ root, env: { BASE: "1", COMPOSE_PROJECT_NAME: "anatomy-lab" } });
  const plan = { ...startPlan(read()), stack: OFF };
  const commands = [
    await b.observe(["ps", "--all", "--format", "json"]),
    await b.observe(["stop", "cortex"]),
    await b.start(plan, ["up", "-d", "cortex"], { named: "cortex" }),
    await b.start(plan, ["up", "-d", "--remove-orphans"]),
  ];
  for (const c of commands) {
    assert.ok(c.ok);
    assert.ok(!c.args.some((a) => a === "-p" || a.startsWith("--project-name") || a.startsWith("--project-directory")), c.args.join(" "));
    assert.equal(c.env.COMPOSE_PROJECT_NAME, undefined);
  }
});

// @spec CTRL-STACK-031, CTRL-STACK-036, CTRL-RUNTIME-013
test("the environment: base kept, every COMPOSE_* removed, COHOST_ISOLATION and the images set, replacing ambient values", async () => {
  const env = { BASE: "1", COMPOSE_FILE: "x.yml", COMPOSE_PROFILES: "eyes", COMPOSE_PROJECT_NAME: "p", COMPOSE_PATH_SEPARATOR: ";", COHOST_ISOLATION: '{"LLM_PROVIDER":"mock"}', KOKORO_IMAGE: "evil:1", SPEACHES_IMAGE: "evil:2" };
  const { b } = harness({ env });
  const o = await b.observe(["stop"]);
  assert.ok(o.ok);
  assert.deepEqual(o.env, { BASE: "1", COHOST_ISOLATION: "", KOKORO_IMAGE: "", SPEACHES_IMAGE: "" });
  const plan = { ...startPlan(read()), stack: { ...OFF, images: { kokoro: "ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126", speaches: "" } } };
  const s = await b.start(plan, ["up", "-d", "cortex"], { named: "cortex", isolation: { LLM_PROVIDER: "mock" } });
  assert.ok(s.ok);
  assert.deepEqual(s.env, { BASE: "1", COHOST_ISOLATION: '{"LLM_PROVIDER":"mock"}', KOKORO_IMAGE: "ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126", SPEACHES_IMAGE: "" });
});

// @spec CTRL-RUNTIME-012, CTRL-STACK-036
test("for docker.exe, WSLENV lists COHOST_ISOLATION, KOKORO_IMAGE and SPEACHES_IMAGE once each, keeps other entries and names no COMPOSE_* variable", async () => {
  const { b } = harness({ settings: { ...OFF, docker_bin: "docker.exe" }, onPath: (n) => n === "docker.exe", env: { WSLENV: "FOO/u:COHOST_ISOLATION:COMPOSE_FILE/p", COMPOSE_FILE: "a" } });
  const c = await b.observe(["ps"]);
  assert.ok(c.ok);
  assert.equal(c.bin, "docker.exe");
  assert.equal(c.env.WSLENV, "FOO/u:COHOST_ISOLATION:KOKORO_IMAGE:SPEACHES_IMAGE");
  const linux = await harness({ env: { WSLENV: "FOO" } }).b.observe(["ps"]);
  assert.ok(linux.ok && linux.env.WSLENV === "FOO", "another executable: WSLENV untouched");
});

// @spec CTRL-STACK-012
test("the executable: stack.docker_bin when docker or docker.exe; auto (and an unusable store) is docker on PATH, else docker.exe; not found names it and the setting", async () => {
  assert.equal((await harness({ settings: { ...OFF, docker_bin: "docker.exe" }, onPath: () => true }).b.observe(["ps"]) as { bin: string }).bin, "docker.exe");
  assert.equal((await harness({ settings: { ...OFF, docker_bin: "auto" }, onPath: (n) => n === "docker.exe" }).b.observe(["ps"]) as { bin: string }).bin, "docker.exe");
  assert.equal((await harness({ settings: undefined, onPath: (n) => n === "docker" || n === "docker.exe" }).b.observe(["ps"]) as { bin: string }).bin, "docker");
  const none = await harness({ settings: OFF, onPath: () => false }).b.observe(["ps"]);
  assert.ok(!none.ok);
  assert.match(none.detail, /docker\.exe/);
  assert.match(none.detail, /stack\.docker_bin/);
  const fixed = await harness({ settings: { ...OFF, docker_bin: "docker.exe" }, onPath: (n) => n === "docker" }).b.observe(["ps"]);
  assert.ok(!fixed.ok);
  assert.match(fixed.detail, /docker\.exe/);
  assert.match(fixed.detail, /stack\.docker_bin/);
});

// @spec CTRL-STACK-033
test("the GPU overlay: on always, off never, auto exactly when the last detection found an nvidia runtime", async () => {
  const gpuFile = (c: { ok: boolean; args?: string[] }) => c.ok && c.args!.slice(0, 5).join(" ") === "compose -f docker-compose.yml -f docker-compose.gpu.yml";
  assert.ok(gpuFile(await harness({ settings: { ...STACK_DEFAULTS, gpu: "on" } }).b.observe(["ps"])));
  assert.ok(!gpuFile(await harness({ settings: { ...STACK_DEFAULTS, gpu: "off" }, runtimes: '{"nvidia":{}}' }).b.observe(["ps"])));
  const found = harness({ settings: STACK_DEFAULTS, runtimes: '{"nvidia":{"path":"nvidia-container-runtime"},"runc":{}}' });
  assert.ok(gpuFile(await found.b.observe(["ps"])));
  assert.deepEqual(found.calls.map((c) => [c.file, ...c.args, c.timeoutMs]), [["docker", "info", "--format", "{{json .Runtimes}}", 10_000]]);
  await found.b.observe(["ps"]);
  assert.equal(found.calls.length, 1, "the process's last result is reused");
  for (const runtimes of ['{"runc":{}}', "not json", "null"]) assert.ok(!gpuFile(await harness({ settings: STACK_DEFAULTS, runtimes }).b.observe(["ps"])), runtimes);
});

// @spec CTRL-STACK-033
test("the GPU detection: nvidia-smi counts only for docker.exe; with docker the runtime list alone decides; a launch detects again", async () => {
  const gpuFile = (c: { ok: boolean; args?: string[] }) => c.ok && c.args!.includes("docker-compose.gpu.yml");
  const linux = harness({ settings: STACK_DEFAULTS, nvidiaSmi: true });
  assert.ok(!gpuFile(await linux.b.observe(["ps"])));
  assert.ok(!linux.calls.some((c) => c.file.startsWith("nvidia-smi")));
  const wsl = harness({ settings: { ...STACK_DEFAULTS, docker_bin: "docker.exe" }, nvidiaSmi: true, onPath: (n) => n === "docker.exe" || n === "nvidia-smi.exe" });
  assert.ok(gpuFile(await wsl.b.observe(["ps"])));
  const relaunch = harness({ settings: STACK_DEFAULTS });
  await relaunch.b.observe(["ps"]);
  await relaunch.b.detectGpu(STACK_DEFAULTS);
  assert.equal(relaunch.calls.filter((c) => c.args[0] === "info").length, 2, "a launch detects again");
});

// @spec CTRL-STACK-035
test("an unusable store: an observe-scope command takes every stack default (auto executable, auto GPU, blank images, every profile)", async () => {
  const { b, calls } = harness({ settings: undefined, runtimes: '{"nvidia":{}}' });
  const c = await b.observe(["stop"]);
  assert.ok(c.ok);
  assert.deepEqual(c.args, ["compose", "-f", "docker-compose.yml", "-f", "docker-compose.gpu.yml", ...PROFILES_ALL, "stop"]);
  assert.equal(c.env.KOKORO_IMAGE, "");
  assert.equal(calls[0]!.args[0], "info");
});

// @spec CTRL-STACK-037
test("a .env at the workspace root (a file, a directory or a dangling link) refuses every command, naming the path and never reading it", async () => {
  for (const make of [
    (p: string) => writeFileSync(p, "SECRET=hunter2\n"),
    (p: string) => mkdirSync(p),
    (p: string) => symlinkSync(join(p, "..", "nowhere"), p),
  ]) {
    const h = harness();
    const path = join(h.root, ".env");
    make(path);
    const want = `${path} exists: cohost reads no .env and Compose would apply it; delete it`;
    const o = await h.b.observe(["ps"]);
    assert.deepEqual(o, { ok: false, detail: want });
    const s = await h.b.start(startPlan(read()), ["up", "-d"]);
    assert.deepEqual(s, { ok: false, detail: want });
    assert.equal(h.calls.length, 0, "nothing ran");
  }
});

// @spec CTRL-STACK-032
test("the profile list is the Compose file's: a test fails when a Compose file defines a profile outside it", () => {
  for (const file of ["docker-compose.yml", "docker-compose.gpu.yml"]) {
    const doc = parseYaml(readFileSync(join(repo, file), "utf8")) as { services?: Record<string, { profiles?: string[] }> };
    for (const [name, svc] of Object.entries(doc.services ?? {})) {
      for (const p of svc.profiles ?? []) assert.ok((COMPOSE_PROFILES as readonly string[]).includes(p), `${file}: ${name} has profile ${p}`);
    }
  }
  assert.deepEqual([...COMPOSE_PROFILES], ["eyes", "ears", "mouth", "discord", "pocket", "nemotron", "kyutai", "maintenance"]);
});

// ---- review fixes: the observe read, WSLENV, the GPU cache, an uninspectable .env

const quiet = { notice: { isTTY: false, write: () => {}, warn: () => {} }, warn: () => {} };

/** A store under a temporary data directory, and a reader over it whose opens are counted. */
async function readerWorld() {
  const base = mkdtempSync(join(tmpdir(), "cohost-reader-"));
  const opts = { ...quiet, dataDir: join(base, "data"), keyFile: join(base, "key", "master.key") };
  const s = await openStore(opts);
  assert.ok(s.setKey("stack", { docker_bin: "docker.exe" }).ok);
  s.close();
  let opens = 0;
  let failNext: Error[] = [];
  const reader = new StoreStackReader({
    dataDir: () => opts.dataDir, keyFile: () => opts.keyFile, sleep: async () => {},
    open: async (o) => { opens++; const f = failNext.shift(); if (f) throw f; return openStore({ ...o, ...opts }); },
  });
  return { opts, reader, opens: () => opens, fail: (...e: Error[]) => { failNext = e; } };
}

const busy = () => Object.assign(new Error("database is locked"), { code: "ERR_SQLITE_ERROR", errcode: 5 });

// @spec CTRL-STACK-035
test("the observe read is reused while the store's revision and key file are unchanged, and read again after a write", async () => {
  const w = await readerWorld();
  assert.equal((await w.reader.read())?.docker_bin, "docker.exe");
  assert.equal((await w.reader.read())?.docker_bin, "docker.exe");
  assert.equal(w.opens(), 1, "one open for two reads of an unchanged store");
  const s = await openStore(w.opts);
  assert.ok(s.setKey("stack.docker_bin", "docker").ok);
  s.close();
  assert.equal((await w.reader.read())?.docker_bin, "docker");
  assert.equal(w.opens(), 2);
});

// @spec CTRL-STACK-035
test("the observe read retries a busy store and surfaces it when it stays busy; only a store that cannot be used gives the defaults", async () => {
  const w = await readerWorld();
  w.fail(busy(), busy());
  assert.equal((await w.reader.read())?.docker_bin, "docker.exe", "busy twice, then read");
  const v = await readerWorld();
  v.fail(busy(), busy(), busy(), busy(), busy(), busy());
  await assert.rejects(v.reader.read(), /busy|locked/);
  const u = await readerWorld();
  u.fail(new StoreError("key-wrong", "the key is wrong"));
  assert.equal(await u.reader.read(), undefined, "a key problem: the store cannot be used");
});

// @spec CTRL-STACK-035
test("an observe read that fails for another reason fails the command with its message instead of taking the defaults", async () => {
  const b = new ComposeBuilder({ exec: async () => ({ stdout: "", stderr: "" }), cwd: mkdtempSync(join(tmpdir(), "cohost-b-")), env: {}, onPath: () => true, observeRead: async () => { throw busy(); } });
  const c = await b.observe(["ps"]);
  assert.ok(!c.ok);
  assert.match(c.detail, /settings store/);
  assert.match(c.detail, /locked/);
});

// @spec CTRL-STACK-036
test("COMPOSE_* entries leave WSLENV for every executable", async () => {
  const c = await harness({ env: { WSLENV: "FOO/u:COMPOSE_FILE/p:BAR" } }).b.observe(["ps"]);
  assert.ok(c.ok);
  assert.equal(c.env.WSLENV, "FOO/u:BAR");
});

// @spec CTRL-STACK-033
test("the GPU detection is kept per executable, and a setting other than auto forgets it", async () => {
  let settings: StackSettings = { ...STACK_DEFAULTS, docker_bin: "docker" };
  const calls: string[] = [];
  const exec: ExecFile = async (file, args) => { if (args[0] === "info") calls.push(file); return { stdout: file === "docker" ? '{"nvidia":{}}' : "{}", stderr: "" }; };
  const b = new ComposeBuilder({ exec, cwd: mkdtempSync(join(tmpdir(), "cohost-b-")), env: {}, onPath: (n) => n === "docker" || n === "docker.exe", observeRead: async () => settings, gpu: new GpuState() });
  const overlay = async () => { const c = await b.observe(["ps"]); return c.ok && c.args.includes("docker-compose.gpu.yml"); };
  assert.equal(await overlay(), true);
  settings = { ...STACK_DEFAULTS, docker_bin: "docker.exe" };
  assert.equal(await overlay(), false, "docker.exe is detected on its own");
  assert.deepEqual(calls, ["docker", "docker.exe"]);
  settings = { ...STACK_DEFAULTS, gpu: "off", docker_bin: "docker" };
  await overlay();
  settings = { ...STACK_DEFAULTS, docker_bin: "docker" };
  assert.equal(await overlay(), true);
  assert.deepEqual(calls, ["docker", "docker.exe", "docker"], "back to auto: detected again");
});

// @spec CTRL-STACK-037
test("a .env that cannot be inspected refuses the command and says so, naming the error", { skip: process.getuid?.() === 0 ? "root reads any directory" : undefined }, async () => {
  const h = harness();
  const dir = join(h.root, "locked");
  mkdirSync(dir);
  chmodSync(dir, 0o600);
  try {
    const b = new ComposeBuilder({ exec: async () => ({ stdout: "", stderr: "" }), cwd: dir, env: {}, onPath: () => true, observeRead: async () => OFF });
    const c = await b.observe(["ps"]);
    assert.deepEqual(c, { ok: false, detail: `${join(dir, ".env")} cannot be inspected (EACCES): cohost reads no .env and Compose would apply one; make it readable or delete it` });
  } finally { chmodSync(dir, 0o700); }
});

// @spec CTRL-STACK-035
test("an unusable answer is never kept: the next read tries the store again under the same fingerprint", async () => {
  const w = await readerWorld();
  w.fail(new StoreError("damaged", "the settings store is damaged: database is locked"));
  assert.equal(await w.reader.read(), undefined);
  assert.equal((await w.reader.read())?.docker_bin, "docker.exe", "read again, not the kept unusable answer");
  assert.equal(w.opens(), 2);
});
