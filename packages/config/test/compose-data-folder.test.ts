import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { DATA_PREFIX, composeText } from "./helpers/compose-data.js";

// The data folder in the Compose files (deployment "Compose"): every bind mount from it is under the folder the app names in
// COHOST_DATA_DIR, required, so Compose refuses to run without it; none is relative to the directory Compose runs in.

const root = (f: string): string => fileURLToPath(new URL(`../../../${f}`, import.meta.url));
const files = readdirSync(root(".")).filter((f) => /^docker-compose(\.[\w-]+)?\.yml$/.test(f));
type Mount = string | { type?: string; source?: string };
const sourceOf = (m: Mount): string => (typeof m === "string" ? m.split(":")[0]! : (m.source ?? ""));
const code = (text: string): string => text.split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");

// @spec DEPLOY-COMPOSE-047
test("every data-folder bind source begins with the required COHOST_DATA_DIR and a message naming the app, and none begins ./data or data/", () => {
  assert.ok(files.includes("docker-compose.yml"));
  let mounted = 0;
  for (const f of files) {
    const text = code(readFileSync(root(f), "utf8"));
    for (const m of text.matchAll(/\$\{COHOST_DATA_DIR([^}]*)\}/g)) {
      assert.match(m[1]!, /^:\?.*\bapp\b/, `${f}: ${m[0]} is required, with a message that the app sets it`);
    }
    const parsed = parse(composeText(text), { merge: true }) as { services?: Record<string, { volumes?: Mount[] }> };
    for (const [name, svc] of Object.entries(parsed.services ?? {})) {
      for (const m of svc.volumes ?? []) {
        const source = sourceOf(m);
        assert.doesNotMatch(source, /^(\.\/)?data(\/|$)/, `${f}: ${name} mounts ${source}`);
        if (source.startsWith("$DATA")) mounted += 1;
      }
    }
  }
  assert.ok(mounted > 0, "the base file mounts from the data folder");
});

// @spec DEPLOY-COMPOSE-047
test("the required prefix is what the test helper reads, and an unset or optional form would not be", () => {
  assert.equal(composeText("${COHOST_DATA_DIR:?the cohost app sets it}/logs:/var/lib/cohost/logs"), "$DATA/logs:/var/lib/cohost/logs");
  assert.equal(composeText("${COHOST_DATA_DIR}/logs"), "${COHOST_DATA_DIR}/logs");
  assert.equal(composeText("${COHOST_DATA_DIR:-x}/logs"), "${COHOST_DATA_DIR:-x}/logs");
  assert.ok(DATA_PREFIX.global);
});

// @spec DEPLOY-COMPOSE-039
test("no Compose service mounts the data folder's app/, a path under it, or a folder that contains it", () => {
  for (const f of files) {
    const parsed = parse(composeText(code(readFileSync(root(f), "utf8"))), { merge: true }) as { services?: Record<string, { volumes?: Mount[] }> };
    for (const [name, svc] of Object.entries(parsed.services ?? {})) {
      for (const m of svc.volumes ?? []) {
        const source = sourceOf(m).replace(/\/+$/, "");
        if (!source.startsWith("$DATA")) continue;
        assert.ok(source !== "$DATA" && source !== "$DATA/app" && !source.startsWith("$DATA/app/"), `${f}: ${name} mounts ${source}, which is, holds or lies under the app's folder`);
      }
    }
  }
});
