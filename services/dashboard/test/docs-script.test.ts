import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, mkdtempSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { task } from "../../../packages/config/test/helpers/mise.js";

// The start task is `app` (desktop-app DESK-BLD-*; its own tests are packages/config/test/desktop-app-build.test.ts). What stays here is
// the unlock-link task's flag (DEPLOY-TOOL-025) and the docs build's skip rule that the start task relies on (DEPLOY-TOOL-008).

// @spec DEPLOY-TOOL-025
test("there is no dashboard task: mise run app is the one start command, and no flag selects another program", () => {
  assert.throws(() => task("dashboard"), "the dashboard task is removed");
  const app = task("app") as unknown as { usage?: string };
  assert.ok(!app.usage, "the app reads --host and --advanced itself, and rejects anything else (DESK-PROC-001)");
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

// @spec DEPLOY-TOOL-008, DESK-BLD-010
test("the docs build `mise run app` runs is skipped while the docs' sources are unchanged: docs:build declares sources and an output", () => {
  const docs = task("docs:build");
  assert.ok(docs.sources.includes("docs/**"));
  assert.deepEqual(docs.outputs, ["docs/.vitepress/dist/index.html"]);
});
