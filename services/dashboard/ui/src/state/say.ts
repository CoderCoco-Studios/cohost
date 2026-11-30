// The correlated say timeline's store (design: say leaf, The say path, Line id; body leaf, The correlated say timeline): the
// page mints each operator line's id, registers it here before `POST /control` is sent, and matches the line's `/ws` events
// to it by that id. Page state: the last `SAY_KEPT` lines, lost on reload.
import { createStore, type Store } from "./store";
import type { Feed } from "./feed";
import type { FeedEvent } from "./types";

/** The lines the timeline keeps, newest first (DASH-SAY-011). */
export const SAY_KEPT = 10;
/** A line with no event for this long ends without a report: the line timeout of event-bus Streamed lines (DASH-SAY-019). */
export const LINE_TIMEOUT_MS = 300_000;

/** One step the bus reported: its envelope `ts` (host clock). */
export interface BusStep { ts: number }

/** What one sink reported for the line, in the order the sinks first reported (DASH-SAY-012). */
export interface SinkSteps {
  sink: string;
  playing?: BusStep;
  /** How many `voice.playing` the sink reported for the line (a stuck line's fallback clip reports a second one). */
  plays: number;
  /** `afterPlaying`: the line itself had started on this sink before it gave up (MOUTH-PLAY-011, then MOUTH-FALL-002). */
  failed?: BusStep & { reason: string; fallback?: string; afterPlaying: boolean };
  done?: BusStep & { final: boolean; interrupted: boolean };
}

export interface SayLine {
  id: string;
  text: string;
  /** The `202` of `POST /control`, on the page's own clock. */
  sent?: { at: number };
  /** The send failed: the status and the server's detail, or the network error (DASH-SAY-017). */
  notSent?: string;
  /** A Not sent that an event of the line cleared: the request got through and only its answer was lost (DASH-SAY-017). */
  answerLost: boolean;
  brain?: BusStep & { reason: string };
  audio?: BusStep & { durationMs: number };
  sinks: SinkSteps[];
  /** No event for `LINE_TIMEOUT_MS` while the line was still waiting (DASH-SAY-019); a later event of the line clears it. */
  timedOut: boolean;
  /** This page played the line: its audio posted `playing` for it (DASH-SAY-013). */
  playedHere: boolean;
  /** The browser refused to start this preview in this tab (DASH-SAY-025): the timeline stops waiting. */
  refusedHere?: true;
}

export interface SayState { lines: SayLine[] }

export interface SayTimeline {
  state: Store<SayState>;
  /**
   * Mints the line id (a random UUID version 4) and registers the line, so an event of it that reaches `/ws` before the
   * HTTP answer already matches; returns the id to send (DASH-SAY-010).
   */
  begin(text: string): string;
  /** The `202` came back. */
  sent(id: string): void;
  /** The send failed (a 400, a 500 or a network error): `detail` is the status and the server's detail. */
  notSent(id: string, detail: string): void;
  /** Whether this page minted and registered `id` (the preview's play rule, DASH-SAY-021, reads it). */
  has(id: string): boolean;
  /** This page's audio posted `playing` for line `id`: its `dashboard` reports include this tab (DASH-SAY-013). */
  playedHere(id: string): void;
  /** The browser refused to start preview `id` in this tab (DASH-SAY-025). */
  refusedHere(id: string): void;
}

export interface SayDeps {
  feed: Pick<Feed, "onEvent">;
  now: () => number;
  setTimeout: (fn: () => void, ms: number) => number;
  clearTimeout: (id: number) => void;
  /** Random bytes; the browser's `crypto.getRandomValues` by default (available outside a secure context too). */
  random?: (bytes: Uint8Array<ArrayBuffer>) => Uint8Array<ArrayBuffer>;
}

/** A random UUID version 4 in the canonical lower-case form, from 16 random bytes. */
export function mintLineId(random: (bytes: Uint8Array<ArrayBuffer>) => Uint8Array<ArrayBuffer> = (b) => crypto.getRandomValues(b)): string {
  const b = random(new Uint8Array(16));
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;
  const hex = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

/**
 * Whether a sink's `voice.playing` for the line was its fallback clip, not the line: its `voice.failed` carries a fallback and
 * only the fallback clip's own playing came before it (MOUTH-FALL-002). A line that really started and then got stuck
 * (MOUTH-PLAY-011) reported its own playing first, so it was spoken there.
 */
export const isFallback = (s: SinkSteps): boolean => s.failed?.fallback !== undefined && !s.failed.afterPlaying;

/**
 * Whether a sink has finished with the line: its `done`, or a `voice.failed` without a fallback, after which mouth sends no
 * `done` (a give-up with no clip, MOUTH-PLAY-006). A failure with a fallback is followed by the fallback clip's `done`.
 */
export const sinkEnded = (s: SinkSteps): boolean => s.done !== undefined || (s.failed !== undefined && s.failed.fallback === undefined);

/** Whether the line has its whole report: the brain took it and every sink that reported has finished with it. */
export function lineEnded(line: SayLine): boolean {
  return line.brain !== undefined && line.sinks.length > 0 && line.sinks.every(sinkEnded);
}

/** Whether the timeline still waits for steps: sent or being sent, not ended, not timed out (DASH-SAY-016). */
export function lineWaiting(line: SayLine): boolean {
  return line.notSent === undefined && !line.timedOut && line.refusedHere !== true && !lineEnded(line);
}

/**
 * The line after one of its bus events. Any event of the line shows it was sent and is still reported, so it clears a
 * Not sent (the answer was lost, the request was not: DASH-SAY-017) and a timeout (DASH-SAY-019).
 */
function apply(line: SayLine, ev: FeedEvent): SayLine {
  const steps = applyStep(line, ev);
  if (line.notSent === undefined && !line.timedOut) return steps;
  const { notSent: _n, ...rest } = steps;
  return { ...rest, timedOut: false, answerLost: rest.answerLost || line.notSent !== undefined };
}

/** The line with the step one of its bus events reports, or the line itself when the event says nothing the timeline shows. */
function applyStep(line: SayLine, ev: FeedEvent): SayLine {
  const d = ev.data as Record<string, unknown>;
  const ts = ev.ts;
  switch (ev.type) {
    case "brain.say":
      return line.brain ? line : { ...line, brain: { ts, reason: typeof d.reason === "string" ? d.reason : "" } };
    case "voice.utterance":
      return line.audio || d.seq !== 0 ? line : { ...line, audio: { ts, durationMs: typeof d.durationMs === "number" ? d.durationMs : 0 } };
    case "voice.playing":
    case "voice.failed":
    case "voice.done": {
      const sink = typeof d.sink === "string" ? d.sink : "?";
      const at = line.sinks.findIndex((s) => s.sink === sink);
      const prev: SinkSteps = at >= 0 ? line.sinks[at]! : { sink, plays: 0 };
      let next: SinkSteps = prev;
      if (ev.type === "voice.playing") next = { ...prev, plays: prev.plays + 1, ...(prev.playing ? {} : { playing: { ts } }) };
      else if (ev.type === "voice.failed" && !prev.failed) {
        const fallback = (d.fallback as { text?: unknown } | undefined)?.text;
        next = { ...prev, failed: { ts, reason: typeof d.reason === "string" ? d.reason : "", ...(typeof fallback === "string" ? { fallback } : {}), afterPlaying: prev.plays >= 2 } };
      } else if (ev.type === "voice.done" && !prev.done) next = { ...prev, done: { ts, final: d.final === true, interrupted: d.interrupted === true } };
      if (next === prev) return line;
      const sinks = at >= 0 ? line.sinks.map((s, i) => (i === at ? next : s)) : [...line.sinks, next];
      return { ...line, sinks };
    }
    default:
      return line;
  }
}

/**
 * The types whose `id` names a line (event-bus Streamed lines) and that the timeline shows. `voice.stop` is not one: it names
 * lines in a list or none at all, and the stopped line's sinks report their `done`, which is.
 */
const LINE_TYPES: ReadonlySet<string> = new Set(["brain.say", "voice.utterance", "voice.playing", "voice.failed", "voice.done"]);

// @spec DASH-SAY-010, DASH-SAY-011, DASH-SAY-013, DASH-SAY-017, DASH-SAY-018, DASH-SAY-019
export function createSayTimeline(deps: SayDeps): SayTimeline {
  const state = createStore<SayState>({ lines: [] });
  const timers = new Map<string, number>();

  const update = (id: string, f: (line: SayLine) => SayLine): void => {
    state.set((s) => {
      const at = s.lines.findIndex((l) => l.id === id);
      if (at < 0) return s;
      const next = f(s.lines[at]!);
      return next === s.lines[at] ? s : { lines: s.lines.map((l, i) => (i === at ? next : l)) };
    });
  };
  const line = (id: string): SayLine | undefined => state.get().lines.find((l) => l.id === id);
  const stopTimer = (id: string): void => {
    const t = timers.get(id);
    if (t !== undefined) { deps.clearTimeout(t); timers.delete(id); }
  };
  /** (Re)starts the line's silence timer while it waits; stops it once it no longer waits (DASH-SAY-019). */
  const arm = (id: string): void => {
    stopTimer(id);
    const l = line(id);
    if (!l || !lineWaiting(l)) return;
    timers.set(id, deps.setTimeout(() => {
      timers.delete(id);
      update(id, (x) => (lineWaiting(x) ? { ...x, timedOut: true } : x));
    }, LINE_TIMEOUT_MS));
  };

  // Every event, live or in the connect replay, fills the steps of a line this page registered (DASH-SAY-018).
  deps.feed.onEvent((ev) => {
    if (!LINE_TYPES.has(ev.type)) return;
    const id = (ev.data as { id?: unknown } | null)?.id;
    if (typeof id !== "string") return;
    const before = line(id);
    if (!before) return;
    update(id, (l) => apply(l, ev));
    if (line(id) !== before) arm(id);
  });

  return {
    state,
    begin(text) {
      const id = mintLineId(deps.random);
      state.set((s) => {
        const lines = [{ id, text, sinks: [], timedOut: false, playedHere: false, answerLost: false } satisfies SayLine, ...s.lines];
        for (const dropped of lines.slice(SAY_KEPT)) stopTimer(dropped.id);
        return { lines: lines.slice(0, SAY_KEPT) };
      });
      arm(id);
      return id;
    },
    sent(id) { update(id, (l) => ({ ...l, sent: { at: deps.now() } })); },
    notSent(id, detail) { update(id, (l) => ({ ...l, notSent: detail })); stopTimer(id); },
    has: (id) => line(id) !== undefined,
    playedHere(id) { update(id, (l) => (l.playedHere ? l : { ...l, playedHere: true })); },
    // @spec DASH-SAY-025
    refusedHere(id) { update(id, (l) => (l.refusedHere ? l : { ...l, refusedHere: true })); stopTimer(id); },
  };
}
