// The figure's motion and layout: the flicker and glitch timelines, the glitch on live lines, the zoom, reduced motion and
// the stylesheet's lab columns and text sizes (design: The Body page, In a lab, The figure, Flashing, Reduced motion).
//
// The hooks these tests read: the figure's root (`data-region="figure"`) carries `data-glitch` while the glitch plays; its
// first `<svg>` is the drawing whose `viewBox` zooms; a packet is an element `[data-packet]` with `data-event-id`; in
// `styles/body.css` the lab layout is `.body-lab`, the scanlines `.holo-scan`, the parallax layers `.holo-layer` and the
// callouts `.holo-callout`.
import "./helpers/dom";
import { afterEach, test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { act, userEvent, within } from "./helpers/render";
import { boot, figure, go, rows } from "./body-fixture";
import { BOOT_FLICKER, GLITCH, VIEW_BOXES } from "../../ui/src/screens/body/motion";
import { bodyModel } from "../../ui/src/screens/body/model";

const css = readFileSync(new URL("../../ui/src/styles/body.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const sleep = (ms: number) => act(async () => { await new Promise((r) => setTimeout(r, ms)); });

/** The body of the first `@media (query) { ... }` block, matching braces. */
function media(text: string, query: string): string {
  const at = text.indexOf(`@media ${query}`);
  assert.ok(at >= 0, `no @media ${query}`);
  let depth = 0, i = text.indexOf("{", at);
  const start = i + 1;
  for (; i < text.length; i++) { if (text[i] === "{") depth++; else if (text[i] === "}" && --depth === 0) break; }
  return text.slice(start, i);
}
/** Declarations of every rule whose selector list has a selector containing `part`. */
function rules(text: string, part: string): string {
  return [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((m) => m[1]!.split(",").some((s) => s.includes(part))).map((m) => m[2]!).join(";");
}
const viewBox = () => figure().querySelector("svg")?.getAttribute("viewBox");

const realMatchMedia = window.matchMedia;
function reducedMotion(on: boolean): void {
  window.matchMedia = ((query: string) => ({
    matches: on && query.includes("prefers-reduced-motion: reduce"), media: query, onchange: null,
    addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false,
  })) as unknown as typeof window.matchMedia;
}
afterEach(() => { window.matchMedia = realMatchMedia; });

/** The most flashes in any window of 1000 ms. */
const worstSecond = (times: readonly number[]) => Math.max(0, ...times.map((t) => times.filter((u) => u >= t && u < t + 1000).length));

// @spec DASH-BODY-016
test("the boot flicker and the glitch each flash at most three times in any one second", () => {
  assert.ok(BOOT_FLICKER.length > 0, "the boot flicker flashes");
  assert.ok(GLITCH.length > 0, "the glitch flashes");
  assert.ok(worstSecond(BOOT_FLICKER) <= 3, `boot flicker: ${worstSecond(BOOT_FLICKER)}`);
  assert.ok(worstSecond(GLITCH) <= 3, `glitch: ${worstSecond(GLITCH)}`);
  assert.ok(worstSecond([...BOOT_FLICKER, ...GLITCH].toSorted((a, b) => a - b)) <= 3, "a glitch during the boot flicker still flashes at most three times a second");
});

// @spec DASH-BODY-043
test("a live brain.say or voice.failed plays the glitch; one of the connect replay plays none", () => {
  reducedMotion(false);
  const { app } = boot();
  const send = (type: string, replay: boolean) => act(() => { app.socket().message({ id: `${type}-${replay}`, type, ts: 1, source: "t", data: { id: "l", seq: 0, text: "hi", sink: "discord", reason: "x" }, ...(replay ? { replay: true } : {}) }); });
  send("brain.say", true);
  send("voice.failed", true);
  assert.equal(figure().hasAttribute("data-glitch"), false, "replayed events play no glitch");
  send("brain.say", false);
  assert.equal(figure().hasAttribute("data-glitch"), true, "a live brain.say glitches");
});

// @spec DASH-BODY-043
test("a live voice.failed plays the glitch", () => {
  reducedMotion(false);
  const { app } = boot();
  act(() => { app.socket().message({ id: "vf-1", type: "voice.failed", ts: 1, source: "t", data: { id: "l", seq: 0, sink: "discord", reason: "lost" } }); });
  assert.equal(figure().hasAttribute("data-glitch"), true);
});

// @spec DASH-BODY-013
test("opening a lab zooms the figure's viewBox to the part's box; a lobe's lab fills the pane with the brain", async () => {
  reducedMotion(false);
  boot();
  assert.ok(VIEW_BOXES.overview && VIEW_BOXES.eyes && VIEW_BOXES.brain, "boxes are defined");
  assert.equal(viewBox(), VIEW_BOXES.overview);
  go("#body/eyes");
  await sleep(1200);
  assert.equal(viewBox(), VIEW_BOXES.eyes);
  go("#body/brain/mood");
  await sleep(1200);
  assert.equal(viewBox(), VIEW_BOXES.brain);
});

// @spec DASH-BODY-017
test("under reduced motion the zoom jumps to the part's box and a live line plays no glitch", () => {
  reducedMotion(true);
  const { app } = boot();
  go("#body/eyes");
  assert.equal(viewBox(), VIEW_BOXES.eyes, "no animation: the box is set at once");
  act(() => { app.socket().message({ id: "bs-1", type: "brain.say", ts: 1, source: "t", data: { id: "l", text: "hi", emotion: "happy", reason: "x" } }); });
  assert.equal(figure().hasAttribute("data-glitch"), false);
  assert.equal(figure().hasAttribute("data-booting"), false, "no boot flicker");
});

// @spec DASH-BODY-017
test("the stylesheet's reduced-motion block stops the scanlines and the parallax", () => {
  const reduced = media(css, "(prefers-reduced-motion: reduce)");
  assert.match(rules(reduced, ".holo-scan"), /animation:\s*none/);
  assert.match(rules(reduced, ".holo-layer"), /transform:\s*none/);
});

// @spec DASH-BODY-009
test("the stylesheet lays a lab out in two columns from 1000 px and in one below", () => {
  const wide = rules(media(css, "(min-width: 1000px)"), ".body-lab");
  const cols = /grid-template-columns:\s*([^;]+)/.exec(wide)?.[1]?.trim() ?? "";
  assert.equal(cols.split(/\s+(?![^(]*\))/).length, 2, `two columns: ${cols}`);
  const base = rules(css.replace(/@media[^{]*\{[\s\S]*?\}\s*\}/g, ""), ".body-lab");
  const baseCols = /grid-template-columns:\s*([^;]+)/.exec(base)?.[1]?.trim() ?? "";
  assert.ok(baseCols.split(/\s+(?![^(]*\))/).filter(Boolean).length <= 1, `one column below 1000 px: ${baseCols}`);
});

// @spec DASH-BODY-014
test("every text in or around the figure is at least 16 px", () => {
  assert.ok(rules(css, ".holo-callout"), "the callouts have a rule");
  for (const m of css.matchAll(/font-size:\s*([\d.]+)(px|rem|em)/g)) {
    const px = Number(m[1]) * (m[2] === "px" ? 1 : 16);
    assert.ok(px >= 16, `font-size ${m[1]}${m[2]}`);
  }
  assert.doesNotMatch(css, /font-size:\s*(small|smaller|x-small|xx-small)/);
});

// @spec DASH-BODY-FLOW-012
test("clicking a feed row draws its packet again as one new packet, a replayed row too", async () => {
  reducedMotion(false);
  const user = userEvent.setup();
  const { app } = boot();
  act(() => {
    app.socket().message({ id: "77-0", type: "chat.message", ts: 1, source: "chat", data: { user: "ada", text: "old" }, replay: true });
    app.socket().message({ id: "78-0", type: "chat.message", ts: 2, source: "chat", data: { user: "bo", text: "new" } });
  });
  const packets = (id: string) => figure().querySelectorAll(`[data-packet][data-event-id="${id}"]`).length;
  const live = packets("78-0");
  await user.click(within(rows()[1]!).getByText(/new/));
  assert.equal(packets("78-0"), live + 1);
  assert.equal(packets("77-0"), 0, "the replay drew nothing");
  await user.click(within(rows()[0]!).getByText(/old/));
  assert.equal(packets("77-0"), 1, "a replayed row draws when clicked");
});

// @spec DASH-BODY-FLOW-018, DASH-BODY-FLOW-009
test("under reduced motion pulses and routes are marked statically, nothing flashes, and a row click draws a highlight", async () => {
  reducedMotion(true);
  const user = userEvent.setup();
  const { app } = boot();
  const send = (id: string, type: string, data: Record<string, unknown> = {}) => act(() => { app.socket().message({ id, type, ts: 1, source: "t", data }); });
  send("r1", "brain.status", { state: "idle" });
  send("r2", "service.lifecycle", { action: "restart", service: "voice", by: "dashboard", ok: true });
  send("r3", "inject.request", { target: "chat", kind: "text" });
  send("r4", "inject.result", { id: "x", ok: true });
  assert.ok(figure().querySelector('[data-part="spine"][data-marked]'), "the pulse's part is marked");
  assert.equal(figure().querySelector("[data-flash]"), null, "nothing flashes");
  assert.equal(figure().querySelector("[data-packet]"), null, "no packet travels");
  send("r5", "chat.message", { user: "ada", text: "hi" });
  assert.ok(figure().querySelector("[data-route-highlight]"), "a route is a static highlight");
  await user.click(within(rows().at(-1)!).getByText(/hi/));
  await user.click(within(rows()[0]!).getByText(/idle/));
  assert.equal(figure().querySelector("[data-packet]"), null);
});

// @spec DASH-BODY-FLOW-013, DASH-BODY-FLOW-015
test("packets travel at the same rate whether or not other events keep arriving", async () => {
  reducedMotion(false);
  // A browser hands each frame the time the frame began, which is when it was asked for at the earliest.
  const realRaf = window.requestAnimationFrame, realCancel = window.cancelAnimationFrame;
  window.requestAnimationFrame = ((cb: FrameRequestCallback) => { const t = performance.now(); return window.setTimeout(() => cb(t), 16); }) as typeof window.requestAnimationFrame;
  window.cancelAnimationFrame = ((id: number) => window.clearTimeout(id)) as typeof window.cancelAnimationFrame;
  try {
  const progressAfter = async (stream: boolean) => {
    const { app, unmount } = boot();
    const model = bodyModel(app.rt.feed, app.rt.now, app.rt);
    act(() => { app.socket().message({ id: `p-${stream}`, type: "chat.message", ts: 1, source: "chat", data: { user: "a", text: "x" } }); });
    for (let i = 0; i < 12; i++) {
      if (stream) act(() => { app.socket().message({ id: `s-${i}`, type: "avatar.state", ts: 1, source: "avatar", data: { emotion: "neutral", intensity: 0, mouthOpen: 0, mouthSmile: 0 } }); });
      await sleep(20);
    }
    const p = model.queue.packets().find((x) => x.eventId === `p-${stream}`)?.progress ?? Infinity;
    unmount();
    return p;
  };
  const quiet = await progressAfter(false);
  const busy = await progressAfter(true);
  assert.ok(quiet > 0 && Number.isFinite(quiet), `the packet moved: ${quiet}`);
  assert.ok(busy >= quiet * 0.6, `with a stream of events it moved ${busy}, without ${quiet}`);
  } finally { window.requestAnimationFrame = realRaf; window.cancelAnimationFrame = realCancel; }
});

// @spec DASH-BODY-015
test("a part shows keyboard focus on its own shapes, and a pointer press draws no ring around the group", () => {
  const plainFocus = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((m) => m[1]!.split(",").some((s) => /\[data-part\]:focus\s*$/.test(s.trim())));
  assert.ok(plainFocus.length > 0, "a :focus rule for the figure's parts");
  for (const m of plainFocus) assert.match(m[2]!, /outline:\s*2px solid transparent/, "plain :focus draws no visible outline (transparent keeps it in forced-colours mode)");
  const visible = rules(css, "[data-part]:focus-visible");
  assert.match(visible, /outline:\s*2px solid transparent/, "no rectangle on keyboard focus either");
  assert.match(visible, /stroke:\s*var\(--holo-magenta\)/, "the part's own shapes take the accent stroke");
  assert.match(visible, /drop-shadow/, "and the glow");
});

// @spec DASH-BODY-011, DASH-BODY-FLOW-010
test("every figure animation that transforms an element sets its own box and origin, so it moves in place", () => {
  const keyframes = new Map([...css.matchAll(/@keyframes\s+([\w-]+)\s*\{([\s\S]*?\}\s*)\}/g)].map((m) => [m[1]!, m[2]!]));
  const transforming = new Set([...keyframes].filter(([, body]) => /transform\s*:/.test(body)).map(([name]) => name));
  assert.ok(transforming.has("holo-talk"), "the speaking bars' keyframes transform");
  const animated = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .map((m) => ({ sel: m[1]!.trim(), decl: m[2]! }))
    .filter(({ decl }) => [...decl.matchAll(/animation:\s*([\w-]+)/g)].some((a) => transforming.has(a[1]!)));
  assert.ok(animated.length >= 4, `the transforming animations are found: ${animated.map((a) => a.sel).join(" | ")}`);
  for (const { sel, decl } of animated) {
    assert.match(decl, /transform-box:\s*fill-box/, `${sel} sets transform-box: fill-box`);
    assert.match(decl, /transform-origin:\s*\S/, `${sel} sets a transform-origin`);
  }
});
