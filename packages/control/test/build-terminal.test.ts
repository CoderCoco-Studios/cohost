import { test } from "node:test";
import assert from "node:assert/strict";
import { BuildTerminal, formatDuration, type BuildEvent, type SolveVertex, type SolveStatusEntry } from "../src/index.js";

const ESC = "\x1b";
const T = (ms: number): string => new Date(Date.UTC(2026, 10, 28, 10) + ms).toISOString();
const START = Date.UTC(2026, 10, 28, 10);
const solve = (part: { vertexes?: SolveVertex[]; statuses?: SolveStatusEntry[]; logs?: Array<{ vertex: string; text: string }>; warnings?: Array<{ text: string }> }): BuildEvent => ({
  type: "solve",
  vertexes: part.vertexes ?? [],
  statuses: part.statuses ?? [],
  logs: (part.logs ?? []).map((l) => ({ ...l, stream: 1 })),
  warnings: (part.warnings ?? []).map((w) => ({ ...w, detail: [] })),
});
const vtx = (digest: string, name: string, extra: Partial<SolveVertex> = {}): BuildEvent => solve({ vertexes: [{ digest, name, ...extra }] });
const out = (digest: string, text: string): BuildEvent => solve({ logs: [{ vertex: digest, text }] });

/** A terminal and the plain lines it yields. */
function term() {
  const plain: string[] = [];
  const t = new BuildTerminal({ start: START, onPlain: (l) => plain.push(l) });
  return { t, plain };
}

// @spec CTRL-STACK-037
test("durations: <s>.<d>s below a minute, <m>m<ss>s from a minute up", () => {
  assert.equal(formatDuration(0), "0.0s");
  assert.equal(formatDuration(400), "0.4s");
  assert.equal(formatDuration(12_340), "12.3s");
  assert.equal(formatDuration(59_900), "59.9s");
  assert.equal(formatDuration(60_000), "1m00s");
  assert.equal(formatDuration(245_000), "4m05s");
  assert.equal(formatDuration(3_725_000), "62m05s");
});

// @spec CTRL-STACK-028
test("step output: numbered in first-arrival order, a header before a step's first line and again after another line, SGR kept and reset", () => {
  const { t, plain } = term();
  t.push(vtx("sha256:a", "[1/2] FROM busybox"));
  t.push(vtx("sha256:b", "[2/2] RUN make"));
  t.push(out("sha256:b", `${ESC}[32mok${ESC}[0m one\n`));
  t.push(out("sha256:b", "two\n"));
  t.push(out("sha256:a", "from a\n"));
  t.push(out("sha256:b", "three\n"));
  const bytes = t.frame(START + 100);
  assert.deepEqual(plain, ["#2 [2/2] RUN make", "#2 ok one", "#2 two", "#1 [1/2] FROM busybox", "#1 from a", "#2 [2/2] RUN make", "#2 three"]);
  assert.ok(bytes.includes(`${ESC}[90m#2 [2/2] RUN make${ESC}[0m\r\n`), JSON.stringify(bytes));
  assert.ok(bytes.includes(`${ESC}[90m#2 ${ESC}[0m${ESC}[32mok${ESC}[0m one${ESC}[0m\r\n`), JSON.stringify(bytes));
});

// @spec CTRL-STACK-028
test("step output: split on \\n, only the text after the last \\r kept, every non-SGR escape and control character but tab removed", () => {
  const { t, plain } = term();
  t.push(vtx("sha256:a", "[1/1] RUN x"));
  t.push(out("sha256:a", `10%\r50%\r100%${ESC}[K\n`));
  t.push(out("sha256:a", `${ESC}]0;title${ESC}\\a\tb${ESC}[2J${ESC}[3A\x07\x00c${ESC}]8;;http://x${ESC}\\link${ESC}]8;;${ESC}\\\n`));
  t.push(out("sha256:a", `${ESC}[1;38;5;196mred${ESC}[m\n`));
  const bytes = t.frame(START);
  assert.deepEqual(plain.slice(1), ["#1 100%", "#1 a\tbclink", "#1 red"]);
  assert.ok(bytes.includes(`${ESC}[1;38;5;196mred${ESC}[m${ESC}[0m\r\n`));
  assert.ok(!bytes.includes(`${ESC}[2J`) && !bytes.includes(`${ESC}[3A`) && !bytes.includes(`${ESC}]`) && !bytes.includes("\x07") && !bytes.includes("\x00"));
});

// @spec CTRL-STACK-028
test("step output: a line is cut after 4096 visible characters, SGR not counted, never split, and any after the cut dropped", () => {
  const { t, plain } = term();
  t.push(vtx("sha256:a", "[1/1] RUN x"));
  t.push(out("sha256:a", `${"a".repeat(4000)}${ESC}[1m${"b".repeat(200)}${ESC}[0m\n`));
  t.push(out("sha256:a", `${"c".repeat(4096)}${ESC}[31mtail\n`));
  const bytes = t.frame(START);
  assert.ok(bytes.includes(`${ESC}[0m${"a".repeat(4000)}${ESC}[1m${"b".repeat(96)}${ESC}[0m\r\n`));
  assert.ok(bytes.includes(`${ESC}[0m${"c".repeat(4096)}${ESC}[0m\r\n`));
  assert.equal(plain[1], `#1 ${"a".repeat(4000)}${"b".repeat(96)}`);
  assert.equal(plain[2], `#1 ${"c".repeat(4096)}`);
});

// @spec CTRL-STACK-028
test("step output: text after a step's last \\n is held, written when a later \\n ends it, when the step completes, or at finish", () => {
  const { t, plain } = term();
  t.push(vtx("sha256:a", "[1/3] RUN a", { started: T(0) }));
  t.push(vtx("sha256:b", "[2/3] RUN b", { started: T(0) }));
  t.push(vtx("sha256:c", "[3/3] RUN c", { started: T(0) }));
  t.push(out("sha256:a", "one\npar"));
  assert.deepEqual(plain, ["#1 [1/3] RUN a", "#1 one"], "the partial line is held");
  t.push(out("sha256:a", "tial\n"));
  assert.deepEqual(plain.slice(2), ["#1 partial"], "a later \\n ends it");
  t.push(out("sha256:b", "held to completion"));
  assert.equal(plain.length, 3);
  t.push(vtx("sha256:b", "[2/3] RUN b", { started: T(0), completed: T(1000) }));
  assert.deepEqual(plain.slice(3), ["#2 [2/3] RUN b", "#2 held to completion", "=> [2/3] RUN b 1.0s"], "written when the step completes, before its completion line");
  t.push(out("sha256:c", "held to finish"));
  assert.equal(plain.length, 6);
  t.finish(true, START + 2000);
  assert.deepEqual(plain.slice(6), ["#3 [3/3] RUN c", "#3 held to finish", "FINISHED 2.0s"], "written at finish, before FINISHED");
  const bytes = t.frame(START + 2000);
  assert.ok(bytes.includes(`#3 ${ESC}[0mheld to finish${ESC}[0m\r\n`), JSON.stringify(bytes));
});

// @spec CTRL-STACK-036, CTRL-STACK-031
test("completion lines: => name duration in blue, => CACHED name in blue, => ERROR name duration in red with the error text; once per step", () => {
  const { t, plain } = term();
  t.push(vtx("sha256:a", "[1/3] FROM x", { started: T(0), completed: T(1500) }));
  t.push(vtx("sha256:a", "[1/3] FROM x", { started: T(0), completed: T(1500), cached: true }));
  t.push(vtx("sha256:b", "[2/3] COPY .", { started: T(0), completed: T(0), cached: true }));
  t.push(vtx("sha256:c", "[3/3] RUN make", { started: T(0) }));
  t.push(vtx("sha256:c", "[3/3] RUN make", { started: T(0), completed: T(65_000), error: "exit code: 2" }));
  const bytes = t.frame(START);
  assert.deepEqual(plain, ["=> [1/3] FROM x 1.5s", "=> CACHED [2/3] COPY .", "=> ERROR [3/3] RUN make 1m05s", "exit code: 2"]);
  assert.ok(bytes.includes(`${ESC}[34m=> [1/3] FROM x 1.5s${ESC}[0m\r\n`));
  assert.ok(bytes.includes(`${ESC}[34m=> CACHED [2/3] COPY .${ESC}[0m\r\n`));
  assert.ok(bytes.includes(`${ESC}[31m=> ERROR [3/3] RUN make 1m05s${ESC}[0m\r\n`));
  assert.ok(bytes.includes(`${ESC}[31mexit code: 2${ESC}[0m\r\n`));
});

// @spec CTRL-STACK-036, CTRL-STACK-031
test("warnings, Compose events, compose-error messages and text lines go to the scroll area unnumbered", () => {
  const { t, plain } = term();
  t.push(solve({ warnings: [{ text: "FromAsCasing: 'as' and 'FROM' keywords' casing do not match" }] }));
  t.push({ type: "compose", id: "Image cohost-voice", status: "Working", text: "Building" });
  t.push({ type: "compose", id: "Network n", status: "Working", text: "Creating" });
  t.push({ type: "compose", id: "Network n", status: "Working", text: "Creating" }); // same text: no line
  t.push({ type: "compose", id: "Network n", status: "Done", text: "Created" });
  t.push({ type: "compose-error", message: "Dockerfile:2\n\n   2 | >>> RUN x\nfailed to solve: y\n" });
  t.push({ type: "text", stream: "stderr", line: "a notice in plain text" });
  const bytes = t.frame(START);
  assert.deepEqual(plain, [
    "WARNING: FromAsCasing: 'as' and 'FROM' keywords' casing do not match",
    "Image cohost-voice Building", "Network n Creating", "Network n Created",
    "Dockerfile:2", "", "   2 | >>> RUN x", "failed to solve: y",
    "a notice in plain text",
  ]);
  assert.ok(bytes.includes(`${ESC}[33mWARNING: FromAsCasing`));
  assert.ok(bytes.includes(`${ESC}[32mNetwork n Created${ESC}[0m\r\n`));
  assert.ok(bytes.includes(`Network n Creating${ESC}[0m\r\n`) && !bytes.includes(`${ESC}[32mNetwork n Creating`));
  assert.ok(bytes.includes(`${ESC}[31mfailed to solve: y${ESC}[0m\r\n`));
  assert.ok(bytes.includes(`a notice in plain text${ESC}[0m\r\n`));
  // Every scroll-area line is cut as step output is.
  const long = term();
  long.t.push({ type: "text", stream: "stdout", line: "z".repeat(5000) });
  assert.equal(long.plain[0], "z".repeat(4096));
});

// @spec CTRL-STACK-029
test("live block: running steps oldest first with their elapsed time, bar lines for statuses with a total, lines cut to 119 columns", () => {
  const { t } = term();
  t.push(vtx("sha256:late", "[2/3] RUN later " + "n".repeat(200), { started: T(5000) }));
  t.push(vtx("sha256:early", "[1/3] FROM cuda", { started: T(1000) }));
  t.push(vtx("sha256:done", "[0/3] done", { started: T(0) }));
  t.push(vtx("sha256:done", "[0/3] done", { started: T(0), completed: T(500) }));
  t.push(vtx("sha256:done", "[0/3] done", { started: T(600) })); // sent again after completing: not running
  t.push(solve({ statuses: [
    { id: "extracting sha256:abc", vertex: "sha256:early", current: 25_000_000, total: 100_000_000, started: T(1000) },
    { id: "resolve docker.io/x", vertex: "sha256:early", current: 0, started: T(1000) }, // no total: no bar
    { id: "done layer", vertex: "sha256:early", current: 5, total: 5, started: T(1000), completed: T(2000) },
  ] }));
  const frame = t.frame(START + 13_000);
  const block = frame.split("\r\n").slice(-4, -1);
  assert.equal(block[0], "=> [1/3] FROM cuda 12.0s");
  assert.match(block[1]!, /^\s+extracting sha256:abc \[=+>\s+\] 25\.0MB\/100\.0MB$/);
  assert.equal(block[2], ("=> [2/3] RUN later " + "n".repeat(200)).slice(0, 119));
  assert.ok(frame.endsWith(`${block[2]}\r\n`));
});

// @spec CTRL-STACK-029
test("live block: lines cut to 119 display columns, tabs shown as one space, wide characters two columns, never a split pair", () => {
  const block = (name: string): string => {
    const { t } = term();
    t.push(vtx("sha256:a", name, { started: T(0) }));
    return t.frame(START + 1000).replace(`${ESC}[J`, "").split("\r\n")[0]!;
  };
  // "=> " + name + " 1.0s": the tab is one column, so the line fits whole.
  assert.equal(block("RUN\techo hi"), "=> RUN echo hi 1.0s");
  // 18 columns of prefix, then 50 wide characters (100 columns) fit in 119; the 51st would make 120.
  assert.equal(block("[1/1] RUN\techo " + "漢".repeat(100)), "=> [1/1] RUN echo " + "漢".repeat(50));
  // An emoji is a surrogate pair two columns wide: 57 fit after "=> a", and no half pair is left behind.
  assert.equal(block("a" + "😀".repeat(80)), "=> a" + "😀".repeat(57));
  // A combining mark takes no column and stays with its base character.
  assert.equal(block("e\u0301".repeat(130)), "=> " + "e\u0301".repeat(116));
});

// @spec CTRL-STACK-029
test("live block: at most 12 lines, bar lines included; the twelfth reads ... <n> more running", () => {
  const { t } = term();
  t.push(vtx("sha256:s0", "step 0", { started: T(0) }));
  t.push(solve({ statuses: [0, 1, 2].map((i) => ({ id: `layer ${i}`, vertex: "sha256:s0", current: 1000, total: 2000, started: T(0) })) }));
  for (let i = 1; i < 14; i++) t.push(vtx(`sha256:s${i}`, `step ${i}`, { started: T(i) }));
  const lines = t.frame(START + 20_000).split("\r\n").slice(0, -1).map((l) => l.replace(`${ESC}[J`, ""));
  assert.equal(lines.length, 12);
  assert.equal(lines[0], "=> step 0 20.0s");
  assert.match(lines[1]!, /^\s+layer 0 \[/);
  assert.equal(lines[4], "=> step 1 20.0s");
  assert.equal(lines[10], "=> step 7 20.0s");
  assert.equal(lines[11], "... 6 more running");
});

// @spec CTRL-STACK-038
test("frames: move up over the previous block, erase down, new scroll lines, then the block; empty when nothing changed", () => {
  const { t } = term();
  assert.equal(t.frame(START), ""); // nothing yet
  t.push(vtx("sha256:a", "[1/2] RUN a", { started: T(0) }));
  t.push(vtx("sha256:b", "[2/2] RUN b", { started: T(0) }));
  assert.equal(t.frame(START + 1000), `${ESC}[J=> [1/2] RUN a 1.0s\r\n=> [2/2] RUN b 1.0s\r\n`);
  assert.equal(t.frame(START + 1040), ""); // the block reads the same
  t.push(out("sha256:a", "hello\n"));
  assert.equal(t.frame(START + 1040), `${ESC}[2A\r${ESC}[J${ESC}[90m#1 [1/2] RUN a${ESC}[0m\r\n${ESC}[90m#1 ${ESC}[0mhello${ESC}[0m\r\n=> [1/2] RUN a 1.0s\r\n=> [2/2] RUN b 1.0s\r\n`);
  t.push(vtx("sha256:a", "[1/2] RUN a", { started: T(0), completed: T(1200) }));
  t.push(vtx("sha256:b", "[2/2] RUN b", { started: T(0), completed: T(1300) }));
  assert.equal(t.frame(START + 2000), `${ESC}[2A\r${ESC}[J${ESC}[34m=> [1/2] RUN a 1.2s${ESC}[0m\r\n${ESC}[34m=> [2/2] RUN b 1.3s${ESC}[0m\r\n`);
  t.line("waiting");
  assert.equal(t.frame(START + 2100), `${ESC}[Jwaiting${ESC}[0m\r\n`); // no block before: no cursor move
  // The scroll area never moves the cursor up: the only cursor-up is the one at a frame's start.
  t.push(vtx("sha256:c", "[1/1] RUN c", { started: T(0) }));
  t.push(out("sha256:c", `${ESC}[5Aup\n`));
  const f = t.frame(START + 3000);
  assert.equal(f.match(new RegExp(`${ESC}\\[\\d+A`, "g")), null);
});

// @spec CTRL-STACK-030, CTRL-STACK-031
test("finish: erases the live block and appends FINISHED in bold green or FAILED in bold red with the time since the start", () => {
  const ok = term();
  ok.t.push(vtx("sha256:a", "[1/1] RUN a", { started: T(0) }));
  ok.t.frame(START + 1000);
  ok.t.finish(true, START + 245_000);
  assert.equal(ok.t.frame(START + 245_000), `${ESC}[1A\r${ESC}[J${ESC}[1;32mFINISHED 4m05s${ESC}[0m\r\n`);
  assert.equal(ok.plain.at(-1), "FINISHED 4m05s");
  assert.equal(ok.t.frame(START + 246_000), "");
  const bad = term();
  bad.t.finish(false, START + 12_300);
  assert.equal(bad.t.frame(START + 12_300), `${ESC}[J${ESC}[1;31mFAILED 12.3s${ESC}[0m\r\n`);
  assert.deepEqual(bad.plain, ["FAILED 12.3s"]);
});

// @spec CTRL-STACK-031
test("the renderer's own escape sequences use only SGR 0, 1, 30-37 and 90-97, never dim", () => {
  const { t } = term();
  t.push(vtx("sha256:a", "[1/2] FROM x", { started: T(0) }));
  t.push(solve({ statuses: [{ id: "pull", vertex: "sha256:a", current: 10, total: 20, started: T(0) }] }));
  t.frame(START + 500);
  t.push(out("sha256:a", "plain output\n"));
  t.push(vtx("sha256:a", "[1/2] FROM x", { started: T(0), completed: T(100) }));
  t.push(vtx("sha256:b", "[2/2] RUN y", { started: T(0), completed: T(100), error: "boom" }));
  t.push(vtx("sha256:c", "[0/2] cached", { started: T(0), completed: T(0), cached: true }));
  t.push(solve({ warnings: [{ text: "careful" }] }));
  t.push({ type: "compose", id: "Image x", status: "Done", text: "Built" });
  t.push({ type: "compose-error", message: "failed" });
  t.push({ type: "text", stream: "stdout", line: "text" });
  t.line("mine");
  t.finish(false, START + 1000);
  const bytes = t.frame(START + 1000);
  const sgr = [...bytes.matchAll(new RegExp(`${ESC}\\[([0-9;]*)m`, "g"))].flatMap((m) => m[1]!.split(";"));
  const allowed = new Set(["0", "1", ...Array.from({ length: 8 }, (_, i) => String(30 + i)), ...Array.from({ length: 8 }, (_, i) => String(90 + i))]);
  for (const code of sgr) assert.ok(allowed.has(code), `code ${code}`);
  assert.ok(!sgr.includes("2"));
  const other = bytes.replace(new RegExp(`${ESC}\\[[0-9;]*m`, "g"), "").replace(new RegExp(`${ESC}\\[\\d+A|${ESC}\\[J`, "g"), "");
  assert.ok(!other.includes(ESC));
});

// @spec CTRL-STACK-039
test("plain text: every scroll-area line is yielded without escape sequences, in the order appended; line(text) is a text line", () => {
  const { t, plain } = term();
  t.push(vtx("sha256:a", "[voice 2/8] COPY . .", { started: T(0) }));
  t.push(out("sha256:a", `${ESC}[1madded${ESC}[0m 412 packages\n`));
  t.push(vtx("sha256:a", "[voice 2/8] COPY . .", { started: T(0), completed: T(400), cached: true }));
  t.push(solve({ warnings: [{ text: "w" }] }));
  t.push({ type: "compose", id: "Container cohost-voice-1", status: "Done", text: "Started" });
  t.push({ type: "text", stream: "stderr", line: "notice" });
  t.line(`waiting for ${ESC}[31mreadiness${ESC}[0m\x07`);
  t.finish(true, START + 252_000);
  assert.deepEqual(plain, [
    "#1 [voice 2/8] COPY . .", "#1 added 412 packages", "=> CACHED [voice 2/8] COPY . .", "WARNING: w",
    "Container cohost-voice-1 Started", "notice", "waiting for readiness", "FINISHED 4m12s",
  ]);
  assert.ok(t.frame(START + 252_000).includes(`waiting for ${ESC}[31mreadiness${ESC}[0m${ESC}[0m\r\n`));
});

// @spec CTRL-STACK-028
test("step output: a partial line is held until its end arrives, and written when the step completes", () => {
  const { t, plain } = term();
  t.push(vtx("sha256:a", "[1/1] RUN x", { started: T(0) }));
  t.push(out("sha256:a", "hel"));
  t.push(out("sha256:a", "lo\nwor"));
  assert.deepEqual(plain, ["#1 [1/1] RUN x", "#1 hello"]);
  t.push(vtx("sha256:a", "[1/1] RUN x", { started: T(0), completed: T(100) }));
  assert.deepEqual(plain.slice(2), ["#1 wor", "=> [1/1] RUN x 0.1s"]);
});
