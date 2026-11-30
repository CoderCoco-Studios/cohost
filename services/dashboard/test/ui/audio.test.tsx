import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { createAudio } from "../../ui/src/state/audio";
import { createFeed } from "../../ui/src/state/feed";
import type { FeedEvent } from "../../ui/src/state/types";
import { FakeAudio, FakeClock, FakeSocket } from "./helpers/fakes";

/** What the page posts to `/sink` for one report: the `sink` dependency receives this object (the body of `POST /sink`). */
type Report = { event: string; id: string; seq: number; interrupted?: true; final?: true; spokenText?: string; unsaidText?: string; preview?: true };

function setup(opts: { enabled?: boolean; minted?: string[] } = {}) {
  FakeSocket.reset(); FakeAudio.reset();
  const clock = new FakeClock();
  const feed = createFeed({ url: "ws://x/ws", createSocket: (u) => new FakeSocket(u) as unknown as WebSocket, setTimeout: clock.setTimeout, clearTimeout: clock.clearTimeout, now: () => clock.now });
  feed.start(); FakeSocket.last().open();
  const posts: Report[] = [];
  /** Indexes into `posts` of the reports posted with `keepalive`. */
  const keep = new Set<number>();
  const unload = new EventTarget();
  const audio = createAudio({
    feed, sink: async (r: Report, o?: { keepalive?: boolean }) => { if (o?.keepalive) keep.add(posts.length); posts.push(r); }, createAudio: (src: string) => new FakeAudio(src) as unknown as HTMLAudioElement, enabled: opts.enabled,
    setTimeout: clock.setTimeout, clearTimeout: clock.clearTimeout, target: unload,
    ...(opts.minted ? { minted: (id: string) => opts.minted!.includes(id) } : {}),
  } as unknown as Parameters<typeof createAudio>[0]);
  let n = 0;
  const frame = (type: string, data: Record<string, unknown>, replay = false) =>
    FakeSocket.last().message({ id: `e${++n}-0`, type, ts: 1, source: "t", data, ...(replay ? { replay: true } : {}) } satisfies FeedEvent);
  const utt = (id: string, seq: number, text = `t${seq}`, o: { more?: boolean; replay?: boolean; preview?: boolean } = {}) =>
    frame("voice.utterance", { id, seq, text, durationMs: 10, ...(o.more ? { more: true } : {}), ...(o.preview ? { preview: true, route: ["dashboard"] } : {}) }, o.replay);
  const clause = (id: string, seq: number, text: string, o: { last?: boolean; through?: number } = {}) =>
    frame("brain.clause", { id, seq, text, ...(o.last ? { last: true, through: o.through ?? seq } : {}) });
  const stop = (ids?: string[], replay = false) => frame("voice.stop", { reason: "barge-in", ...(ids ? { ids } : {}) }, replay);
  const flush = () => new Promise((r) => setTimeout(r, 0));
  const clip = (i: number) => FakeAudio.instances[i]!;
  return { audio, posts, utt, clause, stop, flush, clock, clip, unload, keep };
}
const srcs = () => FakeAudio.instances.map((a) => a.src);

// @spec DASH-SAY-UI-012
test("while audio is on, a clause plays /audio/<id>-<seq>.wav, posts playing then done with its id and seq, then the next one plays", async () => {
  const { audio, posts, utt, flush, clip } = setup({ enabled: true });
  utt("u1", 0); utt("u2", 0);
  await flush();
  assert.deepEqual(srcs(), ["/audio/u1-0.wav"]);
  assert.deepEqual(posts, [{ event: "playing", id: "u1", seq: 0 }]);
  clip(0).end();
  await flush();
  assert.deepEqual(posts.slice(0, 2), [{ event: "playing", id: "u1", seq: 0 }, { event: "done", id: "u1", seq: 0 }]);
  assert.equal(clip(1).src, "/audio/u2-0.wav");
  clip(1).fail();
  await flush();
  assert.deepEqual(posts.at(-1), { event: "done", id: "u2", seq: 0 });
  assert.equal(audio.state.get().playing, null);
});

// @spec DASH-SAY-UI-012
test("the key of the audio URL is URL-encoded, so an id with a slash, a question mark or a space cannot change the path", async () => {
  const { utt, flush } = setup({ enabled: true });
  utt("../x?y=1 z#h", 0);
  await flush();
  assert.equal(FakeAudio.instances[0]!.src, `/audio/${encodeURIComponent("../x?y=1 z#h")}-0.wav`);
});

// @spec DASH-SAY-UI-013
test("an utterance delivered in the connect replay is never played and posts nothing", async () => {
  const { posts, utt, flush } = setup({ enabled: true });
  utt("old", 0, "x", { replay: true });
  await flush();
  assert.equal(FakeAudio.instances.length, 0);
  assert.deepEqual(posts, []);
});

// @spec DASH-SAY-UI-046, DASH-SAY-UI-012
test("clauses play in arrival order, one at a time, and the page does not wait for a clause that has not arrived", async () => {
  const { utt, flush, clip } = setup({ enabled: true });
  utt("a", 0, "A0", { more: true }); utt("a", 2, "A2"); utt("b", 0, "B0"); utt("a", 3, "A3");
  await flush();
  assert.equal(FakeAudio.instances.length, 1);
  clip(0).end(); await flush(); // clause 1 of a never arrives: the next clip is a's clause 2, with no wait
  clip(1).end(); await flush();
  clip(2).end(); await flush();
  assert.deepEqual(srcs(), ["/audio/a-0.wav", "/audio/a-2.wav", "/audio/b-0.wav", "/audio/a-3.wav"]);
});

// @spec DASH-SAY-UI-014
test("while audio is off nothing is queued; turning it off by hand drops what has not started", async () => {
  const { audio, utt, flush } = setup({ enabled: false });
  utt("a", 0); utt("b", 0);
  assert.equal(audio.state.get().queued, 0);
  audio.enable();
  utt("c", 0); utt("d", 0); utt("e", 0);
  await flush();
  assert.equal(audio.state.get().queued, 2);
  audio.disable();
  assert.equal(audio.state.get().queued, 0);
  assert.equal(audio.state.get().enabled, false);
});

// @spec DASH-SAY-UI-011
test("a sink page starts with audio on", () => {
  assert.equal(setup({ enabled: true }).audio.state.get().enabled, true);
  assert.equal(setup().audio.state.get().enabled, false);
});

// @spec DASH-SAY-UI-043, DASH-SAY-UI-044
test("a streamed line is open from the page's own playing post for clause 0; a closing clause drops the queued clauses above through, and when through has finished the line has ended and gets nothing", async () => {
  const { posts, utt, clause, stop, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("L", 1, "B"); utt("L", 2, "C"); utt("L", 3, "D");
  await flush();
  clip(0).end(); await flush();
  clause("L", 4, "", { last: true, through: 1 });
  clip(1).end(); await flush();
  assert.deepEqual(srcs(), ["/audio/L-0.wav", "/audio/L-1.wav"], "clauses 2 and 3 are above through and never play");
  const before = posts.length;
  stop(); await flush();
  assert.equal(posts.length, before, "an ended line gets nothing");
});

// @spec DASH-SAY-UI-044
test("when through has already finished at the closing clause the line ends at once, and a later clause of it is dropped", async () => {
  const { posts, utt, clause, stop, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("L", 1, "B");
  await flush();
  clip(0).end(); await flush(); clip(1).end(); await flush();
  clause("L", 2, "", { last: true, through: 1 });
  utt("L", 2, "late");
  await flush();
  assert.equal(FakeAudio.instances.length, 2);
  const before = posts.length;
  stop(); await flush();
  assert.equal(posts.length, before);
});

// @spec DASH-SAY-UI-044
test("a line with no clause activity ends after 300 s: a stop at 299 s gets an interrupted done, a stop at 300 s gets nothing", async () => {
  for (const [ms, expected] of [[299_000, 1], [300_000, 0]] as const) {
    const { posts, utt, stop, flush, clip, clock } = setup({ enabled: true });
    utt("L", 0, "A", { more: true });
    await flush();
    clip(0).end(); await flush();
    const before = posts.length;
    clock.tick(ms); stop(); await flush();
    assert.equal(posts.length - before, expected, `after ${ms} ms`);
  }
});

// @spec DASH-SAY-UI-045
test("a line whose clause 0 the page did not play (audio off, or only in the replay) is skipped: later clauses never play and nothing is posted", async () => {
  const { audio, posts, utt, stop, flush } = setup({ enabled: false });
  utt("off", 0, "A", { more: true });
  audio.enable();
  utt("off", 1, "B"); utt("rep", 0, "A", { more: true, replay: true }); utt("rep", 1, "B");
  stop(); await flush();
  assert.equal(FakeAudio.instances.length, 0);
  assert.deepEqual(posts, []);
});

// @spec DASH-SAY-UI-047, DASH-SAY-UI-048, DASH-SAY-UI-050
test("a live voice.stop naming a line drops its queued and later clauses, stops its clip and posts one interrupted done with the split; other lines stay queued", async () => {
  const { posts, utt, stop, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A.", { more: true }); utt("L", 1, "one two three four"); utt("L", 2, "C."); utt("M", 0, "other");
  await flush();
  clip(0).end(); await flush(); // clause 1 plays now
  clip(1).currentTime = 5; clip(1).duration = 10;
  const before = posts.length;
  stop(["L"]); await flush();
  assert.equal(clip(1).paused, true);
  assert.deepEqual(posts.slice(before).filter((p) => p.id === "L"), [{ event: "done", id: "L", seq: 1, interrupted: true, spokenText: "A. one two", unsaidText: "three four C." }]);
  utt("L", 3, "late"); await flush();
  assert.equal(srcs().includes("/audio/L-3.wav"), false);
  assert.deepEqual(posts.slice(before).filter((p) => p.id === "M"), [{ event: "playing", id: "M", seq: 0 }]);
  assert.equal(srcs().at(-1), "/audio/M-0.wav");
});

// @spec DASH-SAY-UI-047
test("a voice.stop naming no line covers every line", async () => {
  const { posts, utt, stop, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("M", 0, "B");
  await flush();
  stop(); await flush();
  assert.equal(clip(0).paused, true);
  assert.equal(FakeAudio.instances.length, 1, "the queued line was dropped");
  assert.equal(posts.filter((p) => p.interrupted).length, 1);
});

// @spec DASH-SAY-UI-049
test("a stop between two clauses of a line the page started posts the interrupted done for the last clause it played; a line it never started gets nothing", async () => {
  const { posts, utt, stop, flush, clip } = setup({ enabled: true });
  utt("L", 0, "First.", { more: true });
  await flush();
  clip(0).end(); await flush();
  const before = posts.length;
  stop(["L", "never"]); await flush();
  const sent = posts.slice(before);
  assert.equal(sent.length, 1);
  assert.deepEqual({ ...sent[0], unsaidText: sent[0]!.unsaidText ?? "" }, { event: "done", id: "L", seq: 0, interrupted: true, spokenText: "First.", unsaidText: "" });
});

// @spec DASH-SAY-UI-053
test("a voice.stop delivered in the connect replay is ignored", async () => {
  const { posts, utt, stop, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true });
  await flush();
  stop(undefined, true); await flush();
  assert.equal(clip(0).paused, false);
  assert.deepEqual(posts, [{ event: "playing", id: "L", seq: 0 }]);
});

// @spec DASH-SAY-UI-051
test("switching audio off by hand posts one final done for an open line with the seq of the first clause it will not play", async () => {
  const { audio, posts, utt, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true });
  await flush();
  clip(0).end(); await flush(); // clause 0 finished, clause 1 not here yet
  audio.disable(); audio.disable();
  await flush();
  const finals = posts.filter((p) => p.final);
  assert.deepEqual(finals, [{ event: "done", id: "L", seq: 1, final: true }]);
});

// @spec DASH-SAY-UI-051
test("switching audio off posts nothing for a queued utterance of a line that is not open", async () => {
  const { audio, posts, utt, flush } = setup({ enabled: true });
  utt("A", 0); utt("N", 0, "queued only");
  await flush();
  audio.disable(); await flush();
  assert.equal(posts.some((p) => p.id === "N"), false);
});

// @spec DASH-SAY-UI-051
test("unloading the page posts one final done for an open line, once", async () => {
  const { posts, utt, flush, clip, unload } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("L", 1, "B");
  await flush();
  clip(0).end(); await flush();
  clip(1).end(); await flush();
  unload.dispatchEvent(new Event("pagehide")); unload.dispatchEvent(new Event("pagehide"));
  assert.deepEqual(posts.filter((p) => p.final), [{ event: "done", id: "L", seq: 2, final: true }]);
});

// @spec DASH-SAY-UI-052, DASH-SAY-UI-022
test("a refused clause of an open line turns audio off, drops only that line's queue, keeps other utterances and posts final for the refused clause", async () => {
  const { audio, posts, utt, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("L", 1, "B"); utt("L", 2, "C"); utt("M", 0, "other");
  await flush();
  FakeAudio.refuse = true;
  clip(0).end(); await flush(); // clause 1 is refused
  assert.equal(audio.state.get().enabled, false);
  assert.deepEqual(posts.at(-1), { event: "done", id: "L", seq: 1, final: true });
  assert.equal(audio.state.get().queued, 1, "only M remains queued");
  FakeAudio.refuse = false;
  audio.enable(); await flush();
  assert.equal(FakeAudio.instances.at(-1)!.src, "/audio/M-0.wav");
});

// @spec DASH-SAY-UI-052, DASH-SAY-UI-022
test("a refused clause 0 posts nothing, because the line was never open on the page", async () => {
  const { audio, posts, utt, flush } = setup({ enabled: true });
  FakeAudio.refuse = true;
  utt("L", 0, "A", { more: true }); utt("M", 0, "B");
  await flush();
  assert.equal(audio.state.get().enabled, false);
  assert.deepEqual(posts, []);
  assert.equal(audio.state.get().queued, 1);
});

// @spec DASH-SAY-UI-044
test("a closing clause read before its own clause does not end the line; the late clause plays and finishes it", async () => {
  const { posts, utt, clause, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true });
  await flush(); clip(0).end(); await flush();
  clause("L", 1, "", { last: true, through: 1 });
  utt("L", 1, "B");
  await flush();
  assert.deepEqual(srcs(), ["/audio/L-0.wav", "/audio/L-1.wav"]);
  clip(1).end(); await flush();
  assert.deepEqual(posts.at(-1), { event: "done", id: "L", seq: 1 });
});

// @spec DASH-SAY-UI-051
test("a replayed clause of an open line ends it with final for the next clause, and a later live clause is dropped", async () => {
  const { posts, utt, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true });
  await flush(); clip(0).end(); await flush();
  utt("L", 1, "B", { replay: true }); await flush();
  assert.deepEqual(posts.at(-1), { event: "done", id: "L", seq: 1, final: true });
  utt("L", 2, "C"); await flush();
  assert.equal(srcs().length, 1);
});

// @spec DASH-SAY-UI-051
test("switching audio off while a clip of an open line plays reports that clip's done, then final for the next clause", async () => {
  const { audio, posts, utt, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); await flush();
  audio.disable(); clip(0).end(); await flush();
  assert.deepEqual(posts, [
    { event: "playing", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 1, final: true },
  ]);
});

// @spec DASH-SAY-UI-045
test("a clause 0 that errors counts as not played: its line is skipped and its later clauses never play", async () => {
  const { posts, utt, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("L", 1, "B");
  await flush();
  clip(0).fail(); await flush();
  assert.deepEqual(posts, [
    { event: "playing", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 1, final: true },
  ]);
  assert.deepEqual(srcs(), ["/audio/L-0.wav"]);
});

// @spec DASH-SAY-UI-012
test("a repeated (line, seq) is ignored, so the clause plays once", async () => {
  const { utt, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("L", 0, "A again", { more: true });
  await flush(); clip(0).end(); await flush();
  assert.deepEqual(srcs(), ["/audio/L-0.wav"]);
});

// @spec DASH-SAY-UI-044
test("the 300 s bound counts from the clip's start, not from when its clause arrived behind another clip", async () => {
  const { posts, utt, stop, flush, clip, clock } = setup({ enabled: true });
  utt("M", 0, "M0");
  utt("L", 0, "A", { more: true });
  await flush();
  clock.tick(299_000);
  clip(0).end(); await flush();
  clock.tick(1_000);
  stop(["L"]); await flush();
  assert.deepEqual(posts.filter((p) => p.id === "L").at(-1), { event: "done", id: "L", seq: 0, interrupted: true, unsaidText: "A" });
});

// @spec DASH-SAY-UI-052, DASH-SAY-UI-051
test("a refusal turns audio off and finishes every other open line with final, since nothing more plays", async () => {
  const { audio, posts, utt, flush, clip } = setup({ enabled: true });
  utt("B", 0, "b0", { more: true }); await flush(); clip(0).end(); await flush();
  FakeAudio.refuse = true;
  utt("A", 0, "a0"); await flush();
  FakeAudio.refuse = false;
  assert.equal(audio.state.get().enabled, false);
  assert.deepEqual(posts.at(-1), { event: "done", id: "B", seq: 1, final: true });
});

// @spec DASH-SAY-UI-051
test("unloading while a clip of an open line plays reports that clip's done and final for the next clause, both with keepalive", async () => {
  const { posts, utt, flush, clip, unload, keep } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); await flush();
  unload.dispatchEvent(new Event("pagehide")); await flush();
  clip(0).end(); await flush();
  assert.deepEqual(posts, [
    { event: "playing", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 1, final: true },
  ]);
  assert.deepEqual([...keep].toSorted(), [1, 2]);
});

// @spec DASH-SAY-UI-045, DASH-SAY-UI-044
test("a clause that errors still counts as finished for the closing clause's through, but its text is not spoken", async () => {
  const { posts, utt, clause, stop, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("L", 1, "B");
  await flush(); clip(0).end(); await flush();
  clip(1).fail(); await flush();
  clause("L", 2, "", { last: true, through: 1 }); await flush();
  const before = posts.length;
  stop(); await flush();
  assert.equal(posts.length, before, "the line ended once clause 1 errored");
});

// @spec DASH-SAY-UI-052, DASH-SAY-UI-051
test("a clause 0 that errors after it played finishes an open line with final for the next clause, and that line is skipped", async () => {
  const { posts, utt, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); utt("L", 1, "B");
  await flush(); clip(0).fail(); await flush();
  assert.deepEqual(posts, [
    { event: "playing", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 1, final: true },
  ]);
  assert.deepEqual(srcs(), ["/audio/L-0.wav"]);
});

// @spec DASH-SAY-UI-047, DASH-SAY-UI-051
test("audio switched off mid-clip, then a live voice.stop for that line: the clip is cut and the interrupted done is the line's last report", async () => {
  const { audio, posts, utt, stop, flush, clip } = setup({ enabled: true });
  utt("L", 0, "A B", { more: true }); await flush();
  audio.disable();
  stop(["L"]); await flush();
  assert.equal(clip(0).paused, true);
  assert.deepEqual(posts.slice(1), [{ event: "done", id: "L", seq: 0, interrupted: true, unsaidText: "A B" }]);
});

// @spec DASH-SAY-UI-051
test("audio switched off mid-clip, then the page unloads: the playing clip's done and the line's final still go out, with keepalive", async () => {
  const { audio, posts, utt, flush, unload, keep } = setup({ enabled: true });
  utt("L", 0, "A", { more: true }); await flush();
  audio.disable();
  unload.dispatchEvent(new Event("pagehide")); await flush();
  assert.deepEqual(posts, [
    { event: "playing", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 0 },
    { event: "done", id: "L", seq: 1, final: true },
  ]);
  assert.deepEqual([...keep].toSorted(), [1, 2]);
});

// @spec DASH-SAY-UI-079
test("turning audio on starts the silent unlock clip within that call, every time", () => {
  FakeSocket.reset(); FakeAudio.reset();
  const feed = createFeed({ url: "ws://x/ws", createSocket: (u) => new FakeSocket(u) as unknown as WebSocket });
  let unlocks = 0;
  const audio = createAudio({ feed, sink: async () => {}, createAudio: (src: string) => new FakeAudio(src) as unknown as HTMLAudioElement, unlock: () => { unlocks++; }, target: new EventTarget() });
  audio.enable();
  assert.equal(unlocks, 1);
  audio.disable();
  audio.enable();
  assert.equal(unlocks, 2);
});

// @spec DASH-BODY-UI-080, DASH-SAY-UI-022
test("a refused clip marks audio as blocked until audio is turned on again", async () => {
  const { audio, utt, flush } = setup({ enabled: true });
  assert.equal(audio.state.get().blocked, false);
  FakeAudio.refuse = true;
  utt("u1", 0);
  await flush(); await flush();
  assert.equal(audio.state.get().enabled, false);
  assert.equal(audio.state.get().blocked, true);
  FakeAudio.refuse = false;
  audio.enable();
  assert.equal(audio.state.get().blocked, false);
});

// @spec DASH-SAY-021
test("a live preview plays only in the page that minted its id, whatever the Audio switch says; a replayed or foreign preview never plays", async () => {
  const off = setup({ enabled: false, minted: ["mine"] });
  off.utt("mine", 0, "hello", { preview: true });
  await off.flush();
  assert.deepEqual(srcs(), ["/audio/mine-0.wav"], "played with audio off: pressing Preview asks to hear it here");
  assert.equal(off.audio.state.get().enabled, false, "the Audio switch is left as it was");
  off.utt("plain", 0);
  await off.flush();
  assert.equal(FakeAudio.instances.length, 1, "a line that is not a preview still waits for audio");

  const on = setup({ enabled: true, minted: ["mine"] });
  on.utt("theirs", 0, "x", { preview: true });
  on.utt("mine", 0, "x", { preview: true, replay: true });
  await on.flush();
  assert.equal(FakeAudio.instances.length, 0, "another page's preview, and one in the connect replay, are not played");
  assert.deepEqual(on.posts, []);

  const sink = setup({ enabled: true });
  sink.utt("mine", 0, "x", { preview: true });
  await sink.flush();
  assert.equal(FakeAudio.instances.length, 0, "a page that mints nothing (the sink view) never plays a preview");
});

// @spec DASH-SAY-022
test("the page posts a preview's playing and done with preview: true, and an ordinary line's without it", async () => {
  const { posts, utt, flush, clip } = setup({ enabled: true, minted: ["p1"] });
  utt("p1", 0, "hi", { preview: true });
  await flush();
  clip(0).end();
  await flush();
  utt("s1", 0);
  await flush();
  assert.deepEqual(posts, [
    { event: "playing", id: "p1", seq: 0, preview: true },
    { event: "done", id: "p1", seq: 0, preview: true },
    { event: "playing", id: "s1", seq: 0 },
  ]);
});

// @spec DASH-SAY-UI-048, DASH-SAY-022
test("a voice.stop that names no lines ends a preview playing in the tab, reported with preview: true", async () => {
  const { posts, utt, stop, flush, clip } = setup({ enabled: false, minted: ["p1"] });
  utt("p1", 0, "one two three four", { preview: true });
  await flush();
  clip(0).currentTime = 5;
  stop();
  await flush();
  assert.equal(clip(0).paused, true);
  assert.deepEqual(posts.at(-1), { event: "done", id: "p1", seq: 0, interrupted: true, spokenText: "one two", unsaidText: "three four", preview: true });
});

// @spec DASH-SAY-025
test("audio.unlock starts the silent clip; a refused preview leaves audio's state alone, reports the refusal and keeps other lines queued", async () => {
  FakeSocket.reset(); FakeAudio.reset();
  const feed = createFeed({ url: "ws://x/ws", createSocket: (u) => new FakeSocket(u) as unknown as WebSocket });
  feed.start(); FakeSocket.last().open();
  let unlocks = 0;
  const refused: string[] = [];
  const posts: Report[] = [];
  const audio = createAudio({
    feed, sink: async (r: Report) => { posts.push(r); }, createAudio: (src: string) => new FakeAudio(src) as unknown as HTMLAudioElement, unlock: () => { unlocks++; },
    target: new EventTarget(), minted: (id: string) => id === "p1", onRefused: (id: string) => { refused.push(id); },
  } as unknown as Parameters<typeof createAudio>[0]);
  audio.unlock();
  assert.equal(unlocks, 1);
  assert.equal(audio.state.get().enabled, false, "unlocking turns no audio on");
  FakeAudio.refuse = true;
  let n = 0;
  const msg = (data: Record<string, unknown>) => FakeSocket.last().message({ id: `r${++n}-0`, type: "voice.utterance", ts: 1, source: "t", data });
  msg({ id: "p1", seq: 0, text: "x", durationMs: 10, preview: true, route: ["dashboard"] });
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(refused, ["p1"]);
  assert.deepEqual(audio.state.get(), { enabled: false, playing: null, queued: 0, blocked: false });
  assert.deepEqual(posts, [], "the preview never opened, so nothing is posted");
});
