// The Emotion map card's model (expressionsModel.ts): the draft of a document round-trips whatever its names, and gesture names
// are compared as they are saved.
import { test } from "node:test";
import assert from "node:assert/strict";
import { docOf, draftOf, sameDoc, gestureField, gestureRow, setValue, validateDraft, withBlock, type ExprDoc } from "../../ui/src/screens/settings/expressionsModel";

// @spec DASH-SET-038, DASH-SET-040
test("a block or key named __proto__ round-trips through the draft and survives an edit", () => {
  const text = '{"__proto__":{"happy":"x","__proto__":"y"},"vmc":{}}';
  const doc = JSON.parse(text) as ExprDoc;
  assert.equal(JSON.stringify(docOf(draftOf(doc))), text);
  const edited = setValue(setValue(draftOf(doc), "browser", "__proto__", "z"), "__proto__", "sad", "s");
  assert.equal(JSON.stringify(docOf(edited)), '{"__proto__":{"happy":"x","__proto__":"y","sad":"s"},"vmc":{},"browser":{"__proto__":"z"}}');
  assert.equal(Object.getPrototypeOf({}).happy, undefined, "nothing reached Object.prototype");
});

// @spec DASH-SET-039
test("a row the owner added is judged and saved trimmed: a name that differs only by spaces is a repeat", () => {
  const a = gestureRow("wave", "Anim Wave");
  const b = gestureRow(" wave ", "Anim Wave 2", true); // a row the owner added, judged as it would be saved
  const d = withBlock(draftOf({}), "vmc", (blk) => ({ ...blk, gestures: [a, b] }));
  const errors = validateDraft(d);
  assert.equal(errors[gestureField("vmc", a.id)], undefined);
  assert.match(errors[gestureField("vmc", b.id)] ?? "", /already used/);
  const one = withBlock(draftOf({}), "vmc", (blk) => ({ ...blk, gestures: [gestureRow("  nod ", "Nod", true)] }));
  assert.equal(JSON.stringify(docOf(one)), '{"vmc":{"gestures":{"nod":"Nod"}}}');
});

// @spec DASH-SET-039, DASH-SET-040
test("a stored gesture name with spaces loads as not edited and round-trips unchanged; only a row the owner touched is trimmed", () => {
  const doc = { vmc: { happy: "Joy", gestures: { " wave": "Anim Wave", "nod ": "Nod" } } } as ExprDoc;
  const d = draftOf(doc);
  assert.equal(sameDoc(docOf(d), doc), true, "not edited on load");
  assert.equal(JSON.stringify(docOf(d)), JSON.stringify(doc));
  const touched = withBlock(d, "vmc", (blk) => ({ ...blk, gestures: blk.gestures.map((g) => (g.name === "nod " ? { ...g, name: "nod  ", touched: true } : g)) }));
  assert.equal(JSON.stringify(docOf(touched)), JSON.stringify({ vmc: { happy: "Joy", gestures: { " wave": "Anim Wave", nod: "Nod" } } }));
});

// @spec DASH-SET-039
test("stored gesture rows the schema accepts load without issues and do not block a save of another edit: a repeat by spaces, an empty name", () => {
  for (const gestures of [{ wave: "A", " wave": "B" }, { "": "Blank", nod: "Nod" }]) {
    const doc = { vmc: { happy: "Joy", gestures } } as ExprDoc;
    const d = draftOf(doc);
    assert.deepEqual(validateDraft(d), {}, JSON.stringify(gestures));
    const edited = setValue(d, "vmc", "sad", "Sorrow");
    assert.deepEqual(validateDraft(edited), {}, "another edit leaves the map saveable");
    assert.equal(JSON.stringify((docOf(edited).vmc as { gestures: unknown }).gestures), JSON.stringify(gestures), "the stored rows round-trip");
  }
  // Once the owner touches such a row it is judged as it would be saved.
  const d = draftOf({ vmc: { gestures: { wave: "A", " wave": "B" } } } as ExprDoc);
  const touched = withBlock(d, "vmc", (blk) => ({ ...blk, gestures: blk.gestures.map((g) => (g.name === " wave" ? { ...g, touched: true } : g)) }));
  const row = touched.blocks.vmc!.gestures.find((g) => g.name === " wave")!;
  assert.match(validateDraft(touched)[gestureField("vmc", row.id)] ?? "", /already used/);
});
