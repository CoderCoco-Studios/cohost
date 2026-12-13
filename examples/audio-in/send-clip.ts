// Send one audio clip to cohost's ears `http` source. Node built-ins only.
//   mise run example:audio-send:ts -- <file> [--url <url>] [--speaker <name>] [--source <tag>]
// The ears listener key, which the app shows on the Store page under Settings, comes on standard input. Run from a terminal with nothing piped in, the script asks for it without
// echo. It is never an argument or an environment variable.
// A copy outside the checkout runs as `node send-clip.ts <file> ...`.
// Runs with `node` on Node 22.18 or later, which strips the types.
import { readFile } from "node:fs/promises";

const DEFAULT_URL = "http://127.0.0.1:8765/audio";
const USAGE = "usage: node send-clip.ts <file> [--url <url>] [--speaker <name>] [--source <tag>]";

function fail(message: string): never {
  console.error(message);
  process.exit(1);
}

/** Returns the file and the options; options may come before or after the file. */
function parse(argv: string[]): { file: string; options: Record<string, string> } {
  const options: Record<string, string> = { "--url": DEFAULT_URL };
  const files: string[] = [];
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i]!;
    if (arg === "--url" || arg === "--speaker" || arg === "--source") {
      const value = argv[++i];
      if (value === undefined) fail(USAGE);
      options[arg] = value;
    } else if (arg.startsWith("--")) {
      fail(USAGE);
    } else {
      files.push(arg);
    }
  }
  if (files.length !== 1) fail(USAGE);
  return { file: files[0]!, options };
}

/** The ears listener key: asked for without echo on a terminal, read from standard input to its end otherwise. */
async function readKey(): Promise<string> {
  const stdin = process.stdin;
  stdin.setEncoding("utf8");
  if (!stdin.isTTY) {
    let text = "";
    for await (const chunk of stdin) text += chunk;
    return text.trim();
  }
  stdin.setRawMode(true);
  process.stderr.write("ears listener key: ");
  return new Promise((resolve) => {
    let key = "";
    const done = (): void => {
      stdin.setRawMode(false);
      stdin.pause();
      stdin.off("data", onData);
      process.stderr.write("\n");
    };
    const onData = (chunk: string): void => {
      for (const ch of chunk) {
        if (ch === "\r" || ch === "\n" || ch === "\u0004") { done(); resolve(key.trim()); return; }
        if (ch === "\u0003") { done(); process.exit(130); }
        if (ch === "\u007f" || ch === "\b") key = key.slice(0, -1);
        else key += ch;
      }
    };
    stdin.on("data", onData);
  });
}

// #region send
/** POST the file's bytes as audio/wav with the listener key. Returns the status and the reply body. */
async function send(file: string, url: string, key: string, speaker?: string, source?: string): Promise<{ status: number; text: string }> {
  const body = await readFile(file);
  const target = new URL(url);
  if (speaker) target.searchParams.set("speaker", speaker);
  if (source) target.searchParams.set("source", source);
  const headers: Record<string, string> = { "content-type": "audio/wav", authorization: `Bearer ${key}` };
  const reply = await fetch(target, { method: "POST", headers, body });
  return { status: reply.status, text: await reply.text() };
}
// #endregion send

const { file, options } = parse(process.argv.slice(2));
const key = await readKey();
if (key === "") fail("send-clip.ts: no listener key on standard input: the app's Store page, under Settings, shows the listener key");
try {
  const { status, text } = await send(file, options["--url"]!, key, options["--speaker"], options["--source"]);
  console.log(text);
  process.exit(status === 200 ? 0 : 1);
} catch (err) {
  fail(`send-clip.ts: ${err instanceof Error ? err.message : String(err)}`);
}
