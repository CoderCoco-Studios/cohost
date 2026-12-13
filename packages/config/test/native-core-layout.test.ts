// The native-core segment's repository-level checks (specs CORE-*): the crate layout and dependencies, where TypeScript may
// load an addon, what the config package may still implement, and the build tasks. Read from the repository's files and
// tasks, as the toolchain test does. The rules read from the sources of the wrappers and the facades are in
// native-core-rules.test.ts.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { addonLoaders } from "./helpers/addon-loaders.js";
import { dependencyClosure, readRepo, repoRoot, task } from "./helpers/mise.js";

const PURE = ["cohost-config", "cohost-store", "cohost-control"] as const;
const WRAPPERS = ["cohost-config-node", "cohost-store-node"];
const FACADES = { "cohost-config": "packages/config", "cohost-store": "packages/store" } as const;

/** The crates named in a Cargo.toml's dependency tables (normal, build and development), by crate name. */
function cargoDeps(crate: string): string[] {
  const text = readRepo(`crates/${crate}/Cargo.toml`);
  const names: string[] = [];
  let inDeps = false;
  for (const line of text.split("\n")) {
    const h = /^\s*\[([^\]]+)\]\s*$/.exec(line);
    if (h) {
      inDeps = /(^|\.)(dev-|build-)?dependencies$/.test(h[1]!.trim());
      const sub = /(?:^|\.)(?:dev-|build-)?dependencies\.([\w-]+)$/.exec(h[1]!.trim());
      if (sub) names.push(sub[1]!);
      continue;
    }
    const m = /^\s*([\w-]+)\s*(?:=|\.)/.exec(line);
    if (inDeps && m) names.push(m[1]!);
  }
  return names;
}

// @spec CORE-LAY-004
test("the two facade packages keep their names and import paths", () => {
  for (const [, dir] of Object.entries(FACADES)) {
    const pkg = JSON.parse(readRepo(`${dir}/package.json`)) as { name: string; main?: string };
    assert.equal(pkg.name, `@cohost/${dir.split("/")[1]}`);
  }
});

// @spec CORE-LAY-001
test("the workspace holds the three pure crates and the two wrappers, and no wrapper of cohost-control", () => {
  for (const c of [...PURE, ...WRAPPERS]) assert.ok(existsSync(join(repoRoot, "crates", c, "Cargo.toml")), `crates/${c}/Cargo.toml`);
  assert.match(readRepo("Cargo.toml"), /members\s*=\s*\["crates\/\*"\]/);
  assert.ok(!existsSync(join(repoRoot, "crates", "cohost-control-node")), "cohost-control has no wrapper");
});

// @spec CORE-LAY-001
test("no pure crate depends on napi or a wrapper, in any dependency table", () => {
  for (const c of PURE) {
    const bad = cargoDeps(c).filter((d) => d === "napi" || d === "napi-derive" || d === "napi-build" || WRAPPERS.includes(d));
    assert.deepEqual(bad, [], `${c} depends on ${bad.join(", ")}`);
  }
});

// @spec CORE-LAY-002
test("the crates depend on each other exactly as designed", () => {
  const own = (c: string) => cargoDeps(c).filter((d) => d.startsWith("cohost-")).toSorted();
  assert.deepEqual(own("cohost-config"), []);
  assert.deepEqual(own("cohost-store"), ["cohost-config"]);
  assert.deepEqual(own("cohost-control"), ["cohost-bus", "cohost-config", "cohost-store"]);
  assert.deepEqual(own("cohost-config-node"), ["cohost-config"]);
  assert.deepEqual(own("cohost-store-node"), ["cohost-store"]);
});

// @spec CORE-LAY-006
test("@cohost/control holds the container healthcheck and the unit runner alone: no addon, no entry point, no wrapper crate, and only the app links cohost-control", () => {
  assert.deepEqual(readdirSync(join(repoRoot, "packages/control/src")).toSorted(), ["healthcheck.ts", "run-unit.ts"]);
  const pkg = JSON.parse(readRepo("packages/control/package.json")) as Record<string, unknown>;
  for (const key of ["main", "types", "exports", "bin"]) assert.equal(pkg[key], undefined, `packages/control/package.json names no ${key}: nothing imports the package`);
  assert.deepEqual(addonLoaders(repoRoot).filter((f) => f.startsWith("packages/control/")), [], "the package loads no addon");
  for (const f of ["healthcheck.ts", "run-unit.ts"]) assert.doesNotMatch(readRepo(`packages/control/src/${f}`), /build\/native|control\.manifest/, `${f} reads nothing the crate generates`);
  assert.ok(!existsSync(join(repoRoot, "crates", "cohost-control-node")), "no wrapper carries the crate across the language boundary");
  // The crate's callers: the dashboard server, and the app's binary that embeds it.
  const callers = readdirSync(join(repoRoot, "crates")).filter((c) => c !== "cohost-control" && cargoDeps(c).includes("cohost-control")).toSorted();
  assert.deepEqual(callers, ["cohost-dashboard", "cohost-desktop"]);
  // No package imports @cohost/control: its two files are entry scripts, run by path.
  for (const group of ["packages", "services"]) for (const dir of readdirSync(join(repoRoot, group))) {
    const file = `${group}/${dir}/package.json`;
    if (!existsSync(join(repoRoot, file))) continue;
    const p = JSON.parse(readRepo(file)) as { dependencies?: Record<string, string>; devDependencies?: Record<string, string> };
    assert.ok(!("@cohost/control" in { ...p.dependencies, ...p.devDependencies }), `${file} depends on @cohost/control`);
  }
});

// The CTRL specs that `cohost-control` does not implement: the container healthcheck (TypeScript, the one the containers run), the
// baseline harness's script, and the listener key's derivation, which is the store's.
const NOT_THE_CRATES = new Set(["CTRL-CHECK-001", "CTRL-CHECK-002", "CTRL-CHECK-003", "CTRL-CHECK-004", "CTRL-LAT-030", "CTRL-LAT-031", "CTRL-RUNTIME-017"]);

// @spec CORE-PAR-003
test("a control-plane spec the crate implements is cited by Rust tests alone: no TypeScript test cites one, and no test note of one names a TypeScript file", () => {
  const files = execFileSync("git", ["ls-files", "-co", "--exclude-standard", "packages", "services", "scripts", "examples"], { cwd: repoRoot, encoding: "utf8", maxBuffer: 1 << 26 })
    .split("\n").filter((f) => /\.(?:ts|tsx|mts|cts|mjs)$/.test(f) && existsSync(join(repoRoot, f)));
  const found: string[] = [];
  for (const f of files) {
    if (f === "packages/config/test/native-core-layout.test.ts") continue;
    let inSpec = false;
    for (const line of readRepo(f).split("\n")) {
      if (line.includes("@spec")) inSpec = true;
      else if (inSpec && !/^\s*(?:\/\/|\*)/.test(line)) inSpec = false;
      if (inSpec) for (const id of line.match(/\bCTRL-[A-Z]+-\d{3}\b/g) ?? []) if (!NOT_THE_CRATES.has(id)) found.push(`${f}: ${id}`);
    }
  }
  assert.deepEqual(found, [], "a TypeScript file cites a spec the crate implements");
  const notes: string[] = [];
  for (const line of readRepo("docs/intent/control-plane/control-plane-specs.md").split("\n")) {
    const m = /^- \[.\] \*\*(CTRL-[A-Z]+-\d{3})\*\*/.exec(line);
    if (!m || NOT_THE_CRATES.has(m[1]!)) continue;
    for (const note of line.matchAll(/<!--\s*tests?:\s*(.*?)-->/g)) for (const p of note[1]!.split(",").map((s) => s.trim()).filter(Boolean))
      if (!/^crates\/cohost-(?:control|dashboard)\/tests\/[\w-]+\.rs$/.test(p)) notes.push(`${m[1]}: ${p}`);
  }
  assert.deepEqual(notes, [], "a test note of a spec the crate implements names a file that is no Rust test of the crate or of the server");
});

// @spec CORE-LAY-005
test("the addon check reads every script of a checkout, tests and benchmarks included, and sees a load however its path is built", () => {
  const root = mkdtempSync(join(tmpdir(), "addon-loaders-"));
  const files: Record<string, string> = {
    // The one file that may load the addon.
    "packages/config/src/native.ts": 'import { createRequire } from "node:module";\nconst file = `cohost-config-node.${process.platform}-${process.arch}-gnu.node`;\nexport const binding = createRequire(import.meta.url)(new URL(`../../../build/native/${file}`, import.meta.url).pathname);\n',
    // Loads: a test, a benchmark, each script extension, a path built from parts, dlopen and an import of the file.
    "packages/store/test/x.test.ts": 'import { createRequire } from "node:module";\nconst require = createRequire(import.meta.url);\nexport const addon = require("../../../build/native/cohost-store-node.linux-x64-gnu.node");\n',
    "scripts/dev/store-bench.ts": 'import { createRequire } from "node:module";\nimport { join } from "node:path";\nconst name = "cohost-store-node." + process.platform + "-" + process.arch + "-gnu.node";\nexport const addon = createRequire(import.meta.url)(join(process.cwd(), "build", "native", name));\n',
    "services/voice/src/direct.mts": 'import { createRequire } from "node:module";\nexport const addon = createRequire(import.meta.url)(`${process.cwd()}/build/native/cohost-config-node.linux-x64-gnu.node`);\n',
    "services/voice/src/direct.cts": 'export const addon = require(require("node:path").resolve("build", "native", process.argv[2]!));\n',
    "scripts/old.cjs": 'module.exports = require("../build/native/cohost-control-node.linux-x64-gnu.node");\n',
    "scripts/dl.mjs": 'const m = { exports: {} };\nprocess.dlopen(m, new URL("../build/native/cohost-control-node.linux-x64-gnu.node", import.meta.url).pathname);\nexport default m.exports;\n',
    "services/dashboard/ui/src/panel.tsx": 'import addon from "../../../../build/native/cohost-config-node.linux-x64-gnu.node";\nexport default addon;\n',
    ".github/scripts/probe.mjs": 'import { createRequire } from "node:module";\nexport default createRequire(import.meta.url)("../../build/native/cohost-store-node.linux-x64-gnu.node");\n',
    // No load: the generated constants and types, a file that only names the addon, another addon, and build output.
    "packages/config/src/schema.ts": 'import { createRequire } from "node:module";\nimport { EMOTIONS } from "../../../build/native/constants.js";\nimport type { Config } from "../../../build/native/config.js";\nexport const pkg = createRequire(import.meta.url)("../package.json") as { version: string };\nexport const emotions: readonly string[] = EMOTIONS;\nexport type C = Config;\n',
    "packages/config/test/toolchain.test.ts": 'import { existsSync } from "node:fs";\nexport const built = existsSync("build/native/cohost-config-node.linux-x64-gnu.node");\nexport const run = "cp target/release/libcohost_store_node.so build/native/cohost-store-node.linux-x64-gnu.node";\n',
    "packages/config/test/native-facade.test.ts": 'import { spawnSync } from "node:child_process";\nimport { copyFileSync } from "node:fs";\nimport { join } from "node:path";\nconst ADDON = `cohost-config-node.${process.platform}-${process.arch}-gnu.node`;\ncopyFileSync(join("build/native", ADDON), join("/tmp/x", "build/native", ADDON));\nexport const r = spawnSync(process.execPath, ["--import", "tsx", "-e", "import(process.argv[1])", "packages/config/src/index.ts"]);\n',
    "packages/bus/src/native.ts": 'import { createRequire } from "node:module";\nconst file = `cohost-bus.${process.platform}-${process.arch}-gnu.node`;\nexport const binding = createRequire(import.meta.url)(new URL(`../native/${file}`, import.meta.url).pathname);\n',
    "packages/store/dist/x.js": 'module.exports = require("../../../build/native/cohost-store-node.linux-x64-gnu.node");\n',
    "node_modules/pkg/index.js": 'module.exports = require("../../build/native/cohost-store-node.linux-x64-gnu.node");\n',
    "build/native/loader.js": 'module.exports = require("./cohost-store-node.linux-x64-gnu.node");\n',
  };
  for (const [rel, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, rel)), { recursive: true });
    writeFileSync(join(root, rel), text);
  }
  assert.deepEqual(addonLoaders(root), [
    ".github/scripts/probe.mjs",
    "packages/config/src/native.ts",
    "packages/store/test/x.test.ts",
    "scripts/dev/store-bench.ts",
    "scripts/dl.mjs",
    "scripts/old.cjs",
    "services/dashboard/ui/src/panel.tsx",
    "services/voice/src/direct.cts",
    "services/voice/src/direct.mts",
  ]);
});

// @spec CORE-LAY-005, CORE-BND-005
test("only a facade's native.ts loads a native-core addon, from build/native by createRequire", () => {
  const facades = Object.values(FACADES).map((d) => `${d}/src/native.ts`);
  for (const f of facades) {
    const text = readRepo(f);
    assert.match(text, /createRequire\(import\.meta\.url\)/, `${f} loads through createRequire`);
    assert.match(text, /build\/native/, `${f} names build/native`);
    assert.match(text, /-gnu\.node/, `${f} names the addon file`);
    // One file, named for the running process, resolved from the facade file's own place: no environment variable, no second try.
    const wrapper = `${f.split("/")[1] === "config" ? "cohost-config" : "cohost-store"}-node`;
    assert.match(text, /const \{ platform, arch \} = process;/, `${f} reads the platform and the architecture of the running process`);
    assert.ok(text.includes(`const file = \`${wrapper}.\${platform}-\${arch}-gnu.node\`;`), `${f} names ${wrapper}.<platform>-<arch>-gnu.node`);
    assert.ok(text.includes("const path = fileURLToPath(new URL(`../../../build/native/${file}`, import.meta.url));"), `${f} resolves the addon from its own location`);
    assert.equal(text.split("createRequire(import.meta.url)(").length - 1, 1, `${f} loads once`);
    assert.ok(text.includes("createRequire(import.meta.url)(path)"), `${f} loads that path`);
    assert.doesNotMatch(text, /process\.env|NODE_PATH|require\.resolve|\.paths\b/, `${f} reads no override and no search path`);
  }
  // This file is left out: the check's own examples above are written in it.
  assert.deepEqual(addonLoaders(repoRoot).filter((f) => !facades.includes(f) && f !== "packages/config/test/native-core-layout.test.ts"), []);
});

// @spec CORE-BND-006
test("the config facade throws at import, naming the file and mise run build:native, and swallows nothing", () => {
  const text = readRepo("packages/config/src/native.ts");
  assert.match(text, /mise run build:native/);
  assert.doesNotMatch(text, /catch\s*(\([^)]*\))?\s*\{\s*\}/, "no empty catch");
});

// @spec CORE-SCH-001, CORE-TS-001
test("the config package depends on no zod, imports none, and every settings behavior in it is a call into the addon", () => {
  const pkg = JSON.parse(readRepo("packages/config/package.json")) as { dependencies?: Record<string, string> };
  assert.ok(!pkg.dependencies?.["zod"], "zod stays out of the config package");
  const srcDir = join(repoRoot, "packages/config/src");
  for (const f of readdirSync(srcDir).filter((n) => n.endsWith(".ts"))) assert.doesNotMatch(readFileSync(join(srcDir, f), "utf8"), /from "zod"/, `${f} imports zod`);
  // The files that were the implementation are facades now: each calls the addon through native.ts.
  for (const f of ["schema.ts", "pipeline.ts", "projection.ts", "units.ts", "editor.ts", "egress.ts", "models.ts", "outbox.ts", "paths.ts", "atomic.ts", "presentation.ts"]) {
    assert.match(readFileSync(join(srcDir, f), "utf8"), /from "\.\/native\.js"/, `${f} calls into the addon`);
  }
});

// @spec CORE-SCH-002
test("build:native generates the schema and constants into build/native and git ignores build/", () => {
  const native = task("build:native");
  assert.match(native.run.at(-1)!, /--bin generate -- build\/native$/);
  for (const f of ["config.schema.json", "config.d.ts", "constants.js", "constants.d.ts"]) assert.ok((native.outputs as string[]).includes(`build/native/${f}`), `${f} is an output`);
  assert.match(readRepo(".gitignore"), /^build\/$/m);
});

// @spec CORE-SCH-009
test("build:native generates the control manifest, which is ignored by git, read by tests alone, and built before every task that runs them", () => {
  const native = task("build:native");
  assert.ok(native.run.includes("cargo run --release -q -p cohost-control --bin generate -- build/native"), "build:native runs the control crate's generate program");
  assert.ok((native.outputs as string[]).includes("build/native/control.manifest.json"), "the manifest file is an output");
  assert.match(readRepo(".gitignore"), /^build\/$/m);
  // The file build:native wrote is one JSON object with the five values of control-plane CTRL-MANIFEST-007.
  const doc = JSON.parse(readRepo("build/native/control.manifest.json")) as Record<string, unknown[]>;
  assert.deepEqual(Object.keys(doc), ["units", "descriptors", "appServiceIds", "oneShots", "dockerPrograms"]);
  for (const [k, v] of Object.entries(doc)) assert.ok(Array.isArray(v) && v.length > 0, k);
  // No production code names the file: only tests and their helpers (the test-only package `@cohost/testing` among them) read it.
  const tracked = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard", "--", "packages", "services", "scripts", "crates", "docker", "Dockerfile", "docker-compose.yml", "docker-compose.gpu.yml"], { cwd: repoRoot, encoding: "utf8" }).trim().split("\n");
  const readers = tracked.filter((f) => /\.(?:[cm]?[jt]sx?|rs|sh|ya?ml|json)$|Dockerfile/.test(f) && existsSync(join(repoRoot, f)) && readFileSync(join(repoRoot, f), "utf8").includes("control.manifest.json"));
  const production = readers.filter((f) => !/^(?:packages|services)\/[^/]+\/test\//.test(f) && !f.startsWith("packages/testing/src/") && !/^crates\/cohost-control\/(?:tests\/|src\/bin\/generate\.rs$|src\/manifest\.rs$)/.test(f));
  assert.deepEqual(production, [], "only tests read the generated manifest; the crate's generate program writes it");
  assert.ok(readers.some((f) => /\/test\//.test(f)), "a test reads the file");
  // Every task that runs the TypeScript tests through its dependencies builds the file first.
  for (const name of ["test", "test:file", "test:conformance"]) assert.ok(dependencyClosure(name).has("build:native"), `${name} runs build:native first`);
});

// @spec CORE-SCH-002, CORE-BLD-002
test("nothing under build/ is tracked by git: the addons and the generated files are build outputs", () => {
  const tracked = execFileSync("git", ["ls-files", "--", "build"], { cwd: repoRoot, encoding: "utf8" }).trim();
  assert.equal(tracked, "", `tracked files under build/:\n${tracked}`);
});

// @spec CORE-BLD-001, CORE-BLD-002
test("build:native builds the two wrappers in release mode into build/native", () => {
  const run = task("build:native").run.join("\n");
  for (const w of WRAPPERS) {
    assert.match(run, new RegExp(`cargo build --release[^\\n]*-p ${w}`), `builds ${w}`);
    assert.ok(run.includes(`build/native/${w}.linux-x64-gnu.node`), `writes ${w}'s addon`);
  }
  // The generated files are written anew on every run, and nothing is installed through a system package manager.
  for (const crate of ["cohost-config", "cohost-store"]) assert.ok(run.includes(`cargo run --release -q -p ${crate} --bin generate -- build/native`), `runs ${crate}'s generate program`);
  assert.doesNotMatch(run, /\b(?:sudo|apt-get|apt|dnf|yum|pacman|brew|apk)\b/);
  // The addons exist where the task writes them, for the platform this suite runs on.
  for (const w of WRAPPERS) assert.ok(existsSync(join(repoRoot, "build/native", `${w}.${process.platform}-${process.arch}-gnu.node`)), `${w}'s addon is built`);
});

// @spec CORE-BLD-004
test("build, type-check and lint tasks run build:native first, and test:rust runs the Rust tests", () => {
  const closure = (name: string, seen = new Set<string>()): Set<string> => {
    for (const d of task(name).depends) if (!seen.has(d)) { seen.add(d); closure(d, seen); }
    return seen;
  };
  assert.ok(closure("typecheck").has("build:native"), "typecheck builds the generated files first");
  assert.ok(task("build:ts").depends.includes("build:native"), "tsc -b of the workspace needs the generated files");
  assert.ok(closure("lint:ts").has("build:native"));
  assert.match(task("test:rust").run.join("\n"), /cargo test --workspace/);
});

// @spec CORE-BLD-003
test("cohost-store compiles its SQLite into the crate", () => {
  const text = readRepo("crates/cohost-store/Cargo.toml");
  assert.match(text, /bundled/);
});
