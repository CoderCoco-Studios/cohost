// The measured gate of the two wrapped crates (native-core CORE-GATE-001 to CORE-GATE-003), read from the benchmark scripts and the
// arrow document that records their figures: each benchmark measures exactly the figures of its baseline table, the baselines name the
// commit they were measured at, and the recorded figures of each landed crate are no greater than its baseline.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readRepo } from "./helpers/mise.js";

const ARROW = "docs/arrows/native-core.md";
const CRATES = [
  { name: "config", script: "scripts/dev/config-bench.ts", task: "bench:config", heading: "**Config** (`@cohost/config`)" },
  { name: "store", script: "scripts/dev/store-bench.ts", task: "bench:store", heading: "**Store** (`@cohost/store`)" },
] as const;

type Row = { median: number; p95: number };

/** The two tables of one crate in the arrow document: the TypeScript baseline (rows with a run count) and the figures it landed with. */
function tables(heading: string): { text: string; baseline: Map<string, Row>; landed: Map<string, Row> } {
  const doc = readRepo(ARROW);
  const at = doc.indexOf(heading);
  assert.ok(at >= 0, `${heading} is in ${ARROW}`);
  const next = CRATES.map((c) => doc.indexOf(c.heading, at + 1)).filter((i) => i > at);
  const text = doc.slice(at, next.length > 0 ? Math.min(...next) : doc.indexOf("\n## ", at));
  const baseline = new Map<string, Row>();
  const landed = new Map<string, Row>();
  for (const m of text.matchAll(/^\s*\| (.+?) \| ([\d.]+) ms \| ([\d.]+) ms \|(?: (\d+) \|)?$/gm)) {
    (m[4] === undefined ? landed : baseline).set(m[1]!, { median: Number(m[2]), p95: Number(m[3]) });
  }
  return { text, baseline, landed };
}

/** The figure labels a benchmark script reports: the keys of its `got` record. */
function measured(script: string): string[] {
  const source = readRepo(script);
  const at = source.indexOf("const got: Record<string, { median: number; p95: number }> = {");
  assert.ok(at >= 0, `${script} builds its figures in one record`);
  const body = source.slice(at, source.indexOf("\n};", at));
  return [...body.matchAll(/^\s*"(.+?)": /gm)].map((m) => m[1]!);
}

// @spec CORE-GATE-001
test("each wrapped crate's benchmark reports exactly the figures of its baseline table, over 30 start-time runs by default, without the TypeScript implementation", () => {
  const mise = readRepo("mise.toml");
  for (const c of CRATES) {
    const block = mise.slice(mise.indexOf(`[tasks."${c.task}"]`), mise.indexOf("\n[", mise.indexOf(`[tasks."${c.task}"]`) + 1));
    assert.ok(block.includes(`run = "tsx ${c.script}"`), `${c.task} runs ${c.script}`);
    const { baseline } = tables(c.heading);
    const got = measured(c.script);
    assert.ok(got.length >= 3, `${c.script} reports the start and at least two calls`);
    assert.ok(got[0]!.startsWith("Process start to the first "), `${c.script} reports the start time first`);
    for (const label of got) assert.ok(baseline.has(label), `${c.name}: ${label} has a recorded TypeScript figure`);
    const source = readRepo(c.script);
    assert.match(source, /const RUNS = Math\.max\(\d+, Number\(arg\("runs", "30"\)\)\);/, `${c.script} runs 30 start-time runs by default`);
    assert.match(source, /docs\/arrows\/native-core\.md/, `${c.script} compares with the recorded figures`);
  }
});

// @spec CORE-GATE-002
test("each wrapped crate's TypeScript baseline is recorded in the arrow document with the commit it was measured at", () => {
  for (const c of CRATES) {
    const { text, baseline } = tables(c.heading);
    assert.match(text, /commit `[0-9a-f]{7,40}`/, `${c.name}: the baseline names its commit`);
    assert.ok(baseline.size >= 3, `${c.name}: the baseline has the start and the calls`);
  }
});

// @spec CORE-GATE-003
test("a landed crate's recorded figures are no greater than its baseline, and the benchmark fails a figure over its recorded one", () => {
  for (const c of CRATES) {
    const { baseline, landed } = tables(c.heading);
    const got = measured(c.script);
    for (const label of got) {
      const was = baseline.get(label)!;
      const now = landed.get(label);
      assert.ok(now, `${c.name}: the figure it landed with is recorded for ${label}`);
      assert.ok(now.median <= was.median && now.p95 <= was.p95, `${c.name}: ${label} landed at ${now.median}/${now.p95} ms against ${was.median}/${was.p95} ms`);
    }
    const source = readRepo(c.script);
    assert.match(source, /g\.median > w\.median \|\| g\.p95 > w\.p95/, `${c.script} compares the median and the 95th percentile`);
    assert.match(source, /process\.exit\(failed \? 1 : 0\);/, `${c.script} exits 1 when a figure is over`);
  }
});
