import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { openStore } from "@cohost/store";
import { ConfigSchema } from "@cohost/config";
import { ComposeBuilder, GpuState, StackController, configRefusal, executeCli, runCompose, storeStackSettings, type CliWiring, type ExecFile, type LockResult } from "../src/index.js";
import { noGpu, BASE, OBSERVE } from "./workspace.js";

/** The minimal settings, as parsed YAML. */
const minimalSettings = (): unknown => ({ cohost: { name: "Coco", streamer: "Chris" }, llm: { model: "m", embed_model: "e" }, vision: { model: "v", obs: {} }, chat: { twitch: {} }, brain: {}, voice: {}, avatar: { vtube_studio: {}, vmc: {} }, ears: {}, dashboard: {} });

// @spec CTRL-GATE-001
test("configRefusal is undefined for a usable store and otherwise names the count, the first path or cause and the recovery screen", async () => {
  assert.equal(await configRefusal(() => []), undefined);
  assert.equal(
    await configRefusal(() => [{ cause: "settings", path: "llm.model", message: "bad" }, { cause: "settings", path: "cohost.name", message: "bad" }]),
    "the settings store cannot be used (2 problems; first: llm.model): fix it on the dashboard's recovery screen (mise run dashboard) or with mise run config:check, then try again",
  );
  assert.match((await configRefusal(async () => [{ cause: "key", message: "the master key file is missing" }]))!, /^the settings store cannot be used \(1 problem; first: key\)/);
  await assert.rejects(configRefusal(() => { throw new Error("EACCES"); }), /EACCES/);
});

// @spec CTRL-GATE-001
test("configRefusal checks the settings store fresh by default", async () => {
  const saved = process.env.COHOST_DATA_DIR;
  const savedKey = process.env.COHOST_KEY_FILE;
  const savedTest = process.env.COHOST_TEST_ENV;
  try {
    process.env.COHOST_TEST_ENV = "1"; // COHOST_DATA_DIR and COHOST_KEY_FILE count only in the test environment
    process.env.COHOST_DATA_DIR = mkdtempSync(join(tmpdir(), "cohost-gate-"));
    // Never the owner's key file, even when this file runs outside scripts/test-env.sh.
    process.env.COHOST_KEY_FILE = join(process.env.COHOST_DATA_DIR, "master.key");
    (await openStore({ notice: { isTTY: false, write: () => {}, warn: () => {} }, warn: () => {} })).close();
    assert.equal(await configRefusal(), undefined, "a store seeded from the shipped examples can be used");
    const damaged = mkdtempSync(join(tmpdir(), "cohost-gate-"));
    mkdirSync(join(damaged, "store"));
    writeFileSync(join(damaged, "store", "cohost.db"), "not a database at all, just text that is long enough to be read as a header");
    process.env.COHOST_DATA_DIR = damaged;
    assert.match((await configRefusal())!, /first: damaged\)/);
  } finally {
    if (saved === undefined) delete process.env.COHOST_DATA_DIR; else process.env.COHOST_DATA_DIR = saved;
    if (savedKey === undefined) delete process.env.COHOST_KEY_FILE; else process.env.COHOST_KEY_FILE = savedKey;
    if (savedTest === undefined) delete process.env.COHOST_TEST_ENV; else process.env.COHOST_TEST_ENV = savedTest;
  }
});

/** A wiring whose every factory records being used; only the config gate decides the outcome. */
function wiring(refusal: string | undefined) {
  const used: string[] = [];
  const err: string[] = [];
  const ok = async () => { used.push("runtime"); return { ok: true }; };
  const w: CliWiring = {
    configRefusal: async () => refusal,
    openBus: () => { used.push("bus"); return { publish: async () => "1", resetGroup: async () => {}, recentHealth: async () => [], recent: async () => [], stop: () => {} } as never; },
    buildRuntime: () => ({ name: "compose", start: ok, stop: ok, restart: ok, consolidate: ok, reembed: ok }) as never,
    buildStack: () => { used.push("stack"); return { launch: async () => ({ ok: true }), rebuild: async () => ({ ok: true }), stopAll: async () => ({ ok: true }), restartAll: async () => ({ ok: true, restarts: [] }), statusWithRestarts: async () => ({ docker: { ok: false, detail: "x" }, services: [] }) } as never; },
    redeliver: async () => { used.push("deliver"); return { delivered: [], failures: [] }; },
    lock: { tryAcquire: (): LockResult => { used.push("lock"); return { ok: true, release: () => {} }; } },
    out: () => {}, err: (l) => err.push(l), env: {},
  };
  return { w, used, err };
}

// @spec CTRL-CLI-018
test("launch, rebuild, start, restart, restart-all, deliver, consolidate and reembed print the refusal and exit 1 before the lock, the bus or Docker", async () => {
  for (const argv of [["launch"], ["rebuild"], ["start", "voice"], ["restart", "voice"], ["restart-all"], ["deliver"], ["consolidate"], ["reembed"]]) {
    const h = wiring("the settings store cannot be used (1 problem; first: llm.model): fix it");
    assert.equal(await executeCli(argv, h.w), 1, argv.join(" "));
    assert.deepEqual(h.used, [], argv.join(" "));
    assert.deepEqual(h.err, ["the settings store cannot be used (1 problem; first: llm.model): fix it"]);
  }
});

// @spec CTRL-CLI-018
test("stop, stop-all, status and latency are not gated, and a usable store lets a gated command run", async () => {
  for (const argv of [["stop", "voice"], ["stop-all"], ["latency"], ["status"]]) {
    const h = wiring("refused");
    assert.equal(await executeCli(argv, h.w), 0, argv.join(" "));
  }
  const h = wiring(undefined);
  assert.equal(await executeCli(["launch"], h.w), 0);
  assert.ok(h.used.includes("lock"));
  const bad = wiring("x");
  assert.equal(await executeCli(["launch", "extra"], bad.w), 2, "usage still comes first");
});

/** Runs `fn` with COHOST_TEST_ENV, COHOST_DATA_DIR and COHOST_KEY_FILE pointing at `data`, restoring them after. */
async function inStore<T>(data: string, fn: () => Promise<T>): Promise<T> {
  const saved = { dir: process.env.COHOST_DATA_DIR, key: process.env.COHOST_KEY_FILE, test: process.env.COHOST_TEST_ENV };
  process.env.COHOST_TEST_ENV = "1"; // COHOST_DATA_DIR counts only in the test environment
  process.env.COHOST_DATA_DIR = data;
  process.env.COHOST_KEY_FILE = join(data, "master.key");
  try {
    return await fn();
  } finally {
    if (saved.dir === undefined) delete process.env.COHOST_DATA_DIR; else process.env.COHOST_DATA_DIR = saved.dir;
    if (saved.key === undefined) delete process.env.COHOST_KEY_FILE; else process.env.COHOST_KEY_FILE = saved.key;
    if (saved.test === undefined) delete process.env.COHOST_TEST_ENV; else process.env.COHOST_TEST_ENV = saved.test;
  }
}

type Seen = { file: string; args: string[]; cwd?: string; isolation?: string; composeFile?: string };
function recordingExec(runtimes = '{"runc":{}}') {
  const calls: Seen[] = [];
  const exec: ExecFile = async (file, args, opts) => {
    calls.push({ file, args, cwd: opts.cwd, isolation: opts.env.COHOST_ISOLATION, composeFile: opts.env.COMPOSE_FILE });
    return { stdout: args[0] === "info" ? runtimes : "", stderr: "" };
  };
  return { exec, calls };
}

// @spec CTRL-GATE-002, CTRL-STACK-035
test("while the store is damaged a StackController still stops the stack, with every stack default: auto executable, GPU detection, every profile", async () => {
  const damaged = mkdtempSync(join(tmpdir(), "cohost-gate-stop-"));
  mkdirSync(join(damaged, "store"));
  writeFileSync(join(damaged, "store", "cohost.db"), "not a database at all, just text that is long enough to be read as a header");
  await inStore(damaged, async () => {
    assert.match((await configRefusal())!, /^the settings store cannot be used/, "the store really is damaged");
    const { exec, calls } = recordingExec('{"nvidia":{}}');
    const stack = new StackController({ exec, cwd: "/ws", gpu: new GpuState(), onPath: (n) => n === "docker", env: { COMPOSE_FILE: "docker-compose.yml:docker-compose.gpu.yml" } });
    assert.deepEqual(await stack.stopAll(), { ok: true });
    assert.deepEqual(calls, [
      { file: "docker", args: ["info", "--format", "{{json .Runtimes}}"], cwd: "/ws", isolation: undefined, composeFile: "docker-compose.yml:docker-compose.gpu.yml" },
      { file: "docker", args: [...BASE, "-f", "docker-compose.gpu.yml", ...OBSERVE.slice(BASE.length), "stop"], cwd: "/ws", isolation: "", composeFile: undefined },
    ]);
  });
});

// @spec CTRL-GATE-002, CTRL-STACK-035, CTRL-STACK-012
test("with a usable store an observe-scope command reads its stack section, and the read writes nothing", async () => {
  const data = mkdtempSync(join(tmpdir(), "cohost-gate-read-"));
  await inStore(data, async () => {
    const store = await openStore({ notice: { isTTY: false, write: () => {}, warn: () => {} }, warn: () => {} });
    assert.ok(store.setKey("stack", { gpu: "off", docker_bin: "docker.exe" }).ok);
    const revision = store.revision();
    store.close();
    const { exec, calls } = recordingExec();
    const stack = new StackController({ exec, cwd: "/ws", gpu: new GpuState(), onPath: () => true, env: {} });
    assert.deepEqual(await stack.stopAll(), { ok: true });
    assert.deepEqual(calls.map((c) => [c.file, ...c.args]), [["docker.exe", ...OBSERVE, "stop"]]);
    const after = await openStore({ notice: { isTTY: false, write: () => {}, warn: () => {} }, warn: () => {} });
    assert.equal(after.revision(), revision, "nothing was written");
    after.close();
    assert.equal(await storeStackSettings().then((s) => s?.docker_bin), "docker.exe");
  });
});

// @spec CTRL-CLI-020, CTRL-CLI-018
test("cohostctl compose: observe-scope subcommands are not gated; every other subcommand is gated as launch is; neither takes the lock nor opens the bus", async () => {
  for (const args of [["stop"], ["ps", "-a"], ["--ansi=never", "logs", "voice"], ["rm", "-f", "eyes"], ["down"]]) {
    const h = wiring("refused");
    const seen: unknown[] = [];
    h.w.compose = async (c) => { seen.push(c); return 0; };
    assert.equal(await executeCli(["compose", ...args], h.w), 0, args.join(" "));
    assert.deepEqual(seen, [{ args, scope: "observe" }]);
    assert.deepEqual(h.used, [], "no lock, bus, runtime use or stack");
  }
  for (const args of [["up", "-d"], ["--progress", "plain", "build"], ["run", "--rm", "tools"], ["--version"]]) {
    const h = wiring("refused");
    let ran = false;
    h.w.compose = async () => { ran = true; return 0; };
    assert.equal(await executeCli(["compose", ...args], h.w), 1, args.join(" "));
    assert.ok(!ran);
    assert.deepEqual(h.err, ["refused"]);
  }
  const h = wiring(undefined);
  h.w.compose = async (c) => (c.scope === "start" ? 7 : 0);
  assert.equal(await executeCli(["compose", "up", "-d"], h.w), 7, "the exit status passes through");
  assert.deepEqual(h.used, []);
  assert.equal(await executeCli(["compose"], wiring(undefined).w), 2, "compose needs arguments");
});

// @spec CTRL-CLI-020, CTRL-RUNTIME-014, CTRL-STACK-037
test("runCompose: the builder's prefix and the arguments verbatim, the terminal and no timeout; CONTROL_TOKEN and a .env refuse it before any Docker command", async () => {
  const root = mkdtempSync(join(tmpdir(), "cohost-compose-cli-"));
  const runs: { bin: string; args: string[]; env: NodeJS.ProcessEnv; cwd: string }[] = [];
  const run = async (bin: string, args: string[], opts: { env: NodeJS.ProcessEnv; cwd: string }) => { runs.push({ bin, args, ...opts }); return 3; };
  const { exec, calls } = recordingExec();
  const builder = new ComposeBuilder({ exec, cwd: root, env: { COMPOSE_PROFILES: "x", KEEP: "1" }, onPath: (n) => n === "docker", observeRead: noGpu });
  const cfg = ConfigSchema.parse(minimalSettings());
  const read = async () => ({ config: { ...cfg, vision: { ...cfg.vision, enabled: true }, stack: { gpu: "off" as const, images: { kokoro: "", speaches: "" }, docker_bin: "auto" as const } }, credentials: [] });
  const err: string[] = [];
  assert.equal(await runCompose({ args: ["up", "-d", "--wait"], scope: "start" }, { env: {}, err: (l) => err.push(l), root, run, builder, stackRead: read }), 3);
  assert.deepEqual(runs.map((r) => [r.bin, ...r.args]), [["docker", ...BASE, "--profile", "eyes", "up", "-d", "--wait"]]);
  assert.equal(runs[0]!.cwd, root);
  assert.equal(runs[0]!.env.COMPOSE_PROFILES, undefined);
  assert.equal(runs[0]!.env.KEEP, "1");
  assert.equal(await runCompose({ args: ["logs", "-f", "voice"], scope: "observe" }, { env: {}, err: (l) => err.push(l), root, run, builder, stackRead: async () => { throw new Error("not read"); } }), 3);
  assert.deepEqual(runs[1]!.args, [...OBSERVE, "logs", "-f", "voice"]);

  runs.length = 0;
  assert.equal(await runCompose({ args: ["ps"], scope: "observe" }, { env: { CONTROL_TOKEN: "x".repeat(40) }, err: (l) => err.push(l), root, run, builder }), 1);
  assert.match(err.at(-1)!, /CONTROL_TOKEN is set in the environment/);
  assert.ok(!err.at(-1)!.includes("x".repeat(40)), "the value is never printed");
  writeFileSync(join(root, ".env"), "A=1\n");
  assert.equal(await runCompose({ args: ["ps"], scope: "observe" }, { env: {}, err: (l) => err.push(l), root, run, builder }), 1);
  assert.equal(err.at(-1), `${join(root, ".env")} exists: cohost reads no .env and Compose would apply it; delete it`);
  assert.deepEqual(runs, []);
  assert.deepEqual(calls, [], "no Docker command ran");
});

// @spec CTRL-CLI-021, CTRL-CLI-012, CTRL-CLI-004
test("--advanced sets advanced on the ServiceController of start, stop and restart only; CONTROL_ADVANCED in the environment does not", async () => {
  const run = async (argv: string[], env: NodeJS.ProcessEnv = {}) => {
    const h = wiring(undefined);
    const done: string[] = [];
    const ok = async (id: string) => { done.push(id); return { ok: true }; };
    h.w.buildRuntime = () => ({ name: "compose", start: ok, stop: ok, restart: ok, consolidate: ok, reembed: ok }) as never;
    h.w.env = env;
    const code = await executeCli(argv, h.w);
    return { code, done, err: h.err };
  };
  const refused = await run(["stop", "redis"], { CONTROL_ADVANCED: "1" });
  assert.equal(refused.code, 1);
  assert.match(refused.err[0]!, /refused \(forbidden\): .*--advanced/);
  assert.deepEqual(refused.done, []);
  for (const argv of [["stop", "redis", "--advanced"], ["start", "postgres", "--advanced"], ["restart", "redis", "--advanced", "--mode", "fresh"]]) {
    const r = await run(argv);
    assert.equal(r.code, 0, argv.join(" "));
    assert.deepEqual(r.done, [argv[1]]);
  }
  for (const argv of [["restart-all", "--advanced"], ["launch", "--advanced"], ["status", "--advanced"], ["stop-all", "--advanced"], ["latency", "--advanced"]]) {
    assert.equal((await run(argv)).code, 2, argv.join(" "));
  }
});
