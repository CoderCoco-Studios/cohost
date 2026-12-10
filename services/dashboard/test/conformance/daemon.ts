/**
 * The conformance suite's test daemon (dashboard-server DSRV-PAR-002): starts one dashboard server as a child process, the Node
 * server (`services/dashboard/dist/index.js`) or the Rust binary (`cohost-dashboard`), over one environment built here for both:
 *
 * - a temporary data directory whose settings store is seeded from `config/` the same way for both, with a known control token,
 *   ports this harness chose, and the same `cohost.name` and `dashboard.allowed_hosts`;
 * - a temporary workspace root (`pnpm-workspace.yaml`) that is each server's working directory, so both find the same built docs
 *   site fixture (`docs/.vitepress/dist`) and the same UI bundle (`services/dashboard/dist-ui`, the real one, linked in);
 * - a `PATH` that holds only fakes: a `docker` that answers as a stopped daemon does, and the four browser openers (`wslview`,
 *   `cmd.exe`, `xdg-open`, `open`), which write their arguments to a file instead of opening anything;
 * - fake voice, text-to-speech and Ollama upstreams (`VOICE_URL`, `TTS_URL`, `OLLAMA_URL`): small `node:http` servers on ephemeral ports,
 *   each recording what it was asked and answering as the case says (`Fake.use`), the same for both servers;
 * - `REDIS_URL` naming `NO_REDIS`, a reserved port nothing listens on, for both servers and never the caller's, unless a case asks
 *   for the Redis of `COHOST_CONFORMANCE_REDIS_URL` (`redis.ts`): neither server can reach a bus the caller uses (the Node server
 *   would otherwise fall back to `redis://127.0.0.1:6379`).
 *
 * Nothing of the server is faked: the real process answers. The one thing the daemon never does is import from `src/`.
 */
import { spawn, type ChildProcess } from "node:child_process";
import { createServer as createHttpServer, type IncomingHttpHeaders, type IncomingMessage, type Server as HttpServer, type ServerResponse } from "node:http";
import { chmodSync, copyFileSync, cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { connect, createServer, type Server as NetServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { openStore, type Store } from "@cohost/store";
import { reservePort } from "@cohost/testing";
import { select } from "./recorded.js";
import { readSection, writeSection } from "./store-raw.js";

export type Kind = "node" | "rust";
/** The environment's choice (`recorded.ts`): both servers, or the binary alone with the Node server's answers held in files (DSRV-PAR-014). */
export const SELECTION = select(process.env);
/** The servers every case runs against, in this order (DSRV-PAR-002); the binary alone when `COHOST_CONFORMANCE_ONLY=rust`. */
export const KINDS: readonly Kind[] = SELECTION.kinds;
/** How many servers of each kind this process has started: the binary alone prints it at the end, so a run can show it started no Node server. */
export const started: Record<Kind, number> = { node: 0, rust: 0 };
if (SELECTION.mode === "rust") process.on("exit", () => { process.stderr.write(`# conformance: binary alone: started ${started.rust} Rust servers and ${started.node} Node servers\n`); });

export const repo = fileURLToPath(new URL("../../../../", import.meta.url));
/** The control token of every server the daemon starts (32 characters or more, STORE-TOK-002). */
export const TOKEN = "conformance-control-token-0123456789abcdef";
/** The co-host's name in the store, written into the UI page. */
export const COHOST_NAME = `Coco & <b>"Mika"</b>`;
/** The `REDIS_URL` of every server: port 1 is reserved (tcpmux) and nothing listens on it, so no connection reaches a bus. */
export const NO_REDIS = "redis://127.0.0.1:1";
/** `dashboard.allowed_hosts` of every server. */
export const ALLOWED_HOSTS = ["streampc"];

const NODE_ENTRY = join(repo, "services/dashboard/dist/index.js");
const RUST_BIN = process.env.COHOST_DASHBOARD_BIN ?? join(repo, "target/debug/cohost-dashboard");

export interface StartOptions {
  /** `--host <address>`: the full surface's bind address (default loopback). */
  host?: string;
  /** `--open`, with the fake openers on `PATH`. */
  open?: boolean;
  /** `dashboard.allowed_hosts`; the default is `ALLOWED_HOSTS`. */
  allowedHosts?: string[];
  /** The `REDIS_URL` of the server; `NO_REDIS` by default, and never the caller's own (see `redis.ts`). */
  redis?: string;
  /** Changes the seeded settings store before the server starts (a personality, an engine): called with the open store. */
  seed?: (store: Store) => void;
  /** Build the docs fixture (default true); false leaves `docs/.vitepress/dist` absent. */
  docs?: boolean;
  /**
   * Another program already listens on this server's full-surface port (`full`, on the loopback address) or LAN port (`lan`, on all
   * interfaces): the server is expected to exit, and `startServer` resolves once it has, with `exit` set.
   */
  taken?: "full" | "lan";
  /**
   * Starts the server in config recovery mode: once the store is seeded, its `llm` section is made invalid (`temperature: 99` and a key the
   * schema does not define), so the check finds problems and the server runs recovery mode on the stored full-surface port, with no LAN listener,
   * until a request finds the store usable. `startServer` resolves once the unlock line is written and that port accepts connections.
   */
  recovery?: "invalid-settings";
}

/** One request a fake upstream received. */
export interface FakeHit { method: string; url: string; headers: IncomingHttpHeaders }
export type FakeHandler = (req: IncomingMessage, res: ServerResponse) => void;

/** A stand-in upstream service: answers 404 until a case sets its handler with `use`, and records every request. */
export interface Fake {
  url: string;
  port: number;
  hits: FakeHit[];
  /** Sets how the fake answers from now on and forgets the hits so far. */
  use(handler: FakeHandler): void;
  /** Stops listening and drops every connection, so that its port refuses connections. */
  down(): void;
}

export interface Server {
  kind: Kind;
  /** The fake voice (`VOICE_URL`), text-to-speech (`TTS_URL`) and Ollama (`OLLAMA_URL`) upstreams the server was given. */
  voice: Fake;
  tts: Fake;
  ollama: Fake;
  /** The full surface's port and the LAN listener's port. */
  port: number;
  lanPort: number;
  /** The first unlock line the server wrote to standard output. */
  unlockLine: string;
  /** Every line of standard output so far. */
  stdout: string[];
  /** Everything written to standard error so far. */
  stderr: string[];
  /** The server's data directory (its store and `logs/`). */
  dataDir: string;
  /** The environment the server was started with, which the daemon built and which holds nothing of the caller's. */
  env: NodeJS.ProcessEnv;
  /** Set when the server was started with `taken` and has exited: its exit status. */
  exit?: { code: number | null; signal: string | null };
  /** The fake openers' log: one line per call, `<opener> <arguments>`. */
  openerLog: string;
  /** The temporary workspace root the server runs in. */
  root: string;
  /** The server's process id: the `pid` of its heartbeat. */
  pid: number;
  /** Resolves with the log's lines once `want(lines)` holds, or rejects after `ms` (default 10 s). */
  waitForOpener(want: (lines: string[]) => boolean, ms?: number): Promise<string[]>;
  openerCalls(): string[];
  stop(): Promise<void>;
}

// ---------------------------------------------------------------------------------------------- children and clean-up

const live = new Set<ChildProcess>();
const dirs = new Set<string>();
function cleanup(): void {
  stopFakes();
  for (const c of live) if (c.exitCode === null && c.signalCode === null) c.kill("SIGKILL");
  for (const d of dirs) rmSync(d, { recursive: true, force: true });
}
// A failing test, an uncaught error and a signal all end the children: nothing outlives the run.
process.on("exit", cleanup);
for (const [sig, n] of [["SIGINT", 2], ["SIGTERM", 15], ["SIGHUP", 1]] as const) process.on(sig, () => { cleanup(); process.exit(128 + n); });

const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));

const accepts = (port: number): Promise<boolean> => new Promise((resolve) => {
  const c = connect(port, "127.0.0.1");
  c.once("connect", () => { c.destroy(); resolve(true); });
  c.once("error", () => resolve(false));
});

// ---------------------------------------------------------------------------------------------- the fake upstreams

const fakeServers = new Set<HttpServer>();

async function startFake(): Promise<Fake> {
  let handler: FakeHandler = (_req, res) => { res.writeHead(404); res.end("gone"); };
  const hits: FakeHit[] = [];
  const srv = createHttpServer((req, res) => { hits.push({ method: req.method ?? "", url: req.url ?? "", headers: req.headers }); handler(req, res); });
  fakeServers.add(srv);
  await new Promise<void>((r) => srv.listen(0, "127.0.0.1", r));
  const port = (srv.address() as { port: number }).port;
  return {
    url: `http://127.0.0.1:${port}`, port, hits,
    use(h) { handler = h; hits.length = 0; },
    down() { srv.closeAllConnections(); srv.close(); },
  };
}

function stopFakes(): void {
  for (const s of fakeServers) { s.closeAllConnections(); s.close(); }
  fakeServers.clear();
}

// ---------------------------------------------------------------------------------------------- the environment

/** The built docs site both servers serve under `/cohost` (the cases read these files' contents). */
export const DOCS: Record<string, string> = {
  "index.html": "<h1>home</h1>",
  "404.html": "<h1>custom 404</h1>",
  "guide/operate/health.html": "<h1>health</h1>",
  "guide/operate/index.html": "<h1>operate index</h1>",
  "advanced/only-dir/readme.txt": "no index here",
  "assets/app.abc123.js": "export const a = 1;",
  "favicon.svg": "<svg/>",
  "page.html": "<h1>explicit html</h1>",
  "weird name.html": "<h1>spaces</h1>",
};

function writeDocs(root: string): void {
  const dist = join(root, "docs/.vitepress/dist");
  for (const [rel, text] of Object.entries(DOCS)) {
    const f = join(dist, rel);
    mkdirSync(join(f, ".."), { recursive: true });
    writeFileSync(f, text);
  }
  // Things outside the site that no request may reach, and a link out of it.
  writeFileSync(join(root, "docs/secret.txt"), "outside secret");
  symlinkSync(join(root, "docs/secret.txt"), join(dist, "link-out.txt"));
}

/** `docker` as a machine with the daemon stopped answers; the four openers record their arguments. */
function writeFakes(bin: string, openerLog: string): void {
  mkdirSync(bin, { recursive: true });
  const script = (name: string, body: string): void => {
    const f = join(bin, name);
    writeFileSync(f, `#!/bin/sh\n${body}\n`);
    chmodSync(f, 0o755);
  };
  script("docker", `echo "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?" >&2\nexit 1`);
  for (const name of ["wslview", "cmd.exe", "xdg-open", "open"]) script(name, `printf '%s' '${name}' >> '${openerLog}'\nfor a in "$@"; do printf ' %s' "$a" >> '${openerLog}'; done\nprintf '\\n' >> '${openerLog}'`);
}

async function seedStore(dataDir: string, keyFile: string, ports: { port: number; lanPort: number }, allowedHosts: string[], more?: (store: Store) => void): Promise<void> {
  const quiet = { isTTY: false, write: () => undefined, warn: () => undefined };
  const store = await openStore({ dataDir, keyFile, seedDir: join(repo, "config"), notice: quiet, warn: () => undefined });
  try {
    store.setToken(TOKEN);
    for (const [k, v] of [["dashboard.port", ports.port], ["dashboard.lan_port", ports.lanPort], ["dashboard.allowed_hosts", allowedHosts], ["cohost.name", COHOST_NAME]] as const) {
      const r = store.setKey(k, v);
      if (!r.ok) throw new Error(`cannot set ${k}: ${JSON.stringify(r)}`);
    }
    more?.(store);
  } finally { store.close(); }
}

// ---------------------------------------------------------------------------------------------- start

/** Starts `kind` and resolves once it has written its unlock line and both listeners accept connections. */
// @spec DSRV-PAR-014
export async function startServer(kind: Kind, o: StartOptions = {}): Promise<Server> {
  if (!KINDS.includes(kind)) throw new Error(`the ${kind} server is not part of this run (COHOST_CONFORMANCE_ONLY=rust runs the binary alone)`);
  started[kind]++;
  const work = mkdtempSync(join(tmpdir(), `conformance-${kind}-`));
  dirs.add(work);
  const root = join(work, "ws");
  mkdirSync(root, { recursive: true });
  writeFileSync(join(root, "pnpm-workspace.yaml"), "packages: []\n");
  if (o.docs !== false) writeDocs(root);
  mkdirSync(join(root, "services/dashboard"), { recursive: true });
  // A copy, not a link: the Rust binary refuses a UI directory that resolves outside the temporary directory (DSRV-LOC-002).
  cpSync(join(repo, "services/dashboard/dist-ui"), join(root, "services/dashboard/dist-ui"), { recursive: true });

  // Every location lies below the workspace root, the one directory the Rust binary is told in a test run (DSRV-LOC-004).
  const dataDir = join(root, "data");
  const keyFile = join(root, "keys", "master.key");
  const configDir = join(work, "config");
  mkdirSync(configDir, { recursive: true });
  for (const f of readdirSync(join(repo, "config")).filter((n) => n.includes(".example."))) copyFileSync(join(repo, "config", f), join(configDir, f));
  const [voice, tts, ollama] = [await startFake(), await startFake(), await startFake()];
  const [port, lanPort] = [await reservePort(), await reservePort()];
  await seedStore(dataDir, keyFile, { port, lanPort }, o.allowedHosts ?? ALLOWED_HOSTS, o.seed);
  if (o.recovery === "invalid-settings") {
    const llm = readSection(dataDir, "llm") as Record<string, unknown>;
    writeSection(dataDir, "llm", { ...llm, temperature: 99, retired_key: true });
  }

  const bin = join(work, "bin");
  const openerLog = join(work, "opener.log");
  writeFileSync(openerLog, "");
  writeFakes(bin, openerLog);
  // The environment is built here, not inherited: only what the server needs, with the store pointed inside the work directory.
  const env: NodeJS.ProcessEnv = {
    PATH: bin, HOME: work, TMPDIR: work,
    COHOST_TEST_ENV: "1", COHOST_DATA_DIR: dataDir, COHOST_KEY_FILE: keyFile, CONFIG_DIR: configDir,
    // The workspace root the projections are written under: the Node server finds it from its working directory, and the binary, which refuses
    // to guess one in the test environment (DSRV-RTE-030), is told it. It is the temporary directory the daemon made, never the repository.
    COHOST_TEST_ROOT: root,
    REDIS_URL: o.redis ?? NO_REDIS,
    VOICE_URL: voice.url, TTS_URL: tts.url, OLLAMA_URL: ollama.url,
  };
  const args = [...(o.host !== undefined ? ["--host", o.host] : []), ...(o.open ? ["--open"] : [])];
  let squatter: NetServer | undefined;
  if (o.taken !== undefined) {
    const sq = createServer();
    await new Promise<void>((resolve, reject) => { sq.once("error", reject); sq.listen(o.taken === "lan" ? lanPort : port, o.taken === "lan" ? "0.0.0.0" : "127.0.0.1", resolve); });
    squatter = sq;
  }
  const [cmd, argv] = kind === "node" ? [process.execPath, [NODE_ENTRY, ...args]] as const : [RUST_BIN, args] as const;
  const child = spawn(cmd, argv, { env, cwd: root, stdio: ["ignore", "pipe", "pipe"] });
  live.add(child);
  const exited = new Promise<void>((r) => child.once("exit", () => r()));
  const closed = new Promise<{ code: number | null; signal: string | null }>((r) => child.once("close", (code, signal) => r({ code, signal })));
  let spawnError: Error | undefined;
  child.once("error", (e) => { spawnError = e; }); // reported by the wait below

  const stdout: string[] = [];
  let tail = "";
  const stderr: string[] = [];
  let unlockLine: string | undefined;
  child.stdout!.setEncoding("utf8").on("data", (d: string) => {
    tail += d;
    const parts = tail.split("\n");
    tail = parts.pop() ?? "";
    for (const l of parts) { stdout.push(l); if (unlockLine === undefined && l.startsWith("Unlock this browser: ")) unlockLine = l; }
  });
  child.stderr!.setEncoding("utf8").on("data", (d: string) => { stderr.push(d); });

  const stop = async (): Promise<void> => {
    if (child.exitCode === null && child.signalCode === null) {
      child.kill("SIGTERM");
      await Promise.race([exited, sleep(3000).then(() => { child.kill("SIGKILL"); return exited; })]);
    }
    squatter?.close();
    for (const f of [voice, tts, ollama]) f.down();
    live.delete(child);
    dirs.delete(work);
    rmSync(work, { recursive: true, force: true });
  };

  await new Promise<void>((r) => { child.once("spawn", () => r()); child.once("error", () => r()); });
  if (o.taken !== undefined && spawnError === undefined) {
    const exit = await Promise.race([closed, sleep(20_000).then(() => undefined)]);
    if (exit === undefined) { await stop(); throw new Error(`the ${kind} server did not exit within 20 s with its ${o.taken} port taken`); }
    return { kind, voice, tts, ollama, port, lanPort, unlockLine: "", stdout, stderr, dataDir, env, openerLog, root, pid: child.pid ?? 0, exit, openerCalls: () => [], waitForOpener: () => Promise.reject(new Error("not running")), stop };
  }
  const deadline = Date.now() + 60_000;
  for (;;) {
    if (spawnError !== undefined) {
      await stop();
      throw new Error(`the ${kind} server could not be started from ${cmd}${kind === "rust" ? " (build it with `cargo build -p cohost-dashboard`, or name another with COHOST_DASHBOARD_BIN)" : " (build the dashboard with `mise run build`)"}: ${spawnError.message}`);
    }
    if (child.pid === undefined || child.exitCode !== null || child.signalCode !== null) {
      await stop();
      throw new Error(`the ${kind} server exited during start (${child.exitCode ?? child.signalCode}): ${stderr.join("").slice(-2000)}${stdout.join("\n").slice(-1000)}`);
    }
    if (unlockLine !== undefined && (await accepts(port)) && (o.recovery !== undefined || (await accepts(lanPort)))) break;
    if (Date.now() > deadline) { await stop(); throw new Error(`the ${kind} server was not listening within 60 s: ${stderr.join("").slice(-2000)}`); }
    await sleep(10);
  }

  const openerCalls = (): string[] => readFileSync(openerLog, "utf8").split("\n").filter((l) => l !== "");
  return {
    kind, voice, tts, ollama, port, lanPort, unlockLine, stdout, stderr, dataDir, env, openerLog, root, pid: child.pid ?? 0,
    openerCalls,
    async waitForOpener(want, ms = 10_000) {
      const end = Date.now() + ms;
      for (;;) {
        const lines = openerCalls();
        if (want(lines)) return lines;
        if (Date.now() > end) throw new Error(`the opener was not called as wanted within ${ms} ms: ${JSON.stringify(lines)}`);
        await sleep(20);
      }
    },
    stop,
  };
}
