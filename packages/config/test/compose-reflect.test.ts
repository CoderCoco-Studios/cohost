import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { composeText } from "./helpers/compose-data.js";

// Structural checks of the Compose `reflect` one-shot, the memory reflection pass the app's Reflect action runs. Docker is not run: the
// file is parsed as YAML with merge keys resolved, so the service shows what Compose would merge from `x-ts-service`.

const root = (rel: string) => fileURLToPath(new URL(`../../../${rel}`, import.meta.url));
interface Svc {
  image?: string;
  build?: { context: string; args: { SERVICE: string } };
  command?: string[];
  restart?: string;
  profiles?: string[];
  volumes?: unknown[];
  tmpfs?: string[];
  env_file?: string;
  environment?: Record<string, string>;
  extra_hosts?: string[];
  healthcheck?: { disable?: boolean; test?: string[] };
  depends_on?: Record<string, { condition: string }> | string[];
}
const compose = parse(composeText(readFileSync(root("docker-compose.yml"), "utf8")), { merge: true }) as { services: Record<string, Svc> };
const version = (JSON.parse(readFileSync(root("package.json"), "utf8")) as { version: string }).version;
const svc = compose.services.reflect!;
const memory = compose.services.memory!;

/** The host path a volume entry names, in the short or the long syntax. */
const sourceOf = (v: unknown): string | undefined => (typeof v === "string" ? v.split(":")[0] : (v as { source?: string }).source);

// @spec DEPLOY-COMPOSE-040
test("reflect builds the memory image under its own name, runs the reflect entry point with the projection as its config directory, and never restarts", () => {
  assert.ok(svc, "reflect is a service");
  assert.deepEqual(svc.build, { context: ".", args: { SERVICE: "memory" } });
  assert.equal(svc.image, `cohost-reflect:${version}`);
  assert.deepEqual(svc.command, ["node", "services/memory/dist/reflect.js", "--config-dir", "/app/config"]);
  assert.ok(existsSync(root("services/memory/src/reflect.ts")), "the command's source exists");
  assert.equal(svc.restart, "no");
  assert.deepEqual(svc.profiles, ["maintenance"], "only the maintenance profile, so no `up` of the stack starts it");
  assert.deepEqual(svc.profiles, compose.services.consolidate!.profiles);
});

// @spec DEPLOY-COMPOSE-040
test("reflect inherits the shared environment and extra_hosts, reads no env file, and has no healthcheck", () => {
  assert.equal(svc.env_file, undefined);
  assert.deepEqual(svc.environment, memory.environment, "the chat model's and the database's addresses are the memory unit's");
  assert.deepEqual(svc.extra_hosts, memory.extra_hosts);
  assert.ok(svc.extra_hosts?.length, "the anchor's extra_hosts");
  assert.deepEqual(svc.healthcheck, { disable: true }, "the one-shot publishes no heartbeat");
});

// @spec DEPLOY-COMPOSE-040
test("reflect waits for postgres healthy and ollama started, and not for redis: the command never opens the bus", () => {
  assert.deepEqual(svc.depends_on, { postgres: { condition: "service_healthy" }, ollama: { condition: "service_started" } });
  for (const f of ["services/memory/src/reflect.ts", "services/memory/src/reflect-run.ts"]) {
    assert.doesNotMatch(readFileSync(root(f), "utf8"), /@cohost\/bus/, `${f} does not import the bus`);
  }
});

// @spec DEPLOY-COMPOSE-040
test("reflect mounts exactly the logs, the memory unit's projection read-only, and $DATA/memory writable and never created by Compose, with the /run/cohost tmpfs", () => {
  assert.deepEqual(svc.volumes, [
    "$DATA/logs:/var/lib/cohost/logs",
    { type: "bind", source: "$DATA/projections/memory", target: "/app/config", read_only: true, bind: { create_host_path: false } },
    { type: "bind", source: "$DATA/memory", target: "/var/lib/cohost/memory", bind: { create_host_path: false } },
  ]);
  assert.deepEqual(svc.tmpfs, ["/run/cohost:mode=0700,size=1m"]);
});

// @spec DEPLOY-COMPOSE-040
test("no other Compose service mounts $DATA/memory, and none depends on reflect", () => {
  for (const [name, s] of Object.entries(compose.services)) {
    if (name === "reflect") continue;
    assert.ok(!(s.volumes ?? []).some((v) => sourceOf(v)?.replace(/\/$/, "") === "$DATA/memory"), `${name} does not mount $DATA/memory`);
    const deps = Array.isArray(s.depends_on) ? s.depends_on : Object.keys(s.depends_on ?? {});
    assert.ok(!deps.includes("reflect"), `${name} does not depend on reflect`);
  }
});
