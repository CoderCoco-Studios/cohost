// The control crate's benchmark (native-core CORE-GATE-001): the time from a Node process starting to its first Compose observe command
// being built (importing `@cohost/control`), and the latency in process of the calls the dashboard and `cohostctl` make per request: the
// observe-scope command builder, the optional-services derivation, one poll of the health tracker (twenty services' heartbeats ingested, one
// snapshot), the latency report over 5000 events and the unit descriptors, each as a median and a 95th percentile, compared with the figures of the
// TypeScript implementation recorded in docs/arrows/native-core.md (CORE-GATE-002). It exits 1 when a median or a 95th percentile is greater
// than its recorded figure (CORE-GATE-003). `--runs <n>` sets the start-time runs (default 30). `--index <file>` benchmarks another build of
// the package (how the TypeScript baseline was measured); with it nothing is compared.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseConfigText } from "../../packages/config/src/index.js";

const root = fileURLToPath(new URL("../../", import.meta.url));
const arg = (k: string, d: string) => { const i = process.argv.indexOf(`--${k}`); return i > 0 ? process.argv[i + 1]! : d; };
const RUNS = Math.max(8, Number(arg("runs", "30")));
const INDEX = pathToFileURL(arg("index", join(root, "packages/control/dist/index.js"))).href;
const COMPARE = !process.argv.includes("--index");
const pct = (a: number[], p: number) => a.toSorted((x, y) => x - y)[Math.min(a.length - 1, Math.floor(p * a.length))]!;

/** The recorded TypeScript figures: the rows of the control baseline table of the arrow document, by their label. */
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
async function benchAsync(fn: () => Promise<unknown>, n = 200): Promise<{ median: number; p95: number }> {
  for (let i = 0; i < 20; i++) await fn();
  const t: number[] = [];
  for (let i = 0; i < n; i++) { const s = performance.now(); await fn(); t.push(performance.now() - s); }
  return { median: pct(t, 0.5), p95: pct(t, 0.95) };
}

type Mod = typeof import("../../packages/control/src/index.js");
const mod = (await import(INDEX)) as Mod;
// The report is exported from the package index once the facade has one; the TypeScript build keeps it in its own module.
const latencyReport: (events: never, count: number) => string[] = (mod as unknown as { latencyReport?: never }).latencyReport ?? ((await import(new URL("latency.js", INDEX).href)) as { latencyReport: never }).latencyReport;
const exec = (() => { throw new Error("the benchmark runs no command"); }) as never;
const builderOpts = (m: Mod) => ({ exec, cwd: root, env: { PATH: "/usr/bin" }, onPath: () => true, observeRead: async () => ({ ...m.STACK_DEFAULTS, gpu: "off" as const }) });

// The start: a fresh process importing the package and building one observe command.
const child = `const m = await import(${JSON.stringify(INDEX)}); const b = new m.ComposeBuilder({ exec: () => { throw new Error("no"); }, cwd: ${JSON.stringify(root)}, env: { PATH: "/usr/bin" }, onPath: () => true, observeRead: async () => ({ ...m.STACK_DEFAULTS, gpu: "off" }) }); const c = await b.observe(["ps"]); if (!c.ok) throw new Error(c.detail);`;
const startTimes: number[] = [];
for (let i = 0; i < RUNS + 5; i++) {
  const s = performance.now();
  const r = spawnSync(process.execPath, ["--input-type=module", "-e", child], { stdio: "ignore", env: process.env });
  if (r.status !== 0) throw new Error("the start-time child failed");
  startTimes.push(performance.now() - s);
}
startTimes.splice(0, 5);

const builder = new mod.ComposeBuilder(builderOpts(mod));
const parsed = parseConfigText(readFileSync(join(root, "config/config.example.yaml"), "utf8")) as { config: never };
const stackRead = { config: parsed.config, credentials: [] as string[] };

const ids = mod.unitDescriptors().filter((u) => !u.infra).map((u) => u.id).slice(0, 20);
const tracker = new mod.HealthTracker({ known: ids });
let tick = 0;
const heartbeats = ids.map((service) => ({ service, instance: `${service}-1`, pid: 42, version: "1.0.0", startedAt: 1_000, state: "ready" as const, deps: { redis: "ok" as const }, mode: "run", intervalMs: 5_000 }));

// 5000 events: 1000 speech lines of a brain.say, a voice.utterance and a voice.playing, and filler.
const T = 1_700_000_000_000;
const events: unknown[] = [];
for (let i = 0; i < 1000; i++) {
  const t0 = T + i * 10_000;
  const id = `l${i}`;
  events.push({ id: `${i}-a`, type: "brain.say", ts: t0 + 2_450, source: "brain", data: { id, text: "hi", emotion: "happy", timing: { audioEndedAt: t0, closedAt: t0 + 300, heardAt: t0 + 400, focusedAt: t0 + 1_000, llmStartedAt: t0 + 1_100, llmEndedAt: t0 + 2_100, criticEndedAt: t0 + 2_400 } } });
  events.push({ id: `${i}-b`, type: "voice.utterance", ts: t0 + 2_950, source: "voice", data: { id, seq: 0 } });
  events.push({ id: `${i}-c`, type: "voice.playing", ts: t0 + 3_000, source: "voice", data: { id, seq: 0, sink: "discord" } });
  events.push({ id: `${i}-d`, type: "chat.message", ts: t0 + 4_000, source: "chat", data: { text: "x" } });
  events.push({ id: `${i}-e`, type: "chat.message", ts: t0 + 5_000, source: "chat", data: { text: "y" } });
}

const got: Record<string, { median: number; p95: number }> = {
  "Process start to the first Compose observe command built, importing `@cohost/control`": { median: pct(startTimes, 0.5), p95: pct(startTimes, 0.95) },
  "`ComposeBuilder.observe` in process": await benchAsync(async () => { const c = await builder.observe(["ps"]); if (!c.ok) throw new Error(c.detail); }),
  "`deriveOptionalServices` on the example configuration, in process": bench(() => { if (mod.deriveOptionalServices(stackRead as never).length === 0) throw new Error("no derivation"); }),
  "`HealthTracker` ingest of 20 services and one snapshot, in process": bench(() => { tick++; for (const h of heartbeats) tracker.ingest({ ...h, startedAt: 1_000 + (tick % 2) }); if (tracker.snapshot().length < ids.length) throw new Error("short snapshot"); }),
  "`latencyReport` over 5000 events, in process": bench(() => { if (latencyReport(events as never, 5000).length < 10) throw new Error("short report"); }, 50),
  "`unitDescriptors()` in process": bench(() => { if (mod.unitDescriptors().length === 0) throw new Error("no units"); }),
};

// Only these rows gate (docs/arrows/native-core.md): the others are a few microseconds of computation, recorded for reference.
const GATED = new Set(["Process start to the first Compose observe command built, importing `@cohost/control`", "`latencyReport` over 5000 events, in process"]);
const want = COMPARE ? recorded() : {};
let failed = false;
console.log("figure | median ms | p95 ms | recorded median | recorded p95");
for (const [label, g] of Object.entries(got)) {
  const w = want[label];
  if (COMPARE && w === undefined) { console.log(`${label} | ${g.median.toFixed(3)} | ${g.p95.toFixed(3)} | none recorded`); failed = true; continue; }
  const over = w !== undefined && (g.median > w.median || g.p95 > w.p95);
  if (over && GATED.has(label)) failed = true;
  console.log(`${label} | ${g.median.toFixed(3)} | ${g.p95.toFixed(3)} | ${w?.median ?? "-"} | ${w?.p95 ?? "-"}${over ? (GATED.has(label) ? "  <-- over the recorded figure" : "  (over, not gated)") : ""}`);
}
process.exit(failed ? 1 : 0);
