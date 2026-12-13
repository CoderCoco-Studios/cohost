import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { act, FakeTerminal, makeApp, renderApp, screen, userEvent, waitFor, within } from "./helpers/render";
import { App } from "../../ui/src/app/App";
import { UNITS, stackMsg } from "./services-fixtures";
import type { StackSnapshot } from "../../ui/src/state/types";
import type { RuntimeDeps } from "../../ui/src/state/runtime";

/** The operator shell at `hash`, its socket open; the control and manifest reads answered. */
async function boot(over: Partial<RuntimeDeps> = {}, hash = "#body") {
  location.hash = hash;
  const app = makeApp(over);
  app.fetch.on("GET /services/control", { json: { runtime: "compose", advanced: false, unlocked: false, owner: false } });
  app.fetch.on("GET /services/manifest", { json: { units: UNITS } });
  const r = renderApp(<App sink={false} />, app);
  act(() => { app.socket().open(); });
  await act(async () => { await new Promise((res) => setTimeout(res, 0)); });
  return { ...r, app };
}
type App = Awaited<ReturnType<typeof boot>>["app"];
const raw = (app: App, frame: Record<string, unknown>) => act(() => { app.socket().message(frame); });
/** A `stack-progress` record after the `stack` message the server sends with it. */
const push = (app: App, over: Record<string, unknown> = {}) => act(() => {
  const rec = { type: "stack-progress", kind: "launch", startedAt: 1, running: true, rows: [], logLines: 0, ...over };
  const action = rec.running ? { kind: rec.kind, phase: "compose-build", startedAt: rec.startedAt } as StackSnapshot["action"] : null;
  app.socket().message({ type: "stack", ...stackMsg({ state: action ? "starting" : "up", action }) });
  app.socket().message(rec);
});
const log = (run: number, seq: number, data: string, reset?: true) => ({ type: "stack-log", run, seq, data, ...(reset ? { reset } : {}) });
const dialog = () => screen.getByRole("dialog") as HTMLDialogElement;
/** Opens the build log disclosure of the open dialog and returns it. */
const openLog = (): HTMLDetailsElement => {
  const d = dialog().querySelector("details")!;
  act(() => { d.open = true; d.dispatchEvent(new Event("toggle")); });
  return d;
};
const flush = () => act(async () => { for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0)); });
const LOCKED = "Unlock the dashboard to copy, download or read the log as text.";

// @spec DASH-HOST-UI-072
test("one terminal: a reset snapshot resets it and is written, then only the next delta of the same run, fed while the dialog is closed", async () => {
  const { app } = await boot();
  assert.equal(screen.queryByRole("dialog"), null);
  raw(app, log(1, 0, "SNAP", true));
  raw(app, log(1, 1, "a"));
  raw(app, log(1, 3, "gap")); // not one more than the last written
  raw(app, log(1, 2, "b"));
  raw(app, log(1, 2, "dup"));
  raw(app, log(9, 3, "other run"));
  raw(app, log(2, 5, "SNAP2", true));
  raw(app, log(1, 3, "old run"));
  raw(app, log(2, 6, "c"));
  raw(app, { type: "stack-log", run: 2, seq: 7 }); // no data: not a stack-log the page can write
  assert.equal(FakeTerminal.instances.length, 1, "one terminal for the page");
  const t = FakeTerminal.instances[0]!;
  assert.deepEqual(t.ops.filter((o) => o === "reset" || o.startsWith("write:")), ["reset", "write:SNAP", "write:a", "write:b", "reset", "write:SNAP2", "write:c"]);
});

// @spec DASH-HOST-UI-072
test("the terminal is opened once on an element of its own, which the pane keeps across closing and reopening the dialog", async () => {
  const { app } = await boot({}, "#services");
  await screen.findByRole("heading", { level: 1, name: "Services" });
  raw(app, log(1, 0, "", true));
  push(app);
  const t = FakeTerminal.instances[0]!;
  const el = t.opened[0]!;
  assert.ok(dialog().querySelector(".launch-term")!.contains(el));
  raw(app, log(1, 1, "x"));
  push(app, { running: false, ok: true, finishedAt: 2 });
  await userEvent.setup().click(within(dialog()).getAllByRole("button", { name: "Close" })[0]!);
  assert.equal(screen.queryByRole("dialog"), null);
  raw(app, log(1, 2, "y"));
  await userEvent.setup().click(screen.getByRole("button", { name: "Last launch: details" }));
  assert.equal(t.opened.length, 1, "not opened again");
  assert.ok(dialog().querySelector(".launch-term")!.contains(el), "the same element, attached again");
  assert.equal(t.written, "xy", "nothing replayed");
});

/** Boots, feeds a record and opens its disclosure; `/stack/log` answered by `reply`. */
async function withLog(reply: Parameters<App["fetch"]["on"]>[1], over: Record<string, unknown> = {}) {
  const b = await boot();
  b.app.fetch.on("GET /stack/log", reply);
  raw(b.app, log(1, 0, "SNAP", true));
  push(b.app, over);
  const details = openLog();
  return { ...b, details, term: FakeTerminal.instances[0]! };
}

// @spec DASH-HOST-UI-073
test("Copy fetches GET /stack/log with the held token and writes its text to the clipboard, then says Copied", async () => {
  const copied: string[] = [];
  const { app, details } = await withLog({ text: "line 1\nline 2\n" });
  app.rt.access.setToken("control", "tok", "tab");
  const user = userEvent.setup(); // after setup: user-event puts a clipboard stub of its own on navigator
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => { copied.push(t); } } });
  await user.click(within(details).getByRole("button", { name: "Copy" }));
  await waitFor(() => assert.deepEqual(copied, ["line 1\nline 2\n"]));
  assert.equal(app.fetch.callsTo("GET /stack/log")[0]!.headers.authorization, "Bearer tok");
  await waitFor(() => assert.match(details.textContent ?? "", /Copied/));
});

// @spec DASH-HOST-UI-073
test("Copy without a held token relies on the session cookie, and shows the failure's reason beside the button", async () => {
  const { app, details } = await withLog({ text: "x\n" });
  const user = userEvent.setup();
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async () => { throw new Error("clipboard denied"); } } });
  await user.click(within(details).getByRole("button", { name: "Copy" }));
  await waitFor(() => assert.match(details.textContent ?? "", /clipboard denied/));
  assert.equal(app.fetch.callsTo("GET /stack/log")[0]!.headers.authorization, undefined);
  app.fetch.on("GET /stack/log", { status: 404, text: "no build log" });
  await user.click(within(details).getByRole("button", { name: "Copy" }));
  await waitFor(() => assert.match(details.textContent ?? "", /no build log/));
});

// @spec DASH-HOST-UI-074
test("Download .log saves the answer under its content-disposition name through an object URL it revokes, else cohost-<kind>-<startedAt>.log", async () => {
  const made: Blob[] = [], revoked: string[] = [], saved: { href: string; download: string }[] = [];
  // The own descriptors to put back; an inherited one (undefined here) is restored by deleting the stub.
  const orig = [[URL, "createObjectURL"], [URL, "revokeObjectURL"], [HTMLAnchorElement.prototype, "click"]].map(([o, k]) => [o, k, Object.getOwnPropertyDescriptor(o, k as string)] as const);
  URL.createObjectURL = (b: Blob) => { made.push(b); return `blob:${made.length}`; };
  URL.revokeObjectURL = (u: string) => { revoked.push(u); };
  HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement) { saved.push({ href: this.href, download: this.download }); };
  try {
    const { app, details } = await withLog({ text: "the log\n", headers: { "content-disposition": 'attachment; filename="cohost-launch-1.log"' } });
    const user = userEvent.setup();
    await user.click(within(details).getByRole("button", { name: "Download .log" }));
    await waitFor(() => assert.deepEqual(revoked, ["blob:1"]));
    assert.deepEqual(saved, [{ href: "blob:1", download: "cohost-launch-1.log" }]);
    assert.equal(await made[0]!.text(), "the log\n");
    app.fetch.on("GET /stack/log", { text: "again\n" });
    await user.click(within(details).getByRole("button", { name: "Download .log" }));
    await waitFor(() => assert.equal(revoked.length, 2));
    assert.equal(saved[1]!.download, "cohost-launch-1.log", "no header: named by the record");
    app.fetch.fail("GET /stack/log");
    await user.click(within(details).getByRole("button", { name: "Download .log" }));
    await waitFor(() => assert.match(details.textContent ?? "", /network error/));
  } finally {
    for (const [o, k, d] of orig) { if (d) Object.defineProperty(o, k as string, d); else Reflect.deleteProperty(o as object, k as string); }
  }
});

// @spec DASH-HOST-UI-074
test("Download .log with a content-disposition name that is not valid percent-encoding saves under that name as written", async () => {
  const revoked: string[] = [], saved: string[] = [];
  const orig = [[URL, "createObjectURL"], [URL, "revokeObjectURL"], [HTMLAnchorElement.prototype, "click"]].map(([o, k]) => [o, k, Object.getOwnPropertyDescriptor(o, k as string)] as const);
  URL.createObjectURL = () => "blob:1";
  URL.revokeObjectURL = (u: string) => { revoked.push(u); };
  HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement) { saved.push(this.download); };
  try {
    const { details } = await withLog({ text: "x\n", headers: { "content-disposition": "attachment; filename*=UTF-8''bad%ZZname.log" } });
    await userEvent.setup().click(within(details).getByRole("button", { name: "Download .log" }));
    await waitFor(() => assert.deepEqual(revoked, ["blob:1"]));
    assert.deepEqual(saved, ["bad%ZZname.log"]);
  } finally {
    for (const [o, k, d] of orig) { if (d) Object.defineProperty(o, k as string, d); else Reflect.deleteProperty(o as object, k as string); }
  }
});

// @spec DASH-HOST-UI-075
test("Text view is a pressed toggle showing the plain log in a focusable preformatted region at its last line, in place of the terminal", async () => {
  const { details } = await withLog({ text: "one\ntwo\n" });
  const toggle = within(details).getByRole("button", { name: "Text view" });
  assert.equal(toggle.getAttribute("aria-pressed"), "false");
  const term = details.querySelector<HTMLElement>(".launch-term")!;
  assert.equal(term.hidden, false);
  Object.defineProperty(HTMLPreElement.prototype, "scrollHeight", { configurable: true, get: () => 4000 });
  try {
    await userEvent.setup().click(toggle);
    const pre = await waitFor(() => { const p = details.querySelector<HTMLPreElement>("pre.launch-text"); assert.ok(p && p.textContent === "one\ntwo\n"); return p; });
    assert.equal(toggle.getAttribute("aria-pressed"), "true");
    assert.equal(pre.getAttribute("tabindex"), "0");
    assert.ok(pre.getAttribute("aria-label"));
    assert.equal(pre.scrollTop, 4000, "shows the last line");
    assert.equal(term.hidden, true, "in place of the terminal");
    await userEvent.setup().click(toggle);
    assert.equal(toggle.getAttribute("aria-pressed"), "false");
    assert.equal(term.hidden, false, "the terminal is shown again");
    assert.equal(details.querySelector("pre.launch-text"), null);
  } finally { delete (HTMLPreElement.prototype as { scrollHeight?: number }).scrollHeight; }
});

// @spec DASH-HOST-UI-076
test("a 401 for Copy, Download .log or Text view shows the unlock message there, opens no dialog and leaves the terminal shown and unchanged", async () => {
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async () => {} } });
  const { app, details, term } = await withLog({ status: 401, text: "unauthorized" });
  app.rt.access.setToken("control", "stale", "tab");
  const before = [...term.ops];
  const user = userEvent.setup();
  for (const name of ["Copy", "Download .log", "Text view"]) {
    await user.click(within(details).getByRole("button", { name }));
    await flush();
    const status = details.querySelector(`[data-outcome="${name}"]`)!;
    assert.equal(status.textContent, LOCKED, name);
    assert.equal(screen.getAllByRole("dialog").length, 1, `${name}: no dialog over the launch dialog`);
    assert.equal(details.querySelector<HTMLElement>(".launch-term")!.hidden, false, `${name}: the terminal stays shown`);
  }
  assert.equal(within(details).getByRole("button", { name: "Text view" }).getAttribute("aria-pressed"), "false");
  assert.equal(app.rt.access.getToken("control"), "stale", "the held token is not cleared");
  assert.deepEqual(term.ops, before, "the terminal is unchanged");
});

// @spec DASH-HOST-UI-077
test("Text view fetches when pressed and once when the record stops running", async () => {
  const { app, details } = await withLog({ text: "one\n" });
  await userEvent.setup().click(within(details).getByRole("button", { name: "Text view" }));
  await waitFor(() => assert.equal(app.fetch.callsTo("GET /stack/log").length, 1));
  app.fetch.on("GET /stack/log", { text: "one\nFINISHED 1.0s\n" });
  push(app, { running: false, ok: true, finishedAt: 2, logLines: 2 });
  await waitFor(() => assert.equal(app.fetch.callsTo("GET /stack/log").length, 2));
  await waitFor(() => assert.equal(details.querySelector("pre.launch-text")!.textContent, "one\nFINISHED 1.0s\n"));
  push(app, { running: false, ok: true, finishedAt: 2, logLines: 2 });
  await flush();
  assert.equal(app.fetch.callsTo("GET /stack/log").length, 2, "once");
});

// @spec DASH-HOST-UI-077
test("while the record runs, a growth of logLines schedules one fetch 2 s after the previous fetch started, covering later growth; at once when that has passed", async () => {
  const { app, details } = await withLog({ text: "one\n" }, { logLines: 1 });
  const calls = () => app.fetch.callsTo("GET /stack/log").length;
  await userEvent.setup().click(within(details).getByRole("button", { name: "Text view" }));
  await waitFor(() => assert.equal(calls(), 1));
  act(() => { app.clock.tick(500); });
  push(app, { logLines: 2 });
  act(() => { app.clock.tick(500); });
  push(app, { logLines: 3 }); // inside the window: covered by the scheduled fetch, its timer not restarted
  act(() => { app.clock.tick(900); });
  await flush();
  assert.equal(calls(), 1, "not before 2 s after the previous fetch");
  act(() => { app.clock.tick(100); });
  await waitFor(() => assert.equal(calls(), 2, "2 s after the previous fetch"));
  push(app, { logLines: 3 }); // no growth: nothing scheduled
  act(() => { app.clock.tick(5000); });
  await flush();
  assert.equal(calls(), 2);
  push(app, { logLines: 4 }); // more than 2 s since the previous fetch: at once
  await waitFor(() => assert.equal(calls(), 3));
  act(() => { app.clock.tick(1000); });
  push(app, { logLines: 5 });
  push(app, { running: false, ok: true, finishedAt: 2, logLines: 6 }); // the stop fetch covers the pending growth
  await waitFor(() => assert.equal(calls(), 4));
  act(() => { app.clock.tick(5000); });
  await flush();
  assert.equal(calls(), 4, "no growth fetch after the record stopped");
});

// @spec DASH-HOST-UI-077
test("an older Text view fetch answered after a newer one does not replace the newer text", async () => {
  let answerFirst: (a: { text: string }) => void = () => {};
  const { app, details } = await withLog(() => new Promise<{ text: string }>((r) => { answerFirst = r; }));
  await userEvent.setup().click(within(details).getByRole("button", { name: "Text view" }));
  await waitFor(() => assert.equal(app.fetch.callsTo("GET /stack/log").length, 1));
  app.fetch.on("GET /stack/log", { text: "new\n" });
  push(app, { running: false, ok: true, finishedAt: 2, logLines: 1 });
  await waitFor(() => assert.equal(details.querySelector("pre.launch-text")!.textContent, "new\n"));
  answerFirst({ text: "old\n" });
  await flush();
  assert.equal(details.querySelector("pre.launch-text")!.textContent, "new\n");
});

const TERM_KEYS: [string, string][] = [
  ["--term-bg", "background"], ["--term-fg", "foreground"], ["--term-cursor", "cursor"], ["--term-selection", "selectionBackground"],
  ["--term-black", "black"], ["--term-red", "red"], ["--term-green", "green"], ["--term-yellow", "yellow"],
  ["--term-blue", "blue"], ["--term-magenta", "magenta"], ["--term-cyan", "cyan"], ["--term-white", "white"],
  ["--term-bright-black", "brightBlack"], ["--term-bright-red", "brightRed"], ["--term-bright-green", "brightGreen"], ["--term-bright-yellow", "brightYellow"],
  ["--term-bright-blue", "brightBlue"], ["--term-bright-magenta", "brightMagenta"], ["--term-bright-cyan", "brightCyan"], ["--term-bright-white", "brightWhite"],
];
/** The theme the terminal should get from `<html>`'s computed tokens now. */
const expected = (): Record<string, string> => {
  const cs = getComputedStyle(document.documentElement);
  return Object.fromEntries(TERM_KEYS.map(([token, key]) => [key, cs.getPropertyValue(token).trim()]));
};

// @spec DASH-SHELL-THEME-008
test("the terminal's theme is read from <html>'s tokens when it is made and again when data-theme or prefers-color-scheme changes", async () => {
  const style = document.createElement("style");
  style.textContent = readFileSync(new URL("../../ui/src/styles/tokens.css", import.meta.url), "utf8");
  document.head.append(style);
  const mql = Object.assign(new EventTarget(), { matches: false, media: "(prefers-color-scheme: dark)", onchange: null, addListener() {}, removeListener() {} });
  const origMatch = window.matchMedia;
  window.matchMedia = ((q: string) => (q === "(prefers-color-scheme: dark)" ? mql : origMatch.call(window, q))) as typeof window.matchMedia;
  try {
    const { app } = await boot({ themeRoot: document.documentElement });
    raw(app, log(1, 0, "", true));
    const t = FakeTerminal.instances[0]!;
    const light = expected();
    assert.equal(Object.values(light).filter((v) => v !== "").length, 20, "every terminal token resolves");
    assert.deepEqual(t.options.theme, light, "made with the current theme");
    act(() => { app.rt.theme.set("dark"); });
    const dark = expected();
    assert.notDeepEqual(dark, light);
    await waitFor(() => assert.deepEqual(t.themes.at(-1), dark, "data-theme set"));
    act(() => { app.rt.theme.set("auto"); });
    await waitFor(() => assert.deepEqual(t.themes.at(-1), light, "data-theme removed"));
    const n = t.themes.length;
    act(() => { mql.dispatchEvent(new Event("change")); });
    assert.equal(t.themes.length, n + 1, "prefers-color-scheme changed");
  } finally { window.matchMedia = origMatch; style.remove(); delete document.documentElement.dataset.theme; }
});
