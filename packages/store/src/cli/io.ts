import { StoreError } from "../errors.js";

const strict = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/**
 * The text of bytes that are valid UTF-8, or undefined when they are not: no invalid sequence is replaced by U+FFFD, and a byte
 * order mark stays in the text as U+FEFF (STORE-TASK-008).
 */
// @spec STORE-TASK-008
export function utf8Text(bytes: Uint8Array): string | undefined {
  try { return strict.decode(bytes); } catch { return undefined; }
}

/** Standard input's bytes as text; bytes that are not valid UTF-8 end the task (STORE-TASK-008). */
// @spec STORE-TASK-008
function stdinText(bytes: Uint8Array): string {
  const text = utf8Text(bytes);
  if (text === undefined) throw new StoreError("usage", "standard input is not valid UTF-8; nothing was changed");
  return text;
}

/** What a task reads and writes: standard output and error, the terminal, and standard input. */
export interface CliIo {
  out(text: string): void;
  err(text: string): void;
  /** Whether standard output is a terminal (the recovery-key notice goes there only then). */
  stdoutIsTTY: boolean;
  /** Whether standard input is a terminal (a credential is then read without echo). */
  stdinIsTTY: boolean;
  /** Reads one line from the terminal without echo, the prompt on standard error; from standard input when it is not a terminal. */
  askHidden(prompt: string): Promise<string>;
  /** Reads one line with echo, the prompt on standard error (a typed confirmation). */
  ask(prompt: string): Promise<string>;
  /** Reads standard input to its end; bytes that are not valid UTF-8 throw a `StoreError` (STORE-TASK-008). */
  readStdin(): Promise<string>;
}

let chunks: AsyncIterator<Buffer> | undefined;
let held: Buffer = Buffer.alloc(0);
let ended = false;
/**
 * The next line of standard input when it is not a terminal, without its line end (a line feed, or a carriage return and a line
 * feed); empty at its end. The line is split off as bytes and then decoded, so a line that is not valid UTF-8 is refused and not
 * read with U+FFFD in it (STORE-TASK-008).
 */
// @spec STORE-TASK-008
async function nextLine(): Promise<string> {
  chunks ??= (process.stdin as AsyncIterable<Buffer>)[Symbol.asyncIterator]();
  for (;;) {
    const at = held.indexOf(0x0a);
    if (at >= 0 || ended) {
      const line = at >= 0 ? held.subarray(0, at) : held;
      held = at >= 0 ? held.subarray(at + 1) : Buffer.alloc(0);
      return stdinText(line.at(-1) === 0x0d ? line.subarray(0, -1) : line);
    }
    const r = await chunks.next();
    if (r.done) ended = true;
    else held = Buffer.concat([held, r.value]);
  }
}

/** Reads a line from the terminal in raw mode, echoing nothing; Ctrl-C exits 130. */
function readHidden(): Promise<string> {
  return new Promise((resolve) => {
    const stdin = process.stdin;
    let value = "";
    stdin.setRawMode(true);
    stdin.resume();
    stdin.setEncoding("utf8");
    const done = (): void => {
      stdin.setRawMode(false);
      stdin.pause();
      stdin.off("data", onData);
      process.stderr.write("\n");
    };
    const onData = (chunk: string): void => {
      for (const ch of chunk) {
        if (ch === "\r" || ch === "\n" || ch === "\u0004") { done(); resolve(value); return; }
        if (ch === "\u0003") { done(); process.exit(130); }
        if (ch === "\u007f" || ch === "\b") value = value.slice(0, -1);
        else value += ch;
      }
    };
    stdin.on("data", onData);
  });
}

/** The real process's standard streams. */
export function processIo(): CliIo {
  return {
    out: (t) => { process.stdout.write(t); },
    err: (t) => { process.stderr.write(t); },
    stdoutIsTTY: process.stdout.isTTY,
    stdinIsTTY: process.stdin.isTTY,
    askHidden: async (prompt) => {
      process.stderr.write(prompt);
      if (process.stdin.isTTY) return readHidden();
      return nextLine();
    },
    ask: async (prompt) => {
      process.stderr.write(prompt);
      return nextLine();
    },
    readStdin: async () => {
      const read: Buffer[] = [];
      for await (const c of process.stdin) read.push(c as Buffer);
      return stdinText(Buffer.concat(read));
    },
  };
}
