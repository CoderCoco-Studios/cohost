import type { StackLog } from "./types";

/** The colours of the build log terminal, in xterm's `ITheme` shape (DASH-SHELL-THEME-008). */
export interface TerminalTheme {
  background: string; foreground: string; cursor: string; selectionBackground: string;
  black: string; red: string; green: string; yellow: string; blue: string; magenta: string; cyan: string; white: string;
  brightBlack: string; brightRed: string; brightGreen: string; brightYellow: string;
  brightBlue: string; brightMagenta: string; brightCyan: string; brightWhite: string;
}

/** What the page makes its build log terminal with (DASH-HOST-UI-072), a subset of xterm's `ITerminalOptions`. */
export interface TerminalOptions {
  cols: number; rows: number; scrollback: number;
  disableStdin: boolean; cursorBlink: boolean; screenReaderMode: boolean;
  theme: TerminalTheme;
}

/** The terminal as the page uses it: the page's adapter wraps `@xterm/xterm`, a test's records the calls. */
export interface BuildLogTerminal {
  open(element: HTMLElement): void;
  write(data: string): void;
  reset(): void;
  setTheme(theme: TerminalTheme): void;
  dispose(): void;
}
export type CreateTerminal = (options: TerminalOptions) => BuildLogTerminal;

/** The page's one build log terminal, fed by the `stack-log` messages; the launch progress dialog shows it (DASH-HOST-UI-057). */
export interface BuildLog {
  /** Takes one `stack-log` message. */
  receive(msg: StackLog): void;
  /** Puts the terminal's element into `container`, opening the terminal the first time; the element is kept between attaches. */
  attach(container: HTMLElement): void;
  dispose(): void;
}

export interface BuildLogDeps {
  createTerminal: CreateTerminal;
  /** `<html>`, whose computed terminal tokens are the theme and whose `data-theme` changes re-read them. */
  root: HTMLElement;
  matchMedia?: (query: string) => MediaQueryList;
}

/** The token each theme key is read from (DASH-SHELL-THEME-007). */
const TOKENS: Record<keyof TerminalTheme, string> = {
  background: "--term-bg", foreground: "--term-fg", cursor: "--term-cursor", selectionBackground: "--term-selection",
  black: "--term-black", red: "--term-red", green: "--term-green", yellow: "--term-yellow",
  blue: "--term-blue", magenta: "--term-magenta", cyan: "--term-cyan", white: "--term-white",
  brightBlack: "--term-bright-black", brightRed: "--term-bright-red", brightGreen: "--term-bright-green", brightYellow: "--term-bright-yellow",
  brightBlue: "--term-bright-blue", brightMagenta: "--term-bright-magenta", brightCyan: "--term-bright-cyan", brightWhite: "--term-bright-white",
};

/** The terminal tokens of `root` as they compute now. */
export function readTerminalTheme(root: HTMLElement): TerminalTheme {
  const cs = getComputedStyle(root);
  return Object.fromEntries(Object.entries(TOKENS).map(([key, token]) => [key, cs.getPropertyValue(token).trim()])) as unknown as TerminalTheme;
}

/** The fixed geometry and the read-only settings of the build log terminal (DASH-HOST-UI-072). */
export const TERMINAL_OPTIONS = { cols: 120, rows: 20, scrollback: 5000, disableStdin: true, cursorBlink: false, screenReaderMode: false } as const;

/**
 * The page's one build log terminal (DASH-HOST-UI-072). It is made on the first `stack-log` or the first attach, with its theme read
 * from the tokens, and re-themed whenever `data-theme` changes on `<html>` or `prefers-color-scheme` changes (DASH-SHELL-THEME-008).
 * A `reset` snapshot resets it and is written; a delta is written only when it is the next `seq` of the current run, so an
 * out-of-order delta is ignored and the next reconnect's snapshot repairs it.
 */
// @spec DASH-HOST-UI-072, DASH-SHELL-THEME-008
export function createBuildLog(deps: BuildLogDeps): BuildLog {
  let term: BuildLogTerminal | undefined;
  let element: HTMLElement | undefined;
  let opened = false;
  let run: number | undefined;
  let seq = 0;
  const cleanups: (() => void)[] = [];

  const make = (): BuildLogTerminal => {
    if (term) return term;
    const t = deps.createTerminal({ ...TERMINAL_OPTIONS, theme: readTerminalTheme(deps.root) });
    term = t;
    const retheme = (): void => t.setTheme(readTerminalTheme(deps.root));
    if (typeof MutationObserver === "function") {
      const mo = new MutationObserver(retheme);
      mo.observe(deps.root, { attributes: true, attributeFilter: ["data-theme"] });
      cleanups.push(() => mo.disconnect());
    }
    const mql = (deps.matchMedia ?? (typeof matchMedia === "function" ? (q: string) => matchMedia(q) : undefined))?.("(prefers-color-scheme: dark)");
    if (mql) {
      mql.addEventListener("change", retheme);
      cleanups.push(() => mql.removeEventListener("change", retheme));
    }
    return t;
  };

  return {
    receive(msg) {
      const t = make();
      if (msg.reset === true) {
        t.reset();
        t.write(msg.data);
        run = msg.run; seq = msg.seq;
      } else if (msg.run === run && msg.seq === seq + 1) {
        t.write(msg.data);
        seq = msg.seq;
      }
    },
    attach(container) {
      const t = make();
      element ??= document.createElement("div");
      element.className = "launch-term-host";
      if (element.parentElement !== container) container.append(element);
      if (!opened) { opened = true; t.open(element); }
    },
    dispose() {
      for (const c of cleanups.splice(0)) c();
      term?.dispose();
      term = undefined; element = undefined; opened = false; run = undefined; seq = 0;
    },
  };
}
