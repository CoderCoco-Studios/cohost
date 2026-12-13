// The projection step of the Compose smoke check (deployment DEPLOY-SECRET-011): `tsx scripts/dev/smoke-project.ts [root]`, run by
// `scripts/compose-smoke.sh` before its first `docker compose up`. It opens a settings store of its own in a new temporary directory,
// seeded from the committed examples, with its master key beside it, and writes every unit's projection under `data/projections/` of
// `root` (the checkout by default), so every directory the Compose file mounts exists. The owner's store and master key are never opened, no credential is
// stored, and the temporary store is removed when the step ends.
// @spec DEPLOY-SECRET-011
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { openStore, projectedUnits, projectionsDir, writeProjections } from "../../packages/store/src/index.js";

const checkout = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const root = resolve(process.argv[2] ?? checkout);
const temp = mkdtempSync(join(tmpdir(), "cohost-smoke-store-"));
let status = 0;
try {
  const store = await openStore({ dataDir: join(temp, "data"), keyFile: join(temp, "master.key"), seedDir: join(checkout, "config"), profile: "other" });
  try {
    writeProjections(store, root);
  } finally {
    store.close();
  }
  process.stdout.write(`smoke: ${projectedUnits().length} projections written under ${projectionsDir(root)}\n`);
} catch (e) {
  process.stderr.write(`smoke: the projections were not written: ${(e as Error).message}\n`);
  status = 1;
} finally {
  rmSync(temp, { recursive: true, force: true });
}
process.exitCode = status;
