import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { dependencyClosure, repoRoot, task } from "../../../packages/config/test/helpers/mise.js";

const dashboard = task("dashboard");
const NOTICE = "mise run dashboard: the docs build failed (see above); starting the dashboard anyway";
const BINARY = "target/release/cohost-dashboard";

// @spec DEPLOY-HOST-001, DEPLOY-HOST-006, DSRV-CUT-001
test("the dashboard task depends on build:ui, then runs the docs build, builds the release binary and starts it", () => {
  assert.deepEqual([...dashboard.depends], ["build:ui"]);
  assert.deepEqual(dashboard.run, [
    `mise run docs:build || echo '${NOTICE}' >&2`,
    "cargo build --release -p cohost-dashboard",
    `exec ${BINARY} \${usage_host:+--host "$usage_host"} \${usage_advanced:+--advanced} \${usage_open:+--open}`,
  ]);
  assert.equal((dashboard.dir ?? "").replace(/\/$/, ""), repoRoot.replace(/\/$/, ""), "runs from the repository root wherever it is started");
  assert.ok(dependencyClosure("dashboard").has("install"), "build:ui installs the workspace first");
  assert.ok(dependencyClosure("dashboard").has("build:native"), "the page's build brings the workspace's addons with it");
  for (const entry of dashboard.run) assert.doesNotMatch(entry, /\b(node|tsc|tsx)\b/, "no entry runs Node: the server is the binary");
});

/**
 * Runs the task's commands as mise does (each in turn, stopping at the first that fails) in a temporary directory that holds a fake
 * binary at target/release/, with fake mise and cargo on PATH; each records its call and exits as told.
 */
function run(fail: { docs?: boolean; cargo?: boolean }, env: Record<string, string> = {}) {
  const dir = mkdtempSync(join(tmpdir(), "dash-task-"));
  const log = join(dir, "calls");
  const fake = (path: string, name: string, code: number) => {
    writeFileSync(path, `#!/bin/sh\necho "${name} $*" >> "${log}"\nexit ${code}\n`);
    chmodSync(path, 0o755);
  };
  fake(join(dir, "mise"), "mise", fail.docs ? 1 : 0);
  fake(join(dir, "cargo"), "cargo", fail.cargo ? 1 : 0);
  mkdirSync(join(dir, "target/release"), { recursive: true });
  fake(join(dir, BINARY), "cohost-dashboard", 0);
  let status = 0;
  let stderr = "";
  for (const cmd of dashboard.run) {
    const r = spawnSync("sh", ["-c", cmd], { cwd: dir, env: { PATH: `${dir}:/usr/bin:/bin`, ...env }, encoding: "utf8" });
    stderr += r.stderr;
    status = r.status ?? 1;
    if (status !== 0) break;
  }
  let calls: string[] = [];
  try { calls = readFileSync(log, "utf8").trim().split("\n"); } catch { /* nothing ran */ }
  return { status, stderr, calls };
}

// @spec DEPLOY-HOST-001, DSRV-CUT-001
test("docs build, then the release build of the binary, then the binary", () => {
  const r = run({});
  assert.deepEqual(r.calls, ["mise run docs:build", "cargo build --release -p cohost-dashboard", "cohost-dashboard"]);
  assert.equal(r.stderr, "");
});

// @spec DEPLOY-HOST-001, DEPLOY-TOOL-025, DASH-SHELL-UNL-014, DSRV-CUT-001
test("the task declares --host <address>, --advanced and --open and passes each to the binary exactly when it was given", () => {
  const usage = (dashboard as unknown as { usage?: string }).usage ?? "";
  assert.match(usage, /flag "--host <address>"/);
  assert.match(usage, /flag "--advanced"/);
  assert.match(usage, /flag "--open"/);
  // mise sets usage_<flag> for each flag given (`true` for a switch, the value for --host) and leaves it unset otherwise.
  const last = (env: Record<string, string>) => run({}, env).calls.at(-1);
  assert.equal(last({ usage_open: "true" }), "cohost-dashboard --open");
  assert.equal(last({}), "cohost-dashboard");
  assert.equal(last({ usage_advanced: "true" }), "cohost-dashboard --advanced");
  assert.equal(last({ usage_host: "::", usage_advanced: "true", usage_open: "true" }), "cohost-dashboard --host :: --advanced --open");
  assert.equal(last({ usage_host: "0.0.0.0" }), "cohost-dashboard --host 0.0.0.0");
});

// @spec DEPLOY-TOOL-025, DASH-SHELL-UNL-007
test("dashboard:unlock declares --host <address> and passes it to unlock-link.js exactly when it was given", () => {
  const unlock = task("dashboard:unlock") as unknown as { usage?: string; run: string[] };
  assert.match(unlock.usage ?? "", /flag "--host <address>"/);
  const cmd = unlock.run.at(-1)!;
  const dir = mkdtempSync(join(tmpdir(), "dash-unlock-task-"));
  writeFileSync(join(dir, "node"), `#!/bin/sh\necho "node $*"\n`);
  chmodSync(join(dir, "node"), 0o755);
  const out = (env: Record<string, string>) => spawnSync("sh", ["-c", cmd], { env: { PATH: `${dir}:/usr/bin:/bin`, ...env }, encoding: "utf8" }).stdout.trim();
  assert.equal(out({}), "node services/dashboard/dist/unlock-link.js");
  assert.equal(out({ usage_host: "::" }), "node services/dashboard/dist/unlock-link.js --host ::");
});

// @spec DEPLOY-HOST-006
test("a failed docs build prints the notice to stderr and still builds and starts the dashboard", () => {
  const r = run({ docs: true });
  assert.deepEqual(r.calls, ["mise run docs:build", "cargo build --release -p cohost-dashboard", "cohost-dashboard"]);
  assert.equal(r.stderr, `${NOTICE}\n`);
  assert.equal(r.status, 0);
});

// @spec DEPLOY-HOST-001
test("a failed binary build stops the task before the dashboard runs", () => {
  const r = run({ cargo: true });
  assert.deepEqual(r.calls, ["mise run docs:build", "cargo build --release -p cohost-dashboard"]);
  assert.notEqual(r.status, 0);
});

// @spec DEPLOY-HOST-006
test("the docs build the dashboard runs is skipped while the docs' sources are unchanged: docs:build declares sources and an output", () => {
  const docs = task("docs:build");
  assert.ok(docs.sources.includes("docs/**"));
  assert.deepEqual(docs.outputs, ["docs/.vitepress/dist/index.html"]);
});
