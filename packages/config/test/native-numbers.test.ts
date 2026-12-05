// The numbers JSON text cannot write (`Infinity`, `-Infinity`, `NaN`) across the napi boundary (CORE-BND-001): each crosses as a
// marker text in both directions, so it reaches the schema as a problem of its key (CORE-SCH-005) and is never dropped as an
// absent value, which is what a `null` is (CFG-LOAD-002).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { applySection, coerceEmptyNumbers, parseConfigText, parseYaml, readSection, unknownConfigKeys } from "../src/index.js";
import { nativeDumpYaml, nativeParseSection, nativeParseYaml, nativePlaceholderIssues } from "../src/native.js";
import { repoRoot } from "./helpers/mise.js";

const NUMBERS: [number, string, string][] = [[Infinity, "Infinity", ".inf"], [-Infinity, "-Infinity", "-.inf"], [NaN, "NaN", ".nan"]];

// @spec CORE-BND-001, CFG-LOAD-002
test("dropping the null keys of a tree keeps a number that is not finite", () => {
  for (const [n] of NUMBERS) {
    assert.deepEqual(coerceEmptyNumbers({ llm: { temperature: n, model: null }, list: [n, null] }), { llm: { temperature: n }, list: [n, null] });
  }
});

// @spec CORE-BND-001, CORE-SCH-005
test("a number that is not finite is a problem of its key and not the key's default", () => {
  for (const [n, name] of NUMBERS) {
    const r = nativeParseSection("viewer_text", { max_chars: n });
    assert.equal(r.ok, false);
    assert.deepEqual(r.issues.map((i) => ({ path: i.path, message: i.message })), [{ path: ["max_chars"], message: `Invalid input: expected number, received ${name}` }]);
  }
  assert.deepEqual(nativePlaceholderIssues({ a: Infinity, b: [NaN] }), []);
});

// @spec CORE-BND-001, CORE-SCH-005
test("a settings text with a number that is not finite fails validation at that key", () => {
  const example = readFileSync(`${repoRoot}config/config.example.yaml`, "utf8");
  for (const [n, name, word] of NUMBERS) {
    const text = example.replace("  temperature: ", `  temperature: ${word} # `);
    assert.notEqual(text, example);
    const r = parseConfigText(text);
    assert.equal(r.ok, false);
    assert.deepEqual(r.issues, [{ path: "llm.temperature", message: `Invalid input: expected number, received ${name}` }]);
    assert.deepEqual((r.raw as { llm: { temperature: number } }).llm.temperature, n);
    assert.deepEqual(parseYaml(`a: ${word}\n`), { a: n });
  }
});

// @spec CORE-BND-001
test("a text that is a marker is read as the number it marks and refused where a text is wanted", () => {
  const r = nativeParseSection("cohost", { name: "\u0000number:Infinity", streamer: "x" });
  assert.deepEqual(r.issues.map((i) => i.message), ["Invalid input: expected string, received Infinity"]);
});

// @spec CORE-BND-001, CORE-SCH-005
test("a section edit carries a number that is not finite to the schema, as a new value and as a stored one", () => {
  for (const [n, name] of NUMBERS) {
    const edited = applySection({}, "llm", { temperature: n }) as { ok: boolean; doc?: Record<string, unknown> };
    assert.equal(edited.ok, true, name);
    assert.deepEqual(edited.doc, { temperature: n });
    const problems = nativeParseSection("llm", edited.doc).issues.filter((i) => i.path[0] === "temperature");
    assert.deepEqual(problems.map((i) => i.message), [`Invalid input: expected number, received ${name}`]);
    const kept = applySection({ llm: { temperature: n } }, "llm", { max_tokens: 100 }) as { ok: boolean; doc?: Record<string, unknown> };
    assert.deepEqual(kept.doc, { temperature: n, max_tokens: 100 });
  }
});

// @spec CORE-BND-001
test("a section read shows a stored number that is not finite as the key's stored value, not as an absent key", () => {
  for (const [n] of NUMBERS) {
    const key = readSection({ llm: { temperature: n } }, "llm").keys["temperature"]!;
    assert.equal(key.source, "literal");
    assert.deepEqual(key.value, n);
  }
});

// @spec CORE-BND-001
test("the YAML writer's text for a number that is not finite is read by the crate's reader as the number", () => {
  for (const [n] of NUMBERS) {
    assert.deepEqual(nativeParseYaml(nativeDumpYaml({ a: n, list: [n] })), { a: n, list: [n] });
  }
});

// @spec CORE-BND-001
test("the unknown-key report names a key whose value is a number that is not finite", () => {
  for (const [n] of NUMBERS) assert.deepEqual(unknownConfigKeys({ llm: { bogus: n }, other: n }), ["llm.bogus", "other"]);
});
