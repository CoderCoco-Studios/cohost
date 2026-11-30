// The Mouth lab's correlated say timeline (say leaf, The say path, Line id; body leaf, The correlated say timeline): the page
// mints the line id, registers it before it sends, and builds one timeline per line from the `/ws` events of that id.
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { act, screen, userEvent, within, type TestApp } from "./helpers/render";
import { boot, frame, go, inLab, section, settle } from "./body-fixture";
import { FakeAudio } from "./helpers/fakes";
import { LINE_TIMEOUT_MS, mintLineId, SAY_KEPT } from "../../ui/src/state/say";
import { RECONNECT_MS } from "../../ui/src/state/feed";

const UUID4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
type Reply = { status?: number; json?: unknown; text?: string };
/** Answers a say as the dashboard does: 202 with the line id it was sent (DASH-SAY-001). */
const echoId = (call: { body?: string }): Reply => ({ status: 202, json: { id: (JSON.parse(call.body!) as { id: string }).id } });

function start(reply: (call: { body?: string }) => Reply | Promise<Reply> = echoId, over: Parameters<typeof boot>[2] = {}) {
  const { app } = boot("#body/mouth", (a) => { a.fetch.on("POST /control", reply); a.fetch.on("POST /sink", { status: 204 }); }, over);
  inLab("Mouth");
  return app;
}
const ids = (app: TestApp) => app.fetch.callsTo("POST /control").map((c) => (JSON.parse(c.body!) as { id: string }).id);
async function send(text: string): Promise<void> {
  const user = userEvent.setup();
  const box = within(section("Give it a line")).getByRole("textbox", { name: /line/i });
  await user.clear(box); // a failed send keeps its text
  await user.type(box, text);
  await user.click(within(section("Give it a line")).getByRole("button", { name: "Say on stream" }));
  await settle();
}
const timelines = () => within(section("What happened")).queryAllByRole("article");
const timeline = (text: string) => within(section("What happened")).getByRole("article", { name: `Line "${text}"` });
/** A step's accessible name, "<name>: <time>", by its name; in a sink's group when `sink` names it. */
const step = (t: HTMLElement, name: string) => within(t).getAllByRole("listitem").find((li) => li.getAttribute("aria-label")?.startsWith(`${name}:`));
const stepTime = (t: HTMLElement, name: string) => step(t, name)?.getAttribute("aria-label")?.slice(name.length + 2);
const group = (t: HTMLElement, name: string | RegExp) => within(t).getByRole("group", { name });

// @spec DASH-SAY-010
test("the page mints a UUID version 4 and registers it before it sends, so an event that beats the HTTP answer already matches", async () => {
  let release!: () => void;
  const app = start((call) => new Promise((r) => { release = () => r(echoId(call)); }));
  await send("hello chat");
  const [id] = ids(app);
  assert.match(id!, UUID4);
  const t = timeline("hello chat");
  assert.equal(stepTime(t, "Sent"), "waiting", "the 202 has not come back");
  frame(app, "brain.say", { id, text: "hello chat", emotion: "neutral", reason: "operator" });
  assert.equal(stepTime(timeline("hello chat"), "Brain"), "+0 ms", "the brain.say that came first is matched");
  await act(async () => { release(); });
  await settle();
  assert.doesNotMatch(stepTime(timeline("hello chat"), "Sent")!, /^(\+|waiting)/, "Sent is the page's clock");
  // Every send mints a new id.
  await send("again");
  assert.notEqual(ids(app)[1], id);
  assert.match(mintLineId(), UUID4);
});

// @spec DASH-SAY-011
test("What happened draws one timeline per line sent, newest first, keeps the last 10, and keeps them across labs", async () => {
  const app = start();
  for (let i = 1; i <= SAY_KEPT + 1; i++) await send(`line ${i}`);
  assert.equal(ids(app).length, SAY_KEPT + 1);
  const names = timelines().map((t) => t.getAttribute("aria-label"));
  assert.equal(names.length, SAY_KEPT);
  assert.equal(names[0], `Line "line ${SAY_KEPT + 1}"`, "newest first");
  assert.ok(!names.includes('Line "line 1"'), "the oldest was dropped");
  go("#body/eyes");
  go("#body/mouth");
  assert.equal(timelines().length, SAY_KEPT, "page state, kept while the page lives");
  // Events of another line, or of the dropped one, change nothing.
  frame(app, "brain.say", { id: ids(app)[0], text: "line 1", emotion: "neutral", reason: "operator" });
  frame(app, "brain.say", { id: "someone-else", text: "x", emotion: "neutral" });
  assert.equal(timelines().length, SAY_KEPT);
});

/** Sends `text` and plays its line through: brain at `t0`, audio at +400 ms, the sinks' reports given. */
async function played(app: TestApp, text: string, reports: [type: string, data: Record<string, unknown>, at: number][]) {
  await send(text);
  const id = ids(app).at(-1)!;
  const t0 = 1_800_000_000_000;
  frame(app, "brain.say", { id, text, emotion: "neutral", reason: "operator" }, { ts: t0 });
  frame(app, "voice.utterance", { id, seq: 0, text, emotion: "neutral", durationMs: 1800, envelopeHz: 50, envelope: [], audioUrl: `/audio/${id}-0.wav`, sampleRate: 24000 }, { ts: t0 + 400 });
  for (const [type, data, at] of reports) frame(app, type, { id, seq: 0, ...data }, { ts: t0 + at });
  return timeline(text);
}

// @spec DASH-SAY-012, DASH-SAY-015
test("a timeline shows Sent, Brain, Audio and a step group per sink, each step timed after the brain.say with a bar scaled to the slowest", async () => {
  const app = start();
  const t = await played(app, "both", [
    ["voice.playing", { sink: "discord" }, 1900],
    ["voice.playing", { sink: "dashboard" }, 2000],
    ["voice.done", { sink: "discord" }, 3900],
    ["voice.done", { sink: "dashboard", interrupted: true, spokenText: "bo", unsaidText: "th" }, 2500],
  ]);
  const order = within(t).getAllByRole("listitem").map((li) => li.getAttribute("aria-label")!.split(":")[0]);
  assert.deepEqual(order, ["Sent", "Brain", "Audio", "Playing", "Done", "Playing", "Done"]);
  assert.equal(stepTime(t, "Brain"), "+0 ms");
  assert.match(step(t, "Brain")!.textContent!, /reason operator/);
  assert.equal(stepTime(t, "Audio"), "+400 ms");
  assert.match(step(t, "Audio")!.textContent!, /1\.8 s of audio/, "the clip length as a length");
  const discord = group(t, "discord");
  assert.equal(stepTime(discord, "Playing"), "+1900 ms");
  assert.equal(stepTime(discord, "Done"), "+3900 ms");
  assert.match(step(discord, "Done")!.textContent!, /finished playing/);
  assert.match(step(group(t, "Another dashboard page or the OBS sink page"), "Done")!.textContent!, /interrupted/);
  const bar = (li: HTMLElement) => (li.querySelector(".bar") as HTMLElement).style.width;
  assert.equal(bar(step(discord, "Done")!), "100%", "the slowest step's bar is full");
  assert.equal(bar(step(t, "Brain")!), "0%");
  assert.ok(!stepTime(t, "Sent")!.startsWith("+"), "Sent is never subtracted from a host time");
});

// @spec DASH-SAY-012, DASH-SAY-013
test("an output's fallback shows as its fallback clip with the reason and text, a final done says so, and virtual, mouth and error are named as such", async () => {
  const app = start();
  // Mouth's real order for a fallback (MOUTH): playing of the fallback clip, then failed with the fallback, then done.
  const t = await played(app, "gave up", [
    ["voice.playing", { sink: "mouth" }, 500],
    ["voice.done", { sink: "mouth" }, 500],
    ["voice.playing", { sink: "discord" }, 700],
    ["voice.failed", { sink: "discord", reason: "connection lost", fallback: { clip: "f.wav", text: "Hang on." } }, 700],
    ["voice.done", { sink: "discord" }, 1700],
    ["voice.playing", { sink: "dashboard" }, 900],
    ["voice.done", { sink: "dashboard", final: true }, 1000],
  ]);
  const discord = group(t, "discord");
  assert.match(step(discord, "Fallback")!.textContent!, /fallback clip/, "the playing of a fallback is the fallback clip");
  assert.equal(step(discord, "Playing"), undefined);
  assert.match(step(discord, "Failed")!.textContent!, /connection lost.*"Hang on\."/);
  assert.match(step(group(t, "Another dashboard page or the OBS sink page"), "Done")!.textContent!, /final/);
  assert.ok(group(t, /^Mouth: no selected output was running/), "the mouth report and a dashboard page's playing shown together");
  const v = await played(app, "unclaimed", [["voice.playing", { sink: "virtual" }, 500], ["voice.done", { sink: "virtual" }, 500]]);
  assert.ok(group(v, /virtual sink/));
  // Voice's real report of a synthesis failure: a done from the error sink, final, with no utterance (VOICE-SINK-006).
  await send("broken");
  const id = ids(app).at(-1)!;
  frame(app, "brain.say", { id, text: "broken", emotion: "neutral", reason: "operator" });
  frame(app, "voice.done", { id, seq: 0, sink: "error", final: true });
  const e = timeline("broken");
  assert.match(step(group(e, /Synthesis failure/), "Done")!.textContent!, /no audio/);
  assert.equal(e.querySelector(".say-verdict")!.textContent, "Not spoken: synthesis failed.");
  assert.ok(!e.textContent!.includes("waiting"), "the line has ended");
});

// @spec DASH-SAY-013, DASH-SAY-014
test("a line that really started and then got stuck is spoken there: a fallback after a real playing does not relabel its start", async () => {
  const app = start();
  // MOUTH-PLAY-011 then MOUTH-FALL-002: the line's own playing, then the fallback clip's playing, then failed with the fallback.
  const t = await played(app, "stuck", [
    ["voice.playing", { sink: "discord" }, 600],
    ["voice.playing", { sink: "discord" }, 12_600],
    ["voice.failed", { sink: "discord", reason: "playback stuck", fallback: { clip: "f.wav", text: "Hang on." } }, 12_600],
    ["voice.done", { sink: "discord" }, 13_600],
  ]);
  assert.equal(t.querySelector(".say-verdict")!.textContent, "Spoken on discord; audio started 0.6 s after the brain took the line.");
  const discord = group(t, "discord");
  assert.equal(stepTime(discord, "Playing"), "+600 ms", "the real start keeps its name");
  assert.equal(step(discord, "Fallback"), undefined);
  assert.match(step(discord, "Failed")!.textContent!, /playback stuck.*"Hang on\."/);
});

// @spec DASH-SAY-016, DASH-SAY-019
test("a sink that played and then gave up with no fallback has ended: the timeline stops waiting without a done", async () => {
  const app = start();
  // MOUTH-PLAY-011 with no eligible clip: the line's playing, then a failed without a fallback, and no done.
  const t = await played(app, "stuck, no clip", [
    ["voice.playing", { sink: "discord" }, 600],
    ["voice.failed", { sink: "discord", reason: "playback stuck" }, 12_600],
  ]);
  assert.equal(t.querySelector(".say-verdict")!.textContent, "Spoken on discord; audio started 0.6 s after the brain took the line.");
  assert.ok(!t.textContent!.includes("waiting"), "nothing waits: the sink has ended");
  assert.equal(stepTime(group(t, "discord"), "Done"), undefined, "no Done step is promised");
});

// @spec DASH-SAY-013, DASH-SAY-014
test("a dashboard report is this tab when this page played the line, and another dashboard page or the OBS sink page otherwise", async () => {
  FakeAudio.reset();
  const app = start(echoId, { createAudio: (src: string) => new FakeAudio(src) as unknown as HTMLAudioElement });
  act(() => { app.rt.audio.enable(); });
  const t0 = 1_800_000_000_000;
  await send("here");
  const id = ids(app).at(-1)!;
  frame(app, "brain.say", { id, text: "here", emotion: "neutral", reason: "operator" }, { ts: t0 });
  frame(app, "voice.utterance", { id, seq: 0, text: "here", emotion: "neutral", durationMs: 900, envelopeHz: 50, envelope: [], audioUrl: `/audio/${id}-0.wav`, sampleRate: 24000 }, { ts: t0 + 300 });
  await settle();
  assert.ok(app.fetch.callsTo("POST /sink").some((c) => JSON.parse(c.body!).event === "playing"), "this tab played it");
  frame(app, "voice.playing", { id, seq: 0, sink: "dashboard" }, { ts: t0 + 1200 });
  const t = timeline("here");
  assert.ok(group(t, "This tab"));
  assert.equal(t.querySelector(".say-verdict")!.textContent, "Spoken in this tab; audio started 1.2 s after the brain took the line.");
});

// @spec DASH-SAY-014
test("each timeline says in one sentence whether the line was spoken and where, or why not", async () => {
  const app = start();
  const verdict = (t: HTMLElement) => t.querySelector(".say-verdict")!.textContent;
  assert.equal(verdict(await played(app, "a", [["voice.playing", { sink: "discord" }, 1900], ["voice.playing", { sink: "dashboard" }, 2100]])),
    "Spoken on discord and on another dashboard page or the OBS sink page; audio started 1.9 s after the brain took the line.");
  assert.equal(verdict(await played(app, "b", [["voice.playing", { sink: "virtual" }, 100], ["voice.done", { sink: "virtual" }, 100]])),
    "Not spoken: no sink claimed it, so voice released the line.");
  assert.equal(verdict(await played(app, "c", [["voice.playing", { sink: "mouth" }, 100], ["voice.done", { sink: "mouth" }, 100]])),
    "Not spoken by any output: no selected output was running.");
  assert.equal(verdict(await played(app, "d", [
    ["voice.playing", { sink: "discord" }, 100],
    ["voice.failed", { sink: "discord", reason: "connection lost", fallback: { clip: "f", text: "Oops." } }, 100],
    ["voice.done", { sink: "discord" }, 900],
  ])), "Not spoken on discord: the output gave up (connection lost); the fallback line was said instead.");
  assert.equal(verdict(await played(app, "e", [["voice.failed", { sink: "discord", reason: "not connected" }, 100]])),
    "Not spoken on discord: the output gave up (not connected).");
});

// @spec DASH-SAY-016
test("a step not yet reached shows as waiting", async () => {
  const app = start();
  await send("pending");
  const t = timeline("pending");
  for (const name of ["Brain", "Audio", "Playback"]) assert.equal(stepTime(t, name), "waiting", name);
  frame(app, "brain.say", { id: ids(app)[0], text: "pending", emotion: "neutral", reason: "operator" });
  frame(app, "voice.playing", { id: ids(app)[0], seq: 0, sink: "discord" });
  const after = timeline("pending");
  assert.equal(stepTime(after, "Audio"), "waiting");
  assert.equal(stepTime(group(after, "discord"), "Done"), "waiting");
});

// @spec DASH-SAY-016, DASH-SAY-017
test("a send that fails shows Not sent with the status and detail and stops waiting, until an event of the line shows it was sent", async () => {
  const app = start(() => ({ status: 400, text: "a say needs an id that is a UUID version 4" }));
  await send("refused");
  const t = timeline("refused");
  assert.equal(t.querySelector(".say-verdict")!.textContent, "Not sent: 400 a say needs an id that is a UUID version 4");
  assert.equal(stepTime(t, "Brain"), "not reached");
  assert.ok(!t.textContent!.includes("waiting"));
  app.fetch.fail("POST /control");
  await send("offline");
  assert.match(timeline("offline").querySelector(".say-verdict")!.textContent!, /^Not sent: .*network error/);
  // The request reached the dashboard after all (the answer was lost): an event of the line replaces Not sent.
  frame(app, "brain.say", { id: ids(app).at(-1), text: "offline", emotion: "neutral", reason: "operator" });
  const back = timeline("offline");
  assert.equal(back.querySelector(".say-verdict")!.textContent, "Waiting for the line to be spoken.");
  assert.equal(stepTime(back, "Brain"), "+0 ms");
  assert.equal(stepTime(back, "Audio"), "waiting");
  assert.match(step(back, "Sent")!.textContent!, /accepted the line; the answer was lost/, "Sent is reached once an event of the line arrived");
  assert.ok(!["waiting", "not reached"].includes(stepTime(back, "Sent")!), "Sent neither waits nor reads not reached");
  assert.ok(step(back, "Sent")!.classList.contains("say-step") && !step(back, "Sent")!.classList.contains("say-step-pending"));
});

// @spec DASH-SAY-018
test("while the socket is closed a waiting timeline says Connection lost, and the connect replay fills its steps", async () => {
  const app = start();
  await send("through a drop");
  const id = ids(app)[0];
  act(() => { app.socket().serverClose(); });
  assert.ok(within(timeline("through a drop")).getByText("Connection lost"));
  act(() => { app.clock.tick(RECONNECT_MS); });
  assert.equal(app.rt.feed.state.get().status, "connecting");
  assert.ok(within(timeline("through a drop")).getByText("Connection lost"), "still lost while reconnecting");
  act(() => { app.socket().open(); });
  assert.equal(within(timeline("through a drop")).queryByText("Connection lost"), null);
  frame(app, "brain.say", { id, text: "through a drop", emotion: "neutral", reason: "operator" }, { replay: true });
  frame(app, "voice.utterance", { id, seq: 0, text: "x", emotion: "neutral", durationMs: 500, envelopeHz: 50, envelope: [], audioUrl: "/a", sampleRate: 24000 }, { replay: true });
  const t = timeline("through a drop");
  assert.equal(stepTime(t, "Brain"), "+0 ms");
  assert.match(stepTime(t, "Audio")!, /^\+\d+ ms$/);
  // A timeline that is not waiting says nothing about the connection.
  frame(app, "voice.playing", { id, seq: 0, sink: "discord" });
  frame(app, "voice.done", { id, seq: 0, sink: "discord" });
  act(() => { app.socket().serverClose(); });
  assert.equal(within(timeline("through a drop")).queryByText("Connection lost"), null);
});

// @spec DASH-SAY-016, DASH-SAY-019
test("a line with no event for 300 s stops waiting and says it ended without a report; each event restarts the wait, a late one resumes it", async () => {
  const app = start();
  await send("silent");
  const id = ids(app)[0];
  act(() => { app.clock.tick(LINE_TIMEOUT_MS - 1000); });
  frame(app, "brain.say", { id, text: "silent", emotion: "neutral", reason: "operator" });
  act(() => { app.clock.tick(LINE_TIMEOUT_MS - 1000); });
  assert.equal(stepTime(timeline("silent"), "Audio"), "waiting", "the brain.say restarted the wait");
  act(() => { app.clock.tick(1000); });
  const t = timeline("silent");
  assert.match(t.textContent!, /ended without a report/);
  assert.equal(stepTime(t, "Audio"), "not reached", "a step not reached once the timeline stopped waiting");
  assert.ok(!t.textContent!.includes("waiting"));
  // A late event of the line resumes it.
  frame(app, "voice.utterance", { id, seq: 0, text: "silent", emotion: "neutral", durationMs: 500, envelopeHz: 50, envelope: [], audioUrl: "/a", sampleRate: 24000 });
  assert.doesNotMatch(timeline("silent").textContent!, /ended without a report/);
  assert.equal(stepTime(timeline("silent"), "Playback"), "waiting");
  // A line that ended with its report never times out.
  const done = await played(app, "spoken", [["voice.playing", { sink: "discord" }, 100], ["voice.done", { sink: "discord" }, 200]]);
  assert.ok(done);
  act(() => { app.clock.tick(LINE_TIMEOUT_MS + 1); });
  assert.doesNotMatch(timeline("spoken").textContent!, /ended without a report/);
  assert.equal(screen.getAllByText(/ended without a report/).length, 1, "only the resumed line timed out again");
});
