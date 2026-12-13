// scripts/stage-runtime.mjs (deployment DEPLOY-TOOL-028): the files the runtime image takes from the build, copied over a fixture workspace.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { repoRoot } from "./helpers/mise.js";

const script = join(repoRoot, "scripts/stage-runtime.mjs");
const put = (root: string, files: string[]): void => {
  for (const f of files) { mkdirSync(join(root, f, ".."), { recursive: true }); writeFileSync(join(root, f), `content of ${f}`); }
};
const ASSETS = ["packages/bus/native/cohost-bus.linux-x64-gnu.node", "services/chat/proto/stream_list.proto", "services/ears/models/silero_vad.onnx"];
const tree = (dir: string): string[] => (existsSync(dir) ? readdirSync(dir, { recursive: true, withFileTypes: true }).filter((e) => !e.isDirectory()).map((e) => join(e.parentPath, e.name).slice(dir.length + 1)).toSorted() : []);

/** A workspace in a temporary directory, with the files of `extra`, the three asset directories and the native build directory. */
function workspace(extra: string[], assets = ASSETS): string {
  const root = mkdtempSync(join(tmpdir(), "stage-runtime-"));
  // Every project with a dist has its package.json, as the workspace's projects do.
  const manifests = new Set(extra.flatMap((f) => (/^((?:packages|services)\/[^/]+)\/dist\//.exec(f) ?? []).slice(1)).map((p) => `${p}/package.json`));
  put(root, [...assets, "build/native/constants.js", ...manifests, ...extra]);
  return root;
}
const run = (root: string) => spawnSync("node", [script, "build/runtime"], { cwd: root, encoding: "utf8" });

// @spec DEPLOY-TOOL-028
test("stage-runtime copies every project's dist, the three asset directories and build/native's addons and JavaScript, at the same relative paths", () => {
  const root = workspace([
    "packages/a/dist/index.js", "packages/a/dist/sub/deep.js", "packages/a/package.json", "packages/a/src/index.ts",
    "services/dashboard/package.json", "services/dashboard/dist-ui/index.html", "packages/testing/dist/index.js",
    "services/ears/dist/index.js", "services/ears/dist/vad.js",
    "build/native/cohost-config-node.linux-x64-gnu.node", "build/native/constants.js", "build/native/config.d.ts", "build/native/config.schema.json",
  ]);
  try {
    const r = run(root);
    assert.equal(r.status, 0, r.stderr);
    assert.deepEqual(tree(join(root, "build/runtime")), [
      "build/native/cohost-config-node.linux-x64-gnu.node", "build/native/constants.js",
      "packages/a/dist/index.js", "packages/a/dist/sub/deep.js", "packages/bus/native/cohost-bus.linux-x64-gnu.node", "packages/testing/dist/index.js",
      "services/chat/proto/stream_list.proto", "services/ears/dist/index.js", "services/ears/dist/vad.js", "services/ears/models/silero_vad.onnx",
    ].toSorted());
  } finally { rmSync(root, { recursive: true, force: true }); }
});

// @spec DEPLOY-TOOL-028
test("stage-runtime leaves out, under dist only, declarations, source maps, tsbuildinfo files and the test- directories directly under dist", () => {
  const root = workspace([
    "packages/a/dist/index.js", "packages/a/dist/index.d.ts", "packages/a/dist/index.d.ts.map", "packages/a/dist/index.js.map", "packages/a/dist/x.d.mts", "packages/a/dist/x.d.cts", "packages/a/dist/x.mjs.map", "packages/a/dist/x.cjs.map", "packages/a/dist/x.mjs", "packages/a/dist/x.cjs", "packages/a/dist/tsconfig.tsbuildinfo",
    "packages/a/dist/test-build/x.test.js", "packages/a/dist/test-check/y.d.ts", "packages/a/dist/sub/test-helper/keep.js", "packages/a/dist/test-data.js", "packages/a/dist/lib.d.tsx.js",
    "services/ears/models/types.d.ts", "build/native/store.constants.d.ts",
  ]);
  try {
    assert.equal(run(root).status, 0);
    assert.deepEqual(tree(join(root, "build/runtime")).filter((f) => f.startsWith("packages/a/")), ["packages/a/dist/index.js", "packages/a/dist/lib.d.tsx.js", "packages/a/dist/x.cjs", "packages/a/dist/x.mjs", "packages/a/dist/sub/test-helper/keep.js", "packages/a/dist/test-data.js"].toSorted(),
      "a file named test-… and a nested test-… directory stay: only a directory directly under dist whose name begins test- goes");
    assert.ok(!existsSync(join(root, "build/runtime/build/native/store.constants.d.ts")), "build/native contributes .node and .js files only");
    assert.ok(existsSync(join(root, "build/runtime/services/ears/models/types.d.ts")), "an asset directory is copied whole: the leaving-out rule is for dist");
  } finally { rmSync(root, { recursive: true, force: true }); }
});

// @spec DEPLOY-TOOL-028
test("stage-runtime empties its output directory first, so a file left by an earlier run is gone", () => {
  const root = workspace(["packages/a/dist/index.js", "build/runtime/stale.txt", "build/runtime/packages/a/dist/removed.js"]);
  try {
    assert.equal(run(root).status, 0);
    assert.deepEqual(tree(join(root, "build/runtime")).filter((f) => /stale|removed/.test(f)), []);
    assert.ok(existsSync(join(root, "build/runtime/packages/a/dist/index.js")));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

// @spec DEPLOY-TOOL-028
test("stage-runtime fails naming the path when an asset directory does not exist", () => {
  const root = workspace(["packages/a/dist/index.js"], ASSETS.filter((a) => !a.startsWith("services/ears")));
  try {
    const r = run(root);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /services\/ears\/models/);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

// @spec DEPLOY-TOOL-028
test("stage-runtime fails naming build/native when it does not exist", () => {
  const root = workspace(["packages/a/dist/index.js"]);
  try {
    rmSync(join(root, "build/native"), { recursive: true, force: true });
    const r = run(root);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /build\/native/);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

// @spec DEPLOY-TOOL-028
test("stage-runtime fails naming a project that has a package.json and no dist, and ignores a directory with no package.json", () => {
  const root = workspace(["packages/nodist/package.json", "packages/a/package.json", "packages/a/dist/index.js"]);
  try {
    const r = run(root);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /packages\/nodist/);
    assert.doesNotMatch(r.stderr, /packages\/a\b/);
  } finally { rmSync(root, { recursive: true, force: true }); }
  const ok = workspace(["packages/a/package.json", "packages/a/dist/index.js", "packages/scratch/notes.txt"]);
  try {
    assert.equal(run(ok).status, 0);
    assert.ok(!existsSync(join(ok, "build/runtime/packages/scratch")));
  } finally { rmSync(ok, { recursive: true, force: true }); }
});

// @spec DEPLOY-TOOL-028
test("stage-runtime skips the dashboard package, which builds no dist, and copies nothing of it even when a dist is there", () => {
  for (const extra of [[], ["services/dashboard/dist/stale.js"]]) {
    const root = workspace(["services/ears/dist/index.js", "services/dashboard/package.json", "services/dashboard/dist-ui/index.html", ...extra]);
    try {
      const r = run(root);
      assert.equal(r.status, 0, r.stderr);
      assert.ok(!tree(join(root, "build/runtime")).some((f) => f.startsWith("services/dashboard/")), "nothing of the dashboard is staged");
    } finally { rmSync(root, { recursive: true, force: true }); }
  }
});
