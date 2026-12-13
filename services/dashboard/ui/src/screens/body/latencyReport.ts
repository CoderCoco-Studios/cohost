// The latency report's lines (`GET /latency`, DASH-SRV-HTTP-022) read back into its two sections: the fixed-width rows the control
// crate lays out (control-plane CTRL-LAT-005), the no-samples line (CTRL-LAT-008, CTRL-LAT-014), and every other line as text.

/** One stage's row: the fields as the report wrote them (`-` for a stage with no samples). */
export interface LatencyRow { stage: string; samples: string; p50: string; p95: string }

/** One path's section of the report. */
export interface LatencySection {
  rows: LatencyRow[];
  /** The lines that are neither a row nor the header nor the no-samples line: omitted durations, the early-transcript counts. */
  notes: string[];
  /** The `<N>` of the section's no-samples line, when it holds one. */
  none?: number;
}

export interface LatencyReport { speech: LatencySection; vision: LatencySection }

const SPEECH_TITLE = "speech path";
const VISION_TITLE = "vision path";
const NONE = /^latency: no (?:speech|vision)-path samples in the last (\d+) events$/;

/** A line of 30 characters in columns of 9, 5, 8 and 8: a name, then three right-aligned fields. */
function rowOf(line: string): LatencyRow | undefined {
  if (line.length !== 30) return undefined;
  const stage = line.slice(0, 9).trimEnd();
  const fields = [line.slice(9, 14), line.slice(14, 22), line.slice(22, 30)].map((f) => f.trimStart());
  if (stage === "" || stage !== stage.trimStart() || fields.some((f) => f === "" || /\s/.test(f))) return undefined;
  return { stage, samples: fields[0]!, p50: fields[1]!, p95: fields[2]! };
}

const isHeader = (r: LatencyRow) => r.stage === "stage" && r.samples === "n" && r.p50 === "p50" && r.p95 === "p95";

function sectionOf(lines: readonly string[]): LatencySection {
  const s: LatencySection = { rows: [], notes: [] };
  for (const line of lines) {
    const none = NONE.exec(line);
    const row = rowOf(line);
    if (none) s.none = Number(none[1]);
    else if (row) { if (!isHeader(row)) s.rows.push(row); }
    else if (line !== "") s.notes.push(line);
  }
  return s;
}

/**
 * The two sections of the report: the lines from `speech path` up to the empty line, and the lines after `vision path`.
 * `undefined` when the lines do not hold both title lines.
 */
// @spec DASH-BODY-LAB-054
export function parseLatency(lines: readonly string[]): LatencyReport | undefined {
  const s = lines.indexOf(SPEECH_TITLE);
  const v = lines.indexOf(VISION_TITLE);
  if (s < 0 || v < s) return undefined;
  const gap = lines.indexOf("", s);
  const end = gap >= 0 && gap < v ? gap : v;
  return { speech: sectionOf(lines.slice(s + 1, end)), vision: sectionOf(lines.slice(v + 1)) };
}

/** Whether the Events field names a count the route takes: a whole number from 1 to 100000 (DASH-SRV-HTTP-023). */
export const validCount = (text: string): boolean => /^\d{1,6}$/.test(text) && Number(text) >= 1 && Number(text) <= 100000;
