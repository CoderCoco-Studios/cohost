// Captures the TypeScript logger's output for the golden files the Rust sink is held to (DSRV-PROC-001): `json-cases.json` holds
// each entry's level, fields and message with the JSON line `createLogger` wrote for it, and `pretty-cases.json` each JSON line
// with what `formatPretty` printed for it, in UTC, with and without colour. Run from a checkout with its dependencies installed:
//   TZ=UTC pnpm exec tsx crates/cohost-dashboard/tests/golden/capture.mts
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
process.env.COHOST_TEST_ENV = "1";
const data = mkdtempSync(join(tmpdir(), "golden-"));
process.env.COHOST_DATA_DIR = data;
const { createLogger, formatPretty, resetLoggingForTest, setLoggingSource } = await import("../../../../packages/config/src/index.js");

const TIME = 1764079402517; // 2025-11-25T14:03:22.517Z
const norm = (line: string): string => line.replace(/"time":\d+,"pid":\d+,"hostname":"[^"]*"/, `"time":${TIME},"pid":1,"hostname":"h"`);

type Level = "trace" | "debug" | "info" | "warn" | "error" | "fatal";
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
writeFileSync(join(here, "json-cases.json"), `${JSON.stringify(cases.map((c, i) => ({ ...c, line: lines[i] })), null, 2)}\n`);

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
writeFileSync(join(here, "pretty-cases.json"), `${JSON.stringify(inputs.map((input) => ({
  input: `${input}\n`,
  plain: formatPretty(`${input}\n`, false),
  colour: formatPretty(`${input}\n`, true),
})), null, 2)}\n`);
