import "./helpers/dom";
import { test, afterEach } from "node:test";
import assert from "node:assert/strict";
import { act, renderApp, makeApp, screen, userEvent, within, type TestApp } from "./helpers/render";
import { TokenPanel } from "../../ui/src/app/access/TokenPanel";

const LINK = "http://127.0.0.1:8787/unlock?n=bm9uY2Utb2YtdGhlLWxpbms";
const NONCE = "bm9uY2Utb2YtdGhlLWxpbms";
const control = (over: Record<string, unknown> = {}) => ({ json: { runtime: "compose", advanced: false, unlocked: false, owner: false, ...over } });
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const part = () => screen.getByRole("group", { name: "Unlock another browser" });
const make = () => within(part()).getByRole("button", { name: "Unlock another browser" });
const field = () => within(part()).getByLabelText("Unlock link") as HTMLInputElement;

const consoleCalls: unknown[][] = [];
const orig = { log: console.log, info: console.info, warn: console.warn, error: console.error, debug: console.debug };
afterEach(() => { Object.assign(console, orig); consoleCalls.length = 0; });

/** An unlocked page (a session cookie) with the panel open, and `POST /unlock/link` answering a link that lasts `lifeMs` by the server's clock. */
async function open(opts: { lifeMs?: number; serverSkewMs?: number; date?: boolean; control?: Record<string, unknown> } = {}): Promise<TestApp> {
  const app = makeApp();
  app.fetch.on("GET /services/control", control(opts.control ?? { unlocked: true, owner: false }));
  app.fetch.on("POST /unlock/link", () => {
    const serverNow = app.clock.now + (opts.serverSkewMs ?? 0);
    return {
      json: { ok: true, url: LINK, expiresAt: serverNow + (opts.lifeMs ?? 600_000) },
      headers: (opts.date === false ? {} : { date: new Date(serverNow).toUTCString() }) as Record<string, string>,
    };
  });
  renderApp(<TokenPanel />, app);
  await flush();
  return app;
}

// @spec DASH-SHELL-UNL-014
test("an unlocked page offers Unlock another browser, which asks for a link and shows it read-only with Copy, that it works once, and a countdown", async () => {
  const user = userEvent.setup();
  const app = await open();
  assert.equal(within(part()).queryByLabelText("Unlock link"), null, "no link before it is asked for");
  await user.click(make());
  assert.equal(app.fetch.callsTo("POST /unlock/link").length, 1);
  assert.equal(field().value, LINK);
  assert.equal(field().readOnly, true);
  assert.match(part().textContent!, /This link works once/);
  assert.match(part().textContent!, /Stops working in 10:00/);
  act(() => app.clock.tick(61_000));
  assert.match(part().textContent!, /Stops working in 8:59/);
  const written: string[] = [];
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => { written.push(t); }, readText: async () => "" } });
  try {
    await user.click(within(part()).getByRole("button", { name: "Copy" }));
    assert.deepEqual(written, [LINK]);
    assert.match(part().textContent!, /Copied\./);
  } finally { Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined }); }
});

// @spec DASH-SHELL-UNL-014
test("without the clipboard API, Copy selects the link so it can be copied by hand", async () => {
  const user = userEvent.setup();
  await open();
  await user.click(make());
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined });
  await user.click(within(part()).getByRole("button", { name: "Copy" }));
  assert.equal(field().selectionStart, 0);
  assert.equal(field().selectionEnd, LINK.length);
  assert.match(part().textContent!, /Selected\. Press Ctrl\+C/);
});

// @spec DASH-SHELL-UNL-014
test("a page that holds the control token, and the app's window with its owner session, are offered the control; a locked page is not", async () => {
  const withToken = makeApp();
  withToken.fetch.on("GET /services/control", control());
  withToken.rt.access.setToken("control", "tok", "tab");
  const a = renderApp(<TokenPanel />, withToken);
  await flush();
  assert.ok(make());
  a.unmount();
  const b = renderApp(<TokenPanel />, await (async () => { const app = makeApp(); app.fetch.on("GET /services/control", control({ owner: true })); return app; })());
  await flush();
  assert.ok(make());
  b.unmount();
  const locked = makeApp();
  locked.fetch.on("GET /services/control", control());
  renderApp(<TokenPanel />, locked);
  await flush();
  assert.equal(screen.queryByRole("group", { name: "Unlock another browser" }), null);
});

// @spec DASH-SHELL-UNL-014
test("the countdown is the link's life by the server's clock, so a page clock that is hours off changes nothing", async () => {
  const user = userEvent.setup();
  // The server's clock is three hours ahead of the page's: by the page's clock alone the link would last 3 h 10 min.
  const ahead = await open({ serverSkewMs: 3 * 3_600_000 });
  await user.click(make());
  assert.match(part().textContent!, /Stops working in 10:00/);
  act(() => ahead.clock.tick(600_000));
  assert.match(part().textContent!, /This link has expired/);
});

// @spec DASH-SHELL-UNL-014
test("a page clock ahead of the server's does not show a fresh link as expired", async () => {
  const user = userEvent.setup();
  await open({ serverSkewMs: -3 * 3_600_000 });
  await user.click(make());
  assert.match(part().textContent!, /Stops working in 10:00/);
  assert.equal(field().value, LINK);
});

// @spec DASH-SHELL-UNL-014
test("an answer without a readable Date header is counted from the page's clock at its arrival", async () => {
  const user = userEvent.setup();
  const app = await open({ date: false, lifeMs: 90_000 });
  await user.click(make());
  assert.match(part().textContent!, /Stops working in 1:30/);
  act(() => app.clock.tick(89_000));
  assert.match(part().textContent!, /Stops working in 0:01/);
});

// @spec DASH-SHELL-UNL-014
test("when the time has passed the link is replaced by This link has expired and a control that makes another", async () => {
  const user = userEvent.setup();
  const app = await open({ lifeMs: 5_000 });
  await user.click(make());
  assert.equal(field().value, LINK);
  act(() => app.clock.tick(5_000));
  assert.equal(within(part()).queryByLabelText("Unlock link"), null, "the link is gone");
  assert.ok(!part().innerHTML.includes(NONCE), "nothing of the link stays in the panel");
  assert.match(part().textContent!, /This link has expired/);
  await user.click(within(part()).getByRole("button", { name: "Make another link" }));
  assert.equal(app.fetch.callsTo("POST /unlock/link").length, 2);
  assert.equal(field().value, LINK);
});

// @spec DASH-SHELL-UNL-014
test("the link lives only in the open panel: never in storage, the address bar or the console, and not after the panel closes", async () => {
  for (const k of Object.keys(orig) as (keyof typeof orig)[]) console[k] = (...a: unknown[]) => { consoleCalls.push(a); };
  const user = userEvent.setup();
  const app = makeApp();
  app.fetch.on("GET /services/control", control({ unlocked: true, owner: false }));
  app.fetch.on("POST /unlock/link", { json: { ok: true, url: LINK, expiresAt: app.clock.now + 600_000 } });
  const before = window.location.href;
  const r = renderApp(<TokenPanel />, app);
  await flush();
  await user.click(make());
  assert.equal(field().value, LINK);
  const stored = (s: Storage) => Array.from({ length: s.length }, (_, i) => `${s.key(i)}=${s.getItem(s.key(i)!)}`).join("\n");
  assert.ok(!stored(app.local).includes(NONCE) && !stored(app.session).includes(NONCE), "not in storage");
  assert.equal(window.location.href, before, "the address bar is unchanged");
  assert.ok(!JSON.stringify(consoleCalls).includes(NONCE), "not in the console");
  r.unmount();
  assert.ok(!document.body.innerHTML.includes(NONCE), "gone with the panel");
  assert.equal(app.clock.pending, 0, "the countdown's timer is cleared");
  renderApp(<TokenPanel />, app);
  await flush();
  assert.equal(within(part()).queryByLabelText("Unlock link"), null, "a panel opened again starts with no link");
});

// @spec DASH-SHELL-UNL-014
test("a refused request shows the failure beside the control and no link", async () => {
  const user = userEvent.setup();
  const app = makeApp();
  app.fetch.on("GET /services/control", control({ owner: true }));
  app.fetch.on("POST /unlock/link", { status: 409, json: { ok: false, detail: "no link can be made now" } });
  renderApp(<TokenPanel />, app);
  await flush();
  await user.click(make());
  assert.match(part().textContent!, /no link can be made now/);
  assert.equal(within(part()).queryByLabelText("Unlock link"), null);
});
