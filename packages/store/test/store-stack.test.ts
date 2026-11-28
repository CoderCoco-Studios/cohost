import { test } from "node:test";
import assert from "node:assert/strict";
import { unlinkSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { StoreError, checkStore, storeFile } from "../src/index.js";
import { sandbox } from "./helpers.js";

/** Rewrites one stored section document in place, outside the store's write operation (a store left invalid by a later schema). */
function editSection(data: string, path: string, edit: (doc: Record<string, unknown>) => void): void {
  const db = new DatabaseSync(storeFile(data));
  try {
    const row = db.prepare("SELECT doc FROM sections WHERE path = ?").get(path) as { doc: string } | undefined;
    const doc = row ? (JSON.parse(row.doc) as Record<string, unknown>) : {};
    edit(doc);
    db.prepare("UPDATE sections SET doc = ? WHERE path = ?").run(JSON.stringify(doc), path);
  } finally { db.close(); }
}

// @spec STORE-SET-008
test("the stack read returns, from one read transaction, the validated settings and the secret paths that hold a credential, never a value", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    assert.equal(s.write({ secrets: { "connections.discord.token": "  SECRET-DISCORD-TOKEN  ", "llm.openai.api_key": "sk-SECRET" } }).ok, true);
    assert.equal(s.setKey("stack.gpu", "on").ok, true);
    let inside = false;
    const r = s.snapshot(() => { inside = true; return s.stackRead(); });
    assert.ok(inside);
    assert.deepEqual(r.credentials, ["connections.discord.token", "llm.openai.api_key"]);
    assert.equal(r.config.connections.discord.token, "", "the settings carry no credential");
    assert.equal(r.config.llm.openai.api_key, "");
    assert.equal(r.config.stack?.gpu, "on");
    assert.deepEqual(r.config, s.config());
    assert.doesNotMatch(JSON.stringify(r), /SECRET/);
    const plain = s.stackRead();
    assert.deepEqual(plain, r, "outside a snapshot it takes its own read transaction");
  } finally { s.close(); }
});

// @spec STORE-SET-008, STORE-RCV-001
test("the stack read fails as checkStore reports when the store cannot be used: invalid stored settings, a missing key", async () => {
  const sb = sandbox();
  const s0 = await sb.open();
  assert.equal(s0.write({ secrets: { "connections.discord.token": "SECRET-DISCORD-TOKEN" } }).ok, true);
  s0.close();

  editSection(sb.data, "llm", (doc) => { doc.temperature = 7; });
  const problems = await checkStore(sb.opts);
  assert.deepEqual(problems.map((p) => [p.cause, p.path]), [["settings", "llm.temperature"]]);
  const s1 = await sb.open();
  try {
    assert.throws(() => s1.stackRead(), (e: unknown) => e instanceof StoreError && e.kind === "invalid" && e.issues.some((i) => i.path === "llm.temperature"));
  } finally { s1.close(); }

  editSection(sb.data, "llm", (doc) => { delete doc.temperature; });
  unlinkSync(sb.keyFile);
  const keyProblems = await checkStore(sb.opts);
  assert.deepEqual(keyProblems.map((p) => p.cause), ["key"]);
  const s2 = await sb.open({ keyOptional: true });
  try {
    assert.throws(() => s2.stackRead(), (e: unknown) => e instanceof StoreError && e.kind === "key-missing" && e.message === keyProblems[0]!.message);
  } finally { s2.close(); }
});

// @spec STORE-SET-008, STORE-RCV-001
test("the stack read fails on every problem checkStore reports: an unknown stored key, a credential row that does not decrypt", async () => {
  const sb = sandbox();
  const s0 = await sb.open();
  assert.equal(s0.write({ secrets: { "connections.discord.token": "SECRET-DISCORD-TOKEN" } }).ok, true);
  s0.close();

  editSection(sb.data, "llm", (doc) => { doc.not_a_key = 1; });
  assert.deepEqual((await checkStore(sb.opts)).map((p) => [p.cause, p.path]), [["settings", "llm.not_a_key"]]);
  const s1 = await sb.open();
  try {
    assert.doesNotThrow(() => s1.config(), "the schema alone accepts an unknown key");
    assert.throws(() => s1.stackRead(), (e: unknown) => e instanceof StoreError && e.kind === "invalid" && e.issues.some((i) => i.path === "llm.not_a_key"));
  } finally { s1.close(); }
  editSection(sb.data, "llm", (doc) => { delete doc.not_a_key; });

  const db = new DatabaseSync(storeFile(sb.data));
  try { db.prepare("UPDATE secrets SET ciphertext = ? WHERE path = ?").run(Buffer.from("not the sealed value"), "connections.discord.token"); } finally { db.close(); }
  assert.deepEqual((await checkStore(sb.opts)).map((p) => p.cause), ["damaged"]);
  const s2 = await sb.open({ keyOptional: true });
  try {
    assert.throws(() => s2.stackRead(), (e: unknown) => e instanceof StoreError && e.kind === "damaged" && !/SECRET/.test(e.message));
  } finally { s2.close(); }
});

// @spec STORE-SET-008
test("the stack read is one read transaction: a write another program commits while it reads does not reach its result", async () => {
  const sb = sandbox();
  const s = await sb.open();
  const other = await sb.open();
  try {
    const config = s.config.bind(s);
    let wrote = false;
    s.config = () => {
      const c = config();
      if (!wrote) { wrote = true; assert.equal(other.write({ secrets: { "llm.openai.api_key": "sk-SECRET" } }).ok, true); }
      return c;
    };
    const r = s.stackRead();
    assert.ok(wrote, "the other program wrote in the middle of the read");
    assert.deepEqual(r.credentials, [], "the credential written after the read began is not in its result");
    assert.deepEqual(s.secretPaths(), ["llm.openai.api_key"], "a later read sees it");
  } finally { other.close(); s.close(); }
});
