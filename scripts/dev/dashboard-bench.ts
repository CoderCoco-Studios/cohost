// The dashboard server's benchmark (dashboard-server DSRV-GATE-001, DSRV-GATE-002): the time from the process starting to both listeners
// accepting connections, and the resident set once the server has been up `--settle` seconds (default 10) with the UI's files fetched and one
// `/ws` client connected, each as a median and a 95th percentile, over `--runs` launches (default 30) and `--rss-runs` launches (default 10).
// Without `--cmd` it measures the Node dashboard (`node services/dashboard/dist/index.js`); `--cmd "<program> <args>"` measures another build
// (the Rust binary). With `--compare` it reads the recorded Node figures from docs/arrows/dashboard-server.md and exits 1 when a median is
// greater than its recorded figure. The workload: a settings store seeded from `config/`, a control token, the two ports chosen free, no Docker
// and no stack, so the server's stack probe fails as it does on a machine with Docker stopped.
import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { createServer, connect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { openStore } from "../../packages/store/src/index.js";

const root = fileURLToPath(new URL("../../", import.meta.url));
const arg = (k: string, d: string) => { const i = process.argv.indexOf(`--${k}`); return i > 0 ? process.argv[i + 1]! : d; };
const RUNS = Math.max(8, Number(arg("runs", "30")));
const RSS_RUNS = Math.max(3, Number(arg("rss-runs", "10")));
const SETTLE_MS = Number(arg("settle", "10")) * 1000;
const CMD = arg("cmd", `${process.execPath} ${join(root, "services/dashboard/dist/index.js")}`).split(" ");
const COMPARE = process.argv.includes("--compare");
const pct = (a: number[], p: number) => a.toSorted((x, y) => x - y)[Math.min(a.length - 1, Math.floor(p * a.length))]!;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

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

interface Rig { env: NodeJS.ProcessEnv; port: number; lan: number }
async function rig(): Promise<Rig> {
  const work = mkdtempSync(join(tmpdir(), "dashboard-bench-"));
  const dataDir = join(work, "data");
  const keyFile = join(work, "keys", "master.key");
  const [port, lan] = [await freePort(), await freePort()];
  const store = await openStore({ dataDir, keyFile, seedDir: join(root, "config"), notice: quiet, warn: () => undefined });
  store.setToken("token-that-is-long-enough-for-the-dashboard-bench-32");
  for (const [k, v] of [["dashboard.port", port], ["dashboard.lan_port", lan]] as const) if (!store.setKey(k, v).ok) throw new Error(`cannot set ${k}`);
  store.close();
  return { env: { ...process.env, COHOST_TEST_ENV: "1", COHOST_DATA_DIR: dataDir, COHOST_KEY_FILE: keyFile }, port, lan };
}

function launch(r: Rig): ChildProcess {
  const [bin, ...args] = CMD;
  return spawn(bin!, args, { env: r.env, stdio: "ignore", cwd: root });
}
async function stop(c: ChildProcess): Promise<void> {
  if (c.exitCode !== null) return;
  const done = new Promise<void>((r) => c.once("exit", () => r()));
  c.kill("SIGTERM");
  await Promise.race([done, sleep(5000).then(() => { c.kill("SIGKILL"); return done; })]);
}

async function startTime(r: Rig): Promise<number> {
  const t0 = performance.now();
  const c = launch(r);
  try {
    for (;;) {
      if (c.exitCode !== null) throw new Error(`the server exited ${c.exitCode} during start`);
      if ((await accepts(r.port)) && (await accepts(r.lan))) return performance.now() - t0;
      await sleep(2);
    }
  } finally { await stop(c); }
}

const rssMiB = (pid: number): number => Number(/VmRSS:\s+(\d+) kB/.exec(readFileSync(`/proc/${pid}/status`, "utf8"))![1]) / 1024;

async function residentSet(r: Rig): Promise<number> {
  const c = launch(r);
  try {
    for (;;) {
      if (c.exitCode !== null) throw new Error(`the server exited ${c.exitCode} during start`);
      if ((await accepts(r.port)) && (await accepts(r.lan))) break;
      await sleep(5);
    }
    // The UI's files, as a browser fetches them, and one feed client.
    const base = `http://127.0.0.1:${r.port}`;
    const html = await (await fetch(`${base}/`)).text();
    for (const m of html.matchAll(/(?:src|href)="(\/[^"]+)"/g)) await (await fetch(`${base}${m[1]}`)).arrayBuffer();
    const ws = new WebSocket(`ws://127.0.0.1:${r.port}/ws`, { headers: { origin: base } } as never);
    await new Promise<void>((resolve, reject) => { ws.onopen = () => resolve(); ws.onerror = () => reject(new Error("the /ws client could not connect")); });
    await sleep(SETTLE_MS);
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
const RSS = "Resident set after the server has been up 10 s with the UI's files fetched and one `/ws` client connected";
const starts: number[] = [];
const r = await rig();
for (let i = 0; i < RUNS + 3; i++) starts.push(await startTime(r));
starts.splice(0, 3);
const sets: number[] = [];
for (let i = 0; i < RSS_RUNS; i++) sets.push(await residentSet(r));

const got: Record<string, { median: number; p95: number; unit: string; n: number }> = {
  [START]: { median: pct(starts, 0.5), p95: pct(starts, 0.95), unit: "ms", n: starts.length },
  [RSS]: { median: pct(sets, 0.5), p95: pct(sets, 0.95), unit: "MiB", n: sets.length },
};
const want = COMPARE ? recorded() : {};
let failed = false;
console.log("figure | median | p95 | runs | recorded median | recorded p95");
for (const [label, g] of Object.entries(got)) {
  const w = want[label];
  if (COMPARE && w === undefined) { console.log(`${label} | none recorded`); failed = true; continue; }
  const over = w !== undefined && g.median > w.median;
  if (over) failed = true;
  console.log(`${label} | ${g.median.toFixed(1)} ${g.unit} | ${g.p95.toFixed(1)} ${g.unit} | ${g.n} | ${w?.median ?? "-"} | ${w?.p95 ?? "-"}${over ? "  <-- over the recorded median" : ""}`);
}
process.exit(failed ? 1 : 0);
