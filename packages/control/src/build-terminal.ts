/**
 * The console view of a launch's or rebuild's build: the same build events `BuildProgress` reads, rendered as a byte stream
 * of text and ANSI control sequences for a terminal exactly 120 columns wide, the way a console build shows it. A scroll area
 * that only grows (step output, completion lines, warnings, Compose's events, text lines) and, below it, a live block of the
 * steps running now, redrawn in place frame by frame. Beside the bytes it yields every scroll-area line as plain text.
 */
import type { BuildEvent, SolveStatusEntry, SolveVertex } from "./build-progress.js";

/** The width the renderer draws for; a live-block line is cut to one less, so no line wraps. */
export const TERMINAL_COLUMNS = 120;
/** The visible characters a scroll-area line keeps. */
export const LINE_VISIBLE_MAX = 4096;
const LIVE_COLUMNS = TERMINAL_COLUMNS - 1;
const LIVE_LINES = 12;
const BAR_WIDTH = 20;
/** The longest partial output line a step holds while waiting for its end. */
const HELD_MAX = 1_048_576;

const ESC = "\u001b";
const RESET = `${ESC}[0m`;
/** The renderer's own colours: the basic sixteen, bold and reset only, never dim (CTRL-STACK-031). */
const COLOUR = { red: "31", green: "32", yellow: "33", blue: "34", grey: "90", boldGreen: "1;32", boldRed: "1;31" } as const;

const code = (s: string, i: number): number => s.charCodeAt(i);
const inRange = (c: number, lo: number, hi: number): boolean => c >= lo && c <= hi;
/** A control character other than tab: C0, DEL and C1. */
const isControl = (c: number): boolean => (c < 0x20 && c !== 0x09) || c === 0x7f || inRange(c, 0x80, 0x9f);

/** Where the escape sequence starting at `i` (an ESC) ends, and whether it is an SGR (`ESC [ <digits ; :> m`). */
function escapeAt(s: string, i: number): { end: number; sgr: boolean } {
  const n = s.length;
  if (i + 1 >= n) return { end: n, sgr: false };
  const k = s[i + 1]!;
  if (k === "[") {
    let j = i + 2;
    while (j < n && inRange(code(s, j), 0x30, 0x3f)) j++;
    const params = s.slice(i + 2, j);
    const paramsEnd = j;
    while (j < n && inRange(code(s, j), 0x20, 0x2f)) j++;
    if (j < n && inRange(code(s, j), 0x40, 0x7e)) {
      const sgr = s[j] === "m" && j === paramsEnd && /^[\d;:]*$/.test(params);
      return { end: j + 1, sgr };
    }
    return { end: j, sgr: false };
  }
  if ("]PX^_".includes(k)) {
    // OSC, DCS, SOS, PM, APC: a string ended by BEL or ST (`ESC \`); an unterminated one runs to the end of the line.
    for (let j = i + 2; j < n; j++) {
      if (code(s, j) === 0x07) return { end: j + 1, sgr: false };
      if (code(s, j) === 0x1b && s[j + 1] === "\\") return { end: j + 2, sgr: false };
    }
    return { end: n, sgr: false };
  }
  let j = i + 1;
  while (j < n && inRange(code(s, j), 0x20, 0x2f)) j++;
  if (j < n && inRange(code(s, j), 0x30, 0x7e)) j++;
  return { end: j, sgr: false };
}

/**
 * `s` with every escape sequence but SGR (all of them when `keepSgr` is false) and every control character but tab removed,
 * cut after `max` visible characters: an SGR is never split and none after the cut is kept.
 */
function clean(s: string, keepSgr: boolean, max: number): string {
  let out = "";
  let visible = 0;
  let i = 0;
  while (i < s.length && visible < max) {
    const c = code(s, i);
    if (c === 0x1b) {
      const e = escapeAt(s, i);
      if (keepSgr && e.sgr) out += s.slice(i, e.end);
      i = e.end;
      continue;
    }
    if (isControl(c)) { i++; continue; }
    let j = i;
    while (j < s.length && visible + (j - i) < max && code(s, j) !== 0x1b && !isControl(code(s, j))) j++;
    out += s.slice(i, j);
    visible += j - i;
    i = j;
  }
  return out;
}

/** Code points a terminal draws in no column: combining marks, zero-width spaces and joiners, variation selectors. */
const ZERO_WIDTH: ReadonlyArray<readonly [number, number]> = [
  [0x0300, 0x036f], [0x0483, 0x0489], [0x0591, 0x05bd], [0x0610, 0x061a], [0x064b, 0x065f], [0x1ab0, 0x1aff], [0x1dc0, 0x1dff],
  [0x200b, 0x200f], [0x20d0, 0x20ff], [0xfe00, 0xfe0f], [0xfe20, 0xfe2f], [0xe0100, 0xe01ef],
];
/** Code points a terminal draws in two columns: East Asian Wide and Fullwidth, and emoji. */
const WIDE: ReadonlyArray<readonly [number, number]> = [
  [0x1100, 0x115f], [0x231a, 0x231b], [0x2329, 0x232a], [0x23e9, 0x23ec], [0x23f0, 0x23f0], [0x23f3, 0x23f3], [0x25fd, 0x25fe],
  [0x2614, 0x2615], [0x2648, 0x2653], [0x267f, 0x267f], [0x2693, 0x2693], [0x26a1, 0x26a1], [0x26aa, 0x26ab], [0x26bd, 0x26be],
  [0x26c4, 0x26c5], [0x26ce, 0x26ce], [0x26d4, 0x26d4], [0x26ea, 0x26ea], [0x26f2, 0x26f3], [0x26f5, 0x26f5], [0x26fa, 0x26fa],
  [0x26fd, 0x26fd], [0x2705, 0x2705], [0x270a, 0x270b], [0x2728, 0x2728], [0x274c, 0x274c], [0x274e, 0x274e], [0x2753, 0x2755],
  [0x2757, 0x2757], [0x2795, 0x2797], [0x27b0, 0x27b0], [0x27bf, 0x27bf], [0x2b1b, 0x2b1c], [0x2b50, 0x2b50], [0x2b55, 0x2b55],
  [0x2e80, 0x303e], [0x3041, 0x33ff], [0x3400, 0x4dbf], [0x4e00, 0x9fff], [0xa000, 0xa4cf], [0xa960, 0xa97f], [0xac00, 0xd7a3],
  [0xf900, 0xfaff], [0xfe10, 0xfe19], [0xfe30, 0xfe6f], [0xff00, 0xff60], [0xffe0, 0xffe6], [0x16fe0, 0x18cff], [0x1b000, 0x1b2ff],
  [0x1f004, 0x1f004], [0x1f0cf, 0x1f0cf], [0x1f18e, 0x1f18e], [0x1f191, 0x1f19a], [0x1f200, 0x1f2ff], [0x1f300, 0x1f64f],
  [0x1f680, 0x1f6ff], [0x1f7e0, 0x1f7eb], [0x1f90c, 0x1f9ff], [0x1fa70, 0x1faff], [0x20000, 0x2fffd], [0x30000, 0x3fffd],
];
const inTable = (c: number, table: ReadonlyArray<readonly [number, number]>): boolean => table.some(([lo, hi]) => inRange(c, lo, hi));
/** The columns a terminal draws one code point in: 0, 1 or 2. */
const columnsOf = (c: number): number => (inTable(c, ZERO_WIDTH) ? 0 : inTable(c, WIDE) ? 2 : 1);

/**
 * A live-block line that fits `max` columns: tabs shown as one space, then cut by display width, a wide character two columns
 * and a combining mark none, walking whole code points so a surrogate pair is never split (CTRL-STACK-029).
 */
function fitColumns(line: string, max: number): string {
  let out = "";
  let used = 0;
  for (const ch of line.replaceAll("\t", " ")) {
    const w = columnsOf(ch.codePointAt(0)!);
    if (used + w > max) break;
    used += w;
    out += ch;
  }
  return out;
}

const afterLastCr = (line: string): string => line.slice(line.lastIndexOf("\r") + 1);

/** A scroll-area line's text: the text after its last `\r`, SGR kept, other escapes and controls removed, cut, then reset. */
const scrollText = (line: string): string => clean(afterLastCr(line), true, LINE_VISIBLE_MAX) + RESET;

/** A line of a step's output as plain text, processed as the terminal processes it and every escape sequence removed. */
export const plainOutputLine = (line: string): string => clean(afterLastCr(line), false, LINE_VISIBLE_MAX);

/** Every escape sequence and control character but tab removed. */
export const stripEscapes = (s: string): string => clean(s, false, Number.POSITIVE_INFINITY);

/** `<s>.<d>s` below a minute, `<m>m<ss>s` from a minute up. */
// @spec CTRL-STACK-037
export function formatDuration(ms: number): string {
  const tenths = Math.round(Math.max(0, ms) / 100);
  if (tenths < 600) return `${Math.floor(tenths / 10)}.${tenths % 10}s`;
  const secs = Math.floor(tenths / 10);
  return `${Math.floor(secs / 60)}m${String(secs % 60).padStart(2, "0")}s`;
}

/** A byte count in kB, MB or GB. */
function size(bytes: number): string {
  if (bytes < 1e6) return `${(bytes / 1e3).toFixed(1)}kB`;
  if (bytes < 1e9) return `${(bytes / 1e6).toFixed(1)}MB`;
  return `${(bytes / 1e9).toFixed(1)}GB`;
}

function bar(current: number, total: number): string {
  const filled = total > 0 ? Math.round(Math.min(1, Math.max(0, current / total)) * BAR_WIDTH) : 0;
  if (filled >= BAR_WIDTH) return "=".repeat(BAR_WIDTH);
  if (filled === 0) return " ".repeat(BAR_WIDTH);
  return `${"=".repeat(filled - 1)}>${" ".repeat(BAR_WIDTH - filled)}`;
}

const time = (t: string | undefined): number | undefined => {
  const ms = t === undefined ? Number.NaN : Date.parse(t);
  return Number.isNaN(ms) ? undefined : ms;
};

/** One step (a digest and a name) as the terminal knows it. */
interface Step {
  n: number;
  digest: string;
  name: string;
  startedAt?: number;
  completed: boolean;
  cached: boolean;
  /** The partial output line waiting for its end. */
  rest: string;
}

export interface BuildTerminalOptions {
  /** When the stream started (epoch ms): the `FINISHED`/`FAILED` duration counts from it. */
  start: number;
  /** Takes each scroll-area line as plain text, in the order appended (CTRL-STACK-039). */
  onPlain?: (line: string) => void;
}

/**
 * Renders build events as a console build: `push` takes each event, `line` adds a line of the caller's, `frame(now)` returns
 * the bytes to write since the previous frame, and `finish(ok, now)` ends the stream. Pure: no clock and no I/O of its own.
 */
// @spec CTRL-STACK-028, CTRL-STACK-029, CTRL-STACK-030, CTRL-STACK-031, CTRL-STACK-036, CTRL-STACK-038, CTRL-STACK-039
export class BuildTerminal {
  private steps = new Map<string, Step>();
  /** For each digest, the step whose record with that digest arrived most recently: the one its output is shown under. */
  private byDigest = new Map<string, Step>();
  /** Each digest's statuses, the latest record per id. */
  private statuses = new Map<string, Map<string, SolveStatusEntry>>();
  private composeText = new Map<string, string>();
  private pending: string[] = [];
  /** The step of the previous scroll-area line when that line was step output. */
  private outputOf?: Step;
  private blockLines = 0;
  private blockText = "";
  private finished = false;

  constructor(private readonly o: BuildTerminalOptions) {}

  push(event: BuildEvent): void {
    if (this.finished) return;
    switch (event.type) {
      case "solve": {
        const completions: Array<[Step, SolveVertex]> = [];
        for (const v of event.vertexes) {
          const step = this.step(v.digest, v.name);
          if (step.startedAt === undefined && v.started !== undefined) step.startedAt = time(v.started);
          if (v.cached) step.cached = true;
          if (v.completed !== undefined && !step.completed) {
            step.completed = true;
            completions.push([step, v]);
          }
        }
        for (const s of event.statuses) {
          const byId = this.statuses.get(s.vertex) ?? new Map<string, SolveStatusEntry>();
          byId.set(s.id, s);
          this.statuses.set(s.vertex, byId);
        }
        for (const l of event.logs) this.output(this.byDigest.get(l.vertex) ?? this.step(l.vertex, ""), l.text);
        for (const [step, v] of completions) this.complete(step, v);
        for (const w of event.warnings) this.append(this.coloured(COLOUR.yellow, `WARNING: ${w.text}`));
        return;
      }
      case "compose": {
        if (this.composeText.get(event.id) === event.text) return;
        this.composeText.set(event.id, event.text);
        const text = `${event.id} ${event.text}`;
        this.append(event.status === "Done" ? this.coloured(COLOUR.green, text) : scrollText(text));
        return;
      }
      case "compose-error": {
        const lines = event.message.split("\n");
        if (lines.length > 1 && lines.at(-1) === "") lines.pop();
        for (const l of lines) this.append(this.coloured(COLOUR.red, l));
        return;
      }
      case "text":
        this.append(scrollText(event.line));
    }
  }

  /** Appends a line of the caller's (restart-all's lines, the dashboard's own) as a text event's line is. */
  line(text: string): void {
    if (!this.finished) this.append(scrollText(text));
  }

  /**
   * The bytes since the previous frame: up over the previous live block to column 1, erase down, the new scroll-area lines,
   * then the current live block; empty when no line was appended and the block reads the same.
   */
  frame(now: number): string {
    const block = this.block(now);
    const text = block.join("\n");
    if (this.pending.length === 0 && text === this.blockText) return "";
    let out = this.blockLines > 0 ? `${ESC}[${this.blockLines}A\r` : "";
    out += `${ESC}[J`;
    for (const l of this.pending) out += `${l}\r\n`;
    for (const l of block) out += `${l}\r\n`;
    this.pending = [];
    this.blockLines = block.length;
    this.blockText = text;
    return out;
  }

  /** Ends the stream: held output written, the live block erased and `FINISHED` or `FAILED` appended. */
  finish(ok: boolean, now: number): void {
    if (this.finished) return;
    for (const step of this.steps.values()) this.flush(step);
    const text = `${ok ? "FINISHED" : "FAILED"} ${formatDuration(now - this.o.start)}`;
    this.append(this.coloured(ok ? COLOUR.boldGreen : COLOUR.boldRed, text));
    this.finished = true;
  }

  private step(digest: string, name: string): Step {
    const key = `${digest}\n${name}`;
    let step = this.steps.get(key);
    if (!step) {
      step = { n: this.steps.size + 1, digest, name, completed: false, cached: false, rest: "" };
      this.steps.set(key, step);
    }
    this.byDigest.set(digest, step);
    return step;
  }

  private coloured(colour: string, text: string): string {
    return `${ESC}[${colour}m${scrollText(text)}`;
  }

  private append(rendered: string): void {
    this.pending.push(rendered);
    this.outputOf = undefined;
    try { this.o.onPlain?.(stripEscapes(rendered)); } catch { /* a consumer's failure must not stop the rendering */ }
  }

  private output(step: Step, text: string): void {
    const parts = (step.rest + text).split("\n");
    let rest = parts.pop() ?? "";
    rest = afterLastCr(rest); // only the text after the last \r is ever shown
    step.rest = rest.length > HELD_MAX ? rest.slice(0, HELD_MAX) : rest;
    for (const p of parts) this.outputLine(step, p);
  }

  private flush(step: Step): void {
    if (step.rest === "") return;
    const rest = step.rest;
    step.rest = "";
    this.outputLine(step, rest);
  }

  private outputLine(step: Step, raw: string): void {
    if (this.outputOf !== step) this.append(this.coloured(COLOUR.grey, `#${step.n} ${step.name}`));
    this.append(`${ESC}[${COLOUR.grey}m#${step.n} ${RESET}${scrollText(raw)}`);
    this.outputOf = step;
  }

  private complete(step: Step, v: SolveVertex): void {
    this.flush(step);
    const started = time(v.started) ?? step.startedAt;
    const completed = time(v.completed);
    const duration = formatDuration(started !== undefined && completed !== undefined ? completed - started : 0);
    if (v.error !== undefined) {
      this.append(this.coloured(COLOUR.red, `=> ERROR ${step.name} ${duration}`));
      for (const l of v.error.split("\n")) this.append(this.coloured(COLOUR.red, l));
    } else if (step.cached) {
      this.append(this.coloured(COLOUR.blue, `=> CACHED ${step.name}`));
    } else {
      this.append(this.coloured(COLOUR.blue, `=> ${step.name} ${duration}`));
    }
  }

  /** The live block: running steps oldest first, each with its bars, at most 12 lines, each cut to 119 display columns. */
  private block(now: number): string[] {
    if (this.finished) return [];
    const running = [...this.steps.values()].filter((s) => s.startedAt !== undefined && !s.completed)
      .toSorted((a, b) => a.startedAt! - b.startedAt! || a.n - b.n);
    const cut = (l: string): string => fitColumns(l, LIVE_COLUMNS);
    const groups = running.map((s) => [
      cut(`=> ${stripEscapes(s.name)} ${formatDuration(now - s.startedAt!)}`),
      ...[...(this.statuses.get(s.digest)?.values() ?? [])]
        .filter((st) => st.completed === undefined && st.total !== undefined)
        .map((st) => cut(`   ${stripEscapes(st.id)} [${bar(st.current, st.total!)}] ${size(st.current)}/${size(st.total!)}`)),
    ]);
    const all = groups.flat();
    if (all.length <= LIVE_LINES) return all;
    const out: string[] = [];
    let shown = 0;
    for (const g of groups) {
      if (out.length >= LIVE_LINES - 1) break;
      shown++;
      for (const l of g) {
        if (out.length >= LIVE_LINES - 1) break;
        out.push(l);
      }
    }
    out.push(cut(`... ${running.length - shown} more running`));
    return out;
  }
}
