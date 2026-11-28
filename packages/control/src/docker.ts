import { accessSync, constants, statSync } from "node:fs";
import { delimiter, join } from "node:path";

export type DockerBin = { ok: true; bin: string } | { ok: false; detail: string };

/** True when `name` is an executable file in a directory of `env.PATH`. */
export function onPathDefault(name: string, env: NodeJS.ProcessEnv): boolean {
  for (const dir of (env.PATH ?? "").split(delimiter)) {
    if (!dir) continue;
    const p = join(dir, name);
    try {
      if (!statSync(p).isFile()) continue;
      accessSync(p, constants.X_OK);
      return true;
    } catch { /* not in this directory */ }
  }
  return false;
}

export const DOCKER_NOT_FOUND = "Docker not found: neither docker nor docker.exe is on PATH (the setting stack.docker_bin is auto); install Docker, or set stack.docker_bin to the one you have";

/**
 * The docker executable every Docker command runs (config CFG-SCH-117): `docker` or `docker.exe` when the setting
 * `stack.docker_bin` names it, and under `auto` `docker` when it is on PATH, else `docker.exe` (the Windows Docker Desktop CLI
 * seen from WSL2). The setting is a choice of two names, never a path. Not found: a detail naming the executable looked for
 * and the setting. The argv never changes with the executable.
 */
// @spec CTRL-STACK-012
export function resolveDockerBin(setting: "auto" | "docker" | "docker.exe", env: NodeJS.ProcessEnv, onPath: (name: string, env: NodeJS.ProcessEnv) => boolean = onPathDefault): DockerBin {
  if (setting !== "auto") {
    return onPath(setting, env) ? { ok: true, bin: setting } : { ok: false, detail: `Docker not found: ${setting} is not on PATH (the setting stack.docker_bin is ${setting})` };
  }
  for (const name of ["docker", "docker.exe"]) if (onPath(name, env)) return { ok: true, bin: name };
  return { ok: false, detail: DOCKER_NOT_FOUND };
}
