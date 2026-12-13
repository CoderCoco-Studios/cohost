import { test } from "node:test";
import assert from "node:assert/strict";
import { renderApp, makeApp, screen, userEvent, act, within, waitFor, fireEvent, type TestApp } from "./helpers/render";
import { App } from "../../ui/src/app/App";
import { Screen } from "../../ui/src/screens/body";

function boot(opts: { reply?: Parameters<TestApp["fetch"]["on"]>[1]; open?: boolean; part?: "mouth" | "short-term-memory" } = {}) {
  location.hash = "";
  const app = makeApp();
  app.fetch.on("POST /control", opts.reply ?? echoId);
  renderApp(<Screen route={{ view: "body", part: opts.part ?? "mouth" }} />, app);
  if (opts.open !== false) act(() => { app.socket().open(); });
  return app;
}
/** Answers a say as the dashboard does: 202 with the line id it was sent (DASH-SAY-001). */
const echoId = (call: { body?: string }) => ({ status: 202, json: { id: (JSON.parse(call.body!) as { id: string }).id } });
const UUID4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
/** The bodies of the `POST /control` calls, each say's minted id checked and left out. */
const controls = (app: TestApp) => app.fetch.callsTo("POST /control").map((c) => {
  const { id, ...rest } = JSON.parse(c.body!) as Record<string, unknown>;
  if (rest.cmd === "say") assert.match(String(id), UUID4, "a say carries a minted UUID version 4");
  return rest;
});
const box = () => screen.getByRole("textbox", { name: "Line for the co-host to speak" }) as HTMLInputElement;
const box_ = (_: "line") => box();
const sayBtn = () => screen.getByRole("button", { name: "Say on stream" });
const region = () => screen.getByRole("region", { name: "Give it a line" });

// @spec DASH-SHELL-UI-005, DASH-BODY-UI-023, DASH-SAY-010
test("Say sends the trimmed text to POST /control and clears the field only after a 2xx, saying Sent beside it", async () => {
  const user = userEvent.setup();
  let release!: () => void;
  const app = boot({ reply: (call) => new Promise((r) => { release = () => r(echoId(call)); }) });
  await user.type(box(), "  hello world  ");
  await user.click(sayBtn());
  assert.deepEqual(controls(app), [{ cmd: "say", text: "hello world" }]);
  assert.equal(sayBtn().getAttribute("aria-busy"), "true", "pending until the answer");
  assert.equal(box().value, "  hello world  ", "the text stays until the request succeeds");
  assert.equal(within(region()).getByRole("status").textContent, "", "no success before the answer");
  await act(async () => { release(); });
  await waitFor(() => assert.equal(box().value, ""));
  assert.equal(within(region()).getByRole("status").textContent, "Sent");
});

// @spec DASH-SHELL-UI-005
test("Enter in the field sends, and a blank line sends nothing", async () => {
  const user = userEvent.setup();
  const app = boot();
  await user.type(box(), "   {Enter}");
  assert.equal(controls(app).length, 0);
  await user.type(box(), "go{Enter}");
  assert.deepEqual(controls(app), [{ cmd: "say", text: "go" }]);
});

// @spec DASH-BODY-UI-023
test("Send to specific outputs lists every output kind with its state, and the checked ones become the route", async () => {
  const user = userEvent.setup();
  const app = boot();
  act(() => { app.socket().message({ type: "services", services: [{ service: "mouth", state: "up", restarts: 0, heartbeat: { service: "mouth", detail: 'routing {"discord":{"enabled":true,"gain_db":0},"file":{"enabled":false}}' } }] }); });
  const details = region().querySelector("details")!;
  assert.equal(details.open, false, "a disclosure, closed by default");
  assert.ok(within(details).getByText("Send to specific outputs").tagName === "SUMMARY");
  await user.click(within(details).getByText("Send to specific outputs"));
  const box = (id: string) => within(details).getByRole("checkbox", { name: new RegExp(`^${id}\\b`) }) as HTMLInputElement;
  assert.match(box("discord").closest("label")!.textContent!, /\bon\b/);
  assert.match(box("file").closest("label")!.textContent!, /switched off/);
  assert.match(box("http").closest("label")!.textContent!, /not running/);
  assert.match(box("dryrun").closest("label")!.textContent!, /not running/);
  assert.match(details.textContent!, /every enabled output/);
  await user.type(box_("line"), "everywhere");
  await user.click(sayBtn());
  await waitFor(() => assert.equal(box_("line").value, ""));
  await user.click(box("http"));
  await user.click(box("file"));
  await user.type(box_("line"), "to the archive");
  await user.click(sayBtn());
  await waitFor(() => assert.equal(controls(app).length, 2));
  assert.deepEqual(controls(app), [{ cmd: "say", text: "everywhere" }, { cmd: "say", text: "to the archive", route: ["file", "http"] }]);
});

// @spec DASH-SHELL-UI-015
test("a refused say shows the status and the server's detail in an alert, keeps the text, and stays until dismissed", async () => {
  const user = userEvent.setup();
  const app = boot({ reply: { status: 503, text: "bus unavailable" } });
  await user.type(box(), "hello");
  await user.click(sayBtn());
  const alert = await screen.findByRole("alert");
  assert.match(alert.textContent!, /503 bus unavailable/);
  assert.equal(box().value, "hello");
  assert.equal(within(region()).getByRole("status").textContent, "");
  await user.click(within(alert).getByRole("button", { name: "Dismiss" }));
  assert.ok(screen.queryByRole("alert") === null);
  assert.equal(controls(app).length, 1);
});

// @spec DASH-SHELL-UI-015
test("a network failure is an alert with the error", async () => {
  const user = userEvent.setup();
  const app = boot();
  app.fetch.fail("POST /control");
  await user.type(box(), "hello");
  await user.click(sayBtn());
  assert.match((await screen.findByRole("alert")).textContent!, /network error/);
});

// @spec DASH-BODY-UI-023, DASH-SHELL-A11Y-003
test("the outputs are a labelled group of checkboxes reachable from the keyboard", async () => {
  const user = userEvent.setup();
  boot();
  await user.click(screen.getByText("Send to specific outputs"));
  const group = screen.getByRole("group", { name: /outputs/i });
  assert.equal(within(group).getAllByRole("checkbox").length, 4);
  within(group).getAllByRole("checkbox")[0]!.focus();
  await user.keyboard(" ");
  assert.equal((within(group).getAllByRole("checkbox")[0] as HTMLInputElement).checked, true, "Space checks it");
});

// @spec DASH-SHELL-NAV-003
test("the Say field is the target of the / shortcut", async () => {
  location.hash = "";
  const app = makeApp();
  renderApp(<App />, app);
  act(() => { app.socket().open(); });
  await userEvent.setup().keyboard("/");
  assert.equal(location.hash, "#body/mouth");
  assert.equal(box().getAttribute("data-shortcut"), "say");
  assert.ok(document.activeElement === box(), "/ focuses the Say field");
});

// @spec DASH-BODY-LAB-019
test("while muted the card says an operator line is still spoken, and it clears on unmute", () => {
  const app = boot();
  assert.ok(!/muted/i.test(region().textContent!));
  act(() => { app.socket().message({ id: "m1", type: "control", ts: 1, source: "dashboard", data: { cmd: "mute" } }); });
  assert.match(region().textContent!, /The co-host is muted\. Lines you send from here are still spoken: an operator line overrides mute\./);
  act(() => { app.socket().message({ id: "m2", type: "control", ts: 2, source: "dashboard", data: { cmd: "unmute" } }); });
  assert.ok(!/muted/i.test(region().textContent!));
});

// @spec DASH-BODY-LAB-022
test("the card's Audio in this tab switch shows and sets the tab's audio, and says when the line will not be heard here", async () => {
  const user = userEvent.setup();
  const app = boot();
  const sw = () => within(region()).getByRole("switch", { name: /Audio in this tab/ }) as HTMLInputElement;
  assert.equal(sw().checked, false);
  assert.match(region().textContent!, /will not be heard in this tab/);
  await user.click(sw());
  assert.equal(app.rt.audio.state.get().enabled, true);
  assert.equal(sw().checked, true);
  assert.doesNotMatch(region().textContent!, /will not be heard/);
  act(() => { app.rt.audio.disable(); });
  assert.equal(sw().checked, false, "the header or anything else turning it off shows here");
  assert.doesNotMatch(region().textContent!, /in the header/);
});

// @spec DASH-BODY-LAB-022, DASH-SAY-UI-079
test("the card's switch and the header's Audio button are one state", async () => {
  const user = userEvent.setup();
  location.hash = "#body/mouth";
  const app = makeApp();
  app.fetch.on("GET /services/control", { json: { runtime: "compose", advanced: false, unlocked: false, owner: false } });
  renderApp(<App />, app);
  act(() => { app.socket().open(); });
  await user.click(within(region()).getByRole("switch", { name: /Audio in this tab/ }));
  assert.ok(screen.getByRole("button", { name: "Audio on" }), "the header follows the card");
  await user.click(screen.getByRole("button", { name: "Audio on" }));
  assert.equal((within(region()).getByRole("switch", { name: /Audio in this tab/ }) as HTMLInputElement).checked, false, "the card follows the header");
});

// @spec DASH-BODY-UI-080
test("after the browser blocked playback the card says so and that turning audio on tries again", () => {
  const app = boot();
  act(() => { app.rt.audio.state.set((s) => ({ ...s, enabled: false, blocked: true })); });
  assert.match(region().textContent!, /browser blocked playback/i);
  act(() => { app.rt.audio.enable(); });
  assert.doesNotMatch(region().textContent!, /blocked/i);
});

// @spec DASH-HOST-UI-018
test("with the bus unreachable the card says say cannot be sent", () => {
  const app = boot();
  act(() => { app.socket().message({ type: "stack", state: "up", docker: { ok: true }, bus: "unreachable", action: null, last: null, services: [] }); });
  assert.match(region().textContent!, /The bus is unreachable/);
});

// ---- Wipe context

const wipe = () => screen.getByRole("button", { name: "Wipe context" });
const wipeRegion = () => screen.getByRole("region", { name: "Wipe context" });

// @spec DASH-BODY-UI-028
test("the Wipe context card has a danger button and the sentence about what is forgotten and kept", () => {
  boot({ part: "short-term-memory" });
  assert.ok(wipe().className.split(" ").includes("btn-danger"));
  assert.match(wipeRegion().textContent!, /The co-host forgets the current conversation\. Viewer notes are kept\./);
});

// @spec DASH-BODY-UI-028
test("Wipe context opens a confirmation dialog saying what is lost, and sends forget_context only when confirmed", async () => {
  const user = userEvent.setup();
  const app = boot({ part: "short-term-memory" });
  await user.click(wipe());
  const dlg = screen.getByRole("dialog", { name: "Wipe context?" });
  assert.match(dlg.textContent!, /forgets the current conversation/);
  assert.match(dlg.textContent!, /viewer notes are kept/i);
  assert.equal(controls(app).length, 0, "nothing is sent by opening it");
  await user.click(within(dlg).getByRole("button", { name: "Cancel" }));
  assert.ok(screen.queryByRole("dialog") === null);
  assert.equal(controls(app).length, 0, "cancel sends nothing");
  assert.ok(document.activeElement === wipe(), "focus returns to the button");
  await user.click(wipe());
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Wipe context" }));
  await waitFor(() => assert.ok(screen.queryByRole("dialog") === null));
  assert.deepEqual(controls(app), [{ cmd: "forget_context" }]);
  assert.equal(within(wipeRegion()).getByRole("status").textContent, "Context wiped");
});

// @spec DASH-BODY-UI-028, DASH-SHELL-UI-015
test("a refused wipe keeps the dialog open with the status and detail inside it, and reports no success", async () => {
  const user = userEvent.setup();
  const app = boot({ reply: { status: 500, json: { detail: "boom" } }, part: "short-term-memory" });
  await user.click(wipe());
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Wipe context" }));
  const dlg = await screen.findByRole("dialog", { name: "Wipe context?" });
  await waitFor(() => assert.match(dlg.textContent!, /500 boom/));
  assert.equal(within(wipeRegion()).getByRole("status").textContent, "");
  assert.equal(controls(app).length, 1);
});

// @spec DASH-BODY-UI-028
test("Esc closes the wipe dialog as a cancel without sending", async () => {
  const user = userEvent.setup();
  const app = boot({ part: "short-term-memory" });
  await user.click(wipe());
  fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true })); // what Esc sends in a browser
  assert.ok(screen.queryByRole("dialog") === null);
  assert.equal(controls(app).length, 0);
});
