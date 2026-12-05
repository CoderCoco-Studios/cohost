// The config crate's benchmark (native-core CORE-GATE-001): the time from a Node process starting to its first `loadConfig` returning
// (importing `@cohost/config`), and the latency of `loadConfig` and `parseConfigText` in process, each as a median and a 95th percentile,
// compared with the figures of the TypeScript implementation recorded in docs/arrows/native-core.md (CORE-GATE-002). It exits 1 when
// a median or a 95th percentile is greater than its recorded figure (CORE-GATE-003). `--runs <n>` sets the start-time runs (default 30).
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { SECTION_PATHS, loadConfig, parseConfigText, parseYaml } from "../../packages/config/src/index.js";

const root = fileURLToPath(new URL("../../", import.meta.url));
const arg = (k: string, d: string) => { const i = process.argv.indexOf(`--${k}`); return i > 0 ? process.argv[i + 1]! : d; };
const RUNS = Math.max(8, Number(arg("runs", "30")));
const pct = (a: number[], p: number) => a.toSorted((x, y) => x - y)[Math.min(a.length - 1, Math.floor(p * a.length))]!;

const text = readFileSync(join(root, "config/config.example.yaml"), "utf8");
const example = parseYaml(text) as Record<string, unknown>;
const getIn = (o: unknown, segs: string[]): unknown => segs.reduce<unknown>((x, k) => (x && typeof x === "object" ? (x as Record<string, unknown>)[k] : undefined), o);
const sections: Record<string, unknown> = {};
for (const p of SECTION_PATHS) sections[p] = getIn(example, p.split(".")) ?? null;
const dir = mkdtempSync(join(tmpdir(), "config-bench-"));
mkdirSync(dir, { recursive: true });
writeFileSync(join(dir, "settings.json"), JSON.stringify({ format: 1, unit: "dashboard", revision: 1, sections, documents: {} }));

/** The recorded TypeScript figures: the rows of the baseline table of the arrow document, by their label. */
function recorded(): Record<string, { median: number; p95: number }> {
  const doc = readFileSync(join(root, "docs/arrows/native-core.md"), "utf8");
  const out: Record<string, { median: number; p95: number }> = {};
  for (const m of doc.matchAll(/^\s*\| (.+?) \| ([\d.]+) ms \| ([\d.]+) ms \| \d+ \|$/gm)) out[m[1]!] = { median: Number(m[2]), p95: Number(m[3]) };
  return out;
}

function bench(fn: () => void, n = 300): { median: number; p95: number } {
  for (let i = 0; i < 30; i++) fn();
  const t: number[] = [];
  for (let i = 0; i < n; i++) { const s = performance.now(); fn(); t.push(performance.now() - s); }
  return { median: pct(t, 0.5), p95: pct(t, 0.95) };
}

const entry = pathToFileURL(join(root, "packages/config/dist/index.js")).href;
const child = `const { loadConfig } = await import(${JSON.stringify(entry)}); loadConfig({ dir: ${JSON.stringify(dir)} });`;
const startTimes: number[] = [];
for (let i = 0; i < RUNS + 5; i++) {
  const s = performance.now();
  const r = spawnSync(process.execPath, ["--input-type=module", "-e", child], { stdio: "ignore" });
  if (r.status !== 0) throw new Error("the start-time child failed");
  startTimes.push(performance.now() - s);
}
startTimes.splice(0, 5);

const got: Record<string, { median: number; p95: number }> = {
  "Process start to the first `loadConfig` returning, importing `@cohost/config`": { median: pct(startTimes, 0.5), p95: pct(startTimes, 0.95) },
  "`loadConfig` with `force`, in process": bench(() => loadConfig({ dir, force: true })),
  "`parseConfigText` on the example file, in process": bench(() => { if (!parseConfigText(text).ok) throw new Error("the example does not parse"); }),
};

const want = recorded();
let failed = false;
console.log("figure | median ms | p95 ms | recorded median | recorded p95");
for (const [label, g] of Object.entries(got)) {
  const w = want[label];
  const over = w !== undefined && (g.median > w.median || g.p95 > w.p95);
  if (over || w === undefined) failed = true;
  console.log(`${label} | ${g.median.toFixed(3)} | ${g.p95.toFixed(3)} | ${w?.median ?? "none recorded"} | ${w?.p95 ?? "none recorded"}${over ? "  <- over the recorded figure" : ""}`);
}
process.exit(failed ? 1 : 0);
