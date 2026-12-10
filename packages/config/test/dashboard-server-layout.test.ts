// The dashboard-server segment's repository-level checks (specs DSRV-LAY-001, DSRV-ORD-001): the crate's layout and dependency
// edges, and that no task starts it. Read from the repository's files, as native-core-layout.test.ts does.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { miseTasks, readRepo, repoRoot, task } from "./helpers/mise.js";

const CRATE = "crates/cohost-dashboard";
const ALLOWED = ["cohost-bus", "cohost-config", "cohost-store", "cohost-control"];

/** The crates named in a Cargo.toml's dependency tables (normal, build and development, and each target's), by crate name. */
function cargoDeps(text: string): string[] {
  const names: string[] = [];
  let inDeps = false;
  for (const line of text.split("\n")) {
    const h = /^\s*\[([^\]]+)\]\s*$/.exec(line);
    if (h) {
      const table = h[1]!.trim();
      inDeps = /(^|\.)(dev-|build-)?dependencies$/.test(table);
      const sub = /(?:^|\.)(?:dev-|build-)?dependencies\.([\w-]+)$/.exec(table);
      if (sub) names.push(sub[1]!);
      continue;
    }
    const m = /^\s*([\w-]+)\s*(?:=|\.)/.exec(line);
    if (inDeps && m) names.push(m[1]!);
  }
  return names;
}

/** Every file under `dir`, relative to it. */
function walk(dir: string, rel = ""): string[] {
  return readdirSync(join(dir, rel), { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(dir, join(rel, e.name)) : [join(rel, e.name)]));
}

// @spec DSRV-LAY-001
test("the workspace holds the crate cohost-dashboard, a library with the one binary cohost-dashboard", () => {
  assert.match(readRepo("Cargo.toml"), /members\s*=\s*\["crates\/\*"\]/);
  const manifest = readRepo(`${CRATE}/Cargo.toml`);
  assert.match(manifest, /^name\s*=\s*"cohost-dashboard"/m);
  assert.match(manifest, /\[lib\]/);
  assert.deepEqual([...manifest.matchAll(/\[\[bin\]\]\s*\nname\s*=\s*"([^"]+)"/g)].map((m) => m[1]), ["cohost-dashboard"]);
  assert.ok(existsSync(join(repoRoot, CRATE, "src/lib.rs")));
  assert.ok(existsSync(join(repoRoot, CRATE, "src/main.rs")));
});

// @spec DSRV-LAY-001
test("the crate depends on no workspace crate but the bus, config, store and control crates, and on no napi crate, no Tauri crate and no UI code", () => {
  const deps = cargoDeps(readRepo(`${CRATE}/Cargo.toml`));
  const own = deps.filter((d) => d.startsWith("cohost-"));
  assert.deepEqual(own.filter((d) => !ALLOWED.includes(d)), [], "workspace crates outside the allowed four");
  assert.ok(own.includes("cohost-config") && own.includes("cohost-store") && own.includes("cohost-control"), "the crates it links");
  assert.deepEqual(deps.filter((d) => /^napi(-|$)/.test(d) || /^tauri(-|$)/.test(d) || d.endsWith("-node")), [], "no napi, no Tauri, no wrapper");
  const ui = walk(join(repoRoot, CRATE)).filter((f) => /(^|\/)(package\.json|vite\.config\.\w+)$|\.(tsx|jsx|html|css)$/.test(f));
  assert.deepEqual(ui, [], "no UI code in the crate");
});

// @spec DSRV-ORD-001
test("no task a person runs starts the crate: the Node dashboard stays the only server they start until the cutover, and the conformance suite's task builds the binary", () => {
  const mise = readRepo("mise.toml");
  const named = [...miseTasks().values()].filter((t) => t.run.some((line) => /cohost-dashboard/.test(line)) || t.depends.includes("cohost-dashboard")).map((t) => t.name);
  assert.deepEqual(named, ["test:conformance"], "only the test task that runs the conformance suite names the crate");
  // No other task depends on the conformance task or runs it: only a person or CI starts it.
  const callers = [...miseTasks().values()].filter((t) => t.name !== "test:conformance" && (t.depends.includes("test:conformance") || t.run.some((line) => /\btest:conformance\b/.test(line)))).map((t) => t.name);
  assert.deepEqual(callers, [], "no task depends on test:conformance or runs it");
  assert.match(mise, /node services\/dashboard\/dist\/index\.js/);
  assert.match(task("dashboard").run.join("\n"), /node services\/dashboard\/dist\/index\.js/);
  assert.doesNotMatch(task("dashboard").run.join("\n"), /cohost-dashboard|target\//);
});

// @spec DSRV-PAR-016
test("test:conformance runs both servers by default, takes --only rust and --bless, and no other task runs the suite", () => {
  const t = task("test:conformance") as unknown as { usage?: string; run: string[] };
  assert.match(t.usage ?? "", /flag "--only <kind>"[^\n]*\{\s*choices "rust"\s*\}/, "--only takes the one value rust");
  assert.match(t.usage ?? "", /flag "--bless"/);
  assert.deepEqual(t.run, ["cargo build -p cohost-dashboard", 'scripts/test-env.sh node --import tsx --test --test-concurrency=2 "services/dashboard/test/conformance/*.test.ts"'], "the run lines hold no flag: both servers without one");
  const runners = [...miseTasks().values()].filter((x) => x.run.some((line) => /conformance\/\*\.test\.ts/.test(line))).map((x) => x.name);
  assert.deepEqual(runners, ["test:conformance"]);
});
