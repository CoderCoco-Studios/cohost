/**
 * The projections a server wrote, read from the temporary workspace root the daemon made for it (`Server.root`), and the way the settings
 * cases make them fail. Nothing here names a path outside that root or the operating system's temporary directory.
 */
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Server } from "./daemon.js";

/** The server's projections: each directory's name and `settings.json` as bytes. */
export const projections = (s: Server): Record<string, string> => {
  const dir = join(s.root, "data", "projections");
  if (!existsSync(dir)) return {};
  return Object.fromEntries(readdirSync(dir).toSorted().map((n) => [n, readFileSync(join(dir, n, "settings.json"), "utf8")]));
};

/** Makes `<root>/data` a symbolic link, which the projections refuse, and returns what undoes it. */
export const breakProjections = (s: Server): (() => void) => {
  if (!s.root.startsWith(tmpdir())) throw new Error(`the server's root ${s.root} is not inside the temporary directory`);
  const elsewhere = mkdtempSync(join(tmpdir(), "conformance-elsewhere-"));
  // The running server can write a file into data/ while it is being removed (ENOTEMPTY): the removal is retried, as rmSync retries it.
  rmSync(join(s.root, "data"), { recursive: true, force: true, maxRetries: 5, retryDelay: 20 });
  mkdirSync(s.root, { recursive: true });
  symlinkSync(elsewhere, join(s.root, "data"));
  return () => { rmSync(join(s.root, "data"), { force: true }); rmSync(elsewhere, { recursive: true, force: true }); };
};

