// The labs' Wiring lists (design: The Body page, Labs): one line per call a lab uses or would use. An entry changes from
// Needs backend to Exists today in the change that builds it, and the lab gains its control in that change.
import type { PartId } from "./parts";

export type WiringStatus = "Exists today" | "Needs backend";

export interface WiringEntry {
  /** The call, as the lab's Wiring list names it (`POST /control {cmd: "say"}`). */
  call: string;
  status: WiringStatus;
}

export const EXISTS = "Exists today" satisfies WiringStatus;
export const NEEDS = "Needs backend" satisfies WiringStatus;

/** The say timeline's entry, the Mouth lab's What happened (DASH-BODY-LAB-010, DASH-SAY-011). */
export const SAY_TIMELINE = "Say timeline: POST /control {cmd: \"say\", id} and the line's events matched by that id";
/** Preview in this tab's entry (DASH-BODY-LAB-003). */
export const SAY_PREVIEW = "Preview in this tab: POST /control {cmd: \"say\", preview: true}";
/** The per-line voice and speed overrides' entry (DASH-BODY-LAB-011, DASH-BODY-LAB-013). */
export const SAY_OVERRIDES = "Per-line voice and speed: POST /control {cmd: \"say\", voice, speed}";

/** One list per lab. */
// @spec DASH-BODY-LAB-004, DASH-BODY-LAB-005
export const WIRING: Readonly<Record<PartId, readonly WiringEntry[]>> = {
  eyes: [
    { call: "POST /inject/image: show it a frame", status: EXISTS },
    { call: "GET /config/vision: the prompt and model settings", status: EXISTS },
  ],
  ears: [
    { call: "POST /inject/audio: a test clip or a recording, with an optional source tag", status: EXISTS },
    { call: "GET /config/ears: the enabled sources", status: EXISTS },
  ],
  mouth: [
    { call: "POST /control {cmd: \"say\", id, text, route}: Say on stream", status: EXISTS },
    { call: "POST /mouth/routing: an output's switch and gain", status: EXISTS },
    { call: "GET /options/voices: the voice list", status: EXISTS },
    { call: SAY_OVERRIDES, status: EXISTS },
    { call: SAY_PREVIEW, status: EXISTS },
    { call: SAY_TIMELINE, status: EXISTS },
    { call: "Pitch: a per-line pitch override", status: NEEDS },
  ],
  spine: [
    { call: "POST /inject/event: a raw event to one unit", status: EXISTS },
    { call: "/ws stack and services snapshots: bus reachability and the units on the bus", status: EXISTS },
    { call: "GET /latency: the per-stage latency report over the newest bus events", status: EXISTS },
  ],
  nerves: [
    { call: "POST /inject/text: a fake viewer message", status: EXISTS },
    { call: "POST /inject/audio?target=connector-discord: a clip as if spoken in Discord", status: EXISTS },
  ],
  brain: [
    { call: "/ws: the lobes' events and the units' heartbeats", status: EXISTS },
  ],
  thinking: [
    { call: "GET /config/llm: the language-model settings", status: EXISTS },
    { call: "POST /inject/text: something to react to", status: EXISTS },
  ],
  attention: [
    { call: "POST /inject/text: would the co-host answer this?", status: EXISTS },
    { call: "attention.focus focus.eventId and inject.result eventId: what attention did with the test input", status: EXISTS },
    { call: "GET /config/brain.salience: the barge-in settings", status: EXISTS },
  ],
  mood: [
    { call: "/ws affect.state: the running mood", status: EXISTS },
    { call: "GET /config/brain.affect: the affect settings", status: EXISTS },
  ],
  persona: [
    { call: "GET /personality and PUT /personality: the personality editor", status: EXISTS },
    { call: "POST /stack/reflect: the reflection pass", status: EXISTS },
    { call: "/ws stack: whether the reflection pass may run, and what it did to the personality", status: EXISTS },
  ],
  "short-term-memory": [
    { call: "GET /config/brain: the working_memory_* settings", status: EXISTS },
    { call: "POST /control {cmd: \"forget_context\"}: Wipe context", status: EXISTS },
  ],
  "long-term-memory": [
    { call: "GET /viewers?q=: what it knows about a viewer", status: EXISTS },
    { call: "POST /inject/event memory.recall.request: the recall test", status: EXISTS },
    { call: "POST /stack/consolidate: the consolidation pass", status: EXISTS },
    { call: "POST /stack/reembed: the re-embed pass", status: EXISTS },
  ],
};
