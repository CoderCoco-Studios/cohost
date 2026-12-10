// Captures the TypeScript logger's output for the golden files the Rust sink is held to (DSRV-PROC-001): `json-cases.json` holds
// each entry's level, fields and message with the JSON line `createLogger` wrote for it, `pretty-cases.json` each JSON line
// with what `formatPretty` printed for it, in UTC, with and without colour, and `file-cases.json` scenarios of the log file (its
// rotation, the numbered files kept, a level, a log directory that cannot be made, a rotation that cannot rename) as steps with
// what the real logger left in the directory and said on standard output at each snapshot step. Run from a checkout with its
// dependencies installed:
//   TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx crates/cohost-dashboard/tests/golden/capture.mts
// `services/dashboard/test/logging-golden.test.ts` calls `generate()` and fails when the files differ from its output.
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
process.env.COHOST_TEST_ENV = "1";
process.env.COHOST_DATA_DIR = mkdtempSync(join(tmpdir(), "golden-"));
const { createLogger, formatPretty, resetLoggingForTest, setLoggingSource } = await import("../../../../packages/config/src/index.js");

const TIME = 1764079402517; // 2025-11-25T14:03:22.517Z
const norm = (line: string): string => line.replace(/"time":\d+,"pid":\d+,"hostname":"[^"]*"/, `"time":${TIME},"pid":1,"hostname":"h"`);

type Level = "trace" | "debug" | "info" | "warn" | "error" | "fatal";

// ------------------------------------------------------------------------------------------------------------ the log file

type Step =
  | { op: "emit"; msg: string; level?: Level; kb?: number }
  | { op: "write"; path: string; text: string }
  | { op: "mkdir"; path: string }
  | { op: "rmrf"; path: string }
  | { op: "chmod"; path: string; mode: string }
  | { op: "snapshot" };
interface Scenario { name: string; settings: Record<string, unknown>; file?: boolean; steps: Step[] }
const emit = (msg: string, kb?: number, level?: Level): Step => ({ op: "emit", msg, ...(kb === undefined ? {} : { kb }), ...(level === undefined ? {} : { level }) });

const SCENARIOS: Scenario[] = [
  { name: "rotation through numbered files, those past max_files deleted", settings: { terminal: "json", file: { max_size_mb: 1, max_files: 2 } }, steps: [
    ...[1, 2, 3, 4, 5].map((i) => emit(`entry ${i}`, 600)), { op: "snapshot" },
    { op: "write", path: "logs/dashboard.7.log", text: "old\n" }, emit("six", 600), { op: "snapshot" },
  ] },
  { name: "a retried rotation does not shift the older files twice", settings: { terminal: "json", file: { max_size_mb: 1, max_files: 3 } }, steps: [
    emit("current", 700), { op: "write", path: "logs/dashboard.2.log", text: "older\n" }, emit("next", 700), { op: "snapshot" },
  ] },
  { name: "an empty file is never rotated", settings: { terminal: "json", file: { max_size_mb: 1, max_files: 3 } }, steps: [emit("huge", 2048), { op: "snapshot" }, emit("after", 1), { op: "snapshot" }] },
  { name: "the level is the threshold of both outputs", settings: { level: "warn", terminal: "json" }, steps: [emit("quiet", undefined, "info"), emit("loud", undefined, "warn"), emit("louder", undefined, "error"), emit("debugging", undefined, "debug"), { op: "snapshot" }] },
  { name: "a log directory that cannot be made warns once per episode", settings: { terminal: "json" }, steps: [
    { op: "write", path: "logs", text: "a file where the directory belongs" }, emit("one"), emit("two"), { op: "snapshot" },
    { op: "rmrf", path: "logs" }, emit("three"), { op: "snapshot" },
    { op: "rmrf", path: "logs" }, { op: "write", path: "logs", text: "broken again" }, emit("four"), emit("five"), { op: "snapshot" },
  ] },
  { name: "a log file that cannot be opened warns once per episode", settings: { terminal: "json" }, steps: [
    { op: "mkdir", path: "logs/dashboard.log" }, emit("one"), emit("two"), { op: "snapshot" },
    { op: "rmrf", path: "logs/dashboard.log" }, emit("three"), { op: "snapshot" },
    { op: "rmrf", path: "logs/dashboard.log" }, { op: "mkdir", path: "logs/dashboard.log" }, emit("four"), emit("five"), { op: "snapshot" },
  ] },
  { name: "a rotation that cannot rename warns once, keeps appending and retries", settings: { terminal: "json", file: { max_size_mb: 1, max_files: 3 } }, steps: [
    emit("first", 700), { op: "chmod", path: "logs", mode: "555" }, emit("second", 700), emit("third", 700), { op: "chmod", path: "logs", mode: "755" }, { op: "snapshot" },
    emit("fourth", 700), { op: "snapshot" },
  ] },
  { name: "a sink made without the file writes none", settings: { terminal: "json", file: { enabled: true } }, file: false, steps: [emit("x"), { op: "snapshot" }] },
  { name: "a disabled file writes none", settings: { terminal: "json", file: { enabled: false } }, steps: [emit("x"), { op: "snapshot" }] },
];

/** What the directory and the terminal hold: the log directory's names, each log file's lines (the message and the length of a `big` field),
 * and the warnings the sink wrote to the terminal, without their time, pid and host, and with the data directory named `<data>`. */
function snapshot(data: string, stdout: string[]): unknown {
  const logs = join(data, "logs");
  const isDir = existsSync(logs) && statSync(logs).isDirectory();
  const names = isDir ? readdirSync(logs).toSorted() : null;
  const files: Record<string, unknown[]> = {};
  for (const n of names ?? []) {
    if (statSync(join(logs, n)).isDirectory()) { files[n] = ["<directory>"]; continue; }
    files[n] = readFileSync(join(logs, n), "utf8").split("\n").filter(Boolean).map((l) => {
      try {
        const e = JSON.parse(l) as Record<string, unknown>;
        return typeof e.big === "string" ? { msg: e.msg, big: e.big.length } : typeof e.huge === "string" ? { msg: e.msg, big: e.huge.length } : { msg: e.msg };
      } catch { return l; }
    });
  }
  const warnings = stdout.join("").split("\n").filter((l) => l.includes('"msg":"cannot ')).map((l) => {
    const e = JSON.parse(l) as Record<string, unknown>;
    return { level: e.level, name: e.name, msg: String(e.msg).replaceAll(data, "<data>") };
  });
  return { names, files, warnings };
}

function runScenario(sc: Scenario): unknown[] {
  const data = mkdtempSync(join(tmpdir(), "golden-file-"));
  process.env.COHOST_DATA_DIR = data;
  const stdout: string[] = [];
  resetLoggingForTest({ write: (t: string) => { stdout.push(t); }, isTTY: false });
  setLoggingSource(() => sc.settings);
  const log = createLogger("dashboard", sc.file === false ? { file: false } : {});
  const out: unknown[] = [];
  try {
    for (const step of sc.steps) {
      if (step.op === "emit") {
        const fields = step.kb === undefined ? {} : { big: "x".repeat(step.kb * 1024) };
        (log[step.level ?? "info"] as (o: object, m: string) => void)(fields, step.msg);
      } else if (step.op === "write") {
        mkdirSync(dirname(join(data, step.path)), { recursive: true });
        writeFileSync(join(data, step.path), step.text);
      } else if (step.op === "mkdir") mkdirSync(join(data, step.path), { recursive: true });
      else if (step.op === "rmrf") rmSync(join(data, step.path), { recursive: true, force: true });
      else if (step.op === "chmod") chmodSync(join(data, step.path), Number.parseInt(step.mode, 8));
      else out.push(snapshot(data, stdout));
    }
  } finally {
    try { chmodSync(join(data, "logs"), 0o755); } catch { /* absent */ }
    rmSync(data, { recursive: true, force: true });
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------- output

/** The golden files' text, from the real logger as it is now. */
export async function generate(): Promise<Record<"json-cases.json" | "pretty-cases.json" | "file-cases.json", string>> {
  process.env.TZ = "UTC"; // the pretty form prints the process's local time
  const data = mkdtempSync(join(tmpdir(), "golden-"));
  process.env.COHOST_DATA_DIR = data;
  const cases: { level: Level; fields: Record<string, unknown>; msg: string }[] = [
    { level: "info", fields: { url: "http://127.0.0.1:3000", lanPort: 3001 }, msg: "dashboard online" },
    { level: "warn", fields: {}, msg: "plain warn" },
    { level: "error", fields: { path: "(unparsable)", err: "TypeError: Invalid URL" }, msg: "request failed" },
    { level: "info", fields: { token: "abc", n: 1, nested: { Authorization: "Bearer x", ok: true, api_key: "k", list: [{ cookie: "c", a: 1 }] } }, msg: "redaction" },
    { level: "info", fields: { Password: "p", apikey: "k", Secret: { deep: 1 }, other: "kept" }, msg: "case-insensitive keys" },
    { level: "debug", fields: { a: 1.5, b: null, c: false, s: "line\nbreak \"q\" \t tab \u0001 \u007f é 日本" }, msg: "multi\nline" },
    { level: "fatal", fields: { err: { type: "Error", message: "boom", stack: "Error: boom\n    at x (f.js:1:1)", code: "E1" } }, msg: "uncaught exception" },
    { level: "trace", fields: { "a b": 1 }, msg: "key with space" },
    { level: "info", fields: { big: 12345678901234, neg: -3, zero: 0, tiny: 0.000001, exp: 1e21 }, msg: "numbers" },
    { level: "info", fields: { arr: [1, "two", null, { three: 3 }], empty: {}, none: [] }, msg: "containers" },
  ];

  resetLoggingForTest({ write: () => {}, isTTY: false });
  setLoggingSource(() => ({ level: "trace", terminal: "json", file: { enabled: true } }));
  const log = createLogger("dashboard");
  // An `err` field that names type `Error` is logged as an Error instance, which is what pino's serializer writes that shape for.
  const asLogged = (fields: Record<string, unknown>): Record<string, unknown> => {
    const err = fields.err as { type?: string; message: string; stack: string } | undefined;
    if (typeof err !== "object" || err.type !== "Error") return fields;
    const { type: _type, message, stack, ...rest } = err;
    return { ...fields, err: Object.assign(new Error(message), rest, { stack }) };
  };
  for (const c of cases) (log[c.level] as (o: object, m: string) => void)(asLogged(c.fields), c.msg);
  const lines = readFileSync(join(data, "logs", "dashboard.log"), "utf8").split("\n").filter(Boolean).map(norm);
  rmSync(data, { recursive: true, force: true });
  const jsonCases = `${JSON.stringify(cases.map((c, i) => ({ ...c, line: lines[i] })), null, 2)}\n`;

  const inputs = [
    ...lines,
    JSON.stringify({ level: 30, time: TIME, pid: 1, hostname: "h", name: "dashboard", msg: "a=b \"q\" é", empty: "", spaced: "x y", eq: "k=v", ctl: "bell\u0007 esc\u001b[2J c1\u0085 rlo‮ iso⁦ tab\there" }),
    JSON.stringify({ level: 30, time: TIME, pid: 1, hostname: "h", name: "dash\u001bboard‮", msg: "first\nsecond\n\n  indented\nlast", "k\u001b": "v", n: null, t: true }),
    JSON.stringify({ level: 25, time: TIME, pid: 1, hostname: "h", name: "dashboard", msg: "odd level" }),
    JSON.stringify({ level: 30, time: TIME, pid: 1, hostname: "h", name: "dashboard" }),
    JSON.stringify({ level: 30, time: TIME, pid: 1, hostname: "h", name: "dashboard", msg: { not: "a string" } }),
    JSON.stringify({ level: 50, time: TIME, pid: 1, hostname: "h", name: "dashboard", msg: "e", err: { type: "Error", message: "m", stack: "Error: m\n    at a\n    at b" }, list: [1, 2] }),
    "not json at all \u001b[31m",
    "[1,2,3]",
    "null",
  ];
  const prettyCases = `${JSON.stringify(inputs.map((input) => ({
    input: `${input}\n`,
    plain: formatPretty(`${input}\n`, false),
    colour: formatPretty(`${input}\n`, true),
  })), null, 2)}\n`;
  const fileCases = `${JSON.stringify(SCENARIOS.map((sc) => ({ ...sc, outcomes: runScenario(sc) })), null, 2)}\n`;
  return { "json-cases.json": jsonCases, "pretty-cases.json": prettyCases, "file-cases.json": fileCases };
}

if (process.argv[1] !== undefined && fileURLToPath(import.meta.url) === process.argv[1]) {
  const files = await generate();
  for (const [name, text] of Object.entries(files)) writeFileSync(join(here, name), text);
  console.log(Object.entries(files).map(([n, t]) => `${n}: ${t.length} bytes`).join("\n"));
  process.exit(0);
}
