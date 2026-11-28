import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

/**
 * Walk up from `start` to the nearest dir containing pnpm-workspace.yaml.
 * The `dev:<service>` mise tasks and the memory one-shots run with cwd set to the package dir, so cwd alone isn't the repo root.
 */
export function findWorkspaceRoot(start = process.cwd()): string | undefined {
  let dir = resolve(start);
  for (;;) {
    if (existsSync(join(dir, "pnpm-workspace.yaml"))) return dir;
    const parent = dirname(dir);
    if (parent === dir) return undefined;
    dir = parent;
  }
}

// @spec CFG-DIR-001, CFG-DIR-002
export const configDir = (): string =>
  resolve(process.env.CONFIG_DIR ?? join(findWorkspaceRoot() ?? process.cwd(), "config"));

/**
 * Where services keep generated files they must remember across restarts: `data` under the workspace root (cwd when there is
 * none; `/app/data` in a container, whose workspace root is `/app`). Each service writes only under `<dataDir()>/<service>/`.
 * The test environment (`COHOST_TEST_ENV` set and non-empty, deployment DEPLOY-TOOL-022) names its own with `COHOST_DATA_DIR`
 * and has no default: resolving one there without it throws. Elsewhere `COHOST_DATA_DIR` has no effect, so the data directory
 * is never an operator setting.
 */
// @spec CFG-DIR-006, CFG-DIR-007
export function dataDir(): string {
  const fixed = resolve(findWorkspaceRoot() ?? process.cwd(), "data");
  if (!process.env.COHOST_TEST_ENV) return fixed;
  const named = process.env.COHOST_DATA_DIR;
  if (named) return resolve(named);
  // A test that got here would read or write the checkout's data/, so it fails instead.
  throw new Error(`COHOST_TEST_ENV is set but COHOST_DATA_DIR is not: refusing the default data directory ${fixed}; a test must point COHOST_DATA_DIR at a temporary directory`);
}
