import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHmac, scryptSync } from "node:crypto";
import { closeSync, mkdtempSync, openSync } from "node:fs";
import { open, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { pathToFileURL } from "node:url";
import { BearerChecker, StoreError, earsListenerKey, makeVerifier, parseVerifier, storeFile } from "../src/index.js";
import { repo, sandbox } from "./helpers.js";

const TOKEN = "a-control-token-of-at-least-32-characters";

// @spec STORE-TOK-002, CTRL-RUNTIME-017
test("setting the token stores an scrypt verifier, a new session key and the derived ears listener key, and never the token", async () => {
  const sb = sandbox();
  const s = await sb.open();
  s.setToken(`  ${TOKEN}  `);
  const db = new DatabaseSync(storeFile(sb.data));
  const v = parseVerifier(String(db.prepare("SELECT value FROM meta WHERE key = 'token_verifier'").get()!.value))!;
  assert.deepEqual({ alg: v.alg, N: v.N, r: v.r, p: v.p, maxmem: v.maxmem }, { alg: "scrypt", N: 32768, r: 8, p: 1, maxmem: 67108864 });
  assert.equal(Buffer.from(v.salt, "base64url").length, 16);
  assert.ok(scryptSync(TOKEN, Buffer.from(v.salt, "base64url"), 32, { N: 32768, r: 8, p: 1, maxmem: 67108864 }).equals(Buffer.from(v.hash, "base64url")));
  const names = db.prepare("SELECT name FROM keys ORDER BY name").all().map((r) => r.name);
  assert.deepEqual(names, ["ears-listener", "session"]);
  // The token appears nowhere in the file.
  const dump = JSON.stringify(db.prepare("SELECT * FROM meta").all()) + JSON.stringify(db.prepare("SELECT hex(ciphertext) AS c FROM keys").all());
  assert.ok(!dump.includes(TOKEN));
  db.close();
  assert.equal(s.earsListenerKey(), createHmac("sha256", TOKEN).update("cohost/ears-listener/v1").digest("hex"));
  assert.equal(earsListenerKey(` ${TOKEN}\n`), s.earsListenerKey());
  const first = s.sessionKey();
  assert.equal(first?.length, 32);
  assert.notEqual(first!.toString("hex"), s.earsListenerKey(), "the session key is not the ears listener key (CTRL-RUNTIME-017)");
  s.setToken(TOKEN);
  assert.ok(!s.sessionKey()!.equals(first!), "setting the token again replaces the session key");
  s.close();
});

// @spec STORE-TOK-001
test("a token shorter than 32 characters after trimming is refused without naming it, and nothing changes", async () => {
  const sb = sandbox();
  const s = await sb.open();
  const rev = s.revision();
  assert.throws(() => s.setToken(`   ${"x".repeat(31)}   `), (e: StoreError) => e.kind === "usage" && !e.message.includes("xxxx"));
  assert.equal(s.revision(), rev);
  assert.equal(s.hasVerifier(), false);
  s.close();
});

// @spec STORE-TOK-003
test("a bearer is checked by scrypt in constant time; a verified value is remembered, and forgotten when the verifier changes", async () => {
  let verifier = JSON.stringify(makeVerifier(TOKEN));
  const c = new BearerChecker(() => verifier);
  assert.equal(await c.check("wrong-value"), "bad");
  assert.equal(await c.check(""), "bad");
  assert.equal(await c.check(TOKEN), "ok");
  const t0 = performance.now();
  assert.equal(await c.check(TOKEN), "ok");
  assert.ok(performance.now() - t0 < 5, "a remembered value skips scrypt");
  verifier = JSON.stringify(makeVerifier("another-token-that-is-long-enough-to-use"));
  assert.equal(await c.check(TOKEN), "bad", "the remembered value is forgotten with the old verifier");
  assert.equal(await new BearerChecker(() => undefined).check(TOKEN), "bad");
});

// @spec STORE-TOK-003
test("one scrypt runs at a time with at most four waiting: a fifth waiting check is answered busy at once", async () => {
  const verifier = JSON.stringify(makeVerifier(TOKEN));
  const c = new BearerChecker(() => verifier);
  const checks = Array.from({ length: 6 }, (_, i) => c.check(`bad-${i}`));
  const results = await Promise.all(checks);
  assert.deepEqual(results.toSorted(), ["bad", "bad", "bad", "bad", "bad", "busy"]);
  assert.equal(await c.check("bad-again"), "bad", "the queue drains");
});

/**
 * Holds every thread of Node's shared pool until `release` is called: each waits in `open()` on a named pipe nobody writes. `release`
 * opens each pipe for writing, which lets its reader through.
 */
function holdPool(): { release(): Promise<void> } {
  const dir = mkdtempSync(join(tmpdir(), "cohost-store-pool-"));
  const size = Number(process.env.UV_THREADPOOL_SIZE) > 0 ? Number(process.env.UV_THREADPOOL_SIZE) : 4;
  const pipes = Array.from({ length: size }, (_, i) => join(dir, `pipe-${i}`));
  for (const p of pipes) execFileSync("mkfifo", [p]);
  const readers = pipes.map((p) => open(p, "r"));
  return {
    async release() {
      for (const p of pipes) closeSync(openSync(p, "w"));
      for (const r of readers) await (await r).close();
    },
  };
}

/** `work`, failing after `ms` when it has not settled. */
function within<T>(ms: number, work: Promise<T>): Promise<T> {
  let timer: NodeJS.Timeout | undefined;
  const late = new Promise<never>((_, reject) => { timer = setTimeout(() => { reject(new Error(`not settled after ${ms} ms`)); }, ms); });
  return Promise.race([work, late]).finally(() => { clearTimeout(timer); });
}

// @spec STORE-TOK-006
test("bearer checks take no thread of Node's shared pool: with every pool thread held, a checker's and a store's checks are all answered", async () => {
  const verifier = JSON.stringify(makeVerifier(TOKEN));
  const c = new BearerChecker(() => verifier);
  const sb = sandbox();
  const s = await sb.open();
  s.setToken(TOKEN);
  const pool = holdPool();
  try {
    const own = await within(30_000, Promise.all(Array.from({ length: 6 }, (_, i) => c.check(`bad-${i}`))));
    assert.deepEqual(own.toSorted(), ["bad", "bad", "bad", "bad", "bad", "busy"]);
    assert.equal(await within(30_000, c.check(TOKEN)), "ok");
    const stores = await within(30_000, Promise.all(Array.from({ length: 6 }, (_, i) => s.checkBearer(`bad-${i}`))));
    assert.deepEqual(stores.toSorted(), ["bad", "bad", "bad", "bad", "bad", "busy"]);
    assert.equal(await within(30_000, s.checkBearer(TOKEN)), "ok");
  } finally {
    await pool.release();
    s.close();
  }
});

// @spec STORE-TOK-006
test("work of Node's shared pool does not wait behind bearer checks: a file read issued after five wrong values settles before the last of them", async () => {
  const verifier = JSON.stringify(makeVerifier(TOKEN));
  const c = new BearerChecker(() => verifier);
  const settled: string[] = [];
  const checks = Array.from({ length: 5 }, (_, i) => c.check(`bad-${i}`).then((r) => { settled.push(`check-${i}`); return r; }));
  const read = readFile(join(repo, "package.json")).then(() => { settled.push("read"); });
  assert.deepEqual(await Promise.all(checks), ["bad", "bad", "bad", "bad", "bad"]);
  await read;
  assert.deepEqual(settled.filter((x) => x !== "read"), ["check-0", "check-1", "check-2", "check-3", "check-4"], "the checks are answered in the order they were made");
  assert.ok(settled.indexOf("read") < settled.indexOf("check-4"), settled.join(" "));
});

/** Runs `script` (an ES module that has `store`, this package, in scope) in a Node process of its own, with one pool thread. */
function runScript(script: string): { status: number | null; signal: string | null; stdout: string; stderr: string } {
  const index = pathToFileURL(join(repo, "packages/store/src/index.ts")).href;
  const sbx = sandbox();
  const r = spawnSync(process.execPath, ["--import", "tsx", "--input-type=module", "-e", `const store = await import(${JSON.stringify(index)});\n${script}`], {
    cwd: join(repo, "packages/store"),
    encoding: "utf8",
    timeout: 120_000,
    env: { ...process.env, UV_THREADPOOL_SIZE: "1", SCRIPT_DATA: sbx.data, SCRIPT_KEY: sbx.keyFile, SCRIPT_SEED: join(repo, "config"), SCRIPT_TOKEN: TOKEN },
  });
  return { status: r.status, signal: r.signal, stdout: r.stdout, stderr: r.stderr };
}

// @spec STORE-TOK-006
test("a process whose bearer checks were all answered exits on its own, and one that exits with checks waiting exits cleanly", () => {
  const answered = runScript(`
    const verifier = JSON.stringify(store.makeVerifier(process.env.SCRIPT_TOKEN));
    const c = new store.BearerChecker(() => verifier);
    const results = await Promise.all(Array.from({ length: 6 }, (_, i) => c.check("bad-" + i)));
    process.stdout.write(JSON.stringify(results.toSorted()));
  `);
  assert.deepEqual({ status: answered.status, signal: answered.signal }, { status: 0, signal: null }, answered.stderr);
  assert.deepEqual(JSON.parse(answered.stdout), ["bad", "bad", "bad", "bad", "bad", "busy"]);
  const waiting = runScript(`
    const verifier = JSON.stringify(store.makeVerifier(process.env.SCRIPT_TOKEN));
    const c = new store.BearerChecker(() => verifier);
    for (let i = 0; i < 5; i++) void c.check("bad-" + i);
    process.stdout.write("exiting");
    process.exit(0);
  `);
  assert.deepEqual({ status: waiting.status, signal: waiting.signal, stdout: waiting.stdout }, { status: 0, signal: null, stdout: "exiting" }, waiting.stderr);
});

// @spec STORE-TOK-006, CORE-BND-008
test("checks waiting when the store is closed are still answered, a check after the close fails as closed, and the process exits on its own", () => {
  const r = runScript(`
    const quiet = { isTTY: false, write: () => undefined, warn: () => undefined };
    const s = await store.openStore({ dataDir: process.env.SCRIPT_DATA, keyFile: process.env.SCRIPT_KEY, seedDir: process.env.SCRIPT_SEED, notice: quiet, warn: () => undefined });
    s.setToken(process.env.SCRIPT_TOKEN);
    const waiting = Array.from({ length: 5 }, (_, i) => s.checkBearer("bad-" + i));
    s.close();
    const after = await s.checkBearer("bad-after").then(() => "answered", (e) => e.kind);
    process.stdout.write(JSON.stringify({ waiting: await Promise.all(waiting), after }));
  `);
  assert.deepEqual({ status: r.status, signal: r.signal }, { status: 0, signal: null }, r.stderr);
  assert.deepEqual(JSON.parse(r.stdout), { waiting: ["bad", "bad", "bad", "bad", "bad"], after: "closed" });
});

// @spec STORE-TOK-006
test("a worker thread terminated with bearer checks waiting leaves the process running, and it exits on its own", () => {
  const r = runScript(`
    const { Worker } = await import("node:worker_threads");
    const index = ${JSON.stringify(pathToFileURL(join(repo, "packages/store/src/index.ts")).href)};
    const worker = new Worker(\`
      import { parentPort } from "node:worker_threads";
      const store = await import(\${JSON.stringify(index)});
      const verifier = JSON.stringify(store.makeVerifier(process.env.SCRIPT_TOKEN));
      const c = new store.BearerChecker(() => verifier);
      for (let i = 0; i < 5; i++) void c.check("bad-" + i);
      parentPort.postMessage("waiting");
    \`, { eval: true });
    await new Promise((resolve, reject) => { worker.once("message", resolve); worker.once("error", reject); });
    await worker.terminate();
    const verifier = JSON.stringify(store.makeVerifier(process.env.SCRIPT_TOKEN));
    process.stdout.write(await new store.BearerChecker(() => verifier).check("bad"));
  `);
  assert.deepEqual({ status: r.status, signal: r.signal, stdout: r.stdout }, { status: 0, signal: null, stdout: "bad" }, r.stderr);
});

// @spec STORE-TOK-003, STORE-KEY-009
test("a bearer that verifies while the store has no listener key re-derives it", async () => {
  const sb = sandbox();
  const s = await sb.open();
  s.setToken(TOKEN);
  await s.resetCredentials({ isTTY: false, write: () => undefined, warn: () => undefined });
  assert.equal(s.earsListenerKey(), undefined);
  assert.equal(await s.checkBearer("not-the-token-at-all-not-the-token"), "bad");
  assert.equal(s.earsListenerKey(), undefined);
  assert.equal(await s.checkBearer(TOKEN), "ok");
  assert.equal(s.earsListenerKey(), earsListenerKey(TOKEN));
  s.close();
});

// @spec STORE-TOK-004
test("the session key is re-read when the revision changed, so a token set by another program ends sessions", async () => {
  const sb = sandbox();
  const dash = await sb.open({ profile: "dashboard" });
  const task = await sb.open();
  task.setToken(TOKEN);
  const first = dash.sessionKey();
  assert.ok(first);
  task.setToken(TOKEN);
  assert.ok(!dash.sessionKey()!.equals(first));
  dash.close();
  task.close();
});
