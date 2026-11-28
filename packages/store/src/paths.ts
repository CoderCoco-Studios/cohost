import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { dataDir } from "@cohost/config";
import { StoreError } from "./errors.js";

/** The store's directory, `<dataDir()>/store` (STORE-DB-002). */
export const storeDir = (data: string = dataDir()): string => join(data, "store");
/** The database file, `<dataDir()>/store/cohost.db`. */
export const storeFile = (data: string = dataDir()): string => join(storeDir(data), "cohost.db");
/** Where backups go, `<dataDir()>/store/backups` (STORE-DB-008). */
export const backupDir = (data: string = dataDir()): string => join(storeDir(data), "backups");

/**
 * The master key file (STORE-KEY-001): `.config/cohost/master.key` under the home directory, which `XDG_CONFIG_HOME` does not
 * move. Outside the checkout on purpose, so a copy of the checkout, of `data/` or of a backup carries no key. The test
 * environment (`COHOST_TEST_ENV` set and non-empty, deployment DEPLOY-TOOL-022) names its own with `COHOST_KEY_FILE` and has no
 * default: resolving one there without it throws. Elsewhere `COHOST_KEY_FILE` has no effect.
 */
// @spec STORE-KEY-001
export function keyFilePath(env: NodeJS.ProcessEnv = process.env): string {
  const fixed = join(homedir(), ".config", "cohost", "master.key");
  if (!env.COHOST_TEST_ENV) return fixed;
  const named = env.COHOST_KEY_FILE;
  if (named) return resolve(named);
  // A test that got here would read or create the owner's key file, so it fails instead.
  throw new StoreError("usage", `COHOST_TEST_ENV is set but COHOST_KEY_FILE is not: refusing the default key file ${fixed}; a test must point COHOST_KEY_FILE at a temporary file`);
}

/** A UTC timestamp as `yyyymmddThhmmssZ`, the suffix of backups and of a damaged store moved aside. */
export function stamp(d: Date = new Date()): string {
  return d.toISOString().replace(/[-:]/g, "").replace(/\.\d{3}Z$/, "Z");
}
