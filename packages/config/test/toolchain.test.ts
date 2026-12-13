// The project's toolchains and commands (deployment design, "Toolchains and commands"): mise.toml's pins and tasks, the one
// source of each toolchain version, the Zig wrappers, the doctor checks and the mise release key. Task definitions are read
// through mise itself (helpers/mise.ts); the checks over build files are pure functions over text, exercised against the
// repository and against fixtures that break them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { execFileSync, spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parse as parseYaml } from "yaml";
import { dependencyClosure, miseTasks, readRepo, rel, repoRoot, task } from "./helpers/mise.js";
import { workspaceMembers } from "./helpers/docs-guides.js";

const miseToml = readRepo("mise.toml");
const workflowFiles = readdirSync(join(repoRoot, ".github/workflows")).filter((f) => /\.ya?ml$/.test(f));
const workflows = Object.fromEntries(workflowFiles.map((f) => [`.github/workflows/${f}`, readRepo(`.github/workflows/${f}`)]));
const services = readdirSync(join(repoRoot, "services"), { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => d.name);
const devServices = services.filter((s) => s !== "dashboard").toSorted();

/** The value of a top-level `key = "value"` line, or of `key = "value"` under `[table]`. */
function tomlString(text: string, key: string, table?: string): string | undefined {
  let section = "";
  for (const line of text.split("\n")) {
    const h = /^\s*\[([^\]]+)\]\s*$/.exec(line);
    if (h) { section = h[1]!.trim(); continue; }
    const m = new RegExp(`^\\s*${key.replace(/[.]/g, "\\.")}\\s*=\\s*"([^"]*)"`).exec(line);
    if (m && section === (table ?? "")) return m[1];
  }
  return undefined;
}
const tableText = (text: string, table: string): string => {
  const at = text.indexOf(`[${table}]\n`);
  if (at < 0) return "";
  const rest = text.slice(at + table.length + 3);
  const next = rest.search(/^\[/m);
  return next < 0 ? rest : rest.slice(0, next);
};
const nonComment = (text: string, marker = "#"): string => text.split("\n").filter((l) => !l.trimStart().startsWith(marker)).join("\n");
const EXACT = /^\d+\.\d+\.\d+$/;

// ---------------------------------------------------------------------------------------------- pins (DEPLOY-TOOL-001)

// @spec DEPLOY-TOOL-001
test("mise.toml pins Node, Zig, Python and watchexec exactly, takes pnpm and Rust from their own files, and locks every install", () => {
  for (const tool of ["node", "zig", "python", "watchexec"]) assert.match(tomlString(miseToml, tool, "tools") ?? "", EXACT, `[tools] ${tool}`);
  const tools = tableText(miseToml, "tools");
  assert.doesNotMatch(tools, /^\s*(pnpm|rust)\s*=/m, "no pnpm or Rust version of its own");
  assert.match(tomlString(miseToml, "min_version") ?? "", /^\d{4}\.\d{1,2}\.\d+$/, "min_version is an exact mise release");
  const settings = tableText(miseToml, "settings");
  assert.match(settings, /^lockfile = true$/m);
  const idiomatic = /^idiomatic_version_file_enable_tools = \[(.*)\]$/m.exec(settings)?.[1] ?? "";
  assert.deepEqual(idiomatic.split(",").map((s) => s.trim().replace(/"/g, "")).toSorted(), ["pnpm", "rust"]);
  assert.equal(tomlString(miseToml, "rustup_home", "settings.rust"), "~/.local/share/mise/rustup");
  assert.equal(tomlString(miseToml, "cargo_home", "settings.rust"), "~/.local/share/mise/cargo");
  const lock = readRepo("mise.lock");
  for (const tool of ["node", "zig", "python", "watchexec"]) {
    assert.match(lock, new RegExp(`\\[\\[tools\\.${tool}\\]\\]\\nversion = "${tomlString(miseToml, tool, "tools")!.replace(/\./g, "\\.")}"`), `mise.lock records ${tool}`);
  }
  const pnpm = (JSON.parse(readRepo("package.json")) as { packageManager: string }).packageManager.replace(/^pnpm@/, "");
  assert.match(lock, new RegExp(`\\[\\[tools\\.pnpm\\]\\]\\nversion = "${pnpm.replace(/\./g, "\\.")}"`), "mise.lock records the packageManager pnpm");
  const rust = /channel\s*=\s*"([^"]+)"/.exec(readRepo("rust-toolchain.toml"))![1]!;
  assert.match(lock, new RegExp(`\\[\\[tools\\.rust\\]\\]\\nversion = "${rust.replace(/\./g, "\\.")}"`), "mise.lock records the rust-toolchain.toml Rust");
  assert.match(lock, /\[tools\.node\."platforms\.linux-x64"\]\nchecksum = "sha256:[0-9a-f]{64}"/, "a checksum for every download");
});

// ---------------------------------------------------------------------------------------------- one source per version (DEPLOY-TOOL-002)

interface BuildFiles { miseToml: string; dockerfile: string; workflows: Record<string, string>; installSh: string; rootPackageJson: string; rootFiles: string[] }

/** Every place a build file names a toolchain version or installer other than its one source; each problem names the file. */
function versionSourceProblems(f: BuildFiles): string[] {
  const out: string[] = [];
  const min = tomlString(f.miseToml, "min_version");
  const node = tomlString(f.miseToml, "node", "tools");
  const docker = nonComment(f.dockerfile);
  const arg = /^ARG MISE_VERSION=(\S+)$/m.exec(docker)?.[1];
  if (arg !== min) out.push(`Dockerfile: ARG MISE_VERSION is ${arg ?? "missing"}, mise.toml min_version is ${min}`);
  const froms = [...docker.matchAll(/^FROM\s+(\S+)/gm)].map((m) => m[1]!);
  const nodeFrom = froms.filter((i) => i.startsWith("node:"));
  if (nodeFrom.length !== 1 || nodeFrom[0] !== `node:${node}-trixie-slim`) out.push(`Dockerfile: the runtime image is ${nodeFrom.join(", ") || "missing"}, expected node:${node}-trixie-slim`);
  const debian = froms.filter((i) => i.startsWith("debian:"));
  if (debian.length !== 1 || !/^debian:13\.\d+-slim$/.test(debian[0]!)) out.push(`Dockerfile: the toolchain image is ${debian.join(", ") || "missing"}, expected an exact debian:13.<n>-slim (trixie, the node: tag's codename)`);
  for (const [file, text] of Object.entries(f.workflows)) {
    const wf = parseYaml(text) as { jobs?: Record<string, { steps?: { uses?: string; with?: Record<string, unknown> }[] }> };
    for (const job of Object.values(wf.jobs ?? {})) {
      for (const step of job.steps ?? []) {
        if (!step.uses?.startsWith("jdx/mise-action@")) continue;
        const v = step.with?.version === undefined ? undefined : String(step.with.version as string | number);
        if (v !== min) out.push(`${file}: jdx/mise-action version is ${v ?? "unset"}, mise.toml min_version is ${min}`);
        if (step.with && "sha256" in step.with) out.push(`${file}: jdx/mise-action is given a sha256 input`);
      }
    }
  }
  const forbidden: [RegExp, string][] = [
    [/node-version:/, "a node-version: input"],
    [/"engines"\s*:/, "an engines field"],
    [/^FROM\s+rust:/m, "a FROM rust: image"],
    [/\bcorepack\b/, "corepack"],
    [/pnpm\/action-setup/, "pnpm/action-setup"],
    [/actions\/setup-node/, "actions/setup-node"],
    [/rustup toolchain install/, "rustup toolchain install"],
  ];
  const scanned: [string, string][] = [["Dockerfile", docker], ["scripts/install.sh", nonComment(f.installSh)], ["package.json", f.rootPackageJson], ...Object.entries(f.workflows).map(([k, t]) => [k, nonComment(t)] as [string, string])];
  for (const [file, text] of scanned) for (const [re, what] of forbidden) if (re.test(text)) out.push(`${file}: names ${what}`);
  for (const name of [".nvmrc", ".node-version", ".tool-versions"]) if (f.rootFiles.includes(name)) out.push(`${name}: a version file outside mise.toml`);
  return out;
}
const repoBuildFiles = (): BuildFiles => ({
  miseToml, dockerfile: readRepo("Dockerfile"), workflows, installSh: readRepo("scripts/install.sh"), rootPackageJson: readRepo("package.json"), rootFiles: readdirSync(repoRoot),
});

// @spec DEPLOY-TOOL-002
test("the Dockerfile, the installer, the workflows and package.json name no toolchain version outside its one source", () => {
  assert.deepEqual(versionSourceProblems(repoBuildFiles()), []);
});

// @spec DEPLOY-TOOL-002
test("the one-source check fails, naming the file, for each kind of second source", () => {
  const base = repoBuildFiles();
  const wf = Object.keys(base.workflows).find((k) => base.workflows[k]!.includes("jdx/mise-action"))!;
  const cases: [Partial<BuildFiles>, RegExp][] = [
    [{ dockerfile: base.dockerfile.replace(/ARG MISE_VERSION=\S+/, "ARG MISE_VERSION=2020.1.1") }, /^Dockerfile: ARG MISE_VERSION is 2020\.1\.1/],
    [{ workflows: { ...base.workflows, [wf]: base.workflows[wf]!.replace(/version: \S+/, "version: 2020.1.1") } }, new RegExp(`^${wf.replace(/\./g, "\\.")}: jdx/mise-action version`)],
    [{ workflows: { ...base.workflows, [wf]: base.workflows[wf]!.replace(/(version: \S+)/, "$1\n          sha256: abc") } }, /sha256 input/],
    [{ dockerfile: base.dockerfile.replace(/FROM node:\S+/, "FROM node:26-slim") }, /^Dockerfile: the runtime image is node:26-slim/],
    [{ dockerfile: base.dockerfile.replace(/FROM debian:\S+/, "FROM debian:trixie-slim") }, /^Dockerfile: the toolchain image/],
    [{ dockerfile: base.dockerfile.replace(/FROM debian:\S+/, "FROM debian:12.9-slim") }, /^Dockerfile: the toolchain image/],
    [{ dockerfile: `${base.dockerfile}\nFROM rust:1.100.0-slim AS x\n` }, /^Dockerfile: names a FROM rust: image/],
    [{ dockerfile: `${base.dockerfile}\nRUN corepack enable\n` }, /^Dockerfile: names corepack/],
    [{ installSh: `${base.installSh}\nrustup toolchain install\n` }, /^scripts\/install\.sh: names rustup toolchain install/],
    [{ rootPackageJson: base.rootPackageJson.replace('"private": true,', '"private": true,\n  "engines": { "node": ">=26" },') }, /^package\.json: names an engines field/],
    [{ workflows: { ...base.workflows, [wf]: `${base.workflows[wf]}\n      - uses: actions/setup-node@v7.1.0\n        with:\n          node-version: 26\n` } }, /node-version: input|actions\/setup-node/],
    [{ workflows: { ...base.workflows, [wf]: `${base.workflows[wf]}\n      - uses: pnpm/action-setup@v6.1.1\n` } }, /pnpm\/action-setup/],
    [{ rootFiles: [...base.rootFiles, ".nvmrc"] }, /^\.nvmrc: /],
  ];
  for (const [patch, re] of cases) {
    const problems = versionSourceProblems({ ...base, ...patch });
    assert.ok(problems.some((p) => re.test(p)), `${re}: ${JSON.stringify(problems)}`);
  }
});

// ---------------------------------------------------------------------------------------------- linking through Zig (DEPLOY-TOOL-003)

/** Compares dotted versions. */
const cmp = (a: string, b: string): number => {
  const pa = a.split(".").map(Number), pb = b.split(".").map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) if ((pa[i] ?? 0) !== (pb[i] ?? 0)) return (pa[i] ?? 0) - (pb[i] ?? 0);
  return 0;
};
const RUNTIME_GLIBC = "2.41"; // Debian 13, the runtime image's release
const HOST_FLOOR_GLIBC = "2.35"; // Ubuntu 22.04, the oldest supported host
const glibcProblems = (glibc: string | undefined): string[] => {
  if (!glibc || !/^\d+\.\d+$/.test(glibc)) return [`mise.toml: ZIG_GLIBC is ${glibc ?? "unset"}, not a glibc version`];
  const out: string[] = [];
  if (cmp(glibc, RUNTIME_GLIBC) > 0) out.push(`mise.toml: ZIG_GLIBC ${glibc} is newer than the runtime image's glibc ${RUNTIME_GLIBC}`);
  if (cmp(glibc, HOST_FLOOR_GLIBC) > 0) out.push(`mise.toml: ZIG_GLIBC ${glibc} is newer than the supported host floor's glibc ${HOST_FLOOR_GLIBC}`);
  return out;
};

// @spec DEPLOY-TOOL-003
test("mise.toml [env] links every x86_64-unknown-linux-gnu build through the Zig wrappers, with ZIG_GLIBC no newer than the image or the host floor", () => {
  const want: Record<string, string> = {
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER: "{{config_root}}/scripts/zig-cc",
    CC_x86_64_unknown_linux_gnu: "{{config_root}}/scripts/zig-cc",
    CXX_x86_64_unknown_linux_gnu: "{{config_root}}/scripts/zig-cxx",
    AR_x86_64_unknown_linux_gnu: "{{config_root}}/scripts/zig-ar",
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS: "-Clinker-features=-lld",
  };
  for (const [k, v] of Object.entries(want)) assert.equal(tomlString(miseToml, k, "env"), v, k);
  for (const k of ["ZIG_GLOBAL_CACHE_DIR", "ZIG_LOCAL_CACHE_DIR"]) assert.match(tomlString(miseToml, k, "env") ?? "", /^\{\{env\.HOME\}\}\/\.local\/share\/mise\/zig-cache\//, k);
  assert.deepEqual(glibcProblems(tomlString(miseToml, "ZIG_GLIBC", "env")), []);
  assert.equal(glibcProblems("2.36").length, 1, "newer than the host floor fails");
  assert.equal(glibcProblems("2.42").length, 2, "newer than the image fails");
  assert.equal(glibcProblems(undefined).length, 1, "unset fails");
});

// ---------------------------------------------------------------------------------------------- the installer installs only prerequisites (DEPLOY-TOOL-004)

const ALLOWED_SYSTEM = new Set(["docker-ce", "docker-ce-cli", "containerd.io", "docker-buildx-plugin", "docker-compose-plugin", "nvidia-container-toolkit", "ca-certificates", "curl", "gnupg", "libatomic1"]);
function systemInstallProblems(installSh: string): string[] {
  const code = nonComment(installSh);
  const out: string[] = [];
  const packages = new Set<string>();
  for (const m of code.matchAll(/apt-get install([^\n]*)/g)) for (const t of m[1]!.split(/\s+/)) if (t && !t.startsWith("-") && !t.startsWith('"$') && !t.startsWith("$") && !/^(&&|\|\||;)$/.test(t)) packages.add(t);
  for (const m of code.matchAll(/need_apt\+=\(([^)]*)\)/g)) for (const t of m[1]!.split(/\s+/)) if (t) packages.add(t);
  for (const p of packages) if (!ALLOWED_SYSTEM.has(p)) out.push(`scripts/install.sh: installs ${p} system-wide`);
  for (const [re, what] of [[/build-essential/, "build-essential"], [/npm (install|i) -g/, "a global npm install"], [/\bcorepack\b/, "corepack"], [/cargo install/, "cargo install"], [/pip3? install/, "pip install"], [/nodesource/i, "a NodeSource setup"], [/sh\.rustup\.rs|rustup-init/, "the rustup installer"], [/mise\.run/, "the mise.run script"]] as [RegExp, string][]) {
    if (re.test(code)) out.push(`scripts/install.sh: names ${what}`);
  }
  return out;
}

// @spec DEPLOY-TOOL-004
test("the installer installs system-wide only Docker, the NVIDIA container toolkit, ca-certificates, curl, gnupg and libatomic1", () => {
  const sh = readRepo("scripts/install.sh");
  assert.deepEqual(systemInstallProblems(sh), []);
  assert.match(systemInstallProblems(`${sh}\nsudo apt-get install -y build-essential\n`).join("\n"), /installs build-essential.*\n.*names build-essential/);
  assert.match(systemInstallProblems(`${sh}\nneed_apt+=(pkg-config)\n`).join("\n"), /installs pkg-config/);
  for (const bad of ["sudo npm install -g corepack@0.36.0", "curl -fsSL https://deb.nodesource.com/setup_26.x | sudo -E bash -", "curl https://sh.rustup.rs | sh", "curl https://mise.run | sh", "pip install x", "cargo install x"]) {
    assert.ok(systemInstallProblems(`${sh}\n${bad}\n`).length > 0, bad);
  }
});

// ---------------------------------------------------------------------------------------------- the task surface (DEPLOY-TOOL-005 to -016)

const CONFIG_TASKS = ["get", "set", "reset", "secret", "personality", "token", "key", "reset-credentials", "export", "import", "backup", "restore", "check", "project"].map((c) => `config:${c}`);
// config:listener-key is a config:* task with a run of its own shape (settings-store STORE-TASK-007).
const LISTENER_KEY_TASK = "config:listener-key";

// @spec DEPLOY-TOOL-005
test("mise.toml defines every task of the command surface, one dev:<service> per service but the dashboard", () => {
  const names = new Set(miseTasks().keys());
  for (const n of ["install", "install:fetch", "install:prod", "build:native", "build:helper", "build:ts", "build:ui", "build", "stage:runtime", "typecheck", "lint:ts", "lint:rust", "lint", "test:rust", "test", "test:only", "test:file", "test:launch", "test:live", "test:conformance", "test:rust-example", "dev", "infra:up", "infra:down", "app", "dashboard:ui", "desktop-audio", "cohostctl", ...CONFIG_TASKS, LISTENER_KEY_TASK, "deliver", "reflect", "consolidate", "reembed", "bus:pub", "bus:tail", "bus:bench", "bench:config", "bench:store", "bench:control", "bench:dashboard", "perf:baseline", "perf:connector", "stub:llm", "stub:tts", "hooks:schemas", "docs:build", "docs:dev", "docs:preview", "clean", "smoke", "lid-check", "cla", "doctor", "doctor:docker", "doctor:gpu", "doctor:fetch", "doctor:libatomic", "doctor:glibc"]) {
    assert.ok(names.has(n), `task ${n}`);
  }
  for (const s of devServices) assert.ok(names.has(`dev:${s}`), `dev:${s}`);
  assert.ok(!names.has("dev:dashboard"), "the dashboard is no service of the unit runner");
  assert.ok(!names.has("dashboard"), "mise run app is the one command that starts cohost: no task of the old name stays");
});

// @spec STORE-TASK-001
test("the config:* tasks and deliver run their entry points after building their package, and no secrets:project task exists", () => {
  const names = new Set(miseTasks().keys());
  assert.ok(!names.has("secrets:project"), "no task named secrets:project");
  for (const n of CONFIG_TASKS) {
    assert.deepEqual(task(n).run, ["tsc -b packages/store", `node packages/store/dist/cli/index.js ${n.slice("config:".length)}`], n);
  }
  assert.deepEqual(task("config:project").run, ["tsc -b packages/store", "node packages/store/dist/cli/index.js project"]);
  assert.deepEqual(task("deliver").run, ["tsc -b packages/control", "node packages/control/dist/cli.js deliver"], "deliver runs cohostctl deliver");
  assert.equal(task(LISTENER_KEY_TASK).run.at(-1), "node packages/store/dist/cli/index.js listener-key");
});

// @spec STORE-TASK-007
test("config:listener-key has no dependency and every run line before its last sends standard output to standard error", () => {
  const t = task(LISTENER_KEY_TASK);
  assert.deepEqual(t.depends ?? [], [], "mise prints a dependency's standard output on its own");
  assert.deepEqual(t.run, ["mise run build:native install >&2", "tsc -b packages/store >&2", "node packages/store/dist/cli/index.js listener-key"]);
  for (const line of t.run.slice(0, -1)) assert.match(line, / >&2$/, line);
});

// @spec EARS-SRC-024
test("desktop-audio builds the store package and the helper, then pipes the listener key from the store into the helper's --key-stdin", () => {
  const t = task("desktop-audio");
  assert.deepEqual(t.depends, ["build:native", "install"]);
  assert.equal(t.raw, true);
  assert.deepEqual(t.run, [
    "tsc -b packages/store",
    "cargo build --release -p cohost-desktop-audio",
    "node packages/store/dist/cli/index.js listener-key | target/release/cohost-desktop-audio --key-stdin",
  ]);
  assert.doesNotMatch(JSON.stringify(t.env ?? null), /KEY|TOKEN|SECRET/i, "no credential in the task's environment");
});

// @spec EARS-EX-002
test("the example audio clients' tasks are raw, so their hidden prompt reaches the terminal", () => {
  for (const n of ["example:audio-send:sh", "example:audio-send:py", "example:audio-send:ts"]) assert.equal(task(n).raw, true, n);
});

/** A run line's problem when it is not a direct tool call: a package.json script, pnpm run/exec/--filter/-r. */
function runLineProblems(name: string, line: string): string[] {
  const out: string[] = [];
  for (const seg of line.split(/&&|\|\||;|\n/)) {
    const words = seg.trim().replace(/^([A-Z_][A-Z0-9_]*=\S*\s+)+/, "").split(/\s+/);
    if (words[0] === "pnpm" && !(words[1] === "install" && words.includes("--frozen-lockfile")) && !(words.length === 2 && words[1] === "fetch")) out.push(`task ${name}: runs "${seg.trim()}"; pnpm is only the installer (pnpm install --frozen-lockfile)`);
    if (words[0] === "npm" || words[0] === "npx" || words[0] === "yarn") out.push(`task ${name}: runs ${words[0]}`);
    if (/\bpnpm\s+(run|exec|--filter|-r|-C|--dir)\b/.test(seg)) out.push(`task ${name}: runs a pnpm script`);
  }
  return out;
}

// @spec DEPLOY-TOOL-006
test("every task runs its tool directly, never a package.json script, and vite runs in the dashboard package", () => {
  const problems = [...miseTasks().values()].flatMap((t) => t.run.flatMap((l) => runLineProblems(t.name, l)));
  assert.deepEqual(problems, []);
  assert.ok(runLineProblems("x", "pnpm run build").length > 0);
  assert.ok(runLineProblems("x", "pnpm --filter @cohost/dashboard build:ui").length > 0);
  assert.ok(runLineProblems("x", "pnpm build").length > 0);
  assert.ok(runLineProblems("x", "tsc -b && pnpm -r build").length > 0);
  assert.deepEqual(runLineProblems("install", "pnpm install --frozen-lockfile"), []);
  assert.deepEqual(runLineProblems("install:fetch", "pnpm fetch"), []);
  assert.ok(runLineProblems("x", "pnpm fetch --prod").length > 0, "pnpm fetch takes no arguments");
  assert.ok(runLineProblems("x", "pnpm add x").length > 0);
  for (const name of ["build:ui", "dashboard:ui"]) {
    const t = task(name);
    assert.equal(rel(t.dir ?? ""), "services/dashboard", `${name} runs in services/dashboard`);
    assert.match(t.run.join("\n"), /^node_modules\/\.bin\/vite\b/m, `${name} runs the package's vite`);
  }
  const dash = JSON.parse(readRepo("services/dashboard/package.json")) as { devDependencies?: Record<string, string> };
  assert.ok(dash.devDependencies?.vite, "vite is the dashboard package's devDependency");
});

// @spec DEPLOY-TOOL-026
test("install:fetch runs pnpm fetch and then removes the install task's output, and declares no dependency, sources or outputs", () => {
  const t = task("install:fetch");
  assert.deepEqual(t.run, ["pnpm fetch", "rm -f node_modules/.modules.yaml"]);
  assert.deepEqual(t.depends ?? [], []);
  assert.deepEqual(t.sources, []);
  assert.deepEqual(t.outputs, []);
  assert.deepEqual(task("install").outputs, ["node_modules/.modules.yaml"], "the file it removes is the install task's output");
});

// @spec DEPLOY-TOOL-027
test("install:prod replaces node_modules with a frozen production install of what Compose runs, then removes the install task's output, and declares no dependency, sources or outputs", () => {
  const t = task("install:prod");
  assert.equal(t.run.length, 3);
  assert.equal(t.run[0], "rm -rf node_modules");
  assert.equal(t.run[2], "rm -f node_modules/.modules.yaml");
  const install = t.run[1]!;
  assert.match(install, /^pnpm install --prod --frozen-lockfile /);
  assert.deepEqual([...install.matchAll(/--filter-prod '([^']+)'/g)].map((m) => m[1]), ["{./services/*}...", "!{./services/dashboard}", "{./packages/control}..."]);
  assert.doesNotMatch(install, /(^|\s)--filter\s/, "production edges only");
  assert.deepEqual(runLineProblems("install:prod", install), []);
  assert.deepEqual(t.depends ?? [], []);
  assert.deepEqual(t.sources, []);
  assert.deepEqual(t.outputs, []);
  assert.match(t.description, /image build/i);
  assert.match(t.description, /replaces/i);
  assert.deepEqual(task("install").outputs, ["node_modules/.modules.yaml"], "the file it removes is the install task's output");
});

// @spec DEPLOY-TOOL-028
test("stage:runtime builds the TypeScript, then runs the staging script into build/runtime", () => {
  const t = task("stage:runtime");
  assert.deepEqual(t.run, ["node scripts/stage-runtime.mjs build/runtime"]);
  assert.deepEqual([...t.depends], ["build:ts"]);
  assert.deepEqual(runLineProblems("stage:runtime", t.run[0]!), []);
});

// @spec DEPLOY-TOOL-028
test("clean removes every dist, the dashboard's UI output and build/runtime, which is derived from the dists", () => {
  const t = task("clean");
  assert.deepEqual(t.run, ["rm -rf packages/*/dist services/*/dist services/dashboard/dist-ui build/runtime"]);
});

// @spec DEPLOY-TOOL-007
test("install runs the frozen pnpm install over the manifests; build:native builds and copies the addon over the Rust sources", () => {
  const install = task("install");
  assert.deepEqual(install.run, ["pnpm install --frozen-lockfile", "touch node_modules/.modules.yaml"]);
  assert.deepEqual(install.sources, ["pnpm-lock.yaml", "pnpm-workspace.yaml", "package.json", "packages/*/package.json", "services/*/package.json"]);
  assert.deepEqual(install.outputs, ["node_modules/.modules.yaml"]);
  const native = task("build:native");
  assert.match(native.run[0]!, /^cargo build --release -p cohost-bus-node( -p cohost-[a-z]+-node)*$/);
  assert.ok(native.run.includes("cp target/release/libcohost_bus_node.so packages/bus/native/cohost-bus.linux-x64-gnu.node"));
  assert.ok(native.run.includes("cp target/release/libcohost_config_node.so build/native/cohost-config-node.linux-x64-gnu.node"));
  assert.ok(native.run.includes("cp target/release/libcohost_store_node.so build/native/cohost-store-node.linux-x64-gnu.node"));
  assert.ok(native.run.includes("cargo run --release -q -p cohost-config --bin generate -- build/native"));
  assert.ok(native.run.includes("cargo run --release -q -p cohost-store --bin generate -- build/native"));
  assert.deepEqual(native.sources, ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates/**"]);
  assert.deepEqual(native.outputs, [
    "packages/bus/native/cohost-bus.linux-x64-gnu.node",
    "build/native/cohost-config-node.linux-x64-gnu.node",
    "build/native/cohost-store-node.linux-x64-gnu.node",
    "build/native/config.schema.json",
    "build/native/config.d.ts",
    "build/native/constants.js",
    "build/native/constants.d.ts",
    "build/native/store.constants.js",
    "build/native/store.constants.d.ts",
    "build/native/control.manifest.json",
  ]);
});

// @spec DEPLOY-TOOL-032
test("build:native also runs the control crate's generate program into build/native and declares the manifest file as an output", () => {
  const native = task("build:native");
  assert.ok(native.run.includes("cargo run --release -q -p cohost-control --bin generate -- build/native"));
  assert.ok((native.outputs as string[]).includes("build/native/control.manifest.json"));
});

// @spec DEPLOY-TOOL-008
test("docs:build declares the docs, the docs check, the examples and the README as sources and the built index as its output", () => {
  const docs = task("docs:build");
  assert.deepEqual(docs.sources, ["docs/**", "!docs/.vitepress/dist/**", "!docs/.vitepress/cache/**", "scripts/docs-check.mjs", "examples/**", "README.md"]);
  assert.deepEqual(docs.outputs, ["docs/.vitepress/dist/index.html"]);
});

// @spec DEPLOY-TOOL-009
test("the task dependencies are exactly the specified graph", () => {
  const want: Record<string, string[]> = {
    "build:ts": ["build:native", "install"], "build:ui": ["build:ts"], typecheck: ["build:native", "install"], "dashboard:ui": ["build:ts"], deliver: ["build:native", "install"],
    "stub:llm": ["install"], "stub:tts": ["install"], "docs:build": ["install"], "docs:dev": ["install"], "docs:preview": ["install"],
    build: ["build:native", "build:helper", "build:ts", "build:ui"], "build:helper": [], "stage:runtime": ["build:ts"], "install:prod": [], "install:fetch": [], "lint:ts": ["typecheck"], lint: ["lint:rust", "lint:ts"], test: ["build", "test:rust"],
    "test:launch": ["doctor:docker"], "test:live": ["build", "doctor:docker"], "test:conformance": ["build"], reflect: ["build:native", "build:ts"], consolidate: ["build:native", "build:ts"], reembed: ["build:native", "build:ts"],
    "bus:pub": ["build:native", "build:ts"], "bus:tail": ["build:native", "build:ts"], "bus:bench": ["build:native", "build:ts"], "bench:config": ["build:native", "build:ts"], "bench:store": ["build:native", "build:ts"], "bench:control": ["build:native", "build:ts"], "bench:dashboard": ["build:native", "build:ts", "build:ui"], "perf:connector": ["build:native", "build:ts"],
    "perf:baseline": ["build", "doctor:docker"], "hooks:schemas": ["build:ts"], cohostctl: ["build:native", "install"],
    "infra:up": ["doctor:docker"], "infra:down": ["doctor:docker"], smoke: ["doctor:docker"],
    "test:file": ["build"], "doctor:libatomic": [], install: [], "build:native": [], "lint:rust": [], "test:rust": [], "test:only": [], "lid-check": [], cla: [], doctor: [], "doctor:docker": [],
  };
  for (const n of CONFIG_TASKS) want[n] = ["build:native", "install"];
  for (const s of devServices) want[`dev:${s}`] = ["build:native", "build:ts"];
  for (const [name, deps] of Object.entries(want)) assert.deepEqual([...task(name).depends].toSorted(), [...deps].toSorted(), name);
  // The UI bundles @cohost/shared from its dist/, so a change to the shared sources must rebuild it.
  assert.deepEqual(task("build:ui").sources.map(rel), ["services/dashboard/ui/**", "packages/shared/src/**"]);
});

// @spec DEPLOY-TOOL-031
test("build:helper builds the desktop audio helper where the app looks for it, build depends on it and app runs it before the app, warning on a failure", () => {
  const helper = task("build:helper");
  assert.deepEqual(helper.run, ["cargo build --release -p cohost-desktop-audio"]);
  assert.deepEqual(helper.sources, ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates/**"]);
  assert.deepEqual(helper.outputs, ["target/release/cohost-desktop-audio"]);
  assert.ok(task("build").depends.includes("build:helper"), "a failed helper build fails build");
  const app = task("app").run;
  const at = app.findIndex((c) => c.startsWith("mise run build:helper || echo "));
  assert.ok(at >= 0 && at < app.length - 1, "app runs it before the app, going on when it fails");
  assert.match(app[at]!, />&2$/, "the warning goes to standard error");
});

// @spec DEPLOY-TOOL-010
test("lint:rust checks formatting, then runs Clippy with warnings denied", () => {
  assert.deepEqual(task("lint:rust").run, ["cargo fmt --check", "cargo clippy --workspace --all-targets -- -D warnings"]);
});

// @spec DEPLOY-TOOL-011
test("lint:ts runs oxlint --type-aware --deny-warnings after typecheck, with oxlint and oxlint-tsgolint as workspace devDependencies", () => {
  assert.deepEqual(task("lint:ts").run, ["oxlint --type-aware --deny-warnings"]);
  assert.deepEqual(task("lint:ts").depends, ["typecheck"]);
  const dev = (JSON.parse(readRepo("package.json")) as { devDependencies: Record<string, string> }).devDependencies;
  assert.ok(dev.oxlint && dev["oxlint-tsgolint"], "oxlint and oxlint-tsgolint are root devDependencies");
});

// @spec DEPLOY-TOOL-023
test("typecheck runs tsc -b, the dashboard UI's check, then tsc -p over every noEmit test tsconfig, failing when any fails", (t) => {
  assert.deepEqual(task("typecheck").run, ["tsc -b", "tsc -p services/dashboard/ui --noEmit", "scripts/typecheck-tests.sh"]);
  // A fake tsc on the path records each project and fails for one; the script checks them all and names the failure.
  const bin = mkdtempSync(join(tmpdir(), "cohost-tsc-"));
  t.after(() => rmSync(bin, { recursive: true, force: true }));
  const log = join(bin, "log");
  writeFileSync(join(bin, "tsc"), `#!/usr/bin/env bash\necho "$2" >> "${log}"\n[[ "$2" != packages/config/test/* ]]\n`);
  chmodSync(join(bin, "tsc"), 0o755);
  const r = spawnSync(join(repoRoot, "scripts/typecheck-tests.sh"), [], { cwd: repoRoot, encoding: "utf8", env: { ...process.env, PATH: `${bin}:${process.env.PATH}` } });
  assert.notEqual(r.status, 0, "a failing directory fails the run");
  assert.match(r.stderr, /type errors in packages\/config\/test$/m);
  const checked = readFileSync(log, "utf8").trim().split("\n");
  const want = ["packages", "services"].flatMap((top) => readdirSync(join(repoRoot, top)).map((d) => `${top}/${d}/test/tsconfig.json`))
    .filter((f) => existsSync(join(repoRoot, f)) && readRepo(f).includes('"noEmit": true'));
  assert.ok(want.length > 15, "the check saw the test directories");
  assert.deepEqual(checked.toSorted(), want.toSorted(), "every noEmit test tsconfig is checked, after the failure too");
  assert.ok(!checked.includes("services/avatar/test/tsconfig.json"), "avatar's tests are a tsc -b project");
});

// @spec DEPLOY-TOOL-012, DSRV-PAR-005
test("test:rust runs the Rust tests and the Windows check; test and test:only run the TypeScript suite with the test tsconfig", () => {
  assert.deepEqual(task("test:rust").run, ["cargo test --workspace", "cargo check --target x86_64-pc-windows-msvc -p cohost-desktop-audio"]);
  const suite = 'scripts/test-env.sh node --import tsx --test "packages/*/test/*.test.ts" "services/*/test/*.test.ts" "services/*/test/ui/*.test.tsx"';
  for (const name of ["test", "test:only"]) {
    assert.deepEqual(task(name).run, [suite], name);
    assert.match(JSON.stringify(task(name).env), /TSX_TSCONFIG_PATH\W+tsconfig\.test\.json/, name);
  }
  assert.deepEqual(task("test:only").depends, []);
  assert.deepEqual(task("test:file").run, ["scripts/test-env.sh node --import tsx --test"], "the files given after the task name are its arguments");
  assert.deepEqual(task("test:launch").run, ["scripts/test-env.sh cargo test -p cohost-control --test launch_e2e -- --ignored"]);
  assert.deepEqual(task("test:live").run, ["cargo build --release -p cohost-desktop", "scripts/test-env.sh node --import tsx --test services/dashboard/test/live-stack.e2e.ts"]);
  assert.match(JSON.stringify(task("test:live").env), /COHOST_LIVE_STACK\W+1/);
  assert.deepEqual(task("test:conformance").run, ["cargo build -p cohost-desktop", 'scripts/test-env.sh node --import tsx --test --test-concurrency=2 "services/dashboard/test/conformance/*.test.ts"']);
  assert.match(JSON.stringify(task("test:conformance").env), /TSX_TSCONFIG_PATH\W+tsconfig\.test\.json/);
  // No file the suite's globs match starts a container: those tests are *.e2e.ts, outside the globs (DEPLOY-TOOL-012).
  const suiteFiles = ["packages", "services"].flatMap((top) => readdirSync(join(repoRoot, top)).flatMap((d) => {
    const dirs = [join(top, d, "test"), join(top, d, "test", "ui")].filter((x) => existsSync(join(repoRoot, x)));
    return dirs.flatMap((x) => readdirSync(join(repoRoot, x)).filter((f) => /\.test\.tsx?$/.test(f)).map((f) => join(x, f)));
  }));
  assert.ok(suiteFiles.length > 100, "the scan saw the suite");
  const real = suiteFiles.filter((f) => /\bresolveDockerBin\(/.test(readRepo(f)));
  assert.deepEqual(real, [], "a suite file that resolves the real docker binary (a container test belongs in a *.e2e.ts file)");
  assert.ok(existsSync(join(repoRoot, "services/dashboard/test/live-stack.e2e.ts")));
  // The Rust container test is ignored, so `cargo test --workspace` leaves it out, and it is the only test of its file.
  const launch = readRepo("crates/cohost-control/tests/launch_e2e.rs");
  const tests = launch.match(/#\[(?:tokio::)?test\]/g) ?? [];
  assert.equal(tests.length, 1, "launch_e2e.rs holds one test");
  assert.match(launch, /#\[tokio::test\]\n#\[ignore\b/, "the launch end-to-end test is marked #[ignore]");
  assert.ok(!existsSync(join(repoRoot, "packages/control/test/launch.e2e.ts")), "the launch end-to-end test is the Rust one");
  assert.match(JSON.stringify(task("test:file").env), /TSX_TSCONFIG_PATH\W+tsconfig\.test\.json/);
});

// ---------------------------------------------------------------------------------------------- task names in build files (DEPLOY-TOOL-013)

/** The task names `mise run …` / `mise watch …` name on one line (a `:::` list included). */
export function taskRefs(line: string): string[] {
  const out: string[] = [];
  for (const m of line.matchAll(/(?:\bmise|\$\{?MISE\}?"?)\s+(run|watch)\b([^\n]*)/g)) {
    const words = m[2]!.split(/\s+/).filter(Boolean);
    let expectTask = true;
    for (const w of words) {
      if (w === "--" || /^(\|\||&&|;|\||#|\)|>|2>)/.test(w)) break;
      if (w === ":::") { expectTask = true; continue; }
      if (w.startsWith("-")) continue;
      if (expectTask) { out.push(/^[A-Za-z0-9:_.-]*(<[a-z-]+>)?/.exec(w)![0]); expectTask = false; }
    }
  }
  return out;
}
const taskDefined = (names: Set<string>, ref: string): boolean => {
  if (names.has(ref)) return true;
  const ph = /^([^<]*)<[^>]+>$/.exec(ref);
  return ph !== null && [...names].some((n) => n.startsWith(ph[1]!) && n.length > ph[1]!.length);
};
/**
 * The one script that may run `cargo` directly: it is the body of `mise run app:build` and runs inside the app build image
 * (docker/app-build), where there is no mise to run a task. Its task names are still checked.
 */
const RUNS_IN_THE_APP_BUILD_IMAGE = "scripts/app-build-in-container.sh";

/** Unknown task names and direct pnpm/cargo commands in the shell scripts, the workflows, the Dockerfile and the dashboard's sources. */
function commandProblems(files: [string, string][], names: Set<string>, directOk: ReadonlySet<string> = new Set([RUNS_IN_THE_APP_BUILD_IMAGE])): string[] {
  const out: string[] = [];
  for (const [file, text] of files) {
    text.split("\n").forEach((line, i) => {
      for (const ref of taskRefs(line)) if (!taskDefined(names, ref)) out.push(`${file}:${i + 1}: mise.toml defines no task ${ref}`);
      const t = line.trimStart();
      if (t.startsWith("#") || t.startsWith("//") || t.startsWith("*")) return;
      const m = /(?:^|[\s;&|(`$"'])(pnpm|cargo)\s+([a-z-]+)/.exec(line);
      if (m && !directOk.has(file)) out.push(`${file}:${i + 1}: runs ${m[1]} ${m[2]} directly; use a mise task`);
    });
  }
  return out;
}
/** Every `*.sh` under `scripts/`, the installer among them. */
const shellScripts = (): [string, string][] => {
  const walk = (d: string): string[] => readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(d, e.name)) : [join(d, e.name)]));
  return walk(join(repoRoot, "scripts")).filter((f) => f.endsWith(".sh")).map((f) => [rel(f), readFileSync(f, "utf8")]);
};
const dashboardSources = (): [string, string][] => {
  const dir = join(repoRoot, "services/dashboard/src");
  const walk = (d: string): string[] => readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(d, e.name)) : [join(d, e.name)]));
  return walk(dir).filter((f) => /\.(ts|tsx|html)$/.test(f)).map((f) => [rel(f), readFileSync(f, "utf8")]);
};

// @spec DEPLOY-TOOL-013
test("every task the shell scripts, the workflows, the Dockerfile and the dashboard name exists, and none runs pnpm or cargo directly", () => {
  const names = new Set(miseTasks().keys());
  const scripts = shellScripts();
  for (const f of ["scripts/install.sh", "scripts/dev/perf-baseline.sh"]) assert.ok(scripts.some(([p]) => p === f), `${f} is scanned`);
  const files: [string, string][] = [...scripts, ["Dockerfile", readRepo("Dockerfile")], ...Object.entries(workflows), ...dashboardSources()];
  assert.deepEqual(commandProblems(files, names), []);
  assert.deepEqual(taskRefs('"$MISE" run build || die'), ["build"]);
  assert.deepEqual(taskRefs("run: MISE_TASK_RUN_AUTO_INSTALL=false mise run docs:build"), ["docs:build"]);
  assert.deepEqual(taskRefs("MISE_JOBS=2 mise watch --restart dev:a ::: dev:b"), ["dev:a", "dev:b"]);
  assert.deepEqual(taskRefs("mise run -q cohostctl latency --count 5"), ["cohostctl"]);
  const bad = commandProblems([["scripts/install.sh", "x\nmise run buidl\n"], [".github/workflows/x.yml", "      - run: pnpm install --frozen-lockfile\n      - run: cargo test\n"], ["Dockerfile", "RUN mise watch --restart dev:nope\n"]], names);
  assert.deepEqual(bad, [
    "scripts/install.sh:2: mise.toml defines no task buidl",
    ".github/workflows/x.yml:1: runs pnpm install directly; use a mise task",
    ".github/workflows/x.yml:2: runs cargo test directly; use a mise task",
    "Dockerfile:1: mise.toml defines no task dev:nope",
  ]);
  assert.deepEqual(commandProblems([["scripts/install.sh", "mise watch --restart dev:<service>\n"]], names), [], "a placeholder matches the tasks it stands for");
  // The exemption is that one file's, for the direct command only.
  assert.ok(scripts.some(([p]) => p === RUNS_IN_THE_APP_BUILD_IMAGE), `${RUNS_IN_THE_APP_BUILD_IMAGE} is scanned`);
  assert.deepEqual(commandProblems([[RUNS_IN_THE_APP_BUILD_IMAGE, "cargo tauri build\n"]], names), []);
  assert.deepEqual(commandProblems([[RUNS_IN_THE_APP_BUILD_IMAGE, "mise run nope\n"]], names), [`${RUNS_IN_THE_APP_BUILD_IMAGE}:1: mise.toml defines no task nope`]);
  assert.deepEqual(commandProblems([["scripts/other.sh", "cargo tauri build\n"]], names), ["scripts/other.sh:1: runs cargo tauri directly; use a mise task"]);
});

// @spec DEPLOY-TOOL-014
test("each dev:<service> runs the unit runner with its unit over its and the packages' sources, never up to date; dev watches them all", () => {
  for (const s of devServices) {
    const t = task(`dev:${s}`);
    assert.deepEqual(t.run, [`node packages/control/dist/run-unit.js ${s}`], s);
    assert.deepEqual([...t.depends].toSorted(), ["build:native", "build:ts"], `dev:${s} rebuilds through build:ts and build:native`);
    // the runner writes the projection and hands over the credentials, so the task sets no directory and no environment of its own
    const table = tableText(miseToml, `tasks."dev:${s}"`);
    assert.ok(table.length > 0, `[tasks."dev:${s}"] is in mise.toml`);
    assert.doesNotMatch(table, /^\s*(dir|env)\s*=/m, `dev:${s} has no dir and no env`);
    assert.doesNotMatch(rel(t.dir ?? ""), /services\//, `dev:${s} runs from the repository root`);
    assert.doesNotMatch(JSON.stringify(t.env ?? null), /CONTROL_TOKEN/, `dev:${s} env`);
    assert.deepEqual(t.sources.map(rel), [`services/${s}/src/**`, "packages/*/src/**"]);
    assert.deepEqual(t.outputs, [], `dev:${s} declares outputs = []`);
  }
  for (const n of ["reflect", "consolidate", "reembed"]) {
    assert.deepEqual(task(n).run, [`node packages/control/dist/run-unit.js memory services/memory/dist/${n}.js`], `${n} runs the unit runner as the memory unit`);
    assert.doesNotMatch(tableText(miseToml, `tasks.${n}`), /^\s*(dir|env)\s*=/m, `${n} has no dir and no env`);
  }
  assert.match(miseToml, /^\[tasks\."dev:affect"\][\s\S]*?^outputs = \[\]$/m, "outputs = [] is written, not left to mise's default");
  const dev = task("dev").run.join("\n");
  const m = /^MISE_JOBS=(\d+) mise watch --restart (.*)$/.exec(dev);
  assert.ok(m, dev);
  const listed = m![2]!.split(" ::: ");
  assert.deepEqual([...listed].toSorted(), devServices.map((s) => `dev:${s}`), "every dev:<service>, separated by :::");
  assert.equal(Number(m![1]), listed.length, "one job slot per service");
  for (const n of miseTasks().keys()) if (n.startsWith("dev:")) assert.ok(devServices.includes(n.slice(4)), `${n} is a service's dev task`);
});

// @spec DEPLOY-TOOL-015
test("the infra, smoke, lid-check, hooks, bus, perf and stub tasks run their programs, last, so arguments after the task name reach them", () => {
  assert.deepEqual(task("infra:up").run, ["mise run cohostctl -- compose up -d redis postgres ollama tts stt"], "the overlay and engine images Launch uses (control-plane CTRL-CLI-020)");
  assert.deepEqual(task("infra:down").run, ["mise run cohostctl -- compose stop redis postgres ollama tts stt"], "an observe-scope command, usable while the store cannot be");
  assert.deepEqual(task("smoke").run, ["scripts/compose-smoke.sh"]);
  assert.deepEqual(task("lid-check").run, ["node scripts/lid-check.mjs"]);
  assert.deepEqual(task("hooks:schemas").run, ["node scripts/gen-hook-schemas.mjs"]);
  for (const [name, file] of [["bus:bench", "bus-bench"], ["bench:config", "config-bench"], ["perf:connector", "perf-connector"], ["bus:pub", "bus-pub"], ["bus:tail", "bus-tail"], ["stub:llm", "stub-llm"], ["stub:tts", "stub-tts"]] as const) {
    assert.deepEqual(task(name).run, [`tsx scripts/dev/${file}.ts`], name);
  }
  assert.deepEqual(task("bench:dashboard").run, ["cargo build --release -p cohost-desktop", "tsx scripts/dev/dashboard-bench.ts"], "the benchmark measures the release binary it builds first");
  assert.deepEqual(task("perf:baseline").run, ["cargo build --release -p cohost-desktop", "scripts/dev/perf-baseline.sh"]);
  // mise appends the arguments after the task name to the task's last command: the program is that command.
  assert.match(task("cohostctl").run.at(-1)!, /^node packages\/control\/dist\/cli\.js$/);
  for (const name of [...miseTasks().keys()].filter((n) => /^(bus|perf|stub|example):/.test(n))) {
    const last = task(name).run.at(-1)!;
    assert.doesNotMatch(last, /[|;&]|\|\|/, `${name}: the program is the last command, so it gets the arguments`);
    assert.equal(task(name).shell, null, `${name} runs its command through the default shell`);
  }
});

// @spec DEPLOY-TOOL-015
test("mise passes the arguments after the task name to the last command (checked against the installed mise)", () => {
  const dir = mkdtempSync(join(tmpdir(), "mise-args-"));
  writeFileSync(join(dir, "mise.toml"), '[tasks.t]\nrun = ["echo first", "echo last"]\n');
  const env = { ...process.env, MISE_TRUSTED_CONFIG_PATHS: dir, MISE_QUIET: "1" };
  const out = execFileSync("mise", ["run", "t", "--", "a", "--flag"], { cwd: dir, encoding: "utf8", env });
  assert.deepEqual(out.trim().split("\n"), ["first", "last a --flag"]);
});

const EXAMPLE_TOOLS = /^(python3 examples\/|node (--import tsx )?examples\/|cargo run --manifest-path examples\/Cargo\.toml -p |sh examples\/|tsc -p examples\/)/;

// @spec DEPLOY-TOOL-016
test("every in-repository example a page runs has an example:* task that runs it with its tool from mise.toml", () => {
  const examples = [...miseTasks().values()].filter((t) => t.name.startsWith("example:"));
  for (const t of examples) assert.match(t.run.at(-1)!, EXAMPLE_TOOLS, t.name);
  const run = examples.map((t) => t.run.join("\n")).join("\n");
  for (const program of ["examples/modules/server.py", "examples/modules/server.ts", "cohost-example-hook-server", "examples/modules/try.sh", "examples/model-stub/stub.py", "examples/model-stub/stub.ts", "examples/model-stub/try.sh", "examples/audio-in/send.sh", "examples/audio-in/send_clip.py", "examples/audio-in/send-clip.ts", "examples/audio-in/to-wav-sox.sh", "examples/audio-in/to-wav-ffmpeg.sh", "cohost-example-bus", "examples/service/now-playing.ts", "examples/tsconfig.json"]) {
    assert.ok(run.includes(program), `an example:* task runs ${program}`);
  }
  for (const t of examples) {
    if (/now-playing|typecheck/.test(t.name)) assert.ok(dependencyClosure(t.name).has("build:ts"), `${t.name} builds the packages it imports`);
  }
});

// ---------------------------------------------------------------------------------------------- doctor (DEPLOY-TOOL-017)

/** Runs scripts/doctor.sh with only the given fake commands (plus the shell basics) on PATH. */
function doctor(args: string[], fakes: Record<string, string>): { status: number | null; stdout: string } {
  const bin = mkdtempSync(join(tmpdir(), "doctor-bin-"));
  for (const tool of ["sh", "grep", "awk", "sort", "head", "printf", "cat", "dirname"]) {
    const found = spawnSync("sh", ["-c", `command -v ${tool}`], { encoding: "utf8" }).stdout.trim();
    if (found.startsWith("/")) { writeFileSync(join(bin, tool), `#!/bin/sh\nexec ${found} "$@"\n`); chmodSync(join(bin, tool), 0o755); }
  }
  for (const [name, body] of Object.entries(fakes)) {
    writeFileSync(join(bin, name), `#!/bin/sh\n${body}\n`);
    chmodSync(join(bin, name), 0o755);
  }
  const r = spawnSync("/bin/sh", [join(repoRoot, "scripts/doctor.sh"), ...args], { encoding: "utf8", env: { PATH: bin } });
  return { status: r.status, stdout: r.stdout };
}
const healthy = {
  docker: 'case "$1" in compose) exit 0;; info) echo "Runtimes: io.containerd.runc.v2 nvidia runc"; exit 0;; esac',
  "nvidia-smi": 'echo "GPU 0: NVIDIA (UUID: x)"',
  git: "exit 0", curl: "exit 0",
  getconf: 'echo "glibc 2.39"',
  ldconfig: 'echo "	libatomic.so.1 (libc6,x86-64) => /lib/x86_64-linux-gnu/libatomic.so.1"',
};

// @spec DEPLOY-TOOL-017
test("doctor prints one ✓ line per passing check and exits 0 when every prerequisite is there", () => {
  const r = doctor([], healthy);
  assert.equal(r.status, 0, r.stdout);
  const lines = r.stdout.trim().split("\n");
  assert.ok(lines.every((l) => l.startsWith("✓")), r.stdout);
  for (const what of [/libatomic\.so\.1 is installed/, /docker is on the path/, /docker compose works/, /daemon answers/, /NVIDIA runtime/, /git is on the path/, /curl is on the path/, /glibc 2\.39/]) assert.match(r.stdout, what);
});

// @spec DEPLOY-TOOL-017
test("each failing check prints ✗ and the command that fixes it, installs nothing, and the run exits non-zero", () => {
  const noCompose = doctor(["docker"], { ...healthy, docker: 'case "$1" in compose) exit 1;; info) exit 0;; esac' });
  assert.notEqual(noCompose.status, 0);
  assert.match(noCompose.stdout, /^✗ docker compose version failed\n {4}fix: .*(docker-compose-plugin|Docker Desktop)/m);
  const noDaemon = doctor(["docker"], { ...healthy, docker: 'case "$1" in compose) exit 0;; info) echo "Cannot connect to the Docker daemon" >&2; exit 1;; esac' });
  assert.match(noDaemon.stdout, /^✗ the Docker daemon does not answer\n {4}fix: /m);
  const noDocker = doctor(["docker"], { git: "exit 0" });
  assert.match(noDocker.stdout, /^✗ docker is not on the path\n {4}fix: .*(install\.sh|Docker Desktop)/m);
  const gpu = doctor(["gpu"], { ...healthy, docker: 'case "$1" in info) echo "Runtimes: runc"; exit 0;; esac' });
  assert.notEqual(gpu.status, 0);
  assert.match(gpu.stdout, /^✗ nvidia-smi reports a GPU but Docker lists no NVIDIA runtime\n {4}fix: .*nvidia/m);
  const noGpu = doctor(["gpu"], { docker: "exit 0" });
  assert.equal(noGpu.status, 0, "no GPU needs no runtime");
  const fetch = doctor(["fetch"], { git: "exit 0" });
  assert.notEqual(fetch.status, 0);
  assert.match(fetch.stdout, /^✗ curl is not on the path\n {4}fix: sudo apt-get install -y curl$/m);
  const noAtomic = doctor(["libatomic"], { ldconfig: 'echo "	libc.so.6 (libc6,x86-64) => /lib/x86_64-linux-gnu/libc.so.6"' });
  assert.notEqual(noAtomic.status, 0);
  assert.match(noAtomic.stdout, /^✗ libatomic\.so\.1 is not installed.*\n {4}fix: sudo apt install libatomic1$/m);
  const src = readRepo("scripts/doctor.sh").split("\n").filter((l) => !/^\s*(#|fail |.*fail ")/.test(l)).join("\n");
  assert.doesNotMatch(src, /apt-get install|sudo |systemctl start|usermod/, "doctor only prints fixes, it runs none");
});

// @spec DEPLOY-TOOL-017
test("a glibc below the supported floor is a warning, not a failure", () => {
  const old = doctor(["glibc"], { getconf: 'echo "glibc 2.31"' });
  assert.equal(old.status, 0);
  assert.match(old.stdout, /^! .*glibc 2\.31.*floor 2\.35/m);
  assert.doesNotMatch(old.stdout, /✗/);
});

// @spec DEPLOY-TOOL-017
test("doctor:<check> runs one check of doctor with the same output, and the tasks that need Docker depend on doctor:docker", () => {
  assert.deepEqual(task("doctor").run, ["scripts/doctor.sh"]);
  for (const c of ["docker", "gpu", "fetch", "libatomic", "glibc"]) assert.deepEqual(task(`doctor:${c}`).run, [`scripts/doctor.sh ${c}`]);
  const all = doctor([], healthy).stdout;
  for (const c of ["docker", "gpu", "fetch", "libatomic", "glibc"]) assert.ok(all.includes(doctor([c], healthy).stdout), c);
});

// ---------------------------------------------------------------------------------------------- partial installs (DEPLOY-TOOL-018)

// @spec DEPLOY-TOOL-018
test("a build that installs only some tools on purpose runs its task with auto-install off", () => {
  const docker = nonComment(readRepo("Dockerfile"));
  const runs = docker.split("\n").filter((l) => /mise run /.test(l));
  assert.ok(runs.length >= 2);
  for (const l of runs) assert.match(l, /MISE_TASK_RUN_AUTO_INSTALL=false mise run /, l);
  for (const name of ["native", "fetch", "build", "prod"]) assert.ok(dockerStage(name).split("\n").some((l) => /mise run /.test(l)), `the ${name} stage runs a task`);
  for (const [file, text] of Object.entries(workflows)) {
    const wf = parseYaml(text) as { jobs?: Record<string, { steps?: { uses?: string; run?: string; with?: Record<string, unknown> }[] }> };
    for (const job of Object.values(wf.jobs ?? {})) {
      const partial = (job.steps ?? []).some((s) => s.uses?.startsWith("jdx/mise-action@") && s.with?.install_args !== undefined);
      if (!partial) continue;
      for (const s of job.steps ?? []) if (s.run?.includes("mise run")) assert.match(s.run, /^MISE_TASK_RUN_AUTO_INSTALL=false mise run /, file);
    }
  }
});

// ---------------------------------------------------------------------------------------------- the Zig wrappers (DEPLOY-TOOL-019)

/** Runs a wrapper with a fake `zig` that prints its arguments one per line. */
function wrapper(name: string, args: string[], glibc: string | undefined) {
  const bin = mkdtempSync(join(tmpdir(), "zig-bin-"));
  writeFileSync(join(bin, "zig"), '#!/bin/sh\nfor a do printf "%s\\n" "$a"; done\n');
  chmodSync(join(bin, "zig"), 0o755);
  const env: Record<string, string> = { PATH: `${bin}:/usr/bin:/bin` };
  if (glibc !== undefined) env.ZIG_GLIBC = glibc;
  const r = spawnSync(join(repoRoot, "scripts", name), args, { encoding: "utf8", env });
  return { status: r.status, argv: r.stdout === "" ? [] : r.stdout.replace(/\n$/, "").split("\n"), stderr: r.stderr };
}

// @spec DEPLOY-TOOL-019
test("zig-cc and zig-cxx map the caller's arguments exactly and target the pinned glibc", () => {
  const args = ["-m64", "--target=x86_64-unknown-linux-gnu", "a.o", "-target", "x86_64-unknown-linux-gnu", "-fuse-ld=lld", "-B/rust/gcc-ld", "-lgcc_s", "-Wl,-znostart-stop-gc", "-Wl,--as-needed", "with space", "-o", "out"];
  const kept = ["-m64", "a.o", "-lunwind", "-Wl,--as-needed", "with space", "-o", "out"];
  const cc = wrapper("zig-cc", args, "2.35");
  assert.equal(cc.status, 0, cc.stderr);
  assert.deepEqual(cc.argv, ["cc", "-target", "x86_64-linux-gnu.2.35", ...kept]);
  const cxx = wrapper("zig-cxx", args, "2.35");
  assert.deepEqual(cxx.argv, ["c++", "-target", "x86_64-linux-gnu.2.35", ...kept]);
  assert.deepEqual(wrapper("zig-cc", ["-lgcc_s", "-lgcc_s"], "2.35").argv, ["cc", "-target", "x86_64-linux-gnu.2.35", "-lunwind", "-lunwind"], "every -lgcc_s");
});

// @spec DEPLOY-TOOL-019
test("outside the mise environment (no ZIG_GLIBC) the wrappers run nothing and say to use mise; zig-ar passes its arguments unchanged", () => {
  for (const name of ["zig-cc", "zig-cxx"]) {
    for (const glibc of [undefined, ""]) {
      const r = wrapper(name, ["a.o"], glibc);
      assert.notEqual(r.status, 0, name);
      assert.deepEqual(r.argv, [], `${name} runs nothing`);
      assert.match(r.stderr, /mise run|mise exec/);
    }
  }
  assert.deepEqual(wrapper("zig-ar", ["crs", "--target=x", "-lgcc_s", "lib.a", "b.o"], undefined).argv, ["ar", "crs", "--target=x", "-lgcc_s", "lib.a", "b.o"]);
});

// ---------------------------------------------------------------------------------------------- the release key (DEPLOY-TOOL-021)

export const MISE_RELEASE_FINGERPRINT = "24853EC9F655CE80B48E6C3A8B81C9D17413A06D";
/** The primary key's fingerprint and expiry (seconds since the epoch, 0 = none) of an armored key file. */
function keyInfo(file: string): { fingerprint: string; expires: number } {
  const home = mkdtempSync(join(tmpdir(), "gpg-show-"));
  const out = execFileSync("gpg", ["--homedir", home, "--batch", "--with-colons", "--show-keys", file], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  const lines = out.split("\n");
  const pub = lines.findIndex((l) => l.startsWith("pub:"));
  const fpr = lines.slice(pub + 1).find((l) => l.startsWith("fpr:"))!.split(":")[9]!;
  return { fingerprint: fpr, expires: Number(lines[pub]!.split(":")[6] || 0) };
}
const keyProblems = (info: { fingerprint: string; expires: number }, now: number): string[] => {
  const out: string[] = [];
  if (info.fingerprint !== MISE_RELEASE_FINGERPRINT) out.push(`scripts/mise-release-key.asc: primary key ${info.fingerprint}, expected ${MISE_RELEASE_FINGERPRINT}`);
  if (info.expires !== 0 && info.expires - now < 90 * 86400) out.push(`scripts/mise-release-key.asc: the key expires ${new Date(info.expires * 1000).toISOString().slice(0, 10)}, within 90 days; refresh it from mise's documentation or keys.openpgp.org`);
  return out;
};

// @spec DEPLOY-TOOL-021
test("the committed mise release key is the pinned key and does not expire within 90 days", () => {
  const now = Math.floor(Date.now() / 1000);
  const info = keyInfo(join(repoRoot, "scripts/mise-release-key.asc"));
  assert.deepEqual(keyProblems(info, now), []);
  assert.equal(keyProblems({ ...info, fingerprint: "0".repeat(40) }, now).length, 1, "another key fails");
  assert.equal(keyProblems(info, info.expires - 89 * 86400).length, 1, "expiring within 90 days fails");
  assert.equal(keyProblems(info, info.expires - 91 * 86400).length, 0);
});

// ---------------------------------------------------------------------------------------------- package.json (DEPLOY-REPO-002)

const workspacePackageJsons = (): string[] => ["package.json", ...["packages", "services"].flatMap((d) => readdirSync(join(repoRoot, d)).map((p) => `${d}/${p}/package.json`).filter((f) => existsSync(join(repoRoot, f))))];
const packageJsonProblems = (files: [string, string][]): string[] => {
  const out: string[] = [];
  for (const [file, text] of files) {
    const p = JSON.parse(text) as Record<string, unknown>;
    if ("scripts" in p) out.push(`${file}: has a scripts key; commands are mise.toml tasks`);
    if (file === "package.json") {
      if (!/^pnpm@\d+\.\d+\.\d+$/.test(String(p.packageManager))) out.push(`${file}: packageManager is not an exact pnpm@x.y.z`);
      if ("engines" in p) out.push(`${file}: has an engines field; mise.toml decides the Node version`);
    }
  }
  return out;
};

// @spec DEPLOY-REPO-002
test("no workspace package.json has scripts; the root pins pnpm exactly through packageManager and has no engines", () => {
  const files = workspacePackageJsons().map((f) => [f, readRepo(f)] as [string, string]);
  assert.ok(files.length > 10);
  assert.deepEqual(packageJsonProblems(files), []);
  assert.deepEqual(packageJsonProblems([["services/x/package.json", '{"name":"x","scripts":{"dev":"tsx"}}']]), ["services/x/package.json: has a scripts key; commands are mise.toml tasks"]);
  assert.equal(packageJsonProblems([["package.json", '{"packageManager":"pnpm@12","engines":{"node":">=26"}}']]).length, 2);
});

// ---------------------------------------------------------------------------------------------- one version (DEPLOY-REPO-009)

/** The Cargo manifests that hold or inherit a version: the two workspace roots, every crate of `crates/` and the examples workspace's members. */
const cargoManifests = (): string[] => [
  "Cargo.toml",
  ...readdirSync(join(repoRoot, "crates")).map((c) => `crates/${c}/Cargo.toml`).filter((f) => existsSync(join(repoRoot, f))),
  "examples/Cargo.toml",
  ...workspaceMembers(readRepo("examples/Cargo.toml")).map((m) => `examples/${m}/Cargo.toml`),
];
/** Whether a manifest's `[package]` takes its version from the workspace: `version.workspace = true` or `version = { workspace = true }`. */
const inheritsVersion = (text: string): boolean => {
  let section = "";
  for (const line of text.split("\n")) {
    const h = /^\s*\[([^\]]+)\]\s*$/.exec(line);
    if (h) { section = h[1]!.trim(); continue; }
    if (section === "package" && /^\s*version(\.workspace\s*=\s*true|\s*=\s*\{\s*workspace\s*=\s*true\s*\})\s*(#.*)?$/.test(line)) return true;
  }
  return false;
};
/**
 * Where a version differs from the root `package.json`'s: a workspace `package.json`, the root `Cargo.toml`'s
 * `[workspace.package] version`, a crate of `crates/` that does not inherit it, and an example crate's own `version`.
 */
const versionProblems = (files: [string, string][]): string[] => {
  const root = files.find(([f]) => f === "package.json");
  const version = root ? (JSON.parse(root[1]) as { version?: unknown }).version : undefined;
  if (typeof version !== "string" || !/^\d+\.\d+\.\d+$/.test(version)) return ["package.json: version is not an exact x.y.z"];
  const out: string[] = [];
  for (const [file, text] of files) {
    if (file.endsWith("package.json")) {
      const own = (JSON.parse(text) as { version?: unknown }).version;
      if (own !== version) out.push(`${file}: version is ${JSON.stringify(own)}, the root package.json's is "${version}"`);
    } else if (file === "Cargo.toml") {
      const own = tomlString(text, "version", "workspace.package");
      if (own !== version) out.push(`${file}: [workspace.package] version is ${JSON.stringify(own)}, the root package.json's is "${version}"`);
    } else if (file.startsWith("crates/")) {
      if (!inheritsVersion(text) || tomlString(text, "version", "package") !== undefined) out.push(`${file}: [package] does not take its version from the workspace (version.workspace = true)`);
    } else if (/^\s*\[package\]/m.test(text)) {
      const own = tomlString(text, "version", "package");
      if (own !== version) out.push(`${file}: [package] version is ${JSON.stringify(own)}, the root package.json's is "${version}"`);
    }
  }
  return out;
};

// @spec DEPLOY-REPO-009
test("every workspace package.json and every crate has the root package.json's version: the crates of crates/ inherit it from the root Cargo.toml", () => {
  const files = [...workspacePackageJsons(), ...cargoManifests()].map((f) => [f, readRepo(f)] as [string, string]);
  assert.equal(files.filter(([f]) => f.endsWith("package.json")).length, 23);
  assert.equal(files.filter(([f]) => f.startsWith("crates/")).length, 10);
  assert.deepEqual(files.filter(([f]) => f.startsWith("examples/")).map(([f]) => f), ["examples/Cargo.toml", "examples/modules/rust/Cargo.toml", "examples/rust-bus/Cargo.toml"]);
  assert.deepEqual(versionProblems(files), []);
});

// @spec DEPLOY-REPO-009
test("the version check fails, naming the file, for each kind of second version", () => {
  const ok: [string, string][] = [
    ["package.json", '{"version":"1.2.3"}'],
    ["services/x/package.json", '{"name":"x","version":"1.2.3"}'],
    ["Cargo.toml", '[workspace]\nmembers = ["crates/*"]\n\n[workspace.package]\nversion = "1.2.3"\n'],
    ["crates/a/Cargo.toml", '[package]\nname = "a"\nversion.workspace = true\n\n[dependencies]\nserde = { version = "1" }\n'],
    ["crates/b/Cargo.toml", '[package]\nname = "b"\nversion = { workspace = true }\n'],
    ["examples/Cargo.toml", '[workspace]\nmembers = ["e"]\n'],
    ["examples/e/Cargo.toml", '[package]\nname = "e"\nversion = "1.2.3"\n'],
  ];
  assert.deepEqual(versionProblems(ok), []);
  const withFile = (file: string, text: string): string[] => versionProblems(ok.map(([f, t]) => [f, f === file ? text : t]));
  assert.deepEqual(withFile("services/x/package.json", '{"name":"x","version":"1.2.4"}'), ['services/x/package.json: version is "1.2.4", the root package.json\'s is "1.2.3"']);
  assert.deepEqual(withFile("services/x/package.json", '{"name":"x"}'), ['services/x/package.json: version is undefined, the root package.json\'s is "1.2.3"']);
  assert.deepEqual(withFile("Cargo.toml", '[workspace]\nmembers = ["crates/*"]\n\n[workspace.package]\nversion = "1.2.4"\n'), ['Cargo.toml: [workspace.package] version is "1.2.4", the root package.json\'s is "1.2.3"']);
  assert.deepEqual(withFile("Cargo.toml", '[workspace]\nmembers = ["crates/*"]\n'), ['Cargo.toml: [workspace.package] version is undefined, the root package.json\'s is "1.2.3"']);
  assert.deepEqual(withFile("crates/a/Cargo.toml", '[package]\nname = "a"\nversion = "1.2.3"\n'), ["crates/a/Cargo.toml: [package] does not take its version from the workspace (version.workspace = true)"]);
  assert.deepEqual(withFile("crates/a/Cargo.toml", '[package]\nname = "a"\n'), ["crates/a/Cargo.toml: [package] does not take its version from the workspace (version.workspace = true)"]);
  assert.deepEqual(withFile("examples/e/Cargo.toml", '[package]\nname = "e"\nversion = "0.0.1"\n'), ['examples/e/Cargo.toml: [package] version is "0.0.1", the root package.json\'s is "1.2.3"']);
  assert.deepEqual(withFile("package.json", '{"version":"^1.2.3"}'), ["package.json: version is not an exact x.y.z"]);
  // The root's version moving alone is a problem of every file that still holds the old one.
  assert.equal(withFile("package.json", '{"version":"2.0.0"}').length, 3);
});

// ---------------------------------------------------------------------------------------------- the image (DEPLOY-IMG-001, DEPLOY-IMG-006)

// @spec DEPLOY-IMG-006
test("the Dockerfile runs no cargo, pnpm, npm, corepack or tsc of its own and builds through mise tasks", () => {
  const code = nonComment(readRepo("Dockerfile"));
  const runs = code.split(/\n(?=[A-Z]+\s)/).filter((i) => i.startsWith("RUN "));
  for (const r of runs) assert.doesNotMatch(r.replace(/MISE_[A-Z_]+=\S+\s+/g, ""), /(^|[\s;&|])(cargo|pnpm|npm|npx|corepack|tsc)\s/, r);
  assert.match(code, /mise run build:native/);
  assert.match(code, /mise run stage:runtime/);
  assert.match(code, /mise run install:prod/);
  // versions: only ARG MISE_VERSION and the runtime node: tag (both held by DEPLOY-TOOL-002)
  const versions = [...code.matchAll(/\b\d+\.\d+\.\d+\b/g)].map((m) => m[0]);
  const min = tomlString(miseToml, "min_version"), node = tomlString(miseToml, "node", "tools");
  assert.deepEqual([...new Set(versions)].toSorted(), [min, node].toSorted(), "no other toolchain version");
});

/** The Dockerfile's instructions of one stage (comments dropped, continuation lines joined), one per line. */
function dockerStage(name: string, dockerfile = readRepo("Dockerfile")): string {
  const code = nonComment(dockerfile).replace(/\\\n/g, " ");
  const at = code.search(new RegExp(`^FROM \\S+ AS ${name}$`, "m"));
  assert.ok(at >= 0, `stage ${name}`);
  const rest = code.slice(at + 1);
  const next = rest.search(/^FROM /m);
  return next < 0 ? code.slice(at) : code.slice(at, at + 1 + next);
}
const dockerStageNames = (dockerfile = readRepo("Dockerfile")): string[] => [...nonComment(dockerfile).matchAll(/^FROM \S+ AS (\S+)$/gm)].map((m) => m[1]!);

// @spec DEPLOY-IMG-001
test("the Dockerfile's stages, in order: toolchain, native, fetch, build, manifests, prod and runtime, each from the stage it needs", () => {
  assert.deepEqual(dockerStageNames(), ["toolchain", "native", "fetch", "build", "manifests", "prod", "runtime"]);
  const toolchain = dockerStage("toolchain");
  assert.match(toolchain, /^FROM debian:13\.\d+-slim AS toolchain$/m);
  assert.match(toolchain, /apt-get install -y --no-install-recommends ca-certificates curl gnupg libatomic1/);
  assert.match(toolchain, /fetch-mise\.sh "\$MISE_VERSION" \/usr\/local\/bin\/mise/);
  assert.doesNotMatch(toolchain, /build-essential|gcc|clang/);
  const native = dockerStage("native");
  assert.match(native, /^FROM toolchain AS native$/m);
  assert.match(native, /^RUN mise install --locked rust zig$/m);
  // mise install reads Zig's version and the locked downloads from mise.toml and mise.lock, so they are copied first.
  const install = native.search(/^RUN mise install --locked rust zig$/m);
  for (const f of ["rust-toolchain.toml", "mise.toml", "mise.lock"]) {
    const copy = native.search(new RegExp(`^COPY [^\\n]*(?<=\\s)${f.replace(/\./g, "\\.")}(?=\\s)[^\\n]*$`, "m"));
    assert.ok(copy >= 0 && copy < install, `the native stage copies ${f} before mise install --locked rust zig`);
  }
  assert.match(native, /COPY scripts\/zig-cc scripts\/zig-cxx scripts\/zig-ar/);
  for (const c of ["/root/.local/share/mise/cargo/registry", "/root/.local/share/mise/zig-cache", "/app/target"]) assert.ok(native.includes(`--mount=type=cache,target=${c}`), c);
  assert.doesNotMatch(native, /package\.json|install --locked node|napi/);
  const fetch = dockerStage("fetch");
  assert.match(fetch, /^FROM toolchain AS fetch$/m);
  assert.match(fetch, /^RUN mise install --locked node pnpm$/m);
  const build = dockerStage("build");
  assert.match(build, /^FROM fetch AS build$/m);
  assert.match(build, /COPY --from=native \/app\/packages\/bus\/native\/cohost-bus\.linux-x64-gnu\.node \.\/packages\/bus\/native\//);
  assert.match(build, /COPY --from=native \/app\/build\/native \.\/build\/native/);
  assert.match(build, /^COPY scripts\/stage-runtime\.mjs \.\/scripts\/$/m, "the script the task runs is copied into the stage");
  assert.match(build, /^RUN .*mise run stage:runtime$/m);
  assert.match(dockerStage("manifests"), /^FROM toolchain AS manifests$/m);
  assert.match(dockerStage("prod"), /^FROM fetch AS prod$/m);
  const runtime = dockerStage("runtime");
  assert.match(runtime, /^FROM node:\S+-trixie-slim AS runtime$/m);
  assert.doesNotMatch(runtime, /COPY --from=build \/app \/app|COPY --from=\S+ \/app \/app/, "no copy of the whole workspace");
  assert.doesNotMatch(runtime, /mise|cargo|zig/i);
});

// @spec DEPLOY-IMG-009
test("the fetch stage fetches the lockfile's packages after copying only the lockfile and the workspace file, before any workspace package; build and prod start from it", () => {
  const fetch = dockerStage("fetch").split("\n").filter(Boolean);
  const at = (re: RegExp) => fetch.findIndex((i) => re.test(i));
  const tools = at(/^RUN mise install --locked node pnpm$/), run = at(/^RUN .*mise run install:fetch$/);
  assert.ok(tools >= 0 && run > tools, "install:fetch follows the tool install");
  const between = fetch.slice(tools + 1, run);
  assert.equal(between.length, 1, "one instruction between the tool install and the fetch");
  assert.match(between[0]!, /^COPY pnpm-lock\.yaml pnpm-workspace\.yaml \.\/$|^COPY pnpm-workspace\.yaml pnpm-lock\.yaml \.\/$/, "only the lockfile and the workspace file are copied");
  assert.match(fetch[run]!, /MISE_TASK_RUN_AUTO_INSTALL=false mise run install:fetch$/);
  assert.ok(!fetch.some((i) => /^COPY (packages|services) /.test(i)), "no workspace package is copied into the fetch stage");
  const build = dockerStage("build").split("\n").filter(Boolean);
  assert.ok(build.findIndex((i) => i.startsWith("COPY packages ")) > 0 && build.findIndex((i) => i.startsWith("COPY services ")) > 0, "the build stage copies packages/ and services/ itself");
  assert.doesNotMatch(dockerStage("build"), /--force/, "no forced task run");
  assert.match(dockerStage("build"), /^FROM fetch AS build$/m);
  assert.match(dockerStage("prod"), /^FROM fetch AS prod$/m);
});

// @spec DEPLOY-IMG-011, DEPLOY-IMG-003
test("the prod stage copies the manifests over the fetch stage's files and runs install:prod, and the Dockerfile never prunes or deploys", () => {
  const prod = dockerStage("prod").split("\n").filter(Boolean);
  const copy = prod.findIndex((i) => /^COPY --from=manifests \S+ \.\/?$/.test(i));
  const install = prod.findIndex((i) => /^RUN MISE_TASK_RUN_AUTO_INSTALL=false mise run install:prod$/.test(i));
  assert.ok(copy >= 0 && install > copy, `install:prod runs after the manifests are copied: ${prod.join(" | ")}`);
  assert.ok(!prod.some((i) => /^COPY (packages|services) /.test(i)), "no source reaches the prod stage");
  assert.doesNotMatch(nonComment(readRepo("Dockerfile")), /\bprune\b|pnpm deploy|\bdeploy --prod/);
});

// @spec DEPLOY-IMG-012
test("the manifests stage keeps the package.json directly under each packages/* and services/* directory and nothing else", () => {
  const stage = dockerStage("manifests").split("\n").filter(Boolean);
  assert.match(stage[0]!, /^FROM toolchain AS manifests$/);
  const copies = stage.filter((i) => i.startsWith("COPY "));
  assert.deepEqual(copies.map((c) => c.split(/\s+/).slice(1, -1).join(" ")).toSorted(), ["packages", "services"], "it copies packages/ and services/ and nothing else");
  assert.ok(stage.every((i) => !i.startsWith("COPY --from")), "from the build context");
  const run = stage.find((i) => i.startsWith("RUN "));
  assert.ok(run, "a RUN filters the copies");
  assert.doesNotMatch(run!, /\b(mise|pnpm|npm|cargo)\b/, "a filesystem command, not a build step");
  const dest = /^COPY packages (\S+)$/.exec(copies.find((c) => c.startsWith("COPY packages "))!)![1]!.replace(/\/packages\/?$/, "");
  const root = mkdtempSync(join(tmpdir(), "manifests-"));
  try {
    const put = (f: string) => { mkdirSync(join(root, f, ".."), { recursive: true }); writeFileSync(join(root, f), f.endsWith(".json") ? "{}" : "x"); };
    for (const f of ["packages/a/package.json", "packages/a/src/x.ts", "packages/a/dist/x.js", "packages/a/test/fixtures/package.json", "packages/a/native/x.node", "services/b/package.json", "services/b/proto/p.proto", "services/b/ui/src/y.tsx", "services/c/readme.md", "services/c/tsconfig.json"]) put(f);
    const r = spawnSync("sh", ["-c", run!.replace(/^RUN /, "").replaceAll(dest, root)], { encoding: "utf8" });
    assert.equal(r.status, 0, r.stderr);
    const left = readdirSync(root, { recursive: true, withFileTypes: true }).map((e) => ({ p: join(e.parentPath, e.name).slice(root.length + 1), dir: e.isDirectory() }));
    assert.deepEqual(left.filter((e) => !e.dir).map((e) => e.p).toSorted(), ["packages/a/package.json", "services/b/package.json"]);
    assert.deepEqual(left.filter((e) => e.dir).map((e) => e.p).toSorted(), ["packages", "packages/a", "services", "services/b"], "directories left empty are gone, the project directories stay");
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

// @spec DEPLOY-IMG-014
test("the runtime stage copies the production node_modules and the manifests from prod before the built output from build", () => {
  const runtime = dockerStage("runtime").split("\n").filter(Boolean);
  const from = (stage: string, what: RegExp) => runtime.findIndex((i) => new RegExp(`^COPY --from=${stage} `).test(i) && what.test(i));
  const nodeModules = from("prod", /\/app\/node_modules /), manifests = from("prod", /\/app\/package\.json /), packages = from("prod", /\/app\/packages /), services = from("prod", /\/app\/services /);
  const output = from("build", /\/app\/build\/runtime /);
  for (const [n, i] of Object.entries({ nodeModules, manifests, packages, services, output })) assert.ok(i >= 0, `the runtime stage copies ${n}: ${runtime.join(" | ")}`);
  assert.ok(Math.max(nodeModules, manifests, packages, services) < output, "the built output is the last copy");
  assert.match(runtime[manifests]!, /pnpm-workspace\.yaml/, "the workspace file marks the workspace root");
});

/** What moves pnpm's store or cache: a cache mount on the build's fetch or install, a store option, an environment variable, or a setting of the workspace file or an `.npmrc`. */
function storeProblems(dockerfile: string, workspaceYaml: string, npmrc: string | null): string[] {
  const out: string[] = [];
  const code = nonComment(dockerfile).replace(/\\\n/g, " ");
  const start = code.search(/^FROM toolchain AS fetch$/m);
  const end = code.search(/^FROM \S+ AS runtime$/m);
  for (const i of code.slice(start, end).split("\n").filter((l) => /^RUN .*(install:fetch|install:prod|stage:runtime|build:ts)/.test(l))) {
    if (/--mount=type=cache/.test(i)) out.push(`a cache mount on: ${i}`);
  }
  if (/store-dir/i.test(code)) out.push("the Dockerfile names store-dir");
  const env = /\b(HOME|PNPM_\w+|XDG_\w+)\b|\bnpm_config_\w+/i.exec(code);
  if (env) out.push(`the Dockerfile names ${env[0]}`);
  for (const [file, text] of [["pnpm-workspace.yaml", workspaceYaml], [".npmrc", npmrc ?? ""]] as const) {
    if (/^\s*(store-?dir|cache-?dir)\s*[:=]/im.test(text)) out.push(`${file} sets a store or cache directory`);
  }
  return out;
}

// @spec DEPLOY-IMG-010
test("the Dockerfile keeps pnpm's store at its default location: no cache mount, store option, store-moving variable or setting", () => {
  const npmrc = existsSync(join(repoRoot, ".npmrc")) ? readRepo(".npmrc") : null;
  assert.deepEqual(storeProblems(readRepo("Dockerfile"), readRepo("pnpm-workspace.yaml"), npmrc), []);
  const df = "FROM toolchain AS fetch\nRUN mise run install:fetch\nFROM node:1.2.3 AS runtime\n";
  assert.deepEqual(storeProblems(df, "packages:\n", null), []);
  const bad = (text: string) => storeProblems(df.replace("RUN mise run install:fetch", text), "packages:\n", null).length;
  assert.ok(bad("RUN --mount=type=cache,target=/x mise run install:fetch") > 0, "a cache mount");
  assert.ok(bad("RUN mise run install:fetch --store-dir /app/s") > 0, "--store-dir");
  assert.ok(bad("ENV HOME=/app\nRUN mise run install:fetch") > 0, "HOME");
  assert.ok(bad("ENV PNPM_HOME=/app/p\nRUN mise run install:fetch") > 0, "PNPM_HOME");
  assert.ok(bad("ENV NPM_CONFIG_STORE_DIR=/app/s\nRUN mise run install:fetch") > 0, "an upper-case npm_config variable");
  assert.ok(bad("ENV npm_config_cache=/app/c\nRUN mise run install:fetch") > 0, "a lower-case npm_config variable");
  assert.ok(storeProblems(df, "storeDir: /app/store\n", null).length > 0, "storeDir in pnpm-workspace.yaml");
  assert.ok(storeProblems(df, "cacheDir: /app/c\n", null).length > 0, "cacheDir in pnpm-workspace.yaml");
  assert.ok(storeProblems(df, "packages:\n", "store-dir=/app/s\n").length > 0, "store-dir in .npmrc");
  assert.ok(storeProblems(df, "packages:\n", "cache-dir = /app/c\n").length > 0, "cache-dir in .npmrc");
});

// @spec DEPLOY-IMG-007
test("the prod stage deletes onnxruntime-node's other platforms' binaries in a RUN of its own after install:prod, keeps linux/x64 alone, and fails the build on a layout it does not expect", () => {
  const instructions = dockerStage("prod").split("\n").filter(Boolean);
  const buildTs = instructions.findIndex((i) => /^RUN .*mise run install:prod\b/.test(i));
  const prune = instructions.findIndex((i) => /^RUN .*onnxruntime-node/.test(i));
  assert.ok(buildTs >= 0, "the prod stage runs install:prod");
  assert.ok(prune > buildTs, "a RUN that names onnxruntime-node follows the install:prod RUN");
  assert.doesNotMatch(instructions[buildTs]!, /onnxruntime-node/, "the deletion is a RUN of its own, not part of install:prod");
  const command = instructions[prune]!.replace(/^RUN /, "");
  assert.ok(command.includes("/app/node_modules"), "the command works under the workspace's node_modules");

  /** Run the Dockerfile's command over a fixture workspace: `layouts` maps each `bin/napi-v<N>` directory to the `<platform>/<arch>` directories it holds, each with one file. */
  const runOver = (layouts: Record<string, string[]> | null, failingRm = false) => {
    const root = mkdtempSync(join(tmpdir(), "onnx-prune-"));
    try {
      const pkg = join(root, "node_modules/.pnpm/onnxruntime-node@1.2.3/node_modules/onnxruntime-node");
      for (const [napi, dirs] of Object.entries(layouts ?? {})) {
        for (const d of dirs) {
          mkdirSync(join(pkg, "bin", napi, d), { recursive: true });
          writeFileSync(join(pkg, "bin", napi, d, "onnxruntime_binding.node"), "x");
        }
      }
      if (layouts === null) mkdirSync(join(root, "node_modules/.pnpm"), { recursive: true });
      const bin = join(root, "bin");
      mkdirSync(bin);
      if (failingRm) { writeFileSync(join(bin, "rm"), "#!/bin/sh\nexit 1\n"); chmodSync(join(bin, "rm"), 0o755); }
      const env = { ...process.env, PATH: failingRm ? `${bin}:${process.env.PATH}` : process.env.PATH };
      const r = spawnSync("sh", ["-c", command.replaceAll("/app/node_modules", join(root, "node_modules"))], { encoding: "utf8", env });
      const left = existsSync(join(pkg, "bin"))
        ? readdirSync(join(pkg, "bin"), { recursive: true }).map(String).toSorted()
        : [];
      return { status: r.status, left };
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  };
  const full = ["linux/x64", "linux/arm64", "darwin/arm64", "win32/x64", "win32/arm64"];
  const kept = ["napi-v6", "napi-v6/linux", "napi-v6/linux/x64", "napi-v6/linux/x64/onnxruntime_binding.node"];

  const all = runOver({ "napi-v6": full });
  assert.equal(all.status, 0, "the full layout is pruned");
  assert.deepEqual(all.left, kept, "only linux/x64 and its file remain, and no empty platform directory");
  assert.notEqual(runOver({ "napi-v6": ["linux/arm64", "darwin/arm64"] }).status, 0, "no linux/x64 fails the build");
  assert.notEqual(runOver({ "napi-v6": ["linux/x64"] }).status, 0, "nothing to delete fails the build");
  assert.notEqual(runOver(null).status, 0, "no package directory fails the build");
  assert.notEqual(runOver({ "napi-v6": full }, true).status, 0, "a delete that fails fails the build");
  const two = runOver({ "napi-v3": ["linux/x64"], "napi-v6": full });
  assert.equal(two.status, 0, "nothing to delete in one napi-v directory is no failure while another has something");
  assert.deepEqual(two.left, ["napi-v3", "napi-v3/linux", "napi-v3/linux/x64", "napi-v3/linux/x64/onnxruntime_binding.node", ...kept].toSorted());
});

// @spec DEPLOY-TOOL-022
test("the test tasks run through test-env.sh, which gives the run temporary data and config directories and removes them", () => {
  for (const name of ["test", "test:only", "test:file", "test:launch", "test:live", "test:conformance"]) {
    for (const line of name === "test:conformance" || name === "test:live" ? task(name).run.slice(-1) : task(name).run) assert.match(line, name === "test:launch" ? /^scripts\/test-env\.sh cargo test / : /^scripts\/test-env\.sh node /, `${name}: ${line}`);
  }
  const script = join(repoRoot, "scripts", "test-env.sh");
  const probe = "for k in COHOST_DATA_DIR CONFIG_DIR COHOST_ENV_FILE COHOST_KEY_FILE COHOST_TEST_ENV; do printf '%s=%s\\n' \"$k\" \"${!k}\"; done; ls \"$CONFIG_DIR\"; exit 3";
  const r = spawnSync(script, ["bash", "-c", probe], { encoding: "utf8", cwd: repoRoot, env: { PATH: process.env.PATH!, COHOST_DATA_DIR: "/owner/data", CONFIG_DIR: "/owner/config", COHOST_KEY_FILE: "/owner/master.key" } });
  assert.equal(r.status, 3, `the command's status is the run's status: ${r.stderr}`);
  const vars = Object.fromEntries(r.stdout.split("\n").filter((l) => l.includes("=")).map((l) => l.split("=") as [string, string]));
  const data = vars.COHOST_DATA_DIR!;
  const conf = vars.CONFIG_DIR!;
  assert.ok(data && conf && data !== conf, r.stdout);
  for (const dir of [data, conf]) assert.ok(dir.startsWith(tmpdir()) || dir.startsWith("/tmp"), `${dir} is a temporary directory`);
  assert.ok(!data.startsWith(repoRoot) && !conf.startsWith(repoRoot));
  assert.equal(vars.COHOST_ENV_FILE, "", "no env file is pointed at: cohost reads none");
  assert.equal(vars.COHOST_KEY_FILE, join(conf, "master.key"), "no test reads or creates the owner's master key");
  assert.equal(vars.COHOST_TEST_ENV, "1", "the store refuses its default key path under the test environment (STORE-KEY-001)");
  const examples = readdirSync(join(repoRoot, "config")).filter((f) => f.includes(".example.")).toSorted();
  for (const f of examples) assert.ok(r.stdout.split("\n").includes(f), `${f} copied`);
  assert.equal(existsSync(data), false, "the data directory is removed");
  assert.equal(existsSync(conf), false, "the config directory is removed");
});

/** Test sources: every `.ts` and `.tsx` file under a `test` directory of a package or a service, recursively. */
function testSources(): string[] {
  const out: string[] = [];
  const walk = (dir: string) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const p = join(dir, entry.name);
      if (entry.isDirectory()) { if (entry.name !== "node_modules") walk(p); }
      else if (/\.tsx?$/.test(entry.name)) out.push(p);
    }
  };
  for (const top of ["packages", "services"]) {
    for (const d of readdirSync(join(repoRoot, top))) if (existsSync(join(repoRoot, top, d, "test"))) walk(join(repoRoot, top, d, "test"));
  }
  return out;
}

/** The object literal whose `{` is at `open`, braces matched. */
function literalAt(text: string, open: number): string {
  let depth = 0;
  let i = open;
  for (; i < text.length; i++) {
    if (text[i] === "{") depth++;
    else if (text[i] === "}" && --depth === 0) break;
  }
  return text.slice(open, i + 1);
}

const around = (text: string, from: number, to: number): string => text.slice(Math.max(0, from - 400), to + 400);
const lineOf = (text: string, at: number): number => text.slice(0, at).split("\n").length;

/**
 * Each environment a test builds as an object literal, with its line and the text around it: a literal assigned to `env`
 * (`env: {…}`, `env = {…}`), and a literal assigned to a variable that is then passed as `env: <name>`, whose text around also
 * holds the text around that use.
 */
function envLiterals(text: string): { line: number; body: string; around: string }[] {
  const out: { line: number; body: string; around: string }[] = [];
  for (const m of text.matchAll(/\benv\s*[:=]\s*\{/g)) {
    const body = literalAt(text, m.index + m[0].length - 1);
    out.push({ line: lineOf(text, m.index), body, around: around(text, m.index, m.index + body.length) });
  }
  for (const use of text.matchAll(/\benv\s*:\s*([A-Za-z_$][\w$]*)\b/g)) {
    const name = use[1]!;
    if (name === "env" || name === "process") continue; // `env: env` is the literal above; `env: process.env` builds nothing
    const decl = new RegExp(`\\b(?:const|let|var)\\s+${name.replace(/\$/g, "\\$")}\\s*(?::[^=]+)?=\\s*\\{`).exec(text);
    if (!decl) continue;
    const body = literalAt(text, decl.index + decl[0].length - 1);
    out.push({ line: lineOf(text, decl.index), body, around: `${around(text, decl.index, decl.index + body.length)}\n${around(text, use.index, use.index + use[0].length)}` });
  }
  return out;
}

// The programs that open the settings store, as a test names them to start them.
const STORE_PROGRAMS = /dashboard["', /]+dist["', /]+unlock-link\.js|target["', /]+release["', /]+cohost|store["', /]+dist["', /]+cli|control["', /]+dist["', /]+(?:cli|run-unit)\.js|mise run (?:config:[a-z]|app\b|dashboard:unlock\b|deliver\b|cohostctl\b)/;

/**
 * The lines of `text` holding an environment built from scratch within 400 characters of a store-opening program (the spawn
 * call, or the function that builds the environment for it) and naming no `COHOST_KEY_FILE`. An environment that spreads
 * another (`...process.env`, or a test's own environment that already holds the key) is not from scratch, and one that points
 * the installer's `MISE` at a stub runs no real task.
 */
function keyFileOffenders(text: string): number[] {
  return envLiterals(text)
    .filter(({ body, around: near }) => !/\.\.\.\s*[A-Za-z_$]/.test(body) && !/\bMISE\s*:/.test(body) && STORE_PROGRAMS.test(near) && !/\bCOHOST_KEY_FILE\b/.test(body))
    .map((e) => e.line);
}

// @spec DEPLOY-TOOL-022
test("a test that starts a store-opening program with an environment of its own names COHOST_KEY_FILE in it", () => {
  const offenders: string[] = [];
  for (const f of testSources()) {
    if (rel(f) === "packages/config/test/toolchain.test.ts") continue; // this file's own samples
    for (const line of keyFileOffenders(readFileSync(f, "utf8"))) offenders.push(`${rel(f)}:${line}`);
  }
  assert.deepEqual(offenders, [], "an environment built from scratch drops test-env.sh's COHOST_KEY_FILE, so the program would use ~/.config/cohost/master.key");
});

// @spec DEPLOY-TOOL-022
test("the environment scan flags a hand-built environment with no COHOST_KEY_FILE beside a store program, and nothing else", () => {
  const dash = 'spawn(bin, [join(repo, "target", "release", "cohost")], {\n  env: { PATH: process.env.PATH, COHOST_DATA_DIR: d },\n});';
  assert.deepEqual(keyFileOffenders(`x;\n${dash}`), [3]);
  assert.deepEqual(keyFileOffenders(dash.replace("COHOST_DATA_DIR: d", "COHOST_DATA_DIR: d, COHOST_KEY_FILE: k")), []);
  assert.deepEqual(keyFileOffenders(dash.replace("PATH: process.env.PATH", "...process.env")), []);
  assert.deepEqual(keyFileOffenders('spawnSync("sh", [script], { env: { PATH: process.env.PATH } });'), [], "no store program nearby");
  assert.deepEqual(keyFileOffenders('const env = {\n  PATH: process.env.PATH,\n};\nspawnSync("mise", ["run", "x"]); // mise run config:import'), [1]);
  assert.deepEqual(keyFileOffenders('spawnSync("sh", ["-c", "mise run deliver"], { env: { HOME: h } });'), [1], "an environment with no PATH counts too");
  const viaName = 'const childEnv: Record<string, string> = { COHOST_DATA_DIR: d };\nconst x = 1;\nspawn(node, [join(repo, "packages", "control", "dist", "cli.js")], { env: childEnv });';
  assert.deepEqual(keyFileOffenders(viaName), [1], "a literal passed by name as env");
  assert.deepEqual(keyFileOffenders(viaName.replace("COHOST_DATA_DIR: d", "COHOST_KEY_FILE: k")), []);
  for (const t of ["mise run app", "mise run deliver", "mise run cohostctl -- launch"]) assert.match(t, STORE_PROGRAMS, t);
  assert.deepEqual(keyFileOffenders('runBlock("t", "x", { env: { MISE: stub.mise } }); // mise run config:token'), [], "a stub mise");
  assert.deepEqual(keyFileOffenders(dash.replace("PATH: process.env.PATH", "...d.env")), [], "a test's own environment, already checked");
});

/**
 * The lines of `text` that point the data directory or the key file somewhere (`COHOST_DATA_DIR`, `COHOST_KEY_FILE`) without
 * the test environment that makes them count (`COHOST_TEST_ENV`, config CFG-DIR-006, settings-store STORE-KEY-001): an
 * environment built from scratch that names either and not `COHOST_TEST_ENV`, and an assignment of either into `process.env`
 * (`process.env.X =`, `Object.assign(process.env, {…})`, a `setEnv("X", …)` helper) in a file that never names
 * `COHOST_TEST_ENV`. Outside scripts/test-env.sh such a test would use the checkout's data/ or the owner's key file.
 */
function testEnvOffenders(text: string): number[] {
  const out = new Set<number>();
  for (const e of envLiterals(text)) {
    if (/\.\.\.\s*[A-Za-z_$]/.test(e.body)) continue;
    if (/\bCOHOST_(?:DATA_DIR|KEY_FILE)\b/.test(e.body) && !/\bCOHOST_TEST_ENV\b/.test(e.body)) out.add(e.line);
  }
  if (!/\bCOHOST_TEST_ENV\b/.test(text)) {
    const assignment = /process\.env\.COHOST_(?:DATA_DIR|KEY_FILE)\s*=(?!=)|Object\.assign\(\s*process\.env\s*,\s*\{[^}]*\bCOHOST_(?:DATA_DIR|KEY_FILE)\b|setEnv\(\s*["']COHOST_(?:DATA_DIR|KEY_FILE)["']/g;
    for (const m of text.matchAll(assignment)) out.add(lineOf(text, m.index));
  }
  return [...out].toSorted((a, b) => a - b);
}

// @spec CFG-DIR-006, STORE-KEY-001, DEPLOY-TOOL-022
test("a test that sets COHOST_DATA_DIR or COHOST_KEY_FILE sets COHOST_TEST_ENV with it, so it holds outside scripts/test-env.sh", () => {
  const offenders: string[] = [];
  const files = [...testSources(), join(repoRoot, "packages", "testing", "src", "boot-projection.ts")];
  for (const f of files) {
    if (rel(f) === "packages/config/test/toolchain.test.ts") continue; // this file's own samples
    for (const line of testEnvOffenders(readFileSync(f, "utf8"))) offenders.push(`${rel(f)}:${line}`);
  }
  assert.deepEqual(offenders, [], "COHOST_DATA_DIR and COHOST_KEY_FILE have no effect without COHOST_TEST_ENV");
});

// @spec CFG-DIR-006, STORE-KEY-001, DEPLOY-TOOL-022
test("the test-environment scan flags a data directory or key file set without COHOST_TEST_ENV, and nothing else", () => {
  assert.deepEqual(testEnvOffenders('x;\nspawn(node, [f], { env: { PATH: p, COHOST_DATA_DIR: d } });'), [2]);
  assert.deepEqual(testEnvOffenders('spawn(node, [f], { env: { PATH: p, COHOST_KEY_FILE: k, COHOST_TEST_ENV: "1" } });'), []);
  assert.deepEqual(testEnvOffenders('spawn(node, [f], { env: { ...process.env, COHOST_DATA_DIR: d } });'), [], "a spread keeps the caller's COHOST_TEST_ENV");
  assert.deepEqual(testEnvOffenders('a;\nb;\nprocess.env.COHOST_DATA_DIR = d;'), [3]);
  assert.deepEqual(testEnvOffenders('Object.assign(process.env, { COHOST_KEY_FILE: k });'), [1]);
  assert.deepEqual(testEnvOffenders('setEnv("COHOST_DATA_DIR", d);'), [1]);
  assert.deepEqual(testEnvOffenders('process.env.COHOST_TEST_ENV = "1";\nprocess.env.COHOST_DATA_DIR = d;'), []);
  assert.deepEqual(testEnvOffenders('if (process.env.COHOST_DATA_DIR === d) x();'), [], "a comparison is no assignment");
});

// The tasks that open the settings store and may print the recovery key or ask for a value without echo.
const RAW_TASKS = [...CONFIG_TASKS, LISTENER_KEY_TASK, "app", "dashboard:unlock", "desktop-audio", "deliver", "cohostctl", "reflect", "consolidate", "reembed"];

// @spec DEPLOY-TOOL-024, STORE-KEY-002
test("the tasks that open the settings store are raw, so mise gives them the terminal", () => {
  const notRaw = RAW_TASKS.filter((n) => !task(n).raw);
  assert.deepEqual(notRaw, [], "mise reads a task's output by line through a pipe unless the task is raw");
});

// @spec DEPLOY-TOOL-024, STORE-KEY-002
test("under a pseudo-terminal, mise run gives a raw task with dependencies a terminal and a plain one a pipe", (t) => {
  if (spawnSync("script", ["--version"], { encoding: "utf8" }).status !== 0) { t.skip("util-linux script is not installed"); return; }
  const dir = mkdtempSync(join(tmpdir(), "cohost-mise-raw-"));
  try {
    const probe = `node -e 'process.stdout.write("tty=" + Boolean(process.stdout.isTTY) + "\\n")'`;
    writeFileSync(join(dir, "mise.toml"), [
      "[tasks.a]", 'run = "true"', "[tasks.b]", 'run = "true"',
      "[tasks.plain]", 'depends = ["a", "b"]', `run = ["true", ${JSON.stringify(probe)}]`,
      "[tasks.rawtask]", 'depends = ["a", "b"]', "raw = true", `run = ["true", ${JSON.stringify(probe)}]`,
    ].join("\n"));
    const env = { ...process.env, MISE_TRUSTED_CONFIG_PATHS: dir, MISE_YES: "1", NO_COLOR: "1" };
    const run = (name: string) => spawnSync("script", ["-qec", `mise run ${name}`, "/dev/null"], { cwd: dir, encoding: "utf8", env, timeout: 60_000 });
    const raw = run("rawtask");
    assert.equal(raw.status, 0, raw.stdout + raw.stderr);
    assert.match(raw.stdout, /^tty=true\r?$/m, raw.stdout);
    const plain = run("plain");
    assert.equal(plain.status, 0, plain.stdout + plain.stderr);
    assert.match(plain.stdout, /tty=false/, "without raw the task's output is a pipe, the case raw = true fixes");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
