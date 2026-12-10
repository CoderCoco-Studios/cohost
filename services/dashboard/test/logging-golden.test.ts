// The golden files the Rust logging sink is held to (dashboard-server DSRV-PROC-001) are what the TypeScript logger and its pretty
// formatter make of the corpus and of the log-file scenarios now: a change to `packages/config/src/logging.ts`, `log-file.ts` or
// `log-pretty.ts` that leaves them stale fails here. Rewrite them with
//   TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx crates/cohost-dashboard/tests/golden/capture.mts
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const golden = join(dirname(fileURLToPath(import.meta.url)), "../../../crates/cohost-dashboard/tests/golden");

// @spec DSRV-PROC-001
test("the committed golden files of the logging sink equal what the TypeScript logger records now", async () => {
  const { generate } = (await import(join(golden, "capture.mts"))) as { generate: () => Promise<Record<string, string>> };
  const files = await generate();
  assert.deepEqual(Object.keys(files).toSorted(), ["file-cases.json", "json-cases.json", "pretty-cases.json"]);
  // Root ignores directory permissions, so a scenario that changes one (a `chmod` step) records another outcome there, as the Rust test
  // skips it as root; the file's other scenarios are compared as they are.
  const root = process.geteuid?.() === 0;
  const withoutChmod = (text: string): unknown => (JSON.parse(text) as { steps: { op: string }[] }[]).filter((sc) => !root || !sc.steps.some((s) => s.op === "chmod"));
  for (const [name, text] of Object.entries(files)) {
    const committed = readFileSync(join(golden, name), "utf8");
    const same = name === "file-cases.json" ? JSON.stringify(withoutChmod(committed)) === JSON.stringify(withoutChmod(text)) : committed === text;
    assert.equal(same, true, `${name} is stale: run the generator (see this file's header) and commit the result`);
  }
});
