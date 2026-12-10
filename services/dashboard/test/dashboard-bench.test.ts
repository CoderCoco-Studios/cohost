// What `scripts/dev/dashboard-bench.ts` reads from the arrow document and how `--compare` judges a run against it (dashboard-server
// DSRV-GATE-001, DSRV-GATE-002). The script's own run, which starts servers, is not run here.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { over, recorded, rssLabel, START_LABEL } from "../../../scripts/dev/dashboard-bench-record.js";

const doc = readFileSync(fileURLToPath(new URL("../../../docs/arrows/dashboard-server.md", import.meta.url)), "utf8");

// @spec DSRV-GATE-001, DSRV-GATE-002
test("the figures read from the arrow document are the Node server's two rows: one per figure, from the table's Node columns", () => {
  assert.deepEqual(recorded(doc), {
    [START_LABEL]: { median: 192.1, p95: 217.7 },
    [rssLabel(10)]: { median: 115.5, p95: 115.9 },
  });
});

// @spec DSRV-GATE-002
test("a row is read only when it holds a label, four figures and a number of runs, so a table of another shape adds no figure", () => {
  const row = (cells: string[]): string => `  | ${cells.join(" | ")} |\n`;
  const four = row(["Figure", "1.0 ms", "2.0 ms", "30"]);
  const six = row(["Figure", "1.0 ms", "2.0 ms", "3.0 ms", "4.0 ms", "30"]);
  const seven = row(["a | b", "1.0 ms", "2.0 ms", "3.0 ms", "4.0 ms", "30", "x"]);
  assert.deepEqual(recorded(four), {});
  assert.deepEqual(recorded(six), { Figure: { median: 1, p95: 2 } });
  assert.deepEqual(recorded(seven), {});
  assert.deepEqual(recorded(`${four}${six}`), { Figure: { median: 1, p95: 2 } });
});

// @spec DSRV-GATE-002
test("a run is over its row when its median or its 95th percentile, to one decimal place, is greater, and only then", () => {
  const node = { median: 192.1, p95: 217.7 };
  assert.deepEqual(over({ median: 11.4, p95: 12.1 }, node), [], "the binary's figures");
  assert.deepEqual(over({ median: 192.1, p95: 217.7 }, node), [], "equal");
  assert.deepEqual(over({ median: 192.14, p95: 217.74 }, node), [], "equal as printed");
  assert.deepEqual(over({ median: 192.15, p95: 217.7 }, node), ["median"]);
  assert.deepEqual(over({ median: 192.1, p95: 217.8 }, node), ["95th percentile"]);
  assert.deepEqual(over({ median: 300, p95: 400 }, node), ["median", "95th percentile"]);
  const rss = { median: 115.5, p95: 115.9 };
  assert.deepEqual(over({ median: 14.6, p95: 15.0 }, rss), []);
  assert.deepEqual(over({ median: 115.6, p95: 15 }, rss), ["median"]);
});
