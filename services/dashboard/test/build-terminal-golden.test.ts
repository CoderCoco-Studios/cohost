// The half of the differential test of the build log's terminal (DSRV-TERM-001, DSRV-TERM-006, DSRV-TERM-007) that needs no server: the page's
// terminal is xterm.js, so the recorded serialisations are held to what xterm.js itself shows. `crates/cohost-dashboard/tests/terminal_golden.rs`
// holds the Rust terminal's serialisation of each case to the one recorded in `terminal-cases.json`; this test replays the recorded frames into
// the headless xterm.js terminal and its serialisation addon, replays that serialisation and the recorded Rust one into two fresh terminals, and
// compares the screens cell by cell, again after the frames that followed the cut are written to both, and against the terminal that saw
// every frame and was never serialised. Together the two tests hold the Rust serialisation to xterm.js.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
// @xterm/headless ships CommonJS only: its classes are reached through the module object, which Node gives as the default.
import xterm from "@xterm/headless";
import serialize from "@xterm/addon-serialize";

const golden = join(dirname(fileURLToPath(import.meta.url)), "../../../crates/cohost-dashboard/tests/golden");
interface Recorded { name: string; scrollback: number; feed: unknown; chunks: string[]; cuts: number[]; rust: string[] }
const recorded = (): Recorded[] => JSON.parse(readFileSync(join(golden, "terminal-cases.json"), "utf8")) as Recorded[];

/** The build log's terminal: 120 columns by 20 rows (DSRV-TERM-001); a case that exercises eviction keeps fewer rows of scrollback, on both sides. */
interface Screen { terminal: InstanceType<typeof xterm.Terminal>; serialize(): string; dispose(): void }
function createScreen(scrollback: number): Screen {
  const terminal = new xterm.Terminal({ cols: 120, rows: 20, scrollback, allowProposedApi: true });
  const addon = new serialize.SerializeAddon();
  terminal.loadAddon(addon);
  return { terminal, serialize: () => addon.serialize(), dispose: () => terminal.dispose() };
}

const write = (s: Screen, data: string): Promise<void> => new Promise<void>((r) => s.terminal.write(data, r));

/** What DSRV-TERM-007 compares: the cursor, and for every row of the buffer its wrapped mark and each cell's text, width, colours and flags. */
function view(s: Screen): { cursor: [number, number, number]; rows: string[] } {
  const buf = s.terminal.buffer.active;
  const colour = (c: { isFgDefault(): boolean; isFgRGB(): boolean; getFgColor(): number }): string => (c.isFgDefault() ? "d" : c.isFgRGB() ? `rgb${c.getFgColor()}` : `i${c.getFgColor()}`);
  const bgColour = (c: { isBgDefault(): boolean; isBgRGB(): boolean; getBgColor(): number }): string => (c.isBgDefault() ? "d" : c.isBgRGB() ? `rgb${c.getBgColor()}` : `i${c.getBgColor()}`);
  const rows: string[] = [];
  for (let y = 0; y < buf.length; y++) {
    const line = buf.getLine(y)!;
    // The Rust terminal does not mark a row wrapped that a wide character wrapped from the last column (it leaves that cell blank).
    const widened = y > 0 && buf.getLine(y - 1)!.getCell(s.terminal.cols - 1)!.getChars() === "" && line.getCell(0)!.getWidth() === 2;
    const cells: string[] = [];
    for (let x = 0; x < s.terminal.cols; x++) {
      const c = line.getCell(x)!;
      const chars = c.getWidth() === 0 ? "" : c.getChars() === "" ? " " : c.getChars();
      const flags = [c.isBold(), c.isDim(), c.isItalic(), c.isUnderline(), c.isInverse()].map(Number).join("");
      cells.push(`${chars}|${c.getWidth()}|${colour(c)}|${bgColour(c)}|${flags}`);
    }
    rows.push(`${line.isWrapped && !widened ? "w" : "-"} ${cells.join(" ")}`);
  }
  return { cursor: [buf.cursorX, buf.cursorY, buf.baseY], rows };
}

function same(a: Screen, b: Screen, label: string): void {
  const [x, y] = [view(a), view(b)];
  assert.deepEqual(x.cursor, y.cursor, `${label}: the cursor (x, y, base) differs`);
  assert.equal(x.rows.length, y.rows.length, `${label}: the number of rows differs`);
  for (let i = 0; i < x.rows.length; i++) assert.equal(x.rows[i], y.rows[i], `${label}: row ${i} differs`);
}

// @spec DSRV-TERM-001, DSRV-TERM-006, DSRV-TERM-007
test("the screen after replaying xterm.js's serialisation and the recorded Rust one into xterm.js is the same at each cut, and stays the same, and the same as a terminal never serialised, as the rest of the frames are written", { timeout: 120_000 }, async () => {
  const cases = recorded();
  assert.ok(cases.length >= 10);
  assert.ok(cases.some((c) => c.scrollback < 100), "a case evicts through a small scrollback");
  let compared = 0;
  for (const c of cases) {
    assert.equal(c.rust.length, c.cuts.length, `${c.name}: the Rust serialisations are recorded (run the Rust golden test with COHOST_BLESS_TERMINAL=1)`);
    for (const [i, cut] of c.cuts.entries()) {
      const label = `${c.name} @ frame ${cut}/${c.chunks.length}`;
      const live = createScreen(c.scrollback);
      for (const chunk of c.chunks.slice(0, cut)) await write(live, chunk);
      const fromLive = live.serialize();
      const rust = c.rust[i]!;
      assert.ok(fromLive.length > 0 && rust.length > 0, `${label}: both serialisations hold something`);
      const [fromXterm, fromRust] = [createScreen(c.scrollback), createScreen(c.scrollback)];
      await write(fromXterm, fromLive);
      await write(fromRust, rust);
      same(fromXterm, fromRust, `${label}, replayed`);
      for (const chunk of c.chunks.slice(cut)) {
        await write(live, chunk);
        await write(fromXterm, chunk);
        await write(fromRust, chunk);
      }
      same(fromXterm, fromRust, `${label}, then the rest of the frames`);
      same(fromRust, live, `${label}, the Rust restore against a terminal that saw every frame`);
      compared++;
      for (const s of [live, fromXterm, fromRust]) s.dispose();
    }
  }
  assert.ok(compared >= 35, `${compared} cuts compared`);
});

// @spec DSRV-TERM-001
test("the committed cases are what the generator renders from the captured Compose output and the synthetic lines now", async () => {
  const { cases } = (await import(join(golden, "terminal.mts"))) as { cases: () => Omit<Recorded, "rust">[] };
  assert.deepEqual(recorded().map(({ name, scrollback, feed, chunks, cuts }) => ({ name, scrollback, feed, chunks, cuts })), cases(), "terminal-cases.json is stale: run the generator (see terminal.mts)");
});

// @spec DSRV-TERM-001
test("the cases reach the scrollback, wrapped rows, wide characters, every attribute the terminal holds, and a live block cut to 12 lines", () => {
  const all = recorded().map((c) => c.chunks.join("")).join("");
  for (const [what, found] of [
    ["a redraw of the live block", all.includes("\x1b[") && /\x1b\[\d+A\r/.test(all)],
    ["bold", all.includes("\x1b[1m")], ["dim", all.includes("\x1b[2m")], ["italic", all.includes("\x1b[3m")], ["underline", all.includes("\x1b[4m")], ["inverse", all.includes("\x1b[7m")],
    ["a 256 colour", all.includes("38;5;208")], ["an RGB colour", all.includes("38;2;10;200;30")], ["a background", all.includes("\x1b[41;37m")],
    ["a wide character", all.includes("日本語")], ["a combining mark", all.includes("é")], ["a tab", all.includes("\there")],
    ["more rows than the screen", recorded().some((c) => c.name === "scroll")], ["more steps than the block shows", all.includes("... 3 more running") || all.includes("more running")],
  ] as const) assert.ok(found, `no case has ${what}`);
});
