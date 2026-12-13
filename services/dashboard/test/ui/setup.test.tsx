import "./helpers/dom";
import { test, afterEach } from "node:test";
import assert from "node:assert/strict";
import { act, makeApp, renderApp, screen, userEvent, waitFor, within, type TestApp } from "./helpers/render";
import { SetupScreen, setupState, type SetupState } from "../../ui/src/app/SetupScreen";
import { firstMode } from "../../ui/src/app/firstMode";

const OWNER: SetupState = { active: true, owner: true, tokenSet: false };
const ELSEWHERE: SetupState = { active: true, owner: false, tokenSet: false };
const HERE = { protocol: "http:", hostname: "localhost", port: "3000" };
const GENERATED = "Zm9yLXRoZS10ZXN0LW9ubHktbm90LWEtcmVhbC10b2tlbg";
const KEY = "cohost-key-1:dGVzdC1vbmx5:bm90LWEtcmVhbC1rZXktbm90LWEtcmVhbC1rZXk";
const OWN = "my-own-control-token-of-forty-characters";

const text = (): string => document.body.textContent ?? "";
const step = (name: string): HTMLElement => screen.getByRole("region", { name });
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });

const consoleCalls: unknown[][] = [];
const orig = { log: console.log, info: console.info, warn: console.warn, error: console.error, debug: console.debug };
afterEach(() => { Object.assign(console, orig); consoleCalls.length = 0; });

interface Opened { app: TestApp; reloads: number[]; moves: string[] }

/** The setup screen over a server in setup mode: the recovery key readable and unconfirmed unless `over` says otherwise. */
async function open(initial: SetupState = OWNER, over: { unconfirmed?: boolean; probe?: (url: string) => Promise<void> } = {}): Promise<Opened> {
  const app = makeApp();
  app.fetch.on("GET /store/recovery-key", { json: { ok: true, recoveryKey: KEY } });
  app.fetch.on("GET /recovery", { json: { active: false, ...(over.unconfirmed === false ? {} : { recoveryKeyUnconfirmed: true }) } });
  app.fetch.on("GET /setup", { json: initial });
  const reloads: number[] = [], moves: string[] = [];
  renderApp(<SetupScreen initial={initial} reload={() => reloads.push(1)} navigate={(u) => moves.push(u)} probe={over.probe ?? (async () => {})} here={HERE} pollMs={5} />, app);
  await flush();
  return { app, reloads, moves };
}

// @spec DASH-HOST-SETUP-006
test("setupState is the setup state in setup mode and null in any other mode or on a failure", async () => {
  const app = makeApp();
  app.fetch.on("GET /setup", { json: OWNER });
  assert.deepEqual(await setupState(app.rt.api), OWNER);
  app.fetch.on("GET /setup", { json: { active: false } });
  assert.equal(await setupState(app.rt.api), null);
  app.fetch.on("GET /setup", { status: 404, text: "not found" });
  assert.equal(await setupState(app.rt.api), null);
});

// @spec DASH-HOST-SETUP-006
test("the owner's page shows the heading, the token step with Generate chosen, the recovery key with Copy and its sentence, and Finish disabled until a token is set", async () => {
  const { app } = await open();
  assert.ok(screen.getByRole("heading", { level: 1, name: "Set up cohost" }));
  const token = step("Control token");
  assert.equal((within(token).getByRole("radio", { name: "Generate a token" }) as HTMLInputElement).checked, true);
  assert.equal((within(token).getByRole("radio", { name: "Use my own" }) as HTMLInputElement).checked, false);
  assert.ok(within(token).getByRole("button", { name: "Set" }));
  assert.equal(within(token).queryByLabelText("Control token"), null, "no token before one is made");
  const key = step("Recovery key");
  const field = within(key).getByLabelText("Recovery key") as HTMLInputElement;
  assert.equal(field.value, KEY);
  assert.equal(field.readOnly, true);
  assert.ok(within(key).getByRole("button", { name: "Copy" }));
  assert.match(key.textContent ?? "", /the only way to recover the stored credentials if the key file is lost/);
  assert.ok(within(key).getByRole("button", { name: "I have saved it" }));
  assert.equal((screen.getByRole("button", { name: "Finish" }) as HTMLButtonElement).disabled, true);
  assert.equal(app.fetch.callsTo("GET /store/recovery-key").length, 1);
});

// @spec DASH-HOST-SETUP-006, DASH-HOST-SETUP-008
test("Set with Generate sends {generate: true} and shows the answer's token read-only with Copy and the shown-once sentence, kept in the screen alone", async () => {
  for (const k of ["log", "info", "warn", "error", "debug"] as const) console[k] = (...a: unknown[]) => { consoleCalls.push(a); };
  const user = userEvent.setup();
  const { app } = await open();
  const before = location.href;
  app.fetch.on("POST /setup/token", { json: { ok: true, token: GENERATED } });
  await user.click(within(step("Control token")).getByRole("button", { name: "Set" }));
  const field = await within(step("Control token")).findByLabelText("Control token") as HTMLInputElement;
  const call = app.fetch.callsTo("POST /setup/token")[0]!;
  assert.deepEqual(JSON.parse(call.body!), { generate: true });
  assert.equal(call.headers.authorization, undefined, "the owner session, never a bearer");
  assert.equal(field.value, GENERATED);
  assert.equal(field.readOnly, true);
  assert.match(step("Control token").textContent ?? "", /shown once/);
  assert.match(step("Control token").textContent ?? "", /password manager/);
  assert.equal((screen.getByRole("button", { name: "Finish" }) as HTMLButtonElement).disabled, false, "a token is set");

  const written: string[] = [];
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => { written.push(t); }, readText: async () => "" } });
  try {
    await user.click(within(step("Control token")).getByRole("button", { name: "Copy" }));
    await user.click(within(step("Recovery key")).getByRole("button", { name: "Copy" }));
    assert.deepEqual(written, [GENERATED, KEY]);
  } finally { Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined }); }

  // Neither secret is in storage, the address bar or the console, and the token is not the page's Access token.
  const dump = (s: Storage): string[] => Array.from({ length: s.length }, (_, i) => `${s.key(i)}=${s.getItem(s.key(i)!)}`);
  const stored = JSON.stringify([dump(app.local), dump(app.session)]);
  assert.ok(!stored.includes(GENERATED) && !stored.includes(KEY), stored);
  assert.equal(location.href, before);
  assert.ok(!JSON.stringify(consoleCalls).includes(GENERATED) && !JSON.stringify(consoleCalls).includes(KEY));
  assert.equal(app.rt.access.getToken("control"), undefined);
  assert.equal(app.rt.access.state.get().control.present, false);
});

// @spec DASH-HOST-SETUP-006
test("Use my own takes the token twice in masked fields and refuses in the page one that is too short or that differs, sending nothing", async () => {
  const user = userEvent.setup();
  const { app } = await open();
  app.fetch.on("POST /setup/token", { json: { ok: true } });
  const token = step("Control token");
  await user.click(within(token).getByRole("radio", { name: "Use my own" }));
  const first = within(token).getByLabelText("Your token") as HTMLInputElement;
  const second = within(token).getByLabelText("Your token again") as HTMLInputElement;
  assert.equal(first.type, "password");
  assert.equal(second.type, "password");

  await user.type(first, "too-short");
  await user.type(second, "too-short");
  await user.click(within(token).getByRole("button", { name: "Set" }));
  assert.match(token.textContent ?? "", /at least 32 characters/);
  await user.clear(first); await user.clear(second);
  await user.type(first, OWN);
  await user.type(second, `${OWN}x`);
  await user.click(within(token).getByRole("button", { name: "Set" }));
  assert.match(token.textContent ?? "", /The two tokens differ/);
  assert.equal(app.fetch.callsTo("POST /setup/token").length, 0, "refused in the page");
  assert.equal((screen.getByRole("button", { name: "Finish" }) as HTMLButtonElement).disabled, true);

  await user.clear(second);
  await user.type(second, OWN);
  await user.click(within(token).getByRole("button", { name: "Set" }));
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /setup/token").length, 1));
  assert.deepEqual(JSON.parse(app.fetch.callsTo("POST /setup/token")[0]!.body!), { token: OWN });
  await waitFor(() => assert.equal((screen.getByRole("button", { name: "Finish" }) as HTMLButtonElement).disabled, false));
  assert.match(token.textContent ?? "", /The control token is set/);
  assert.equal(within(token).queryByLabelText("Control token"), null, "the owner's own token is not shown back");
  assert.equal((within(token).getByLabelText("Your token") as HTMLInputElement).value, "", "the typed token is cleared");
  assert.equal(app.rt.access.getToken("control"), undefined);
});

// @spec DASH-HOST-SETUP-006
test("a refused Set shows the server's detail beside the control and sets nothing", async () => {
  const user = userEvent.setup();
  const { app } = await open();
  app.fetch.on("POST /setup/token", { status: 403, json: { ok: false, detail: "this is done in the cohost app's window, on the machine cohost runs on" } });
  await user.click(within(step("Control token")).getByRole("button", { name: "Set" }));
  assert.match((await within(step("Control token")).findByRole("alert")).textContent ?? "", /done in the cohost app's window/);
  assert.equal((screen.getByRole("button", { name: "Finish" }) as HTMLButtonElement).disabled, true);
});

// @spec DASH-HOST-SETUP-006
test("I have saved it sends POST /recovery/key-confirmed without a bearer, and Finish then asks for no confirmation", async () => {
  const user = userEvent.setup();
  const { app, reloads } = await open({ ...OWNER, tokenSet: true });
  app.fetch.on("POST /recovery/key-confirmed", { status: 204 });
  app.fetch.on("POST /setup/finish", { json: { ok: true } });
  await user.click(within(step("Recovery key")).getByRole("button", { name: "I have saved it" }));
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /recovery/key-confirmed").length, 1));
  assert.equal(app.fetch.callsTo("POST /recovery/key-confirmed")[0]!.headers.authorization, undefined);
  await waitFor(() => assert.equal(within(step("Recovery key")).queryByRole("button", { name: "I have saved it" }), null));
  await user.click(screen.getByRole("button", { name: "Finish" }));
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /setup/finish").length, 1));
  assert.equal(screen.queryByRole("button", { name: "Finish without confirming" }), null);
  // The wait for normal mode: the page reloads once GET /setup says setup mode is over.
  await screen.findByText(/Setup is finished/);
  assert.equal(reloads.length, 0, "setup mode still answers");
  app.fetch.on("GET /setup", { json: { active: false } });
  await waitFor(() => assert.equal(reloads.length, 1));
});

// @spec DASH-HOST-SETUP-006
test("Finish asks for a confirmation first while the recovery key is unconfirmed, and going back sends nothing", async () => {
  const user = userEvent.setup();
  const { app } = await open({ ...OWNER, tokenSet: true });
  app.fetch.on("POST /setup/finish", { json: { ok: true } });
  await user.click(screen.getByRole("button", { name: "Finish" }));
  assert.match(text(), /recovery key has not been confirmed as saved/);
  assert.equal(app.fetch.callsTo("POST /setup/finish").length, 0);
  await user.click(screen.getByRole("button", { name: "Go back" }));
  assert.equal(screen.queryByRole("button", { name: "Finish without confirming" }), null);
  assert.equal(app.fetch.callsTo("POST /setup/finish").length, 0);
  await user.click(screen.getByRole("button", { name: "Finish" }));
  await user.click(screen.getByRole("button", { name: "Finish without confirming" }));
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /setup/finish").length, 1));
  await screen.findByText(/Setup is finished/);
});

// @spec DASH-HOST-SETUP-006
test("a finish that moves the dashboard waits for the new port and goes there; a refused finish shows its detail", async () => {
  const user = userEvent.setup();
  let up = false;
  const probed: string[] = [];
  const { app, moves, reloads } = await open({ ...OWNER, tokenSet: true }, { unconfirmed: false, probe: async (u) => { probed.push(u); if (!up) throw new Error("refused"); } });
  app.fetch.on("POST /setup/finish", { status: 409, json: { ok: false, detail: "no control token is set yet" } });
  await user.click(screen.getByRole("button", { name: "Finish" }));
  assert.match((await screen.findByRole("alert")).textContent ?? "", /no control token is set yet/);
  app.fetch.on("POST /setup/finish", { json: { ok: true, moved: true, port: 4100 } });
  await user.click(screen.getByRole("button", { name: "Finish" }));
  await screen.findByText(/Setup is finished/);
  assert.ok(screen.getByRole("link", { name: "http://localhost:4100/" }));
  await waitFor(() => assert.ok(probed.length > 0));
  assert.equal(probed[0], "http://localhost:4100/health");
  assert.deepEqual(moves, []);
  up = true;
  await waitFor(() => assert.deepEqual(moves, ["http://localhost:4100/"]));
  assert.equal(reloads.length, 0);
});

// @spec DASH-HOST-SETUP-006
test("a recovery key that cannot be read shows the server's detail in its step and no key", async () => {
  const app = makeApp();
  app.fetch.on("GET /store/recovery-key", { status: 409, json: { ok: false, detail: "the master key cannot be read" } });
  app.fetch.on("GET /recovery", { json: { active: false } });
  renderApp(<SetupScreen initial={OWNER} reload={() => {}} here={HERE} pollMs={5} />, app);
  await flush();
  assert.match(step("Recovery key").textContent ?? "", /the master key cannot be read/);
  assert.equal(within(step("Recovery key")).queryByLabelText("Recovery key"), null);
});

// @spec DASH-HOST-SETUP-007, DASH-HOST-SETUP-009
test("a page that is not the owner's shows the heading and where setup is finished, no control, asks no key, and reloads when setup mode is over", async () => {
  const { app, reloads } = await open(ELSEWHERE);
  assert.ok(screen.getByRole("heading", { level: 1, name: "Set up cohost" }));
  assert.match(text(), /finished in the cohost app's window, on the machine cohost runs on/);
  assert.match(text(), /without a window, open the link it printed in its terminal on that machine/);
  assert.equal(screen.queryAllByRole("button").length, 0);
  assert.equal(screen.queryAllByRole("textbox").length, 0);
  assert.equal(screen.queryAllByRole("radio").length, 0);
  assert.equal(app.fetch.callsTo("GET /store/recovery-key").length, 0);
  assert.equal(app.fetch.callsTo("GET /recovery").length, 0);
  await waitFor(() => assert.ok(app.fetch.callsTo("GET /setup").length >= 2, "it asks again"));
  assert.equal(reloads.length, 0);
  // A failed poll changes nothing.
  app.fetch.on("GET /setup", { status: 503, text: "starting" });
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(reloads.length, 0);
  app.fetch.on("GET /setup", { json: { active: false } });
  await waitFor(() => assert.equal(reloads.length, 1));
  assert.equal(app.fetch.calls.filter((c) => c.method !== "GET").length, 0, "the page writes nothing");
});

// @spec DASH-HOST-SETUP-007
test("the page that is not the owner's asks GET /setup every 2 seconds by default", async () => {
  const src = await import("node:fs").then((fs) => fs.readFileSync(new URL("../../ui/src/app/SetupScreen.tsx", import.meta.url), "utf8"));
  assert.match(src, /SETUP_POLL_MS = 2000/);
});

// @spec DASH-HOST-SETUP-006, DASH-HOST-SETUP-007
test("neither setup screen opens the /ws socket", async () => {
  const { FakeSocket } = await import("./helpers/fakes");
  for (const initial of [OWNER, ELSEWHERE]) {
    const app = makeApp();
    app.fetch.on("GET /store/recovery-key", { json: { ok: true, recoveryKey: KEY } });
    app.fetch.on("GET /recovery", { json: { active: false } });
    app.fetch.on("GET /setup", { json: initial });
    const { AppProviders } = await import("../../ui/src/app/providers");
    const { render } = await import("./helpers/render");
    const r = render(<AppProviders runtime={app.rt} startFeed={false}><SetupScreen initial={initial} reload={() => {}} here={HERE} pollMs={5} /></AppProviders>);
    await flush();
    assert.equal(FakeSocket.instances.length, 0, JSON.stringify(initial));
    r.unmount();
  }
});

// @spec DASH-HOST-SETUP-006, DASH-HOST-RCV-013
test("the page asks GET /setup before GET /recovery, asks no recovery state in setup mode, and the sink view asks neither", async () => {
  const recovery = { active: true, cause: "invalid-settings", etag: "7", problems: [], backups: [], gated: true };
  const asked = (app: TestApp): string[] => app.fetch.calls.map((c) => `${c.method} ${c.path}`);

  let app = makeApp();
  app.fetch.on("GET /setup", { json: OWNER });
  app.fetch.on("GET /recovery", { json: { active: false } });
  assert.deepEqual(await firstMode(app.rt.api, false), { mode: "setup", state: OWNER });
  assert.deepEqual(asked(app), ["GET /setup"]);

  app = makeApp();
  app.fetch.on("GET /setup", { json: { active: false } });
  app.fetch.on("GET /recovery", { json: recovery });
  assert.deepEqual(await firstMode(app.rt.api, false), { mode: "recovery", state: recovery });
  assert.deepEqual(asked(app), ["GET /setup", "GET /recovery"]);

  app = makeApp();
  app.fetch.on("GET /setup", { json: { active: false } });
  app.fetch.on("GET /recovery", { json: { active: false } });
  assert.equal(await firstMode(app.rt.api, false), null);
  assert.deepEqual(asked(app), ["GET /setup", "GET /recovery"]);

  app = makeApp();
  assert.equal(await firstMode(app.rt.api, true), null);
  assert.deepEqual(asked(app), []);
  const { FakeSocket } = await import("./helpers/fakes");
  assert.equal(FakeSocket.instances.length, 0, "no socket before the answer");
});
