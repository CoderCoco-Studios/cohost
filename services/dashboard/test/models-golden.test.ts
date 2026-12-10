// The golden file the Rust model store is held to (dashboard-server DSRV-RTE-079, DSRV-RTE-081, DSRV-RTE-082) is what `judgeHead`, the
// store's listing and `derivedName` make of the generated corpus now: a change to `services/dashboard/src/models.ts` that leaves it stale
// fails here. Rewrite it with
//   TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx crates/cohost-dashboard/tests/golden/models.mts
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const golden = join(dirname(fileURLToPath(import.meta.url)), "../../../crates/cohost-dashboard/tests/golden");

// @spec DSRV-RTE-080
test("the committed golden corpus of the model store equals what the generator records from models.ts now", async () => {
  const { generate } = (await import(join(golden, "models.mts"))) as { generate: () => Promise<Record<string, string>> };
  const files = await generate();
  assert.deepEqual(Object.keys(files), ["models-cases.json"]);
  for (const [name, text] of Object.entries(files)) {
    assert.equal(readFileSync(join(golden, name), "utf8") === text, true, `${name} is stale: run the generator (see this file's header) and commit the result`);
  }
});
