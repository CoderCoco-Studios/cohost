// The Body page's live state (design: The Body page): built once per feed, when the shell starts, so the status strip's counts,
// the packets and Follow one line see every event the page receives, whichever screen is open.
import { createStore, type Store } from "../../state/store";
import type { Feed } from "../../state/feed";
import type { FeedEvent } from "../../state/types";
import { createMouthSpeaking, flowRoute, lineIdOf, type RouteFlow } from "./flow";
import { BOOT_FLICKER, GLITCH, GLITCH_MS, fitsFlashBudget, reducedMotion } from "./motion";
import { HIGHLIGHT_HOLD_MS, createHighlightQueue, createPacketQueue, type PacketQueue } from "./packets";
import type { PartId } from "./parts";
import { createActivityLog, type ActivityLog } from "./tiles";

/** The events of one line kept for Follow one line, and how many lines are kept. */
const LINE_EVENTS = 200;
const LINES_KEPT = 100;
/** The counted key numbers are re-read at most this often (ms). */
const COUNT_EVERY_MS = 1000;

export interface BodyState {
  /** Changes whenever the packets change, so the packet layer re-renders. */
  packets: number;
  frozen: boolean;
  slow: boolean;
  /** The latest `reload_personality` `control` seen, live or replayed (DASH-BODY-007). */
  lastReload?: FeedEvent;
  /** When the glitch started (page clock), while it plays (DASH-BODY-043). */
  glitch?: number;
  /** How many glitches have played. */
  glitches: number;
  /** Mouth is speaking (DASH-BODY-FLOW-010). */
  speaking: boolean;
  /** The line Follow one line shows (DASH-BODY-LAB-051). */
  follow: string;
  /** The events of each line, in arrival order, by line id (DASH-BODY-LAB-051). */
  lines: Record<string, FeedEvent[]>;
  /** The line (or the one event) whose route is highlighted while the operator hovers or focuses it (DASH-BODY-FLOW-011). */
  hover?: { line?: string; event?: FeedEvent };
  /** Changes at most once a second while live events arrive, so the counted key numbers re-read the log (DASH-BODY-007). */
  counted: number;
  /** Under reduced motion: the route drawn as a static highlight, in place of packets (DASH-BODY-FLOW-018). */
  highlight?: RouteFlow;
  /** Under reduced motion: the part the latest pulse marks, without a pulse (DASH-BODY-FLOW-018). */
  marked?: PartId;
}

export interface BodyModel {
  state: Store<BodyState>;
  log: ActivityLog;
  queue: PacketQueue;
  setFrozen(on: boolean): void;
  setSlow(on: boolean): void;
  /** Draws a feed row's event again (DASH-BODY-FLOW-012). */
  redraw(ev: FeedEvent): void;
  follow(line: string): void;
  hover(target: BodyState["hover"]): void;
  /** A figure that draws the packets attaches: it starts with no packet in flight; returns the detach. */
  attach(): () => void;
  /** The figure's boot flicker started at page time `at`: its flashes count toward the flash budget. */
  booted(at: number): void;
}

const models = new WeakMap<Feed, BodyModel>();

/** The model of a feed, built on first use and kept for the feed's life. */
// @spec DASH-BODY-007, DASH-BODY-016, DASH-BODY-039, DASH-BODY-043, DASH-BODY-FLOW-001, DASH-BODY-FLOW-010, DASH-BODY-FLOW-017, DASH-BODY-FLOW-018, DASH-BODY-FLOW-021
export function bodyModel(feed: Feed, now: () => number, timers: { setTimeout: (fn: () => void, ms: number) => number; clearTimeout?: (id: number) => void }): BodyModel {
  const existing = models.get(feed);
  if (existing) return existing;
  const state = createStore<BodyState>({ packets: 0, frozen: false, slow: false, speaking: false, follow: "", lines: {}, counted: 0, glitches: 0 });
  const bump = () => state.set((s) => ({ ...s, packets: s.packets + 1 }));
  // A packet added or removed re-renders the packet layer; an event that adds none does not (DASH-BODY-FLOW-013).
  const queue = createPacketQueue({ onRemove: bump });
  const log = createActivityLog();
  const mouth = createMouthSpeaking();
  const highlights = createHighlightQueue();
  let attached = 0;
  /** The flashes of the last second (page times), the boot flicker's and the glitches'. */
  let flashes: number[] = [];
  let lastCount = -Infinity, countTimer = false;
  let speakTimer: number | undefined;
  /**
   * While Mouth speaks, re-check when the next open line times out (300 s after that line's own last activity), so a line with
   * no end stops whether or not other events arrive (DASH-BODY-FLOW-010).
   */
  const watchSpeaking = (): void => {
    if (speakTimer !== undefined) timers.clearTimeout?.(speakTimer);
    speakTimer = undefined;
    const next = mouth.nextExpiry();
    if (!state.get().speaking || next === undefined) return;
    speakTimer = timers.setTimeout(() => {
      speakTimer = undefined;
      const speaking = mouth.speaking(now());
      if (speaking !== state.get().speaking) state.set((s) => ({ ...s, speaking }));
      watchSpeaking();
    }, Math.max(0, next - now()));
  };

  const showHighlight = (): void => {
    const current = highlights.current(now());
    const route = current?.kind === "route" ? current : undefined;
    if (state.get().highlight !== route) state.set((s) => ({ ...s, highlight: route }));
  };
  /** Under reduced motion: a route waits its turn as a static highlight; a pulse marks its part at once. */
  const still = (ev: FeedEvent): void => {
    const f = flowRoute(ev);
    if (!f) return;
    if (f.kind === "pulse") { state.set((s) => ({ ...s, marked: f.part })); return; }
    highlights.offer(f, now());
    showHighlight();
    timers.setTimeout(showHighlight, HIGHLIGHT_HOLD_MS);
  };
  const glitch = (): boolean => {
    const t = now();
    flashes = flashes.filter((x) => x > t - 1000);
    const add = GLITCH.map((o) => t + o);
    if (!fitsFlashBudget(flashes, add)) return false;
    flashes.push(...add);
    return true;
  };
  const count = (): void => {
    const t = now();
    if (t - lastCount >= COUNT_EVERY_MS) { lastCount = t; state.set((s) => ({ ...s, counted: s.counted + 1 })); return; }
    if (countTimer) return;
    countTimer = true;
    timers.setTimeout(() => { countTimer = false; lastCount = now(); state.set((s) => ({ ...s, counted: s.counted + 1 })); }, lastCount + COUNT_EVERY_MS - t);
  };

  feed.onEvent((ev, replay) => {
    const t = now();
    log.record(ev, replay, t);
    const reduced = reducedMotion();
    if (reduced) { if (!replay) still(ev); }
    else if (attached > 0) { const last = queue.packets().at(-1); queue.offer(ev); if (queue.packets().at(-1) !== last) bump(); }
    // The connect replay is history: it never makes Mouth speak (DASH-BODY-FLOW-010).
    if (!replay) mouth.apply(ev, t);
    const line = lineIdOf(ev);
    const cmd = ev.type === "control" ? (ev.data as { cmd?: unknown } | null)?.cmd : undefined;
    const glitching = !replay && !reduced && (ev.type === "brain.say" || ev.type === "voice.failed") && glitch();
    state.set((s) => {
      let lines = s.lines;
      if (line) {
        const list = [...(lines[line] ?? []), ev].slice(-LINE_EVENTS);
        lines = { ...lines, [line]: list };
        const keys = Object.keys(lines);
        if (keys.length > LINES_KEPT) { lines = { ...lines }; for (const k of keys.slice(0, keys.length - LINES_KEPT)) delete lines[k]; }
      }
      return {
        ...s, lines, speaking: mouth.speaking(t),
        ...(cmd === "reload_personality" ? { lastReload: ev } : {}),
        ...(glitching ? { glitch: t, glitches: s.glitches + 1 } : {}),
      };
    });
    if (!replay) { count(); watchSpeaking(); }
    if (glitching) timers.setTimeout(() => state.set((s) => (s.glitch === t ? { ...s, glitch: undefined } : s)), GLITCH_MS);
  });
  const model: BodyModel = {
    state, log, queue,
    setFrozen(on) { queue.setFrozen(on); state.set((s) => ({ ...s, frozen: on, packets: s.packets + 1 })); },
    setSlow(on) { queue.setSlowmo(on); state.set((s) => ({ ...s, slow: on })); },
    redraw(ev) { if (reducedMotion()) still(ev); else if (attached > 0) { queue.redraw(ev); bump(); } },
    follow(line) { state.set((s) => ({ ...s, follow: line })); },
    hover(target) { state.set((s) => ({ ...s, hover: target })); },
    attach() {
      if (attached++ === 0) { queue.clear(); bump(); }
      let done = false;
      return () => { if (done) return; done = true; attached--; };
    },
    booted(at) { flashes.push(...BOOT_FLICKER.map((o) => at + o)); },
  };
  models.set(feed, model);
  return model;
}
