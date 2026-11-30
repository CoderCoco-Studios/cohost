import { RESULT_CUT, cut, reasonWords } from "../../state/tools";
import type { FeedEvent } from "../../state/types";

/** The Activity filter choices (DASH-SHELL-UI-026). */
export type FeedFilter = "all" | "conversation" | "vision" | "system";

export const FILTERS: { value: FeedFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "conversation", label: "Conversation" },
  { value: "vision", label: "Vision" },
  { value: "system", label: "System" },
];

const CONVERSATION: ReadonlySet<string> = new Set(["chat.message", "brain.say", "speech.heard"]);

/** Whether a rendered event type belongs to a filter: Conversation and Vision are named, System is every other rendered type. */
export function inFilter(filter: FeedFilter, type: string): boolean {
  if (filter === "all") return true;
  if (filter === "conversation") return CONVERSATION.has(type);
  if (filter === "vision") return type === "vision.summary";
  return !CONVERSATION.has(type) && type !== "vision.summary";
}

/** The plain kind label of each rendered type (DASH-SHELL-UI-027). */
const KIND: Record<string, string> = {
  "chat.message": "Chat", "brain.say": "Co-host", "vision.summary": "Vision", "speech.heard": "Speech", "brain.status": "Status",
  control: "Control", "service.lifecycle": "Service", "inject.request": "Test", "inject.result": "Test",
  "voice.utterance": "Voice", "voice.playing": "Voice", "voice.done": "Voice", "voice.failed": "Voice",
  "tool.request": "Tool", "tool.result": "Tool", "tool.timer": "Tool", "tool.answer": "Tool",
  "speech.partial": "Speech", "speech.early": "Speech", "speech.retracted": "Speech", "chat.removed": "Chat",
  "attention.focus": "Attention", "attention.resolve": "Attention", "affect.state": "Mood",
  "memory.recall.request": "Memory", "memory.recall.reply": "Memory",
};
export const kindLabel = (type: string): string => KIND[type] ?? type;

/** The style class of a row: chat, say, vision and speech get their own; every other rendered type is a status row (faint). */
export function rowClass(type: string): string {
  switch (type) {
    case "chat.message": return "chat";
    case "brain.say": return "say";
    case "vision.summary": return "vision";
    case "speech.heard": return "speech";
    default: return "status";
  }
}

/** A field of an event's data as text; anything that is not a string or number reads as empty, so a malformed event never throws. */
const s = (v: unknown): string => (typeof v === "string" ? v : typeof v === "number" || typeof v === "boolean" ? String(v) : "");

/** The text of a row, as a plain string (React renders it as text; no markup is ever built from it, DASH-SHELL-UI-030). */
// @spec DASH-BODY-024, DASH-BODY-025, DASH-BODY-026
export function rowText(ev: FeedEvent): string {
  const d = (ev.data ?? {}) as Record<string, unknown>;
  switch (ev.type) {
    case "chat.message": return `${s(d.user)}: ${s(d.text)}`;
    case "brain.say": return s(d.text);
    case "vision.summary": return s(d.text);
    case "speech.heard": return `${s(d.speaker)}: ${s(d.text)}`;
    case "brain.status": return s(d.state) + (s(d.detail) ? ` · ${s(d.detail)}` : "");
    case "control": return s(d.cmd) + (s(d.target) ? ` → ${s(d.target)}` : "") + (s(d.text) ? ` "${s(d.text)}"` : "");
    case "service.lifecycle": return `${s(d.action)} ${s(d.service)} by ${s(d.by)} · ${d.ok ? "ok" : "FAILED"}${s(d.detail) ? ` (${s(d.detail)})` : ""}`;
    case "inject.request": return `→ ${s(d.target)} ${s(d.kind)}${s(d.text) ? ` "${s(d.text)}"` : ""}${d.remember ? " (remember)" : ""}`;
    case "inject.result": return `${d.ok ? "ok" : "FAILED"}${s(d.detail) ? ` · ${s(d.detail)}` : ""}`;
    case "voice.utterance": return `${clause(d)} ready, ${seconds(d.durationMs)} s of audio`;
    case "voice.playing": return `${clause(d)} started on ${s(d.sink)}`;
    case "voice.done": return `${clause(d)} done on ${s(d.sink)}${d.interrupted === true ? ", interrupted" : d.final === true ? ", the line's last clause" : ""}`;
    case "voice.failed": return voiceFailedText(d);
    case "speech.partial": case "speech.early": return `${s(d.speaker) ? `${s(d.speaker)}: ` : ""}${s(d.text)}…`;
    case "speech.retracted": return `took back: ${s(d.text)}`;
    case "chat.removed": return `removed ${s(d.id) || "a message"}${s(d.user) ? ` from ${s(d.user)}` : ""}`;
    case "tool.answer": return `${d.allow === true ? "allowed" : d.allow === false ? "denied" : "answered"} ${s(d.id)}`;
    case "attention.focus": return [s(d.kind), s(d.user) || s(d.speaker), s(d.text)].filter(Boolean).join(" · ");
    case "attention.resolve": return [s(d.resolution) || s(d.kind), s(d.text)].filter(Boolean).join(" · ");
    case "affect.state": return `${typeof d.valence === "number" ? d.valence.toFixed(2) : ""} ${s(d.mood)}${s(d.cause) ? ` · ${s(d.cause)}` : ""}`.trim();
    case "memory.recall.request": return `asked: ${s(d.query) || s(d.text)}`;
    case "memory.recall.reply": return `answered ${s(d.id)}${s(d.text) ? `: ${s(d.text)}` : ""}`;
    case "tool.request": return `asked for ${s(d.tool)}`;
    case "tool.result": return toolResultText(d);
    case "tool.timer": return d.missed === true ? `timer missed: ${s(d.note)}` : `timer went off: ${s(d.note)}`;
    default: return "";
  }
}

/** A clause named from 1: its `seq` plus one (DASH-BODY-024). */
const clause = (d: Record<string, unknown>): string => `clause ${(typeof d.seq === "number" && Number.isInteger(d.seq) && d.seq >= 0 ? d.seq : 0) + 1}`;
/** A clip length in seconds to one decimal (DASH-BODY-024). */
const seconds = (ms: unknown): string => ((Number(ms) || 0) / 1000).toFixed(1);

/** A sink that gave up: the sink, the clause, the reason and the fallback line said instead (DASH-BODY-026). */
// @spec DASH-BODY-026
function voiceFailedText(d: Record<string, unknown>): string {
  const fb = d.fallback && typeof d.fallback === "object" ? s((d.fallback as { text?: unknown }).text) : "";
  return `${s(d.sink)} gave up on ${clause(d)}: ${s(d.reason)}${fb ? `; said instead: "${fb}"` : ""}`;
}

/** A tool result in one line: the tool, the status in words (a refusal or error with its reason), how long it took and the start of its content (DASH-SHELL-UI-002). */
// @spec DASH-SHELL-UI-002, DASH-SET-TOOL-024
function toolResultText(d: Record<string, unknown>): string {
  const status = s(d.status);
  const reason = s(d.reason) ? reasonWords(s(d.reason)) : "";
  const words = status === "timeout" ? "timed out" : status === "refused" ? (reason ? `refused: ${reason}` : "refused") : status === "error" ? (reason ? `error: ${reason}` : "error") : status;
  const ms = Math.round(Number(d.durationMs) || 0);
  const content = typeof d.content === "string" ? d.content.trim() : "";
  return [s(d.tool), words, `${ms} ms`].filter((x) => x !== "").join(" · ") + (content ? ` · ${cut(content, RESULT_CUT)}` : "");
}

/** The small extras a row shows after its text (as the design draws them): a chat line's platform, a co-host line's emotion and the reason it spoke. */
export function rowExtras(ev: FeedEvent): { tag?: string; because?: string } {
  const d = (ev.data ?? {}) as Record<string, unknown>;
  if (ev.type === "chat.message") return s(d.platform) ? { tag: s(d.platform) } : {};
  if (ev.type === "brain.say") return { ...(s(d.emotion) ? { tag: s(d.emotion) } : {}), ...(s(d.reason) ? { because: s(d.reason) } : {}) };
  return {};
}

/** The badges of a row: an injected input, and whether it was stored in memory (DASH-SHELL-UI-002). */
// @spec DASH-BODY-047
export function rowBadges(ev: FeedEvent): string[] {
  const d = (ev.data ?? {}) as Record<string, unknown>;
  const preview = d.preview === true ? ["Preview"] : [];
  return d.injected === true ? ["injected", ...(d.remember === true ? ["remembered"] : []), ...preview] : preview;
}

/** The time zone abbreviation of the page's locale at `ms` ("PST", "UTC"). */
export function zoneAbbreviation(ms: number): string {
  return new Intl.DateTimeFormat(undefined, { timeZoneName: "short" }).formatToParts(new Date(ms)).find((p) => p.type === "timeZoneName")?.value ?? "local";
}

const sameDay = (a: Date, b: Date): boolean => a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();

/** A row's time in the viewer's local zone, with the date when the event is not from today (DASH-SHELL-UI-026). */
export function rowTime(ms: number, now: number): { date?: string; clock: string; iso: string } {
  const at = new Date(ms);
  const clock = at.toLocaleTimeString([], { hour12: false });
  const iso = Number.isFinite(at.getTime()) ? at.toISOString() : "";
  return sameDay(at, new Date(now)) ? { clock, iso } : { date: at.toLocaleDateString(undefined, { month: "short", day: "numeric" }), clock, iso };
}
