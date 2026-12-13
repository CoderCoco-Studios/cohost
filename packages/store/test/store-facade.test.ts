import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { pathToFileURL } from "node:url";
import { configSection } from "@cohost/config";
import { exportStore, readExport, importPlan, restoreBackup, storeFile, StoreError } from "../src/index.js";
import { repo, sandbox } from "./helpers.js";

// @spec STORE-IO-001, STORE-IO-006
test("a personality an export's block scalar cannot carry (leading indent, tabs, control characters, CRLF) still exports and imports as the same text", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    for (const text of ["  indented first\nsecond", "\ttab\nline", "a\u001bb\nc", "line one\r\nline two\r\n"]) {
      assert.equal(s.write({ personality: text }).ok, true);
      const { plan, issues } = readExport(exportStore(s));
      assert.deepEqual(issues, [], JSON.stringify(text));
      assert.equal(plan.personality, text);
      assert.equal((await importPlan(s, plan, { dryRun: true })).result.ok, true);
    }
  } finally { s.close(); }
});

// @spec STORE-SET-002
test("a section or a credential given as undefined is removed, as before the addon", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    assert.equal(s.write({ sections: { logging: { level: "debug" } }, secrets: { "chat.youtube.api_key": "yt" } }).ok, true);
    const logging = s.sections().logging;
    assert.ok(logging);
    assert.equal(s.write({ sections: { logging: undefined } }).ok, true);
    assert.equal(s.sections().logging, undefined);
    assert.equal(s.write({ secrets: { "chat.youtube.api_key": undefined } } as never).ok, true);
    assert.equal(s.secret("chat.youtube.api_key"), undefined);
  } finally { s.close(); }
});

// @spec STORE-DB-011
test("the store id is the stored one at each read: after a restore from another store's backup it is that store's, and it stays readable after close", async () => {
  const a = sandbox();
  const b = sandbox();
  const sa = await a.open();
  const sb = await b.open();
  try {
    const own = sa.storeId;
    assert.notEqual(own, sb.storeId);
    sa.replaceFrom(await sb.backup());
    assert.equal(sa.storeId, sb.storeId);
    sa.close();
    assert.equal(sa.storeId, sb.storeId);
  } finally { sa.close(); sb.close(); }
});

// @spec CORE-BND-008
test("a closed store refuses every call with kind closed, a second close does nothing, and the key problem it had stays readable", async () => {
  const sb = sandbox();
  const s = await sb.open();
  s.close();
  s.close();
  assert.throws(() => s.revision(), (e: unknown) => e instanceof StoreError && e.kind === "closed" && /closed/.test(e.message));
  assert.equal(s.keyProblem, undefined);
});

/** A sandbox's options for a script run as a child process, and the store's file. */
function childEnv(sbx: ReturnType<typeof sandbox>): NodeJS.ProcessEnv {
  return { ...process.env, SCRIPT_DATA: sbx.data, SCRIPT_KEY: sbx.keyFile, SCRIPT_SEED: join(repo, "config") };
}
const OPEN = "const s = await store.openStore({ dataDir: process.env.SCRIPT_DATA, keyFile: process.env.SCRIPT_KEY, seedDir: process.env.SCRIPT_SEED, warn: () => undefined });";

/** Runs a module script that has the facade as `store`, in a child process. */
function runScript(sbx: ReturnType<typeof sandbox>, script: string, nodeArgs: string[] = []): { status: number | null; signal: string | null; stdout: string; stderr: string } {
  const index = pathToFileURL(join(repo, "packages/store/src/index.ts")).href;
  const r = spawnSync(process.execPath, [...nodeArgs, "--import", "tsx", "--input-type=module", "-e", `const store = await import(${JSON.stringify(index)});\n${script}`], {
    cwd: repo, encoding: "utf8", timeout: 120_000, env: childEnv(sbx),
  });
  return { status: r.status, signal: r.signal, stdout: r.stdout, stderr: r.stderr };
}

// @spec CORE-BND-010
test("calls on one handle that overlap run in the order they were made: a backup holds the write made before it and not the one made after it", async () => {
  const sb = sandbox();
  const other = sandbox();
  const s = await sb.open();
  const reader = await other.open();
  try {
    const levels = ["debug", "info", "warn", "error", "fatal", "trace", "debug", "warn"];
    for (let i = 0; i + 1 < levels.length; i++) {
      assert.equal(s.setKey("logging.level", levels[i]).ok, true);
      // The backup is queued for another thread; the write after it runs on this one, at once.
      const backup = s.backup();
      assert.equal(s.setKey("logging.level", levels[i + 1]).ok, true);
      reader.replaceFrom(await backup);
      assert.equal((reader.sections().logging as { level: string }).level, levels[i], `backup ${i}`);
      assert.equal((s.sections().logging as { level: string }).level, levels[i + 1]);
    }
  } finally { s.close(); reader.close(); }
});

// @spec CORE-BND-008, CORE-BND-010
test("a call made before close completes before the close does, and a call made after it fails as closed", async () => {
  const sb = sandbox();
  const s = await sb.open();
  const backup = s.backup();
  const plan = s.importPlan(JSON.stringify(readExport(exportStore(s)).plan), true);
  s.close();
  const file = await backup;
  assert.ok(existsSync(file), file);
  assert.equal((JSON.parse(await plan) as { result: { ok: boolean } }).result.ok, true);
  await assert.rejects(s.backup(), (e: unknown) => e instanceof StoreError && e.kind === "closed");
  assert.throws(() => s.revision(), (e: unknown) => e instanceof StoreError && e.kind === "closed" && e.message === "the settings store is closed");
});

// @spec CORE-BND-009
test("a store that was never closed is closed when its handle is collected and when the process exits, by returning, by process.exit and by a signal Node turns into an exit", async () => {
  // SQLite removes a store's write-ahead log when its last connection is closed, and leaves it when the process dies with the store open.
  const wal = (sbx: ReturnType<typeof sandbox>): string => `${storeFile(sbx.data)}-wal`;
  const write = `${OPEN}\nif (!s.setKey("logging.level", "debug").ok) throw new Error("the write failed");\n`;

  const killed = sandbox();
  const k = runScript(killed, `${write}process.kill(process.pid, "SIGKILL");\nawait new Promise((r) => setTimeout(r, 30000));`);
  assert.equal(k.signal, "SIGKILL", k.stderr);
  assert.ok(existsSync(wal(killed)), "a process killed with the store open leaves the write-ahead log");

  const exits: Record<string, string> = {
    "returning": "",
    "process.exit": "process.exit(0);",
    "a signal turned into an exit": 'process.on("SIGTERM", () => process.exit(0));\nprocess.kill(process.pid, "SIGTERM");\nawait new Promise((r) => setTimeout(r, 30000));',
  };
  for (const [how, script] of Object.entries(exits)) {
    const sbx = sandbox();
    const r = runScript(sbx, write + script);
    assert.deepEqual({ status: r.status, signal: r.signal }, { status: 0, signal: null }, `${how}: ${r.stderr}`);
    assert.ok(existsSync(storeFile(sbx.data)), how);
    assert.ok(!existsSync(wal(sbx)), `${how}: the store was left open`);
    const s = await sbx.open();
    try { assert.equal((s.sections().logging as { level: string }).level, "debug", how); } finally { s.close(); }
  }

  const collected = sandbox();
  const c = runScript(collected, `
    const { existsSync } = await import("node:fs");
    const wal = store.storeFile(process.env.SCRIPT_DATA) + "-wal";
    await (async () => { ${write} process.stdout.write(existsSync(wal) ? "open " : "no-log "); })();
    for (let i = 0; i < 200 && existsSync(wal); i++) { globalThis.gc(); await new Promise((r) => setTimeout(r, 10)); }
    process.stdout.write(existsSync(wal) ? "left open" : "closed");
    await new Promise((r) => setTimeout(r, 50));
  `, ["--expose-gc"]);
  assert.deepEqual({ status: c.status, stdout: c.stdout }, { status: 0, stdout: "open closed" }, c.stderr);
});

// @spec CORE-BND-002
test("a failure of the store addon is rethrown as a StoreError of the same kind and message, with its issues, and anything else as kind internal", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    // A caller's mistake, a closed-over kind of the crate: the class, the kind and the readable message.
    let usage: unknown;
    try { s.setToken("short"); } catch (e) { usage = e; }
    assert.ok(usage instanceof StoreError, String(usage));
    assert.equal(usage.name, "StoreError");
    assert.equal(usage.kind, "usage");
    assert.match(usage.message, /^the control token must be at least 32 characters long/);
    assert.doesNotMatch(usage.message, /^\{/, "the message is the readable text, not the JSON that crossed");
    // A rejected promise crosses the same way.
    await assert.rejects(restoreBackup(join(sb.data, "no-such-backup.db"), sb.opts), (e: unknown) => e instanceof StoreError && typeof e.kind === "string" && e.kind !== "internal" && !e.message.startsWith("{"));
    // A failure whose message is not the error JSON (napi refusing an argument): kind internal, carrying the raw message.
    let raw: unknown;
    try { s.secret(7 as unknown as string); } catch (e) { raw = e; }
    assert.ok(raw instanceof StoreError, String(raw));
    assert.equal(raw.kind, "internal");
    assert.ok(raw.message.length > 0 && !raw.message.startsWith("{"));
  } finally { s.close(); }
  // The store that fails validation at its key reports the issues as data.
  let invalid: unknown;
  const other = sandbox();
  const t = await other.open();
  try {
    const db = new DatabaseSync(storeFile(other.data));
    db.prepare("UPDATE sections SET doc = ? WHERE path = 'logging'").run(JSON.stringify({ level: "loud" }));
    db.close();
    try { t.config(); } catch (e) { invalid = e; }
  } finally { t.close(); }
  assert.ok(invalid instanceof StoreError, String(invalid));
  assert.equal(invalid.kind, "invalid");
  assert.deepEqual(invalid.issues.map((i) => i.path), ["logging.level"]);
});

// @spec CORE-SCH-006
test("a write is validated once, inside the crate, with the settings schema's own issue for the value", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    const before = s.revision();
    const refused = s.setKey("voice.speed", -1) as { ok: boolean; issues?: { path: string; message: string }[] };
    assert.equal(refused.ok, false);
    const viaSchema = configSection("voice").safeParse({ speed: -1 });
    assert.equal(viaSchema.success, false);
    assert.deepEqual(refused.issues?.map((i) => i.path), ["voice.speed"]);
    assert.ok(JSON.stringify(viaSchema).includes(refused.issues![0]!.message), "the store reports the schema's message");
    assert.equal(s.revision(), before, "nothing was written");
    assert.equal(s.setKey("voice.speed", 1.1).ok, true);
  } finally { s.close(); }
});
