import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { outboxPath, sha256Hex } from "@cohost/config";
import { applyPersonalityOutbox, assembleSettings, importPlan, importToStore, listBackups, planChange, readExport, readParts, splitSettings, type ImportPlan } from "../src/index.js";
import { sandbox } from "./helpers.js";

// A text with an unpaired UTF-16 surrogate is refused like any other value its key cannot hold: it is not written, the stored
// value stays, and the write reports the problem at the key (config CFG-SCH-120, CFG-SCH-121), so no projection holds one.
const UNPAIRED = "holds an unpaired UTF-16 surrogate, which is not valid text";
type Refused = { ok: boolean; issues?: { path: string; message: string }[] };

// @spec STORE-SET-002, CFG-SCH-120
test("a write of a text with an unpaired surrogate is refused at its key and leaves the stored value", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    const { name } = s.config().cohost;
    const ignored = s.config().chat.ignore_users;
    for (const half of ["\ud83d", "a\udc00b"]) {
      const key = s.setKey("cohost.name", half) as Refused;
      assert.equal(key.ok, false);
      assert.deepEqual(key.issues, [{ path: "cohost.name", message: UNPAIRED }]);
      const section = s.write({ sections: { chat: { ignore_users: ["ok", half] } } }) as Refused;
      assert.equal(section.ok, false);
      assert.deepEqual(section.issues, [{ path: "chat.ignore_users.1", message: UNPAIRED }]);
    }
    assert.equal(s.config().cohost.name, name);
    assert.deepEqual(s.config().chat.ignore_users, ignored);
  } finally { s.close(); }
});

// @spec STORE-SET-002, CFG-SCH-120, CFG-SCH-121
test("a write of an emotion map with an unpaired surrogate in a value or a name is refused", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    const value = s.write({ expressions: { vmc: { happy: "\ud83d" } } }) as Refused;
    assert.equal(value.ok, false);
    assert.deepEqual(value.issues, [{ path: "expressions.vmc.happy", message: UNPAIRED }]);
    const name = s.write({ expressions: { vmc: { "h\udc00": "x" } } }) as Refused;
    assert.equal(name.ok, false);
    assert.deepEqual(name.issues, [{ path: "expressions.vmc.h\udc00", message: UNPAIRED }]);
  } finally { s.close(); }
});

// @spec STORE-SET-009
test("a write of a personality or a credential with an unpaired surrogate is refused at its path and leaves what is stored", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    assert.equal(s.write({ personality: "Be kind.", secrets: { "llm.openai.api_key": "sk-kept" } }).ok, true);
    const revision = s.revision();
    for (const half of ["\ud83d", "a\udc00b"]) {
      const text = s.write({ personality: `# Ava\n${half}\n` }) as Refused;
      assert.equal(text.ok, false);
      assert.deepEqual(text.issues, [{ path: "personality", message: UNPAIRED }]);
      const credential = s.write({ secrets: { "llm.openai.api_key": `sk-${half}` } }) as Refused;
      assert.equal(credential.ok, false);
      assert.deepEqual(credential.issues, [{ path: "llm.openai.api_key", message: UNPAIRED }]);
    }
    assert.equal(s.personality(), "Be kind.");
    assert.equal(s.secret("llm.openai.api_key"), "sk-kept");
    assert.equal(s.revision(), revision);
    // A pair is a character, and is stored as it was given.
    assert.equal(s.write({ personality: "glad 😀" }).ok, true);
    assert.equal(s.personality(), "glad 😀");
  } finally { s.close(); }
});

// @spec STORE-SET-009, STORE-OUT-002
test("a reflection outbox whose text holds an unpaired surrogate is kept and the personality stays", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    assert.equal(s.write({ personality: "Be kind." }).ok, true);
    const file = outboxPath(sb.data);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, JSON.stringify({ base: sha256Hex("Be kind."), text: "Be kind.\n\ud83d" }));
    const r = applyPersonalityOutbox(s, sb.data);
    assert.equal(r.outcome, "kept");
    assert.equal(s.personality(), "Be kind.");
  } finally { s.close(); }
});

// @spec STORE-SET-010
test("splitSettings, assembleSettings and planChange carry a text or a key with an unpaired surrogate as it was given", async () => {
  const tree = { cohost: { name: "a\ud83d" }, tools: { allow: { "s\udc00": ["x\ud83d"] } } };
  const split = splitSettings(tree);
  assert.deepEqual(split.issues, []);
  assert.deepEqual(split.sections, tree);
  assert.deepEqual(assembleSettings(split.sections), tree);
  assert.deepEqual(splitSettings({ "x\udc00": {} }).issues.map((i) => i.path), ["x\udc00"]);
  const sb = sandbox();
  const s = await sb.open();
  try {
    const plan: ImportPlan = { sections: split.sections, personality: "p\ud83d", expressions: { vmc: { "h\udc00": "\ud83d" } }, notes: [] };
    const { change } = planChange(s, plan);
    assert.deepEqual(change.sections, tree);
    assert.equal(change.personality, "p\ud83d");
    assert.deepEqual(change.expressions, plan.expressions);
  } finally { s.close(); }
});

// @spec STORE-IO-007
test("an import of a plan with an unpaired surrogate writes nothing, takes no backup and reports it at its key", async () => {
  const sb = sandbox();
  const s = await sb.open();
  const sections = s.sections();
  const plans: [ImportPlan, string][] = [
    [{ sections: { ...sections, cohost: { ...(sections.cohost as object), name: "a\ud83d" } }, notes: [] }, "cohost.name"],
    [{ expressions: { vmc: { "h\udc00": "x" } }, notes: [] }, "expressions.vmc.h\udc00"],
    [{ personality: "p\udc00", notes: [] }, "personality"],
    [{ secrets: { "llm.openai.api_key": "sk-\ud83d" }, notes: [] }, "llm.openai.api_key"],
  ];
  const revision = s.revision();
  const personality = s.personality();
  try {
    for (const [plan, path] of plans) {
      for (const dryRun of [true, false]) {
        const { result } = await importPlan(s, plan, { dryRun });
        assert.deepEqual(result, { ok: false, issues: [{ path, message: UNPAIRED }] });
      }
    }
    assert.equal(s.revision(), revision);
  } finally { s.close(); }
  for (const [plan, path] of plans) {
    for (const dryRun of [true, false]) {
      const { result } = await importToStore(plan, sb.opts, { dryRun });
      assert.deepEqual(result, { ok: false, issues: [{ path, message: UNPAIRED }] });
    }
  }
  assert.deepEqual(listBackups(sb.data), []);
  const again = await sb.open();
  try {
    assert.equal(again.revision(), revision);
    assert.equal(again.personality(), personality);
    assert.deepEqual(again.secretPaths(), []);
  } finally { again.close(); }
});

// @spec STORE-IO-007
test("an export's text or a part's text with an unpaired surrogate is an issue of that file and plans nothing", () => {
  for (const half of ["\ud83d", "\udc00"]) {
    assert.deepEqual(readExport(`cohost_export: 1\npersonality: "p${half}"\n`), { plan: { notes: [] }, issues: [{ path: "(file)", message: UNPAIRED }] });
    const parts = { settings: `cohost:\n  name: "a${half}"\n`, personality: `p${half}`, expressions: `vmc:\n  happy: "${half}"\n`, secrets: `llm:\n  openai:\n    api_key: k${half}\n` };
    assert.deepEqual(readParts(parts), { plan: { notes: [] }, issues: ["settings", "personality", "expressions", "secrets"].map((path) => ({ path, message: UNPAIRED })) });
    const one = readParts({ personality: "fine", expressions: parts.expressions });
    assert.deepEqual(one, { plan: { personality: "fine", notes: [] }, issues: [{ path: "expressions", message: UNPAIRED }] });
  }
  // A pair is a character: the text is read as any other.
  assert.equal(readParts({ personality: "glad 😀" }).plan.personality, "glad 😀");
  assert.equal(readExport("cohost_export: 1\npersonality: \"glad 😀\"\n").plan.personality, "glad 😀");
});
