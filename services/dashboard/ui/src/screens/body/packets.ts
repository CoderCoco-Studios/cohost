// The packets in flight and waiting (design: Event flow, Controls and What is not drawn): the 40-packet cap, Freeze,
// Slow-mo and the connect replay, and the static highlights drawn instead under reduced motion. Pure state, no drawing.
import type { FeedEvent } from "../../state/types";
import { flowRoute, type Flow, type RouteFlow } from "./flow";
import { lengthOf, routePoints, type Point } from "./geometry";

/** At most this many packets exist at once, in flight and waiting together (DASH-BODY-FLOW-016). */
export const PACKET_CAP = 40;
/** Slow-mo's speed as a fraction of normal (DASH-BODY-FLOW-013). */
export const SLOWMO_SPEED = 0.25;
/** A reduced-motion highlight is held at least this long (DASH-BODY-FLOW-018). */
export const HIGHLIGHT_HOLD_MS = 1000;
/** A packet's speed at normal speed, in drawing units per ms. */
export const PACKET_SPEED = 0.42;

export interface Packet {
  /** Unique per packet, counting up from 1: the same event drawn twice is two packets (DASH-BODY-FLOW-012). */
  seq: number;
  /** The bus id of the event it draws. */
  eventId: string;
  /** The event it draws (for the route highlight on hover, DASH-BODY-FLOW-011). */
  event: FeedEvent;
  /** Only a route travels: a pulse in place is never a packet (DASH-BODY-FLOW-016). */
  flow: RouteFlow;
  /** Flying, or waiting to start (Freeze). */
  state: "flying" | "waiting";
  /** The route's points on the drawing and its length, worked out once. */
  points: readonly Point[];
  length: number;
  /** How far along the route it has travelled. */
  progress: number;
}

export interface PacketQueue {
  /** Offers a received event; one of the connect replay, or one `flowRoute` routes nowhere (nothing or a pulse), adds no packet. */
  offer(ev: FeedEvent): void;
  /** Draws a feed row's event again as one new packet, a replayed one included (DASH-BODY-FLOW-012). */
  redraw(ev: FeedEvent): void;
  /** Every packet, oldest first. */
  packets(): readonly Packet[];
  /** A flying packet reached its target. */
  finish(seq: number): void;
  /** Moves the flying packets `dtMs` along at the current speed (none while frozen); removes and returns those that arrived. */
  advance(dtMs: number): Packet[];
  /** Whether any packet is flying (the animation runs only then). */
  flying(): boolean;
  /** Drops every packet. */
  clear(): void;
  setFrozen(frozen: boolean): void;
  frozen(): boolean;
  setSlowmo(slow: boolean): void;
  /** The speed packets travel at: 1, or `SLOWMO_SPEED` under Slow-mo. */
  speed(): number;
}

/**
 * The queue of packets. A new packet starts at once (`onStart`) unless Freeze holds it waiting; releasing Freeze starts the
 * waiting ones in arrival order. Beyond `PACKET_CAP` the oldest packet, flying or waiting, is removed (`onRemove`).
 */
// @spec DASH-BODY-FLOW-012, DASH-BODY-FLOW-013, DASH-BODY-FLOW-014, DASH-BODY-FLOW-016, DASH-BODY-FLOW-017, DASH-BODY-FLOW-018
export function createPacketQueue(opts: { onStart?: (p: Packet) => void; onRemove?: (p: Packet) => void } = {}): PacketQueue {
  let list: Packet[] = [];
  let seq = 0, isFrozen = false, slow = false;
  const add = (ev: FeedEvent): void => {
    const flow = flowRoute(ev);
    if (!flow || flow.kind !== "route") return;
    const points = routePoints(flow.path);
    const p: Packet = { seq: ++seq, eventId: ev.id, event: ev, flow, state: isFrozen ? "waiting" : "flying", points, length: lengthOf(points), progress: 0 };
    list.push(p);
    while (list.length > PACKET_CAP) { const old = list.shift()!; opts.onRemove?.(old); }
    if (p.state === "flying") opts.onStart?.(p);
  };
  return {
    offer(ev) { if (ev.replay !== true) add(ev); },
    redraw: add,
    packets: () => list,
    finish(s) { list = list.filter((p) => p.seq !== s); },
    advance(dt) {
      if (isFrozen) return [];
      const step = dt * PACKET_SPEED * (slow ? SLOWMO_SPEED : 1);
      const arrived: Packet[] = [];
      for (const p of list) if (p.state === "flying") { p.progress += step; if (p.progress >= p.length) arrived.push(p); }
      if (arrived.length) list = list.filter((p) => !arrived.includes(p));
      return arrived;
    },
    flying: () => !isFrozen && list.some((p) => p.state === "flying"),
    clear() { list = []; },
    setFrozen(f) {
      if (f === isFrozen) return;
      isFrozen = f;
      if (f) return;
      const released: Packet[] = [];
      list = list.map((p) => { if (p.state !== "waiting") return p; const q: Packet = { ...p, state: "flying" }; released.push(q); return q; });
      for (const p of released) opts.onStart?.(p);
    },
    frozen: () => isFrozen,
    setSlowmo(s) { slow = s; },
    speed: () => (slow ? SLOWMO_SPEED : 1),
  };
}

/** The static highlights drawn instead of packets under reduced motion (DASH-BODY-FLOW-018), on the page's clock. */
export interface HighlightQueue {
  offer(flow: Flow, now: number): void;
  /** The highlight shown at `now`, advancing to the newest waiting one once the current one has been held long enough. */
  current(now: number): Flow | undefined;
}

/** One highlight at a time, each held at least `HIGHLIGHT_HOLD_MS`; while one is held only the newest offered one waits. */
// @spec DASH-BODY-FLOW-018
export function createHighlightQueue(): HighlightQueue {
  let shown: { flow: Flow; at: number } | undefined;
  let next: Flow | undefined;
  const advance = (now: number): void => {
    if (next && (!shown || now - shown.at >= HIGHLIGHT_HOLD_MS)) { shown = { flow: next, at: now }; next = undefined; }
  };
  return {
    offer(flow, now) { next = flow; advance(now); },
    current(now) { advance(now); return shown?.flow; },
  };
}
