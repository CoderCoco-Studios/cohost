// The dashboard server's benchmark (dashboard-server DSRV-GATE-001, DSRV-GATE-002): the time from the process starting to both listeners
// accepting connections, and the resident set once the server has been up `--settle` seconds (default 10, the time DSRV-GATE-001 fixes) with
// the UI's files fetched and one `/ws` client connected, each as a median and a 95th percentile, over `--runs` launches (default 30, the
// least DSRV-GATE-001 allows) and `--rss-runs` launches (default 10, likewise the least). Without `--cmd` it measures the Node dashboard
// (`node services/dashboard/dist/index.js`); `--cmd <program>` measures another build (the Rust binary), with `--cmd-arg <argument>` once
// per argument of it, each taken whole, so a path with a space is one argument. With `--compare` it reads the recorded Node figures from
// docs/arrows/dashboard-server.md and exits 1 when a median or a 95th percentile, to the one decimal place the rows hold, is greater than its
// recorded figure; it compares only the workload the figures were recorded on, so `--compare` with a `--settle` other than 10 is refused. A
// bad argument exits 2 before anything is measured. The workload: a settings store seeded from `config/`, a control token, the two ports
// chosen free, no Docker and no stack, so the server's stack probe fails as it does on a machine with Docker stopped.
//
// Every launch, the Node server's and the binary's alike, is confined to one temporary workspace the script makes: its working directory, its
// workspace root (`COHOST_TEST_ROOT`, with the `pnpm-workspace.yaml` the Node server finds it by), the settings store, the key file, a copy of
// the built UI and the example configuration all lie below it; its `PATH` holds one directory with an inert `docker` that answers as a stopped
// daemon does; its `REDIS_URL` names port 1, where nothing listens, so no bus is reached, and the voice, speech and Ollama URLs name the same
// port; its environment is built here and holds nothing of the caller's, with `COHOST_TEST_ENV` set. The directory is removed when the script
// ends, by an error or a signal it can handle included.
import { spawn, type ChildProcess } from "node:child_process";
import { chmodSync, cpSync, copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, connect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { openStore } from "../../packages/store/src/index.js";

const root = fileURLToPath(new URL("../../", import.meta.url));
/** The least number of launches each figure is taken over, and the settle time of the resident set (DSRV-GATE-001). */
const MIN_RUNS = 30;
const MIN_RSS_RUNS = 10;
const SETTLE_S = 10;
/** How long a launch may take to accept connections on both listeners before the script gives up on it. */
const START_DEADLINE_MS = 60_000;

function usage(problem: string): never {
  console.error(`dashboard-bench: ${problem}`);
  console.error("usage: dashboard-bench [--runs <n>] [--rss-runs <n>] [--settle <seconds>] [--cmd <program> [--cmd-arg <argument>]...] [--compare]");
  process.exit(2);
}
const VALUED = new Set(["--runs", "--rss-runs", "--settle", "--cmd", "--cmd-arg"]);
const given = new Map<string, string[]>();
let COMPARE = false;
for (let i = 2; i < process.argv.length; i++) {
  const a = process.argv[i]!;
  if (a === "--compare") { COMPARE = true; continue; }
  if (!VALUED.has(a)) usage(`unknown argument "${a}"`);
  const v = process.argv[++i];
  if (v === undefined) usage(`${a} needs a value`);
  if (a !== "--cmd-arg" && given.has(a)) usage(`${a} is given twice`);
  given.set(a, [...(given.get(a) ?? []), v]);
}
/** A count of launches: a whole number of at least the spec's minimum. */
function count(name: string, min: number): number {
  const text = given.get(name)?.[0];
  if (text === undefined) return min;
  const n = /^\d+$/.test(text) ? Number(text) : NaN;
  if (!Number.isSafeInteger(n) || n < min) usage(`${name} takes a whole number of at least ${min} (DSRV-GATE-001), not "${text}"`);
  return n;
}
const RUNS = count("--runs", MIN_RUNS);
const RSS_RUNS = count("--rss-runs", MIN_RSS_RUNS);
const SETTLE = ((): number => {
  const text = given.get("--settle")?.[0];
  if (text === undefined) return SETTLE_S;
  const n = /^\d+(\.\d+)?$/.test(text) ? Number(text) : NaN;
  if (!Number.isFinite(n) || n > 3600) usage(`--settle takes a number of seconds from 0 to 3600, not "${text}"`);
  if (COMPARE && n !== SETTLE_S) usage(`--compare judges the resident set ${SETTLE_S} s after start only (DSRV-GATE-001), so it cannot be given with --settle ${text}`);
  return n;
})();
if (given.has("--cmd-arg") && !given.has("--cmd")) usage("--cmd-arg needs --cmd");
const CMD: string[] = given.has("--cmd") ? [given.get("--cmd")![0]!, ...(given.get("--cmd-arg") ?? [])] : [process.execPath, join(root, "services/dashboard/dist/index.js")];
if (CMD[0] === "") usage("--cmd needs a program");
const pct = (a: number[], p: number) => a.toSorted((x, y) => x - y)[Math.min(a.length - 1, Math.floor(p * a.length))]!;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

// What the script leaves behind when it ends: nothing. The temporary directory holds a settings store and a master key file, and a server
// may still be running when a signal or an error ends the script.
let work: string | undefined;
let running: ChildProcess | undefined;
process.on("exit", () => {
  if (running && running.exitCode === null) running.kill("SIGKILL");
  if (work !== undefined) rmSync(work, { recursive: true, force: true });
});
for (const [sig, n] of [["SIGINT", 2], ["SIGTERM", 15], ["SIGHUP", 1]] as const) process.on(sig, () => process.exit(128 + n));

process.env.COHOST_TEST_ENV = "1";
const quiet = { isTTY: false, write: () => undefined, warn: () => undefined };

async function freePort(): Promise<number> {
  return new Promise((resolve) => { const s = createServer(); s.listen(0, "127.0.0.1", () => { const p = (s.address() as { port: number }).port; s.close(() => resolve(p)); }); });
}
const accepts = (port: number): Promise<boolean> => new Promise((resolve) => {
  const c = connect(port, "127.0.0.1");
  c.once("connect", () => { c.destroy(); resolve(true); });
  c.once("error", () => resolve(false));
});

interface Rig { env: NodeJS.ProcessEnv; cwd: string; port: number; lan: number }
/** The port nothing listens on (tcpmux, reserved): every URL a launch is given for a service or a bus names it. */
const NOTHING = "127.0.0.1:1";
async function rig(): Promise<Rig> {
  work = mkdtempSync(join(tmpdir(), "dashboard-bench-"));
  const ws = join(work, "ws");
  mkdirSync(ws, { recursive: true });
  writeFileSync(join(ws, "pnpm-workspace.yaml"), "packages: []\n");
  // A copy, not a link: the binary refuses a UI directory that resolves outside the temporary directory.
  cpSync(join(root, "services/dashboard/dist-ui"), join(ws, "services/dashboard/dist-ui"), { recursive: true });
  const dataDir = join(ws, "data");
  const keyFile = join(ws, "keys", "master.key");
  const configDir = join(work, "config");
  mkdirSync(configDir, { recursive: true });
  for (const f of readdirSync(join(root, "config")).filter((n) => n.includes(".example."))) copyFileSync(join(root, "config", f), join(configDir, f));
  const bin = join(work, "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "docker"), `#!/bin/sh\necho "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?" >&2\nexit 1\n`);
  chmodSync(join(bin, "docker"), 0o755);
  const [port, lan] = [await freePort(), await freePort()];
  const store = await openStore({ dataDir, keyFile, seedDir: join(root, "config"), notice: quiet, warn: () => undefined });
  store.setToken("token-that-is-long-enough-for-the-dashboard-bench-32");
  for (const [k, v] of [["dashboard.port", port], ["dashboard.lan_port", lan]] as const) if (!store.setKey(k, v).ok) throw new Error(`cannot set ${k}`);
  store.close();
  const env: NodeJS.ProcessEnv = {
    PATH: bin, HOME: work, TMPDIR: work,
    COHOST_TEST_ENV: "1", COHOST_DATA_DIR: dataDir, COHOST_KEY_FILE: keyFile, CONFIG_DIR: configDir, COHOST_TEST_ROOT: ws,
    REDIS_URL: `redis://${NOTHING}`, VOICE_URL: `http://${NOTHING}`, TTS_URL: `http://${NOTHING}`, OLLAMA_URL: `http://${NOTHING}`,
  };
  return { env, cwd: ws, port, lan };
}

function launch(r: Rig): ChildProcess {
  const [bin, ...args] = CMD;
  const c = spawn(bin!, args, { env: r.env, stdio: "ignore", cwd: r.cwd });
  c.once("error", () => undefined); // a program that cannot be started is reported by `listening`
  running = c;
  return c;
}
/** Resolves once both listeners accept a connection; throws when the server exits first or the deadline passes. */
async function listening(c: ChildProcess, r: Rig, pollMs: number): Promise<void> {
  const deadline = performance.now() + START_DEADLINE_MS;
  for (;;) {
    if (c.pid === undefined) throw new Error(`could not start ${CMD[0]}`);
    if (c.exitCode !== null || c.signalCode !== null) throw new Error(`the server exited ${c.exitCode ?? c.signalCode} during start`);
    if ((await accepts(r.port)) && (await accepts(r.lan))) return;
    if (performance.now() > deadline) throw new Error(`the server did not accept connections on both listeners within ${START_DEADLINE_MS / 1000} s`);
    await sleep(pollMs);
  }
}
async function stop(c: ChildProcess): Promise<void> {
  if (c.pid === undefined || c.exitCode !== null || c.signalCode !== null) return;
  const done = new Promise<void>((r) => c.once("exit", () => r()));
  c.kill("SIGTERM");
  await Promise.race([done, sleep(5000).then(() => { c.kill("SIGKILL"); return done; })]);
}

async function startTime(r: Rig): Promise<number> {
  const t0 = performance.now();
  const c = launch(r);
  try {
    await listening(c, r, 2);
    return performance.now() - t0;
  } finally { await stop(c); }
}

const rssMiB = (pid: number): number => Number(/VmRSS:\s+(\d+) kB/.exec(readFileSync(`/proc/${pid}/status`, "utf8"))![1]) / 1024;

async function residentSet(r: Rig): Promise<number> {
  const c = launch(r);
  try {
    await listening(c, r, 5);
    // The UI's files, as a browser fetches them, and one feed client.
    const base = `http://127.0.0.1:${r.port}`;
    const html = await (await fetch(`${base}/`)).text();
    for (const m of html.matchAll(/(?:src|href)="(\/[^"]+)"/g)) await (await fetch(`${base}${m[1]}`)).arrayBuffer();
    const ws = new WebSocket(`ws://127.0.0.1:${r.port}/ws`, { headers: { origin: base } } as never);
    await new Promise<void>((resolve, reject) => { ws.onopen = () => resolve(); ws.onerror = () => reject(new Error("the /ws client could not connect")); });
    await sleep(SETTLE * 1000);
    const mib = rssMiB(c.pid!);
    ws.close();
    return mib;
  } finally { await stop(c); }
}

/** The recorded Node figures: the rows of the dashboard baseline table of the arrow document, by their label. */
function recorded(): Record<string, { median: number; p95: number }> {
  const doc = readFileSync(join(root, "docs/arrows/dashboard-server.md"), "utf8");
  const out: Record<string, { median: number; p95: number }> = {};
  for (const m of doc.matchAll(/^\s*\| (.+?) \| ([\d.]+) (?:ms|MiB) \| ([\d.]+) (?:ms|MiB) \| \d+ \|$/gm)) out[m[1]!] = { median: Number(m[2]), p95: Number(m[3]) };
  return out;
}

const START = "Process start to both listeners accepting connections";
const RSS = `Resident set after the server has been up ${SETTLE} s with the UI's files fetched and one \`/ws\` client connected`;
async function measure(): Promise<Record<string, { median: number; p95: number; unit: string; n: number }>> {
  const r = await rig();
  const starts: number[] = [];
  for (let i = 0; i < RUNS + 3; i++) starts.push(await startTime(r));
  starts.splice(0, 3);
  const sets: number[] = [];
  for (let i = 0; i < RSS_RUNS; i++) sets.push(await residentSet(r));
  return {
    [START]: { median: pct(starts, 0.5), p95: pct(starts, 0.95), unit: "ms", n: starts.length },
    [RSS]: { median: pct(sets, 0.5), p95: pct(sets, 0.95), unit: "MiB", n: sets.length },
  };
}

let got: Awaited<ReturnType<typeof measure>>;
try { got = await measure(); } catch (err) {
  console.error(`dashboard-bench: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
}
const want = COMPARE ? recorded() : {};
let failed = false;
console.log("figure | median | p95 | runs | recorded median | recorded p95");
for (const [label, g] of Object.entries(got)) {
  const w = want[label];
  if (COMPARE && w === undefined) { console.log(`${label} | none recorded`); failed = true; continue; }
  // A figure is compared as it is printed and recorded, to one decimal place, so a run equal to its row is not over it.
  const shown = (x: number): number => Number(x.toFixed(1));
  const over = w === undefined ? [] : [shown(g.median) > w.median ? "median" : "", shown(g.p95) > w.p95 ? "95th percentile" : ""].filter((x) => x !== "");
  if (over.length > 0) failed = true;
  console.log(`${label} | ${g.median.toFixed(1)} ${g.unit} | ${g.p95.toFixed(1)} ${g.unit} | ${g.n} | ${w?.median ?? "-"} | ${w?.p95 ?? "-"}${over.length > 0 ? `  <-- over the recorded ${over.join(" and ")}` : ""}`);
}
process.exit(failed ? 1 : 0);
