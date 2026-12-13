import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { act, screen, userEvent, within } from "./helpers/render";
import { boot, settle } from "./settings-helpers";

const text = (el: Element | null | undefined) => el?.textContent ?? "";

async function open(over = {}) {
  const b = boot({ section: "personality", ...over });
  await screen.findByRole("heading", { level: 1, name: "Personality" });
  await settle();
  return b;
}
const editor = () => screen.getByRole("textbox", { name: "Personality" }) as HTMLTextAreaElement;
const saveBtn = () => screen.getByRole("button", { name: "Save" }) as HTMLButtonElement;

// @spec DASH-SET-001
test("Personality is the first entry of Identity and its page loads GET /personality into the editor", async () => {
  const b = await open();
  const nav = screen.getByRole("navigation", { name: "Settings sections" });
  assert.equal(text(within(nav).getAllByRole("link")[0]), "Personality");
  assert.equal(within(nav).getByRole("link", { name: "Personality" }).getAttribute("aria-current"), "page");
  assert.equal(editor().value, "# Coco\n");
  assert.equal(b.app.fetch.callsTo("GET /personality").length, 1);
  assert.ok(screen.getByText(/1 line\b/));
  assert.ok(screen.getByText(/0\.0 KiB of 64 KiB/));
});

// @spec DASH-SET-014
test("while GET /personality has not succeeded the editor is empty and locked with the reason and Retry, and Save is off; Retry loads it", async () => {
  const b = await open({ routes: { "GET /personality": { status: 500, text: "read failed" } } });
  assert.equal(editor().value, "");
  assert.equal(editor().readOnly || editor().disabled, true, "locked");
  assert.equal(saveBtn().disabled, true);
  const alert = screen.getByRole("alert");
  assert.match(text(alert), /500 read failed/);
  b.app.fetch.on("GET /personality", { text: "# back\n" });
  await userEvent.setup().click(within(alert).getByRole("button", { name: "Retry" }));
  await settle();
  assert.equal(editor().value, "# back\n");
  assert.equal(editor().readOnly || editor().disabled, false);
});

// @spec DASH-SET-014
test("an empty personality file is a loaded, editable empty editor, not a failure", async () => {
  await open({ routes: { "GET /personality": { text: "" } } });
  assert.equal(editor().readOnly || editor().disabled, false);
  assert.equal(screen.queryByRole("alert"), null);
});

// @spec DASH-SET-014
test("over 64 KiB the editor shows the size against the cap and Save is disabled", async () => {
  await open({ routes: { "GET /personality": { text: "x".repeat(65 * 1024) } } });
  assert.ok(screen.getByText(/65\.0 KiB of 64 KiB/));
  assert.equal(saveBtn().disabled, true);
  assert.match(text(screen.getByText(/over the 64 KiB cap/)), /over the 64 KiB cap/i);
});

// @spec DASH-SET-015, DASH-SHELL-UI-015
test("Save sends PUT /personality with the text and reports saved only after a 2xx; a failure is an alert with the status and detail", async () => {
  const b = await open({ routes: { "PUT /personality": { status: 204 } } });
  const user = userEvent.setup();
  assert.equal(saveBtn().disabled, true, "nothing to save yet");
  await user.type(editor(), "more");
  assert.equal(saveBtn().disabled, false);
  await user.click(saveBtn());
  assert.equal(b.app.fetch.callsTo("PUT /personality").length, 1);
  await settle();
  const call = b.app.fetch.callsTo("PUT /personality")[0]!;
  assert.equal(call.body, "# Coco\nmore");
  assert.ok(screen.getByText("saved · brain reloaded"));
  b.app.fetch.on("PUT /personality", { status: 500, text: "disk full" });
  await user.type(editor(), "!");
  await user.click(saveBtn());
  await settle();
  assert.match(text(screen.getByRole("alert")), /500 disk full/);
  assert.equal(screen.queryByText("saved · brain reloaded"), null);
  assert.equal(editor().value, "# Coco\nmore!", "the text is kept");
});

// @spec DASH-SET-015
test("Ctrl+S in the editor saves", async () => {
  const b = await open({ routes: { "PUT /personality": { status: 204 } } });
  const user = userEvent.setup();
  await user.type(editor(), "x");
  await user.keyboard("{Control>}s{/Control}");
  await settle();
  assert.equal(b.app.fetch.callsTo("PUT /personality").length, 1);
  assert.ok(screen.getByText("saved · brain reloaded"));
});

// @spec DASH-SHELL-UI-006
test("saving the personality asks for the control token through the Access dialog on a 401 and says so on Cancel", async () => {
  const b = await open({ routes: { "PUT /personality": { status: 401, text: "unauthorized" } } });
  const user = userEvent.setup();
  await user.type(editor(), "x");
  await user.click(saveBtn());
  await settle(2);
  assert.ok(b.app.rt.access.state.get().prompt);
  act(() => b.app.rt.access.resolvePrompt(false));
  await settle();
  assert.match(text(screen.getByRole("alert")), /not done: locked/);
});

// @spec DASH-SHELL-NAV-004
test("unsaved personality text asks before the page is closed; saved text does not", async () => {
  await open({ routes: { "PUT /personality": { status: 204 } } });
  const ask = () => { const e = new Event("beforeunload", { cancelable: true }); window.dispatchEvent(e); return e.defaultPrevented; };
  assert.equal(ask(), false);
  const user = userEvent.setup();
  await user.type(editor(), "x");
  assert.equal(ask(), true);
  await user.click(saveBtn());
  await settle();
  assert.equal(ask(), false);
});

// --- the reflection pass changes the stored personality (DASH-SET-041)

const reflected = (over: Record<string, unknown> = {}) => ({
  type: "stack", state: "down", docker: { ok: true }, bus: "connected", action: null, services: [],
  last: { kind: "reflect", ok: true, personality: "applied", finishedAt: 7, ...over },
});
const say = (b: { app: { socket(): { open(): void; message(m: unknown): void } } }, m: unknown) => act(() => { b.app.socket().message(m); });

// @spec DASH-SET-041
test("when a reflect's block was applied, an editor with no unsaved text reads GET /personality again and shows the answer, once for that result", async () => {
  const b = await open();
  act(() => { b.app.socket().open(); });
  assert.equal(b.app.fetch.callsTo("GET /personality").length, 1);
  b.app.fetch.on("GET /personality", { text: "# Coco\n\n## Learned\n- likes tea\n" });
  for (const last of [{ personality: "none" }, { personality: "kept" }, { kind: "reembed", personality: undefined }, { ok: false, personality: undefined }]) {
    say(b, reflected(last));
    await settle();
  }
  assert.equal(b.app.fetch.callsTo("GET /personality").length, 1, "only an applied block is a change");
  say(b, reflected());
  await settle();
  assert.equal(editor().value, "# Coco\n\n## Learned\n- likes tea\n");
  assert.equal(b.app.fetch.callsTo("GET /personality").length, 2);
  assert.equal(screen.queryByText(/reflection pass changed the stored personality/i), null);
  say(b, { ...reflected(), state: "up" });
  await settle();
  assert.equal(b.app.fetch.callsTo("GET /personality").length, 2, "the same finishedAt is acted on once");
  say(b, reflected({ finishedAt: 9 }));
  await settle();
  assert.equal(b.app.fetch.callsTo("GET /personality").length, 3, "a later reflect is a new change");
});

// @spec DASH-SET-041
test("an editor with unsaved text keeps it when a reflect's block was applied, and shows a notice whose Reload reads the personality again and discards it", async () => {
  const b = await open();
  act(() => { b.app.socket().open(); });
  const user = userEvent.setup();
  await user.type(editor(), "mine");
  b.app.fetch.on("GET /personality", { text: "# Coco\n\n## Learned\n- likes tea\n" });
  say(b, reflected());
  await settle();
  assert.equal(editor().value, "# Coco\nmine", "the unsaved text is kept");
  assert.equal(b.app.fetch.callsTo("GET /personality").length, 1, "nothing is read over the unsaved text");
  const notice = screen.getByText(/The reflection pass changed the stored personality/).closest("[role=status]") as HTMLElement;
  assert.ok(notice, "the notice is a status");
  await user.click(within(notice).getByRole("button", { name: "Reload" }));
  await settle();
  assert.equal(editor().value, "# Coco\n\n## Learned\n- likes tea\n");
  assert.equal(screen.queryByText(/The reflection pass changed the stored personality/), null, "the notice is gone");
});

// @spec DASH-SET-041, DASH-SET-014
test("an editor opened after the message of an applied reflect loads the stored text as always, with no notice and no second read", async () => {
  const b = boot({ section: "demo" });
  act(() => { b.app.socket().open(); });
  say(b, reflected());
  await settle();
  assert.equal(b.app.fetch.callsTo("GET /personality").length, 0);
  b.unmount();
  const again = boot({ section: "personality", app: b.app });
  await screen.findByRole("heading", { level: 1, name: "Personality" });
  await settle();
  assert.equal(editor().value, "# Coco\n");
  assert.equal(again.app.fetch.callsTo("GET /personality").length, 1);
  assert.equal(screen.queryByText(/The reflection pass changed the stored personality/), null);
});
