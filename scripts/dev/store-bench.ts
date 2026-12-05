// The store crate's benchmark (native-core CORE-GATE-001): the time from a Node process starting to its first `config()` returning on an
// existing store (importing `@cohost/store`), and the latency of `config()`, `setKey` (one write transaction), `stackRead()` and a
// credentials message in process, each as a median and a 95th percentile, compared with the figures of the TypeScript implementation recorded
// in docs/arrows/native-core.md (CORE-GATE-002). It exits 1 when a median or a 95th percentile is greater than its recorded figure
// (CORE-GATE-003). `--runs <n>` sets the start-time runs (default 30). `--index <file>` benchmarks another build of the package (how the
// TypeScript baseline was measured); with it nothing is compared.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const arg = (k: string, d: string) => { const i = process.argv.indexOf(`--${k}`); return i > 0 ? process.argv[i + 1]! : d; };
const RUNS = Math.max(8, Number(arg("runs", "30")));
const INDEX = pathToFileURL(arg("index", join(root, "packages/store/dist/index.js"))).href;
const COMPARE = !process.argv.includes("--index");
const pct = (a: number[], p: number) => a.toSorted((x, y) => x - y)[Math.min(a.length - 1, Math.floor(p * a.length))]!;

process.env.COHOST_TEST_ENV = "1";
const work = mkdtempSync(join(tmpdir(), "store-bench-"));
const dataDir = join(work, "data");
const keyFile = join(work, "keys", "master.key");
process.env.COHOST_KEY_FILE = keyFile;
const quiet = { isTTY: false, write: () => undefined, warn: () => undefined };
const opts = { dataDir, keyFile, seedDir: join(root, "config"), notice: quiet, warn: () => undefined };

/** The recorded TypeScript figures: the rows of the store baseline table of the arrow document, by their label. */
function recorded(): Record<string, { median: number; p95: number }> {
  const doc = readFileSync(join(root, "docs/arrows/native-core.md"), "utf8");
  const out: Record<string, { median: number; p95: number }> = {};
  for (const m of doc.matchAll(/^\s*\| (.+?) \| ([\d.]+) ms \| ([\d.]+) ms \| \d+ \|$/gm)) out[m[1]!] = { median: Number(m[2]), p95: Number(m[3]) };
  return out;
}

function bench(fn: () => void, n = 200): { median: number; p95: number } {
  for (let i = 0; i < 20; i++) fn();
  const t: number[] = [];
  for (let i = 0; i < n; i++) { const s = performance.now(); fn(); t.push(performance.now() - s); }
  return { median: pct(t, 0.5), p95: pct(t, 0.95) };
}

const mod = (await import(INDEX)) as typeof import("../../packages/store/src/index.js");
const store = await mod.openStore(opts);
store.setToken("token-that-is-long-enough-for-the-store-bench-32");
store.write({ secrets: { "chat.youtube.api_key": "yt-key" } });
let flip = 0;

const child = `const { openStore } = await import(${JSON.stringify(INDEX)}); const s = await openStore(${JSON.stringify({ dataDir, keyFile })}); s.config(); s.close();`;
const startTimes: number[] = [];
for (let i = 0; i < RUNS + 5; i++) {
  const s = performance.now();
  const r = spawnSync(process.execPath, ["--input-type=module", "-e", child], { stdio: "ignore", env: process.env });
  if (r.status !== 0) throw new Error("the start-time child failed");
  startTimes.push(performance.now() - s);
}
startTimes.splice(0, 5);

const got: Record<string, { median: number; p95: number }> = {
  "Process start to the first `config()` on an existing store returning, importing `@cohost/store`": { median: pct(startTimes, 0.5), p95: pct(startTimes, 0.95) },
  "`config()` in process": bench(() => { store.config(); }),
  "`setKey` of one setting, in process": bench(() => { if (!store.setKey("logging.level", flip++ % 2 === 0 ? "debug" : "info").ok) throw new Error("the write was refused"); }),
  "`stackRead()` in process": bench(() => { store.stackRead(); }),
  "`credentialsMessage` of the chat unit, in process": bench(() => { if (mod.credentialsMessage(store, "chat") === undefined) throw new Error("no message"); }),
};
store.close();

const want = COMPARE ? recorded() : {};
let failed = false;
console.log("figure | median ms | p95 ms | recorded median | recorded p95");
for (const [label, g] of Object.entries(got)) {
  const w = want[label];
  if (COMPARE && w === undefined) { console.log(`${label} | ${g.median.toFixed(3)} | ${g.p95.toFixed(3)} | none recorded`); failed = true; continue; }
  const over = w !== undefined && (g.median > w.median || g.p95 > w.p95);
  if (over) failed = true;
  console.log(`${label} | ${g.median.toFixed(3)} | ${g.p95.toFixed(3)} | ${w?.median ?? "-"} | ${w?.p95 ?? "-"}${over ? "  <-- over the recorded figure" : ""}`);
}
process.exit(failed ? 1 : 0);
