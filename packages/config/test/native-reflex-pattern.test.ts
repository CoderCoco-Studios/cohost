// A reflex's `match` is accepted by the schema exactly when salience can compile it (CFG-SCH-004): salience runs
// `new RegExp(match, "i")` (`services/salience/src/reflex.ts`), so each pattern of a corpus goes through the Rust check and
// through that same call, and the two must agree.
import { test } from "node:test";
import assert from "node:assert/strict";
import { nativeParseSection } from "../src/native.js";

const rustAccepts = (pattern: string): boolean => {
  const r = nativeParseSection("brain.salience.reflexes", [{ match: pattern, say: ["a"] }]);
  for (const i of r.issues) assert.equal(i.message, "not a valid regular expression", pattern);
  return r.ok;
};
const javascriptAccepts = (pattern: string): boolean => { try { return new RegExp(pattern, "i") instanceof RegExp; } catch { return false; } };

const CORPUS: string[] = [
  // The syntax of other dialects, and what JavaScript reads where they differ.
  "(?i)hello", "(?s).", "a++", "(?>a)", "(?P<n>a)", "(?x) a", "[\\d-a]", "\\cA", "\\1", "\\k<n>", "(?m)a", "(?#c)a", "(?'n'a)", "(?|a)", "(?(1)a|b)", "(a)(?1)", "\\Qa\\E", "[[:alpha:]]", "\\A", "\\Z", "\\G", "\\h", "\\R", "\\X",
  "\\N{x}", "a?+", "a*+", "a{1}+", "[a&&b]", "[a--b]", "[[a]]", "(?i:a)", "(?-i:a)", "(?i-s:a)",
  // Ordinary patterns.
  "hello", "^hi+$", "^!(hi|hello)", "a|b", "(a)(b)\\2", "(?:a)", "(?=a)b", "(?!a)b", "(?<=a)b", "(?<!a)b", "(?<n>a)\\k<n>", "a{2}", "a{2,}", "a{2,3}", "a*?", "a+?", "a??", "a{2,3}?", "[a-z]", "[^a-z]", "\\d\\w\\s\\D\\W\\S\\b\\B", ".",
  "\\.", "\\u0041", "\\x41", "\\n\\r\\t\\f\\v\\0", "\\/", "/", "é", "😀", "[😀]", "\\ud83d\\ude00", "(?:)", "()", "(?=)", "a|", "|", "||", "(|a)", "[]", "[^]", "[a-]", "[-a]", "[a-b-c]", "[\\d-]", "[\\b]", "a{0}",
  "(?<_a1>a)", "(?<$>a)", "(?<ä>a)", "(?<n>a)|\\k<n>", "(?<n>a)(?<m>b)\\k<m>\\k<n>", "\\k<n>(?<n>a)", "(?<a>.)\\1", "(?<=a{2})b", "(a)(a)(a)(a)(a)(a)(a)(a)(a)(a)\\10",
  // What JavaScript refuses.
  "[", "a(", "\\", "(", ")", "a)", "*", "+", "?", "a**", "a{2}{3}", "a{1}{", "(?<n>a)(?<n>b)", "(?<n>a)\\k<m>", "(?<=a)+", "(?<=a)*", "(?<!a)?", "(?<=a){1}", "[z-a]", "a{3,2}", "(?", "(?<", "(?<n", "(?<n>", "(?<>a)", "(?<1>a)",
  "(?<a-b>a)", "\\k<n>(?<m>a)", "(?<n>a)\\k<", "(?<n>a)\\k", "(?<n>a)\\k<n", "^*", "$*", "^+", "$?", "^{1}", "${1}", "[😀-😁]", "[\\uD83D-\\uDE00]", "a\\",
  // The legacy syntax of a pattern compiled without the `u` flag.
  "{", "}", "a{", "a{1", "a{1,", "{1}", "a{,2}", "]", "\\8", "\\9", "\\07", "\\377", "\\400", "(a)\\2", "\\10", "\\11", "\\0", "\\00", "\\01", "[\\0]", "[\\00]", "[\\1]", "[\\8]", "\\c", "\\c1", "\\c_", "\\cz", "[\\c]", "[\\c1]",
  "[\\cA]", "[\\c_]", "[\\c*]", "\\a", "\\-", "\\z", "\\e", "\\q", "\\_", "[\\w-a]", "[a-\\w]", "[\\w-\\d]", "[a-\\d]", "[\\s-\\S]", "(?=a)*", "(?=a)+", "(?!a){2}", "(?=a)?", "(?=a){1}", "\\u", "\\u00", "\\x", "\\x4", "\\p{L}",
  "\\P{L}", "\\p", "\\pL", "[\\p{L}]", "\\k", "\\k<", "\\k<n", "[\\B]", "\\uD83D", ".{", ".{}", ".{a}", ".{1,a}", ".{1a}", "a{99999999999999999999}", "a{1,99999999999999999999}", "x{2147483648}",
  // `\u{` is the letter u and a brace, so a braced number after it is a quantifier of the u.
  "\\u{41}", "\\u{41}?", "\\u{41}+", "\\u{41}*", "\\u{41}??", "\\u{41}{1,2}", "\\u{1}*", "\\u{}", "\\u{110000}", "\\u{zz}+", "[\\u{41}]", "[\\u{41}-a]", "\\\\u{41}+", "\\c\\u{41}+",
  // A quantifier cannot follow a word boundary.
  "\\b", "\\B", "\\b*", "\\b+", "\\b?", "\\B*", "\\B+", "\\B?", "\\b{1}", "\\B{1,}", "\\b{1,2}", "\\b{", "\\b{a}", "\\b{1", "\\b{,1}", "[\\b*]", "[\\B+]", "\\\\b*", "\\\\\\b*", "a\\b*", "(\\b)*", "(?:\\b)+", "[a]\\b+", "[\\]\\b*]", "[\\]]\\b*",
];

// @spec CFG-SCH-004
test("each pattern of the corpus is accepted exactly when new RegExp(pattern, \"i\") compiles it", () => {
  const diffs = CORPUS.filter((p) => rustAccepts(p) !== javascriptAccepts(p)).map((p) => `${JSON.stringify(p)}: JavaScript ${javascriptAccepts(p) ? "compiles" : "refuses"} it`);
  assert.equal(diffs.length, 0, diffs.join("\n"));
});

/** The pieces the generated patterns are built from: each is a place where regular-expression dialects, or the modes of JavaScript's own, differ. */
const PIECES = ["a", "b", "1", "2", "0", "8", "(", ")", "(?:", "(?=", "(?!", "(?<=", "(?<!", "(?<n>", "(?<m>", "(?", "[", "]", "[^", "{", "}", ",", "*", "+", "?", "|", "^", "$", ".", "-", "\\", "\\b", "\\B", "\\d", "\\w", "\\s", "\\1", "\\2",
  "\\k<n>", "\\k<m>", "\\k", "\\c", "\\cA", "\\u", "\\u0041", "\\u{41}", "\\x", "\\x41", "\\p{L}", "\\0", "\\8", "<", ">", "n", "{1}", "{1,}", "{1,2}", "{2,1}", "😀", "é", "i", ":", "=", "!", "P", "#", " ", "\\-", "\\/", "/", "&&", "--", "\\q", "\\E"];

// @spec CFG-SCH-004
test("patterns generated from the pieces where dialects differ are accepted exactly when JavaScript compiles them", () => {
  let seed = 20261202;
  const next = (n: number): number => { seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0; return Math.floor((seed / 2 ** 32) * n); };
  const diffs: string[] = [];
  for (let i = 0; i < 4000; i++) {
    let pattern = "";
    for (let j = 1 + next(8); j > 0; j--) pattern += PIECES[next(PIECES.length)]!;
    if (rustAccepts(pattern) !== javascriptAccepts(pattern)) diffs.push(JSON.stringify(pattern));
  }
  assert.equal(diffs.length, 0, `${diffs.length} patterns differ, first ${Math.min(10, diffs.length)}: ${diffs.slice(0, 10).join(" ")}`);
});

const problemsOf = (pattern: string): string[] => nativeParseSection("brain.salience.reflexes", [{ match: pattern, say: ["a"] }]).issues.map((i) => i.message);
const nested = (open: string, depth: number): string => `${open.repeat(depth)}a${")".repeat(depth)}`;

// @spec CFG-SCH-118
test("a pattern longer than 4096 UTF-16 code units is refused as too long though JavaScript compiles it, and one of 4096 compiles", () => {
  for (const pattern of ["a".repeat(4096), "a|".repeat(2048), "\u{1F600}".repeat(2048)]) {
    assert.equal(pattern.length, 4096);
    assert.equal(javascriptAccepts(pattern), true);
    assert.deepEqual(problemsOf(pattern), []);
  }
  for (const pattern of ["a".repeat(4097), `${"a|".repeat(2048)}a`, `${"\u{1F600}".repeat(2048)}a`]) {
    assert.equal(javascriptAccepts(pattern), true);
    assert.deepEqual(problemsOf(pattern), ["must be at most 4096 UTF-16 code units long"]);
  }
});

// @spec CFG-SCH-119
test("a pattern with groups more than 255 deep is refused as too deep though JavaScript compiles it, and one 255 deep compiles", () => {
  for (const open of ["(", "(?:", "(?=", "(?<!"]) {
    assert.equal(javascriptAccepts(nested(open, 256)), true);
    assert.deepEqual(problemsOf(nested(open, 255)), [], open);
    assert.deepEqual(problemsOf(nested(open, 256)), ["must not nest groups more than 255 deep"], open);
  }
});
