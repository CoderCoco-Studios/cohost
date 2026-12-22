// The Body page as the operator meets it: the overview (figure, status strip, feed), the figure's parts as controls, opening
// and leaving a lab, the flow controls, the feed's Follow button, the header nav and the shortcuts (design: The Body page;
// The UI, Routing).
//
// The page's hooks these tests read: the figure is the element marked `data-region="figure"`, the status strip
// `data-region="status-strip"`, and each organ and lobe on the figure an element carrying `data-part="<part id>"`.
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { act, screen, userEvent, within } from "./helpers/render";
import { plainLine } from "../../ui/src/screens/body/feedScope";
import { before, boot, inLab, feed, figure, frame, go, rows, services, settle, strip } from "./body-fixture";

const ORGAN_NAMES = ["Eyes", "Ears", "Mouth", "Spine", "Nerves", "Brain"];
const LOBE_NAMES = ["Thinking", "Attention", "Mood", "Persona", "Short-term memory", "Long-term memory"];
const tile = (name: string) => within(strip()).getByRole("button", { name: new RegExp(`^${name}\\b`) });
const nameOf = (el: Element) => el.getAttribute("aria-label") ?? el.textContent ?? "";

// @spec DASH-BODY-001, DASH-SHELL-NAV-001
test("the Body page is home: an empty hash opens its overview with the figure, the status strip and the feed, in that order", () => {
  boot("");
  const [f, s, l] = [figure(), strip(), feed()];
  assert.ok(before(f, s), "the figure comes before the status strip");
  assert.ok(before(s, l), "the status strip comes before the feed");
  assert.equal(screen.getByRole("navigation", { name: "Main" }).querySelector("[aria-current=page]")?.textContent, "Body");
});

// @spec DASH-BODY-005, DASH-BODY-015
test("the status strip has one button per organ then per lobe, each with its name and its status as a shape and a word", () => {
  boot();
  const tiles = within(strip()).getAllByRole("button");
  assert.equal(tiles.length, 12);
  tiles.forEach((t, i) => {
    const name = [...ORGAN_NAMES, ...LOBE_NAMES][i]!;
    assert.ok(t.textContent!.startsWith(name), `tile ${i} is ${name}: ${t.textContent}`);
    assert.equal(t.tagName, "BUTTON");
    assert.ok(t.querySelector("svg"), `${name} shows its status shape`);
  });
  assert.match(tile("Eyes").textContent!, /Up/);
  assert.match(tile("Spine").textContent!, /connected/i);
  assert.match(tile("Persona").textContent!, /Up/, "Persona shows cortex's status");
});

// @spec DASH-BODY-005
test("a tile follows the services snapshot: a unit going down marks its part", () => {
  const { app } = boot();
  act(() => { services(app, { ears: { state: "down" } }); });
  assert.match(tile("Ears").textContent!, /Down/);
  assert.match(tile("Eyes").textContent!, /Up/);
});

// @spec DASH-BODY-007, DASH-BODY-039, DASH-BODY-042
test("the tiles show their key numbers: counts of live events, a dash before Mood has a state, then its valence and word", () => {
  const { app } = boot();
  frame(app, "vision.summary", { text: "old" }, { replay: true });
  frame(app, "vision.summary", { text: "a" });
  frame(app, "vision.summary", { text: "b" });
  act(() => { app.clock.tick(1000); });
  assert.match(tile("Eyes").textContent!, /(^|\D)2(\D|$)/, "two live, the replayed one not counted");
  assert.match(tile("Mood").textContent!, /[-–—]/);
  frame(app, "affect.state", { valence: 0.5, arousal: 0.2, mood: "happy" });
  assert.match(tile("Mood").textContent!, /0\.50/);
  assert.match(tile("Mood").textContent!, /happy/);
});

// @spec DASH-BODY-040, DASH-BODY-007
test("opening the Body page reads GET /viewers and the working-memory section for the Long-term and Short-term memory tiles", async () => {
  const { app } = boot();
  await settle();
  assert.equal(app.fetch.callsTo("GET /viewers").length, 1);
  assert.equal(app.fetch.callsTo("GET /config/brain.working_memory_events").length, 1, "the working-memory setting is read from the section the server declares");
  assert.match(tile("Long-term memory").textContent!, /(^|\D)2(\D|$)/);
  assert.match(tile("Short-term memory").textContent!, /(^|\D)24(\D|$)/);
});

// @spec DASH-BODY-041
test("a locked page shows 'locked' on the Long-term memory tile and opens no Access dialog for it", async () => {
  boot("#body", (app) => app.fetch.on("GET /viewers", { status: 401, text: "unauthorized" }));
  await settle();
  assert.match(tile("Long-term memory").textContent!, /locked/i);
  assert.equal(screen.queryByRole("dialog"), null);
});

// @spec DASH-BODY-007
test("Persona's tile tells how long ago the personality was last reloaded", () => {
  const { app } = boot();
  frame(app, "control", { cmd: "reload_personality" });
  assert.match(tile("Persona").textContent!, /last reloaded .* ago/);
});

// @spec DASH-BODY-012
test("the figure draws each organ and lobe as one element marked with its part, the lobes with their motifs", () => {
  boot();
  const f = figure();
  for (const id of ["eyes", "ears", "mouth", "spine", "nerves", "brain"]) assert.equal(f.querySelectorAll(`[data-part="${id}"]`).length, 1, id);
  const motifs: Record<string, string> = { thinking: "die", attention: "radar", mood: "waveform", persona: "sigil", "short-term-memory": "ram", "long-term-memory": "platters" };
  for (const [id, motif] of Object.entries(motifs)) {
    const lobes = f.querySelectorAll(`[data-part="${id}"]`);
    assert.equal(lobes.length, 1, id);
    assert.equal(lobes[0]!.getAttribute("data-motif"), motif, id);
  }
});

// @spec DASH-BODY-015
test("each organ and lobe on the figure is focusable, named by the part, and described by its status", () => {
  boot();
  const parts = [...figure().querySelectorAll<HTMLElement>("[data-part]")];
  assert.equal(parts.length, 12);
  for (const el of parts) {
    const focusable = el.tabIndex >= 0 || ["A", "BUTTON"].includes(el.tagName);
    assert.ok(focusable, `${el.dataset.part} is focusable`);
    assert.ok([...ORGAN_NAMES, ...LOBE_NAMES].includes(nameOf(el)), `${el.dataset.part} is named by its part: ${nameOf(el)}`);
    const described = (el.getAttribute("aria-describedby") ?? "").split(/\s+/).filter(Boolean).map((id) => document.getElementById(id)?.textContent ?? "").join(" ")
      + (el.getAttribute("aria-description") ?? "");
    assert.match(described, /Up|connected/i, `${el.dataset.part} is described by its status`);
  }
});

// @spec DASH-BODY-008
test("a tile or an organ on the figure opens that part's lab; a lobe on the figure opens its lab directly", async () => {
  const user = userEvent.setup();
  boot();
  await user.click(tile("Eyes"));
  assert.equal(location.hash, "#body/eyes");
  go("#body");
  await user.click(figure().querySelector<HTMLElement>('[data-part="ears"]')!);
  assert.equal(location.hash, "#body/ears");
  go("#body");
  await user.click(figure().querySelector<HTMLElement>('[data-part="mood"]')!);
  assert.equal(location.hash, "#body/brain/mood", "no stop at the Brain lab");
  go("#body");
  await user.click(tile("Long-term memory"));
  assert.equal(location.hash, "#body/brain/long-term-memory");
});

// @spec DASH-BODY-008, DASH-BODY-015
test("a part on the figure opens its lab from the keyboard", async () => {
  const user = userEvent.setup();
  boot();
  figure().querySelector<HTMLElement>('[data-part="nerves"]')!.focus();
  await user.keyboard("{Enter}");
  assert.equal(location.hash, "#body/nerves");
});

// @spec DASH-BODY-010
test("a lab's h1 is the part's name, under it a description naming its units, and Back goes up one level", async () => {
  const user = userEvent.setup();
  boot("#body/brain/mood");
  assert.equal(screen.getByRole("heading", { level: 1 }).textContent, "Mood");
  assert.match(document.querySelector("main")!.textContent!, /affect/);
  await user.click(screen.getByRole("button", { name: /^Back/ }));
  assert.equal(location.hash, "#body/brain");
  assert.equal(screen.getByRole("heading", { level: 1 }).textContent, "Brain");
  await user.click(screen.getByRole("button", { name: /^Back/ }));
  assert.equal(location.hash, "#body");
});

// @spec DASH-BODY-010
test("Back from an organ's lab opens the overview", async () => {
  const user = userEvent.setup();
  boot("#body/mouth");
  assert.equal(screen.getByRole("heading", { level: 1 }).textContent, "Mouth");
  for (const unit of ["voice", "mouth", "avatar"]) assert.match(document.querySelector("main")!.textContent!, new RegExp(`\\b${unit}\\b`), unit);
  await user.click(screen.getByRole("button", { name: /^Back/ }));
  assert.equal(location.hash, "#body");
});

// @spec DASH-BODY-009, DASH-BODY-018
test("in a lab the figure, the lab and the feed are all on the page, in the order figure, lab, feed", () => {
  boot("#body/eyes");
  const h1 = screen.getByRole("heading", { level: 1 });
  assert.ok(before(figure(), h1), "figure before the lab");
  assert.ok(before(h1, feed()), "lab before the feed");
});

// @spec DASH-BODY-FLOW-013, DASH-BODY-FLOW-014
test("under the figure, Slow-mo and Freeze are toggle buttons carrying aria-pressed", async () => {
  const user = userEvent.setup();
  boot();
  for (const name of ["Slow-mo", "Freeze"]) {
    const b = screen.getByRole("button", { name });
    assert.ok(before(figure(), b), `${name} is under the figure`);
    assert.equal(b.getAttribute("aria-pressed"), "false");
    await user.click(b);
    assert.equal(b.getAttribute("aria-pressed"), "true");
    await user.click(b);
    assert.equal(b.getAttribute("aria-pressed"), "false");
  }
});

// @spec DASH-BODY-FLOW-015
test("neither Freeze nor Slow-mo holds up the feed", async () => {
  const user = userEvent.setup();
  const { app } = boot();
  await user.click(screen.getByRole("button", { name: "Freeze" }));
  await user.click(screen.getByRole("button", { name: "Slow-mo" }));
  frame(app, "chat.message", { user: "ada", text: "still here" });
  assert.match(rows().at(-1)?.textContent ?? "", /still here/);
});

// @spec DASH-BODY-019, DASH-BODY-020, DASH-BODY-021, DASH-BODY-045
test("the overview's feed shows every rendered type; a lab's feed only its part's rows, with its lab-only types kept while the overview was open", () => {
  const { app } = boot();
  frame(app, "chat.message", { user: "ada", text: "hello" });
  frame(app, "vision.summary", { text: "a red car" });
  frame(app, "speech.partial", { text: "a gue" });
  assert.equal(rows().length, 2, "the overview leaves speech.partial out");
  go("#body/ears");
  assert.deepEqual(rows().map((r) => /a gue|hello|red car/.exec(r.textContent ?? "")?.[0]), ["a gue"], "the partial received on the overview is kept");
  frame(app, "speech.partial", { text: "a guess" });
  assert.deepEqual(rows().map((r) => /a guess|a gue|hello|red car/.exec(r.textContent ?? "")?.[0]), ["a gue", "a guess"]);
  go("#body/eyes");
  assert.deepEqual(rows().map((r) => /hello|red car/.exec(r.textContent ?? "")?.[0]), ["red car"]);
});

// @spec DASH-BODY-023
test("the Spine lab's feed is unscoped and each row says in plain words what the event is", () => {
  const { app } = boot("#body/spine");
  inLab("Spine");
  frame(app, "chat.message", { user: "ada", text: "hello" });
  frame(app, "voice.utterance", { id: "l", seq: 0, durationMs: 1800 });
  assert.equal(rows().length, 2);
  assert.ok(rows()[0]!.textContent!.includes(plainLine({ type: "chat.message", data: { user: "ada", text: "hello" } })), "the chat row carries its plain-language line");
  assert.ok(rows()[1]!.textContent!.includes(plainLine({ type: "voice.utterance", data: { id: "l", seq: 0, durationMs: 1800 } })), "the utterance row carries its plain-language line");
  assert.match(rows()[1]!.textContent!, /length, not a delay/);
});

// @spec DASH-BODY-FLOW-020, DASH-BODY-LAB-051
test("a brain.say or voice.* row has a Follow button that opens the Spine lab's Follow one line on that line id; other rows have none", async () => {
  const user = userEvent.setup();
  const { app } = boot();
  frame(app, "chat.message", { user: "ada", text: "hello" });
  frame(app, "brain.say", { id: "line-42", text: "hi ada", emotion: "happy", reason: "chat" });
  frame(app, "voice.playing", { id: "line-42", seq: 0, sink: "discord" });
  const [chat, say, playing] = rows();
  assert.equal(within(chat!).queryByRole("button", { name: /Follow/ }), null);
  assert.ok(within(playing!).getByRole("button", { name: /Follow/ }));
  await user.click(within(say!).getByRole("button", { name: /Follow/ }));
  assert.equal(location.hash, "#body/spine");
  assert.equal((screen.getByRole("textbox", { name: /line id/i }) as HTMLInputElement).value, "line-42");
});

// @spec DASH-SHELL-NAV-002
test("the nav reads Body, Services, Viewers, Settings and Docs, and marks Body current on the overview and in every lab", () => {
  for (const hash of ["#body", "#body/eyes", "#body/brain", "#body/brain/persona"]) {
    const { unmount } = boot(hash);
    const nav = screen.getByRole("navigation", { name: "Main" });
    assert.deepEqual([...nav.querySelectorAll("a")].map((a) => a.textContent), ["Body", "Services", "Viewers", "Settings", "Docs"], hash);
    assert.deepEqual([...nav.querySelectorAll("[aria-current=page]")].map((a) => a.textContent), ["Body"], hash);
    unmount();
  }
});

// @spec DASH-SHELL-NAV-003
test("1 opens Body; / opens the Mouth lab and focuses its line field", async () => {
  const user = userEvent.setup();
  boot("#settings");
  await user.keyboard("1");
  assert.equal(location.hash, "#body");
  await user.keyboard("/");
  assert.equal(location.hash, "#body/mouth");
  assert.equal(document.activeElement?.getAttribute("data-shortcut"), "say");
});

// @spec DASH-SHELL-NAV-003, DASH-BODY-010
test("Esc with no dialog open goes up one level on the Body page, as Back does", async () => {
  const user = userEvent.setup();
  boot("#body/brain/thinking");
  await user.keyboard("{Escape}");
  assert.equal(location.hash, "#body/brain");
  await user.keyboard("{Escape}");
  assert.equal(location.hash, "#body");
  go("#body/eyes");
  await user.keyboard("{Escape}");
  assert.equal(location.hash, "#body");
});

// @spec DASH-SHELL-NAV-003
test("Esc with a dialog open closes the dialog and leaves the lab open", async () => {
  const user = userEvent.setup();
  boot("#body/brain/mood");
  inLab("Mood");
  await user.keyboard("?");
  assert.ok(screen.getByRole("dialog"));
  await user.keyboard("{Escape}");
  assert.equal(screen.queryByRole("dialog"), null);
  assert.equal(location.hash, "#body/brain/mood");
});

// @spec DASH-BODY-FLOW-011, DASH-BODY-FLOW-012
test("a feed row is reachable from the keyboard: focus highlights its route, Enter draws its packet again", async () => {
  const user = userEvent.setup();
  const { app } = boot();
  act(() => { app.socket().message({ id: "90-0", type: "chat.message", ts: 1, source: "chat", data: { user: "ada", text: "hello" } }); });
  const row = rows()[0]!;
  assert.equal(row.tabIndex, 0, "the row is in the tab order");
  act(() => { row.focus(); });
  assert.ok(figure().querySelector("[data-route-highlight]"), "focus highlights the route, as hover does");
  const before = figure().querySelectorAll('[data-packet][data-event-id="90-0"]').length;
  await user.keyboard("{Enter}");
  assert.equal(figure().querySelectorAll('[data-packet][data-event-id="90-0"]').length, before + 1);
  act(() => { row.blur(); });
  assert.equal(figure().querySelector("[data-route-highlight]"), null);
});

// @spec DASH-SHELL-NAV-003
test("the shortcut list names the Mouth lab for / and says Esc goes up a level", async () => {
  const user = userEvent.setup();
  boot();
  await user.keyboard("?");
  const text = screen.getByRole("dialog", { name: "Keyboard shortcuts" }).textContent!;
  assert.match(text, /Mouth lab/);
  assert.match(text, /Body/);
  assert.match(text, /up one level/i);
  assert.doesNotMatch(text, /\bLive\b/);
});
