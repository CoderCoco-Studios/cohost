// The cases of the differential test of the build log's terminal (dashboard-server DSRV-TERM-001, DSRV-TERM-006, DSRV-TERM-007): the byte
// stream the TypeScript `BuildTerminal` renders from the control crate's captured Compose output (`packages/control/test/fixtures/
// compose-json/`) and from synthetic lines, cut into the frames the dashboard writes to its terminal, and the frame counts at which each
// terminal is serialised.
//   terminal-cases.json  `name`, `scrollback` (the rows the terminals keep), `feed` (what the Rust build terminal needs to render the same frames: see `Feed`), `chunks` (the frames, in order), `cuts` (the numbers of frames written when a serialisation is taken)
//                        and `rust`: the Rust terminal's serialisation at each cut, which `crates/cohost-dashboard/tests/terminal_golden.rs`
//                        rewrites (COHOST_BLESS_TERMINAL=1) and otherwise holds the crate to.
// `services/dashboard/test/build-terminal-golden.test.ts` compares `cases()` with the file's other members, replays xterm.js's own serialisation
// and the recorded Rust one into fresh xterm.js terminals, writes the remaining frames to both and compares the buffers. Run from a checkout with
// its dependencies built, to write the cases (keeping the recorded `rust` of a case that has not changed):
//   TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx crates/cohost-dashboard/tests/golden/terminal.mts
// then `COHOST_BLESS_TERMINAL=1 cargo test -p cohost-dashboard --test terminal_golden` to record the Rust halves.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { BuildTerminal, decodeBuildLine, type BuildEvent } from "../../../../packages/control/src/index.js";

const here = dirname(fileURLToPath(import.meta.url));
const FIXTURES = join(here, "../../../../packages/control/test/fixtures/compose-json");
const START = Date.parse("2026-11-28T16:49:28.000Z");
const ESC = "\x1b";

/** Where a case's events come from: a captured fixture's stream, or lines of the Compose output written out (`[stream, line]`). */
export type Part = { fixture: string; stream: "stdout" | "stderr" } | { lines: [string, string][] };
/** What the Rust build terminal needs to reproduce a case's frames: the parts' events (taken `n` at a time, alternately, when there are two),
 *  the number of events pushed between frames, the start time and whether the build succeeded. */
export interface Feed { start: number; per: number; ok: boolean; n?: number; parts: Part[] }
/** `scrollback` is the rows the terminals under test keep (5,000 unless a case exercises eviction with fewer, on both sides). */
export interface Case { name: string; scrollback: number; feed: Feed; chunks: string[]; cuts: number[] }

const fixture = (name: string, stream: "stdout" | "stderr"): BuildEvent[] =>
  readFileSync(join(FIXTURES, `${name}.${stream}.ndjson`), "utf8").split("\n").flatMap((l) => {
    const e = decodeBuildLine(l, stream);
    return e ? [e] : [];
  });

/** `a` and `b` taken `n` at a time, alternately. */
function interleave<T>(a: T[], b: T[], n: number): T[] {
  const out: T[] = [];
  for (let i = 0; i < Math.max(a.length, b.length); i += n) out.push(...a.slice(i, i + n), ...b.slice(i, i + n));
  return out;
}

/** A synthetic event as the line of Compose output that decodes to it. */
function wire(e: BuildEvent): [string, string] {
  if (e.type === "text") return [e.stream, e.line];
  if (e.type !== "solve") throw new Error("a synthetic case holds text and solve events only");
  const logs = e.logs.map((l) => ({ vertex: l.vertex, stream: l.stream, data: Buffer.from(l.text, "utf8").toString("base64") }));
  return ["stdout", JSON.stringify({ vertexes: e.vertexes, statuses: e.statuses, logs, warnings: [] })];
}

/** The events of a feed's parts. */
function eventsOf(feed: Feed): BuildEvent[] {
  const parts = feed.parts.map((p) =>
    "fixture" in p ? fixture(p.fixture, p.stream) : p.lines.flatMap(([stream, line]) => {
      const e = decodeBuildLine(line, stream as "stdout" | "stderr");
      return e ? [e] : [];
    }));
  return parts.length === 2 ? interleave(parts[0]!, parts[1]!, feed.n!) : parts[0]!;
}

/** The case a feed renders to. */
function caseOf(name: string, feed: Feed, scrollback = 5000): Case {
  const chunks = frames(eventsOf(feed), feed.per, feed.ok, feed.start);
  return { name, scrollback, feed, chunks, cuts: cutsOf(chunks.length) };
}

/** The frames of a terminal fed `events` `per` at a time, 100 ms apart, then finished. */
function frames(events: BuildEvent[], per: number, ok = true, start = START): string[] {
  const t = new BuildTerminal({ start });
  const out: string[] = [];
  let now = start;
  for (let i = 0; i < events.length; i += per) {
    for (const e of events.slice(i, i + per)) t.push(e);
    now += 100;
    const f = t.frame(now);
    if (f !== "") out.push(f);
  }
  t.finish(ok, now + 100);
  const last = t.frame(now + 100);
  if (last !== "") out.push(last);
  return out;
}

const cutsOf = (n: number): number[] => [...new Set([Math.ceil(n / 4), Math.ceil(n / 2), Math.max(1, n - 2), n])].toSorted((a, b) => a - b);
const text = (line: string): BuildEvent => ({ type: "text", stream: "stderr", line });
const vertex = (digest: string, name: string, started: number, extra: Record<string, unknown> = {}): BuildEvent => ({
  type: "solve", vertexes: [{ digest, name, started: new Date(started).toISOString(), ...extra }], statuses: [], logs: [], warnings: [],
} as BuildEvent);
const status = (digest: string, id: string, current: number, total: number): BuildEvent => ({
  type: "solve", vertexes: [], statuses: [{ id, vertex: digest, current, total, timestamp: "0001-01-01T00:00:00Z" }], logs: [], warnings: [],
} as unknown as BuildEvent);
const output = (digest: string, data: string): BuildEvent => ({ type: "solve", vertexes: [], statuses: [], logs: [{ vertex: digest, stream: 1, text: data }], warnings: [] });

function synthetic(): Case[] {
  const cases: Case[] = [];
  const add = (name: string, events: BuildEvent[], per: number, ok = true, scrollback = 5000): void => {
    cases.push(caseOf(name, { start: START, per, ok, parts: [{ lines: events.map(wire) }] }, scrollback));
  };
  // Many scroll-area lines: past the 20 rows of the screen and into the scrollback.
  add("scroll", Array.from({ length: 70 }, (_, i) => text(`${ESC}[3${1 + (i % 6)}mline ${i}${ESC}[0m of the scroll`)), 7);
  // Eviction: 300 lines through terminals that keep 50 rows of scrollback (both sides), a live block under them.
  const rotating = Array.from({ length: 300 }, (_, i) => text(`${ESC}[3${1 + (i % 6)}mevict ${i}${ESC}[0m of the eviction case`));
  const live = ["sha256:e0", "sha256:e1", "sha256:e2"];
  add("evict", [
    ...live.map((d, i) => vertex(d, `[${i + 1}/3] RUN evict ${i}`, START + i * 50)),
    ...rotating.slice(0, 150), status(live[0]!, "layer a", 2000, 5000), ...rotating.slice(150), status(live[1]!, "layer b", 4000, 5000),
  ], 5, true, 50);
  // Line lengths at the edge of the 120 columns, wide characters, combining marks, tabs and a line past 4096 characters.
  const long = "x".repeat(300);
  add("wrap", [
    text("a".repeat(118)), text("b".repeat(119)), text("c".repeat(120)), text("d".repeat(121)), text("e".repeat(240)), text(long),
    text("w".repeat(119) + "日本語"), text("日本語".repeat(45)), text("é".repeat(60) + "é".repeat(60)), text("tab\there\tand\tthere"), text("y".repeat(5000)),
    text(`${ESC}[1;31m${"R".repeat(130)}${ESC}[0m tail`), text("end"),
  ], 3);
  // The attributes the terminal holds: bold, dim, italic, underline, inverse and the colour forms, across a wrapped line too.
  add("attributes", [
    text(`${ESC}[1mbold${ESC}[0m ${ESC}[2mdim${ESC}[0m ${ESC}[3mitalic${ESC}[0m ${ESC}[4munderline${ESC}[0m ${ESC}[7minverse${ESC}[0m`),
    text(`${ESC}[31mred${ESC}[92mbright green${ESC}[0m ${ESC}[38;5;208morange${ESC}[0m ${ESC}[38;2;10;200;30mrgb${ESC}[0m`),
    text(`${ESC}[41;37mwhite on red${ESC}[0m ${ESC}[48;5;21mblue bg${ESC}[0m ${ESC}[48;2;200;100;0mrgb bg${ESC}[49m default bg ${ESC}[0m`),
    text(`${ESC}[1;4;33m${"wrapped ".repeat(30)}${ESC}[0m after`),
    text(`${ESC}[1;32mFINE${ESC}[39m bold only${ESC}[22m plain${ESC}[m`),
    text(`${ESC}[34;1mbold blue ${ESC}[0;33myellow`), text("plain"),
  ], 2);
  // A live block taller than the 12 lines it is cut to, redrawn as bars advance and steps end.
  const steps = Array.from({ length: 14 }, (_, i) => `sha256:${String(i).padStart(2, "0")}`);
  const events: BuildEvent[] = [];
  steps.forEach((d, i) => events.push(vertex(d, `[${i + 1}/14] RUN step ${i}`, START + i * 50)));
  for (let r = 1; r <= 4; r++) steps.slice(0, 6).forEach((d, i) => events.push(status(d, `layer ${i}`, r * 1000, 5000)));
  events.push(output(steps[0]!, `${ESC}[32mok${ESC}[0m first\nsecond\n`));
  events.push(vertex(steps[0]!, "[1/14] RUN step 0", START, { completed: new Date(START + 900).toISOString() }));
  for (let r = 5; r <= 6; r++) steps.slice(1, 6).forEach((d, i) => events.push(status(d, `layer ${i + 1}`, r * 800, 5000)));
  steps.slice(1, 9).forEach((d, i) => events.push(vertex(d, `[${i + 2}/14] RUN step ${i + 1}`, START + (i + 1) * 50, { completed: new Date(START + 2000 + i * 100).toISOString() })));
  add("live-block", events, 5);
  add("live-block-failed", events.slice(0, 40), 5, false);
  return cases;
}

/** The cases, without the Rust terminal's serialisations. */
export function cases(): Case[] {
  const out: Case[] = [];
  for (const name of ["single-ok", "single-fail", "two-services"]) {
    out.push(caseOf(`fixture ${name}`, {
      start: START, per: name === "two-services" ? 6 : 4, ok: name !== "single-fail", n: 4,
      parts: [{ fixture: name, stream: "stdout" }, { fixture: name, stream: "stderr" }],
    }));
  }
  out.push(caseOf("fixture pull-two and dry-up", {
    start: START, per: 2, ok: true, n: 2, parts: [{ fixture: "pull-two", stream: "stderr" }, { fixture: "dry-up", stream: "stderr" }],
  }));
  return [...out, ...synthetic()];
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const file = join(here, "terminal-cases.json");
  let kept = new Map<string, string[]>();
  try {
    kept = new Map((JSON.parse(readFileSync(file, "utf8")) as { name: string; chunks: string[]; rust: string[] }[]).map((c) => [c.name + JSON.stringify(c.chunks), c.rust]));
  } catch { /* a first run */ }
  const written = cases().map((c) => ({ ...c, rust: kept.get(c.name + JSON.stringify(c.chunks)) ?? [] }));
  writeFileSync(file, `[\n${written.map((c) => JSON.stringify(c)).join(",\n")}\n]\n`);
  console.log(`wrote ${written.length} cases, ${written.reduce((n, c) => n + c.chunks.length, 0)} frames`);
}
