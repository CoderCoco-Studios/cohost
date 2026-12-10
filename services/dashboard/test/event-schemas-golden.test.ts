// The golden files the Rust event module is held to (dashboard-server DSRV-EVT-005 to DSRV-EVT-011) are what the zod schemas and the
// real `Bus` make of the corpus now, and each schema's structural fingerprint: a change to `packages/bus/src/events.ts` that leaves them
// stale fails here, including one no corpus case shows (a new optional member, a looser bound). Rewrite them with
//   TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx crates/cohost-dashboard/tests/golden/events.mts
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const golden = join(dirname(fileURLToPath(import.meta.url)), "../../../crates/cohost-dashboard/tests/golden");

// @spec DSRV-EVT-008, DSRV-EVT-012, DSRV-EVT-015, DSRV-EVT-017
test("the committed golden files of the event schemas equal what the generator records from events.ts now", async () => {
  const generator = join(golden, "events.mts");
  const { generate } = (await import(generator)) as { generate: () => Promise<Record<string, string>> };
  const files = await generate();
  assert.deepEqual(Object.keys(files).toSorted(), ["envelope-cases.json", "events-cases.json", "events-schemas.json", "frames-cases.json"]);
  const fingerprints = (text: string): Record<string, unknown> => JSON.parse(text) as Record<string, unknown>;
  const now = fingerprints(files["events-schemas.json"] ?? "{}");
  const committedFingerprints = fingerprints(readFileSync(join(golden, "events-schemas.json"), "utf8"));
  const drifted = [...new Set([...Object.keys(now), ...Object.keys(committedFingerprints)])].filter((type) => JSON.stringify(now[type]) !== JSON.stringify(committedFingerprints[type]));
  assert.deepEqual(drifted, [], `the schema of ${drifted.join(", ")} in events.ts is not the one the committed fingerprint records: update the Rust catalog, then run the generator (see this file's header) and commit the result`);
  for (const [name, text] of Object.entries(files)) {
    const committed = readFileSync(join(golden, name), "utf8");
    assert.equal(committed === text, true, `${name} is stale: run the generator (see this file's header) and commit the result`);
  }
});
