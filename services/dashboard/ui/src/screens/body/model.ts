// The Body page's live state (design: The Body page): built once per feed, when the shell starts, so the status strip's counts,
// the packets and Follow one line see every event the page receives, whichever screen is open.
import { createStore, type Store } from "../../state/store";
import type { Feed } from "../../state/feed";
import type { FeedEvent } from "../../state/types";
import { createMouthSpeaking, flowRoute, lineIdOf, type Flow } from "./flow";
import { GLITCH_MS, reducedMotion } from "./motion";
import { HIGHLIGHT_HOLD_MS, createHighlightQueue, createPacketQueue, type PacketQueue } from "./packets";
import { createActivityLog, type ActivityLog } from "./tiles";

/** The events of one line kept for Follow one line, and how many lines are kept. */
const LINE_EVENTS = 200;
const LINES_KEPT = 100;

export interface BodyState {
  /** Changes whenever the packets change, so the packet layer re-renders. */
  packets: number;
  frozen: boolean;
  slow: boolean;
  /** The latest `reload_personality` `control` seen, live or replayed (DASH-BODY-007). */
  lastReload?: FeedEvent;
  /** When the glitch started (page clock), while it plays (DASH-BODY-043). */
  glitch?: number;
  /** Mouth is speaking (DASH-FLOW-010). */
  speaking: boolean;
  /** The line Follow one line shows (DASH-LAB-051). */
  follow: string;
  /** The events of each line, in arrival order, by line id (DASH-LAB-051). */
  lines: Record<string, FeedEvent[]>;
  /** The line ids (or one event's id) whose route is highlighted while the operator hovers (DASH-FLOW-011). */
  hover?: { line?: string; event?: FeedEvent };
  /** Changes on each live event, so the counted key numbers re-read the log. */
  received: number;
  /** Under reduced motion: the route drawn as a static highlight, in place of packets (DASH-FLOW-018). */
  highlight?: Flow;
}

export interface BodyModel {
  state: Store<BodyState>;
  log: ActivityLog;
  queue: PacketQueue;
  setFrozen(on: boolean): void;
  setSlow(on: boolean): void;
  /** Draws a feed row's event again (DASH-FLOW-012). */
  redraw(ev: FeedEvent): void;
  follow(line: string): void;
  hover(target: BodyState["hover"]): void;
}

const models = new WeakMap<Feed, BodyModel>();

/** The model of a feed, built on first use and kept for the feed's life. */
// @spec DASH-BODY-039, DASH-BODY-043, DASH-FLOW-001, DASH-FLOW-010, DASH-FLOW-017
export function bodyModel(feed: Feed, now: () => number, timers: { setTimeout: (fn: () => void, ms: number) => number }): BodyModel {
  const existing = models.get(feed);
  if (existing) return existing;
  const state = createStore<BodyState>({ packets: 0, frozen: false, slow: false, speaking: false, follow: "", lines: {}, received: 0 });
  const bump = () => state.set((s) => ({ ...s, packets: s.packets + 1 }));
  const queue = createPacketQueue({ onStart: bump, onRemove: bump });
  const log = createActivityLog();
  const mouth = createMouthSpeaking();
  const highlights = createHighlightQueue();
  const showHighlight = (): void => {
    const current = highlights.current(now());
    if (state.get().highlight !== current) state.set((s) => ({ ...s, highlight: current }));
  };
  const offerHighlight = (ev: FeedEvent): void => {
    const f = flowRoute(ev);
    if (!f) return;
    highlights.offer(f, now());
    showHighlight();
    timers.setTimeout(showHighlight, HIGHLIGHT_HOLD_MS);
  };
  feed.onEvent((ev, replay) => {
    log.record(ev, replay, now());
    if (!reducedMotion()) queue.offer(ev);
    else if (!replay) offerHighlight(ev);
    mouth.apply(ev);
    const line = lineIdOf(ev);
    const cmd = ev.type === "control" ? (ev.data as { cmd?: unknown } | null)?.cmd : undefined;
    const glitch = !replay && (ev.type === "brain.say" || ev.type === "voice.failed") && !reducedMotion();
    state.set((s) => {
      let lines = s.lines;
      if (line) {
        const list = [...(lines[line] ?? []), ev].slice(-LINE_EVENTS);
        lines = { ...lines, [line]: list };
        const keys = Object.keys(lines);
        if (keys.length > LINES_KEPT) { lines = { ...lines }; for (const k of keys.slice(0, keys.length - LINES_KEPT)) delete lines[k]; }
      }
      return {
        ...s, lines, speaking: mouth.speaking(), packets: s.packets + 1, received: replay ? s.received : s.received + 1,
        ...(cmd === "reload_personality" ? { lastReload: ev } : {}),
        ...(glitch ? { glitch: now() } : {}),
      };
    });
    if (glitch) {
      const at = state.get().glitch;
      timers.setTimeout(() => state.set((s) => (s.glitch === at ? { ...s, glitch: undefined } : s)), GLITCH_MS);
    }
  });
  const model: BodyModel = {
    state, log, queue,
    setFrozen(on) { queue.setFrozen(on); state.set((s) => ({ ...s, frozen: on, packets: s.packets + 1 })); },
    setSlow(on) { queue.setSlowmo(on); state.set((s) => ({ ...s, slow: on })); },
    redraw(ev) { if (reducedMotion()) offerHighlight(ev); else { queue.redraw(ev); bump(); } },
    follow(line) { state.set((s) => ({ ...s, follow: line })); },
    hover(target) { state.set((s) => ({ ...s, hover: target })); },
  };
  models.set(feed, model);
  return model;
}
