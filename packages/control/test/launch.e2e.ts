import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { StackController, resolveDockerBin, defaultExec } from "../src/index.js";

// End to end against a real Docker daemon: StackController.launch and stopAll on a minimal Compose project (one
// health-checked container, on a pulled image, so the test builds none). The project is private to the test and removed
// in a finally, and the projects of earlier runs killed before theirs are removed first. Skipped where Docker
// is not usable; CI's compose-smoke job runs it on the runner's Docker (DEPLOY-CI-007).

const env = { ...process.env };
for (const k of ["COMPOSE_FILE", "COMPOSE_PROFILES", "COMPOSE_PROJECT_NAME", "COMPOSE_ENV_FILES"]) delete env[k];

async function dockerUsable(): Promise<string | undefined> {
  const d = resolveDockerBin("auto", env);
  if (!d.ok) return d.detail;
  const run = (args: string[]) => new Promise<boolean>((resolve) => {
    execFile(d.bin, args, { env, timeout: 15_000 }, (err) => resolve(!err));
  });
  if (!(await run(["compose", "version"]))) return "docker compose is not available";
  if (!(await run(["info"]))) return "no reachable Docker daemon";
  return undefined;
}
const unusable = await dockerUsable();

const PROJECT = /^cohost-e2e-(\d+)-\d+$/;

/** Whether the process `pid` is running here. */
function alive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (err) { return (err as NodeJS.ErrnoException).code === "EPERM"; }
}

/**
 * The test projects of earlier runs whose process has gone (a run killed before its `finally`), from the Compose project
 * labels of every container, so each run removes what a killed one left behind (CTRL-STACK-015).
 */
async function strayProjects(bin: string): Promise<string[]> {
  const r = await defaultExec(bin, ["ps", "-a", "--format", '{{.Label "com.docker.compose.project"}}'], { env, cwd: tmpdir(), timeoutMs: 30_000 }).catch(() => undefined);
  const names = new Set((r?.stdout ?? "").split("\n").map((l) => l.trim()));
  return [...names].filter((n) => { const m = PROJECT.exec(n); return m !== null && !alive(Number(m[1])); });
}

const COMPOSE = (name: string) => `name: ${name}
services:
  probe:
    image: redis:8.10.3-alpine
    healthcheck:
      test: ["CMD", "redis-cli", "ping"]
      interval: 1s
      timeout: 3s
      retries: 30
`;

// @spec CTRL-STACK-015
test("launch brings a health-checked container to running and healthy, stopAll stops it", { skip: unusable, timeout: 240_000 }, async () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-e2e-"));
  const project = `cohost-e2e-${process.pid}-${Date.now()}`;
  writeFileSync(join(dir, "docker-compose.yml"), COMPOSE(project));
  // Every Compose command names the GPU overlay where a GPU is found (CTRL-STACK-033): an empty one here.
  writeFileSync(join(dir, "docker-compose.gpu.yml"), "services: {}\n");
  const stack = new StackController({ cwd: dir, env });
  const bin = (resolveDockerBin("auto", env) as { bin: string }).bin;
  for (const stray of await strayProjects(bin)) {
    await defaultExec(bin, ["compose", "-p", stray, "down", "-v", "--remove-orphans"], { env, cwd: tmpdir(), timeoutMs: 120_000 }).catch(() => undefined);
  }
  try {
    const launched = await stack.launch();
    assert.equal(launched.ok, true, launched.detail ?? "no detail");
    const probe = launched.services?.find((c) => c.service === "probe");
    assert.equal(probe?.status, "running");
    assert.equal(probe?.health, "healthy");

    const stopped = await stack.stopAll();
    assert.equal(stopped.ok, true, stopped.detail ?? "no detail");
    const after = await stack.statusWithRestarts();
    assert.equal(after.docker.ok, true);
    assert.equal(after.services.find((c) => c.service === "probe")?.status, "exited");
    assert.equal(after.services.find((c) => c.service === "probe")?.restartCount, 0);
  } finally {
    await defaultExec(bin, ["compose", "down", "-v", "--remove-orphans"], { env, cwd: dir, timeoutMs: 120_000 }).catch(() => undefined);
    rmSync(dir, { recursive: true, force: true });
  }
});
