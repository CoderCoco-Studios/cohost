// The feed's scoping (design: The Body page, The feed): the overview shows every rendered type, a lab only its part's rows
// plus the part-internal types it adds, the Brain lab the union of its lobes', and the Spine lab everything.
import { FEED_TYPES, PART_INTERNAL_TYPES } from "../../state/feed";
import type { FeedEvent } from "../../state/types";
import { LOBES, ownerOf, type PartId } from "./parts";

/** The overview, or the lab of a part. */
export type FeedScope = "overview" | PartId;

/** The part-internal types a lab's feed adds as rows the overview leaves out (DASH-BODY-021). */
export const LAB_TYPES: Readonly<Partial<Record<PartId, readonly string[]>>> = {
  ears: ["speech.partial", "speech.early", "speech.retracted"],
  nerves: ["chat.removed"],
  thinking: ["tool.answer"],
  attention: ["attention.focus", "attention.resolve"],
  mood: ["affect.state"],
  "long-term-memory": ["memory.recall.request", "memory.recall.reply"],
};

type Ev = Pick<FeedEvent, "type"> & { data?: unknown };

/** Whether a received event is a row of the feed in this scope. */
// @spec DASH-BODY-019, DASH-BODY-020, DASH-BODY-021, DASH-BODY-022, DASH-BODY-023
export function inScope(scope: FeedScope, ev: Ev): boolean {
  const rendered = FEED_TYPES.has(ev.type);
  if (scope === "overview") return rendered;
  if (scope === "spine") return rendered || PART_INTERNAL_TYPES.has(ev.type);
  if (scope === "brain") return LOBES.some((l) => inScope(l, ev));
  if (LAB_TYPES[scope]?.includes(ev.type)) return true;
  return rendered && ownerOf(ev) === scope;
}

const PLAIN: Record<string, string> = {
  "chat.message": "A viewer wrote in chat.",
  "chat.removed": "A chat message was removed.",
  "brain.say": "The co-host decided to say a line.",
  "brain.status": "The brain reports what it is doing.",
  "vision.summary": "The eyes described the screen.",
  "speech.partial": "The ears' running guess at what is being said.",
  "speech.early": "The ears heard enough to start a reply early.",
  "speech.retracted": "An early guess was taken back.",
  "speech.heard": "The ears finished transcribing someone.",
  control: "An operator command from the dashboard.",
  "service.lifecycle": "A service was started, stopped or restarted.",
  "inject.request": "A test input was sent from the dashboard.",
  "inject.result": "The service that took a test input answered.",
  "voice.utterance": "Audio for one clause is ready. The number is the clip's length, not a delay.",
  "voice.playing": "An output started playing a clause.",
  "voice.done": "An output finished playing a clause.",
  "voice.failed": "An output gave up on a clause.",
  "tool.request": "The brain asked for a tool.",
  "tool.answer": "The owner answered a tool confirmation.",
  "tool.result": "A tool call finished.",
  "tool.timer": "A tool timer went off.",
  "attention.focus": "Attention picked something worth answering.",
  "attention.resolve": "Attention settled an early focus.",
  "affect.state": "The mood moved.",
  "memory.recall.request": "The brain asked memory what it knows.",
  "memory.recall.reply": "Memory answered a recall.",
};

/** The Spine lab's plain-language line saying what an event is (DASH-BODY-023). */
export function plainLine(ev: Ev): string {
  return PLAIN[ev.type] ?? `A ${ev.type} event.`;
}
