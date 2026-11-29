import { test } from "node:test";
import assert from "node:assert/strict";
import { EventPayloads } from "../src/index.js";

const control = EventPayloads.control;

// @spec BUS-EVT-004
test("control accepts set_routing with a routing map of enabled and gain_db (-40 to 12) per output, and rejects a malformed one", () => {
  assert.ok(control.safeParse({ cmd: "set_routing", target: "mouth", routing: { discord: { enabled: false, gain_db: -6 }, dryrun: { enabled: true } } }).success);
  assert.ok(control.safeParse({ cmd: "set_routing", routing: {} }).success);
  assert.ok(control.safeParse({ cmd: "mute" }).success, "routing stays optional");
  for (const routing of [{ discord: { enabled: "yes" } }, { discord: { gain_db: 13 } }, { discord: { gain_db: -41 } }, { discord: { gain_db: "x" } }, { discord: { volume: 1 } }, [], "x"]) {
    assert.equal(control.safeParse({ cmd: "set_routing", routing }).success, false, JSON.stringify(routing));
  }
});

// @spec BUS-EVT-062
test("control accepts an optional id that is a UUID version 4, in either case, keeps it unchanged, and rejects any other id", () => {
  const id = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
  assert.deepEqual(control.parse({ cmd: "say", text: "hi", id }), { cmd: "say", text: "hi", id });
  assert.equal(control.parse({ cmd: "say", text: "hi", id: id.toUpperCase() }).id, id.toUpperCase(), "kept unchanged, never lower-cased");
  assert.equal("id" in control.parse({ cmd: "say", text: "hi" }), false, "absent when the publisher omitted it");
  for (const bad of [
    "1b4e28ba-2fa1-11d2-883f-0016d3cca427", // version 1
    "1b4e28ba-2fa1-41d2-c83f-0016d3cca427", // variant c
    "00000000-0000-0000-0000-000000000000",
    "{1b4e28ba-2fa1-41d2-883f-0016d3cca427}",
    "1b4e28ba2fa141d2883f0016d3cca427",
    "",
    "line-1",
    42,
    null,
  ]) {
    assert.equal(control.safeParse({ cmd: "say", text: "hi", id: bad }).success, false, JSON.stringify(bad));
  }
});
