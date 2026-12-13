import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Recorder, blessWhenPassed, blessingRefused, knownSources, normalize, parseRecord, refer, referenceFor, render, select, type Source } from "./conformance/recorded.js";

const dir = mkdtempSync(join(tmpdir(), "conformance-record-"));
process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
let n = 0;
/** A recorded file holding `entries` (none: no file), and a recorder over it. */
function over(entries: Record<string, unknown> | undefined, bless = false, sources?: readonly Source[]): { file: string; r: Recorder } {
  const file = join(dir, `case-${n++}.json`);
  if (entries !== undefined) writeFileSync(file, render(new Map(Object.entries(entries))));
  return { file, r: new Recorder({ file, bless, ...(sources ? { sources } : {}) }) };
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

// @spec DSRV-PAR-018, DSRV-PAR-019
test("the binary's value is held to the file's, and a key the file lacks fails", () => {
  const { r } = over({ k: { a: [1, 2] } });
  r.same("k", { a: [1, 2] });
  assert.throws(() => r.same("k", { a: [1, 3] }), /the binary's answer for k is not the one in/);
  assert.throws(() => r.same("missing", 1), /holds nothing under "missing"/);
  const { r: nofile } = over(undefined);
  assert.throws(() => nofile.same("k", 1), /holds nothing under "k"/);
  assert.equal(r.recorded("k") !== undefined, true);
  assert.throws(() => r.recorded("missing"), /holds nothing under "missing"/);
});

// @spec DSRV-PAR-020
test("a run fails on a key of the file that no case read, and a file none of whose cases ran names none", () => {
  const { r } = over({ a: 1, b: 2, c: 3 });
  assert.deepEqual(r.stale(), [], "no case has run: the run has failed elsewhere");
  r.same("a", 1);
  assert.equal(r.recorded("c"), 3);
  assert.deepEqual(r.stale(), ["b"]);
  r.same("b", 2);
  assert.deepEqual(r.stale(), []);
});

// @spec DSRV-PAR-013, DSRV-PAR-023
test("blessing rewrites the file from the binary's values, drops the keys no case recorded, and compares nothing", () => {
  const { file, r } = over({ gone: 1, a: "old" }, true);
  r.same("b", { x: [1] });
  r.same("a", "new");
  assert.deepEqual(r.stale(), []);
  assert.equal(r.bless(), true);
  assert.equal(readFileSync(file, "utf8"), '{\n  "a": "new",\n  "b": {"x":[1]}\n}\n');
  assert.equal(over({}, true).r.bless(), false, "a run that recorded nothing writes nothing");
  assert.equal(over({}).r.bless(), false, "no file is written unless blessing");
});

// @spec DSRV-PAR-013
test("a blessing run writes a file only when its test file's process exits with status 0", () => {
  const { file, r } = over({ a: "old" }, true);
  r.same("a", "new");
  assert.equal(blessWhenPassed(r, 1), false);
  assert.equal(readFileSync(file, "utf8"), '{\n  "a": "old"\n}\n', "a failed run leaves the file as it was");
  assert.equal(blessWhenPassed(r, 0), true);
  assert.equal(readFileSync(file, "utf8"), '{\n  "a": "new"\n}\n');
  const { file: kept, r: notBlessing } = over({ a: "old" });
  notBlessing.same("a", "old");
  assert.equal(blessWhenPassed(notBlessing, 0), false, "a run that is not blessing writes nothing");
  assert.equal(readFileSync(kept, "utf8"), '{\n  "a": "old"\n}\n');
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

  // Through a recorder: the binary's answer is held to the token, and a rebuilt page does not move it.
  const { file, r } = over({ k: [200, "<file page>"] }, false, sources);
  r.same("k", [200, page]);
  assert.throws(() => r.same("k", [200, `${page} `]), /the binary's answer for k is not the one in/);
  const rebuiltSources: Source[] = [{ token: "<file page>", text: () => "<html>page two, other hashes</html>\n" }];
  const { r: rebuilt } = over({ k: [200, "<file page>"] }, false, rebuiltSources);
  rebuilt.same("k", [200, "<html>page two, other hashes</html>\n"]);
  assert.throws(() => over({ k: [200, "<file page>"] }, false, rebuiltSources).r.same("k", [200, "<html>page two, other hashes</html>!\n"]), /is not the one in/);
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
  // The manifest source is the descriptors of the control crate's generated file, as `GET /services/manifest` wraps them.
  const generated = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "../../../build/native/control.manifest.json"), "utf8")) as { descriptors: { id: string }[] };
  assert.ok(generated.descriptors.length > 0 && generated.descriptors.every((d) => typeof d.id === "string"));
  assert.equal(knownSources({}).find((s) => s.token === "<generated services manifest>")!.text(), JSON.stringify({ units: generated.descriptors }));
  assert.doesNotMatch(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "conformance/recorded.ts"), "utf8"), /from "@cohost\/control"/, "the manifest is read from the generated file, not imported");
});

// @spec DSRV-PAR-022
test("blessing is refused when CI is set", () => {
  assert.equal(blessingRefused({}), false);
  for (const v of ["", "0", "false"]) assert.equal(blessingRefused({ CI: v }), false, `CI=${v}`);
  for (const v of ["true", "1", "yes"]) assert.equal(blessingRefused({ CI: v }), true, `CI=${v}`);
  assert.throws(() => select({ COHOST_BLESS_CONFORMANCE: "1", CI: "true" }), /not rewritten when CI is set/);
  assert.throws(() => select({ usage_bless: "true", CI: "1" }), /not rewritten when CI is set/);
  assert.deepEqual(select({ CI: "true" }), { bless: false }, "CI without blessing compares as before");
});

// @spec DSRV-PAR-016, DSRV-PAR-023
test("the environment selects a comparison or a blessing from the binary's answers, under the names of the task's flag", () => {
  assert.deepEqual(select({}), { bless: false });
  assert.deepEqual(select({ COHOST_BLESS_CONFORMANCE: "1" }), { bless: true });
  assert.deepEqual(select({ usage_bless: "true" }), { bless: true }, "mise's name for the flag");
  assert.deepEqual(select({ COHOST_CONFORMANCE_ONLY: "rust" }), { bless: false }, "no variable selects a server: the binary is the only one");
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
    ["a server's temporary directory", /conformance-[A-Za-z0-9]{6}(?![A-Za-z0-9-])/],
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
  assert.doesNotMatch(text, /\bsameAsRecorded\b|\brecordedAnswer\b|\brecord\(|recorded\//);
  assert.ok(!existsSync(join(recorded, "feed-redis.json")));
  // Each case states its entries as fixed values, held to the binary.
  for (const name of ["text injections", "event injections", "not running", "the query's entries", "personality save", "personality projection failure"]) {
    assert.ok(text.includes(`fixed(${JSON.stringify(name)},`), `${name} is held to fixed expectations`);
  }
});
