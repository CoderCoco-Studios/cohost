import type { ServiceHealth, StackSnapshot } from "./types";

/** States that need the operator's attention: they sort first on the Services screen and are counted beside its nav item. */
const ATTENTION = new Set(["down", "crash-looping", "stale"]);

export const needsAttention = (s: Pick<ServiceHealth, "state">): boolean => ATTENTION.has(s.state);

/**
 * The optional services the latest `stack` message derives off and that have no container, each with the reason that keeps it
 * off (DASH-HOST-UI-071): Off, not a fault.
 */
// @spec DASH-HOST-UI-071
export function offServices(stack: Pick<StackSnapshot, "services" | "derived"> | null): Map<string, string> {
  const containers = new Set((stack?.services ?? []).map((c) => c.service));
  return new Map((stack?.derived ?? []).filter((d) => !d.on && !containers.has(d.service)).map((d) => [d.service, d.reason ?? ""]));
}

/** The services needing attention (DASH-SHELL-UI-007), an Off one never among them (DASH-HOST-UI-071). */
export const attentionCount = (services: readonly Pick<ServiceHealth, "service" | "state">[] | null, off: ReadonlyMap<string, string> = new Map()): number =>
  (services ?? []).filter((s) => !off.has(s.service) && needsAttention(s)).length;
