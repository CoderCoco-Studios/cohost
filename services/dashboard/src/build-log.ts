/**
 * The two forms a progress record keeps its build output in (dashboard design, Launch progress): the headless terminal the
 * `BuildTerminal` frames are written to, which `/ws` serializes for a page that connects mid-build, and the capped plain-text
 * log `GET /stack/log` answers.
 */
// @xterm/headless ships CommonJS only: its classes are reached through the module object, which Node gives as the default.
import xterm from "@xterm/headless";
import serialize from "@xterm/addon-serialize";
import type { Terminal } from "@xterm/headless";

/** The headless terminal's geometry: `BuildTerminal`'s width, and the page's terminal (DASH-HOST-STACK-019, DASH-HOST-UI-057). */
export const SCREEN = { cols: 120, rows: 20, scrollback: 5000 } as const;

/** A progress record's headless terminal and its serializer. */
export interface Screen {
  readonly terminal: Terminal;
  /** Writes `data`; `done` runs once it is processed, after every earlier write's `done`. */
  write(data: string, done: () => void): void;
  /** The buffer, scrollback included, as the escape sequences that redraw it. */
  serialize(): string;
  dispose(): void;
}

// @spec DASH-HOST-STACK-019
export function createScreen(): Screen {
  const terminal = new xterm.Terminal({ ...SCREEN, allowProposedApi: true });
  const addon = new serialize.SerializeAddon();
  terminal.loadAddon(addon);
  return {
    terminal,
    write: (data, done) => terminal.write(data, done),
    serialize: () => addon.serialize(),
    dispose: () => terminal.dispose(),
  };
}

/** The plain-text log's cap: 2 MiB of UTF-8, the marker line and each line's `\n` counted (DASH-HOST-STACK-020). */
export const LOG_CAP_BYTES = 2_097_152;

const encoder = new TextEncoder();
const bytes = (s: string): number => Buffer.byteLength(s, "utf8");
/** The longest start of `s` that fits in `max` bytes of UTF-8, never splitting a character. */
const cutTo = (s: string, max: number): string => s.slice(0, encoder.encodeInto(s, new Uint8Array(Math.max(0, max))).read);

/**
 * The plain lines a record's `BuildTerminal` yields, in order, within `cap` bytes: the oldest dropped behind a first line
 * `[<n> earlier lines dropped]`, and a line that alone passes the cap cut to fit, its start kept. `count` is every line added.
 */
// @spec DASH-HOST-STACK-020
export class PlainLog {
  private lines: string[] = [];
  private head = 0;
  /** The bytes of the kept lines, one `\n` each. */
  private size = 0;
  private dropped = 0;
  count = 0;

  constructor(private readonly cap = LOG_CAP_BYTES) {}

  private marker(): string { return `[${this.dropped} earlier lines dropped]`; }
  private markerBytes(): number { return this.dropped > 0 ? bytes(this.marker()) + 1 : 0; }
  private get kept(): number { return this.lines.length - this.head; }

  add(line: string): void {
    this.count++;
    this.lines.push(line);
    this.size += bytes(line) + 1;
    while (this.size + this.markerBytes() > this.cap && this.kept > 1) {
      this.size -= bytes(this.lines[this.head]!) + 1;
      this.lines[this.head] = "";
      this.head++;
      this.dropped++;
    }
    if (this.head > 1024 && this.head * 2 > this.lines.length) {
      this.lines = this.lines.slice(this.head);
      this.head = 0;
    }
    if (this.size + this.markerBytes() > this.cap) { // the one line left is too long on its own
      const cut = cutTo(line, this.cap - this.markerBytes() - 1);
      this.lines[this.lines.length - 1] = cut;
      this.size = bytes(cut) + 1;
    }
  }

  /** The last `n` kept lines, the marker not counted as one. */
  tail(n: number): string[] { return this.lines.slice(Math.max(this.head, this.lines.length - n)); }

  /** The log as a file: its lines, the marker first when any was dropped, each ended by `\n`. */
  text(): string {
    const kept = this.lines.slice(this.head);
    if (this.dropped > 0) kept.unshift(this.marker());
    return kept.length ? `${kept.join("\n")}\n` : "";
  }
}
