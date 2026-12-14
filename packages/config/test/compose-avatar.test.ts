import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { composeText } from "./helpers/compose-data.js";

type Mount = string | { type?: string; source?: string; target?: string; read_only?: boolean; bind?: { create_host_path?: boolean } };
interface Svc { ports?: unknown; volumes?: Mount[]; image?: string }
const compose = parse(composeText(readFileSync(fileURLToPath(new URL("../../../docker-compose.yml", import.meta.url)), "utf8")), { merge: true }) as { services: Record<string, Svc>; volumes?: Record<string, unknown> };

// @spec DEPLOY-COMPOSE-028
test("the avatar service publishes no port and mounts only its projection, $DATA/logs and $DATA/avatar", () => {
  const avatar = compose.services.avatar!;
  assert.match(avatar.image ?? "", /^ghcr\.io\/codercoco-studios\/cohost-avatar:/);
  assert.equal(avatar.ports, undefined, "no published port");
  assert.deepEqual(avatar.volumes, [
    "$DATA/logs:/var/lib/cohost/logs",
    "$DATA/avatar:/var/lib/cohost/avatar",
    { type: "bind", source: "$DATA/projections/avatar", target: "/app/config", read_only: true, bind: { create_host_path: false } },
  ], "no model directory");
  assert.equal(Object.keys(compose.volumes ?? {}).some((v) => /avatar|model/i.test(v)), false, "no named avatar or model volume");
});
