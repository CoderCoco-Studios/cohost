import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { composeText } from "./helpers/compose-data.js";

// Structural checks of the compose `consolidate` one-shot. Docker is not run: the file is parsed
// as YAML with merge keys resolved, so each service shows what Compose would merge from `x-ts-service`.

const root = (rel: string) => fileURLToPath(new URL(`../../../${rel}`, import.meta.url));
interface Svc {
  build?: unknown;
  image?: string;
  command?: string[];
  restart?: string;
  profiles?: string[];
  volumes?: unknown[];
  tmpfs?: string[];
  env_file?: string;
  environment?: Record<string, string>;
  healthcheck?: { disable?: boolean; test?: string[] };
  depends_on?: Record<string, { condition: string }> | string[];
}
const compose = parse(composeText(readFileSync(root("docker-compose.yml"), "utf8")), { merge: true }) as { services: Record<string, Svc> };
const svc = compose.services.consolidate!;

// @spec DEPLOY-COMPOSE-001
test("the consolidate service exists next to models", () => {
  assert.ok(svc, "consolidate is a service");
  assert.ok(compose.services.models);
});

// @spec DEPLOY-COMPOSE-018
test("consolidate runs the memory image and runs the consolidate entry point instead of the default command", () => {
  assert.match(svc.image ?? "", /^ghcr\.io\/codercoco-studios\/cohost-memory:/);
  assert.equal(svc.build, undefined);
  assert.deepEqual(svc.command, ["node", "services/memory/dist/consolidate.js", "--config-dir", "/app/config"]);
  assert.ok(existsSync(root("services/memory/src/consolidate.ts")), "the command's source exists");
  assert.equal(svc.restart, "no");
});

// @spec DEPLOY-COMPOSE-018, DEPLOY-COMPOSE-025, DEPLOY-COMPOSE-033
test("consolidate inherits the shared environment (no env file), mounts $DATA/logs and the memory unit's projection, has the /run/cohost tmpfs, and restates nothing that hides them", () => {
  const memory = compose.services.memory!;
  assert.equal(svc.env_file, undefined, "no service reads an env file (DEPLOY-COMPOSE-035)");
  assert.deepEqual(svc.volumes, [
    "$DATA/logs:/var/lib/cohost/logs",
    { type: "bind", source: "$DATA/projections/memory", target: "/app/config", read_only: true, bind: { create_host_path: false } },
  ], "the memory unit's projection, read-only and never created by Compose");
  assert.deepEqual(svc.volumes, memory.volumes);
  assert.deepEqual(svc.tmpfs, ["/run/cohost:mode=0700,size=1m"]);
  for (const k of ["DATABASE_URL", "OLLAMA_URL", "COHOST_ISOLATION"]) {
    assert.ok(svc.environment?.[k] !== undefined, `${k} is set`);
    assert.equal(svc.environment?.[k], memory.environment?.[k], k);
  }
});

// @spec DEPLOY-COMPOSE-018
test("consolidate waits for postgres healthy and ollama started, and not for redis (the entry point never opens the bus)", () => {
  assert.deepEqual(svc.depends_on, { postgres: { condition: "service_healthy" }, ollama: { condition: "service_started" } });
  for (const f of ["services/memory/src/consolidate.ts", "services/memory/src/consolidate-run.ts"]) {
    assert.doesNotMatch(readFileSync(root(f), "utf8"), /@cohost\/bus/, `${f} does not import the bus`);
  }
});

// @spec DEPLOY-COMPOSE-018
test("consolidate disables the heartbeat healthcheck it can never satisfy", () => {
  assert.deepEqual(svc.healthcheck, { disable: true });
  assert.ok(compose.services.memory!.healthcheck?.test, "the other app services keep the shared check");
});

// @spec DEPLOY-COMPOSE-004, DEPLOY-COMPOSE-019
test("the consolidate, reembed and reflect one-shots share the profile maintenance (not tools, the name of the tools service), eyes, ears and mouth each keep a profile of their own name, connector-discord the profile `discord` and the engine servers their own engine profiles; no other service has a profile", () => {
  assert.equal(svc.profiles?.length, 1);
  const [oneShots] = svc.profiles!;
  assert.equal(oneShots, "maintenance", "the one-shot profile is maintenance (it must not share the name of the tools service)");
  assert.equal(compose.services.tools!.profiles, undefined, "the tools service has no profile");
  const profiled = Object.entries(compose.services).filter(([, s]) => s.profiles).map(([n, s]) => [n, s.profiles]);
  assert.deepEqual(profiled.toSorted(), [["connector-discord", ["discord"]], ["consolidate", [oneShots]], ["ears", ["ears"]], ["eyes", ["eyes"]], ["mouth", ["mouth"]], ["reembed", [oneShots]], ["reflect", [oneShots]], ["stt-kyutai", ["kyutai"]], ["stt-nemotron", ["nemotron"]], ["tts-pocket", ["pocket"]]]); // DEPLOY-COMPOSE-004: the engine servers (DEPLOY-ENG-001..003)
});

// @spec DEPLOY-COMPOSE-015
test("consolidate, models, reembed and reflect are the only services without an unless-stopped restart policy", () => {
  const other = Object.entries(compose.services).filter(([, s]) => s.restart !== "unless-stopped").map(([n]) => n).toSorted();
  assert.deepEqual(other, ["consolidate", "models", "reembed", "reflect"]);
  assert.equal(compose.services.models!.restart, undefined);
});

// @spec DEPLOY-COMPOSE-021
test("reembed runs the memory image, runs the reembed entry point, needs postgres healthy and ollama started but no redis, and has no healthcheck", () => {
  const re = compose.services.reembed!;
  assert.ok(re, "reembed is a service");
  assert.match(re.image ?? "", /^ghcr\.io\/codercoco-studios\/cohost-memory:/);
  assert.deepEqual(re.command, ["node", "services/memory/dist/reembed.js", "--config-dir", "/app/config"]);
  assert.ok(existsSync(root("services/memory/src/reembed.ts")), "the command's source exists");
  assert.equal(re.restart, "no");
  assert.deepEqual(re.profiles, svc.profiles, "reembed is in the profile of consolidate");
  assert.deepEqual(re.healthcheck, { disable: true });
  assert.deepEqual(Object.keys(re.depends_on ?? {}).toSorted(), ["ollama", "postgres"]);
  const deps = re.depends_on;
  assert.ok(deps && !Array.isArray(deps), "reembed's depends_on is the long form");
  assert.equal(deps.postgres?.condition, "service_healthy");
  assert.equal(deps.ollama?.condition, "service_started");
});
