import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { composeText } from "./helpers/compose-data.js";

// The log files' place in the Compose stack (deployment "Log files"): every application service but `tools` mounts $DATA/logs,
// writable, nothing else mounts any part of the data folder for it, and the Docker daemon keeps a bounded copy of each service's output.

type Mount = string | { type?: string; source?: string; target?: string; read_only?: boolean; bind?: { create_host_path?: boolean } };
interface Svc { volumes?: Mount[]; logging?: unknown; build?: unknown; environment?: Record<string, string> }
const text = composeText(readFileSync(fileURLToPath(new URL("../../../docker-compose.yml", import.meta.url)), "utf8"));
const compose = parse(text, { merge: true }) as { services: Record<string, Svc>; "x-ts-service-base": Svc; "x-ts-service": Svc };

const LOGS = "$DATA/logs:/var/lib/cohost/logs";
const WITH_LOGS = ["affect", "avatar", "chat", "connector-discord", "consolidate", "cortex", "ears", "eyes", "memory", "mouth", "reembed", "reflect", "salience", "voice"];
const sourceOf = (m: Mount): string => (typeof m === "string" ? m.split(":")[0]! : (m.source ?? ""));

// @spec DEPLOY-COMPOSE-029
test("every application service but tools, the one-shots included, mounts $DATA/logs writable, and no other service has it", () => {
  for (const [name, svc] of Object.entries(compose.services)) {
    const logs = (svc.volumes ?? []).filter((m) => sourceOf(m) === "$DATA/logs");
    if (WITH_LOGS.includes(name)) assert.deepEqual(logs, [LOGS], `${name} mounts $DATA/logs at /var/lib/cohost/logs, writable`);
    else assert.deepEqual(logs, [], `${name} has no $DATA/logs mount`);
  }
  assert.ok((compose["x-ts-service"].volumes ?? []).includes(LOGS), "the x-ts-service anchor carries the mount");
  for (const name of ["tools", "models", "redis", "postgres", "ollama", "tts", "stt", "tts-pocket", "stt-nemotron", "stt-kyutai"]) {
    assert.ok(!(compose.services[name]!.volumes ?? []).some((m) => sourceOf(m).startsWith("$DATA/logs")), `${name} does not mount $DATA/logs`);
  }
  assert.deepEqual((compose.services.tools!.volumes ?? []).map(sourceOf).filter((s) => s.startsWith("$DATA")), ["$DATA/projections/tools"], "tools mounts no part of the data folder but its projection");
});

// @spec DEPLOY-COMPOSE-030
test("the $DATA/logs mount is the short form, which Compose creates on the host when it is missing", () => {
  for (const name of WITH_LOGS) {
    const long = (compose.services[name]!.volumes ?? []).filter((m) => typeof m !== "string" && m.source === "$DATA/logs");
    assert.deepEqual(long, [], `${name}: no long-form mount that could set create_host_path: false`);
  }
});

// @spec DEPLOY-COMPOSE-031
test("x-ts-service-base sets a bounded local log driver, so every application service, tools and the one-shots included, inherits it", () => {
  const driver = { driver: "local", options: { "max-size": "10m", "max-file": "3" } };
  assert.deepEqual(compose["x-ts-service-base"].logging, driver);
  for (const name of [...WITH_LOGS, "tools"]) assert.deepEqual(compose.services[name]!.logging, driver, name);
});
