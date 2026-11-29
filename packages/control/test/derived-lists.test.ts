import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { EVENT_TYPES } from "@cohost/bus";
import { ConfigSchema, schemaAt } from "@cohost/config";
import { SERVICE_MANIFEST } from "../src/index.js";
import { entryProblem, OWN_BOOTSTRAP } from "../../testing/src/unit-contract.js";

// The checks that keep the manifest and the files derived from it in step: Compose, the config schema, the bus
// registry and each unit's entry file (module-contract MOD-MAN-008, MOD-MAN-009).

const units = SERVICE_MANIFEST.filter((s) => s.pnpmFilter);
const rootPath = (rel: string) => fileURLToPath(new URL(`../../../${rel}`, import.meta.url));

interface ComposeFile { services: Record<string, { profiles?: string[]; build?: { args?: { SERVICE?: string } } }> }
const composeServices = (parse(readFileSync(rootPath("docker-compose.yml"), "utf8"), { merge: true }) as ComposeFile).services;

const composeNames = units.map((u) => u.composeName);

// The optional engine servers (DEPLOY-ENG-001..003): compose services with a build of their own, and no unit.
const ENGINE_SERVERS = ["tts-pocket", "stt-nemotron", "stt-kyutai"];

// @spec MOD-MAN-008
test("every unit has a Compose service named for its composeName, and every Compose service built from the shared Dockerfile belongs to a unit", () => {
  for (const u of units) assert.ok(composeServices[u.composeName], `unit ${u.id} has no Compose service ${u.composeName}`);
  for (const [name, s] of Object.entries(composeServices)) {
    if (!s.build) continue;
    // The optional engine servers are built from their own sources, not the shared Dockerfile, and have no SERVICE argument (DEPLOY-ENG-001..003).
    if (ENGINE_SERVERS.includes(name)) continue;
    // a one-shot of a unit (memory's consolidate and reembed) is built with that unit's SERVICE argument
    const owner = s.build.args?.SERVICE;
    assert.ok(composeNames.includes(name) || (owner !== undefined && composeNames.includes(owner)), `Compose service ${name} is built from the shared Dockerfile and has no unit`);
  }
});

const shapeKeys = (s: unknown): string[] => {
  let cur = s as { _def?: { innerType?: unknown; schema?: unknown }; shape?: Record<string, unknown> };
  while (cur && !cur.shape && (cur._def?.innerType || cur._def?.schema)) cur = (cur._def!.innerType ?? cur._def!.schema) as typeof cur;
  return Object.keys(cur.shape ?? {});
};

// @spec MOD-MAN-008
test("every declared section is a path of ConfigSchema, and every section ConfigSchema defines is declared by a unit or is dashboard, renderer or stack", () => {
  for (const u of units) for (const sec of u.config) assert.ok(schemaAt(sec), `${u.id}: ${sec} is not a config path`);
  const declared = new Set(units.flatMap((u) => u.config));
  const sections = shapeKeys(ConfigSchema).flatMap((k) => (k === "brain" ? shapeKeys(schemaAt("brain")).map((c) => `brain.${c}`) : [k]));
  assert.ok(sections.length >= 10, `read ${sections.join(", ")}`);
  // `dashboard` is host-run, not a unit, `renderer` is read by the dashboard alone and `stack` by the control plane on the host:
  // the three sections no unit declares (config CFG-PRES-007).
  const hostRun = new Set(["dashboard", "renderer", "stack"]);
  // TEMPORARY (#204): the `tools` unit and its section declaration arrive with #208, which removes this allowance.
  hostRun.add("tools");
  for (const sec of sections) assert.ok(declared.has(sec) || hostRun.has(sec), `section ${sec} is declared by no unit`);
});

const registered = new Set<string>(EVENT_TYPES);
const barred = (t: string) => !registered.has(t) || t === "service.heartbeat" || t === "service.lifecycle" || /^memory\.(notes|viewers)\./.test(t);

// @spec MOD-MAN-008
test("a declared bus input or observed type must be registered and not a heartbeat, lifecycle or viewer-notes event", () => {
  for (const bad of ["no.such.event", "service.heartbeat", "service.lifecycle", "memory.notes.reply", "memory.viewers.request"]) assert.ok(barred(bad), bad);
  for (const ok of ["chat.message", "inject.result", "memory.viewer"]) assert.ok(!barred(ok), ok);
  for (const u of units) {
    for (const t of [...u.test.inputs.filter((i) => !["text", "image", "audio"].includes(i)), ...u.test.observe]) assert.ok(!barred(t), `${u.id}: ${t}`);
  }
});

/**
 * A unit that has not yet moved onto the shared bootstrap, with the chunk that moves it. Empty when every unit complies;
 * an entry here is the only way a unit may fail the entry check.
 */
const NOT_ON_RUN_SERVICE: Record<string, string> = {};

// @spec MOD-MAN-009
test("each unit's entry file reaches runService and builds no bus or heartbeat of its own", () => {
  for (const u of units) if (!NOT_ON_RUN_SERVICE[u.id]) assert.equal(entryProblem(u.composeName), undefined, u.id);
});

// The dashboard is a host process, not a manifest unit with a pnpm filter, and takes the same entry check (DASH-SRV-HTTP-016).
// @spec MOD-MAN-009, DASH-SRV-HTTP-016
test("the dashboard's entry file reaches runService and builds no bus or heartbeat of its own", () => {
  assert.equal(entryProblem("dashboard"), undefined);
});

// @spec MOD-MAN-009
test("the entry check fails for an entry that builds its own bus, heartbeat or shutdown", () => {
  for (const code of ["const bus = new Bus('x');", "startHeartbeat(bus, spec);", "onShutdown(() => {});"]) assert.ok(OWN_BOOTSTRAP.test(code), code);
  assert.ok(!OWN_BOOTSTRAP.test("await runService({ service: 'chat', main });"));
});

const stripComments = (code: string): string => code.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
const CALLS_RUN_SERVICE = /\brunService\s*(?:<[^>]*>)?\s*\(/;

/**
 * The files of a unit that name its heartbeat: every source file under `src/` that calls `runService` (an entry, a `main.ts`
 * or a `boot.ts`, wherever the unit makes the call) and its `health.ts`.
 */
const heartbeatFiles = (id: string): string[] => {
  const src = rootPath(`services/${id}/src`);
  if (!existsSync(src)) return [];
  return (readdirSync(src, { recursive: true }) as string[])
    .filter((f) => f.endsWith(".ts"))
    .filter((f) => f === "health.ts" || CALLS_RUN_SERVICE.test(stripComments(readFileSync(`${src}/${f}`, "utf8"))))
    .toSorted();
};

/** Every `service: "<name>"` literal in the unit's heartbeat files (comments removed). */
const heartbeatNames = (id: string): string[] =>
  heartbeatFiles(id).flatMap((f) => [...stripComments(readFileSync(rootPath(`services/${id}/src/${f}`), "utf8")).matchAll(/\bservice:\s*"([^"]+)"/g)].map((m) => m[1]!));

// @spec MOD-MAN-012
test("the heartbeat-name check reads every source file that calls runService: a boot.ts that makes the call is read", () => {
  assert.ok(heartbeatFiles("voice").includes("boot.ts"), `voice: ${heartbeatFiles("voice").join(", ")}`);
  assert.ok(heartbeatFiles("avatar").includes("boot.ts"), `avatar: ${heartbeatFiles("avatar").join(", ")}`);
  assert.ok(heartbeatFiles("tools").includes("main.ts"));
  assert.ok(CALLS_RUN_SERVICE.test("void runService<MouthBus>({ service: \"mouth\" })"));
  assert.ok(!CALLS_RUN_SERVICE.test("// runService({ service: \"x\" })".replace(/\/\/.*$/, "")));
});

// @spec MOD-MAN-012
test("for every unit with a Compose service, the name its healthcheck is given equals the service its heartbeat publishes", () => {
  assert.ok(readdirSync(rootPath("services")).length > 0);
  for (const u of units) {
    const given = composeServices[u.composeName]?.build?.args?.SERVICE;
    assert.equal(given, u.id, `${u.id}: its Compose service builds with SERVICE=${given}, which the healthcheck checks`);
    const published = heartbeatNames(u.composeName);
    assert.ok(published.length > 0, `${u.id}: no heartbeat service name found in its entry or health file`);
    for (const name of published) assert.equal(name, given, `${u.id}: heartbeat service ${name} is not the name its healthcheck is given (${given})`);
  }
});

// @spec MOD-MAN-014
test("every Compose service of the profiles pocket, nemotron and kyutai has a manifest unit, and each such unit has a Compose service named for its composeName", () => {
  const ENGINE_PROFILES = ["pocket", "nemotron", "kyutai"];
  const engineServices = Object.entries(composeServices).filter(([, s]) => (s.profiles ?? []).some((p) => ENGINE_PROFILES.includes(p))).map(([n]) => n).toSorted();
  assert.deepEqual(engineServices, ["stt-kyutai", "stt-nemotron", "tts-pocket"], "the three engine servers are the services of those profiles");
  const manifestNames = SERVICE_MANIFEST.map((s) => s.composeName);
  for (const name of engineServices) assert.ok(manifestNames.includes(name), `Compose service ${name} has no unit in SERVICE_MANIFEST`);
  for (const id of engineServices) {
    const unit = SERVICE_MANIFEST.find((s) => s.id === id);
    assert.ok(unit, `${id} has a unit`);
    assert.ok(composeServices[unit.composeName], `unit ${id} has no Compose service named ${unit.composeName}`);
  }
});
