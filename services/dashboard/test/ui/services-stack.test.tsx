import { test } from "node:test";
import assert from "node:assert/strict";
import { act, screen, userEvent, waitFor, within } from "./helpers/render";
import type { StackSnapshot } from "../../ui/src/state/types";
import { mountServices, push, stackMsg, svc } from "./services-fixtures";

const ON = { runtime: "compose", advanced: false, unlocked: false, owner: false } as const;
const card = () => screen.getByRole("region", { name: "Stack" });
/** The card's stack buttons; the Memory maintenance group's two are listed by its own tests. */
const buttons = () => within(card()).queryAllByRole("button").filter((b) => !b.closest("[aria-labelledby=stack-maintenance-h]")).map((b) => b.textContent);
const press = async (name: string) => userEvent.setup().click(within(card()).getByRole("button", { name }));
const confirm = (name: string) => userEvent.setup().click(within(screen.getByRole("dialog")).getByRole("button", { name }));

// @spec DASH-HOST-UI-018
test("the card shows the stack state as a status with a sentence of cause", async () => {
  await mountServices({ control: ON, stack: stackMsg({ state: "up" }), services: [] });
  assert.ok(within(card()).getByText("Up", { selector: ".st" }) !== null);
  assert.match(card().textContent ?? "", /Docker is running\. The bus \(Redis\) is connected\./);
});

// @spec DASH-HOST-UI-018
test("the card says how many services are healthy and sums up the last action in one plain line", async () => {
  const { app } = await mountServices({ services: [svc("chat"), svc("voice", { state: "down" }), svc("ears")], stack: stackMsg({ state: "degraded" }) });
  const before = app.clock.now;
  app.clock.now += 14 * 60_000;
  push(app, { type: "stack", ...stackMsg({ state: "degraded", last: { kind: "launch", ok: true, finishedAt: before } }) });
  assert.ok(within(card()).getByText("2 of 3 services healthy") !== null);
  assert.match(card().textContent ?? "", /Last action: launch finished 14 minutes ago, ok\./);
});

// @spec DASH-HOST-UI-018
test("with Docker unavailable the card gives the probe's detail; with the stack down it says nothing is running; with the bus unreachable it says what cannot be sent", async () => {
  const { app } = await mountServices({ stack: stackMsg({ state: "docker-unavailable", docker: { ok: false, detail: "docker: command not found" } }) });
  assert.ok(within(card()).getByText("Docker unavailable", { selector: ".st" }) !== null);
  assert.match(card().textContent ?? "", /docker: command not found/);
  push(app, { type: "stack", ...stackMsg({ state: "down" }) });
  assert.ok(within(card()).getByText("Down", { selector: ".st" }) !== null);
  assert.match(card().textContent ?? "", /Nothing is running\. The stack is down\./);
  push(app, { type: "stack", ...stackMsg({ state: "up", bus: "unreachable" }) });
  assert.match(card().textContent ?? "", /bus \(Redis\) is not reachable/);
  assert.match(card().textContent ?? "", /Mute, say and test inputs cannot be sent/);
  push(app, { type: "stack", ...stackMsg({ state: "up" }) });
  assert.ok(!/cannot be sent/.test(card().textContent ?? ""));
});

// @spec DASH-HOST-UI-018
test("before the first stack message the card says it is waiting, and offers no button", async () => {
  await mountServices({ control: ON, services: [] });
  assert.match(card().textContent ?? "", /Waiting for the stack status/);
  assert.deepEqual(buttons(), []);
});

// @spec DASH-HOST-UI-017
test("the stack buttons are always offered: the card has no control-off note and never names CONTROL_ENABLED", async () => {
  await mountServices({ stack: stackMsg({ state: "down" }) });
  assert.deepEqual(buttons(), ["Launch"]);
  assert.equal(screen.queryByRole("status", { name: /control is off/i }), null);
  assert.ok(!(document.body.textContent ?? "").includes("CONTROL_ENABLED"));
});

// @spec DASH-HOST-UI-017
test("Launch shows while the stack is down; Restart all, Rebuild and Stop stack show while it is up, degraded or starting", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "down" }) });
  assert.deepEqual(buttons(), ["Launch"]);
  for (const state of ["up", "degraded", "starting"] as const) {
    push(app, { type: "stack", ...stackMsg({ state }) });
    assert.deepEqual(buttons(), ["Restart all", "Rebuild", "Stop stack"], state);
  }
});

// @spec DASH-HOST-UI-017
test("Launch asks first and says what it does to the images in an install and in a checkout; confirming posts /stack/launch with the token and reports after the 202", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "down" }) });
  app.fetch.on("POST /stack/launch", { status: 202, json: { ok: true, action: "launch" } });
  await press("Launch");
  const dlg = screen.getByRole("dialog", { name: "Launch the stack?" });
  assert.match(dlg.textContent ?? "", /installed app downloads the published images it does not have yet/i);
  assert.match(dlg.textContent ?? "", /checkout builds the images from its code/i);
  assert.doesNotMatch(dlg.textContent ?? "", /This runs docker compose/i);
  assert.equal(app.fetch.callsTo("POST /stack/launch").length, 0, "nothing is sent before confirming");
  await confirm("Launch");
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /stack/launch").length, 1));
  await waitFor(() => assert.ok(screen.queryByRole("dialog") === null));
  assert.ok((await within(card()).findByText(/Launch started/)) !== null);
});

// @spec DASH-HOST-UI-017
test("Rebuild says what it does to the images in an install and in a checkout; Restart all and Stop stack each ask, then post their route; Cancel sends nothing", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "up" }) });
  for (const k of ["rebuild", "restart", "stop"]) app.fetch.on(`POST /stack/${k}`, { status: 202, json: { ok: true, action: k } });
  await press("Rebuild");
  const rebuild = screen.getByRole("dialog", { name: "Rebuild the stack?" }).textContent ?? "";
  assert.match(rebuild, /installed app downloads every published image again/i);
  assert.match(rebuild, /checkout rebuilds the images from its code/i);
  assert.doesNotMatch(rebuild, /This runs docker compose/i);
  await confirm("Cancel");
  assert.equal(app.fetch.callsTo("POST /stack/rebuild").length, 0);
  await press("Rebuild"); await confirm("Rebuild");
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /stack/rebuild").length, 1));
  await waitFor(() => assert.ok(screen.queryByRole("dialog") === null));
  await press("Restart all");
  assert.ok(screen.getByRole("dialog", { name: "Restart every running service?" }) !== null);
  await confirm("Restart all");
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /stack/restart").length, 1));
  await waitFor(() => assert.ok(screen.queryByRole("dialog") === null));
  await press("Stop stack");
  assert.match(screen.getByRole("dialog", { name: "Stop the whole stack?" }).textContent ?? "", /Redis and Postgres/);
  await confirm("Stop stack");
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /stack/stop").length, 1));
});

// @spec DASH-HOST-UI-017
test("a non-2xx answer shows its detail in the dialog, which stays open; a later 2xx clears it", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "down" }) });
  app.fetch.on("POST /stack/launch", { status: 409, json: { ok: false, detail: "busy: launch held by dashboard (pid 4)" } });
  await press("Launch"); await confirm("Launch");
  const alert = await within(screen.getByRole("dialog")).findByRole("alert");
  assert.match(alert.textContent ?? "", /409 busy: launch held by dashboard/);
  app.fetch.on("POST /stack/launch", { status: 202, json: { ok: true, action: "launch" } });
  await confirm("Launch");
  await waitFor(() => assert.ok(screen.queryByRole("dialog") === null));
  assert.ok(within(card()).queryByRole("alert") === null);
});

// @spec DASH-HOST-UI-017
test("the stack buttons are disabled with the reason while an action runs or Docker is unavailable", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "up" }) });
  const disabled = () => ["Restart all", "Rebuild", "Stop stack"].map((n) => (within(card()).getByRole("button", { name: n }) as HTMLButtonElement).disabled);
  assert.deepEqual(disabled(), [false, false, false]);
  push(app, { type: "stack", ...stackMsg({ state: "starting", action: { kind: "launch", phase: "waiting", startedAt: app.clock.now } }) });
  assert.deepEqual(disabled(), [true, true, true]);
  push(app, { type: "stack", ...stackMsg({ state: "docker-unavailable", docker: { ok: false, detail: "no daemon" } }) });
  assert.deepEqual(buttons(), ["Launch"]);
  assert.equal((within(card()).getByRole("button", { name: "Launch" }) as HTMLButtonElement).disabled, true);
  push(app, { type: "stack", ...stackMsg({ state: "down" }) });
  assert.equal((within(card()).getByRole("button", { name: "Launch" }) as HTMLButtonElement).disabled, false);
});

// @spec DASH-HOST-UI-017
test("a confirm dialog open when an action starts stays open with its confirm disabled and the reason shown", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "up" }) });
  await press("Stop stack");
  push(app, { type: "stack", ...stackMsg({ state: "stopping", action: { kind: "stop", phase: "stopping", startedAt: app.clock.now } }) });
  const dlg = screen.getByRole("dialog");
  assert.equal((within(dlg).getByRole("button", { name: "Stop stack" }) as HTMLButtonElement).disabled, true);
  assert.match(dlg.textContent ?? "", /A stack action is running/);
});

// @spec DASH-HOST-UI-019
test("after a successful stop, and only then, the card offers Run consolidation pass, which asks and posts /stack/consolidate", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg() });
  app.fetch.on("POST /stack/consolidate", { status: 202, json: { ok: true, action: "consolidate" } });
  const shown = () => within(card()).queryByRole("button", { name: "Run consolidation pass" }) !== null;
  const last = (over: Record<string, unknown>) => ({ kind: "stop", ok: true, finishedAt: 1, ...over }) as StackSnapshot["last"];
  assert.equal(shown(), false);
  push(app, { type: "stack", ...stackMsg({ last: last({ kind: "launch" }) }) });
  assert.equal(shown(), false);
  push(app, { type: "stack", ...stackMsg({ state: "down", last: last({ ok: false, detail: "boom" }) }) });
  assert.equal(shown(), false);
  push(app, { type: "stack", ...stackMsg({ state: "down", last: last({}) }) });
  assert.equal(shown(), true);
  await press("Run consolidation pass");
  assert.match(screen.getByRole("dialog", { name: "Run the consolidation pass?" }).textContent ?? "", /30 minutes/);
  await confirm("Run consolidation pass");
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /stack/consolidate").length, 1));
  push(app, { type: "stack", ...stackMsg({ state: "starting", action: { kind: "launch", phase: "compose-build", startedAt: 4 }, last: last({}) }) });
  assert.equal(shown(), false, "not while another action runs");
});

const maintenance = () => within(card()).getByRole("group", { name: "Memory maintenance" });
const maintenanceButton = (name: string) => within(maintenance()).getByRole("button", { name }) as HTMLButtonElement;

// @spec DASH-HOST-UI-078
test("while Docker answers, the card's Memory maintenance group offers Re-embed memory and Run reflection pass, each behind its own dialog, then posts its route", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "docker-unavailable", docker: { ok: false, detail: "docker: command not found" } }) });
  assert.equal(within(card()).queryByRole("group", { name: "Memory maintenance" }), null, "not while Docker is unavailable");
  push(app, { type: "stack", ...stackMsg({ state: "down" }) });
  assert.deepEqual(within(maintenance()).getAllByRole("button").map((b) => b.textContent), ["Re-embed memory", "Run reflection pass"]);
  push(app, { type: "stack", ...stackMsg({ state: "up" }) });
  assert.ok(maintenance(), "also while the stack is up");
  app.fetch.on("POST /stack/reembed", { status: 202, json: { ok: true, action: "reembed" } });
  app.fetch.on("POST /stack/reflect", { status: 202, json: { ok: true, action: "reflect" } });

  await userEvent.setup().click(maintenanceButton("Re-embed memory"));
  const re = screen.getByRole("dialog", { name: "Re-embed the memory store?" });
  assert.match(re.textContent ?? "", /Every stored memory is embedded again with the configured embedder/);
  assert.match(re.textContent ?? "", /needed after the embedder was changed to one with another vector size/);
  assert.match(re.textContent ?? "", /up to 30 minutes/);
  assert.equal(app.fetch.callsTo("POST /stack/reembed").length, 0, "nothing is sent before the confirmation");
  await confirm("Re-embed memory");
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /stack/reembed").length, 1));
  assert.equal(app.fetch.callsTo("POST /stack/reembed")[0]!.body, undefined, "no body");
  await waitFor(() => assert.equal(screen.queryByRole("dialog"), null));

  await userEvent.setup().click(maintenanceButton("Run reflection pass"));
  const rf = screen.getByRole("dialog", { name: "Run the reflection pass?" });
  assert.match(rf.textContent ?? "", /The co-host reads its recent memories and may rewrite the block of the personality the pass owns/);
  assert.match(rf.textContent ?? "", /up to 30 minutes/);
  await confirm("Run reflection pass");
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /stack/reflect").length, 1));
});

// @spec DASH-HOST-UI-079
test("the maintenance buttons are disabled while an action runs and, with the reason beside the group, while the memory container runs; a refusal shows its detail", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "up", services: [{ service: "memory", status: "running" }, { service: "cortex", status: "running" }] }) });
  assert.equal(maintenanceButton("Re-embed memory").disabled, true);
  assert.equal(maintenanceButton("Run reflection pass").disabled, true);
  assert.match(maintenance().textContent ?? "", /Stop the memory service first/);
  push(app, { type: "stack", ...stackMsg({ state: "up", services: [{ service: "memory", status: "exited" }, { service: "cortex", status: "running" }] }) });
  assert.equal(maintenanceButton("Re-embed memory").disabled, false);
  assert.equal(maintenanceButton("Run reflection pass").disabled, false);
  assert.doesNotMatch(maintenance().textContent ?? "", /Stop the memory service first/);
  push(app, { type: "stack", ...stackMsg({ state: "starting", action: { kind: "launch", phase: "waiting", startedAt: 1 } }) });
  assert.equal(maintenanceButton("Re-embed memory").disabled, true, "an action runs");
  assert.equal(maintenanceButton("Run reflection pass").disabled, true);
  assert.doesNotMatch(maintenance().textContent ?? "", /Stop the memory service first/, "the reason is the memory service's alone");
  push(app, { type: "stack", ...stackMsg({ state: "down" }) });
  app.fetch.on("POST /stack/reflect", { status: 409, json: { ok: false, detail: "the memory service is running" } });
  await userEvent.setup().click(maintenanceButton("Run reflection pass"));
  await confirm("Run reflection pass");
  await waitFor(() => assert.match(screen.getByRole("dialog").textContent ?? "", /the memory service is running/));
});

// @spec DASH-HOST-UI-080
test("the card names a reembed Re-embed and a reflect Reflection, while it runs and in its result, and says what a finished reflection did to the personality", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "down" }) });
  app.fetch.on("POST /stack/reembed", { status: 202, json: { ok: true, action: "reembed" } });
  app.fetch.on("POST /stack/reflect", { status: 202, json: { ok: true, action: "reflect" } });
  const running = () => within(card()).getByRole("group", { name: "Running action" }).textContent ?? "";
  const result = () => card().querySelector("output")!.textContent ?? "";

  await userEvent.setup().click(maintenanceButton("Re-embed memory"));
  await confirm("Re-embed memory");
  await waitFor(() => assert.match(result(), /Re-embed started/));
  push(app, { type: "stack", ...stackMsg({ state: "down", action: { kind: "reembed", phase: "running", startedAt: app.clock.now - 5000 } }) });
  assert.match(running(), /^Re-embed/);
  assert.match(running(), /running/);
  push(app, { type: "stack", ...stackMsg({ state: "down", last: { kind: "reembed", ok: true, detail: "reembed completed", finishedAt: 10 } }) });
  await waitFor(() => assert.match(result(), /Re-embed finished/));

  await userEvent.setup().click(maintenanceButton("Re-embed memory"));
  await confirm("Re-embed memory");
  await waitFor(() => assert.match(result(), /Re-embed started/));
  push(app, { type: "stack", ...stackMsg({ state: "down", last: { kind: "reembed", ok: false, detail: "exit 1", finishedAt: 11 } }) });
  await waitFor(() => assert.equal(result(), "Re-embed failed: exit 1"));

  const words = { applied: "the personality was updated", kept: "the personality was edited while the pass ran, so its block was not applied", none: "the personality needed no change" } as const;
  let at = 20;
  for (const [personality, said] of Object.entries(words)) {
    await userEvent.setup().click(maintenanceButton("Run reflection pass"));
    await confirm("Run reflection pass");
    await waitFor(() => assert.match(result(), /Reflection started/));
    push(app, { type: "stack", ...stackMsg({ state: "down", action: { kind: "reflect", phase: "running", startedAt: app.clock.now } }) });
    assert.match(running(), /^Reflection/);
    push(app, { type: "stack", ...stackMsg({ state: "down", last: { kind: "reflect", ok: true, personality, finishedAt: ++at } as StackSnapshot["last"] }) });
    await waitFor(() => assert.equal(result(), `Reflection finished: ${said}`));
  }
  await userEvent.setup().click(maintenanceButton("Run reflection pass"));
  await confirm("Run reflection pass");
  push(app, { type: "stack", ...stackMsg({ state: "down", last: { kind: "reflect", ok: false, detail: "exit 1", finishedAt: ++at } }) });
  await waitFor(() => assert.equal(result(), "Reflection failed: exit 1"));
});

// @spec DASH-HOST-UI-020
test("a running launch shows its kind, phase in words, the step and the elapsed time, which advances with the page clock", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "starting" }) });
  const start = app.clock.now - 125_000;
  push(app, { type: "stack", ...stackMsg({ state: "starting", action: { kind: "launch", phase: "compose-build", startedAt: start } }) });
  const t = () => within(card()).getByRole("group", { name: "Running action" }).textContent ?? "";
  assert.match(t(), /Launch/);
  assert.match(t(), /building images and starting containers/);
  assert.match(t(), /step 1 of 2/);
  assert.match(t(), /Started 2m 05s ago\. Stack actions are locked until this finishes\./);
  push(app, { type: "stack", ...stackMsg({ state: "starting", action: { kind: "launch", phase: "waiting", startedAt: start } }) });
  assert.match(t(), /waiting for every service/);
  assert.match(t(), /step 2 of 2/);
  app.clock.now += 10_000;
  await waitFor(() => assert.match(t(), /2m 15s/), { timeout: 3000 });
});

// @spec DASH-HOST-UI-020
test("the other kinds show their phase words and no step: stopping, restarting <service>, running; rebuild has steps", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg() });
  const show = (kind: string, phase: string) => push(app, { type: "stack", ...stackMsg({ action: { kind, phase, startedAt: app.clock.now } as StackSnapshot["action"] }) });
  const t = () => within(card()).getByRole("group", { name: "Running action" }).textContent ?? "";
  show("stop", "stopping"); assert.match(t(), /Stop.*stopping/); assert.ok(!/step/.test(t()));
  show("restart", "restarting voice"); assert.match(t(), /Restart.*restarting voice/); assert.ok(!/step/.test(t()));
  show("consolidate", "running"); assert.match(t(), /Consolidation.*running/); assert.ok(!/step/.test(t()));
  show("rebuild", "compose-build"); assert.match(t(), /Rebuild.*step 1 of 2/);
  show("launch", "starting"); assert.match(t(), /step 1 of 2/);
  show("launch", "removing"); assert.match(t(), /Launch.*removing the containers of services turned off · step 1 of 2/);
  show("rebuild", "removing"); assert.match(t(), /Rebuild.*removing the containers of services turned off · step 1 of 2/);
});

// @spec DASH-HOST-UI-085
test("a launch or rebuild that pulls shows its phase as Pulling images, at step 1 of 2", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg() });
  const t = () => within(card()).getByRole("group", { name: "Running action" }).textContent ?? "";
  for (const kind of ["launch", "rebuild"] as const) {
    push(app, { type: "stack", ...stackMsg({ state: "starting", action: { kind, phase: "pulling", startedAt: app.clock.now } }) });
    assert.match(t(), /Pulling images · step 1 of 2/, kind);
  }
});

// @spec DASH-HOST-UI-084
test("a stack of another cohost version shows a notice naming both versions whose Launch asks first, then posts /stack/launch; nothing starts unasked", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg({ version: { app: "0.3.0" } }) });
  assert.equal(card().querySelector(".stack-version"), null, "no notice while the versions agree");
  push(app, { type: "stack", ...stackMsg({ version: { app: "0.3.0", stack: ["0.2.0", "0.2.1"] } }) });
  const note = (card().querySelector(".stack-version") as HTMLElement);
  assert.match(note.textContent ?? "", /versions 0\.2\.0, 0\.2\.1.*this app is 0\.3\.0/);
  push(app, { type: "stack", ...stackMsg({ version: { app: "0.3.0", stack: ["0.2.0"] } }) });
  assert.match((card().querySelector(".stack-version") as HTMLElement).textContent ?? "", /cohost version 0\.2\.0; this app is 0\.3\.0/);
  assert.equal(app.fetch.callsTo("POST /stack/launch").length, 0, "the notice starts nothing");
  app.fetch.on("POST /stack/launch", { status: 202, json: { ok: true, action: "launch" } });
  await userEvent.setup().click(within((card().querySelector(".stack-version") as HTMLElement)).getByRole("button", { name: "Launch" }));
  assert.ok(screen.getByRole("dialog", { name: "Launch the stack?" }));
  assert.equal(app.fetch.callsTo("POST /stack/launch").length, 0, "nothing is sent before confirming");
  await confirm("Launch");
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /stack/launch").length, 1));
  push(app, { type: "stack", ...stackMsg({ state: "starting", action: { kind: "launch", phase: "pulling", startedAt: app.clock.now }, version: { app: "0.3.0", stack: ["0.2.0"] } }) });
  const button = within((card().querySelector(".stack-version") as HTMLElement)).getByRole("button", { name: "Launch" }) as HTMLButtonElement;
  assert.equal(button.disabled, true, "disabled while an action runs, as the card's own");
});

// @spec DASH-HOST-UI-020
test("when last changes the card shows the result and every service it lists as not ready, with its status, as text; a later result replaces it", async () => {
  const { app } = await mountServices({ control: ON, stack: stackMsg() });
  push(app, { type: "stack", ...stackMsg({ state: "degraded", last: { kind: "launch", ok: false, detail: "not ready after 180s", finishedAt: app.clock.now - 60_000, services: [{ service: "voice", status: "running", health: "starting" }, { service: "x<b>", status: "exited" }] } }) });
  const c = card();
  assert.match(c.textContent ?? "", /Last action: launch finished 1 minute ago, failed: not ready after 180s\./);
  assert.ok(within(c).getByText("voice") !== null);
  assert.ok(within(c).getByText("running, starting") !== null);
  assert.ok(within(c).getByText("x<b>") !== null && c.querySelector("b") === null, "rendered as text");
  push(app, { type: "stack", ...stackMsg({ last: { kind: "stop", ok: true, finishedAt: app.clock.now } }) });
  assert.match(card().textContent ?? "", /Last action: stop finished .*, ok\./);
  assert.ok(within(card()).queryByText("voice") === null);
});

// @spec DASH-HOST-UI-068
test("the result beside the stack buttons reads started until the stack's last result of that kind arrives, then finished or failed", async () => {
  const before = { kind: "stop" as const, ok: true, finishedAt: 1 };
  const { app } = await mountServices({ control: ON, stack: stackMsg({ state: "down", last: before }) });
  app.fetch.on("POST /stack/launch", { status: 202, json: { ok: true, action: "launch" } });
  await press("Launch");
  await confirm("Launch");
  const out = () => card().querySelector("output")!.textContent;
  await waitFor(() => assert.equal(out(), "Launch started"));
  push(app, { type: "stack", ...stackMsg({ state: "starting", action: { kind: "launch", phase: "compose-build", startedAt: 2 }, last: before }) });
  assert.equal(out(), "Launch started", "still running");
  push(app, { type: "stack", ...stackMsg({ state: "up", last: { kind: "launch", ok: true, finishedAt: 3 } }) });
  assert.equal(out(), "Launch finished");
  app.fetch.on("POST /stack/rebuild", { status: 202, json: { ok: true, action: "rebuild" } });
  await press("Rebuild");
  await confirm("Rebuild");
  await waitFor(() => assert.equal(out(), "Rebuild started"));
  push(app, { type: "stack", ...stackMsg({ state: "degraded", last: { kind: "rebuild", ok: false, detail: "voice not ready", finishedAt: 4 } }) });
  assert.equal(out(), "Rebuild failed: voice not ready");
});

// @spec DASH-SHELL-UI-001
test("the card is busy and stale while the socket is closed", async () => {
  const { app } = await mountServices({ stack: stackMsg() });
  act(() => app.socket().serverClose());
  assert.equal(card().getAttribute("aria-busy"), "true");
  assert.ok(card().classList.contains("stale"));
});
