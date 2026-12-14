// The baseline harness (deployment DEPLOY-TOOL-030): `scripts/dev/perf-baseline.sh` run in a throwaway checkout whose `docker`, `curl`,
// `sleep`, `mise`, `nvidia-smi` and `target/release/cohost` are stand-ins that record what they were asked, so no container, no app and no
// network is used.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { readRepo, repoRoot, task } from "./helpers/mise.js";

const LINES = ["speech path", "stage        n     p50     p95", "stt          1     400     400", "", "vision path", "latency: no vision-path samples in the last 5000 events"];
const BASE = "http://127.0.0.1:39117";

interface Rig { dir: string; run(args?: string[]): { status: number | null; out: string; err: string }; log(name: string): string[]; set(name: string, text: string): void }

/** A checkout holding the script alone, with the stand-ins first on `PATH`. `store` makes the settings store's file exist. */
function rig(t: { after(fn: () => void): void }, o: { store: boolean; app?: "runs" | "exits" }): Rig {
  const dir = mkdtempSync(join(tmpdir(), "cohost-perf-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  for (const d of ["scripts/dev", "bin", "target/release", "answers", "logs"]) mkdirSync(join(dir, d), { recursive: true });
  cpSync(join(repoRoot, "scripts/dev/perf-baseline.sh"), join(dir, "scripts/dev/perf-baseline.sh"));
  cpSync(join(repoRoot, "package.json"), join(dir, "package.json"));
  // HOME is the rig's directory, so the user's data folder is .local/share/cohost under it.
  const store = join(dir, ".local/share/cohost/store");
  if (o.store) { mkdirSync(store, { recursive: true }); writeFileSync(join(store, "cohost.db"), "x"); }
  const exe = (path: string, text: string) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, text); chmodSync(path, 0o755); };
  const logTo = (name: string) => `printf '%s\\n' "$*" >> "${dir}/logs/${name}"`;
  const started = `printf 'started%s\\n' "$*" >> "${dir}/logs/app"`;
  exe(join(bin, "docker"), `#!/usr/bin/env bash\n${logTo("docker")}\nexit 0\n`);
  exe(join(bin, "mise"), `#!/usr/bin/env bash\n${logTo("mise")}\nexit 0\n`);
  exe(join(bin, "sleep"), "#!/usr/bin/env bash\nexit 0\n");
  exe(join(bin, "nvidia-smi"), "#!/usr/bin/env bash\nexit 1\n");
  // `curl`: the answer file of the URL's path (the app's routes by name, the speech servers by port), written to `-o` when given.
  exe(join(bin, "curl"), `#!/usr/bin/env bash
${logTo("curl")}
out=""; url=""
while [ $# -gt 0 ]; do case "$1" in -o) out="$2"; shift 2 ;; -H|-d) shift 2 ;; -*) shift ;; *) url="$1"; shift ;; esac; done
case "$url" in
  ${BASE}/health) name=health ;; ${BASE}/setup) name=setup ;; ${BASE}/config/ears) name=ears ;; "${BASE}/latency?count=5000") name=latency ;;
  localhost:8000/*) name=stt ;; localhost:8880/*) name=tts ;; *) exit 7 ;;
esac
[ -f "${dir}/answers/$name" ] || exit 22
if [ -n "$out" ]; then cp "${dir}/answers/$name" "$out"; else cat "${dir}/answers/$name"; fi
`);
  // The app: prints its address as the app does and runs until it is told to stop, which it records.
  exe(join(dir, "target/release/cohost"), o.app === "exits"
    ? `#!/usr/bin/env bash\n${started}\necho "asked the running app to raise its window"\nexit 0\n`
    : `#!/usr/bin/env bash\n${started}\nprintf '%s %s\\n' "\${COHOST_ISOLATION-unset}" "\${COHOST_APP_ROOT-none}" >> "${dir}/logs/app-env"\ntrap 'echo stopped >> "${dir}/logs/app-stopped"; exit 0' TERM\necho '{"level":30,"msg":"dashboard online: ${BASE} (full surface), LAN listener (sink) on port 3001"}'\nwhile :; do /bin/sleep 0.05; done\n`);
  const set = (name: string, text: string) => writeFileSync(join(dir, "answers", name), text);
  set("health", "ok");
  set("setup", JSON.stringify({ active: false }));
  set("ears", JSON.stringify({ section: "ears", etag: "1", keys: { stt_model: { value: "Systran/faster-whisper-tiny" } } }));
  set("latency", JSON.stringify({ count: 5000, lines: LINES }));
  set("stt", "{}");
  set("tts", "RIFF");
  return {
    dir, set,
    run: (args = []) => {
      const env: NodeJS.ProcessEnv = { PATH: `${bin}:${process.env.PATH ?? ""}`, HOME: dir, COMPOSE_FILE: "elsewhere.yml" };
      const r = spawnSync("bash", [join(dir, "scripts/dev/perf-baseline.sh"), ...args], { env, encoding: "utf8", timeout: 60_000 });
      return { status: r.status, out: r.stdout, err: r.stderr };
    },
    log: (name) => (existsSync(join(dir, "logs", name)) ? readFileSync(join(dir, "logs", name), "utf8").split("\n").filter((l) => l !== "") : []),
  };
}

// @spec DEPLOY-TOOL-030
test("perf:baseline builds the app's windowless build and then runs the script, which gets the task's arguments", () => {
  assert.deepEqual(task("perf:baseline").run, ["cargo build --release -p cohost-desktop", "scripts/dev/perf-baseline.sh"]);
  assert.deepEqual([...task("perf:baseline").depends].toSorted(), ["build", "doctor:docker"]);
  const s = readRepo("scripts/dev/perf-baseline.sh");
  // No task but `perf:connector` is run, and nothing of the control plane's command line is named.
  assert.deepEqual([...s.matchAll(/mise run (?:-q )?([\w:-]+)/g)].map((m) => m[1]).filter((n) => n !== "perf:connector" && n !== "perf:baseline" && n !== "app"), []);
  assert.doesNotMatch(s, /cohostctl|config:get/);
});

// @spec DEPLOY-TOOL-030
test("with no settings store in the data directory the script stops before a container or the app is started", (t) => {
  const r = rig(t, { store: false });
  const out = r.run(["--runs", "1"]);
  assert.equal(out.status, 1);
  assert.match(out.err, /mise run app/);
  assert.match(out.err, /first-run setup/);
  assert.deepEqual(r.log("docker"), []);
  assert.deepEqual(r.log("app"), []);
  assert.ok(!existsSync(join(r.dir, "data")), "no data directory was made");
});

// @spec DEPLOY-TOOL-030, CTRL-LAT-031
test("the script starts the stack with plain compose, starts the app, reads the model and each report from it, and stops the app", (t) => {
  const r = rig(t, { store: true });
  const out = r.run(["--runs", "1"]);
  assert.equal(out.status, 0, out.err);
  const docker = r.log("docker");
  assert.equal(docker[0], "compose -f docker-compose.yml -f docker-compose.build.yml --profile ears --profile mouth up -d --build");
  // The app was started once, with no argument, without the presets the containers get, and with the checkout as its root.
  assert.deepEqual(r.log("app"), ["started"]);
  assert.deepEqual(r.log("app-env"), [`unset ${r.dir}`]);
  const curl = r.log("curl");
  const at = (needle: string) => curl.findIndex((l) => l.includes(needle));
  assert.ok(at(`${BASE}/health`) >= 0 && at(`${BASE}/setup`) > at(`${BASE}/health`), curl.join("\n"));
  assert.ok(at(`${BASE}/config/ears`) >= 0);
  assert.ok(curl.some((l) => l.includes("localhost:8000/v1/models/Systran/faster-whisper-tiny")), "the model is the app's ears.stt_model");
  assert.equal(curl.filter((l) => l.includes(`${BASE}/latency?count=5000`)).length, 2, "after the cold run and after the warm runs");
  assert.ok(curl.every((l) => !/authorization|bearer/i.test(l)), "no token is sent");
  // Each entry of `lines` is printed unchanged, once per report.
  const printed = out.out.split("\n");
  const first = printed.indexOf("speech path");
  assert.deepEqual(printed.slice(first, first + LINES.length), LINES);
  assert.equal(printed.filter((l) => l === LINES[1]).length, 2);
  assert.deepEqual(r.log("app-stopped"), ["stopped"], "the app it started is stopped at the end");
  assert.deepEqual(r.log("mise"), [], "http mode runs no task");
});

// @spec DEPLOY-TOOL-030, CTRL-LAT-030
test("connector mode runs perf:connector and no other task", (t) => {
  const r = rig(t, { store: true });
  const out = r.run(["--runs", "1", "--mode", "connector"]);
  assert.equal(out.status, 0, out.err);
  const mise = r.log("mise");
  assert.equal(mise.length, 2);
  assert.ok(mise.every((l) => /^run -q perf:connector \S+clip\.wav$/.test(l)), mise.join("\n"));
});

// @spec DEPLOY-TOOL-030
test("an app in setup mode is stopped and the script stops with the first-run setup message", (t) => {
  const r = rig(t, { store: true });
  r.set("setup", JSON.stringify({ active: true, step: "token" }));
  const out = r.run(["--runs", "1"]);
  assert.equal(out.status, 1);
  assert.match(out.err, /mise run app/);
  assert.match(out.err, /first-run setup/);
  assert.deepEqual(r.log("app-stopped"), ["stopped"]);
  assert.ok(!r.log("curl").some((l) => l.includes("/latency")), "no report is asked of an app in setup mode");
});

// @spec DEPLOY-TOOL-030
test("an app that exits before it answers stops the script with a message to close the running app", (t) => {
  const r = rig(t, { store: true, app: "exits" });
  const out = r.run(["--runs", "1"]);
  assert.equal(out.status, 1);
  assert.match(out.err, /close the running app/);
  assert.ok(!r.log("curl").some((l) => l.includes("/latency")));
});

// @spec DEPLOY-TOOL-030
test("the app is stopped when the script fails after starting it", (t) => {
  const r = rig(t, { store: true });
  r.set("latency", JSON.stringify({ ok: false, detail: "cannot reach Redis: the read timed out" }));
  const out = r.run(["--runs", "1"]);
  assert.notEqual(out.status, 0);
  assert.match(out.err, /cannot reach Redis: the read timed out/);
  assert.deepEqual(r.log("app-stopped"), ["stopped"]);
});
