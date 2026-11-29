// The figure's motion (design: The Body page, The figure; Flashing; Reduced motion): the flicker and glitch timelines the
// stylesheet's keyframes follow, how long each marker stays on the figure, and the box the zoom animates to for each part.
import type { PartId } from "./parts";

/**
 * The boot flicker: the times, in ms from the first draw, at which the figure flashes (bright after dim). `body.css` keyframes
 * `holo-boot` follow it: with a glitch at the same moment, still at most three flashes in any one second (DASH-BODY-016).
 */
export const BOOT_FLICKER: readonly number[] = [0, 500, 1100];
/** How long the boot marker (`data-booting`) stays on the figure, in ms: the `holo-boot` animation's length. */
export const BOOT_MS = 1400;
/** The glitch: the times, in ms from its start, at which the figure flashes. `body.css` keyframes `holo-glitch` follow it. */
export const GLITCH: readonly number[] = [0];
/** How long the glitch marker (`data-glitch`) stays on the figure, in ms: the `holo-glitch` animation's length. */
export const GLITCH_MS = 300;
/** How long the zoom between two boxes takes, in ms (none under reduced motion, DASH-BODY-017). */
export const ZOOM_MS = 650;

/** The figure's SVG viewBox for the overview and for each part's lab; a lobe's box is the brain's, so the brain fills the pane. */
// @spec DASH-BODY-013
export const VIEW_BOXES: Readonly<Record<PartId | "overview", string>> = {
  overview: "0 0 940 710",
  brain: "85 5 770 275",
  eyes: "290 236 360 180",
  ears: "200 225 540 190",
  mouth: "300 290 340 190",
  spine: "290 440 360 260",
  nerves: "180 540 580 170",
  thinking: "85 5 770 275",
  attention: "85 5 770 275",
  mood: "85 5 770 275",
  persona: "85 5 770 275",
  "short-term-memory": "85 5 770 275",
  "long-term-memory": "85 5 770 275",
};

/** Whether the viewer asked for reduced motion (`prefers-reduced-motion: reduce`). */
export function reducedMotion(): boolean {
  try { return typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches; } catch { return false; }
}

/** The most flashes the figure may show in any one second (DASH-BODY-016). */
export const FLASHES_PER_SECOND = 3;

/** Whether adding the flashes `add` (page times, ms) to the recent `times` keeps every one-second window within the budget. */
export function fitsFlashBudget(times: readonly number[], add: readonly number[]): boolean {
  const all = [...times, ...add].toSorted((a, b) => a - b);
  return all.every((t, i) => all.slice(i).filter((u) => u < t + 1000).length <= FLASHES_PER_SECOND);
}
