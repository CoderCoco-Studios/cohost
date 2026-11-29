// The event flow (design: The Body page, Event flow). STUB: the types are the contract; `flowRoute` routes nothing yet
// (DASH-FLOW-001 to DASH-FLOW-011, DASH-FLOW-019).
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

/** The flow of one bus event, or null when it draws nothing (DASH-FLOW-001). */
export function flowRoute(_ev: Pick<FeedEvent, "type"> & { data?: unknown }): Flow | null {
  return null;
}

/** What a packet's arrival does: pulse its target and, for an Ears or Eyes event, flash that source organ (DASH-FLOW-009). */
export function arrival(_flow: Flow): { pulse?: PartId; flash?: PartId } {
  return {};
}

/** The line id an event names (`brain.say`, `brain.clause`, `voice.*`), or undefined for any other type (DASH-FLOW-011). */
export function lineIdOf(_ev: Pick<FeedEvent, "type"> & { data?: unknown }): string | undefined {
  return undefined;
}

/** Whether Mouth shows as speaking, folded over the `voice.*` events in arrival order (DASH-FLOW-010). */
export interface MouthSpeaking {
  apply(ev: Pick<FeedEvent, "type"> & { data?: unknown }): void;
  speaking(): boolean;
}

export function createMouthSpeaking(): MouthSpeaking {
  return { apply() {}, speaking: () => false };
}
