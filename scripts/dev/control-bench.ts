// The control crate's benchmark (native-core CORE-GATE-001), each figure as a median and a 95th percentile. Two figures gate: the time from
// a Node process starting to its first Compose observe command being built (importing `@cohost/control`), and the read-and-report path of
// `cohostctl latency` in process (`executeCli(["latency", "--count", "5000"])` against a stream of 5000 events the script seeds in Redis under
// a key prefix of its own and deletes when it ends). It exits 1 when a median or a 95th percentile of either is greater than the figure of
// the TypeScript implementation recorded in the control table of docs/arrows/native-core.md (CORE-GATE-002, CORE-GATE-003). Four more are
// printed beside their recorded figures and never fail the script: the observe-scope command builder, the optional-services derivation, one
// poll of the health tracker (twenty services' heartbeats ingested, one snapshot) and the unit descriptors, each tens of microseconds in
// process, where the noise between two runs is larger than the figure. Redis must be reachable at `REDIS_URL` (default
// `redis://127.0.0.1:6379`); without it the script exits 1 before it measures anything. `--runs <n>` sets the start-time runs (default 30,
// the least CORE-GATE-001 allows). `--index <file>` benchmarks another build of the package; with it nothing is compared.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseConfigText, urls } from "../../packages/config/src/index.js";

const root = fileURLToPath(new URL("../../", import.meta.url));
const arg = (k: string, d: string) => { const i = process.argv.indexOf(`--${k}`); return i > 0 ? process.argv[i + 1] ?? "" : d; };
/** The least number of runs a figure is taken over (CORE-GATE-001). */
const MIN_RUNS = 30;
const RUNS = Number(arg("runs", String(MIN_RUNS)));
if (!Number.isInteger(RUNS) || RUNS < MIN_RUNS) {
  console.error(`control-bench: --runs takes a whole number of at least ${MIN_RUNS} (CORE-GATE-001), not "${arg("runs", "")}"`);
  process.exit(2);
}
const INDEX = pathToFileURL(arg("index", join(root, "packages/control/dist/index.js"))).href;
const COMPARE = !process.argv.includes("--index");
const REDIS = urls.redis();
const PREFIX = `cohost-bench-control-${process.pid}`;
const COUNT = 5000;
const pct = (a: number[], p: number) => a.toSorted((x, y) => x - y)[Math.min(a.length - 1, Math.floor(p * a.length))]!;
type Figure = { median: number; p95: number };

/** The recorded TypeScript figures: the rows of the first table under the **Control** heading of the arrow document, by their label. */
function recorded(): Record<string, Figure> {
  const doc = readFileSync(join(root, "docs/arrows/native-core.md"), "utf8");
  const lines = doc.slice(doc.indexOf("**Control**")).split("\n");
  const first = lines.findIndex((l) => l.trimStart().startsWith("|"));
  const out: Record<string, Figure> = {};
  for (let i = Math.max(first, 0); i < lines.length && lines[i]!.trimStart().startsWith("|"); i++) {
    const m = /^\s*\| (.+?) \| ([\d.]+) ms \| ([\d.]+) ms \| \d+ \|$/.exec(lines[i]!);
    if (m) out[m[1]!] = { median: Number(m[2]), p95: Number(m[3]) };
  }
  return out;
}

function bench(fn: () => void, n = 200): Figure {
  for (let i = 0; i < 20; i++) fn();
  const t: number[] = [];
  for (let i = 0; i < n; i++) { const s = performance.now(); fn(); t.push(performance.now() - s); }
  return { median: pct(t, 0.5), p95: pct(t, 0.95) };
}
async function benchAsync(fn: () => Promise<unknown>, n = 200, warm = 20): Promise<Figure> {
  for (let i = 0; i < warm; i++) await fn();
  const t: number[] = [];
  for (let i = 0; i < n; i++) { const s = performance.now(); await fn(); t.push(performance.now() - s); }
  return { median: pct(t, 0.5), p95: pct(t, 0.95) };
}

type Mod = typeof import("../../packages/control/src/index.js");
const mod = (await import(INDEX)) as Mod;
// The bus package and the Redis client, as the control package resolves them.
const need = createRequire(new URL("../../packages/control/package.json", import.meta.url));
const { Bus } = (await import(pathToFileURL(need.resolve("@cohost/bus")).href)) as typeof import("../../packages/bus/src/index.js");
const { Redis: RedisClient } = createRequire(new URL("../../packages/bus/package.json", import.meta.url))("ioredis") as typeof import("ioredis");

/**
 * The read-and-report path of `cohostctl latency`: the command as `executeCli` runs it in process (open the bus, read the last `count`
 * events, build the report, close the bus), its printed lines returned. This is the one place that says how the command is pointed at the
 * seeded stream: here a `Bus` on the script's prefix, and the Redis URL with that prefix once the entry point takes a URL (CORE-BND-013).
 */
async function latencyOverRedis(count: number): Promise<string[]> {
  const lines: string[] = [];
  const errors: string[] = [];
  const code = await mod.executeCli(["latency", "--count", String(count)], {
    openBus: () => new Bus("cohostctl", undefined, REDIS, { failFast: true, streamPrefix: PREFIX }),
    out: (l) => lines.push(l),
    err: (l) => errors.push(l),
  });
  if (code !== 0) throw new Error(`cohostctl latency failed: ${errors.join("; ")}`);
  return lines;
}

/** Seeds `<prefix>:events` in the bus's entry format: 1000 speech lines of a brain.say, a voice.utterance and a voice.playing, and filler. */
async function seed(redis: InstanceType<typeof RedisClient>): Promise<void> {
  const T = 1_700_000_000_000;
  const pipe = redis.pipeline();
  const add = (type: string, ts: number, source: string, data: unknown) => pipe.xadd(`${PREFIX}:events`, "*", "type", type, "ts", String(ts), "source", source, "data", JSON.stringify(data));
  for (let i = 0; i < COUNT / 5; i++) {
    const t0 = T + i * 10_000;
    const id = `l${i}`;
    add("brain.say", t0 + 2_450, "brain", { id, text: "hi", emotion: "happy", timing: { audioEndedAt: t0, closedAt: t0 + 300, heardAt: t0 + 400, focusedAt: t0 + 1_000, llmStartedAt: t0 + 1_100, llmEndedAt: t0 + 2_100, criticEndedAt: t0 + 2_400 } });
    add("voice.utterance", t0 + 2_950, "voice", { id, seq: 0 });
    add("voice.playing", t0 + 3_000, "voice", { id, seq: 0, sink: "discord" });
    add("chat.message", t0 + 4_000, "chat", { text: "x" });
    add("chat.message", t0 + 5_000, "chat", { text: "y" });
  }
  for (const [e] of (await pipe.exec()) ?? []) if (e) throw e;
}

async function measure(): Promise<Record<string, Figure>> {
  const exec = (() => { throw new Error("the benchmark runs no command"); }) as never;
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

  const builder = new mod.ComposeBuilder({ exec, cwd: root, env: { PATH: "/usr/bin" }, onPath: () => true, observeRead: async () => ({ ...mod.STACK_DEFAULTS, gpu: "off" as const }) });
  const parsed = parseConfigText(readFileSync(join(root, "config/config.example.yaml"), "utf8")) as { config: never };
  const stackRead = { config: parsed.config, credentials: [] as string[] };

  // Twenty service ids of the script's own, so the tracker's workload does not follow the manifest.
  const ids = Array.from({ length: 20 }, (_, i) => `svc-${String(i + 1).padStart(2, "0")}`);
  const tracker = new mod.HealthTracker({ known: ids });
  let tick = 0;
  const heartbeats = ids.map((service) => ({ service, instance: `${service}-1`, pid: 42, version: "1.0.0", startedAt: 1_000, state: "ready" as const, deps: { redis: "ok" as const }, mode: "run", intervalMs: 5_000 }));

  const report = await latencyOverRedis(COUNT);
  if (!report.some((l) => /\b1000\b/.test(l)) || report.some((l) => l.includes("no speech-path samples"))) throw new Error(`the latency report did not count the 1000 seeded speech lines:\n${report.join("\n")}`);

  return {
    [START]: { median: pct(startTimes, 0.5), p95: pct(startTimes, 0.95) },
    [LATENCY]: await benchAsync(() => latencyOverRedis(COUNT), 50, 10),
    "`ComposeBuilder.observe` in process": await benchAsync(async () => { const c = await builder.observe(["ps"]); if (!c.ok) throw new Error(c.detail); }),
    "`deriveOptionalServices` on the example configuration, in process": bench(() => { if (mod.deriveOptionalServices(stackRead as never).length === 0) throw new Error("no derivation"); }),
    "`HealthTracker` ingest of 20 services and one snapshot, in process": bench(() => { tick++; for (const h of heartbeats) tracker.ingest({ ...h, startedAt: 1_000 + (tick % 2) }); if (tracker.snapshot().length !== ids.length) throw new Error("the snapshot does not hold the 20 services"); }),
    "`unitDescriptors()` in process": bench(() => { if (mod.unitDescriptors().length === 0) throw new Error("no units"); }),
  };
}

const START = "Process start to the first Compose observe command built, importing `@cohost/control`";
const LATENCY = "`cohostctl latency` over 5000 events read from Redis, in process";
/** The figures that gate (CORE-GATE-003); the others are reported only. */
const GATED = new Set([START, LATENCY]);

const redis = new RedisClient(REDIS, { lazyConnect: true, maxRetriesPerRequest: 0, retryStrategy: () => null });
redis.on("error", () => undefined);
const shown = (() => { try { const u = new URL(REDIS); u.username = ""; u.password = ""; return u.toString(); } catch { return "REDIS_URL"; } })();
try {
  await redis.connect();
} catch (e) {
  console.error(`control-bench: cannot reach Redis at ${shown} (${(e as Error).message}); the gated \`cohostctl latency\` figure reads its events from Redis. Start one (redis-server) or set REDIS_URL.`);
  process.exit(1);
}
const cleanup = async (): Promise<void> => {
  const keys = await redis.keys(`${PREFIX}:*`);
  if (keys.length) await redis.del(...keys);
  redis.disconnect();
};
for (const sig of ["SIGINT", "SIGTERM"] as const) process.once(sig, () => { void cleanup().finally(() => process.exit(130)); });

let got: Record<string, Figure>;
try {
  await seed(redis);
  got = await measure();
} finally {
  await cleanup();
}

const want = COMPARE ? recorded() : {};
let failed = false;
console.log("figure | median ms | p95 ms | recorded median | recorded p95");
for (const [label, g] of Object.entries(got)) {
  const w = want[label];
  if (COMPARE && w === undefined) { console.log(`${label} | ${g.median.toFixed(3)} | ${g.p95.toFixed(3)} | none recorded`); failed = true; continue; }
  const over = w !== undefined && (g.median > w.median || g.p95 > w.p95);
  const gated = GATED.has(label);
  if (over && gated) failed = true;
  console.log(`${label} | ${g.median.toFixed(3)} | ${g.p95.toFixed(3)} | ${w?.median ?? "-"} | ${w?.p95 ?? "-"}${over ? (gated ? "  <-- over the recorded figure" : "  (over; reported only)") : ""}`);
}
process.exit(failed ? 1 : 0);
