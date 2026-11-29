// The feed's scoping (design: The Body page, The feed). STUB: scopes nothing yet (DASH-BODY-019 to DASH-BODY-023).
import type { FeedEvent } from "../../state/types";
import type { PartId } from "./parts";

/** The overview, or the lab of a part. */
export type FeedScope = "overview" | PartId;

/** The part-internal types a lab's feed adds as rows the overview leaves out (DASH-BODY-021). */
export const LAB_TYPES: Readonly<Partial<Record<PartId, readonly string[]>>> = {};

/** Whether a received event is a row of the feed in this scope. */
export function inScope(_scope: FeedScope, _ev: Pick<FeedEvent, "type"> & { data?: unknown }): boolean {
  return false;
}

/** The Spine lab's plain-language line saying what an event is (DASH-BODY-023). */
export function plainLine(_ev: Pick<FeedEvent, "type"> & { data?: unknown }): string {
  return "";
}
