// What the dashboard benchmark (`dashboard-bench.ts`, dashboard-server DSRV-GATE-001, DSRV-GATE-002) reads from the arrow document and how it
// judges a figure against it, apart from the script's own run so that a test can hold both.

/** The label of the start-time figure in the arrow document's measurement table. */
export const START_LABEL = "Process start to both listeners accepting connections";

/** The label of the resident-set figure after `settle` seconds. */
export const rssLabel = (settle: number): string => `Resident set after the server has been up ${settle} s with the UI's files fetched and one \`/ws\` client connected`;

export interface Figure { median: number; p95: number }

/**
 * The recorded Node figures: the rows of the measurement table of the arrow document, by their label. A row is a label of one cell
 * and then exactly five more, the Node server's median and 95th percentile, the binary's median and 95th percentile, and the number of runs,
 * each figure with its unit (`ms` or `MiB`); the Node server's two are the baseline. A row of any other number of cells is not read.
 */
export function recorded(doc: string): Record<string, Figure> {
  const out: Record<string, Figure> = {};
  const figure = String.raw`([\d.]+) (?:ms|MiB)`;
  const row = new RegExp(String.raw`^\s*\| ([^|]+?) \| ${figure} \| ${figure} \| ${figure} \| ${figure} \| \d+ \|$`, "gm");
  for (const m of doc.matchAll(row)) out[m[1]!] = { median: Number(m[2]), p95: Number(m[3]) };
  return out;
}

/** A figure as it is printed and recorded, to one decimal place, so that a run equal to its row is not over it. */
const shown = (x: number): number => Number(x.toFixed(1));

/** Which of a run's median and 95th percentile are greater than the recorded ones, compared as printed: `[]` when neither is. */
export function over(got: Figure, want: Figure): string[] {
  return [shown(got.median) > want.median ? "median" : "", shown(got.p95) > want.p95 ? "95th percentile" : ""].filter((x) => x !== "");
}
