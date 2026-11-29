// The labs' Wiring lists (design: The Body page, Labs). STUB: empty until the labs are built (DASH-LAB-004, DASH-LAB-005).
import type { PartId } from "./parts";

export type WiringStatus = "Exists today" | "Needs backend";

export interface WiringEntry {
  /** The call, as the lab's Wiring list names it (`POST /control {cmd: "say"}`). */
  call: string;
  status: WiringStatus;
}

/** One list per lab. */
export const WIRING: Readonly<Partial<Record<PartId, readonly WiringEntry[]>>> = {};
