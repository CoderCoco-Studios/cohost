// The part map (design: The Body page, Parts). STUB: the types are the contract the tests are written against; the map is
// empty until it is built (DASH-BODY-002 to DASH-BODY-004, DASH-BODY-027 to DASH-BODY-038).

export type OrganId = "eyes" | "ears" | "mouth" | "spine" | "nerves" | "brain";
export type LobeId = "thinking" | "attention" | "mood" | "persona" | "short-term-memory" | "long-term-memory";
export type PartId = OrganId | LobeId;

export interface Part {
  id: PartId;
  /** The part's name as the page shows it ("Short-term memory"). */
  name: string;
  /** Its hash, `#body/<organ>` or `#body/brain/<lobe>`. */
  hash: string;
  /** The units whose heartbeats give its status (empty for the Spine, whose status is the bus reachability). */
  units: readonly string[];
  /** The bus event types it owns; a `control` it owns is written `control:<cmd>`. */
  types: readonly string[];
  /** True for a brain lobe. */
  lobe: boolean;
}

/** The organs, in the order of DASH-BODY-004. */
export const ORGANS: readonly OrganId[] = [];
/** The lobes, in the order of DASH-BODY-004. */
export const LOBES: readonly LobeId[] = [];
/** Every part: the organs, then the lobes. */
export const PARTS: readonly Part[] = [];

/** The part with this id. */
export function part(_id: PartId): Part | undefined {
  return undefined;
}

/** The part a hash names (`#body/eyes`, `#body/brain/mood`), or undefined. */
export function partByHash(_hash: string): Part | undefined {
  return undefined;
}

/** The part the map gives an event to: the Spine for every type no other part owns (DASH-BODY-003). */
export function ownerOf(_ev: { type: string; data?: unknown }): PartId | undefined {
  return undefined;
}
