import { test } from "node:test";
import assert from "node:assert/strict";
import { screen, within } from "./helpers/render";
import { mountServices, stackMsg, svc } from "./services-fixtures";
import type { StackSnapshot } from "../../ui/src/state/types";

const table = () => screen.getByRole("table", { name: "Services" });
const rowOf = (name: string) => within(table()).getByRole("row", { name: new RegExp(`^${name}\\b`) });
const cells = (name: string) => [...rowOf(name).querySelectorAll("td")].map((c) => c.textContent ?? "");
const names = () => within(table()).getAllByRole("row").slice(1).map((r) => r.querySelector("th")?.textContent);
type Derived = NonNullable<StackSnapshot["derived"]>;

const DERIVED: Derived = [
  { service: "eyes", on: false, reason: "vision.enabled is false" },
  { service: "ears", on: true },
  { service: "mouth", on: true },
  { service: "connector-discord", on: false, reason: "connections.discord.token is not set" },
  { service: "tts-pocket", on: false, reason: "voice.engine is kokoro, not pocket" },
  { service: "stt-nemotron", on: false, reason: "ears.stt_engine is whisper, not nemotron" },
  { service: "stt-kyutai", on: true },
];

// @spec DASH-HOST-UI-071, DASH-SHELL-THEME-004
test("an optional service derived off with no container reads Off, a stopped status, with the reason as its why, and keeps Start and Test", async () => {
  await mountServices({ services: [svc("chat"), svc("eyes", { state: "unknown", heartbeat: undefined, lastSeenAgeMs: undefined })], stack: stackMsg({ derived: DERIVED, services: [{ service: "chat", status: "running" }] }) });
  assert.match(cells("eyes")[0]!, /^Off$/);
  assert.ok(rowOf("eyes").querySelector(".st-stopped"), "a status of kind stopped");
  assert.equal(cells("eyes")[1], "vision.enabled is false");
  assert.doesNotMatch(rowOf("eyes").textContent ?? "", /has not been started|Unknown/);
  assert.ok(within(rowOf("eyes")).getByRole("button", { name: "Start eyes" }), "Start, its isolated start included, stays");
  assert.ok(within(rowOf("eyes")).getByRole("button", { name: "Test eyes" }));
});

// @spec DASH-HOST-UI-071, DASH-SHELL-UI-007, DASH-HOST-UI-018
test("an Off row needs no attention: it does not sort first, is not counted beside the nav item or the card, nor in n of m services healthy", async () => {
  await mountServices({ services: [svc("chat"), svc("eyes", { state: "down" }), svc("voice", { state: "down" })], stack: stackMsg({ derived: DERIVED.filter((d) => d.service === "eyes"), services: [{ service: "chat", status: "running" }] }) });
  assert.deepEqual(names(), ["voice", "chat", "eyes"], "the down voice first; the Off eyes keeps its place");
  assert.equal(rowOf("eyes").classList.contains("svc-attn"), false);
  assert.match(screen.getByRole("region", { name: "Services" }).textContent ?? "", /1 needs attention/);
  assert.ok(within(screen.getByRole("region", { name: "Stack" })).getByText("1 of 2 services healthy"));
});

// @spec DASH-HOST-UI-071
test("an optional service off but with a container, on, or without a derivation reads as before", async () => {
  const a = await mountServices({ services: [svc("eyes", { state: "down" })], stack: stackMsg({ derived: DERIVED, services: [{ service: "eyes", status: "exited" }] }) });
  assert.match(cells("eyes")[0]!, /^Down$/, "a container of it exists: Docker's view and the heartbeat decide");
  a.unmount();
  const b = await mountServices({ services: [svc("ears", { state: "down" })], stack: stackMsg({ derived: DERIVED }) });
  assert.match(cells("ears")[0]!, /^Down$/, "derived on");
  b.unmount();
  await mountServices({ services: [svc("eyes", { state: "down" })], stack: stackMsg({}) });
  assert.match(cells("eyes")[0]!, /^Down$/, "no derivation while the store cannot be read");
});

// @spec DASH-HOST-UI-071, DASH-HOST-UI-065
test("an engine server derived off with no container is an Off row of the Infrastructure group with the reason and no action", async () => {
  const units = [svc("chat"), svc("eyes", { state: "unknown" }), svc("connector-discord", { state: "unknown" })];
  await mountServices({ services: units, stack: stackMsg({ derived: DERIVED, services: [{ service: "redis", status: "running" }, { service: "stt-nemotron", status: "exited" }] }) });
  assert.deepEqual(names(), ["chat", "eyes", "connector-discord", "Infrastructure", "redis", "stt-nemotron", "tts-pocket"], "the Off engine server sorted by name among the containers");
  assert.match(cells("tts-pocket")[0]!, /^Off$/);
  assert.ok(rowOf("tts-pocket").querySelector(".st-stopped"));
  assert.equal(cells("tts-pocket")[1], "voice.engine is kokoro, not pocket");
  assert.equal(within(rowOf("tts-pocket")).queryByRole("button"), null, "no action");
  assert.match(cells("stt-nemotron")[0]!, /^exited$/, "a container exists: Docker's view");
});
