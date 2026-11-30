import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { formatHash, parseHash, type Route } from "../../ui/src/app/routes";

// @spec DASH-SHELL-NAV-001
test("the four views and a settings section are read from the hash", () => {
  assert.deepEqual(parseHash("#body"), { view: "body" });
  assert.deepEqual(parseHash("#services"), { view: "services" });
  assert.deepEqual(parseHash("#viewers"), { view: "viewers" });
  assert.deepEqual(parseHash("#settings"), { view: "settings" });
  assert.deepEqual(parseHash("#settings/brain.salience"), { view: "settings", section: "brain.salience" });
  assert.deepEqual(parseHash("#settings/personality"), { view: "settings", section: "personality" });
});

// @spec DASH-SHELL-NAV-001
test("an empty or unknown hash opens the Body overview; a section on another view is ignored", () => {
  for (const h of ["", "#", "#nope", "#BODY", "#live", "#settingsx", "#/services", "#main"]) assert.deepEqual(parseHash(h), { view: "body" }, h);
  assert.deepEqual(parseHash("#services/anything"), { view: "services" });
  assert.deepEqual(parseHash("#settings/"), { view: "settings" });
});

// @spec DASH-SHELL-NAV-001, DASH-BODY-004
test("an organ hash and a lobe hash open that part's lab", () => {
  for (const organ of ["eyes", "ears", "mouth", "spine", "nerves", "brain"] as const) assert.deepEqual(parseHash(`#body/${organ}`), { view: "body", part: organ }, organ);
  for (const lobe of ["thinking", "attention", "mood", "persona", "short-term-memory", "long-term-memory"] as const) {
    assert.deepEqual(parseHash(`#body/brain/${lobe}`), { view: "body", part: lobe }, lobe);
  }
});

// @spec DASH-SHELL-NAV-001
test("an unknown part under #body/ opens the overview; a lobe is only found under brain/", () => {
  for (const h of ["#body/face", "#body/", "#body/mood", "#body/thinking", "#body/brain/face", "#body/brain/hub", "#body/eyes/extra", "#body/brain/mood/extra", "#body/EYES"]) {
    assert.deepEqual(parseHash(h), { view: "body" }, h);
  }
});

// @spec DASH-SHELL-NAV-001
test("#viewers?q=<text> opens Viewers with the URL-decoded search text; an empty q is no search", () => {
  assert.deepEqual(parseHash("#viewers?q=ada"), { view: "viewers", q: "ada" });
  assert.deepEqual(parseHash("#viewers?q=ada%20lovelace"), { view: "viewers", q: "ada lovelace" });
  assert.deepEqual(parseHash("#viewers?q=%C3%A9mile"), { view: "viewers", q: "émile" });
  assert.deepEqual(parseHash("#viewers?q="), { view: "viewers" });
  assert.equal(parseHash("#viewers?q=%E0%A4%A").view, "viewers", "a malformed escape still opens Viewers");
});

// @spec DASH-SHELL-NAV-001
test("a section and a search are decoded, and formatting is the inverse", () => {
  assert.deepEqual(parseHash("#settings/mouth.outputs%2Ehttp"), { view: "settings", section: "mouth.outputs.http" });
  assert.equal(parseHash("#settings/%E0%A4%A").view, "settings");
  const routes: Route[] = [
    { view: "body" }, { view: "body", part: "eyes" }, { view: "body", part: "brain" }, { view: "body", part: "short-term-memory" },
    { view: "viewers" }, { view: "viewers", q: "ada lovelace" }, { view: "settings", section: "brain.salience" },
  ];
  for (const r of routes) assert.deepEqual(parseHash(formatHash(r)), r);
  assert.equal(formatHash({ view: "settings", section: "a b" }), "#settings/a%20b");
  assert.equal(formatHash({ view: "body", part: "mood" }), "#body/brain/mood");
  assert.equal(formatHash({ view: "body", part: "nerves" }), "#body/nerves");
  assert.equal(formatHash({ view: "viewers", q: "a b" }), "#viewers?q=a%20b");
});

// @spec DASH-SHELL-NAV-001, DASH-BODY-UI-078
test("#body/spine?unit=<unit>&type=<type> opens the Spine lab with that unit and type, and formats back to the same hash", () => {
  const r = parseHash("#body/spine?unit=salience&type=chat.message");
  assert.deepEqual(r, { view: "body", part: "spine", unit: "salience", type: "chat.message" });
  assert.equal(formatHash(r), "#body/spine?unit=salience&type=chat.message");
  assert.deepEqual(parseHash("#body/spine?unit=salience"), { view: "body", part: "spine", unit: "salience" });
  assert.deepEqual(parseHash("#body/eyes?unit=salience&type=chat.message"), { view: "body", part: "eyes" }, "only the Spine lab takes a unit and type");
});

// @spec DASH-SHELL-NAV-001
test("an empty, blank or malformed Spine query opens the Spine lab with no unit or type", () => {
  for (const h of ["#body/spine?", "#body/spine?unit=&type=", "#body/spine?%%%", "#body/spine?unit", "#body/spine?foo=bar"]) assert.deepEqual(parseHash(h), { view: "body", part: "spine" }, h);
  assert.equal(formatHash({ view: "body", part: "spine" }), "#body/spine");
});
