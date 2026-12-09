// The dashboard-server segment's repository-level checks (specs DSRV-LAY-001, DSRV-ORD-001): the crate's layout and dependency
// edges, and that no task starts it. Read from the repository's files, as native-core-layout.test.ts does.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { readRepo, repoRoot } from "./helpers/mise.js";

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
test("no task starts the crate: the Node dashboard stays the only server a task starts until the cutover", () => {
  const mise = readRepo("mise.toml");
  assert.doesNotMatch(mise, /cohost-dashboard/);
  assert.match(mise, /node services\/dashboard\/dist\/index\.js/);
});
