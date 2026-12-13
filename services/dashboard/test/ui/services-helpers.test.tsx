import { test } from "node:test";
import assert from "node:assert/strict";
import { screen, userEvent, waitFor, within } from "./helpers/render";
import { mountServices, push, stackMsg, svc } from "./services-fixtures";
import type { HelperEntry } from "../../ui/src/state/types";

const table = () => screen.getByRole("table", { name: "Services" });
const rowOf = (name: string) => within(table()).getByRole("row", { name: new RegExp(`^${name}\\b`) });
const cells = (name: string) => [...rowOf(name).querySelectorAll("td")];
const helper = (over: Partial<HelperEntry> = {}): HelperEntry => ({ id: "desktop-audio", state: "stopped", device: "", storedDevice: "", autostart: false, ...over });
const time = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit", second: "2-digit" });
const STARTED = Date.UTC(2026, 0, 2, 10, 20, 30);
/** A fake token: long enough for the store, and plainly not real. */
const TOKEN = "a-fake-control-token-0123456789abcdef";

async function mount(h: HelperEntry[], o: Parameters<typeof mountServices>[0] = {}) {
  const r = await mountServices({ services: [svc("chat")], stack: stackMsg({ services: [{ service: "chat", status: "running" }, { service: "redis", status: "running" }] }), ...o });
  push(r.app, { type: "helpers", helpers: h });
  return r;
}

// @spec DASH-HOST-UI-081
test("the helpers of the latest helpers message are rows under a Host helpers group after the Infrastructure group, and no group shows without one", async () => {
  const { app } = await mountServices({ services: [svc("chat")], stack: stackMsg({ services: [{ service: "redis", status: "running" }] }) });
  assert.equal(within(table()).queryByText("Host helpers"), null, "no helpers message, no group");
  push(app, { type: "helpers", helpers: [helper()] });
  const names = within(table()).getAllByRole("row").slice(1).map((r) => r.querySelector("th")?.textContent);
  assert.deepEqual(names, ["chat", "Infrastructure", "redis", "Host helpers", "Desktop audio"]);
  assert.equal(within(table()).getByText("Host helpers").getAttribute("scope"), "colgroup");
  push(app, { type: "helpers", helpers: [] });
  assert.equal(within(table()).queryByText("Host helpers"), null, "the latest message is the one shown");
});

// @spec DASH-HOST-UI-081
test("a helper's state reads as a status: running ok, stopping busy, stopped stopped, unavailable stopped with its detail as the why", async () => {
  const { app } = await mount([helper({ state: "running", pid: 4321, startedAt: STARTED, device: "" })]);
  assert.ok(rowOf("Desktop audio").querySelector(".st-ok"));
  assert.equal(cells("Desktop audio")[0]!.textContent, "Running");
  assert.equal(rowOf("Desktop audio").querySelector(".svc-helper-why")!.textContent, `capturing the default output since ${time(STARTED)} · pid 4321`);
  push(app, { type: "helpers", helpers: [helper({ state: "running", pid: 7, startedAt: STARTED, device: "alsa_output.usb.monitor" })] });
  assert.equal(rowOf("Desktop audio").querySelector(".svc-helper-why")!.textContent, `capturing alsa_output.usb.monitor since ${time(STARTED)} · pid 7`);
  push(app, { type: "helpers", helpers: [helper({ state: "stopping", pid: 7, startedAt: STARTED })] });
  assert.ok(rowOf("Desktop audio").querySelector(".st-building"));
  assert.equal(cells("Desktop audio")[0]!.textContent, "Stopping");
  push(app, { type: "helpers", helpers: [helper()] });
  assert.ok(rowOf("Desktop audio").querySelector(".st-stopped"));
  assert.equal(cells("Desktop audio")[0]!.textContent, "Stopped");
  assert.equal(rowOf("Desktop audio").querySelector(".svc-helper-why"), null, "a stopped helper that never failed has no why sentence");
  push(app, { type: "helpers", helpers: [helper({ state: "unavailable", detail: "the desktop audio helper is not built: /w/target/release/cohost-desktop-audio" })] });
  assert.ok(rowOf("Desktop audio").querySelector(".st-stopped"));
  assert.equal(cells("Desktop audio")[0]!.textContent, "Unavailable");
  assert.equal(rowOf("Desktop audio").querySelector(".svc-helper-why")!.textContent, "the desktop audio helper is not built: /w/target/release/cohost-desktop-audio");
});

// @spec DASH-HOST-UI-081
test("a stopped helper whose last process failed says how it ended with the last line it wrote, and offers the whole output collapsed", async () => {
  const detail = "capturing from nowhere\nerror: no such source: nowhere";
  const { app } = await mount([helper({ last: { ok: false, exitCode: 2, detail, finishedAt: 5 } })]);
  assert.equal(rowOf("Desktop audio").querySelector(".svc-helper-why")!.textContent, "exited with code 2 · error: no such source: nowhere");
  const more = rowOf("Desktop audio").querySelector("details")!;
  assert.equal(more.open, false, "collapsed");
  assert.equal(more.querySelector("summary")!.textContent, "Last output");
  assert.equal(more.querySelector("pre")!.textContent, detail);
  push(app, { type: "helpers", helpers: [helper({ last: { ok: false, signal: "SIGKILL", detail: "stuck", finishedAt: 6 } })] });
  assert.equal(rowOf("Desktop audio").querySelector(".svc-helper-why")!.textContent, "ended by signal SIGKILL · stuck");
  push(app, { type: "helpers", helpers: [helper({ last: { ok: true, exitCode: 0, detail: "stopped", finishedAt: 7 } })] });
  assert.equal(rowOf("Desktop audio").querySelector(".svc-helper-why"), null, "a clean end is no fault");
  assert.equal(rowOf("Desktop audio").querySelector("details"), null);
});

// @spec DASH-HOST-UI-081
test("a helper row counts neither among the healthy services of the stack card nor among the services needing attention", async () => {
  await mount([helper({ state: "unavailable", detail: "the desktop audio helper is not built" }), helper({ id: "other", last: { ok: false, exitCode: 1, finishedAt: 1 } })]);
  assert.ok(within(screen.getByRole("region", { name: "Stack" })).getByText("1 of 1 services healthy"));
  assert.equal(screen.queryByText(/needs? attention/), null);
  assert.equal(table().querySelectorAll(".svc-attn").length, 0);
});

// @spec DASH-HOST-UI-082
test("Start is offered while stopped and Stop while running, each sent with the control token, no body and no dialog; none while stopping or unavailable", async () => {
  const { app } = await mount([helper()]);
  app.rt.access.setToken("control", TOKEN, "tab");
  const user = userEvent.setup();
  let release: (() => void) | undefined;
  app.fetch.on("POST /helpers/desktop-audio/start", () => new Promise((res) => { release = () => res({ json: { ok: true, state: "running", pid: 9 } }); }));
  app.fetch.on("POST /helpers/desktop-audio/stop", { json: { ok: true, state: "stopped" } });
  const row = () => within(rowOf("Desktop audio"));
  assert.equal(row().queryByRole("button", { name: "Stop Desktop audio" }), null);
  await user.click(row().getByRole("button", { name: "Start Desktop audio" }));
  assert.equal(screen.queryByRole("dialog"), null, "no confirmation");
  assert.equal((row().getByRole("button", { name: "Start Desktop audio" }) as HTMLButtonElement).disabled, true, "disabled while its request is pending");
  release!();
  await waitFor(() => assert.ok(row().getByText("Started Desktop audio")));
  const [start] = app.fetch.callsTo("POST /helpers/desktop-audio/start");
  assert.equal(start!.headers.authorization, `Bearer ${TOKEN}`);
  assert.equal(start!.raw, undefined, "no body");
  push(app, { type: "helpers", helpers: [helper({ state: "running", pid: 9, startedAt: STARTED })] });
  assert.equal(row().queryByRole("button", { name: "Start Desktop audio" }), null);
  await user.click(row().getByRole("button", { name: "Stop Desktop audio" }));
  await waitFor(() => assert.ok(row().getByText("Stopped Desktop audio")));
  assert.equal(app.fetch.callsTo("POST /helpers/desktop-audio/stop")[0]!.raw, undefined);
  for (const state of ["stopping", "unavailable"] as const) {
    push(app, { type: "helpers", helpers: [helper({ state, detail: "x" })] });
    assert.equal(row().queryByRole("button", { name: /^(Start|Stop) / }), null, state);
  }
});

// @spec DASH-HOST-UI-082
test("a refused start shows its status and detail in the row, and a 401 asks for the Access dialog", async () => {
  const { app } = await mount([helper()]);
  app.rt.access.setToken("control", TOKEN, "tab");
  const user = userEvent.setup();
  app.fetch.on("POST /helpers/desktop-audio/start", { status: 409, json: { ok: false, detail: "the settings store holds no ears listener key" } });
  await user.click(within(rowOf("Desktop audio")).getByRole("button", { name: "Start Desktop audio" }));
  await waitFor(() => assert.match(rowOf("Desktop audio").textContent!, /409 the settings store holds no ears listener key/));
  app.fetch.on("POST /helpers/desktop-audio/start", { status: 401, text: "unauthorized" });
  await user.click(within(rowOf("Desktop audio")).getByRole("button", { name: "Start Desktop audio" }));
  await waitFor(() => assert.equal(app.rt.access.state.get().prompt?.action, "Start Desktop audio", "the Access dialog is asked for, naming what is waiting"));
  assert.equal(app.rt.access.state.get().prompt?.rejected, true, "the token the page held was rejected");
});

// @spec DASH-HOST-UI-083
test("the desktop audio row says what the next start captures and whether it starts with the app, with a Change link to its settings and no field", async () => {
  const { app } = await mount([helper()]);
  const next = () => rowOf("Desktop audio").querySelector(".svc-helper-next")!;
  assert.match(next().textContent!, /^Next start captures the default output · started by hand · Change$/);
  const link = within(rowOf("Desktop audio")).getByRole("link", { name: /Change/ });
  assert.equal(link.getAttribute("href"), "#settings/desktop_audio");
  push(app, { type: "helpers", helpers: [helper({ device: "alsa_output.usb.monitor", storedDevice: "alsa_output.usb.monitor", autostart: true })] });
  assert.match(next().textContent!, /^Next start captures alsa_output\.usb\.monitor · starts with the app · Change$/);
  // While the helper runs with one device and another is stored, the line names the stored one and the why sentence the running one.
  push(app, { type: "helpers", helpers: [helper({ state: "running", pid: 7, startedAt: 1_700_000_000_000, device: "alsa_output.usb.monitor", storedDevice: "headset.monitor", autostart: true })] });
  assert.match(next().textContent!, /^Next start captures headset\.monitor · starts with the app · Change$/);
  assert.match(rowOf("Desktop audio").querySelector(".svc-helper-why")!.textContent!, /^capturing alsa_output\.usb\.monitor since /);
  push(app, { type: "helpers", helpers: [helper({ state: "running", pid: 7, startedAt: 1_700_000_000_000, device: "alsa_output.usb.monitor", storedDevice: "", autostart: true })] });
  assert.match(next().textContent!, /^Next start captures the default output · /);
  assert.equal(rowOf("Desktop audio").querySelector("input, select, textarea"), null, "no device field of its own");
});
