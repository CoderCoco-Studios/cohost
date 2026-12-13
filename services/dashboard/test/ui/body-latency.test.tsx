// The Spine lab's Latency section (design: The Body page, Labs, Spine): the per-stage report of `GET /latency`, laid out as two
// tables, read when the lab opens and on Refresh.
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { act, screen, userEvent, within, type TestApp } from "./helpers/render";
import { boot, inLab, section, settle } from "./body-fixture";
import { parseLatency } from "../../ui/src/screens/body/latencyReport";

const SPEECH = [
  "speech path",
  "stage        n     p50     p95",
  "endpoint     0       -       -",
  "stt          2     400     450",
  "total        2    3000    3100",
  "think        0       -       -",
  "omitted (negative duration): say 1",
  "early transcripts: 3 published, 1 retracted, 1 reused as the final, 0 replies released from a prepared think, 0 interjections spoken, 0 still running at the close",
  "early stt    3     120     180",
];
const VISION = ["vision path", "stage        n     p50     p95", "describe     1    2000    2000", "total        1    5000    5000"];
const NO_SPEECH = ["speech path", "latency: no speech-path samples in the last 5000 events"];
const NO_VISION = ["vision path", "latency: no vision-path samples in the last 5000 events"];
const report = (speech: string[], vision: string[], count = 5000) => ({ json: { count, lines: [...speech, "", ...vision] } });
const latency = () => section("Latency");
const open = async (setup: (a: TestApp) => void) => { const r = boot("#body/spine", setup); inLab("Spine"); await settle(); return r; };
const cells = (table: HTMLElement) => within(table).getAllByRole("row").map((r) => [...r.querySelectorAll("th,td")].map((c) => c.textContent ?? ""));

// @spec DASH-BODY-LAB-054
test("parseLatency splits the lines into the two sections, their rows and their other lines", () => {
  const p = parseLatency([...SPEECH, "", ...VISION]);
  assert.ok(p);
  assert.deepEqual(p.speech.rows.map((r) => r.stage), ["endpoint", "stt", "total", "think", "early stt"]);
  assert.deepEqual(p.speech.rows[1], { stage: "stt", samples: "2", p50: "400", p95: "450" });
  assert.deepEqual(p.speech.rows[0], { stage: "endpoint", samples: "0", p50: "-", p95: "-" });
  assert.equal(p.speech.notes.length, 2);
  assert.match(p.speech.notes[0]!, /^omitted/);
  assert.equal(p.speech.none, undefined);
  assert.deepEqual(p.vision.rows.map((r) => r.stage), ["describe", "total"]);
  assert.equal(parseLatency([...NO_SPEECH, "", ...NO_VISION])?.speech.none, 5000);
  assert.equal(parseLatency(["something else"]), undefined, "no title lines");
  assert.equal(parseLatency(["speech path", "x"]), undefined, "one title line only");
});

// @spec DASH-BODY-LAB-053, DASH-BODY-LAB-054
test("the Latency section reads GET /latency when the lab opens and lays the report out as two tables", async () => {
  const { app } = await open((a) => a.fetch.on("GET /latency", report(SPEECH, VISION)));
  assert.deepEqual(app.fetch.calls.filter((c) => c.path.startsWith("/latency")).map((c) => c.path), ["/latency?count=5000"]);
  const speech = within(latency()).getByRole("table", { name: "Speech path" });
  const vision = within(latency()).getByRole("table", { name: "Vision path" });
  const rows = cells(speech);
  assert.deepEqual(rows[0], ["Stage", "Samples", "p50 (ms)", "p95 (ms)"]);
  assert.deepEqual(rows[2], ["stt", "2", "400", "450"]);
  assert.deepEqual(rows.at(-1), ["early stt", "3", "120", "180"], "the early stt row is a row of the speech table");
  assert.equal(rows.length, 6);
  // A stage with no samples shows a dash whose accessible text is `no samples`.
  const none = within(speech).getAllByText("no samples");
  assert.equal(none.length, 4);
  assert.deepEqual(cells(vision).slice(1), [["describe", "1", "2000", "2000"], ["total", "1", "5000", "5000"]]);
  // The report's other lines are text under the table of their section.
  assert.ok(within(latency()).getByText("omitted (negative duration): say 1"));
  assert.ok(within(latency()).getByText(/^early transcripts: 3 published/));
  assert.match(latency().textContent ?? "", /5000 events/);
  assert.match(latency().textContent ?? "", /0 seconds ago/);
  // Never on a timer: time passing fetches nothing.
  act(() => app.clock.tick(120_000));
  await settle();
  assert.equal(app.fetch.calls.filter((c) => c.path.startsWith("/latency")).length, 1);
});

// @spec DASH-BODY-LAB-053
test("Refresh reads again over the Events field's count, and a count outside 1 to 100000 disables it with the reason", async () => {
  const user = userEvent.setup();
  let release: (() => void) | undefined;
  const { app } = await open((a) => a.fetch.on("GET /latency", report(SPEECH, VISION)));
  const events = within(latency()).getByRole("spinbutton", { name: "Events" }) as HTMLInputElement;
  assert.equal(events.value, "5000");
  const refresh = () => within(latency()).getByRole("button", { name: "Refresh" }) as HTMLButtonElement;
  await user.clear(events);
  assert.equal(refresh().disabled, true);
  assert.ok(within(latency()).getByText("Events must be a whole number from 1 to 100000."));
  for (const bad of ["0", "100001", "1.5"]) {
    await user.clear(events);
    await user.type(events, bad);
    assert.equal(refresh().disabled, true, bad);
    assert.ok(refresh().getAttribute("aria-describedby"), "the reason is tied to the button");
  }
  await user.clear(events);
  await user.type(events, "200");
  assert.equal(refresh().disabled, false);
  assert.equal(within(latency()).queryByText("Events must be a whole number from 1 to 100000."), null);
  app.fetch.on("GET /latency", () => new Promise((r) => { release = () => r(report(NO_SPEECH, VISION, 200)); }));
  await user.click(refresh());
  assert.ok(within(latency()).getByRole("status"), "it says that it is reading");
  assert.match(within(latency()).getByRole("status").textContent ?? "", /Reading/);
  await act(async () => { release?.(); await new Promise((r) => setTimeout(r, 0)); });
  assert.equal(app.fetch.calls.filter((c) => c.path.startsWith("/latency")).at(-1)?.path, "/latency?count=200");
  assert.match(latency().textContent ?? "", /200 events/);
});

// @spec DASH-BODY-LAB-055
test("a path with no samples shows a sentence saying so and what makes a sample, in place of its table", async () => {
  await open((a) => a.fetch.on("GET /latency", { json: { count: 300, lines: ["speech path", "latency: no speech-path samples in the last 300 events", "", "vision path", "latency: no vision-path samples in the last 300 events"] } }));
  assert.equal(within(latency()).queryByRole("table"), null);
  const text = latency().textContent ?? "";
  assert.ok(text.includes("No speech-path samples in the last 300 events. A sample is one answer the co-host spoke after hearing someone; let it answer a few lines and refresh."), text);
  assert.ok(text.includes("No vision-path samples in the last 300 events. A sample is one answer the co-host spoke about what it saw."), text);
  assert.ok(!text.includes("latency: no"), "the raw line is not shown");
});

// @spec DASH-BODY-LAB-054
test("lines without both title lines are shown as preformatted text", async () => {
  await open((a) => a.fetch.on("GET /latency", { json: { count: 5000, lines: ["a new layout", "  of the report"] } }));
  assert.equal(within(latency()).queryByRole("table"), null);
  assert.equal(latency().querySelector("pre")?.textContent, "a new layout\n  of the report");
});

// @spec DASH-BODY-LAB-056
test("a failed read is an alert with the status and the detail and a Retry, and the last report stays, marked with when it was read", async () => {
  const user = userEvent.setup();
  const { app } = await open((a) => a.fetch.on("GET /latency", { status: 503, json: { ok: false, detail: "cannot reach Redis: connect ECONNREFUSED 127.0.0.1:6379" } }));
  const alert = within(latency()).getByRole("alert");
  assert.match(alert.textContent ?? "", /503/);
  assert.match(alert.textContent ?? "", /cannot reach Redis: connect ECONNREFUSED 127\.0\.0\.1:6379/);
  assert.equal(within(latency()).queryByRole("table"), null, "no report was read, so no table");
  app.fetch.on("GET /latency", report(SPEECH, VISION));
  await user.click(within(alert).getByRole("button", { name: "Retry" }));
  await settle();
  assert.equal(within(latency()).queryByRole("alert"), null);
  assert.ok(within(latency()).getByRole("table", { name: "Speech path" }));
  // A later failure keeps the report it last read.
  app.fetch.fail("GET /latency?count=5000");
  await user.click(within(latency()).getByRole("button", { name: "Refresh" }));
  await settle();
  assert.ok(within(latency()).getByRole("alert"));
  assert.ok(within(latency()).getByRole("table", { name: "Speech path" }));
  assert.match(latency().textContent ?? "", /read .* ago/i);
  assert.ok(screen.getByRole("region", { name: "Latency" }));
});
