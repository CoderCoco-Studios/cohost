import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { outboxPath, sha256Hex } from "@cohost/config";
import { openStore, type StoreOptions } from "@cohost/store";
import { runUnit } from "../src/run-unit.js";

const quiet = { warn: () => {} };
/** The checkout's seed examples, which a new store is seeded from (STORE-IO-005). */
const seedDir = fileURLToPath(new URL("../../../config", import.meta.url));

/** A checkout root with `services/<unit>/`, a sandboxed store and an entry script that reports what it was started with. */
async function world(unit: string, entryName = "probe.js", exit = 7) {
  const base = mkdtempSync(join(tmpdir(), "cohost-run-unit-"));
  const root = join(base, "ws");
  mkdirSync(join(root, "services", unit), { recursive: true });
  const data = join(base, "data");
  const store: StoreOptions = { ...quiet, seedDir, dataDir: data, keyFile: join(base, "key", "master.key") };
  const s = await openStore(store);
  assert.ok(s.write({ secrets: { "voice.openai.api_key": "sk-voice" } }).ok);
  s.setToken();
  s.close();
  const report = join(base, "report.json");
  const entry = join(base, entryName);
  writeFileSync(entry, `
const fs = require("node:fs");
let message = null;
if (process.env.COHOST_CREDENTIALS_FD) message = fs.readFileSync(Number(process.env.COHOST_CREDENTIALS_FD), "utf8");
fs.writeFileSync(${JSON.stringify(report)}, JSON.stringify({ cwd: process.cwd(), args: process.argv.slice(2), envConfigDir: process.env.CONFIG_DIR ?? null, fd: process.env.COHOST_CREDENTIALS_FD ?? null, message, token: process.env.CONTROL_TOKEN ?? null }));
if (process.env.WRITE_OUTBOX) fs.writeFileSync(process.env.WRITE_OUTBOX, process.env.OUTBOX_TEXT);
process.exit(${exit});
`.replace(/^\n/, ""));
  writeFileSync(join(base, "package.json"), JSON.stringify({ type: "commonjs" }));
  return { root, store, entry, report, data, read: () => JSON.parse(readFileSync(report, "utf8")) as Record<string, string | null> & { args: string[] } };
}

// @spec STORE-DLV-007, STORE-DLV-001, DEPLOY-TOOL-014
test("the unit runner writes the projection, starts the entry in the service directory with --config-dir naming the projection and the message on descriptor 3, and exits with the child's status", async () => {
  const w = await world("voice");
  const errs: string[] = [];
  const code = await runUnit(["voice", w.entry], { root: w.root, env: { PATH: process.env.PATH }, store: w.store, err: (l) => errs.push(l), onSignal: () => {} });
  assert.equal(code, 7, errs.join("\n"));
  const r = w.read();
  assert.equal(r.cwd, join(w.root, "services", "voice"));
  const configDir = join(w.data, "projections", "voice");
  assert.deepEqual(r.args, ["--config-dir", configDir], "the projection directory is the entry's one argument, as an absolute path");
  assert.equal(r.envConfigDir, null, "the runner sets no CONFIG_DIR");
  assert.ok(existsSync(join(configDir, "settings.json")));
  assert.equal(r.fd, "3");
  const m = JSON.parse(r.message!) as { unit: string; credentials: Record<string, string> };
  assert.equal(m.unit, "voice");
  assert.deepEqual(m.credentials, { "voice.openai.api_key": "sk-voice" });
  assert.doesNotMatch(readFileSync(join(configDir, "settings.json"), "utf8"), /sk-voice/);
});

// @spec STORE-DLV-007
test("a unit that gets no message is started with no descriptor; a CONTROL_TOKEN in the environment refuses the start", async () => {
  const w = await world("mouth", "probe.js", 0);
  assert.equal(await runUnit(["mouth", w.entry], { root: w.root, env: { PATH: process.env.PATH }, store: w.store, err: () => {}, onSignal: () => {} }), 0);
  assert.equal(w.read().fd, null);
  assert.equal(w.read().message, null);
  const errs: string[] = [];
  assert.equal(await runUnit(["mouth", w.entry], { root: w.root, env: { PATH: process.env.PATH, CONTROL_TOKEN: "an-owner-chosen-control-token-long-enough" }, store: w.store, err: (l) => errs.push(l), onSignal: () => {} }), 1);
  assert.match(errs.join("\n"), /CONTROL_TOKEN is set in the environment/);
  assert.equal(await runUnit([], { err: () => {} }), 2);
  assert.equal(await runUnit(["redis"], { root: w.root, err: () => {} }), 2, "a unit with no settings does not run on the host");
});

// @spec STORE-OUT-002, STORE-DLV-007
test("the runner applies no outbox: after reflect exits 0 the outbox is still there, the personality is unchanged and no other projection is written", async () => {
  const w = await world("memory", "reflect.js", 0);
  const s = await openStore(w.store);
  const before = s.personality()!;
  s.close();
  const text = `${before}\n## Learned\n\n### 2026-11-27\n- likes frogs\n`;
  const file = outboxPath(w.data);
  mkdirSync(join(w.data, "memory"), { recursive: true });
  const outbox = JSON.stringify({ base: sha256Hex(before), text });
  writeFileSync(file, outbox);
  const errs: string[] = [];
  assert.equal(await runUnit(["memory", w.entry], { root: w.root, env: { PATH: process.env.PATH }, store: w.store, err: (l) => errs.push(l), onSignal: () => {} }), 0);
  assert.equal(readFileSync(file, "utf8"), outbox, "the outbox is left for the app, which alone applies it");
  const after = await openStore(w.store);
  assert.equal(after.personality(), before);
  after.close();
  assert.equal(existsSync(join(w.data, "projections", "cortex")), false, "only the unit's own projection is written");
  assert.deepEqual(errs, []);
});

// @spec STORE-DLV-007
test("with no store, or a store that holds no control token, the runner creates nothing, starts nothing and exits 1 saying cohost is set up in the app", async () => {
  const base = mkdtempSync(join(tmpdir(), "cohost-run-unit-none-"));
  const root = join(base, "ws");
  mkdirSync(join(root, "services", "voice"), { recursive: true });
  const data = join(base, "data");
  const keyFile = join(base, "key", "master.key");
  const started: string[] = [];
  const spawn = ((cmd: string) => { started.push(cmd); throw new Error("nothing is started"); }) as never;
  const run = async (): Promise<string[]> => {
    const errs: string[] = [];
    assert.equal(await runUnit(["voice"], { root, env: { PATH: process.env.PATH }, store: { ...quiet, dataDir: data, keyFile }, spawn, err: (l) => errs.push(l), onSignal: () => {} }), 1);
    return errs;
  };

  assert.deepEqual(await run(), ["run-unit: cohost is not set up yet: it is set up in the app. Start the app, finish its setup, then run this again"]);
  assert.equal(existsSync(data), false, "no store is created");
  assert.equal(existsSync(keyFile), false, "no master key is created");

  // A store the app's setup has not finished: seeded, with no control token.
  (await openStore({ ...quiet, seedDir, dataDir: data, keyFile })).close();
  const errs = await run();
  assert.match(errs.join("\n"), /set up in the app/);
  assert.doesNotMatch(errs.join("\n"), /mise run/);
  assert.equal(existsSync(join(data, "projections")), false, "no projection is written");
  assert.deepEqual(started, []);
});
