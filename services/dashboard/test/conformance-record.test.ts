import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Recorder, blessWhenPassed, blessingRefused, knownSources, normalize, parseRecord, refer, referenceFor, render, select, type RecordMode, type Source } from "./conformance/recorded.js";

const dir = mkdtempSync(join(tmpdir(), "conformance-record-"));
process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
let n = 0;
/** A recorded file holding `entries` (none: no file), and a recorder over it. */
function over(entries: Record<string, unknown> | undefined, mode: RecordMode = "both", bless = false, sources?: readonly Source[]): { file: string; r: Recorder } {
  const file = join(dir, `case-${n++}.json`);
  if (entries !== undefined) writeFileSync(file, render(new Map(Object.entries(entries))));
  return { file, r: new Recorder({ file, mode, bless, ...(sources ? { sources } : {}) }) };
}

// @spec DSRV-PAR-010
test("a file holds its keys in sorted order, one to a line, compact values and a final newline, and the same entries give the same bytes in any insertion order", () => {
  const a = render(new Map<string, unknown>([["b", [1, { z: 1, a: 2 }]], ["a", "x"], ["B", null]]));
  const b = render(new Map<string, unknown>([["a", "x"], ["B", null], ["b", [1, { z: 1, a: 2 }]]]));
  assert.equal(a, b);
  assert.equal(a, '{\n  "B": null,\n  "a": "x",\n  "b": [1,{"z":1,"a":2}]\n}\n');
  assert.equal(render(new Map()), "{}\n");
  assert.deepEqual([...parseRecord(a, "f").keys()], ["B", "a", "b"]);
  assert.throws(() => parseRecord("[1]", "f"), /does not hold one JSON object/);
  assert.deepEqual(normalize({ a: undefined, b: [undefined, 1] }), { b: [null, 1] });
});

// @spec DSRV-PAR-011
test("with both servers the Node run's value must be the file's, a key the file lacks fails, and the Rust run must equal the Node run's value", () => {
  const { r } = over({ k: [1, "two"] });
  r.same("node", "k", [1, "two"]);
  r.same("rust", "k", [1, "two"]);
  assert.throws(() => r.same("rust", "k", [1, "three"]), /the Rust server differs from the Node server on k/);

  const { r: moved } = over({ k: "old" });
  assert.throws(() => moved.same("node", "k", "new"), /is not the one in/);

  const { r: lacking } = over({ k: 1 });
  assert.throws(() => lacking.same("node", "other", 1), /holds nothing under "other"/);
  const { r: nofile } = over(undefined);
  assert.throws(() => nofile.same("node", "k", 1), /holds nothing under "k"/);

  const { r: none } = over({ k: 1 });
  assert.throws(() => none.same("rust", "k", 1), /the Node server recorded nothing under "k"/);
});

// @spec DSRV-PAR-012
test("a run with both servers fails on a key of the file that no case recorded", () => {
  const { r } = over({ a: 1, b: 2, c: 3 });
  r.same("node", "a", 1);
  r.same("node", "c", 3);
  assert.deepEqual(r.stale(), ["b"]);
  const { r: all } = over({ a: 1 });
  all.same("node", "a", 1);
  assert.deepEqual(all.stale(), []);
  // A file whose cases the Node run never reached records nothing: that run has failed elsewhere and names no stale keys.
  assert.deepEqual(over({ a: 1 }).r.stale(), []);
});

// @spec DSRV-PAR-013
test("blessing rewrites the file from the Node run, drops the keys no case recorded, and holds the Rust run to the Node run", () => {
  const { file, r } = over({ gone: 1, a: "old" }, "both", true);
  r.same("node", "b", { x: [1] });
  r.same("node", "a", "new");
  r.same("rust", "a", "new");
  assert.throws(() => r.same("rust", "b", { x: [2] }), /differs from the Node server on b/);
  assert.deepEqual(r.stale(), []);
  assert.equal(r.bless(), true);
  assert.equal(readFileSync(file, "utf8"), '{\n  "a": "new",\n  "b": {"x":[1]}\n}\n');
  assert.equal(over({}, "both", true).r.bless(), false, "a run that recorded nothing writes nothing");
  assert.equal(over({}).r.bless(), false, "no file is written unless blessing");
});

// @spec DSRV-PAR-013
test("a blessing run writes a file only when its test file's process exits with status 0", () => {
  const { file, r } = over({ a: "old" }, "both", true);
  r.same("node", "a", "new");
  assert.equal(blessWhenPassed(r, 1), false);
  assert.equal(readFileSync(file, "utf8"), '{\n  "a": "old"\n}\n', "a failed run leaves the file as it was");
  assert.equal(blessWhenPassed(r, 0), true);
  assert.equal(readFileSync(file, "utf8"), '{\n  "a": "new"\n}\n');
  const { file: kept, r: notBlessing } = over({ a: "old" });
  notBlessing.same("node", "a", "old");
  assert.equal(blessWhenPassed(notBlessing, 0), false, "a run that is not blessing writes nothing");
  assert.equal(readFileSync(kept, "utf8"), '{\n  "a": "old"\n}\n');
});

// @spec DSRV-PAR-014, DSRV-PAR-018, DSRV-PAR-019
test("the binary alone is held to the file's value and fails on a key the file lacks", () => {
  const { r } = over({ k: { a: [1, 2] } }, "rust");
  r.same("rust", "k", { a: [1, 2] });
  assert.throws(() => r.same("rust", "k", { a: [1, 3] }), /differs from the Node server on k/);
  assert.throws(() => r.same("rust", "missing", 1), /holds nothing under "missing"/);
  assert.equal(r.has("k"), true);
  assert.equal(r.has("missing"), false);
  assert.throws(() => over({}, "rust", true), /blessing needs both servers/);
});

// @spec DSRV-PAR-020
test("the binary alone fails on a key of the file that no case read, and a file none of whose cases ran names none", () => {
  const { r } = over({ a: 1, b: 2, c: 3 }, "rust");
  assert.deepEqual(r.stale(), [], "no case has run: the run has failed elsewhere");
  r.same("rust", "a", 1);
  assert.equal(r.node("c"), 3);
  assert.deepEqual(r.stale(), ["b"]);
  r.same("rust", "b", 2);
  assert.deepEqual(r.stale(), []);
  const { r: seen } = over({ a: 1, b: 2 }, "rust");
  assert.equal(seen.has("a"), true);
  assert.deepEqual(seen.stale(), ["b"], "asking whether a key has a value is reading it");
});

// @spec DSRV-PAR-021
test("a body equal to a source is recorded as the source's token, one byte off as itself, and the file does not change with the source", () => {
  const page = "<html>page one, hashed assets</html>\n";
  const sources: Source[] = [{ token: "<file page>", text: () => page }, { token: "<short>", text: () => "tiny" }];
  assert.deepEqual(refer([200, ["x"], page, { body: page }], sources), [200, ["x"], "<file page>", { body: "<file page>" }]);
  assert.deepEqual(refer(page.replace("one", "two"), sources), "<html>page two, hashed assets</html>\n", "one byte off is recorded as itself");
  assert.deepEqual(refer(`${page}\n`, sources), `${page}\n`);
  assert.deepEqual(refer(page.slice(0, -1), sources), page.slice(0, -1));
  assert.deepEqual(refer("tiny", sources), "tiny", "a text under 16 characters is never replaced");
  assert.deepEqual(refer([1, null, true], sources), [1, null, true]);
  assert.equal(referenceFor(page, sources), "<file page>");
  assert.equal(referenceFor("other", sources), undefined);

  // Through a recorder: both servers record the token, and a rebuilt page does not move it.
  const { file, r } = over({ k: [200, "<file page>"] }, "both", false, sources);
  r.same("node", "k", [200, page]);
  r.same("rust", "k", [200, page]);
  assert.throws(() => r.same("rust", "k", [200, `${page} `]), /differs from the Node server on k/);
  const rebuiltSources: Source[] = [{ token: "<file page>", text: () => "<html>page two, other hashes</html>\n" }];
  const { r: rebuilt } = over({ k: [200, "<file page>"] }, "rust", false, rebuiltSources);
  rebuilt.same("rust", "k", [200, "<html>page two, other hashes</html>\n"]);
  assert.throws(() => over({ k: [200, "<file page>"] }, "rust", false, rebuiltSources).r.same("rust", "k", [200, "<html>page two, other hashes</html>!\n"]), /differs/);
  assert.ok(file.length > 0);
});

// @spec DSRV-PAR-021
test("the sources the suite knows are the built page under each name, the built files, the examples, the generated schema and the generated manifest", () => {
  const tokens = knownSources({ "the suite's name": `Coco & <b>"Mika"</b>`, "the default": "cohost" }).map((s) => s.token);
  for (const t of ["<file services/dashboard/dist-ui/index.html>", "<file services/dashboard/dist-ui/avatar.html>", "<file config/personality.example.md>", "<file config/config.example.yaml>",
    "<file services/dashboard/dist-ui/index.html as the suite's name>", "<file services/dashboard/dist-ui/index.html as the default>", "<generated config schema>", "<generated services manifest>"]) {
    assert.ok(tokens.includes(t), `${t} is a source`);
  }
  const page = knownSources({ n: `A & "B"` }).find((s) => s.token === "<file services/dashboard/dist-ui/index.html as n>")!.text();
  assert.match(page, /content="A &amp; &quot;B&quot;"/);
  assert.doesNotMatch(page, /__COHOST_NAME__/);
});

// @spec DSRV-PAR-022
test("blessing is refused when CI is set", () => {
  assert.equal(blessingRefused({}), false);
  for (const v of ["", "0", "false"]) assert.equal(blessingRefused({ CI: v }), false, `CI=${v}`);
  for (const v of ["true", "1", "yes"]) assert.equal(blessingRefused({ CI: v }), true, `CI=${v}`);
  assert.throws(() => select({ COHOST_BLESS_CONFORMANCE: "1", CI: "true" }), /not rewritten when CI is set/);
  assert.throws(() => select({ usage_bless: "true", CI: "1" }), /not rewritten when CI is set/);
  assert.deepEqual(select({ CI: "true" }), { mode: "both", kinds: ["node", "rust"], bless: false }, "CI without blessing selects as before");
});

// @spec DSRV-PAR-014, DSRV-PAR-016
test("the environment selects both servers or the binary alone, never blesses the binary alone, and refuses another value", () => {
  assert.deepEqual(select({}), { mode: "both", kinds: ["node", "rust"], bless: false });
  assert.deepEqual(select({ COHOST_CONFORMANCE_ONLY: "" }), { mode: "both", kinds: ["node", "rust"], bless: false });
  assert.deepEqual(select({ COHOST_CONFORMANCE_ONLY: "rust" }), { mode: "rust", kinds: ["rust"], bless: false });
  assert.deepEqual(select({ COHOST_BLESS_CONFORMANCE: "1" }), { mode: "both", kinds: ["node", "rust"], bless: true });
  assert.deepEqual(select({ usage_only: "rust" }), { mode: "rust", kinds: ["rust"], bless: false }, "mise's names for the same flags");
  assert.deepEqual(select({ usage_bless: "true" }), { mode: "both", kinds: ["node", "rust"], bless: true });
  assert.throws(() => select({ COHOST_CONFORMANCE_ONLY: "node" }), /the only value is "rust"/);
  assert.throws(() => select({ COHOST_CONFORMANCE_ONLY: "rust", COHOST_BLESS_CONFORMANCE: "1" }), /cannot run with/);
});

const conformance = join(dirname(fileURLToPath(import.meta.url)), "conformance");
const recorded = join(conformance, "recorded");

/** Every string of a recorded value, and each of those that is `base64:` text decoded again (a body that is not text is recorded as base64). */
function* texts(v: unknown): Generator<string> {
  if (typeof v === "string") {
    yield v;
    if (v.startsWith("base64:")) yield Buffer.from(v.slice(7), "base64").toString("latin1");
  } else if (Array.isArray(v)) for (const x of v) yield* texts(x);
  else if (typeof v === "object" && v !== null) for (const x of Object.values(v)) yield* texts(x);
}

// @spec DSRV-PAR-010, DSRV-PAR-015
test("every recorded file is in the file format, belongs to a test file of the suite, and holds no port, path, token, nonce, process id or time of a run", () => {
  const files = readdirSync(recorded).filter((f) => f.endsWith(".json"));
  assert.ok(files.length >= 10, `${files.length} recorded files`);
  const forbidden: [string, RegExp][] = [
    ["a temporary or home path", /\/tmp\/|\/home\/|\/var\/folders\/|[A-Z]:\\Users/],
    ["a server's temporary directory", /conformance-(node|rust)-/],
    ["a loopback address with a port", /(?:127\.0\.0\.1|localhost|\[::1\]):\d{2,5}\b/],
    ["the suite's control token", /conformance-control-token/],
    ["a bearer credential", /bearer [A-Za-z0-9._~+/-]{8,}/i],
    ["a session cookie's value", /cohost_session=[^;\s]{1,}/],
    ["an unlock nonce", /unlock\?n=[A-Za-z0-9_-]{16,}/],
    ["a long hexadecimal identifier (not one character repeated)", /\b(?!([0-9a-f])\1{31})[0-9a-f]{32,}\b/],
    ["a time", /\b20\d\d-\d\d-\d\dT\d\d:\d\d/],
  ];
  for (const f of files) {
    assert.ok(existsSync(join(conformance, f.replace(/\.json$/, ".test.ts"))), `${f} has no test file beside the suite`);
    const text = readFileSync(join(recorded, f), "utf8");
    const entries = parseRecord(text, f);
    assert.equal(text, render(entries), `${f} is not in the file format (keys sorted, one to a line, compact values)`);
    for (const [key, value] of entries) for (const t of [key, ...texts(value)]) for (const [what, re] of forbidden) assert.ok(!re.test(t), `${f}: ${key}: holds ${what}: ${t.slice(0, 80)}`);
  }
});

// @spec DSRV-PAR-021
test("no recorded file holds a build's hash or the bytes of a source", () => {
  const sources = knownSources({ "the suite's name": `Coco & <b>"Mika"</b>`, "the default": "cohost" });
  const longest = Math.max(...sources.map((s) => s.text().length));
  assert.ok(longest > 100_000, "the generated schema is among the sources");
  for (const f of readdirSync(recorded).filter((x) => x.endsWith(".json"))) {
    const text = readFileSync(join(recorded, f), "utf8");
    assert.doesNotMatch(text, /index-[A-Za-z0-9_-]{8}\.(js|css)|avatar-[A-Za-z0-9_-]{8}\.(js|css)/, `${f} holds a build's hashed asset name`);
    for (const [key, value] of parseRecord(text, f)) assert.deepEqual(refer(value, sources), value, `${f}: ${key} holds the bytes of a source, not its token`);
  }
});

// @spec DSRV-PAR-017
test("the cases that need a Redis neither read nor write the recorded files", () => {
  const text = readFileSync(join(conformance, "feed-redis.test.ts"), "utf8");
  assert.doesNotMatch(text, /\bsameAsNode\b|\bnodeGave\b|\bnodeRecorded\b|\brecord\(|recorded\//);
  assert.ok(!existsSync(join(recorded, "feed-redis.json")));
  // Each case that compares the servers' entries live also states them as fixed values, held on each server (the binary alone included).
  for (const name of ["text injections", "event injections", "not running", "the query's entries", "personality save", "personality projection failure"]) {
    assert.ok(text.includes(`fixed(kind, ${JSON.stringify(name)},`), `${name} is held to fixed expectations on each server`);
  }
  for (const name of ["text injections", "event injections", "not running", "personality save", "personality projection failure"]) {
    assert.ok(text.includes(`agree(kind, ${JSON.stringify(name)},`), `${name} is also compared between the servers while both run`);
  }
});
