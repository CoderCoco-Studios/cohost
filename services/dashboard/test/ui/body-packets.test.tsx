// The packets in flight: the 40-packet cap, Freeze, Slow-mo, the connect replay and the reduced-motion highlights (design:
// The Body page, Event flow).
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { flowRoute } from "../../ui/src/screens/body/flow";
import { HIGHLIGHT_HOLD_MS, PACKET_CAP, SLOWMO_SPEED, createHighlightQueue, createPacketQueue, type Packet } from "../../ui/src/screens/body/packets";
import type { FeedEvent } from "../../ui/src/state/types";

let n = 0;
const chat = (over: Partial<FeedEvent> = {}): FeedEvent => ({ id: `e-${++n}`, type: "chat.message", ts: n, source: "chat", data: { user: "ada", text: "hi" }, ...over });

// @spec DASH-FLOW-016
test("at most 40 packets exist; a packet beyond that removes the oldest", () => {
  assert.equal(PACKET_CAP, 40);
  const q = createPacketQueue();
  const events = Array.from({ length: 45 }, () => chat());
  for (const e of events) q.offer(e);
  const ids = q.packets().map((p) => p.eventId);
  assert.equal(ids.length, 40);
  assert.deepEqual(ids, events.slice(5).map((e) => e.id), "the five oldest went first; the rest keep arrival order");
});

// @spec DASH-FLOW-016, DASH-FLOW-014
test("under Freeze the cap counts the waiting packets with the ones in flight, and still removes the oldest", () => {
  const q = createPacketQueue();
  const flying = Array.from({ length: 30 }, () => chat());
  for (const e of flying) q.offer(e);
  q.setFrozen(true);
  const waiting = Array.from({ length: 15 }, () => chat());
  for (const e of waiting) q.offer(e);
  const all = q.packets();
  assert.equal(all.length, 40);
  assert.deepEqual(all.map((p) => p.eventId), [...flying, ...waiting].slice(5).map((e) => e.id));
  assert.equal(all.filter((p) => p.state === "waiting").length, 15);
  assert.equal(all.filter((p) => p.state === "flying").length, 25);
});

// @spec DASH-FLOW-016, DASH-FLOW-013
test("under Slow-mo the cap is the same", () => {
  const q = createPacketQueue();
  q.setSlowmo(true);
  for (let i = 0; i < 50; i++) q.offer(chat());
  assert.equal(q.packets().length, 40);
});

// @spec DASH-FLOW-014
test("Freeze holds packets in flight where they are and keeps new events waiting; release starts them in arrival order", () => {
  const started: string[] = [];
  const q = createPacketQueue({ onStart: (p: Packet) => started.push(p.eventId) });
  const a = chat();
  q.offer(a);
  assert.deepEqual(started, [a.id], "a packet starts at once when not frozen");
  q.setFrozen(true);
  const later = [chat(), chat(), chat()];
  for (const e of later) q.offer(e);
  assert.deepEqual(started, [a.id], "nothing starts while frozen");
  assert.deepEqual(q.packets().map((p) => [p.eventId, p.state]), [[a.id, "flying"], ...later.map((e) => [e.id, "waiting"])]);
  q.setFrozen(false);
  assert.deepEqual(started, [a.id, ...later.map((e) => e.id)], "released in arrival order");
  assert.ok(q.packets().every((p) => p.state === "flying"));
});

// @spec DASH-FLOW-014
test("a finished packet leaves the queue", () => {
  const q = createPacketQueue();
  const a = chat(), b = chat();
  q.offer(a); q.offer(b);
  q.finish(a.id);
  assert.deepEqual(q.packets().map((p) => p.eventId), [b.id]);
});

// @spec DASH-FLOW-013
test("Slow-mo plays packets at a quarter of their speed while pressed", () => {
  assert.equal(SLOWMO_SPEED, 0.25);
  const q = createPacketQueue();
  assert.equal(q.speed(), 1);
  q.setSlowmo(true);
  assert.equal(q.speed(), 0.25);
  q.setSlowmo(false);
  assert.equal(q.speed(), 1);
});

// @spec DASH-FLOW-017
test("an event of the connect replay draws no packet", () => {
  const q = createPacketQueue();
  q.offer(chat({ replay: true }));
  assert.equal(q.packets().length, 0);
  const live = chat();
  q.offer(live);
  assert.deepEqual(q.packets().map((p) => p.eventId), [live.id]);
});

// @spec DASH-FLOW-001, DASH-FLOW-007
test("a packet carries flowRoute's answer, and an event flowRoute draws nothing for adds no packet", () => {
  const q = createPacketQueue();
  q.offer({ id: "x-1", type: "tool.catalog", ts: 1, source: "tools", data: {} });
  assert.equal(q.packets().length, 0);
  const e = chat();
  q.offer(e);
  assert.deepEqual(q.packets()[0]?.flow, flowRoute(e));
});

// @spec DASH-FLOW-018
test("reduced motion: each highlight is held at least 1 s, and while it is held only the newest waiting one is kept", () => {
  assert.equal(HIGHLIGHT_HOLD_MS, 1000);
  const h = createHighlightQueue();
  const a = flowRoute({ type: "chat.message" })!, b = flowRoute({ type: "brain.say" })!, c = flowRoute({ type: "vision.summary" })!;
  assert.equal(h.current(0), undefined);
  h.offer(a, 0);
  assert.deepEqual(h.current(0), a);
  h.offer(b, 200);
  h.offer(c, 300);
  assert.deepEqual(h.current(999), a, "a is held for 1 s");
  assert.deepEqual(h.current(1000), c, "then the newest waiting one replaces it; b was dropped");
  assert.deepEqual(h.current(1500), c, "c is held in turn");
  h.offer(a, 2500);
  assert.deepEqual(h.current(2500), a, "after c's hold, a new highlight shows at once");
});
