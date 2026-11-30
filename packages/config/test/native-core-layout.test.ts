// The native-core segment's repository-level checks (specs CORE-*): the crate layout and dependencies, where TypeScript may
// load an addon, what the config package may still implement, and the build tasks. Read from the repository's files and
// tasks, as the toolchain test does.
//
// Phase 5 of #416: the six crates, the facades' addon loading and the generated files land with the crate passes (config,
// then store, then control), so each test that needs them is a node:test `todo`: it runs, its failure is printed and does not
// fail the suite, and it becomes an ordinary test when the todo option is removed in the crate's pass. The Rust-side specs
// are in the design's test plan.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { readRepo, repoRoot, task } from "./helpers/mise.js";

const TODO = "the native-core crates land with the crate passes (#416: config, then store, then control)";
const PURE = ["cohost-config", "cohost-store", "cohost-control"] as const;
const WRAPPERS = PURE.map((c) => `${c}-node`);
const FACADES = { "cohost-config": "packages/config", "cohost-store": "packages/store", "cohost-control": "packages/control" } as const;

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
test("the three packages keep their names and import paths", () => {
  for (const [, dir] of Object.entries(FACADES)) {
    const pkg = JSON.parse(readRepo(`${dir}/package.json`)) as { name: string; main?: string };
    assert.equal(pkg.name, `@cohost/${dir.split("/")[1]}`);
  }
});

// @spec CORE-LAY-001
test("the workspace holds the three pure crates and the three wrappers", { todo: TODO }, () => {
  for (const c of [...PURE, ...WRAPPERS]) assert.ok(existsSync(join(repoRoot, "crates", c, "Cargo.toml")), `crates/${c}/Cargo.toml`);
  assert.match(readRepo("Cargo.toml"), /members\s*=\s*\["crates\/\*"\]/);
});

// @spec CORE-LAY-001
test("no pure crate depends on napi or a wrapper, in any dependency table", { todo: TODO }, () => {
  for (const c of PURE) {
    const bad = cargoDeps(c).filter((d) => d === "napi" || d === "napi-derive" || d === "napi-build" || WRAPPERS.includes(d));
    assert.deepEqual(bad, [], `${c} depends on ${bad.join(", ")}`);
  }
});

// @spec CORE-LAY-002
test("the crates depend on each other exactly as designed", { todo: TODO }, () => {
  const own = (c: string) => cargoDeps(c).filter((d) => d.startsWith("cohost-")).toSorted();
  assert.deepEqual(own("cohost-config"), []);
  assert.deepEqual(own("cohost-store"), ["cohost-config"]);
  assert.deepEqual(own("cohost-control"), ["cohost-config", "cohost-store"]);
  assert.deepEqual(own("cohost-config-node"), ["cohost-config"]);
  assert.deepEqual(own("cohost-store-node"), ["cohost-store"]);
  assert.deepEqual(own("cohost-control-node"), ["cohost-control"]);
});

/** Every non-test TypeScript source file of the workspace outside node_modules and build output, as repo-relative paths. */
function sources(dir = ""): string[] {
  const out: string[] = [];
  for (const name of readdirSync(join(repoRoot, dir))) {
    if (["node_modules", "dist", "build", "target", ".git", "dist-ui", "test"].includes(name) || name.startsWith(".")) continue;
    const rel = dir ? `${dir}/${name}` : name;
    if (statSync(join(repoRoot, rel)).isDirectory()) out.push(...sources(rel));
    else if (/\.(?:ts|tsx|mjs|js)$/.test(name)) out.push(rel);
  }
  return out;
}

// @spec CORE-LAY-005, CORE-BND-005
test("only a facade's native.ts loads a native-core addon, from build/native by createRequire", { todo: TODO }, () => {
  const facades = Object.values(FACADES).map((d) => `${d}/src/native.ts`);
  for (const f of facades) {
    const text = readRepo(f);
    assert.match(text, /createRequire\(import\.meta\.url\)/, `${f} loads through createRequire`);
    assert.match(text, /build\/native/, `${f} names build/native`);
    assert.match(text, /-gnu\.node/, `${f} names the addon file`);
  }
  const loaders = sources().filter((f) => /build\/native\/[^"'`]*\.node|-node\.\$\{/.test(readFileSync(join(repoRoot, f), "utf8")));
  assert.deepEqual(loaders.filter((f) => !facades.includes(f)), []);
});

// @spec CORE-BND-006
test("a facade throws at import, naming the file and mise run build:native", { todo: TODO }, () => {
  const text = readRepo("packages/config/src/native.ts");
  assert.match(text, /mise run build:native/);
  assert.doesNotMatch(text, /catch\s*\{\s*\}|fallback/i, "no silent fallback");
});

// @spec CORE-SCH-001, CORE-TS-001
test("the config package depends on neither zod nor yaml and implements no settings logic in TypeScript", { todo: TODO }, () => {
  const pkg = JSON.parse(readRepo("packages/config/package.json")) as { dependencies?: Record<string, string> };
  assert.ok(!pkg.dependencies?.["zod"], "zod stays out of the config package");
  assert.ok(!pkg.dependencies?.["yaml"], "yaml moves to Rust");
  const srcDir = join(repoRoot, "packages/config/src");
  const allowed = new Set(["index.ts", "native.ts", "logging.ts", "log-file.ts", "log-pretty.ts", "diag.ts", "env.ts", "urls.ts", "facade.ts", "errors.ts"]);
  const extra = readdirSync(srcDir).filter((f) => f.endsWith(".ts") && !allowed.has(f));
  assert.deepEqual(extra, [], `TypeScript left in the config package beyond the logger, env, urls and the facade: ${extra.join(", ")}`);
});

// @spec CORE-SCH-002
test("build:native writes the generated files to build/native and git ignores build/", { todo: TODO }, () => {
  const run = task("build:native").run.join("\n");
  for (const f of ["config.schema.json", "config.d.ts", "constants.js", "constants.d.ts"]) assert.ok(run.includes(f) || /generate/.test(run), `build:native produces ${f}`);
  assert.match(readRepo(".gitignore"), /^build\/$/m);
});

// @spec CORE-BLD-001, CORE-BLD-002
test("build:native builds the three wrappers in release mode into build/native", { todo: TODO }, () => {
  const run = task("build:native").run.join("\n");
  for (const w of WRAPPERS) {
    assert.match(run, new RegExp(`cargo build --release[^\\n]*-p ${w}`), `builds ${w}`);
    assert.ok(run.includes(`build/native/${w}.linux-x64-gnu.node`), `writes ${w}'s addon`);
  }
  assert.doesNotMatch(run, /\b(?:sudo|apt-get|apt|dnf|yum)\b/);
});

// @spec CORE-BLD-004
test("type-check and lint tasks run build:native first, and test:rust runs the pure crates' tests", { todo: TODO }, () => {
  const closure = (name: string, seen = new Set<string>()): Set<string> => {
    for (const d of task(name).depends) if (!seen.has(d)) { seen.add(d); closure(d, seen); }
    return seen;
  };
  assert.ok(closure("typecheck").has("build:native"), "typecheck builds the generated files first");
  assert.ok(closure("lint:ts").has("build:native"));
  assert.match(task("test:rust").run.join("\n"), /cargo test --workspace/);
});

// @spec CORE-BLD-003
test("cohost-store compiles its SQLite into the crate", { todo: TODO }, () => {
  const text = readRepo("crates/cohost-store/Cargo.toml");
  assert.match(text, /bundled/);
});
