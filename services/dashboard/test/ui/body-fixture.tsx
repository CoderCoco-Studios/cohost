// The Body page tests' shell: the whole app at a hash, its feed open, every unit up and the bus connected.
import "./helpers/dom";
import assert from "node:assert/strict";
import { act, makeApp, renderApp, screen, within, type TestApp } from "./helpers/render";
import { App } from "../../ui/src/app/App";

export const UNITS = ["eyes", "ears", "voice", "mouth", "avatar", "chat", "connector-discord", "cortex", "tools", "salience", "affect", "memory"];

export const settle = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });

/** Renders the app at `hash` with the routes every Body page reads answered; `setup` adds or replaces answers before the render. */
export function boot(hash = "#body", setup: (app: TestApp) => void = () => {}, over: Parameters<typeof makeApp>[0] = {}) {
  location.hash = hash;
  const app = makeApp(over);
  app.fetch.on("GET /services/control", { json: { runtime: "compose", advanced: false, unlocked: false, owner: false } });
  app.fetch.on("POST /control", { status: 204 });
  app.fetch.on("GET /viewers", { json: { viewers: [{ key: "1", display: "Ada" }, { key: "2", display: "Bo" }] } });
  app.fetch.on("GET /config/brain.working_memory_events", { json: { section: "brain.working_memory_events", etag: "e", keys: { working_memory_events: { value: 24 } } } });
  setup(app);
  document.head.innerHTML = `<meta name="cohost-name" content="Coco">`;
  const r = renderApp(<App />, app);
  act(() => {
    app.socket().open();
    services(app, {});
    app.socket().message({ type: "stack", state: "up", docker: { ok: true }, bus: "connected", action: null, last: null, services: [] });
  });
  return { ...r, app };
}

/** Sends a `services` snapshot: every unit up unless `over` gives its state or heartbeat detail. */
export function services(app: TestApp, over: Record<string, { state?: string; detail?: string }>): void {
  app.socket().message({
    type: "services",
    services: UNITS.map((service) => ({ service, state: over[service]?.state ?? "up", restarts: 0, heartbeat: { service, ...(over[service]?.detail ? { detail: over[service]!.detail } : {}) } })),
  });
}

let seq = 0;
export const frame = (app: TestApp, type: string, data: Record<string, unknown> = {}, extra: Record<string, unknown> = {}) =>
  act(() => { app.socket().message({ id: `${++seq}-0`, type, ts: app.clock.now, source: "t", data, ...extra }); });

export const go = (hash: string) => act(() => { location.hash = hash; window.dispatchEvent(new HashChangeEvent("hashchange")); });

export const figure = () => { const f = document.querySelector<HTMLElement>("[data-region=figure]"); assert.ok(f, "the figure is on the page"); return f; };
export const strip = () => { const s = document.querySelector<HTMLElement>("[data-region=status-strip]"); assert.ok(s, "the status strip is on the page"); return s; };
export const feed = () => screen.getByRole("log", { name: "Bus activity" });
export const rows = () => within(feed()).queryAllByRole("article");
/** A lab section, by its heading. */
export const section = (name: string | RegExp) => screen.getByRole("region", { name });
/** Whether `a` comes before `b` in the document. */
export const before = (a: Node, b: Node) => (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;

/** Asserts the open lab is `name`'s: the page's `<h1>` is the part's name. */
export function inLab(name: string): void {
  assert.equal(screen.getByRole("heading", { level: 1 }).textContent, name, `the ${name} lab is open`);
}
