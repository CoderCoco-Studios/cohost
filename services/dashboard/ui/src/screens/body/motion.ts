// The figure's motion (design: The Body page, The figure; Flashing; Reduced motion). STUB: no timelines or boxes yet
// (DASH-BODY-013, DASH-BODY-016, DASH-BODY-017).
import type { PartId } from "./parts";

/** The boot flicker: the times, in ms from the first draw, at which the figure flashes. */
export const BOOT_FLICKER: readonly number[] = [];
/** The glitch: the times, in ms from its start, at which the figure flashes. */
export const GLITCH: readonly number[] = [];
/** How long the glitch marker stays on the figure, in ms. */
export const GLITCH_MS = 0;

/** The figure's SVG viewBox for the overview and for each part's lab (a lobe's box is the brain's). */
export const VIEW_BOXES: Readonly<Partial<Record<PartId | "overview", string>>> = {};
