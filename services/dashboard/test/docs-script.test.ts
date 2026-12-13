import { test } from "node:test";
import assert from "node:assert/strict";
import { task } from "../../../packages/config/test/helpers/mise.js";

// The start task is `app` (desktop-app DESK-BLD-*; its own tests are packages/config/test/desktop-app-build.test.ts). Here: that it is the
// one start command, with no flag of mise's own (DEPLOY-TOOL-025), and the docs build's skip rule that it relies on (DEPLOY-TOOL-008).

// @spec DEPLOY-TOOL-025
test("there is no dashboard task: mise run app is the one start command, and no flag selects another program", () => {
  assert.throws(() => task("dashboard"), "the dashboard task is removed");
  const app = task("app") as unknown as { usage?: string };
  assert.ok(!app.usage, "the app reads --host and --advanced itself, and rejects anything else (DESK-PROC-001)");
});

// @spec DEPLOY-TOOL-008, DESK-BLD-010
test("the docs build `mise run app` runs is skipped while the docs' sources are unchanged: docs:build declares sources and an output", () => {
  const docs = task("docs:build");
  assert.ok(docs.sources.includes("docs/**"));
  assert.deepEqual(docs.outputs, ["docs/.vitepress/dist/index.html"]);
});
