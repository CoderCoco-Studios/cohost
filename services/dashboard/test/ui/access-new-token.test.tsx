import "./helpers/dom";
import { test, afterEach } from "node:test";
import assert from "node:assert/strict";
import { act, fireEvent, renderApp, makeApp, screen, userEvent, within, type TestApp } from "./helpers/render";
import { AccessDialog } from "../../ui/src/app/AccessDialog";
import { settingsFor } from "../../ui/src/screens/settings/store";

/** Fake tokens: long enough for the store, and plainly not real. */
const CURRENT = "the-current-fake-token-0123456789abcdef";
const OWN = "an-owner-typed-fake-token-0123456789abcdef";
const GENERATED = "a-generated-fake-token-0123456789abcdef-xyz";

const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });

const consoleCalls: unknown[][] = [];
const orig = { log: console.log, info: console.info, warn: console.warn, error: console.error, debug: console.debug };
function spyConsole() { for (const k of Object.keys(orig) as (keyof typeof orig)[]) console[k] = (...a: unknown[]) => { consoleCalls.push(a); }; }
afterEach(() => { Object.assign(console, orig); consoleCalls.length = 0; });

type Answer = { status?: number; json?: unknown; text?: string };

/** The Access panel of a page that is the owner's (the app's window) or not, with `POST /access/token` answering `answer`. */
async function panel(owner: boolean, answer: Answer = { json: { ok: true, token: GENERATED, restart: [], helper: false } }, app: TestApp = makeApp()) {
  app.fetch.on("GET /services/control", { json: { runtime: "compose", advanced: false, unlocked: !owner, owner } });
  app.fetch.on("POST /access/token", answer);
  renderApp(<AccessDialog />, app);
  act(() => app.rt.access.openPanel());
  await flush();
  const user = userEvent.setup();
  const access = () => screen.getByRole("dialog", { name: "Access" });
  await user.click(within(access()).getByRole("button", { name: "Set a new control token" }));
  const dlg = () => screen.getByRole("dialog", { name: "Set a new control token" });
  return { app, user, dlg, access, sent: () => app.fetch.callsTo("POST /access/token") };
}

const field = (dlg: () => HTMLElement, name: RegExp | string) => within(dlg()).getByLabelText(name, { selector: "input" }) as HTMLInputElement;
const button = (dlg: () => HTMLElement, name: RegExp | string) => within(dlg()).getByRole("button", { name });

// @spec DASH-SHELL-ACC-014
test("in the app's window the dialog offers a generated token by default, asks for no current token, says what replacing does and sends only after a confirmation", async () => {
  const { user, dlg, sent } = await panel(true);
  assert.equal((within(dlg()).getByRole("radio", { name: "Generate a token" }) as HTMLInputElement).checked, true, "a generated token is the default");
  assert.equal(within(dlg()).queryByLabelText(/current control token/i), null, "the owner session needs no token");
  const text = dlg().textContent!;
  assert.match(text, /every browser is locked and needs the new token or a new unlock link/i);
  assert.match(text, /ears and the desktop audio helper must be restarted before a client with the new listener key is accepted/i);
  await user.click(button(dlg, "Set a new token"));
  assert.equal(sent().length, 0, "nothing is sent before the confirmation");
  assert.match(dlg().textContent!, /Replace the control token now\?/);
  await user.click(button(dlg, "Go back"));
  assert.equal(sent().length, 0);
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  assert.equal(sent().length, 1);
  assert.deepEqual(JSON.parse(sent()[0]!.body!), { generate: true });
  assert.equal(sent()[0]!.headers.authorization, undefined, "the owner session sends no bearer");
});

// @spec DASH-SHELL-ACC-014
test("the owner's own token is typed twice in masked fields and refused in the page while the two differ or it is shorter than 32 characters", async () => {
  const { user, dlg, sent } = await panel(true, { json: { ok: true, restart: [], helper: false } });
  await user.click(within(dlg()).getByRole("radio", { name: "Use my own" }));
  const first = field(dlg, "New token");
  const second = field(dlg, "New token again");
  assert.equal(first.type, "password");
  assert.equal(second.type, "password");
  await user.type(first, "short");
  await user.type(second, "short");
  await user.click(button(dlg, "Set a new token"));
  assert.match(dlg().textContent!, /at least 32 characters/i);
  assert.equal(within(dlg()).queryByRole("button", { name: "Replace the token" }), null, "no confirmation is offered for a refused token");
  await user.clear(first);
  await user.clear(second);
  await user.type(first, OWN);
  await user.type(second, `${OWN}x`);
  await user.click(button(dlg, "Set a new token"));
  assert.match(dlg().textContent!, /The two tokens differ/);
  assert.equal(sent().length, 0, "nothing was sent for a refused token");
  await user.clear(second);
  await user.type(second, OWN);
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  assert.deepEqual(JSON.parse(sent()[0]!.body!), { token: OWN });
});

// @spec DASH-SHELL-ACC-014
test("in any other browser the dialog asks for the current token, sends it as the bearer, and says where a lost token is replaced", async () => {
  const { user, dlg, sent } = await panel(false);
  const text = dlg().textContent!;
  assert.match(text, /a lost token is replaced in the cohost app's window, which needs none/i);
  assert.match(text, /where the app runs without a window, in the browser that opened the link the app printed, on the machine cohost runs on/i);
  const current = field(dlg, "Current control token");
  assert.equal(current.type, "password");
  await user.click(button(dlg, "Set a new token"));
  assert.match(dlg().textContent!, /Enter the current control token/);
  assert.equal(sent().length, 0);
  await user.type(current, `  ${CURRENT} `);
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  assert.equal(sent().length, 1);
  assert.equal(sent()[0]!.headers.authorization, `Bearer ${CURRENT}`);
  assert.equal(new URL(`http://x${sent()[0]!.path}`).search, "", "no token in the URL");
});

// @spec DASH-SHELL-ACC-014, DASH-SHELL-ACC-013
test("a refused replacement is shown in the dialog, which stays open and asks no Access prompt", async () => {
  const { app, user, dlg, sent } = await panel(false, { status: 401, text: "unauthorized" });
  await user.type(field(dlg, "Current control token"), CURRENT);
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  assert.equal(sent().length, 1);
  assert.match(dlg().textContent!, /The dashboard rejected the current token\. Nothing was changed\./);
  assert.equal(app.rt.access.state.get().prompt, null, "the Access prompt is not raised for this request");
});

// @spec DASH-SHELL-ACC-015
test("a generated token is shown once in a read-only field with Copy, and the dialog closes only on I have saved it", async () => {
  spyConsole();
  const written: string[] = [];
  const { app, user, dlg, access } = await panel(true);
  // After the user-event setup, which installs a clipboard of its own.
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => { written.push(t); }, readText: async () => "" } });
  try {
    await user.click(button(dlg, "Set a new token"));
    await user.click(button(dlg, "Replace the token"));
    await flush();
    const shown = field(dlg, "New control token");
    assert.equal(shown.value, GENERATED);
    assert.equal(shown.readOnly, true);
    assert.match(dlg().textContent!, /shown once.*password manager/i);
    await user.click(button(dlg, "Copy"));
    await flush();
    assert.deepEqual(written, [GENERATED]);
    // Esc (the browser's cancel event) and the header's Close do not close it.
    fireEvent(dlg(), new Event("cancel", { cancelable: true }));
    assert.ok(dlg(), "still open after a cancel");
    assert.ok(access(), "and the Access panel behind it took no part in it");
    assert.equal(within(dlg()).queryByRole("button", { name: /^Close/ }), null);
    await user.click(button(dlg, "I have saved it"));
    assert.equal(screen.queryByRole("dialog", { name: "Set a new control token" }), null);
    // The page held no token (the owner session unlocks the window): none is stored, and nothing else holds it.
    assert.equal(app.session.getItem("cohost.controlToken"), null);
    assert.equal(app.local.getItem("cohost.controlToken"), null);
    assert.ok(!document.body.textContent!.includes(GENERATED), "the token left the page with the dialog");
    assert.ok(!JSON.stringify(consoleCalls).includes(GENERATED), "the token is not in the console");
    for (const area of [app.session, app.local]) for (let i = 0; i < area.length; i++) assert.ok(!(area.getItem(area.key(i)!) ?? "").includes(GENERATED));
  } finally { Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined }); }
});

// @spec DASH-SHELL-ACC-015, DASH-SHELL-ACC-007
test("the token the page stored for its own requests is replaced by the new one, in the storage that held it", async () => {
  const app = makeApp();
  app.rt.access.setToken("control", CURRENT, "browser");
  const { user, dlg, sent } = await panel(false, { json: { ok: true, token: GENERATED, restart: [], helper: false } }, app);
  assert.equal(field(dlg, "Current control token").value, "", "the held token is not put into the page");
  await user.type(field(dlg, "Current control token"), CURRENT);
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  assert.equal(sent()[0]!.headers.authorization, `Bearer ${CURRENT}`);
  assert.equal(app.local.getItem("cohost.controlToken"), GENERATED);
  assert.equal(app.session.getItem("cohost.controlToken"), null);
  assert.equal(app.rt.access.getToken("control"), GENERATED);
});

// @spec DASH-SHELL-ACC-015, DASH-SHELL-ACC-007
test("the owner's own token replaces the stored one too, and the dialog closes saying the token was replaced", async () => {
  const app = makeApp();
  app.rt.access.setToken("control", CURRENT, "tab");
  const { user, dlg, access } = await panel(false, { json: { ok: true, restart: [], helper: false } }, app);
  await user.type(field(dlg, "Current control token"), CURRENT);
  await user.click(within(dlg()).getByRole("radio", { name: "Use my own" }));
  await user.type(field(dlg, "New token"), OWN);
  await user.type(field(dlg, "New token again"), OWN);
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  assert.equal(screen.queryByRole("dialog", { name: "Set a new control token" }), null, "nothing is shown once for a token the owner typed");
  assert.equal(app.session.getItem("cohost.controlToken"), OWN);
  assert.match(access().textContent!, /The control token was replaced\./);
  assert.ok(!access().textContent!.includes(OWN));
});

// @spec DASH-SHELL-ACC-015
test("the units of restart are offered through the restart banner, and a running helper is named", async () => {
  const { app, user, dlg } = await panel(true, { json: { ok: true, token: GENERATED, restart: ["ears"], helper: true } });
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  assert.deepEqual(settingsFor(app.rt).state.get().restart.units, ["ears"]);
  assert.match(dlg().textContent!, /Restart ears/i);
  assert.match(dlg().textContent!, /desktop audio helper .*restart/i);
});

// @spec DASH-SHELL-ACC-015
test("a browser session the replacement ended is shown as locked", async () => {
  const app = makeApp();
  const { user, dlg, access } = await panel(false, { json: { ok: true, restart: [], helper: false } }, app);
  await within(within(access()).getByRole("group", { name: "Control token" })).findByText("Unlocked (this browser)");
  app.fetch.on("GET /services/control", { json: { runtime: "compose", advanced: false, unlocked: false, owner: false } });
  await user.type(field(dlg, "Current control token"), CURRENT);
  await user.click(within(dlg()).getByRole("radio", { name: "Use my own" }));
  await user.type(field(dlg, "New token"), OWN);
  await user.type(field(dlg, "New token again"), OWN);
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  await within(within(access()).getByRole("group", { name: "Control token" })).findByText("Locked");
});

// @spec DASH-SHELL-ACC-015
test("a replacement the helper ran through offers its restart: Stop, then Start, with the outcome beside the button", async () => {
  const { app, user, dlg } = await panel(true, { json: { ok: true, token: GENERATED, restart: [], helper: true } });
  const order: string[] = [];
  app.fetch.on("POST /helpers/desktop-audio/stop", () => { order.push("stop"); return { json: { ok: true, state: "stopped" } }; });
  app.fetch.on("POST /helpers/desktop-audio/start", () => { order.push("start"); return { json: { ok: true, state: "running", pid: 5 } }; });
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  await user.click(button(dlg, "Restart the desktop audio helper"));
  await flush();
  assert.deepEqual(order, ["stop", "start"]);
  assert.match(dlg().textContent!, /The desktop audio helper was restarted with the new listener key\./);
  assert.ok(!app.fetch.calls.some((c) => c.path.startsWith("/helpers") && c.raw !== undefined), "neither request has a body");
});

// @spec DASH-SHELL-ACC-015
test("the helper's restart is offered beside the note of a typed token, starts a helper that already ended, and none is offered when no helper ran", async () => {
  const { app, user, dlg, access } = await panel(true, { json: { ok: true, restart: [], helper: true } });
  app.fetch.on("POST /helpers/desktop-audio/stop", { status: 409, json: { ok: false, detail: "the desktop audio helper is not running" } });
  app.fetch.on("POST /helpers/desktop-audio/start", { status: 502, json: { ok: false, detail: "No such file or directory" } });
  await user.click(within(dlg()).getByLabelText("Use my own"));
  await user.type(field(dlg, "New token"), OWN);
  await user.type(field(dlg, "New token again"), OWN);
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  await user.click(within(access()).getByRole("button", { name: "Restart the desktop audio helper" }));
  await flush();
  assert.equal(app.fetch.callsTo("POST /helpers/desktop-audio/start").length, 1, "a 409 from Stop does not end the restart");
  assert.match(access().textContent!, /502 No such file or directory/);
});

// @spec DASH-SHELL-ACC-015
test("no helper restart is offered when the helper did not run", async () => {
  const { user, dlg } = await panel(true, { json: { ok: true, token: GENERATED, restart: ["ears"], helper: false } });
  await user.click(button(dlg, "Set a new token"));
  await user.click(button(dlg, "Replace the token"));
  await flush();
  assert.equal(within(dlg()).queryByRole("button", { name: "Restart the desktop audio helper" }), null);
});
