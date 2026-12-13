import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { GROUPS, SECTION_PATHS, applySection, parseYaml, readSection, sectionJsonSchema, sectionPresentation, sectionSecrets } from "@cohost/config";
import { screen, userEvent, within } from "./helpers/render";
import { boot, settle } from "./settings-helpers";

// The Not set choice of an optional enum against the real editor (packages/config/src/editor.ts) and the real schema.

const real = {
  groups: GROUPS,
  sections: SECTION_PATHS.map((path) => ({ path, ...sectionPresentation(path), services: ["voice"], schema: sectionJsonSchema(path), secrets: sectionSecrets(path) })),
};
const SECTION = "brain.salience";
const KEY = "module.llm.provider";
const voiceRows = () => document.querySelector<HTMLElement>('[data-key="lang_code"][data-section="voice"]')!;

type Tree = Record<string, unknown>;

/** `tree` with the section document at the dotted `path` replaced by `doc` (removed when `doc` is null), as the store writes it. */
function withSection(tree: Tree, path: string, doc: unknown): Tree {
  const next = structuredClone(tree);
  const segs = path.split(".");
  let node = next;
  for (const s of segs.slice(0, -1)) node = (node[s] ??= {}) as Tree;
  if (doc === null || doc === undefined) delete node[segs.at(-1)!];
  else node[segs.at(-1)!] = doc;
  return next;
}

/**
 * The stored settings in memory behind the real editor, seeded from the committed example: what `handleConfig` does for GET and
 * PUT of one section over the settings store, the revision as the etag.
 */
function realFile(SECTION: string) {
  const f = { tree: parseYaml(readFileSync(new URL("../../../../config/config.example.yaml", import.meta.url), "utf8")) as Tree, revision: 1, puts: [] as string[] };
  const get = () => ({ json: { section: SECTION, etag: String(f.revision), ...readSection(f.tree, SECTION, []) } });
  const put = (call: { body?: string }) => {
    const { etag, values, remove } = JSON.parse(call.body ?? "{}") as { etag: string; values: Record<string, unknown>; remove?: string[] };
    f.puts.push(call.body ?? "");
    if (etag !== String(f.revision)) return { status: 409, json: { ok: false, etag: String(f.revision) } };
    const r = applySection(f.tree, SECTION, values, remove ?? []);
    if (!r.ok) return { status: 400, json: { ok: false, issues: r.issues } };
    f.tree = withSection(f.tree, SECTION, r.doc);
    f.revision++;
    return { status: 200, json: { ok: true, etag: String(f.revision), restart: [], warnings: r.warnings } };
  };
  return { f, get, put };
}

const provider = () => document.querySelector<HTMLElement>(`[data-key="${KEY}"][data-section="${SECTION}"]`)!;
const saveBar = () => within(screen.getByRole("group", { name: "Save settings" }));

// @spec DASH-SET-004
test("Not set on an optional enum saves through the real editor and the key reads as not set afterwards", async () => {
  const { f, get, put } = realFile(SECTION);
  boot({ section: SECTION, schema: real, routes: { [`GET /config/${SECTION}`]: get, [`PUT /config/${SECTION}`]: put } });
  await screen.findByRole("heading", { level: 1 });
  await settle(3);
  const user = userEvent.setup();
  await user.type(within(document.querySelector<HTMLElement>(`[data-key="module.llm.model"][data-section="${SECTION}"]`)!).getByLabelText("Model override"), "llama3.2:3b");
  await user.click(within(provider()).getByRole("radio", { name: "ollama" }));
  await user.click(saveBar().getByRole("button", { name: "Save" }));
  await settle();
  assert.deepEqual(screen.queryAllByRole("alert").map((a) => a.textContent), [], "setting a provider saved");
  assert.equal(readSection(f.tree, SECTION, []).keys[KEY]?.value, "ollama");
  await user.click(within(provider()).getByRole("radio", { name: "Not set" }));
  await user.click(saveBar().getByRole("button", { name: "Save" }));
  await settle();
  const alert = screen.queryByRole("alert");
  assert.ok(alert === null, `Not set was refused: ${alert?.textContent}`);
  const held = readSection(f.tree, SECTION, []).keys[KEY]!;
  assert.equal(held.value, undefined, "the store no longer holds a provider for this key");
  assert.ok((within(provider()).getByRole("radio", { name: "Not set" }) as HTMLInputElement).checked, "the screen shows Not set");
  assert.ok(screen.getByText("0 edits in this section"));
});

// @spec DASH-SET-004
test("an optional enum with many choices (a select) offers Not set too, shows it while the key is unset, and clears the key through the real editor", async () => {
  const { f, get, put } = realFile("voice");
  boot({ section: "voice", schema: real, routes: { "GET /config/voice": get, "PUT /config/voice": put } });
  await screen.findByRole("heading", { level: 1 });
  await settle(3);
  const select = () => within(voiceRows()).getByRole("combobox") as HTMLSelectElement;
  assert.equal(select().selectedOptions[0]?.textContent, "Not set", "an unset key does not show the first choice as if it were chosen");
  const user = userEvent.setup();
  await user.selectOptions(select(), "a");
  await user.click(saveBar().getByRole("button", { name: "Save" }));
  await settle();
  assert.deepEqual(screen.queryAllByRole("alert").map((a) => a.textContent), []);
  assert.equal(readSection(f.tree, "voice", []).keys.lang_code?.value, "a");
  await user.selectOptions(select(), "");
  await user.click(saveBar().getByRole("button", { name: "Save" }));
  await settle();
  assert.deepEqual(screen.queryAllByRole("alert").map((a) => a.textContent), [], "Not set was accepted");
  assert.equal(readSection(f.tree, "voice", []).keys.lang_code?.value, undefined);
  assert.equal(select().selectedOptions[0]?.textContent, "Not set");
});

// @spec DASH-SET-004, DASH-SET-012
test("a Not set save whose answer was lost after it landed is confirmed by the re-read, which shows the key with no value", async () => {
  const { f, get, put } = realFile("voice");
  const b = boot({ section: "voice", schema: real, routes: { "GET /config/voice": get, "PUT /config/voice": put } });
  await screen.findByRole("heading", { level: 1 });
  await settle(3);
  const select = () => within(voiceRows()).getByRole("combobox") as HTMLSelectElement;
  const user = userEvent.setup();
  await user.selectOptions(select(), "a");
  await user.click(saveBar().getByRole("button", { name: "Save" }));
  await settle();
  await user.selectOptions(select(), "");
  b.app.fetch.on("PUT /config/voice", async (call) => { put(call); throw new TypeError("network error"); });
  await user.click(saveBar().getByRole("button", { name: "Save" }));
  await settle();
  assert.equal(readSection(f.tree, "voice", []).keys.lang_code?.value, undefined, "the write landed");
  assert.deepEqual(screen.queryAllByRole("alert").map((a) => a.textContent), [], "the lost answer was confirmed, not reported as unknown");
  assert.ok(screen.getByText("Saved."));
});

const row = (key: string) => document.querySelector<HTMLElement>(`[data-key="${key}"][data-section="voice"]`)!;

// @spec DASH-SET-042
test("Reset to default beside a saved key marks it reset, shows what the save leaves, and the save leaves the store holding no value for it", async () => {
  const { f, get, put } = realFile("voice");
  boot({ section: "voice", schema: real, routes: { "GET /config/voice": get, "PUT /config/voice": put } });
  await screen.findByRole("heading", { level: 1 });
  await settle(3);
  const stored = () => ((f.tree.voice ?? {}) as Tree);
  assert.equal(stored().speed, 1.05, "the example stores a speed");
  assert.equal(within(row("speed")).getByText("saved").className, "tag");
  assert.equal(within(row("lang_code")).queryByRole("button", { name: /^Reset to default/ }), null, "a key whose source is default has no control");
  assert.equal(within(row("lang_code")).getByText("default").className, "tag");
  const fallback = sectionJsonSchema("voice") as { properties: { speed: { default?: number } } };
  const user = userEvent.setup();
  await user.click(within(row("speed")).getByRole("button", { name: /^Reset to default/ }));
  assert.ok(within(row("speed")).getByText(`Reset to default: saving leaves ${fallback.properties.speed.default ?? "Not set"}.`));
  assert.ok(screen.getByText("1 edit in this section"));
  assert.equal(stored().speed, 1.05, "nothing is written before the save");
  // The reset is an unsaved edit like any other: it can be taken back.
  await user.click(within(row("speed")).getByRole("button", { name: /^Keep the saved value/ }));
  assert.ok(screen.getByText("0 edits in this section"));
  await user.click(within(row("speed")).getByRole("button", { name: /^Reset to default/ }));
  await user.click(saveBar().getByRole("button", { name: "Save" }));
  await settle();
  assert.deepEqual(screen.queryAllByRole("alert").map((a) => a.textContent), []);
  const sent = JSON.parse(f.puts.at(-1)!) as { values: Record<string, unknown>; remove?: string[] };
  assert.deepEqual(sent.remove, ["voice.speed"]);
  assert.deepEqual(sent.values, {}, "a reset key sends no value");
  assert.equal("speed" in stored(), false, "the store holds no value for the key");
  assert.equal(readSection(f.tree, "voice", []).keys.speed?.source, "default");
  assert.equal(within(row("speed")).getByText("default").className, "tag", "the source reads default afterwards");
  assert.equal(within(row("speed")).queryByRole("button", { name: /^Reset to default/ }), null);
  assert.ok(screen.getByText("0 edits in this section"));
});

// @spec DASH-SET-042
test("a key without a schema default shows Not set as what a reset leaves, and a secret has no reset control", async () => {
  const { f, get, put } = realFile("voice");
  f.tree = withSection(f.tree, "voice", { ...(f.tree.voice as Tree), lang_code: "a" });
  boot({ section: "voice", schema: real, routes: { "GET /config/voice": get, "PUT /config/voice": put } });
  await screen.findByRole("heading", { level: 1 });
  await settle(3);
  const user = userEvent.setup();
  await user.click(within(row("lang_code")).getByRole("button", { name: /^Reset to default/ }));
  assert.ok(within(row("lang_code")).getByText("Reset to default: saving leaves Not set."));
  for (const el of document.querySelectorAll<HTMLElement>(".srow")) {
    if (within(el).queryByText("secret")?.className === "tag") assert.equal(within(el).queryByRole("button", { name: /^Reset to default/ }), null);
  }
  await user.click(saveBar().getByRole("button", { name: "Save" }));
  await settle();
  assert.deepEqual(screen.queryAllByRole("alert").map((a) => a.textContent), []);
  assert.equal("lang_code" in (f.tree.voice as Tree), false);
});
