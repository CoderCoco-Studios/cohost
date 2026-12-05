import { nativeConfigDir, nativeDataDir, nativeFindWorkspaceRoot } from "./native.js";

/**
 * Walk up from `start` to the nearest dir containing pnpm-workspace.yaml.
 * The `dev:<service>` mise tasks and the memory one-shots run with cwd set to the package dir, so cwd alone isn't the repo root.
 * The Rust implementation is `crates/cohost-config` (native-core).
 */
export function findWorkspaceRoot(start?: string): string | undefined {
  return nativeFindWorkspaceRoot(start);
}

// @spec CFG-DIR-001, CFG-DIR-002
export const configDir = (): string => nativeConfigDir();

/**
 * Where services keep generated files they must remember across restarts: `data` under the workspace root (cwd when there is
 * none; `/app/data` in a container, whose workspace root is `/app`). Each service writes only under `<dataDir()>/<service>/`.
 * The test environment (`COHOST_TEST_ENV` set and non-empty, deployment DEPLOY-TOOL-022) names its own with `COHOST_DATA_DIR`
 * and has no default: resolving one there without it throws. Elsewhere `COHOST_DATA_DIR` has no effect, so the data directory
 * is never an operator setting.
 */
// @spec CFG-DIR-006, CFG-DIR-007
export function dataDir(): string {
  return nativeDataDir();
}
