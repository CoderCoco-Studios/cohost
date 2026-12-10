import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Recorder, normalize, parseRecord, render, select, type RecordMode } from "./conformance/recorded.js";

const dir = mkdtempSync(join(tmpdir(), "conformance-record-"));
process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
let n = 0;
/** A recorded file holding `entries` (none: no file), and a recorder over it. */
function over(entries: Record<string, unknown> | undefined, mode: RecordMode = "both", bless = false): { file: string; r: Recorder } {
  const file = join(dir, `case-${n++}.json`);
  if (entries !== undefined) writeFileSync(file, render(new Map(Object.entries(entries))));
  return { file, r: new Recorder({ file, mode, bless }) };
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

// @spec DSRV-PAR-014
test("the binary alone is held to the file's value and fails on a key the file lacks", () => {
  const { r } = over({ k: { a: [1, 2] } }, "rust");
  r.same("rust", "k", { a: [1, 2] });
  assert.throws(() => r.same("rust", "k", { a: [1, 3] }), /differs from the Node server on k/);
  assert.throws(() => r.same("rust", "missing", 1), /holds nothing under "missing"/);
  assert.equal(r.has("k"), true);
  assert.equal(r.has("missing"), false);
  assert.deepEqual(r.stale(), [], "a run of the binary alone names no stale key");
  assert.throws(() => over({}, "rust", true), /blessing needs both servers/);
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

/** Every string of a recorded value, and each of those that is base64 text decoded again (a body is recorded as base64). */
function* texts(v: unknown): Generator<string> {
  if (typeof v === "string") {
    yield v;
    if (v.length >= 16 && /^[A-Za-z0-9+/]+={0,2}$/.test(v)) yield Buffer.from(v, "base64").toString("latin1");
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

// @spec DSRV-PAR-017
test("the cases that need a Redis neither read nor write the recorded files", () => {
  const text = readFileSync(join(conformance, "feed-redis.test.ts"), "utf8");
  assert.doesNotMatch(text, /\bsameAsNode\b|\bnodeGave\b|\bnodeRecorded\b|\brecord\(|recorded\//);
  assert.ok(!existsSync(join(recorded, "feed-redis.json")));
});
