import { test } from "node:test";
import assert from "node:assert/strict";
import { exportStore, readExport, importPlan, StoreError } from "../src/index.js";
import { sandbox } from "./helpers.js";

// @spec STORE-KEY-002, STORE-IO-005
test("a recovery key already shown is not lost when the seed then fails: the notice reaches the terminal before the error is thrown", async () => {
  const sb = sandbox(true);
  await assert.rejects(sb.open({ seedDir: `${sb.data}/no-such-dir` }), (e: unknown) => e instanceof StoreError && /no seed/.test(e.message));
  assert.match(sb.notices.join(""), /cohost-key-1:/, "the recovery key was written");
});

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
