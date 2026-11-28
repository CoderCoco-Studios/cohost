import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { WS, noGpu, BASE, OBSERVE } from "./workspace.js";
import {
  StackController, ServiceController, stackState,
  type ExecFile, type ContainerStatus, type Runtime, type StackStatus, NO_PROVISION, noProvision, GpuState, STACK_DEFAULTS,
  type Provisioner, type StackSettings, ComposeBuilder, ComposeProvisioner, ComposeRuntime, builderDocker, type CredentialSource,
} from "../src/index.js";
import { ConfigSchema } from "@cohost/config";

/** The minimal settings, as parsed YAML. */
const MINIMAL: unknown = { cohost: { name: "Coco", streamer: "Chris" }, llm: { model: "m", embed_model: "e" }, vision: { model: "v", obs: {} }, chat: { twitch: {} }, brain: {}, voice: {}, avatar: { vtube_studio: {}, vmc: {} }, ears: {}, dashboard: {} };

type Call = { file: string; args: string[]; env: NodeJS.ProcessEnv; cwd?: string; timeoutMs?: number };

const ps = (rows: Array<Partial<{ Service: string; State: string; Health: string; ExitCode: number }>>) =>
  JSON.stringify(rows.map((r) => ({ Service: "x", State: "running", Health: "", ExitCode: 0, ...r })));
const ndjson = (rows: Array<Record<string, unknown>>) => rows.map((r) => JSON.stringify(r)).join("\n");

/** A scripted exec: `ps` answers come from `psAnswers` (the last repeats); a fake clock advances only through sleep. */
function harness(o: { psAnswers?: Array<string | Error>; upFail?: string; stopFail?: string; rmFail?: string; provision?: Provisioner } = {}) {
  const calls: Call[] = [];
  const phases: Array<[string, string]> = [];
  const sleeps: number[] = [];
  let t = 0;
  let psN = 0;
  const exec: ExecFile = async (file, args, opts) => {
    calls.push({ file, args, env: opts.env, cwd: opts.cwd, timeoutMs: opts.timeoutMs });
    if (args.includes("ps")) {
      const a = o.psAnswers ?? [ps([])];
      const v = a[Math.min(psN++, a.length - 1)]!;
      if (v instanceof Error) throw v;
      return { stdout: v, stderr: "" };
    }
    if (args.includes("up") && o.upFail) {
      // Compose prints its failure as text when it is not a build error (a pull, a daemon refusal).
      opts.onOutput?.(`${o.upFail} \n`, "stderr");
      throw Object.assign(new Error("exit 1"), { stderr: ` ${o.upFail} \n` });
    }
    if (args.includes("stop") && !args.includes("rm") && o.stopFail) throw Object.assign(new Error("exit 1"), { stderr: o.stopFail });
    if (args.includes("rm") && o.rmFail) throw Object.assign(new Error("exit 1"), { stderr: `${o.rmFail}\n`, stdout: "" });
    return { stdout: "", stderr: "" };
  };
  const cwd = mkdtempSync(join(tmpdir(), "cohost-stack-")); // a writable workspace: data/logs goes under it
  const stack = new StackController({ observeRead: noGpu, provision: o.provision ?? NO_PROVISION,
    exec, cwd, env: { BASE: "1" }, onPath: (n) => n === "docker",
    onPhase: (k, p) => phases.push([k, p]),
    now: () => t, sleep: async (ms) => { sleeps.push(ms); t += ms; },
  });
  return { stack, calls, phases, sleeps, now: () => t, cwd };
}

const daemonDown = () => Object.assign(new Error("exit 1"), { stderr: "daemon gone" });

const ready = [
  { Service: "redis", State: "running", Health: "healthy" },
  { Service: "ollama", State: "running", Health: "" },
  { Service: "models", State: "exited", ExitCode: 0 },
];

// @spec CTRL-STACK-001, CTRL-STACK-008
test("status: fixed argv, 10 s timeout, workspace cwd, base env; parses a JSON array", async () => {
  const h = harness({ psAnswers: [ps([{ Service: "redis", State: "running", Health: "healthy" }, { Service: "models", State: "exited", ExitCode: 3 }])] });
  const s = await h.stack.status();
  assert.deepEqual(s, { docker: { ok: true }, services: [
    { service: "redis", status: "running", health: "healthy" },
    { service: "models", status: "exited", exitCode: 3 },
  ] });
  assert.deepEqual(h.calls, [{ file: "docker", args: [...OBSERVE, "ps", "--all", "--format", "json"], env: { BASE: "1", COHOST_ISOLATION: "", KOKORO_IMAGE: "", SPEACHES_IMAGE: "" }, cwd: h.cwd, timeoutMs: 10_000 }]);
});

// @spec CTRL-STACK-008
test("status: accepts one JSON object per line and an empty project", async () => {
  const lines = ndjson([{ Service: "a", State: "running", Health: "" }, { Service: "b", State: "exited", ExitCode: 1 }]);
  const s = await harness({ psAnswers: [lines] }).stack.status();
  assert.deepEqual(s.services.map((c) => c.service), ["a", "b"]);
  assert.deepEqual(await harness({ psAnswers: [""] }).stack.status(), { docker: { ok: true }, services: [] });
  assert.deepEqual(await harness({ psAnswers: ["[]"] }).stack.status(), { docker: { ok: true }, services: [] });
});

// @spec CTRL-STACK-008
test("status: a failing command, a timeout or unparsable output is docker unavailable and never throws", async () => {
  const fail = Object.assign(new Error("exit 1"), { stderr: "Cannot connect to the Docker daemon" });
  assert.deepEqual(await harness({ psAnswers: [fail] }).stack.status(), { docker: { ok: false, detail: "Cannot connect to the Docker daemon" }, services: [] });
  const b = await harness({ psAnswers: [new Error("timed out")] }).stack.status();
  assert.deepEqual([b.docker.ok, b.docker.detail], [false, "timed out"]);
  assert.equal((await harness({ psAnswers: ["not json"] }).stack.status()).docker.ok, false);
  const d = await harness({ psAnswers: [Object.assign(new Error("x"), { stderr: "y".repeat(900) })] }).stack.status();
  assert.equal(d.docker.detail!.length, 500);
});

// @spec CTRL-STACK-002, CTRL-STACK-032
test("launch: reports compose-build, runs --progress json up -d --build --remove-orphans in start scope with a 30 minute timeout, then waits", async () => {
  const h = harness({ psAnswers: [ps(ready)] });
  assert.equal((await h.stack.launch()).ok, true);
  assert.deepEqual(h.calls[1], { file: "docker", args: [...BASE, "--progress", "json", "up", "-d", "--build", "--remove-orphans"], env: { BASE: "1", COHOST_ISOLATION: "", KOKORO_IMAGE: "", SPEACHES_IMAGE: "" }, cwd: h.cwd, timeoutMs: 30 * 60_000 });
  assert.deepEqual(h.phases, [["launch", "compose-build"], ["launch", "waiting"]]);
});

// @spec CTRL-STACK-002
test("launch: a failing up resolves ok:false with its last text line, cut to 500, and never polls", async () => {
  const h = harness({ upFail: "pull access denied" });
  assert.deepEqual(await h.stack.launch(), { ok: false, detail: "pull access denied" });
  assert.deepEqual(h.calls.map((c) => c.args.includes("up") ? "up" : c.args.includes("ps") ? "ps" : "?"), ["ps", "up"], "the probe before up, no poll after it");
  assert.deepEqual(h.phases, [["launch", "compose-build"]]);
  assert.equal((await harness({ upFail: "z".repeat(900) }).stack.launch()).detail!.length, 500);
});

// @spec CTRL-STACK-003
test("launch: polls every 2000 ms until every long-running container is running and healthy or has no healthcheck", async () => {
  const starting = ps([{ Service: "redis", State: "running", Health: "starting" }, { Service: "ollama", State: "running" }]);
  const h = harness({ psAnswers: [ps([]), starting, starting, ps(ready)] });
  const r = await h.stack.launch();
  assert.equal(r.ok, true);
  assert.deepEqual(h.sleeps, [2000, 2000]);
  assert.deepEqual(r.services, [
    { service: "redis", status: "running", health: "healthy" },
    { service: "ollama", status: "running" },
    { service: "models", status: "exited", exitCode: 0 },
  ]);
});

// @spec CTRL-STACK-003
test("launch: the one-shots models and consolidate are not waited for", async () => {
  const h = harness({ psAnswers: [ps([{ Service: "redis", State: "running", Health: "healthy" }, { Service: "models", State: "running" }, { Service: "consolidate", State: "created" }])] });
  assert.equal((await h.stack.launch()).ok, true);
  assert.deepEqual(h.sleeps, []);
});

// @spec CTRL-STACK-004
test("launch: not ready 180 s after up fails naming each container with status and health, and stops nothing", async () => {
  const bad = ps([{ Service: "redis", State: "running", Health: "healthy" }, { Service: "cortex", State: "running", Health: "starting" }, { Service: "tts", State: "restarting" }]);
  const h = harness({ psAnswers: [bad] });
  const r = await h.stack.launch();
  assert.equal(r.ok, false);
  assert.match(r.detail!, /cortex \(running, starting\)/);
  assert.match(r.detail!, /tts \(restarting\)/);
  assert.doesNotMatch(r.detail!, /redis/);
  assert.equal(r.services!.length, 3);
  assert.ok(h.now() >= 180_000 && h.now() < 190_000);
  assert.ok(h.calls.every((c) => !c.args.some((a) => ["stop", "down", "rm", "restart"].includes(a))));
});

// @spec CTRL-STACK-004
test("launch: docker becoming unavailable while waiting fails with the probe's detail", async () => {
  const h = harness({ psAnswers: [ps([{ Service: "redis", State: "running", Health: "starting" }]), daemonDown()] });
  const r = await h.stack.launch();
  assert.equal(r.ok, false);
  assert.match(r.detail!, /daemon gone/);
});

// @spec CTRL-STACK-005
test("launch: a one-shot that exited non-zero is appended to detail, ok unchanged", async () => {
  const rows = ps([{ Service: "redis", State: "running", Health: "healthy" }, { Service: "models", State: "exited", ExitCode: 2 }]);
  const r = await harness({ psAnswers: [rows] }).stack.launch();
  assert.deepEqual([r.ok, r.detail], [true, "models exited 2"]);
  const slow = ps([{ Service: "cortex", State: "running", Health: "starting" }, { Service: "models", State: "exited", ExitCode: 1 }]);
  const f = await harness({ psAnswers: [slow] }).stack.launch();
  assert.equal(f.ok, false);
  assert.match(f.detail!, /cortex \(running, starting\).*models exited 1/);
});

// @spec CTRL-STACK-006
test("stopAll: reports stopping, runs docker compose stop with 300 s, never down", async () => {
  const h = harness();
  assert.deepEqual(await h.stack.stopAll(), { ok: true });
  assert.deepEqual(h.calls, [{ file: "docker", args: [...OBSERVE, "stop"], env: { BASE: "1", COHOST_ISOLATION: "", KOKORO_IMAGE: "", SPEACHES_IMAGE: "" }, cwd: h.cwd, timeoutMs: 300_000 }]);
  assert.deepEqual(h.phases, [["stop", "stopping"]]);
  assert.deepEqual(await harness({ stopFail: "boom" }).stack.stopAll(), { ok: false, detail: "boom" });
});

function ctl() {
  const log: string[] = [];
  const runtime: Runtime = {
    name: "compose",
    async start(id) { log.push(`start ${id}`); return id === "voice" ? { ok: false, detail: "boom" } : { ok: true }; },
    async stop(id) { log.push(`stop ${id}`); return { ok: true }; },
    async restart(id) { log.push(`restart ${id}`); return { ok: true }; },
  };
  const controller = new ServiceController({ runtime, groups: { resetGroup: async (g) => { log.push(`reset ${g}`); } }, by: "cohostctl" });
  return { log, controller };
}

// @spec CTRL-STACK-007, CTRL-STACK-010
test("restartAll: restarts running application units in manifest order, default mode, never infra or compose-only", async () => {
  const rows = ps([
    { Service: "redis", State: "running" }, { Service: "ollama", State: "running" },
    { Service: "cortex", State: "running" }, { Service: "chat", State: "running" },
    { Service: "memory", State: "exited" }, { Service: "ears", State: "running" },
  ]);
  const h = harness({ psAnswers: [rows] });
  const { controller, log } = ctl();
  const r = await h.stack.restartAll(controller);
  assert.deepEqual(log, ["stop chat", "reset chat", "start chat", "stop cortex", "reset cortex", "start cortex", "stop ears", "reset ears", "start ears"]);
  assert.equal(r.ok, true);
  assert.deepEqual(h.phases, [["restart", "restarting chat"], ["restart", "restarting cortex"], ["restart", "restarting ears"]]);
  assert.deepEqual(r.restarts!.map((x) => [x.id, x.ok]), [["chat", true], ["cortex", true], ["ears", true]]);
});

// @spec CTRL-STACK-007
test("restartAll: continues after a failure, ok only when all succeeded, detail names each failure", async () => {
  const rows = ps([{ Service: "memory", State: "running" }, { Service: "voice", State: "running" }, { Service: "avatar", State: "running" }]);
  const { controller, log } = ctl();
  const r = await harness({ psAnswers: [rows] }).stack.restartAll(controller);
  assert.equal(r.ok, false);
  assert.match(r.detail!, /voice: boom/);
  assert.deepEqual(log, ["restart memory", "stop voice", "reset voice", "start voice", "stop avatar", "reset avatar", "start avatar"]);
  assert.deepEqual(r.restarts!.map((x) => [x.id, x.ok]), [["memory", true], ["voice", false], ["avatar", true]]);
});

// @spec CTRL-STACK-007
test("restartAll: none running is ok:false 'no application service is running'", async () => {
  const { controller, log } = ctl();
  const r = await harness({ psAnswers: [ps([{ Service: "redis", State: "running" }])] }).stack.restartAll(controller);
  assert.deepEqual([r.ok, r.detail], [false, "no application service is running"]);
  assert.deepEqual(log, []);
});

// @spec CTRL-STACK-007
test("restartAll: docker unavailable is ok:false with the probe's detail", async () => {
  const { controller } = ctl();
  const r = await harness({ psAnswers: [daemonDown()] }).stack.restartAll(controller);
  assert.deepEqual([r.ok, r.detail], [false, "daemon gone"]);
});

// @spec CTRL-STACK-009
test("consolidate: runs the fixed one-shot through the compose runtime with the running phase", async () => {
  const h = harness();
  assert.equal((await h.stack.consolidate()).ok, true);
  assert.deepEqual(h.calls[0]!.args.filter((a) => !a.startsWith("cohost-consolidate-")), [...BASE, "--profile", "maintenance", "run", "-d", "--rm", "--name", "consolidate"]);
  assert.equal(h.calls.find((c) => c.args[0] === "wait")!.timeoutMs, 30 * 60_000);
  assert.deepEqual(h.phases, [["consolidate", "running"]]);
});

// @spec CTRL-STACK-012
test("stack: the executable is stack.docker_bin, else docker, else docker.exe; none found names the executable and the setting", async () => {
  const mk = (settings: StackSettings | undefined, onPath: (n: string) => boolean) => {
    const calls: Call[] = [];
    const exec: ExecFile = async (file, args, opts) => { calls.push({ file, args, env: opts.env }); return { stdout: "[]", stderr: "" }; };
    return { calls, stack: new StackController({ observeRead: async () => settings, gpu: new GpuState({ docker: false, "docker.exe": false }), provision: noProvision({ ...(settings ? { stack: settings } : {}) }), exec, env: {}, onPath, cwd: WS }) };
  };
  const a = mk({ ...STACK_DEFAULTS, gpu: "off", docker_bin: "docker.exe" }, () => true);
  await a.stack.status();
  assert.equal(a.calls[0]!.file, "docker.exe");
  const b = mk(undefined, () => true);
  await b.stack.status();
  assert.equal(b.calls[0]!.file, "docker", "an unusable store: auto");
  const c = mk({ ...STACK_DEFAULTS, gpu: "off" }, (n) => n === "docker.exe");
  await c.stack.status();
  assert.deepEqual([c.calls[0]!.file, ...c.calls[0]!.args], ["docker.exe", ...OBSERVE, "ps", "--all", "--format", "json"]);
  const none = mk({ ...STACK_DEFAULTS, gpu: "off" }, () => false);
  const s = await none.stack.status();
  assert.equal(s.docker.ok, false);
  assert.match(s.docker.detail!, /docker\.exe.*stack\.docker_bin/);
  for (const r of [await none.stack.launch(), await none.stack.stopAll(), await none.stack.consolidate()]) {
    assert.equal(r.ok, false);
    assert.match(r.detail!, /stack\.docker_bin/);
  }
  assert.equal(none.calls.length, 0);
});

// @spec CTRL-STACK-011
test("stackState: precedence docker-unavailable, stopping, starting, down, up, starting, degraded", () => {
  const st = (services: ContainerStatus[], docker: StackStatus["docker"] = { ok: true }): StackStatus => ({ docker, services });
  const run = (service: string, health?: string): ContainerStatus => ({ service, status: "running", ...(health ? { health } : {}) });
  const exited = (service: string, exitCode = 0): ContainerStatus => ({ service, status: "exited", exitCode });
  assert.equal(stackState(st([], { ok: false, detail: "x" }), "stop"), "docker-unavailable");
  assert.equal(stackState(st([run("redis", "healthy")]), "stop"), "stopping");
  assert.equal(stackState(st([run("redis", "healthy")]), "launch"), "starting");
  assert.equal(stackState(st([]), "launch"), "starting");
  assert.equal(stackState(st([]), undefined), "down");
  assert.equal(stackState(st([exited("redis"), run("models")]), undefined), "down");
  assert.equal(stackState(st([run("redis", "healthy"), run("ollama"), exited("models", 1)]), undefined), "up");
  assert.equal(stackState(st([run("redis", "healthy"), run("cortex", "starting")]), undefined), "starting");
  assert.equal(stackState(st([run("redis", "healthy"), exited("cortex", 1)]), undefined), "degraded");
  assert.equal(stackState(st([run("redis", "healthy"), { service: "tts", status: "restarting" }]), undefined), "degraded");
  assert.equal(stackState(st([run("redis", "unhealthy")]), undefined), "degraded");
  assert.equal(stackState(st([run("cortex", "starting"), exited("tts", 1)]), undefined), "degraded");
});

// @spec CTRL-STACK-017, CTRL-STACK-036
test("every docker compose call sets COHOST_ISOLATION to the empty string and removes COMPOSE_*, whatever the process environment holds; WSLENV forwards the builder's names for docker.exe", async () => {
  for (const bin of ["docker", "docker.exe"] as const) {
    const calls: Call[] = [];
    const exec: ExecFile = async (file, args, opts) => { calls.push({ file, args, env: opts.env }); return { stdout: args.includes("ps") ? ps([{ Service: "eyes" }]) : "", stderr: "" }; };
    const settings: StackSettings = { ...STACK_DEFAULTS, gpu: "off", docker_bin: bin };
    const stack = new StackController({ observeRead: async () => settings, provision: noProvision({ stack: settings }),
      exec, cwd: WS, env: { COHOST_ISOLATION: '{"AVATAR_DRIVER":"null"}', WSLENV: "PATH/l:COMPOSE_FILE", COMPOSE_FILE: "x.yml", COMPOSE_PROJECT_NAME: "p" }, onPath: (n) => n === bin,
      now: () => 0, sleep: async () => {},
    });
    await stack.status();
    await stack.statusWithRestarts();
    await stack.launch();
    await stack.stopAll();
    const compose = calls.filter((c) => c.args[0] === "compose");
    assert.deepEqual(new Set(compose.map((c) => c.args.find((a) => ["ps", "rm", "up", "stop"].includes(a)))), new Set(["ps", "rm", "up", "stop"]), "ps, rm, up and stop all ran");
    for (const c of compose) {
      assert.equal(c.env.COHOST_ISOLATION, "", `${c.args.join(" ")} on ${bin}`);
      assert.ok(!Object.keys(c.env).some((k) => k.startsWith("COMPOSE_")), "no COMPOSE_* variable");
      if (bin === "docker.exe") assert.equal(c.env.WSLENV, "PATH/l:COHOST_ISOLATION:KOKORO_IMAGE:SPEACHES_IMAGE");
      else assert.equal(c.env.WSLENV, "PATH/l", "no COMPOSE_* entry in WSLENV either");
    }
  }
});

// @spec CTRL-STACK-018, CTRL-STACK-032
test("launch: an engine server the settings derive on starts through its profile flag in the one up; the variable COMPOSE_PROFILES changes nothing", async () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-stack-")); // data/logs goes under the workspace root, so a writable one
  for (const ambient of [undefined, "pocket", "eyes,ears,mouth,discord,pocket,nemotron,kyutai"]) {
    const calls: Call[] = [];
    const exec: ExecFile = async (file, args, opts) => { calls.push({ file, args, env: opts.env, cwd: opts.cwd, timeoutMs: opts.timeoutMs }); return { stdout: args.includes("ps") ? ps(ready) : "", stderr: "" }; };
    const env: NodeJS.ProcessEnv = { BASE: "1", ...(ambient ? { COMPOSE_PROFILES: ambient } : {}) };
    const provision = noProvision({ derivation: [{ service: "ears", on: true }, { service: "tts-pocket", on: true }, { service: "stt-nemotron", on: true }, { service: "stt-kyutai", on: false, reason: "ears.stt_engine is nemotron, not kyutai" }] });
    const stack = new StackController({ observeRead: noGpu, provision, exec, cwd: dir, env, onPath: (n) => n === "docker", now: () => 0, sleep: async () => {} });
    assert.equal((await stack.launch()).ok, true);
    const up = calls.find((c) => c.args.includes("up"))!;
    assert.deepEqual([up.file, ...up.args], ["docker", ...BASE, "--profile", "ears", "--profile", "pocket", "--profile", "nemotron", "--progress", "json", "up", "-d", "--build", "--remove-orphans"], `COMPOSE_PROFILES=${ambient}`);
    assert.equal(up.env.COMPOSE_PROFILES, undefined);
  }
  rmSync(dir, { recursive: true, force: true });
});

const offEngines = noProvision({ derivation: [
  { service: "eyes", on: false, reason: "vision.enabled is false" }, { service: "ears", on: true },
  { service: "tts-pocket", on: false, reason: "voice.engine is kokoro, not pocket" }, { service: "stt-kyutai", on: false, reason: "x" },
] });

// @spec CTRL-STACK-034, CTRL-STACK-018
test("launch: before up, the containers of the optional services derived off are removed (rm --stop --force in manifest order, observe scope, 120 s), phase removing", async () => {
  const present = ps([{ Service: "redis", State: "running", Health: "healthy" }, { Service: "tts-pocket", State: "running" }, { Service: "eyes", State: "exited" }, { Service: "ears", State: "running" }]);
  const h = harness({ psAnswers: [present, ps(ready)], provision: offEngines });
  assert.equal((await h.stack.launch()).ok, true);
  const kinds = h.calls.map((c) => (c.args.includes("rm") ? "rm" : c.args.includes("up") ? "up" : "ps"));
  assert.deepEqual(kinds.slice(0, 3), ["ps", "rm", "up"]);
  const rm = h.calls[1]!;
  assert.deepEqual(rm.args, [...OBSERVE, "rm", "--stop", "--force", "eyes", "tts-pocket"]);
  assert.equal(rm.timeoutMs, 120_000);
  assert.deepEqual(h.phases.map(([, p]) => p), ["removing", "compose-build", "waiting"]);
  const none = harness({ psAnswers: [ps(ready)], provision: offEngines });
  assert.equal((await none.stack.launch()).ok, true);
  assert.ok(!none.calls.some((c) => c.args.includes("rm")), "nothing to remove: no rm and no removing phase");
  assert.ok(!none.phases.some(([, p]) => p === "removing"));
});

// @spec CTRL-STACK-034
test("launch: a failed removal, or a probe that finds Docker unavailable, fails the launch naming the services, runs no up and delivers nothing", async () => {
  let delivered = 0;
  const provision: Provisioner = { before: async () => { const b = await offEngines.before(); return b.ok ? { ...b, after: async () => { delivered++; return { ok: true }; } } : b; } };
  const present = ps([{ Service: "eyes", State: "running" }]);
  const h = harness({ psAnswers: [present], rmFail: "some line\nError response from daemon: busy", provision });
  const r = await h.stack.launch();
  assert.equal(r.ok, false);
  assert.match(r.detail!, /eyes/);
  assert.match(r.detail!, /Error response from daemon: busy/);
  assert.ok(!h.calls.some((c) => c.args.includes("up")));
  const down = harness({ psAnswers: [daemonDown()], provision });
  const d = await down.stack.launch();
  assert.equal(d.ok, false);
  assert.match(d.detail!, /daemon gone/);
  assert.match(d.detail!, /eyes, tts-pocket, stt-kyutai/);
  assert.ok(!down.calls.some((c) => c.args.includes("up")));
  assert.equal(delivered, 0);
});

// @spec CTRL-STACK-033
test("launch and rebuild detect the GPU again under auto; other commands reuse the last result", async () => {
  const calls: Call[] = [];
  let nvidia = true;
  const exec: ExecFile = async (file, args, opts) => {
    calls.push({ file, args, env: opts.env });
    if (args[0] === "info") return { stdout: nvidia ? '{"nvidia":{}}' : "{}", stderr: "" };
    return { stdout: args.includes("ps") ? ps(ready) : "", stderr: "" };
  };
  const auto = async (): Promise<StackSettings> => STACK_DEFAULTS;
  const stack = new StackController({ observeRead: auto, gpu: new GpuState(), provision: noProvision({ stack: STACK_DEFAULTS }), exec, cwd: mkdtempSync(join(tmpdir(), "cohost-gpu-")), env: {}, onPath: (n) => n === "docker", now: () => 0, sleep: async () => {} });
  await stack.status();
  await stack.status();
  assert.equal(calls.filter((c) => c.args[0] === "info").length, 1, "detected once, then reused");
  nvidia = false;
  await stack.launch();
  assert.equal(calls.filter((c) => c.args[0] === "info").length, 2, "a launch detects again");
  const up = calls.find((c) => c.args.includes("up"))!;
  assert.ok(!up.args.includes("docker-compose.gpu.yml"), "the launch uses its fresh detection");
  nvidia = true;
  await stack.rebuild();
  assert.equal(calls.filter((c) => c.args[0] === "info").length, 3, "a rebuild detects again");
  assert.ok(calls.filter((c) => c.args.includes("up")).at(-1)!.args.includes("docker-compose.gpu.yml"));
});

// @spec CTRL-STACK-037
test("a .env at the workspace root: the status probe is Docker unavailable and every action fails with exactly the detail, running nothing", async () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-dotenv-"));
  writeFileSync(join(dir, ".env"), "COMPOSE_PROFILES=eyes\n");
  const calls: Call[] = [];
  let projected = 0;
  const exec: ExecFile = async (file, args, opts) => { calls.push({ file, args, env: opts.env }); return { stdout: "[]", stderr: "" }; };
  const source: CredentialSource = { project: async () => { projected++; return { config: ConfigSchema.parse(MINIMAL), credentials: [] }; }, message: async () => undefined, pocketToken: async () => "" };
  const builder = new ComposeBuilder({ exec, cwd: dir, env: {}, onPath: () => true, observeRead: noGpu });
  const provision = new ComposeProvisioner({ root: dir, docker: builderDocker(exec, builder, dir), env: {}, source });
  const stack = new StackController({ observeRead: noGpu, provision, exec, cwd: dir, env: {}, onPath: () => true, now: () => 0, sleep: async () => {} });
  const runtime = new ComposeRuntime({ observeRead: noGpu, provision, exec, cwd: dir, env: {}, onPath: () => true });
  const detail = `${join(dir, ".env")} exists: cohost reads no .env and Compose would apply it; delete it`;
  assert.deepEqual(await stack.status(), { docker: { ok: false, detail }, services: [] });
  for (const r of [
    await stack.launch(), await stack.rebuild(), await stack.stopAll(), await stack.consolidate(),
    await runtime.start("cortex"), await runtime.restart("cortex"), await runtime.restart("cortex", { env: { LLM_PROVIDER: "mock" } }), await runtime.stop("cortex"), await runtime.reembed(),
  ]) assert.deepEqual(r, { ok: false, detail });
  assert.deepEqual(calls, []);
  assert.equal(projected, 0, "nothing is projected either");
  rmSync(dir, { recursive: true, force: true });
});
