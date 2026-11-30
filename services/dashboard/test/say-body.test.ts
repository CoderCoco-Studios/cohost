// The say path's body checks on `POST /control` (design: The say path): a 400 with nothing published for a say without
// text, a say to another target, a preview that is not routed to the dashboard alone, or say-only members on another cmd.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { FakeBus, recordingLog } from "@cohost/testing";
import { HealthTracker } from "@cohost/control";
import { createDashboardHandler } from "../src/routes.js";
import { StackService } from "../src/stack.js";
import { AUTH, testControl } from "./control-fixture.js";
import { testStore } from "./store-fixture.js";

const bus = new FakeBus();
const tracker = new HealthTracker();
const rec = recordingLog();
const st = await testStore();
after(() => st.close());
const server = http.createServer(createDashboardHandler({
  bus, log: rec.log, cohostName: "Coco", voiceUrl: "http://127.0.0.1:1", store: st.store, root: st.root,
  services: () => tracker.snapshot(), stack: new StackService({ log: rec.log, bus: () => "connected" }), control: testControl(),
}));
await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
after(() => server.close());
const base = `http://127.0.0.1:${(server.address() as { port: number }).port}`;
/** A valid line id: a say needs one (DASH-SAY-002). */
const ID = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
const control = (body: unknown) => fetch(`${base}/control`, { method: "POST", headers: AUTH, body: JSON.stringify(body) });

/** Sends each body and expects 400 with nothing published. */
async function refused(bodies: unknown[]): Promise<void> {
  for (const body of bodies) {
    bus.clear();
    const r = await control(body);
    assert.equal(r.status, 400, JSON.stringify(body));
    assert.equal(bus.published.length, 0, `nothing published for ${JSON.stringify(body)}`);
  }
}

// @spec DASH-SAY-003
test("a say with no text, or a blank one, is a 400 and publishes nothing", async () => {
  await refused([{ cmd: "say", id: ID }, { cmd: "say", id: ID, text: "" }, { cmd: "say", id: ID, text: "   " }, { cmd: "say", id: ID, text: "\n\t " }, { cmd: "say", id: ID, text: null }]);
});

// @spec DASH-SAY-004
test("a say addressed to a target other than cortex is a 400; one to cortex or with no target is accepted", async () => {
  await refused([{ cmd: "say", id: ID, text: "hi", target: "voice" }, { cmd: "say", id: ID, text: "hi", target: "mouth" }, { cmd: "say", id: ID, text: "hi", target: "" }]);
  bus.clear();
  assert.ok((await control({ cmd: "say", id: ID, text: "hi", target: "cortex" })).ok);
  assert.ok((await control({ cmd: "say", id: ID, text: "hi" })).ok);
  assert.deepEqual(bus.of("control").map((c) => c.text), ["hi", "hi"]);
});

// @spec DASH-SAY-005
test("a preview not routed to the dashboard alone, or a dashboard route without preview, is a 400", async () => {
  await refused([
    { cmd: "say", id: ID, text: "hi", preview: true, route: ["discord"] },
    { cmd: "say", id: ID, text: "hi", preview: true, route: ["dashboard", "discord"] },
    { cmd: "say", id: ID, text: "hi", preview: true, route: [] },
    { cmd: "say", id: ID, text: "hi", route: ["dashboard"] },
    { cmd: "say", id: ID, text: "hi", preview: false, route: ["dashboard"] },
    { cmd: "mute", route: ["dashboard"] },
  ]);
});

// @spec DASH-SAY-007, DASH-SAY-024
test("a preview is published with its flag, routed to the dashboard alone, setting that route when the body has none", async () => {
  for (const body of [{ cmd: "say", id: ID, text: "hi", preview: true }, { cmd: "say", id: ID, text: "hi", preview: true, route: ["dashboard"] }]) {
    bus.clear();
    const r = await control({ ...body, voice: "am_adam", speed: 1.5 });
    assert.equal(r.status, 202, JSON.stringify(body));
    assert.deepEqual(await r.json(), { id: ID });
    assert.deepEqual(bus.of("control"), [{ cmd: "say", id: ID, text: "hi", route: ["dashboard"], voice: "am_adam", speed: 1.5, preview: true }]);
  }
  bus.clear();
  assert.equal((await control({ cmd: "say", id: ID, text: "hi", preview: false })).status, 500, "a preview that is not the literal true is a schema failure (DASH-SAY-009)");
  assert.equal(bus.published.length, 0);
});

// @spec DASH-SAY-006
test("voice, speed, preview or id on a cmd other than say is a 400", async () => {
  await refused([
    { cmd: "mute", voice: "af_heart" },
    { cmd: "unmute", speed: 1.2 },
    { cmd: "forget_context", preview: true },
    { cmd: "reload_personality", id: "1b4e28ba-2fa1-41d2-883f-0016d3cca427" },
    { cmd: "pause", voice: "x", speed: 2 },
  ]);
  bus.clear();
  assert.ok((await control({ cmd: "mute" })).ok, "the same cmd without them is accepted");
  assert.equal(bus.of("control").length, 1);
});

// @spec DASH-SAY-009, DASH-SRV-HTTP-004
test("what the event schema rejects stays a 500 failure with the error text, not a 400", async () => {
  bus.clear();
  const r = await control({ cmd: "shout", text: "hi" });
  assert.equal(r.status, 500);
  assert.ok((await r.text()).length > 0, "the error text is in the answer");
  assert.equal(bus.published.length, 0);
  const bad = await control({ cmd: "say", id: ID, text: "hi", route: "discord" });
  assert.equal(bad.status, 500, "a route that is not a list");
});

// @spec DASH-SAY-001
test("a say with a UUID version 4 id publishes the control with that id unchanged and answers 202 {id}", async () => {
  for (const id of [ID, ID.toUpperCase()]) {
    bus.clear();
    const r = await control({ cmd: "say", id, text: "hello", route: ["discord"] });
    assert.equal(r.status, 202);
    assert.deepEqual(await r.json(), { id });
    assert.deepEqual(bus.of("control"), [{ cmd: "say", id, text: "hello", route: ["discord"] }]);
  }
  bus.clear();
  assert.equal((await control({ cmd: "mute" })).status, 204, "every other cmd is still answered 204");
});

// @spec DASH-SAY-002
test("a say with no id, or an id that is not a UUID version 4, is a 400 and publishes nothing", async () => {
  await refused([
    { cmd: "say", text: "hi" },
    { cmd: "say", text: "hi", id: "" },
    { cmd: "say", text: "hi", id: "line-1" },
    { cmd: "say", text: "hi", id: "1b4e28ba-2fa1-11d2-883f-0016d3cca427" },
    { cmd: "say", text: "hi", id: "1b4e28ba-2fa1-41d2-c83f-0016d3cca427" },
    { cmd: "say", text: "hi", id: `{${ID}}` },
    { cmd: "say", text: "hi", id: 7 },
    { cmd: "say", text: "hi", id: null },
  ]);
});

// @spec DASH-SAY-008, DASH-SRV-HTTP-004
test("a say's voice and speed are published unchanged on the control; a blank voice or a speed outside 0.25 to 4 is a schema failure", async () => {
  bus.clear();
  const r = await control({ cmd: "say", id: ID, text: "hi", voice: "af_bella(2)+af_sky", speed: 0.25 });
  assert.equal(r.status, 202);
  assert.deepEqual(bus.of("control"), [{ cmd: "say", id: ID, text: "hi", voice: "af_bella(2)+af_sky", speed: 0.25 }]);
  bus.clear();
  assert.equal((await control({ cmd: "say", id: ID, text: "hi", speed: 4 })).status, 202);
  assert.deepEqual(bus.of("control"), [{ cmd: "say", id: ID, text: "hi", speed: 4 }]);
  for (const bad of [{ voice: "" }, { speed: 4.5 }, { speed: 0.2 }, { speed: "fast" }]) {
    bus.clear();
    const res = await control({ cmd: "say", id: ID, text: "hi", ...bad });
    assert.equal(res.status, 500, JSON.stringify(bad));
    assert.equal(bus.published.length, 0, `nothing published for ${JSON.stringify(bad)}`);
  }
});
