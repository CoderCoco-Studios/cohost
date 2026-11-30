// The status strip's statuses and key numbers (design: The Body page, Overview).
import type { StatusInfo } from "../../components/Status";
import { offServices } from "../../state/derive";
import type { FeedEvent, HealthState, ServiceHealth, StackSnapshot } from "../../state/types";
import { agoWords } from "../services/model";
import { LOBES, part, type PartId } from "./parts";

/** The window of the counted key numbers, and of the Spine's rate (DASH-BODY-007). */
export const COUNT_WINDOW_MS = 5 * 60_000;
export const RATE_WINDOW_MS = 10_000;

/** The live events the page received, on its own clock, for the counted key numbers. */
export interface ActivityLog {
  /** Records a received event at page time `at`; one of the connect replay is not recorded (DASH-BODY-039). */
  record(ev: FeedEvent, replay: boolean, at: number): void;
  /** The recorded events received in `(now - windowMs, now]`, oldest first. */
  within(now: number, windowMs: number): readonly { ev: FeedEvent; at: number }[];
}

/** Keeps the live events of the last 5 min (the longest window read), dropping older ones as new ones arrive. */
// @spec DASH-BODY-039
export function createActivityLog(): ActivityLog {
  let list: { ev: FeedEvent; at: number }[] = [];
  return {
    record(ev, replay, at) {
      if (replay) return;
      list.push({ ev, at });
      const cut = list.findIndex((e) => at - e.at < COUNT_WINDOW_MS);
      if (cut > 0) list = list.slice(cut);
    },
    within: (now, windowMs) => list.filter((e) => e.at <= now && now - e.at < windowMs),
  };
}

export interface TileInputs {
  /** The page clock. */
  now: number;
  log: ActivityLog;
  /** The latest event of each type, live or replayed (the feed's `latest`). */
  latest: Readonly<Record<string, FeedEvent>>;
  /** The latest `reload_personality` `control` seen, live or replayed. */
  lastReload?: FeedEvent;
  /** `GET /viewers`: the viewers it listed, `locked` on a 401, `failed` on any other failure, undefined before it answers. */
  viewers?: number | "locked" | "failed";
  /** The `brain.working_memory_events` setting, undefined until read. */
  workingMemoryEvents?: number;
  services: readonly ServiceHealth[] | null;
  stack: StackSnapshot | null;
}

/** The folded states, worst first (DASH-BODY-005); `off` only when every unit is off. */
type Fold = "failed" | "degraded" | "off" | "unknown" | "ok";
const RANK: Fold[] = ["failed", "degraded", "unknown", "ok"];
const FOLD_STATUS: Record<Fold, StatusInfo> = {
  failed: { status: "bad", word: "Down" }, degraded: { status: "warn", word: "Degraded" }, off: { status: "stopped", word: "Off" },
  unknown: { status: "stopped", word: "Unknown" }, ok: { status: "ok", word: "Up" },
};
const foldOf = (state: HealthState | undefined): Fold =>
  state === "down" || state === "crash-looping" ? "failed" : state === "degraded" || state === "stale" ? "degraded" : state === "up" ? "ok" : "unknown";

/** A part's status, or undefined for none (DASH-BODY-005, DASH-BODY-006). */
// @spec DASH-BODY-005, DASH-BODY-006
export function partStatus(id: PartId, inputs: Pick<TileInputs, "services" | "stack">): StatusInfo | undefined {
  if (id === "spine") {
    const bus = inputs.stack?.bus;
    return bus === "connected" ? { status: "ok", word: "Bus connected" } : bus === "unreachable" ? { status: "bad", word: "Bus unreachable" } : undefined;
  }
  if (id === "brain") {
    const lobes = LOBES.map((l) => partStatus(l, inputs)).filter((s): s is StatusInfo => s !== undefined);
    const worst = (s: StatusInfo): number => (s.status === "bad" ? 0 : s.status === "warn" || s.status === "building" ? 1 : s.word === "Off" ? 2 : s.status === "stopped" ? 3 : 4);
    return lobes.toSorted((a, b) => worst(a) - worst(b))[0];
  }
  const units = part(id)?.units ?? [];
  if (units.length === 0) return undefined;
  const off = offServices(inputs.stack);
  // A unit the stack derives off is left out; the part is Off only when every unit is.
  const on = units.filter((u) => !off.has(u));
  if (on.length === 0) return FOLD_STATUS.off;
  const folds = on.map((u) => foldOf(inputs.services?.find((s) => s.service === u)?.state));
  return FOLD_STATUS[RANK.find((r) => folds.includes(r)) ?? "unknown"];
}

const DASH = "—";
const COUNTED: Partial<Record<PartId, string>> = {
  eyes: "vision.summary", ears: "speech.heard", nerves: "chat.message", thinking: "brain.say", attention: "attention.focus",
};

/** A part's key number as the tile shows it (DASH-BODY-007, DASH-BODY-041, DASH-BODY-042). */
// @spec DASH-BODY-007, DASH-BODY-041, DASH-BODY-042, DASH-BODY-047
export function keyNumber(id: PartId, inputs: TileInputs): string {
  const { now, log } = inputs;
  const counted = COUNTED[id];
  if (counted) return `${log.within(now, COUNT_WINDOW_MS).filter((e) => e.ev.type === counted).length} in 5 min`;
  switch (id) {
    case "mouth": {
      const lines = new Set(log.within(now, COUNT_WINDOW_MS).filter((e) => e.ev.type === "voice.playing" && (e.ev.data as { preview?: unknown }).preview !== true).map((e) => String((e.ev.data as { id?: unknown }).id)));
      return `${lines.size} ${lines.size === 1 ? "line" : "lines"} in 5 min`;
    }
    case "spine": return `${(log.within(now, RATE_WINDOW_MS).length / 10).toFixed(1)} events/s`;
    case "brain": {
      const lobes = LOBES.map((l) => partStatus(l, inputs)).filter((s): s is StatusInfo => s !== undefined);
      return `${lobes.filter((s) => s.status === "ok").length} of ${lobes.length} ok`;
    }
    case "mood": {
      const d = inputs.latest["affect.state"]?.data as { valence?: unknown; mood?: unknown } | undefined;
      return d && typeof d.valence === "number" ? `${d.valence.toFixed(2)} ${typeof d.mood === "string" ? d.mood : ""}`.trim() : DASH;
    }
    case "persona": return inputs.lastReload ? `last reloaded ${agoWords(now - inputs.lastReload.ts)} ago` : DASH;
    case "short-term-memory": return inputs.workingMemoryEvents === undefined ? DASH : `${inputs.workingMemoryEvents} events`;
    case "long-term-memory": {
      const v = inputs.viewers;
      return v === "locked" ? "locked" : typeof v === "number" ? `${v} ${v === 1 ? "viewer" : "viewers"}` : DASH;
    }
    default: return DASH;
  }
}
