/**
 * The projections a server wrote, read from the temporary data folder the daemon made for it (`Server.dataDir`), and the way the settings
 * cases make them fail. Nothing here names a path outside that folder or the operating system's temporary directory.
 */
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Server } from "./daemon.js";

/** The server's projections: each directory's name and `settings.json` as bytes. */
export const projections = (s: Server): Record<string, string> => {
  const dir = join(s.dataDir, "projections");
  if (!existsSync(dir)) return {};
  return Object.fromEntries(readdirSync(dir).toSorted().map((n) => [n, readFileSync(join(dir, n, "settings.json"), "utf8")]));
};

/** Makes the data folder's `projections` a symbolic link, which the projections refuse, and returns what undoes it. */
export const breakProjections = (s: Server): (() => void) => {
  if (!s.dataDir.startsWith(tmpdir())) throw new Error(`the server's data folder ${s.dataDir} is not inside the temporary directory`);
  const elsewhere = mkdtempSync(join(tmpdir(), "conformance-elsewhere-"));
  const dir = join(s.dataDir, "projections");
  // The running server can write a file into projections/ while it is being removed (ENOTEMPTY): the removal is retried, as rmSync retries it.
  rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 20 });
  mkdirSync(s.dataDir, { recursive: true });
  symlinkSync(elsewhere, dir);
  return () => { rmSync(dir, { force: true }); rmSync(elsewhere, { recursive: true, force: true }); };
};
