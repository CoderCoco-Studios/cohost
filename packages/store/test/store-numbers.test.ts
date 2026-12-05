import { test } from "node:test";
import assert from "node:assert/strict";
import { parseYaml } from "@cohost/config";
import { assembleSettings, importPlan, readParts, splitSettings } from "../src/index.js";
import { sandbox } from "./helpers.js";

const NUMBERS = [[".inf", "Infinity", Infinity], ["-.inf", "-Infinity", -Infinity], [".nan", "NaN", NaN]] as const;

// A number that is not finite is refused like any other value its key cannot hold: it is not written, the stored value stays,
// and the write reports the problem (native-core CORE-BND-001, CORE-SCH-005).
// @spec STORE-SET-002, CORE-BND-001
test("a write of a number that is not finite is refused and leaves the stored value", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    assert.equal(s.setKey("llm.temperature", 0.5).ok, true);
    for (const [word, name] of [[".inf", "Infinity"], ["-.inf", "-Infinity"], [".nan", "NaN"]] as const) {
      const r = s.setKey("llm.temperature", parseYaml(word)) as { ok: boolean; issues?: { path: string; message: string }[] };
      assert.equal(r.ok, false, word);
      assert.deepEqual(r.issues, [{ path: "llm.temperature", message: `Invalid input: expected number, received ${name}` }]);
      assert.equal(s.config().llm.temperature, 0.5);
    }
  } finally { s.close(); }
});

// @spec STORE-SET-002, CORE-BND-001
test("a write of a section with a number that is not finite is refused and leaves the stored section", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    assert.equal(s.setKey("llm.temperature", 0.5).ok, true);
    const llm = s.sections()["llm"] as Record<string, unknown>;
    for (const [, name, n] of NUMBERS) {
      const r = s.write({ sections: { llm: { ...llm, temperature: n } } }) as { ok: boolean; issues?: { path: string; message: string }[] };
      assert.equal(r.ok, false, name);
      assert.deepEqual(r.issues, [{ path: "llm.temperature", message: `Invalid input: expected number, received ${name}` }]);
      assert.equal(s.config().llm.temperature, 0.5);
    }
  } finally { s.close(); }
});

// @spec STORE-IO-004, CORE-BND-001
test("an import's settings part with a number that is not finite holds the number in its plan and is refused by the import", async () => {
  const sb = sandbox();
  const s = await sb.open();
  try {
    assert.equal(s.setKey("llm.temperature", 0.5).ok, true);
    for (const [word, name, n] of NUMBERS) {
      const { plan, issues } = readParts({ settings: `llm:\n  temperature: ${word}\n` });
      assert.deepEqual(issues, []);
      assert.deepEqual(plan.sections, { llm: { temperature: n } });
      const { result } = await importPlan(s, plan, { dryRun: true }) as { result: { ok: boolean; issues?: { path: string; message: string }[] } };
      assert.equal(result.ok, false, name);
      assert.deepEqual(result.issues?.filter((i) => i.path === "llm.temperature"), [{ path: "llm.temperature", message: `Invalid input: expected number, received ${name}` }]);
      assert.equal(s.config().llm.temperature, 0.5);
    }
  } finally { s.close(); }
});

// @spec STORE-DB-005, CORE-BND-001
test("splitting a settings tree into sections and assembling it again keeps a number that is not finite", () => {
  for (const [, , n] of NUMBERS) {
    assert.deepEqual(splitSettings({ llm: { temperature: n } }).sections, { llm: { temperature: n } });
    assert.deepEqual(assembleSettings({ llm: { temperature: n } }), { llm: { temperature: n } });
  }
});
