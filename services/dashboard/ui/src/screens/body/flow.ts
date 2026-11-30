// The event flow (design: The Body page, Event flow): one pure function turns a bus event into the route its packet travels,
// or a pulse of a part in place, or nothing. The drawing layer animates what it returns and routes nothing itself.
import type { FeedEvent } from "../../state/types";
import type { PartId } from "./parts";

/** A packet's category, one `--holo-*` colour each (DASH-BODY-FLOW-019). */
export type Category = "sense" | "thought" | "voice" | "control";
/** A point a packet passes: a part, or the Dashboard entry point outside the figure. */
export type FlowNode = PartId | "dashboard";

/** What `flowRoute` returns: a packet that travels `path` (its ordered points) and arrives at `target`, or a pulse in place. */
export type Flow =
  | { kind: "route"; category: Category; path: readonly FlowNode[]; target: PartId }
  | { kind: "pulse"; category: Category; part: PartId };
export type RouteFlow = Extract<Flow, { kind: "route" }>;

type Ev = Pick<FeedEvent, "type"> & { data?: unknown };

const CATEGORY: Record<string, Category> = {};
for (const t of ["chat.message", "chat.removed", "speech.partial", "speech.early", "speech.retracted", "speech.heard", "vision.summary"]) CATEGORY[t] = "sense";
for (const t of ["attention.focus", "attention.resolve", "affect.state", "memory.recall.request", "memory.recall.reply", "brain.say", "brain.clause", "brain.status",
  "tool.request", "tool.confirm", "tool.answer", "tool.result", "tool.timer"]) CATEGORY[t] = "thought";
for (const t of ["voice.utterance", "voice.playing", "voice.done", "voice.failed", "voice.stop", "avatar.state"]) CATEGORY[t] = "voice";
for (const t of ["control", "inject.request", "inject.result", "service.lifecycle"]) CATEGORY[t] = "control";

/** Fixed routes: the ordered points, the last one the target. */
const ROUTES: Record<string, readonly PartId[]> = {
  "chat.message": ["nerves", "spine", "attention"],
  "chat.removed": ["nerves"],
  "speech.partial": ["ears", "attention"], "speech.early": ["ears", "attention"], "speech.retracted": ["ears", "attention"], "speech.heard": ["ears", "attention"],
  "vision.summary": ["eyes", "attention"],
  "attention.focus": ["attention", "thinking"],
  "memory.recall.request": ["thinking", "long-term-memory"],
  "memory.recall.reply": ["long-term-memory", "thinking"],
  "brain.say": ["thinking", "mouth"], "brain.clause": ["thinking", "mouth"],
  "tool.request": ["thinking"], "tool.confirm": ["thinking"], "tool.answer": ["thinking"], "tool.result": ["thinking"], "tool.timer": ["thinking"],
  "voice.utterance": ["mouth"],
  "voice.playing": ["mouth", "nerves"], "voice.done": ["mouth", "nerves"], "voice.failed": ["mouth", "nerves"],
};
/** Tracked but unrouted types: a pulse of the owning part in place. */
const PULSES: Record<string, PartId> = {
  "brain.status": "thinking", "avatar.state": "mouth", "voice.stop": "mouth", "attention.resolve": "attention",
  "inject.request": "spine", "inject.result": "spine", "service.lifecycle": "spine",
};
/** Where an `affect.state` comes from, by the prefix of its `cause`, matched case-sensitively. */
const CAUSES: [prefix: string, from: PartId][] = [["said:", "thinking"], ["screen changed", "eyes"], ["sub:", "nerves"]];
/** Where a `control` goes after the Spine, by its `cmd`. */
const CONTROL_ON: Record<string, PartId> = { reload_personality: "persona", forget_context: "short-term-memory", say: "thinking" };

const field = (data: unknown, key: string): unknown => (data && typeof data === "object" && !Array.isArray(data) ? (data as Record<string, unknown>)[key] : undefined);

/** The flow of one bus event, or null when it draws nothing (DASH-BODY-FLOW-001). */
// @spec DASH-BODY-FLOW-001, DASH-BODY-FLOW-002, DASH-BODY-FLOW-003, DASH-BODY-FLOW-004, DASH-BODY-FLOW-005, DASH-BODY-FLOW-006, DASH-BODY-FLOW-007, DASH-BODY-FLOW-008, DASH-BODY-FLOW-019
export function flowRoute(ev: Ev): Flow | null {
  const category = CATEGORY[ev.type];
  if (!category) return null;
  if (ev.type === "control") {
    const cmd = field(ev.data, "cmd");
    const on = typeof cmd === "string" ? CONTROL_ON[cmd] : undefined;
    return on ? { kind: "route", category, path: ["dashboard", "spine", on], target: on } : { kind: "route", category, path: ["dashboard", "spine"], target: "spine" };
  }
  if (ev.type === "affect.state") {
    const cause = field(ev.data, "cause");
    const from = typeof cause === "string" ? CAUSES.find(([p]) => cause.startsWith(p))?.[1] : undefined;
    return from ? { kind: "route", category, path: [from, "mood"], target: "mood" } : { kind: "pulse", category, part: "mood" };
  }
  const path = ROUTES[ev.type];
  if (path) return { kind: "route", category, path, target: path[path.length - 1]! };
  const p = PULSES[ev.type];
  return p ? { kind: "pulse", category, part: p } : null;
}

/** What a packet's arrival does: pulse and flash its target, and nothing else (DASH-BODY-FLOW-009). */
// @spec DASH-BODY-FLOW-009
export function arrival(flow: Flow): { pulse?: PartId; flash?: PartId } {
  const at = flow.kind === "route" ? flow.target : flow.part;
  return { pulse: at, flash: at };
}

const LINE_TYPES = new Set(["brain.say", "brain.clause", "voice.utterance", "voice.playing", "voice.done", "voice.failed"]);

/** The line id an event names (`brain.say`, `brain.clause`, `voice.*`), or undefined for any other type (DASH-BODY-FLOW-011). */
// @spec DASH-BODY-FLOW-011
export function lineIdOf(ev: Ev): string | undefined {
  if (!LINE_TYPES.has(ev.type)) return undefined;
  const id = field(ev.data, "id");
  return typeof id === "string" && id !== "" ? id : undefined;
}

/** How long a line stays open on a sink with no activity (event-bus Streamed lines). */
export const LINE_TIMEOUT_MS = 300_000;

/** Whether Mouth shows as speaking, folded over the events in arrival order at page time `now` (DASH-BODY-FLOW-010). */
export interface MouthSpeaking {
  apply(ev: Ev, now: number): void;
  speaking(now: number): boolean;
  /** When the next open line times out (page time), or undefined while none is open. */
  nextExpiry(): number | undefined;
}

/**
 * Mouth speaks while a line is open on a sink, by the rules of event-bus Streamed lines: open from the sink's `voice.playing`
 * until the line is closed (a `brain.say` without `more`, or the closing `brain.clause` with its `through`) and the sink has
 * finished clause `through`; or the sink's `final` or `interrupted` `voice.done`; or a `voice.stop` covering the line; or
 * 300 s with no activity for the line.
 */
// @spec DASH-BODY-FLOW-010, DASH-BODY-FLOW-022
export function createMouthSpeaking(): MouthSpeaking {
  /** Per line: its `through` once closed, and when it last had activity. */
  const lines = new Map<string, { through?: number; at: number }>();
  /** Per line and sink: the highest clause the sink finished, -1 before any. */
  const open = new Map<string, { line: string; done: number; at: number }>();
  const lineOf = (id: string, now: number) => { let l = lines.get(id); if (!l) { l = { at: now }; lines.set(id, l); } l.at = now; return l; };
  const settle = (line: string): void => {
    const through = lines.get(line)?.through;
    if (through === undefined) return;
    for (const [k, o] of open) if (o.line === line && o.done >= through) open.delete(k);
  };
  const expire = (now: number): void => {
    for (const [k, o] of open) if (now - Math.max(o.at, lines.get(o.line)?.at ?? 0) >= LINE_TIMEOUT_MS) open.delete(k);
    for (const [id, l] of lines) if (now - l.at >= LINE_TIMEOUT_MS) lines.delete(id);
  };
  return {
    apply(ev, now) {
      expire(now);
      const id = field(ev.data, "id"), sink = field(ev.data, "sink"), seq = field(ev.data, "seq");
      if (ev.type === "voice.stop") {
        const ids = field(ev.data, "ids");
        for (const [k, o] of open) if (!Array.isArray(ids) || ids.includes(o.line)) open.delete(k);
        return;
      }
      if (typeof id !== "string") return;
      if (ev.type === "brain.say") { const l = lineOf(id, now); if (field(ev.data, "more") !== true) l.through = 0; settle(id); return; }
      if (ev.type === "brain.clause") {
        const l = lineOf(id, now);
        const through = field(ev.data, "through");
        if (field(ev.data, "last") === true && typeof through === "number") { l.through = through; settle(id); }
        return;
      }
      if (typeof sink !== "string") return;
      if (field(ev.data, "preview") === true) return; // a preview plays in the operator's tab only (DASH-BODY-FLOW-022)
      const key = `${id}\u0000${sink}`;
      lineOf(id, now);
      if (ev.type === "voice.playing") { if (!open.has(key)) open.set(key, { line: id, done: -1, at: now }); else open.get(key)!.at = now; return; }
      if (ev.type !== "voice.done") return;
      const o = open.get(key);
      if (!o) return;
      if (field(ev.data, "final") === true || field(ev.data, "interrupted") === true) { open.delete(key); return; }
      if (typeof seq === "number") o.done = Math.max(o.done, seq);
      o.at = now;
      settle(id);
    },
    speaking(now) { expire(now); return open.size > 0; },
    nextExpiry() {
      let next: number | undefined;
      for (const o of open.values()) {
        const at = Math.max(o.at, lines.get(o.line)?.at ?? 0) + LINE_TIMEOUT_MS;
        if (next === undefined || at < next) next = at;
      }
      return next;
    },
  };
}
