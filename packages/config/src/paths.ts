import { nativeConfigDir, nativeDataDir, nativeFindWorkspaceRoot } from "./native.js";

/**
 * Walk up from `start` to the nearest dir containing pnpm-workspace.yaml.
 * The `dev:<service>` mise tasks and the memory one-shots run with cwd set to the package dir, so cwd alone isn't the repo root.
 * The Rust implementation is `crates/cohost-config` (native-core).
 */
export function findWorkspaceRoot(start?: string): string | undefined {
  return nativeFindWorkspaceRoot(start);
}

/**
 * The folder that holds the unit's projection, `settings.json`: the one the process's `--config-dir <path>` (or
 * `--config-dir=<path>`) argument names, read here from `process.argv` wherever it stands among the arguments, so a program
 * parses nothing itself; without the argument, `config` under the working directory. A relative path is
 * taken from the working directory. Compose and the unit runner pass the argument. An argument with no value or an empty one,
 * or one given twice, throws an error with a one-line message (`kind` `config-dir-argument`) instead of falling back. The
 * `CONFIG_DIR` variable names the folder only in the test environment (`COHOST_TEST_ENV` set and non-empty), where the
 * argument still wins; elsewhere it has no effect.
 */
// @spec CFG-DIR-001, CFG-DIR-002, CFG-DIR-008, CFG-DIR-009, CFG-DIR-010
export const configDir = (): string => nativeConfigDir(process.argv.slice(2));

/**
 * Where services keep generated files they must remember across restarts: the per-user data folder, `cohost` under an absolute
 * `XDG_DATA_HOME`, else `~/.local/share/cohost` (`/var/lib/cohost` in a container, whose image sets `XDG_DATA_HOME=/var/lib`).
 * Each service writes only under `<dataDir()>/<service>/`. The test environment (`COHOST_TEST_ENV` set and non-empty, deployment
 * DEPLOY-TOOL-022) names its own with `COHOST_DATA_DIR` and has no default: resolving one there without it throws. Elsewhere
 * `COHOST_DATA_DIR` has no effect, so the data directory is never an operator setting.
 */
// @spec CFG-DIR-006, CFG-DIR-007
export function dataDir(): string {
  return nativeDataDir();
}
