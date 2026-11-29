// The status strip's statuses and key numbers (design: The Body page, Overview). STUB: reads nothing yet
// (DASH-BODY-005 to DASH-BODY-007, DASH-BODY-039, DASH-BODY-041, DASH-BODY-042).
import type { StatusInfo } from "../../components/Status";
import type { FeedEvent, ServiceHealth, StackSnapshot } from "../../state/types";
import type { PartId } from "./parts";

/** The live events the page received, on its own clock, for the counted key numbers. */
export interface ActivityLog {
  /** Records a received event at page time `at`; one of the connect replay is not recorded (DASH-BODY-039). */
  record(ev: FeedEvent, replay: boolean, at: number): void;
}

export function createActivityLog(): ActivityLog {
  return { record() {} };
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

/** A part's status, or undefined for none (DASH-BODY-005, DASH-BODY-006). */
export function partStatus(_id: PartId, _inputs: Pick<TileInputs, "services" | "stack">): StatusInfo | undefined {
  return undefined;
}

/** A part's key number as the tile shows it (DASH-BODY-007, DASH-BODY-041, DASH-BODY-042). */
export function keyNumber(_id: PartId, _inputs: TileInputs): string {
  return "";
}
