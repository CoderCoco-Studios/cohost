// The dashboard-server segment's repository-level checks (specs DSRV-LAY-001, DSRV-ORD-001): the crate's layout and dependency
// edges, and that no task starts it. Read from the repository's files, as native-core-layout.test.ts does.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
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

// @spec DSRV-LAY-001, DSRV-ORD-001, DESK-LAY-001
test("the workspace holds the crate cohost-dashboard, a library that defines no binary, and the crate cohost-desktop, whose one binary is cohost", () => {
  assert.match(readRepo("Cargo.toml"), /members\s*=\s*\["crates\/\*"\]/);
  const manifest = readRepo(`${CRATE}/Cargo.toml`);
  assert.match(manifest, /^name\s*=\s*"cohost-dashboard"/m);
  assert.match(manifest, /\[lib\]/);
  assert.deepEqual([...manifest.matchAll(/\[\[bin\]\]/g)], [], "the library defines no binary");
  assert.ok(existsSync(join(repoRoot, CRATE, "src/lib.rs")));
  assert.ok(!existsSync(join(repoRoot, CRATE, "src/main.rs")));
  const app = readRepo("crates/cohost-desktop/Cargo.toml");
  assert.deepEqual([...app.matchAll(/\[\[bin\]\]\s*\nname\s*=\s*"([^"]+)"/g)].map((m) => m[1]), ["cohost"]);
  assert.ok(existsSync(join(repoRoot, "crates/cohost-desktop/src/main.rs")));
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
test("the tasks that build the app's binary are the dashboard task, the benchmark, the live test and the conformance suite, and only the conformance task runs the suite", () => {
  const named = [...miseTasks().values()].filter((t) => t.run.some((line) => /-p cohost-desktop(?!-)/.test(line)) || t.depends.includes("cohost-desktop")).map((t) => t.name).toSorted();
  assert.deepEqual(named, ["bench:dashboard", "dashboard", "test:conformance", "test:live"], "the tasks that build or start the binary");
  // No other task depends on the conformance task or runs it: only a person or CI starts it.
  const callers = [...miseTasks().values()].filter((t) => t.name !== "test:conformance" && (t.depends.includes("test:conformance") || t.run.some((line) => /\btest:conformance\b/.test(line)))).map((t) => t.name);
  assert.deepEqual(callers, [], "no task depends on test:conformance or runs it");
  assert.match(task("dashboard").run.join("\n"), /target\/release\/cohost\b/);
});

// @spec DSRV-ORD-002, DSRV-ORD-003, DSRV-ORD-004
test("the conformance daemon, the benchmark and the live test default to the app's `cohost` executable, and the first two set COHOST_TEST_ENV", () => {
  const manifest = readRepo("crates/cohost-desktop/Cargo.toml");
  assert.match(manifest, /\[\[bin\]\]\s*\nname\s*=\s*"cohost"/, "the app's crate builds the executable `cohost`");
  const text = (f: string) => readFileSync(join(repoRoot, f), "utf8");
  const daemon = text("services/dashboard/test/conformance/daemon.ts");
  const bench = text("scripts/dev/dashboard-bench.ts");
  const live = text("services/dashboard/test/live-stack.e2e.ts");
  assert.match(daemon, /RUST_BIN\s*=\s*process\.env\.COHOST_APP_BIN \?\? join\(repo, "target\/debug\/cohost"\)/, "daemon: ORD-002");
  assert.match(bench, /\[join\(root, "target\/release\/cohost"\)\]/, "benchmark: ORD-003");
  assert.match(live, /spawn\(join\(root, "target\/release\/cohost"\)/, "live test: ORD-004");
  for (const [name, source] of [["daemon", daemon], ["benchmark", bench], ["live test", live]] as const) {
    assert.doesNotMatch(source, /cohost-dashboard/, `${name} names no other executable`);
  }
  assert.match(daemon, /COHOST_TEST_ENV: "1"/, "the daemon's environment sets the test environment");
  assert.match(bench, /COHOST_TEST_ENV: "1"/, "the benchmark's environment sets the test environment");
});

// @spec DSRV-PAR-016
test("test:conformance takes --bless and no flag that selects a server, and no other task runs the suite", () => {
  const t = task("test:conformance") as unknown as { usage?: string; run: string[] };
  assert.doesNotMatch(t.usage ?? "", /--only/, "no flag selects a server");
  assert.match(t.usage ?? "", /flag "--bless"/);
  assert.deepEqual(t.run, ["cargo build -p cohost-desktop", 'scripts/test-env.sh node --import tsx --test --test-concurrency=2 "services/dashboard/test/conformance/*.test.ts"'], "the run lines hold no flag");
  const runners = [...miseTasks().values()].filter((x) => x.run.some((line) => /conformance\/\*\.test\.ts/.test(line))).map((x) => x.name);
  assert.deepEqual(runners, ["test:conformance"]);
});
