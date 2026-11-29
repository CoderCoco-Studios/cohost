import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  BuildProgress, LINE_MAX_CHARS, StackController, containerService, decodeBuildLine, defaultExec, streamExecWith, NO_PROVISION,
  type BuildEvent, type ExecFile, type OutputStream,
} from "../src/index.js";
import { noGpu, BASE } from "./workspace.js";

/**
 * Output captured from `docker compose --progress json up -d --build` (Compose 5.6.1, buildx 0.38.1) for the project in
 * `fixtures/compose-json/`: standard output is BuildKit's SolveStatus stream, standard error Compose's own events.
 */
const FIXTURES = new URL("./fixtures/compose-json/", import.meta.url);
const fixture = (name: string, stream: OutputStream): BuildEvent[] =>
  readFileSync(new URL(`${name}.${stream}.ndjson`, FIXTURES), "utf8").split("\n").flatMap((l) => {
    const e = decodeBuildLine(l, stream);
    return e ? [e] : [];
  });
const feed = (p: BuildProgress, events: BuildEvent[]): BuildProgress => {
  for (const e of events) p.push(e);
  return p;
};
const b64 = (s: string): string => Buffer.from(s, "utf8").toString("base64");
const T0 = "2026-11-28T10:00:00.000Z";
const T1 = "2026-11-28T10:00:01.500Z";
const vtx = (digest: string, name: string, extra: Record<string, unknown> = {}): BuildEvent =>
  ({ type: "solve", vertexes: [{ digest, name, ...extra }], statuses: [], logs: [], warnings: [] }) as BuildEvent;
const log = (digest: string, text: string): BuildEvent => ({ type: "solve", vertexes: [], statuses: [], logs: [{ vertex: digest, stream: 1, text }], warnings: [] });
const image = (name: string, text: string): BuildEvent => ({ type: "compose", id: `Image ${name}`, status: text === "Built" ? "Done" : "Working", text });
const container = (name: string): BuildEvent => ({ type: "compose", id: `Container ${name}`, status: "Done", text: "Started" });

// ---- decodeBuildLine ----

// @spec CTRL-STACK-039
test("decode: Compose's error object is a compose-error, whichever stream it came on", () => {
  for (const stream of ["stdout", "stderr"] as const) {
    assert.deepEqual(decodeBuildLine('{"error":true,"message":"failed to solve: x","id":"a","status":"b"}', stream), { type: "compose-error", message: "failed to solve: x" });
  }
  // `error` must be true and `message` a string: otherwise the next shapes are tried.
  assert.deepEqual(decodeBuildLine('{"error":"yes","message":"m","id":"Image x","status":"Working"}', "stderr"), { type: "compose", id: "Image x", status: "Working", text: "" });
});

// @spec CTRL-STACK-039
test("decode: a SolveStatus object is a solve event with every log's and warning's base64 text decoded as UTF-8", () => {
  const line = JSON.stringify({
    vertexes: [{ digest: "sha256:a", name: "[2/3] RUN x", started: T0 }],
    logs: [{ vertex: "sha256:a", stream: 1, data: b64("héllo\nwörld\n"), timestamp: T0 }],
    warnings: [{ vertex: "sha256:a", level: 1, short: b64("FromAsCasing: mismatch"), detail: [b64("detail one")], url: "https://docs" }],
    id: "Image ignored", status: "Working",
  });
  const e = decodeBuildLine(line, "stdout");
  assert.equal(e?.type, "solve");
  if (e?.type !== "solve") return;
  assert.deepEqual(e.vertexes.map((v) => [v.digest, v.name, v.started]), [["sha256:a", "[2/3] RUN x", T0]]);
  assert.deepEqual(e.statuses, []);
  assert.equal(e.logs[0]!.text, "héllo\nwörld\n");
  assert.equal(e.logs[0]!.vertex, "sha256:a");
  assert.equal(e.warnings[0]!.text, "FromAsCasing: mismatch");
  // Any one of the four arrays makes it a solve event.
  assert.equal(decodeBuildLine('{"statuses":[]}', "stderr")?.type, "solve");
  assert.equal(decodeBuildLine('{"warnings":[]}', "stdout")?.type, "solve");
});

// @spec CTRL-STACK-039
test("decode: an object with string id and status is a compose event, text empty when it is not a string", () => {
  assert.deepEqual(decodeBuildLine('{"id":"Container cohost-redis-1","status":"Done","text":"Started"}', "stderr"), { type: "compose", id: "Container cohost-redis-1", status: "Done", text: "Started" });
  assert.deepEqual(decodeBuildLine('{"id":"Network n","status":"Working","text":3}', "stderr"), { type: "compose", id: "Network n", status: "Working", text: "" });
  assert.deepEqual(decodeBuildLine('{"id":1,"status":"Working"}', "stderr"), { type: "text", stream: "stderr", line: '{"id":1,"status":"Working"}' });
});

// @spec CTRL-STACK-039
test("decode: a layer event carries its parent_id as parent, its details, and its numeric current, total and percent", () => {
  assert.deepEqual(
    decodeBuildLine('{"id":"17a39c0ba978","parent_id":"Image alpine:3.19","status":"Working","text":"Downloading","details":"3.146MB","current":3145728,"total":3419815,"percent":91}', "stderr"),
    { type: "compose", id: "17a39c0ba978", status: "Working", text: "Downloading", parent: "Image alpine:3.19", details: "3.146MB", current: 3145728, total: 3419815, percent: 91 },
  );
  assert.deepEqual(decodeBuildLine('{"id":"a","parent_id":7,"status":"Working","text":"x","current":"1"}', "stderr"), { type: "compose", id: "a", status: "Working", text: "x" });
});

// @spec CTRL-STACK-039
test("decode: anything else is a text line, trailing whitespace trimmed; an empty one is dropped; nothing throws", () => {
  assert.deepEqual(decodeBuildLine("#5 [voice 2/3] RUN make   \t", "stdout"), { type: "text", stream: "stdout", line: "#5 [voice 2/3] RUN make" });
  assert.deepEqual(decodeBuildLine('{"vertexes": [', "stderr"), { type: "text", stream: "stderr", line: '{"vertexes": [' });
  assert.deepEqual(decodeBuildLine("42", "stdout"), { type: "text", stream: "stdout", line: "42" });
  assert.deepEqual(decodeBuildLine("null", "stdout"), { type: "text", stream: "stdout", line: "null" });
  assert.equal(decodeBuildLine("", "stdout"), undefined);
  assert.equal(decodeBuildLine("   \t ", "stderr"), undefined);
  // A solve object with junk inside degrades, never throws.
  assert.doesNotThrow(() => decodeBuildLine('{"vertexes":[null,1,{"digest":2}],"logs":[{"vertex":"a","data":7}]}', "stdout"));
});

// ---- BuildProgress: single-target runs ----

// @spec CTRL-STACK-040
test("single target: steps belong to the service of the image Compose reports Building, resolved against the known services", () => {
  const out = fixture("single-ok", "stdout");
  const err = fixture("single-ok", "stderr");
  const p = feed(new BuildProgress(["ok", "two", "models"]), [err[0]!, ...out]);
  assert.deepEqual(p.rows(), [{ service: "ok", state: "built", step: 3, of: 3, total: 3, done: 3, cached: 0, current: "RUN echo done" }]);
  assert.equal(p.failure(), undefined);
});

// @spec CTRL-STACK-040
test("single target: steps that arrive before the Image event are attributed once it arrives; none while no image is named", () => {
  const out = fixture("single-ok", "stdout");
  const err = fixture("single-ok", "stderr");
  const p = feed(new BuildProgress(["ok"]), out);
  assert.deepEqual(p.rows(), []);
  p.push(err[0]!);
  assert.deepEqual(p.rows(), [{ service: "ok", state: "built", step: 3, of: 3, total: 3, done: 3, cached: 0, current: "RUN echo done" }]);
});

// @spec CTRL-STACK-040
test("single target: an image of no known service is a row under its name without the tag", () => {
  const p = feed(new BuildProgress(["redis"]), [image("cohostfx-ok:latest", "Building"), ...fixture("single-ok", "stdout")]);
  assert.deepEqual(p.rows().map((r) => r.service), ["cohostfx-ok"]);
});

// @spec CTRL-STACK-040
test("single target: the image name loses a docker.io/library/ prefix and its tag; the longest -<service> suffix wins; a later image keeps the attribution", () => {
  const p = new BuildProgress(["tts", "tts-pocket", "pocket"]);
  p.push(image("docker.io/library/cohost-tts-pocket:4.0.1", "Building"));
  p.push(vtx("sha256:1", "[1/2] FROM x", { started: T0 }));
  p.push(image("cohost-tts", "Building"));
  p.push(vtx("sha256:2", "[2/2] RUN y", { started: T0 }));
  assert.deepEqual(p.rows().map((r) => [r.service, r.total]), [["tts-pocket", 2]]);
});

// ---- BuildProgress: multi-target runs ----

// @spec CTRL-STACK-022, CTRL-STACK-045, CTRL-STACK-046
test("multi target: one row per service in first-appearance order, step counts summed over stages, cached and done counted once", () => {
  const p = feed(new BuildProgress(["ok", "two"]), fixture("two-services", "stdout"));
  assert.deepEqual(p.rows(), [
    { service: "two", state: "built", step: 1, of: 1, total: 3, done: 3, cached: 1, current: "RUN echo final" },
    // buildx names the busybox stage both services share `[ok base 1/2]`: it is counted for ok, whose own steps never reach that total.
    { service: "ok", state: "building", step: 3, of: 3, total: 5, done: 3, cached: 3, current: "RUN echo done" },
  ]);
});

// @spec CTRL-STACK-048
test("multi target: Compose's Image Built event marks that service's row built", () => {
  const p = feed(new BuildProgress(["ok", "two"]), [...fixture("two-services", "stdout"), ...fixture("two-services", "stderr")]);
  assert.deepEqual(p.rows().map((r) => [r.service, r.state]), [["two", "built"], ["ok", "built"]]);
});

// @spec CTRL-STACK-022
test("multi target: the first word in the brackets is the service; no brackets or [internal] alone is no service; rows are never removed", () => {
  const p = new BuildProgress([]);
  p.push(vtx("sha256:0", "[internal] load local bake definitions", { started: T0 }));
  p.push(vtx("sha256:1", "[voice internal] load build definition from Dockerfile", { started: T0 }));
  p.push(vtx("sha256:2", "[chat] exporting to image", { started: T0 }));
  p.push(vtx("sha256:3", "[voice base 1/2] FROM cuda", { started: T0 }));
  p.push(vtx("sha256:4", "exporting to image", { started: T0, completed: T1, error: "boom" }));
  p.push(vtx("sha256:5", "[eyes 3/8] RUN pip install " + "x".repeat(200), { started: T0 }));
  const rows = p.rows();
  assert.deepEqual(rows.map((r) => r.service), ["voice", "chat", "eyes"]);
  assert.deepEqual(rows.map((r) => r.state), ["building", "building", "building"]); // the error belongs to no service
  assert.equal(rows[2]!.current!.length, 120);
  assert.deepEqual([rows[0]!.step, rows[0]!.of, rows[0]!.total], [1, 2, 2]);
  assert.equal(p.failure()?.service, undefined);
});

// @spec CTRL-STACK-045
test("numbered steps: the row shows the step whose first started record arrived most recently, not a step sent again", () => {
  const p = new BuildProgress([]);
  p.push(vtx("sha256:i", "[eyes internal] load build definition", { started: T0 }));
  p.push(vtx("sha256:a", "[eyes 2/5] RUN make", { started: T0 }));
  p.push(vtx("sha256:b", "[eyes 3/5] RUN make install", { started: T0 }));
  p.push(vtx("sha256:a", "[eyes 2/5] RUN make", { started: T0, completed: T1 }));
  assert.deepEqual([p.rows()[0]!.step, p.rows()[0]!.current, p.rows()[0]!.done], [3, "RUN make install", 1]);
});

// @spec CTRL-STACK-046, CTRL-STACK-047
test("numbered steps: all done and cached is cached; a new step returns the row to building; a failed row stays failed", () => {
  const p = new BuildProgress([]);
  p.push(vtx("sha256:i", "[chat internal] load", { started: T0 }));
  p.push(vtx("sha256:a", "[chat 1/2] FROM node", { started: T0, completed: T1, cached: true }));
  p.push(vtx("sha256:b", "[chat 2/2] COPY .", { started: T0, completed: T1 }));
  p.push(vtx("sha256:b", "[chat 2/2] COPY .", { started: T0, completed: T1, cached: true })); // counted once; cached by any record
  assert.deepEqual([p.rows()[0]!.state, p.rows()[0]!.done, p.rows()[0]!.cached], ["cached", 2, 2]);
  p.push(vtx("sha256:c", "[chat final 1/1] RUN build", { started: T0 }));
  assert.equal(p.rows()[0]!.state, "building");
  p.push(vtx("sha256:c", "[chat final 1/1] RUN build", { started: T0, completed: T1, error: "exit 1" }));
  assert.equal(p.rows()[0]!.state, "failed");
  p.push(image("cohost-chat", "Built"));
  p.push(container("cohost-chat-1"));
  p.push(vtx("sha256:d", "[chat final2 1/1] RUN x", { started: T0, completed: T1 }));
  assert.equal(p.rows()[0]!.state, "failed");
});

// ---- BuildProgress: failure ----

// @spec CTRL-STACK-023, CTRL-STACK-047
test("failure: the failing step's service, its last output lines and the error, from captured output", () => {
  const out = fixture("single-fail", "stdout");
  const err = fixture("single-fail", "stderr");
  const p = feed(new BuildProgress(["bad"]), [err[0]!, ...out, ...err.slice(1)]);
  assert.deepEqual(p.failure(), {
    service: "bad",
    lines: ["about to fail", 'ERROR: process "/bin/sh -c echo about to fail && exit 3" did not complete successfully: exit code: 3'],
  });
  assert.deepEqual(p.rows().map((r) => [r.service, r.state]), [["bad", "failed"]]);
  // With no image named, the step belongs to no service.
  assert.equal(feed(new BuildProgress(["bad"]), out).failure()!.service, undefined);
});

// @spec CTRL-STACK-023
test("failure: the last 10 output lines as plain text, every escape sequence removed; a later error does not replace it", () => {
  const p = new BuildProgress([]);
  p.push(vtx("sha256:i", "[voice internal] load", { started: T0 }));
  p.push(vtx("sha256:a", "[voice 2/4] RUN pip install", { started: T0 }));
  p.push(log("sha256:a", Array.from({ length: 14 }, (_, i) => `\x1b[31mline ${i}\x1b[0m\x1b]8;;http://x\x07`).join("\n") + "\n"));
  p.push(log("sha256:a", "progress 10%\rprogress 100%\x1b[K\n"));
  p.push(vtx("sha256:a", "[voice 2/4] RUN pip install", { started: T0, completed: T1, error: "exit code: 1" }));
  p.push(vtx("sha256:b", "[voice 3/4] RUN other", { started: T0, completed: T1, error: "later" }));
  assert.deepEqual(p.failure(), {
    service: "voice",
    lines: [...Array.from({ length: 9 }, (_, i) => `line ${i + 5}`), "progress 100%", "ERROR: exit code: 1"],
  });
});

// ---- BuildProgress: containers ----

// @spec CTRL-STACK-024
test("containers: Container events are touched in first-seen order, resolved to services, and end every build still running", () => {
  const p = new BuildProgress(["redis", "voice", "connector-discord", "discord"]);
  p.push(vtx("sha256:i", "[voice internal] load", { started: T0 }));
  p.push(vtx("sha256:a", "[voice 2/5] RUN make", { started: T0 }));
  p.push(container("cohost-redis-1"));
  p.push(container("cohost-connector-discord-12"));
  p.push(container("cohost-redis-1"));
  assert.deepEqual(p.touched(), ["cohost-redis-1", "cohost-connector-discord-12"]);
  assert.deepEqual(p.touchedServices(), ["redis", "connector-discord"]);
  assert.equal(p.rows()[0]!.state, "built");
  assert.deepEqual(p.rows().map((r) => r.service), ["voice", "redis", "connector-discord"], "a container of a service with no row adds one");
  const ok = feed(new BuildProgress(["ok"]), fixture("single-ok", "stderr"));
  assert.deepEqual(ok.touched(), ["cohostfx-ok-1"]);
  assert.equal(containerService("cohost-redis-1", ["redis", "cortex"]), "redis");
  assert.equal(containerService("redis", ["redis"]), "redis");
  assert.equal(containerService("cohost-other-1", ["redis"]), undefined);
});

// ---- StackController: the up of a launch ----

/** A StackController whose `up` streams `chunks` through `onOutput` and then succeeds or fails. */
function streaming(chunks: Array<[string, OutputStream]>, fail?: { message: string; stderr?: string }) {
  const seen: Array<{ args: string[]; hasOnOutput: boolean }> = [];
  const events: Array<[string, BuildEvent]> = [];
  const exec: ExecFile = async (_file, args, opts) => {
    seen.push({ args, hasOnOutput: typeof opts.onOutput === "function" });
    if (args.includes("up")) {
      for (const [c, s] of chunks) opts.onOutput?.(c, s);
      if (fail) throw Object.assign(new Error(fail.message), { stderr: fail.stderr ?? "", stdout: "" });
      return { stdout: "", stderr: "" };
    }
    if (args.includes("ps")) return { stdout: JSON.stringify([{ Service: "redis", State: "running", Health: "healthy" }]), stderr: "" };
    return { stdout: "", stderr: "" };
  };
  const stack = new StackController({ observeRead: noGpu,
    provision: NO_PROVISION, exec, cwd: mkdtempSync(join(tmpdir(), "cohost-bp-")), env: {}, onPath: (n) => n === "docker",
    now: () => 0, sleep: async () => {},
    onOutput: (k, e) => { events.push([k, e]); if (e.type === "text" && e.line === "THROW") throw new Error("callback broke"); },
  });
  return { stack, seen, events };
}

// @spec CTRL-STACK-002
test("launch: runs compose with --progress json before up", async () => {
  const h = streaming([]);
  await h.stack.launch();
  assert.deepEqual(h.seen.find((c) => c.args.includes("up"))!.args, [...BASE, "--progress", "json", "up", "-d", "--build", "--remove-orphans"]);
});

// @spec CTRL-STACK-002
test("launch: a failed up reports the last non-empty line of the last compose-error message, cut to 500 characters", async () => {
  const err = readFileSync(new URL("single-fail.stderr.ndjson", FIXTURES), "utf8");
  const h = streaming([[err, "stderr"], ["plain text after\n", "stdout"]], { message: "Command failed", stderr: err });
  assert.deepEqual(await h.stack.launch(), { ok: false, detail: 'failed to solve: process "/bin/sh -c echo about to fail && exit 3" did not complete successfully: exit code: 3' });
  const long = streaming([[JSON.stringify({ error: true, message: "first\n  " + "y".repeat(600) + "  \n\n" }) + "\n", "stderr"]], { message: "Command failed" });
  assert.deepEqual(await long.stack.launch(), { ok: false, detail: "y".repeat(500) });
});

// @spec CTRL-STACK-002
test("launch: a failed up with no compose-error reports the last text line, else the error message", async () => {
  const text = streaming([['{"id":"Image x","status":"Working","text":"Building"}\nunable to prepare context\n', "stderr"], ['{"vertexes":[]}\n', "stdout"]], { message: "Command failed", stderr: "raw" });
  assert.deepEqual(await text.stack.launch(), { ok: false, detail: "unable to prepare context" });
  const none = streaming([['{"id":"Image x","status":"Working","text":"Building"}\n', "stderr"]], { message: "spawn docker ENOENT" });
  assert.deepEqual(await none.stack.launch(), { ok: false, detail: "spawn docker ENOENT" });
});

// @spec CTRL-STACK-020
test("launch and rebuild: each stream is split on \\n, one trailing \\r removed, partial lines held, decoded in order; a throwing callback is ignored", async () => {
  const h = streaming([
    ['{"id":"Image cohost-chat","sta', "stderr"],
    ['tus":"Working","text":"Building"}\r\n\n', "stderr"],
    ["THROW\n", "stdout"],
    ["a\rb  \r\n", "stdout"],
    ["tail without end", "stdout"],
  ]);
  const r = await h.stack.launch();
  assert.equal(r.ok, true);
  assert.deepEqual(h.events, [
    ["launch", { type: "compose", id: "Image cohost-chat", status: "Working", text: "Building" }],
    ["launch", { type: "text", stream: "stdout", line: "THROW" }],
    ["launch", { type: "text", stream: "stdout", line: "a\rb" }],
    ["launch", { type: "text", stream: "stdout", line: "tail without end" }],
  ]);
  h.events.length = 0;
  await h.stack.rebuild();
  assert.equal(h.events[0]![0], "rebuild");
  // Only `up` streams: the status probes get no onOutput.
  assert.ok(h.seen.filter((c) => c.args.includes("ps")).every((c) => !c.hasOnOutput));
  assert.ok(h.seen.filter((c) => c.args.includes("up")).every((c) => c.hasOnOutput));
});

// @spec CTRL-STACK-020
test("standard output and standard error are split apart: a partial line of one never joins the other", async () => {
  const h = streaming([
    ['{"id":"Image a","status":"Wor', "stderr"],
    ["plain out\n", "stdout"],
    ['king","text":"Building"}\n', "stderr"],
  ]);
  await h.stack.launch();
  assert.deepEqual(h.events.map(([, e]) => e), [
    { type: "text", stream: "stdout", line: "plain out" },
    { type: "compose", id: "Image a", status: "Working", text: "Building" },
  ]);
});

// @spec CTRL-STACK-038
test("a line over LINE_MAX_CHARS is dropped as it arrives and stands as a text line naming its length", async () => {
  assert.equal(LINE_MAX_CHARS, 1_048_576);
  const big = LINE_MAX_CHARS + 10;
  const h = streaming([
    ["x".repeat(600_000), "stdout"],
    ["x".repeat(big - 600_000) + "\nnext\n", "stdout"],
    ["y".repeat(LINE_MAX_CHARS), "stderr"],
    ["yy", "stderr"],
  ]);
  await h.stack.launch();
  assert.deepEqual(h.events.map(([, e]) => e), [
    { type: "text", stream: "stdout", line: `[output line of ${big} characters dropped]` },
    { type: "text", stream: "stdout", line: "next" },
    { type: "text", stream: "stderr", line: `[output line of ${LINE_MAX_CHARS + 2} characters dropped]` },
  ]);
  // A line of exactly the limit is kept.
  const exact = streaming([["z".repeat(LINE_MAX_CHARS) + "\n", "stdout"]]);
  await exact.stack.launch();
  assert.equal((exact.events[0]![1] as { line: string }).line.length, LINE_MAX_CHARS);
});

// @spec CTRL-STACK-020
test("stop-all, restart-all and consolidate run no command with onOutput and never call it", async () => {
  const withOutput: string[][] = [];
  const exec: ExecFile = async (_file, args, opts) => {
    if (opts.onOutput) withOutput.push(args);
    opts.onOutput?.("noise\n", "stdout");
    if (args[0] === "wait") return { stdout: "0\n", stderr: "" };
    return { stdout: args.includes("ps") && !args.includes("-q") ? JSON.stringify([{ Service: "cortex", State: "running" }]) : "", stderr: "" };
  };
  const heard: BuildEvent[] = [];
  const stack = new StackController({ observeRead: noGpu, provision: NO_PROVISION, exec, cwd: mkdtempSync(join(tmpdir(), "cohost-bp-")), env: {}, onPath: (n) => n === "docker",
    now: () => 0, sleep: async () => {}, onOutput: (_k, e) => heard.push(e) });
  assert.equal((await stack.stopAll()).ok, true);
  await stack.restartAll({ restart: async () => ({ ok: true }) });
  await stack.consolidate();
  assert.deepEqual(withOutput, []);
  assert.deepEqual(heard, []);
});

// @spec CTRL-STACK-008
test("status: carries each container's ID as id when Compose reports one", async () => {
  const exec: ExecFile = async () => ({ stdout: JSON.stringify([{ ID: "abc123", Service: "redis", State: "running", Health: "" }, { Service: "cortex", State: "exited", ExitCode: 1 }]), stderr: "" });
  const st = await new StackController({ observeRead: noGpu, provision: NO_PROVISION, exec, cwd: tmpdir(), env: {}, onPath: (n) => n === "docker" }).status();
  assert.deepEqual(st.services, [{ service: "redis", status: "running", id: "abc123" }, { service: "cortex", status: "exited", exitCode: 1 }]);
});

// ---- the streaming exec ----

// @spec CTRL-STACK-021
test("defaultExec with onOutput forwards both streams as they arrive and keeps only a 64 KiB tail of each", async () => {
  const chunks: string[] = [];
  const script = "process.stdout.write('o'.repeat(100000) + 'END-OUT'); process.stderr.write('e'.repeat(100000) + 'END-ERR');";
  const r = await defaultExec(process.execPath, ["-e", script], { env: process.env, onOutput: (c) => chunks.push(c) });
  const all = chunks.join("");
  assert.ok(all.includes("END-OUT") && all.includes("END-ERR"));
  assert.equal(all.length, 200014);
  assert.equal(r.stdout.length, 65536);
  assert.ok(r.stdout.endsWith("END-OUT"));
  assert.equal(r.stderr.length, 65536);
  assert.ok(r.stderr.endsWith("END-ERR"));
  await assert.rejects(
    defaultExec(process.execPath, ["-e", "process.stderr.write('x'.repeat(70000) + 'LAST'); process.exit(3)"], { env: process.env, onOutput: () => {} }),
    (err: { stderr: string }) => err.stderr.length === 65536 && err.stderr.endsWith("LAST"),
  );
});

/** A node script that starts a grandchild holding stdout and stderr open for `holdMs`, prints `started`, then runs `tail`. */
const holder = (holdMs: number, tail: string) => [
  "const { spawn } = require('node:child_process');",
  `spawn(process.execPath, ['-e', 'setTimeout(() => {}, ${holdMs})'], { stdio: 'inherit' });`,
  "process.stdout.write('started\\n');",
  tail,
].join("\n");
// The grandchildren hold the pipes for 15 s; every case below must settle well before that (the bound is 10 s, loose for CI).
const HOLD_MS = 15_000;
const BOUND_MS = 10_000;

// @spec CTRL-STACK-021
test("a streamed exec whose program ignores SIGTERM gets SIGKILL after the grace and settles while a grandchild holds its pipes", async () => {
  const chunks: Array<[string, string]> = [];
  const t0 = Date.now();
  await assert.rejects(
    streamExecWith(300, 200)(process.execPath, ["-e", holder(HOLD_MS, "process.on('SIGTERM', () => {}); setInterval(() => {}, 1000);")], { env: process.env, timeoutMs: 300, onOutput: (c, s) => chunks.push([c, s]) }),
    (err: { killed?: boolean; signal?: string }) => err.killed === true && err.signal === "SIGKILL",
  );
  assert.ok(Date.now() - t0 < BOUND_MS, `settled after ${Date.now() - t0} ms`);
  assert.deepEqual(chunks[0], ["started\n", "stdout"]);
});

// @spec CTRL-STACK-021
test("a streamed exec whose program exits on SIGTERM settles at the timeout while a grandchild holds its pipes", async () => {
  const t0 = Date.now();
  await assert.rejects(
    streamExecWith(60_000, 200)(process.execPath, ["-e", holder(HOLD_MS, "setInterval(() => {}, 1000);")], { env: process.env, timeoutMs: 300, onOutput: () => {} }),
    (err: { killed?: boolean; signal?: string }) => err.killed === true && err.signal === "SIGTERM",
  );
  assert.ok(Date.now() - t0 < BOUND_MS, `settled after ${Date.now() - t0} ms, without waiting for the kill grace or the grandchild`);
});

// @spec CTRL-STACK-021
test("a streamed exec whose program exits 0 on its own resolves while a grandchild holds its pipes", async () => {
  const t0 = Date.now();
  const r = await streamExecWith(60_000, 200)(process.execPath, ["-e", holder(HOLD_MS, "setTimeout(() => process.exit(0), 100);")], { env: process.env, timeoutMs: 60_000, onOutput: () => {} });
  assert.ok(Date.now() - t0 < BOUND_MS, `settled after ${Date.now() - t0} ms`);
  assert.ok(r.stdout.includes("started"));
});

// ---- BuildProgress: pulled images ----

/** Captured from `docker compose --progress json pull` (Compose 5.6.1) of `alpine:3.19` and `busybox:1.36`: the same events `up` writes while it pulls a missing image. */
const pulled = (): BuildEvent[] => fixture("pull-two", "stderr");

// @spec CTRL-STACK-054
test("pull: each image Compose pulls is a pulling row from its Pulling event, before any build step", () => {
  const p = new BuildProgress(["redis"]);
  const evs = pulled();
  p.push(evs[0]!);
  p.push(evs[1]!);
  assert.deepEqual(p.rows().map((r) => [r.service, r.state]), [["busybox", "pulling"], ["alpine", "pulling"]]);
});

// @spec CTRL-STACK-054
test("pull: layer events sum to downloaded and size over the layers whose size is known; Pulled marks the row pulled", () => {
  const p = new BuildProgress(["redis"]);
  const evs = pulled();
  const midway = evs.findIndex((e) => e.type === "compose" && e.text === "Downloading" && e.current === 3145728);
  feed(p, evs.slice(0, midway + 1));
  const alpine = p.rows().find((r) => r.service === "alpine")!;
  assert.deepEqual([alpine.state, alpine.current, alpine.downloaded, alpine.size], ["pulling", "Downloading", 5096 + 3145728, 5096 + 3419815]);
  // busybox's layers never said their size: no amounts.
  const busybox = p.rows().find((r) => r.service === "busybox")!;
  assert.deepEqual([busybox.state, busybox.downloaded, busybox.size], ["pulled", undefined, undefined]);
  feed(p, evs.slice(midway + 1));
  const done = p.rows().find((r) => r.service === "alpine")!;
  assert.deepEqual([done.state, done.downloaded, done.size], ["pulled", 5096 + 3419815, 5096 + 3419815]);
});

// @spec CTRL-STACK-054
test("pull: the image resolves to a known service like a built image; an existing row is kept; an Error status fails the row", () => {
  const p = new BuildProgress(["tts-pocket", "redis"]);
  p.push({ type: "compose", id: "Image docker.io/library/cohost-tts-pocket:4.0.1", status: "Working", text: "Pulling" });
  p.push({ type: "compose", id: "Image redis:8.10.3-alpine", status: "Working", text: "Pulling" });
  p.push({ type: "compose", id: "Image redis:8.10.3-alpine", status: "Error", text: "Error" });
  p.push({ type: "compose", id: "Image redis:8.10.3-alpine", status: "Done", text: "Pulled" });
  assert.deepEqual(p.rows().map((r) => [r.service, r.state]), [["tts-pocket", "pulling"], ["redis", "failed"]]);
});

// @spec CTRL-STACK-024, CTRL-STACK-054
test("pull: the first Container event marks a row still pulling pulled", () => {
  const p = new BuildProgress(["redis", "voice"]);
  p.push({ type: "compose", id: "Image redis:8.10.3-alpine", status: "Working", text: "Pulling" });
  p.push(container("cohost-voice-1"));
  assert.deepEqual(p.rows().map((r) => [r.service, r.state]), [["redis", "pulled"], ["voice", "started"]]);
});

// ---- BuildProgress: container lifecycle ----

/** Captured from `docker compose --dry-run --progress json up -d` (Compose 5.6.1) of a redis with a healthcheck and an app that waits for it healthy: the container events `up` writes, with nothing created. */
const dryUp = (): BuildEvent[] => fixture("dry-up", "stderr");
const states = (p: BuildProgress) => p.rows().map((r) => [r.service, r.state]);

// @spec CTRL-STACK-024
test("lifecycle: a service with no build or pull gets its row from its first Container event and follows creating, created, starting, started, waiting, healthy", () => {
  const p = new BuildProgress(["redis", "app"]);
  const seen: string[][] = [];
  for (const e of dryUp()) {
    p.push(e);
    const redis = p.rows().find((r) => r.service === "redis");
    if (redis && seen.at(-1)?.[0] !== redis.state) seen.push([redis.state]);
  }
  assert.deepEqual(seen.flat(), ["creating", "created", "starting", "started", "waiting", "healthy"]);
  assert.deepEqual(states(p), [["redis", "healthy"], ["app", "started"]], "rows in first-seen order; networks make none");
  assert.equal(p.rows()[0]!.step, undefined);
});

// @spec CTRL-STACK-024
test("lifecycle: a built or pulled row continues through its container's events; Recreate and Running count as creating and started", () => {
  const p = new BuildProgress(["voice", "redis"]);
  p.push(vtx("sha256:i", "[voice internal] load", { started: T0 }));
  p.push(vtx("sha256:a", "[voice 1/1] RUN make", { started: T0, completed: T1 }));
  p.push({ type: "compose", id: "Image redis:8.10.3-alpine", status: "Working", text: "Pulling" });
  p.push({ type: "compose", id: "Container cohost-voice-1", status: "Working", text: "Recreate" });
  assert.deepEqual(states(p), [["voice", "creating"], ["redis", "pulled"]]);
  p.push({ type: "compose", id: "Container cohost-voice-1", status: "Done", text: "Recreated" });
  p.push({ type: "compose", id: "Container cohost-redis-1", status: "Done", text: "Running" });
  assert.deepEqual(states(p), [["voice", "created"], ["redis", "started"]]);
  p.push({ type: "compose", id: "Container cohost-voice-1", status: "Working", text: "Stopping" });
  assert.deepEqual(states(p), [["voice", "created"], ["redis", "started"]], "another text changes no row");
});

// @spec CTRL-STACK-024, CTRL-STACK-039
test("lifecycle: an Error status fails the row with Compose's text and details; a failed row stays failed; an unknown container is a row under its name", () => {
  const e = decodeBuildLine('{"id":"Container cohost-chat-1","status":"Error","text":"dependency failed to start","details":"container cohost-redis-1 is unhealthy"}', "stderr")!;
  assert.deepEqual(e, { type: "compose", id: "Container cohost-chat-1", status: "Error", text: "dependency failed to start", details: "container cohost-redis-1 is unhealthy" });
  const p = new BuildProgress(["chat"]);
  p.push(e);
  assert.deepEqual(p.rows().map((r) => [r.service, r.state, r.detail]), [["chat", "failed", "dependency failed to start: container cohost-redis-1 is unhealthy"]]);
  p.push({ type: "compose", id: "Container cohost-chat-1", status: "Done", text: "Started" });
  assert.equal(p.rows()[0]!.state, "failed");
  p.push({ type: "compose", id: "Container cohost-chat-1", status: "Error", text: "Error" });
  assert.equal(p.rows()[0]!.detail, "dependency failed to start: container cohost-redis-1 is unhealthy", "the first failure's text is kept");
  p.push({ type: "compose", id: "Container stray-thing", status: "Working", text: "Creating" });
  assert.deepEqual(states(p).at(-1), ["stray-thing", "creating"]);
});
