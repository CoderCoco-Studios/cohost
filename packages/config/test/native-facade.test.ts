// The config facade's addon loading (CORE-BND-005 to CORE-BND-007), run against a copy of native.ts in a scratch tree that
// mirrors the repository's layout (`packages/config/src/native.ts`, `build/native/`), so a missing addon and a version
// mismatch can be staged without touching the repository's build output.
import { test } from "node:test";
import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { repoRoot } from "./helpers/mise.js";

const ADDON = `cohost-config-node.${process.platform}-${process.arch}-gnu.node`;

function stage(opts: { version: string; addon: boolean }): { dir: string; entry: string } {
  const dir = mkdtempSync(join(tmpdir(), "native-facade-"));
  mkdirSync(join(dir, "packages/config/src"), { recursive: true });
  mkdirSync(join(dir, "build/native"), { recursive: true });
  for (const f of ["native.ts", "errors.ts"]) copyFileSync(join(repoRoot, "packages/config/src", f), join(dir, "packages/config/src", f));
  writeFileSync(join(dir, "build/native/constants.js"), `export const COHOST_CONFIG_VERSION = "${opts.version}";\n`);
  writeFileSync(join(dir, "build/native/constants.d.ts"), "export declare const COHOST_CONFIG_VERSION: string;\n");
  if (opts.addon) copyFileSync(join(repoRoot, "build/native", ADDON), join(dir, "build/native", ADDON));
  return { dir, entry: join(dir, "packages/config/src/native.ts") };
}

function load(entry: string) {
  return spawnSync(process.execPath, ["--import", "tsx", "-e", `await import(${JSON.stringify(entry)}); console.log("loaded")`], { cwd: repoRoot, encoding: "utf8" });
}

// @spec CORE-BND-006
test("a missing addon throws at import, naming the file by its absolute path and mise run build:native", () => {
  const { dir, entry } = stage({ version: "0.1.0", addon: false });
  try {
    const r = load(entry);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /cannot load its native addon/);
    assert.ok(r.stderr.includes(join(dir, "build/native", ADDON)), r.stderr);
    assert.match(r.stderr, /mise run build:native/);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

// @spec CORE-BND-007
test("an addon whose version differs from the constants the package was built against throws at import", { skip: !existsSync(join(repoRoot, "build/native", ADDON)) && "run mise run build:native first" }, () => {
  const { dir, entry } = stage({ version: "9.9.9", addon: true });
  try {
    const r = load(entry);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /version 0\.\d+\.\d+ but this package was built against 9\.9\.9/);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

// @spec CORE-BND-005, CORE-BND-007
test("a matching addon loads from build/native beside the repository layout", { skip: !existsSync(join(repoRoot, "build/native", ADDON)) && "run mise run build:native first" }, () => {
  const constants = readConstants();
  const { dir, entry } = stage({ version: constants, addon: true });
  try {
    const r = load(entry);
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /loaded/);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

function readConstants(): string {
  const text = spawnSync(process.execPath, ["-e", `import(${JSON.stringify(join(repoRoot, "build/native/constants.js"))}).then((m) => process.stdout.write(m.COHOST_CONFIG_VERSION))`], { encoding: "utf8" });
  return text.stdout;
}
