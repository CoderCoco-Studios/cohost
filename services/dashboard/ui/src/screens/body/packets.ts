// The packets in flight and waiting (design: Event flow, Controls and What is not drawn). STUB: holds nothing yet
// (DASH-FLOW-013, DASH-FLOW-014, DASH-FLOW-016, DASH-FLOW-017, DASH-FLOW-018).
import type { FeedEvent } from "../../state/types";
import type { Flow } from "./flow";

/** At most this many packets exist at once, in flight and waiting together (DASH-FLOW-016). */
export const PACKET_CAP = 40;
/** Slow-mo's speed as a fraction of normal (DASH-FLOW-013). */
export const SLOWMO_SPEED = 0.25;
/** A reduced-motion highlight is held at least this long (DASH-FLOW-018). */
export const HIGHLIGHT_HOLD_MS = 1000;

export interface Packet {
  /** Unique per packet, counting up from 1: the same event drawn twice is two packets (DASH-FLOW-012). */
  seq: number;
  /** The bus id of the event it draws. */
  eventId: string;
  /** Only a route travels: a pulse in place is never a packet (DASH-FLOW-016). */
  flow: Extract<Flow, { kind: "route" }>;
  /** Flying, or waiting to start (Freeze). */
  state: "flying" | "waiting";
}

export interface PacketQueue {
  /** Offers a received event; one of the connect replay, or one `flowRoute` routes nowhere (nothing or a pulse), adds no packet. */
  offer(ev: FeedEvent): void;
  /** Draws a feed row's event again as one new packet, a replayed one included (DASH-FLOW-012). */
  redraw(ev: FeedEvent): void;
  /** Every packet, oldest first. */
  packets(): readonly Packet[];
  /** A flying packet reached its target. */
  finish(seq: number): void;
  setFrozen(frozen: boolean): void;
  setSlowmo(slow: boolean): void;
  /** The speed packets travel at: 1, or `SLOWMO_SPEED` under Slow-mo. */
  speed(): number;
}

export function createPacketQueue(_opts: { onStart?: (p: Packet) => void } = {}): PacketQueue {
  return { offer() {}, redraw() {}, packets: () => [], finish() {}, setFrozen() {}, setSlowmo() {}, speed: () => 0 };
}

/** The static highlights drawn instead of packets under reduced motion (DASH-FLOW-018), on the page's clock. */
export interface HighlightQueue {
  offer(flow: Flow, now: number): void;
  /** The highlight shown at `now`, advancing to the newest waiting one once the current one has been held long enough. */
  current(now: number): Flow | undefined;
}

export function createHighlightQueue(): HighlightQueue {
  return { offer() {}, current: () => undefined };
}
