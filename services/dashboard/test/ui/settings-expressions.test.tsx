// The Emotion map card on the Avatar settings page (issue #385, dashboard/settings design: Emotion map): the settings store's
// `expressions` document edited block by block, validated as typed and by the server, saved whole with the store's etag.
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { act, fireEvent, screen, userEvent, within } from "./helpers/render";
import { boot, settle } from "./settings-helpers";
import { avatarRead, avatarSchema, listAnswer, model, rendererRead, status } from "./settings-avatar-fixture";

type Doc = Record<string, Record<string, unknown>>;
type Routes = NonNullable<Parameters<typeof boot>[0]>["routes"];

const text = (el: Element | null | undefined) => el?.textContent ?? "";
const sentBody = (c: { body?: string } | undefined) => JSON.parse(c?.body ?? "null") as { etag: string; expressions: Doc };

const MAP: Doc = {
  "vtube-studio": { neutral: "", happy: "Expr Happy", sad: "Expr Sad", gestures: { wave: "Anim Wave" } },
  browser: { happy: "joy", think: "", gestures: {} },
  "custom-app": { happy: "Smile", blush: "Blush" },
};

/** The map as another writer left it: `vmc.sad` changed. */
const THEIRS: Doc = { ...MAP, vmc: { sad: "Theirs" } };

const card = (): HTMLElement => screen.getByRole("region", { name: "Emotion map" });
const block = (name: string): HTMLElement => within(card()).getByRole("group", { name });
const field = (blk: string, label: string): HTMLInputElement => within(block(blk)).getByLabelText(label, { selector: "input" }) as HTMLInputElement;
const mapBar = (): HTMLElement => within(card()).getByRole("group", { name: "Save emotion map" });
const mapButton = (name: string): HTMLButtonElement => within(mapBar()).getByRole("button", { name }) as HTMLButtonElement;
const putCalls = (b: ReturnType<typeof boot>) => b.app.fetch.callsTo("PUT /avatar/expressions");

/** Mounts the Avatar page with the map answered by `GET /avatar/expressions` (etag `e1` unless `routes` replaces it). */
async function open(o: { map?: Doc; etag?: string; routes?: Routes; driver?: string } = {}) {
  const b = boot({
    section: "avatar", schema: avatarSchema,
    routes: {
      "GET /config/avatar": { json: { ...avatarRead, etag: o.etag ?? "e1", keys: { driver: { source: "literal", editable: true, value: o.driver ?? "browser", raw: JSON.stringify(o.driver ?? "browser") } } } },
      "GET /config/renderer": { json: { ...rendererRead(), etag: o.etag ?? "e1" } },
      "GET /avatar/models": { json: listAnswer([model("Kiki.vrm", { expressions: ["Blush", "happy", "wink"] }), model("Mimi.vrm", { expressions: ["Pout"] })], "Kiki.vrm") },
      "GET /avatar/renderer": { json: status() },
      "GET /avatar/expressions": { json: { etag: o.etag ?? "e1", expressions: o.map ?? MAP } },
      "PUT /avatar/expressions": { json: { ok: true, etag: "e2", restart: ["avatar"], warnings: [] } },
      ...o.routes,
    },
  });
  await screen.findByRole("heading", { level: 1, name: "Avatar" });
  await settle(8);
  return b;
}

// ---------------------------------------------------------------- loading (DASH-SET-036)

// @spec DASH-SET-036
test("the Avatar page shows an Emotion map card read from GET /avatar/expressions after the section's keys", async () => {
  const b = await open();
  assert.ok(card());
  assert.equal(b.app.fetch.callsTo("GET /avatar/expressions").length, 1);
  const renderer = screen.getByText("Avatar renderer").closest("details")!;
  assert.ok(renderer.compareDocumentPosition(card()) & Node.DOCUMENT_POSITION_FOLLOWING, "the card comes after the renderer group");
  assert.equal(field("browser", "happy").value, "joy");
});

// @spec DASH-SET-036
test("while the read has not succeeded the card shows the reason and Retry, no field and no Save; Retry reads it again", async () => {
  const b = await open({ routes: { "GET /avatar/expressions": { status: 500, json: { ok: false, detail: "store busy" } } } });
  assert.match(text(card()), /store busy/);
  assert.equal(within(card()).queryAllByRole("textbox").length + within(card()).queryAllByRole("combobox").length, 0, "no field");
  assert.equal(within(card()).queryByRole("button", { name: "Save" }), null, "no Save");
  b.app.fetch.on("GET /avatar/expressions", { json: { etag: "e1", expressions: MAP } });
  const user = userEvent.setup();
  await user.click(within(card()).getByRole("button", { name: /Retry/ }));
  await settle();
  assert.equal(field("vtube-studio", "happy").value, "Expr Happy");
  assert.equal(b.app.fetch.callsTo("GET /avatar/expressions").length, 2);
});

// @spec DASH-SET-036, DASH-SHELL-NAV-004
test("unsaved map edits ask before the page is closed and are kept when the page opens again", async () => {
  const b = await open();
  const ask = () => { const e = new Event("beforeunload", { cancelable: true }); window.dispatchEvent(e); return e.defaultPrevented; };
  assert.equal(ask(), false);
  const user = userEvent.setup();
  await user.clear(field("vtube-studio", "sad"));
  await user.type(field("vtube-studio", "sad"), "Cry");
  assert.equal(ask(), true);
  b.unmount();
  const again = boot({ app: b.app, section: "avatar", schema: avatarSchema });
  await screen.findByRole("heading", { level: 1, name: "Avatar" });
  await settle(8);
  assert.equal(field("vtube-studio", "sad").value, "Cry", "the edit is kept in the page's settings state");
  again.unmount();
});

// @spec DASH-SET-036
test("the card reads the map again each time the page opens while it holds no edit", async () => {
  const b = await open();
  b.unmount();
  b.app.fetch.on("GET /avatar/expressions", { json: { etag: "e7", expressions: THEIRS } }); // another tab, an import, the outbox
  const again = boot({ app: b.app, section: "avatar", schema: avatarSchema });
  await screen.findByRole("heading", { level: 1, name: "Avatar" });
  await settle(8);
  assert.equal(field("vmc", "sad").value, "Theirs");
  const user = userEvent.setup();
  await user.type(field("vmc", "happy"), "Joy");
  await user.click(mapButton("Save"));
  await settle();
  assert.equal(sentBody(putCalls(b).at(-1)).etag, "e7");
  again.unmount();
});

/** A reply the test answers later: `release` sends it. */
function held(reply: { json: unknown }) {
  let release!: () => void;
  const gate = new Promise<void>((r) => { release = r; });
  return { reply: async () => { await gate; return reply; }, release: () => act(async () => { release(); await new Promise((r) => setTimeout(r, 0)); }) };
}

/** Opens the page, leaves it, and opens it again with the map's read held open: the card shows the map it already holds. */
async function reopenHeld(answer: { json: unknown }) {
  const b = await open();
  b.unmount();
  const h = held(answer);
  b.app.fetch.on("GET /avatar/expressions", h.reply);
  const again = boot({ app: b.app, section: "avatar", schema: avatarSchema });
  await screen.findByRole("heading", { level: 1, name: "Avatar" });
  await settle(8);
  return { b, again, release: h.release };
}

// @spec DASH-SET-036
test("an edit made while a re-read is pending survives the read's answer", async () => {
  const { b, again, release } = await reopenHeld({ json: { etag: "e7", expressions: THEIRS } });
  assert.equal(field("vmc", "sad").value, "", "the map on screen stays while it is read again");
  const user = userEvent.setup();
  await user.type(field("vmc", "happy"), "Joy");
  await release();
  await settle();
  assert.equal(field("vmc", "happy").value, "Joy", "the edit is kept");
  assert.match(text(mapBar()), /edited/);
  await user.click(mapButton("Save"));
  await settle();
  assert.equal(sentBody(putCalls(b).at(-1)).etag, "e1", "the etag the edit was made on");
  again.unmount();
});

// @spec DASH-SET-036, DASH-SET-040
test("a save started while a re-read is pending is not undone by the read's answer", async () => {
  const { b, again, release } = await reopenHeld({ json: { etag: "e1", expressions: MAP } });
  const user = userEvent.setup();
  await user.type(field("vmc", "happy"), "Joy");
  await user.click(mapButton("Save"));
  await settle();
  await release();
  await settle();
  assert.equal(putCalls(b).length, 1);
  assert.equal(field("vmc", "happy").value, "Joy", "the saved value stays");
  assert.doesNotMatch(text(mapBar()), /edited/, "the saved map is the loaded one");
  assert.match(text(mapBar()), /Saved/);
  again.unmount();
});

// @spec DASH-SET-036
test("a re-read that fails leaves the map on screen as it was, with its etag", async () => {
  const b = await open();
  b.unmount();
  b.app.fetch.on("GET /avatar/expressions", { status: 500, json: { ok: false, detail: "store busy" } });
  const again = boot({ app: b.app, section: "avatar", schema: avatarSchema });
  await screen.findByRole("heading", { level: 1, name: "Avatar" });
  await settle(8);
  assert.equal(field("vtube-studio", "happy").value, "Expr Happy");
  const user = userEvent.setup();
  await user.type(field("vmc", "happy"), "Joy");
  await user.click(mapButton("Save"));
  await settle();
  assert.equal(sentBody(putCalls(b).at(-1)).etag, "e1");
  again.unmount();
});

// ---------------------------------------------------------------- blocks (DASH-SET-037)

// @spec DASH-SET-037
test("one group per driver of avatar.driver's enum but null, in schema order, then the document's other blocks; In use on the saved driver's", async () => {
  await open({ driver: "vmc" });
  const groups = within(card()).getAllByRole("group").filter((g) => g.getAttribute("aria-label") !== "Save emotion map").map((g) => g.getAttribute("aria-label"));
  assert.deepEqual(groups, ["vtube-studio", "vmc", "browser", "custom-app"]);
  assert.match(text(block("vmc")), /In use/);
  for (const other of ["vtube-studio", "browser", "custom-app"]) assert.doesNotMatch(text(block(other)), /In use/, other);
  assert.match(text(block("vtube-studio")), /hotkey/i);
  assert.match(text(block("vmc")), /blendshape/i);
  assert.match(text(block("browser")), /VRM expression/i);
});

// ---------------------------------------------------------------- rows (DASH-SET-038)

const EMOTIONS = ["neutral", "happy", "laugh", "surprised", "smug", "sad", "angry", "confused", "think"];

// @spec DASH-SET-038
test("each group has a box per canonical emotion in order, then the block's other keys, then its gestures as rows", async () => {
  await open();
  const labels = (blk: string) => [...block(blk).querySelectorAll<HTMLInputElement>("input[data-emotion-key]")].map((i) => i.dataset.emotionKey);
  assert.deepEqual(labels("vtube-studio"), EMOTIONS);
  assert.deepEqual(labels("custom-app"), [...EMOTIONS, "blush"]);
  assert.equal(field("custom-app", "blush").value, "Blush");
  assert.equal(field("vtube-studio", "Gesture 1 name").value, "wave");
  assert.equal(field("vtube-studio", "Gesture 1 value").value, "Anim Wave");
  assert.ok(within(block("vmc")).getByRole("button", { name: "Add gesture" }));
});

// @spec DASH-SET-038
test("a blank box leaves the key out: the placeholder says no expression, or names the browser built-in default", async () => {
  await open();
  assert.match(field("vmc", "happy").placeholder, /no expression/i);
  assert.match(field("browser", "smug").placeholder, /relaxed/);
  assert.match(field("browser", "laugh").placeholder, /happy/);
  assert.match(field("browser", "neutral").placeholder, /no expression/i);
});

// @spec DASH-SET-038, DASH-SET-040
test("saving sends the whole document: an emptied box drops its key, an untouched stored empty string stays, a new gesture is added", async () => {
  const b = await open();
  const user = userEvent.setup();
  await user.clear(field("vtube-studio", "sad"));
  await user.type(field("vmc", "happy"), "Joy");
  await user.click(within(block("vmc")).getByRole("button", { name: "Add gesture" }));
  await user.type(field("vmc", "Gesture 1 name"), "nod");
  await user.type(field("vmc", "Gesture 1 value"), "Nod");
  await user.click(within(block("vtube-studio")).getByRole("button", { name: "Remove gesture 1" }));
  await user.click(mapButton("Save"));
  await settle();
  const sent = sentBody(putCalls(b)[0]);
  assert.equal(sent.etag, "e1");
  assert.deepEqual(sent.expressions, {
    "vtube-studio": { neutral: "", happy: "Expr Happy", gestures: {} },
    browser: { happy: "joy", think: "", gestures: {} },
    "custom-app": { happy: "Smile", blush: "Blush" },
    vmc: { happy: "Joy", gestures: { nod: "Nod" } },
  });
});

// @spec DASH-SET-038
test("the browser group's neutral row says the renderer shows no expression for neutral whatever it holds", async () => {
  await open();
  const row = field("browser", "neutral").closest("div")!.parentElement!;
  assert.match(text(row), /never shows an expression for neutral|no expression for neutral/i);
  assert.doesNotMatch(text(field("vmc", "neutral").closest("div")!.parentElement!), /for neutral/i);
});

// @spec DASH-SET-038
test("a browser row's No expression switch stores the empty string; turning it off leaves the key out", async () => {
  const b = await open();
  const user = userEvent.setup();
  const none = (emotion: string) => within(block("browser")).getByRole("checkbox", { name: `No expression: ${emotion}` }) as HTMLInputElement;
  assert.equal(none("think").checked, true, "a stored empty string");
  assert.equal(none("happy").checked, false);
  await user.click(none("happy"));
  assert.equal(field("browser", "happy").disabled, true);
  await user.click(none("think"));
  assert.equal(within(block("vmc")).queryByRole("checkbox", { name: /No expression/ }), null, "only the browser block has the switch");
  await user.click(mapButton("Save"));
  await settle();
  assert.deepEqual(sentBody(putCalls(b)[0]).expressions.browser, { happy: "", gestures: {} });
});

// @spec DASH-SET-038
test("the browser boxes suggest the applied model's expressions, then the VRM 1.0 emotion presets", async () => {
  await open();
  const input = field("browser", "happy");
  const list = document.getElementById(input.getAttribute("list") ?? "");
  assert.ok(list, "a suggestion list");
  assert.deepEqual([...list!.querySelectorAll("option")].map((o) => o.getAttribute("value")), ["Blush", "happy", "wink", "angry", "sad", "relaxed", "surprised"]);
  assert.equal(field("vmc", "happy").getAttribute("list"), null, "other blocks suggest nothing");
});

// ---------------------------------------------------------------- validation (DASH-SET-039)

// @spec DASH-SET-039
test("a browser value over 64 characters, an empty gesture name and a repeated one are invalid as typed and keep Save off", async () => {
  await open();
  const user = userEvent.setup();
  const happy = field("browser", "happy");
  fireEvent.change(happy, { target: { value: "x".repeat(65) } });
  assert.equal(happy.getAttribute("aria-invalid"), "true");
  assert.match(text(document.getElementById(happy.getAttribute("aria-describedby")!.split(" ").at(-1)!)), /64 characters/);
  assert.equal(mapButton("Save").disabled, true);
  fireEvent.change(happy, { target: { value: "joy2" } });
  assert.equal(happy.getAttribute("aria-invalid"), null);
  assert.equal(mapButton("Save").disabled, false);
  await user.click(within(block("vtube-studio")).getByRole("button", { name: "Add gesture" }));
  const name2 = field("vtube-studio", "Gesture 2 name");
  assert.equal(name2.getAttribute("aria-invalid"), "true", "an empty gesture name");
  assert.equal(mapButton("Save").disabled, true);
  await user.type(name2, "wave");
  assert.equal(name2.getAttribute("aria-invalid"), "true", "a name used twice in the block");
  assert.match(text(document.getElementById(name2.getAttribute("aria-describedby")!.split(" ").at(-1)!)), /twice|already/i);
  await user.type(name2, "2");
  assert.equal(name2.getAttribute("aria-invalid"), null);
  assert.equal(mapButton("Save").disabled, false);
});

// @spec DASH-SET-039
test("a 400 answer's issues attach to the field of their path; one with no field stays in a summary above the bar", async () => {
  await open({ routes: { "PUT /avatar/expressions": { status: 400, json: { ok: false, issues: [
    { path: "expressions.vtube-studio.happy", message: "Expected string" },
    { path: "expressions.vtube-studio.gestures.wave", message: "Bad gesture" },
    { path: "expressions.elsewhere", message: "Something else" },
  ] } } } });
  const user = userEvent.setup();
  await user.type(field("vmc", "happy"), "Joy");
  await user.click(mapButton("Save"));
  await settle();
  const happy = field("vtube-studio", "happy");
  assert.equal(happy.getAttribute("aria-invalid"), "true");
  assert.match(text(card()), /Expected string/);
  assert.equal(field("vtube-studio", "Gesture 1 name").getAttribute("aria-invalid"), "true");
  assert.match(text(within(card()).getByRole("alert")), /elsewhere: Something else/);
  assert.equal(field("vmc", "happy").value, "Joy", "the edits stay");
});

// ---------------------------------------------------------------- the save bar (DASH-SET-040)

// @spec DASH-SET-040
test("the bar shows edited while the map differs from the one loaded; Discard puts it back; Save is off without an edit", async () => {
  const b = await open();
  assert.equal(mapButton("Save").disabled, true);
  assert.doesNotMatch(text(mapBar()), /edited/);
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  assert.match(text(mapBar()), /edited/);
  await user.clear(field("vmc", "sad"));
  assert.doesNotMatch(text(mapBar()), /edited/, "back to the loaded map");
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Discard"));
  assert.equal(field("vmc", "sad").value, "");
  assert.doesNotMatch(text(mapBar()), /edited/);
  assert.equal(putCalls(b).length, 0);
});

// @spec DASH-SET-040, DASH-SET-007
test("Save is gated, says Saved after the 2xx, offers the answer's restart units and shows its warnings", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": { json: { ok: true, etag: "e2", restart: ["avatar"], warnings: ["projections stale"] } } } });
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle();
  assert.equal(putCalls(b).length, 1);
  assert.match(text(mapBar()), /Saved/);
  assert.match(text(mapBar()), /projections stale/);
  assert.doesNotMatch(text(mapBar()), /edited/);
  assert.match(text(screen.getByRole("region", { name: "Restart needed" })), /Restart these services to apply: avatar/);
});

// @spec DASH-SET-040
test("a 401 asks for the control token through the Access dialog", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": { status: 401, json: { ok: false, detail: "unauthorized" } } } });
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle();
  assert.ok(b.app.rt.access.state.get().prompt, "the Access dialog asks for the token");
  act(() => b.app.rt.access.resolvePrompt(false));
  await settle();
  assert.equal(field("vmc", "sad").value, "Sorrow", "the edits stay");
});

// @spec DASH-SET-040, DASH-SET-031
test("the etag is the store's: a section save hands its new etag to the map, and a map save hands its to the sections", async () => {
  const b = await open({ routes: {
    "PUT /config/avatar": { json: { ok: true, etag: "e2", restart: [], warnings: [] } },
    "PUT /avatar/expressions": (call: { body?: string }) => ({ json: { ok: true, etag: sentBody(call).etag === "e2" ? "e3" : "bad", restart: [], warnings: [] } }),
  } });
  const user = userEvent.setup();
  await user.click(screen.getByRole("radio", { name: "vmc" }));
  await user.click(within(screen.getByRole("group", { name: "Save settings" })).getByRole("button", { name: "Save" }));
  await settle();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle();
  assert.equal(sentBody(putCalls(b)[0]).etag, "e2", "the map took the section save's etag");
  b.app.fetch.on("PUT /config/avatar", (call: { body?: string }) => ({ json: { ok: true, etag: (JSON.parse(call.body ?? "{}") as { etag: string }).etag === "e3" ? "e4" : "bad", restart: [], warnings: [] } }));
  await user.click(screen.getByRole("radio", { name: "browser" }));
  await user.click(within(screen.getByRole("group", { name: "Save settings" })).getByRole("button", { name: "Save" }));
  await settle();
  const sectionPuts = b.app.fetch.callsTo("PUT /config/avatar");
  assert.equal((JSON.parse(sectionPuts.at(-1)!.body ?? "{}") as { etag: string }).etag, "e3", "the section took the map save's etag");
});

// @spec DASH-SET-040
test("a 409 whose re-read shows the map unchanged resends once with the new etag and is saved", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": (call: { body?: string }) => (sentBody(call).etag === "e5"
    ? { json: { ok: true, etag: "e6", restart: [], warnings: [] } } : { status: 409, json: { ok: false, etag: "e5" } }) } });
  b.app.fetch.on("GET /avatar/expressions", { json: { etag: "e5", expressions: MAP } }); // an unrelated write moved the store on
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle(8);
  assert.deepEqual(putCalls(b).map((c) => sentBody(c).etag), ["e1", "e5"]);
  assert.equal(sentBody(putCalls(b)[1]).expressions.vmc!.sad, "Sorrow", "the same edits");
  assert.match(text(mapBar()), /Saved/);
  assert.equal(within(card()).queryByRole("alert"), null);
  assert.doesNotMatch(text(mapBar()), /edited/);
});

// @spec DASH-SET-040
test("a 409 whose re-read shows the map changed keeps the edits, says so and offers Reload, which discards them", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": { status: 409, json: { ok: false, etag: "e9" } } } });
  b.app.fetch.on("GET /avatar/expressions", { json: { etag: "e9", expressions: THEIRS } });
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle(8);
  assert.equal(putCalls(b).length, 1, "no resend over a changed map");
  assert.match(text(within(card()).getByRole("alert")), /changed since/);
  assert.equal(field("vmc", "sad").value, "Sorrow");
  await user.click(within(card()).getByRole("button", { name: "Reload" }));
  await settle();
  assert.equal(field("vmc", "sad").value, "Theirs");
  assert.doesNotMatch(text(mapBar()), /edited/);
});

// @spec DASH-SET-040
test("a 409 whose re-read fails ends in the conflict, says the settings or the map changed, and offers Reload", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": { status: 409, json: { ok: false, etag: "e5" } } } });
  b.app.fetch.on("GET /avatar/expressions", { status: 500, json: { ok: false, detail: "store busy" } });
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle(8);
  assert.equal(putCalls(b).length, 1, "no resend without a read");
  assert.match(text(within(card()).getByRole("alert")), /settings or the emotion map changed since it was loaded/);
  assert.ok(within(card()).getByRole("button", { name: "Reload" }));
  assert.equal(field("vmc", "sad").value, "Sorrow");
});

// @spec DASH-SET-036, DASH-SET-040
test("a save started while a Reload is pending is not undone by the Reload's answer", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": { status: 409, json: { ok: false, etag: "e9" } } } });
  b.app.fetch.on("GET /avatar/expressions", { json: { etag: "e9", expressions: THEIRS } });
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle(8);
  const h = held({ json: { etag: "e9", expressions: THEIRS } });
  b.app.fetch.on("GET /avatar/expressions", h.reply);
  b.app.fetch.on("PUT /avatar/expressions", { json: { ok: true, etag: "e10", restart: [], warnings: [] } });
  await user.click(within(card()).getByRole("button", { name: "Reload" }));
  await settle();
  await user.type(field("vmc", "happy"), "Joy");
  await user.click(mapButton("Save"));
  await settle();
  await h.release();
  await settle();
  assert.equal(field("vmc", "happy").value, "Joy", "the saved value stays");
  assert.doesNotMatch(text(mapBar()), /edited/, "the saved map is the loaded one");
  assert.match(text(mapBar()), /Saved/);
});

// @spec DASH-SET-040
test("a resend that is refused too ends in the conflict and offers Reload", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": { status: 409, json: { ok: false, etag: "e5" } } } });
  b.app.fetch.on("GET /avatar/expressions", { json: { etag: "e5", expressions: MAP } });
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle(8);
  assert.equal(putCalls(b).length, 2, "one resend, no more");
  assert.ok(within(card()).getByRole("button", { name: "Reload" }));
  assert.equal(field("vmc", "sad").value, "Sorrow");
});

// @spec DASH-SET-040
test("Discard while a conflict stands reads the map again, so the next save carries the newer map's etag", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": { status: 409, json: { ok: false, etag: "e9" } } } });
  b.app.fetch.on("GET /avatar/expressions", { json: { etag: "e9", expressions: THEIRS } });
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle(8);
  await user.click(mapButton("Discard"));
  await settle();
  assert.equal(field("vmc", "sad").value, "Theirs", "the newer map, not the stale one");
  assert.equal(within(card()).queryByRole("alert"), null);
  b.app.fetch.on("PUT /avatar/expressions", { json: { ok: true, etag: "e10", restart: [], warnings: [] } });
  await user.type(field("vmc", "happy"), "Joy");
  await user.click(mapButton("Save"));
  await settle();
  const last = sentBody(putCalls(b).at(-1));
  assert.equal(last.etag, "e9");
  assert.equal(last.expressions.vmc!.sad, "Theirs");
});

// @spec DASH-SET-040
test("any other failure, a lost answer included, keeps the edits and shows the failure", async () => {
  const b = await open({ routes: { "PUT /avatar/expressions": { status: 500, json: { ok: false, detail: "disk full" } } } });
  const user = userEvent.setup();
  await user.type(field("vmc", "sad"), "Sorrow");
  await user.click(mapButton("Save"));
  await settle();
  assert.match(text(within(card()).getByRole("alert")), /disk full/);
  assert.equal(field("vmc", "sad").value, "Sorrow");
  b.app.fetch.fail("PUT /avatar/expressions");
  await user.click(mapButton("Save"));
  await settle();
  assert.match(text(within(card()).getByRole("alert")), /network error|did not answer/i);
  assert.match(text(mapBar()), /edited/);
});
