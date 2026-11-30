// The Body page's model: what it does with each event the page receives, whatever screen is open (design: The Body page).
import "./helpers/dom";
import { afterEach, test } from "node:test";
import assert from "node:assert/strict";
import { act, makeApp } from "./helpers/render";
import { bodyModel } from "../../ui/src/screens/body/model";
import { GLITCH } from "../../ui/src/screens/body/motion";

const realMatchMedia = window.matchMedia;
afterEach(() => { window.matchMedia = realMatchMedia; });

function setup() {
  const app = makeApp();
  app.rt.feed.start();
  act(() => { app.socket().open(); });
  const model = bodyModel(app.rt.feed, app.rt.now, app.rt);
  let n = 0;
  const send = (type: string, data: Record<string, unknown> = {}, extra: Record<string, unknown> = {}) =>
    act(() => { app.socket().message({ id: `m${++n}-0`, type, ts: app.clock.now, source: "t", data, ...extra }); });
  return { app, model, send };
}

// @spec DASH-BODY-016, DASH-BODY-043
test("a burst of live lines plays at most three glitch flashes in any one second", () => {
  const { app, model, send } = setup();
  for (let i = 0; i < 6; i++) { send("brain.say", { id: `l${i}`, text: "hi", emotion: "happy", reason: "x" }); app.clock.tick(100); }
  assert.equal(GLITCH.length, 1);
  assert.equal(model.state.get().glitches, 3, "the fourth and later glitches in the second are skipped");
  app.clock.tick(1000);
  send("voice.failed", { id: "l9", seq: 0, sink: "discord", reason: "x" });
  assert.equal(model.state.get().glitches, 4, "a second later the glitch plays again");
});

// @spec DASH-BODY-016
test("the boot flicker counts toward the same budget", () => {
  const { app, model, send } = setup();
  model.booted(app.clock.now);
  send("brain.say", { id: "a", text: "hi", emotion: "happy", reason: "x" });
  send("brain.say", { id: "b", text: "hi", emotion: "happy", reason: "x" });
  assert.equal(model.state.get().glitches, 1, "boot flashes at 0 and 500 ms leave room for one glitch");
});

// @spec DASH-BODY-FLOW-021
test("no packet is kept while no figure draws them, and a figure that attaches starts with none in flight", () => {
  const { model, send } = setup();
  send("chat.message", { user: "a", text: "x" });
  assert.equal(model.queue.packets().length, 0, "nothing draws them: no packet");
  const detach = model.attach();
  send("chat.message", { user: "a", text: "y" });
  assert.equal(model.queue.packets().length, 1);
  detach();
  send("chat.message", { user: "a", text: "z" });
  assert.equal(model.queue.packets().length, 1, "detached: nothing new is queued");
  const again = model.attach();
  assert.equal(model.queue.packets().length, 0, "a figure that attaches drops the stale packets");
  again();
});

// @spec DASH-BODY-FLOW-018
test("under reduced motion a route is a static highlight and a pulse marks its part, nothing throws", () => {
  window.matchMedia = ((q: string) => ({ matches: q.includes("reduce"), media: q, onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false })) as unknown as typeof window.matchMedia;
  const { model, send } = setup();
  const detach = model.attach();
  for (const t of ["brain.status", "service.lifecycle", "inject.request", "inject.result", "avatar.state", "voice.stop"]) send(t, {});
  assert.equal(model.state.get().highlight, undefined, "a pulse is not a route highlight");
  assert.equal(model.state.get().marked, "mouth", "the last pulse marks its part");
  send("chat.message", { user: "a", text: "x" });
  assert.equal(model.state.get().highlight?.kind, "route");
  assert.equal(model.queue.packets().length, 0, "no packet travels");
  detach();
});

// @spec DASH-BODY-039
test("the counted key numbers are re-read at most once a second", () => {
  const { app, model, send } = setup();
  send("vision.summary", { text: "a" });
  const first = model.state.get().counted;
  send("vision.summary", { text: "b" });
  send("vision.summary", { text: "c" });
  assert.equal(model.state.get().counted, first, "within the second: no re-read");
  app.clock.tick(1000);
  assert.ok(model.state.get().counted > first, "a second later: one re-read");
});

// @spec DASH-BODY-FLOW-010
test("Mouth stops speaking 300 s after a line's last activity even when no other event arrives", () => {
  const { app, model, send } = setup();
  send("brain.say", { id: "a", text: "x", emotion: "happy", reason: "x", more: true });
  send("voice.playing", { id: "a", seq: 0, sink: "discord" });
  assert.equal(model.state.get().speaking, true);
  act(() => { app.clock.tick(299_000); });
  assert.equal(model.state.get().speaking, true);
  act(() => { app.clock.tick(1_000); });
  assert.equal(model.state.get().speaking, false, "the timeout ended it with no event");
});

// @spec DASH-BODY-FLOW-010
test("events of the connect replay never make Mouth speak", () => {
  const { model, send } = setup();
  send("brain.say", { id: "r", text: "x", emotion: "happy", reason: "x", more: true }, { replay: true });
  send("voice.playing", { id: "r", seq: 0, sink: "discord" }, { replay: true });
  assert.equal(model.state.get().speaking, false);
});

// @spec DASH-BODY-FLOW-010
test("an unrelated event does not push back a line's 300 s end", () => {
  const { app, model, send } = setup();
  send("brain.say", { id: "a", text: "x", emotion: "happy", reason: "x", more: true });
  send("voice.playing", { id: "a", seq: 0, sink: "discord" });
  act(() => { app.clock.tick(299_000); });
  send("chat.message", { user: "b", text: "unrelated" });
  assert.equal(model.state.get().speaking, true);
  act(() => { app.clock.tick(1_000); });
  assert.equal(model.state.get().speaking, false, "ended 300 s after the line's own last activity");
});

// @spec DASH-BODY-FLOW-022
test("a preview's voice.playing never makes Mouth speak", () => {
  const { model, send } = setup();
  send("brain.say", { id: "p", text: "x", emotion: "happy", reason: "operator", route: ["dashboard"], preview: true });
  send("voice.playing", { id: "p", seq: 0, sink: "dashboard", preview: true });
  assert.equal(model.state.get().speaking, false);
});
