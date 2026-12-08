// The golden files the Rust event module is held to (dashboard-server DSRV-EVT-005 to DSRV-EVT-011) are what the zod schemas and the
// real `Bus` make of the corpus now: a change to `packages/bus/src/events.ts` that leaves them stale fails here. Rewrite them with
//   TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx crates/cohost-dashboard/tests/golden/events.mts
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const golden = join(dirname(fileURLToPath(import.meta.url)), "../../../crates/cohost-dashboard/tests/golden");

// @spec DSRV-EVT-008
test("the committed golden files of the event schemas equal what the generator records from events.ts now", async () => {
  const generator = join(golden, "events.mts");
  const { generate } = (await import(generator)) as { generate: () => Promise<Record<string, string>> };
  const files = await generate();
  assert.deepEqual(Object.keys(files).toSorted(), ["envelope-cases.json", "events-cases.json"]);
  for (const [name, text] of Object.entries(files)) {
    const committed = readFileSync(join(golden, name), "utf8");
    assert.equal(committed === text, true, `${name} is stale: run the generator (see this file's header) and commit the result`);
  }
});
