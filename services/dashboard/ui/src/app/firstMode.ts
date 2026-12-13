import type { Api } from "../state/api";
import { recoveryState, type RecoveryState } from "./RecoveryScreen";
import { setupState, type SetupState } from "./SetupScreen";

/** The mode whose screen takes the place of the shell, or null for the shell itself. */
export type FirstMode = { mode: "setup"; state: SetupState } | { mode: "recovery"; state: RecoveryState } | null;

/**
 * What the page asks before it renders and before the feed socket opens: `GET /setup` first, and `GET /recovery` only when the
 * dashboard is not in setup mode (DASH-HOST-SETUP-006, DASH-HOST-RCV-013). The sink view asks neither.
 */
// @spec DASH-HOST-SETUP-006, DASH-HOST-RCV-013
export async function firstMode(api: Pick<Api, "get">, sink: boolean): Promise<FirstMode> {
  if (sink) return null;
  const setup = await setupState(api);
  if (setup) return { mode: "setup", state: setup };
  const recovery = await recoveryState(api);
  return recovery ? { mode: "recovery", state: recovery } : null;
}
