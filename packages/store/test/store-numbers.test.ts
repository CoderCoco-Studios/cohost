import { test } from "node:test";
import assert from "node:assert/strict";
import { parseYaml } from "@cohost/config";
import { sandbox } from "./helpers.js";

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
