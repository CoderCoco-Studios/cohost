// Mouth's outputs as its heartbeat states them (DASH-SRV-ROUTE-003, mouth MOUTH-LIVE-006).

/** The output kinds mouth knows (MOUTH-LIVE-003). */
export const OUTPUT_KINDS = ["discord", "dryrun", "file", "http"] as const;

/** One running mouth output as mouth's heartbeat detail states it (MOUTH-LIVE-006). */
export interface OutputState { id: string; enabled: boolean; gain_db?: number }

/** The outputs of mouth's heartbeat detail: `[set_routing rejected: <reason>; ]routing {<json>}`; none when it says no routing. */
export function parseRouting(detail: unknown): OutputState[] {
  if (typeof detail !== "string") return [];
  const at = detail.indexOf("routing {");
  if (at < 0) return [];
  try {
    const json = JSON.parse(detail.slice(at + "routing ".length)) as Record<string, { enabled?: unknown; gain_db?: unknown }>;
    return Object.entries(json).map(([id, o]) => ({ id, enabled: o?.enabled === true, ...(typeof o?.gain_db === "number" ? { gain_db: o.gain_db } : {}) }));
  } catch { return []; }
}

