// The event flow (design: The Body page, Event flow): one pure function turns a bus event into the route its packet travels,
// or a pulse of a part in place, or nothing. The drawing layer animates what it returns and routes nothing itself.
import type { FeedEvent } from "../../state/types";
import type { PartId } from "./parts";

/** A packet's category, one `--holo-*` colour each (DASH-FLOW-019). */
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

/** The flow of one bus event, or null when it draws nothing (DASH-FLOW-001). */
// @spec DASH-FLOW-001, DASH-FLOW-002, DASH-FLOW-003, DASH-FLOW-004, DASH-FLOW-005, DASH-FLOW-006, DASH-FLOW-007, DASH-FLOW-008, DASH-FLOW-019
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

/** What a packet's arrival does: pulse and flash its target, and nothing else (DASH-FLOW-009). */
// @spec DASH-FLOW-009
export function arrival(flow: Flow): { pulse?: PartId; flash?: PartId } {
  const at = flow.kind === "route" ? flow.target : flow.part;
  return { pulse: at, flash: at };
}

const LINE_TYPES = new Set(["brain.say", "brain.clause", "voice.utterance", "voice.playing", "voice.done", "voice.failed"]);

/** The line id an event names (`brain.say`, `brain.clause`, `voice.*`), or undefined for any other type (DASH-FLOW-011). */
// @spec DASH-FLOW-011
export function lineIdOf(ev: Ev): string | undefined {
  if (!LINE_TYPES.has(ev.type)) return undefined;
  const id = field(ev.data, "id");
  return typeof id === "string" && id !== "" ? id : undefined;
}

/** Whether Mouth shows as speaking, folded over the `voice.*` events in arrival order (DASH-FLOW-010). */
export interface MouthSpeaking {
  apply(ev: Ev): void;
  speaking(): boolean;
}

/**
 * Mouth speaks from a line's first `voice.playing` on a sink until that sink reports the line ended: a `voice.done` flagged
 * `final` or `interrupted` (event-bus Streamed lines).
 */
// @spec DASH-FLOW-010
export function createMouthSpeaking(): MouthSpeaking {
  const open = new Set<string>();
  return {
    apply(ev) {
      const id = field(ev.data, "id"), sink = field(ev.data, "sink");
      if (typeof id !== "string" || typeof sink !== "string") return;
      const key = `${id}\u0000${sink}`;
      if (ev.type === "voice.playing") open.add(key);
      else if (ev.type === "voice.done" && (field(ev.data, "final") === true || field(ev.data, "interrupted") === true)) open.delete(key);
    },
    speaking: () => open.size > 0,
  };
}
