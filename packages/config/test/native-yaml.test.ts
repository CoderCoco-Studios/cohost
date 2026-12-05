// The Rust YAML reader against the `yaml` package it replaces for the settings pipeline (CORE-SCH-001): the same texts give the
// same value, and a text one rejects the other rejects, with its position.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";
import { parse, stringify } from "yaml";
import { nativeDumpYaml, nativeParseYaml, nativeParseConfigText } from "../src/native.js";
import { repoRoot } from "./helpers/mise.js";

const TEXTS: [string, string][] = [
  ["empty", ""], ["comment only", "# nothing\n"], ["null word", "null"], ["tilde", "~"], ["key with no value", "a:\n"], ["bool words", "a: true\nb: false\nc: yes\nd: no\ne: on\nf: off\ng: True\nh: TRUE\n"],
  ["numbers", "a: 1\nb: -2\nc: 1.5\nd: 1e3\ne: 0x1F\ng: 0o17\nh: .5\ni: +3\nj: 1_000\n"], ["inf and nan", "a: .inf\nb: -.inf\nc: .nan\n"],
  ["strings", "a: hello\nb: 'it''s'\nc: \"a\\nb\"\nd: a: b\ne: http://x/y#z\nf: 'x # y'\n"], ["multiline", "a: |\n  one\n  two\nb: >\n  folded\n  text\n"],
  ["flow", "a: [1, 2, three]\nb: {x: 1, y: [a, b]}\n"], ["nested", "a:\n  b:\n    c: 1\n  d: [1, 2]\n"], ["list of maps", "- a: 1\n  b: 2\n- a: 3\n"],
  ["anchor", "a: &x {k: 1}\nb: *x\n"], ["merge key", "a: &x {k: 1}\nb:\n  <<: *x\n  j: 2\n"], ["duplicate key", "a: 1\na: 2\n"], ["tab indent", "a:\n\tb: 1\n"], ["bad flow", "a: [unclosed\n"],
  ["bad indent", "a: 1\n b: 2\n"], ["unicode", "name: Cöhost ✓\n"], ["colon in value", "url: http://a:8080/x\n"], ["quoted number", "a: '1'\nb: \"true\"\n"], ["empty string", "a: ''\nb: \"\"\n"],
  ["wide whole numbers", "a: 12345678901234567890123\nb: 18446744073709551616\nc: 100000000000000000000\nd: 0x10000000000000000\ne: -12345678901234567890123\nf: -9223372036854775809\n"],
  ["a character outside the basic plane", "a: \"\u{1F600}\"\nb: '\u{1F600}'\nc: \u{1F600}\nd: |\n  \u{1F600}\n"], ["an escaped surrogate pair", "a: \"\\ud83d\\ude00\"\nb: '\\ud83d\\ude00'\nc: \"x\\uD83D\\uDE00 y\"\n"],
  ["multi doc", "a: 1\n---\nb: 2\n"], ["key only list", "a:\n- x\n- y\n"], ["date-like", "a: 2024-01-02\nb: 12:30\n"], ["big int", "n: 9007199254740993\n"],
  ["bool in list", "[yes, No, TRUE]"], ["scalar doc", "hello"], ["number doc", "42"],
];

// @spec CORE-SCH-001
test("the Rust YAML reader and the yaml package read the same texts to the same value", () => {
  const diffs: string[] = [];
  for (const [label, text] of TEXTS) {
    let expected: { ok: true; value: unknown } | { ok: false };
    try { expected = { ok: true, value: parse(text) ?? null }; } catch { expected = { ok: false }; }
    let actual: { ok: true; value: unknown } | { ok: false };
    try { actual = { ok: true, value: nativeParseYaml(text) }; } catch { actual = { ok: false }; }
    if (!isDeepStrictEqual(expected, actual)) diffs.push(`${label}: yaml ${JSON.stringify(expected)} / rust ${JSON.stringify(actual)}`);
  }
  assert.equal(diffs.length, 0, diffs.join("\n"));
});

// A number written with a leading zero (`010`) stays text in Rust and is a decimal number in the `yaml` package; no setting is
// written that way, and a quoted id (CFG-SCH-040) is the supported form for ids.
// @spec CORE-SCH-001
test("a number with a leading zero stays text", () => {
  assert.deepEqual(nativeParseYaml("a: 010\n"), { a: "010" });
});

// @spec CORE-BND-001
test("a number that is not finite is read as that number", () => {
  assert.deepEqual(nativeParseYaml("a: .inf\nb: -.inf\nc: .nan\nd: [.inf]\n"), { a: Infinity, b: -Infinity, c: NaN, d: [Infinity] });
});

// @spec CORE-SCH-001
test("the shipped example files read to the same value", () => {
  for (const f of ["config/config.example.yaml", "config/expressions.example.yaml", "config/secrets.example.yaml"]) {
    const text = readFileSync(`${repoRoot}${f}`, "utf8");
    assert.deepEqual(nativeParseYaml(text), JSON.parse(JSON.stringify(parse(text) ?? null)), f);
  }
});

// @spec CFG-LOAD-007
test("a text that is not YAML is reported with its position and never quotes the text", () => {
  const r = nativeParseConfigText("password: hunter2\na: [unclosed\n", {}, {}) as { ok: boolean; kind: string; issues: { message: string }[] };
  assert.equal(r.ok, false);
  assert.equal(r.kind, "syntax");
  assert.match(r.issues[0]!.message, /^not valid YAML at line \d+, column \d+$/);
  assert.ok(!r.issues[0]!.message.includes("hunter2"));
});

const VALUES: unknown[] = [
  "hello", "yes", "true", "null", "~", "123", "1.5", "", "a: b", "a #b", "-x", "- x", "@x", "x ", " x", "it's", "a\\b", "tab\there", "http://x/y", "qwen2.5:7b-instruct", "a, b",
  "[x]", "{x}", "*x", "!x", "%x", "| x", "> x", "? x", "é", "Systran/faster-whisper-small", ".5", "0x1F", "1e3", "On", "NO", "y", "2024-01-02", "ends:", "-", "?", ":",
  "+1", "-1", "1_000", ".inf", "NaN", "0o17", "1.", "a\"b", "a\"b'c", "ü ö", "Hello World", "x#y", "x #y", "a:b", "&anchor", "=", "<<",
  0, 3000, -5, 0.15, 1.5, -0.5, 1e21, 123456789, true, false, null, [], {}, ["a", "b"], [1, 2, 3], [[1, 2], [3]], [{ a: 1, b: 2 }, { a: 3 }], { a: 1 }, { a: { b: [1, { c: 2, d: [] }], e: {} }, f: "x" },
  { "a b": 1, "x:y": 2, "": 3, "1": 4, yes: 5, "true": 6 }, { list: ["x", "yes", "1", "a: b"], map: { k: "v" } }, [null, "x", true], { a: [] , b: {} }, ["a\nb"], { a: "x\ny" },
  { match: "^!(hi|hello)", on: ["chat"], say: ["Hey!", "Hi there"], emotion: "happy", cooldown_ms: 30000 },
];

// @spec CORE-SCH-001
test("the Rust YAML writer and the yaml package write the same text for the same value", () => {
  const diffs: string[] = [];
  for (const v of VALUES) {
    const expected = stringify(v, { lineWidth: 0 });
    const actual = nativeDumpYaml(v);
    if (expected !== actual) diffs.push(`${JSON.stringify(v)}\n   yaml ${JSON.stringify(expected)}\n   rust ${JSON.stringify(actual)}`);
  }
  assert.equal(diffs.length, 0, `${diffs.length} differences:\n${diffs.join("\n")}`);
});

// @spec MOD-CFG-004
test("a string the YAML reader would take for something else is written so that it reads back as itself", () => {
  for (const text of ["a\nb", "a\n---\nb", "#x\ny", "---", "--- x", "...", "\ufeffa", "a\t#b", "0b11", "-0o17", "+0x1F"]) {
    for (const value of [text, { p: text }, [text], { [text]: 1 }]) {
      assert.deepEqual(nativeParseYaml(nativeDumpYaml(value)), value, JSON.stringify(nativeDumpYaml(value)));
    }
  }
  assert.equal(nativeDumpYaml("a\nb"), "|-\n  a\n  b\n");
});
