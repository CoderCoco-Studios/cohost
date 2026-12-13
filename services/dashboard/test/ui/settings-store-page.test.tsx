import "./helpers/dom";
import { afterEach, test } from "node:test";
import assert from "node:assert/strict";
import { makeApp, renderApp, screen, userEvent, waitFor, within, type TestApp } from "./helpers/render";
import { boot, settle } from "./settings-helpers";
import { RecoveryKeyBanner } from "../../ui/src/app/RecoveryKeyBanner";
import { disposeSettings, settingsFor } from "../../ui/src/screens/settings/store";
import { StorePage, exportName, readImportFile } from "../../ui/src/screens/settings/StorePage";

// Every key, token, passphrase and credential here is plainly fake.
const KEY = "cohost-key-1:FAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAK";
const NEW_KEY = "cohost-key-1:NEWFAKENEWFAKENEWFAKENEWFAKENEWFAKENEWFAKE";
const LISTENER = "0f".repeat(32);
const PASS = "a fake passphrase";
const EXPORT = "cohost_export: 1\nsettings:\n  cohost:\n    name: Coco\n";

const INFO = {
  revision: "7", problems: [], backups: [{ name: "cohost-20260102T030405Z.db", time: "2026-01-02T03:04:05Z" }, { name: "cohost-20260101T000000Z.db", time: "2026-01-01T00:00:00Z" }],
  recoveryKeyUnconfirmed: false, listenerKeySet: true, secretsSet: 2,
};
const PLAN = { sections: { added: ["extra"], changed: ["cohost"], removed: ["old"] }, documents: { added: [], changed: ["personality"], removed: [] }, secrets: [] as string[], notes: ["llm.retired: dropped"] };

const apps: TestApp[] = [];
afterEach(() => { for (const a of apps.splice(0)) disposeSettings(a.rt); });

interface Opened { app: TestApp; saved: { name: string; text: string }[]; reloads: { n: number } }

function open(over: { info?: object; owner?: boolean } = {}): Opened {
  const app = makeApp();
  apps.push(app);
  app.fetch.on("GET /store", { json: { ...INFO, ...over.info } });
  app.fetch.on("GET /services/control", { json: { runtime: "compose", advanced: false, unlocked: true, owner: over.owner ?? false } });
  const saved: { name: string; text: string }[] = [];
  const reloads = { n: 0 };
  renderApp(<StorePage save={(name, text) => saved.push({ name, text })} now={() => new Date(2026, 11, 13)} reload={() => { reloads.n += 1; }} pollMs={5} />, app);
  return { app, saved, reloads };
}

const part = (title: string): HTMLElement => screen.getByRole("region", { name: title });
const bodyOf = (app: TestApp, key: string, n = 0): Record<string, unknown> => JSON.parse(app.fetch.callsTo(key)[n]!.body ?? "null") as Record<string, unknown>;
const file = (text: string | Uint8Array, name = "cohost-export-20261213.yaml"): File => new File([text as BlobPart], name, { type: "text/yaml" });

// @spec DASH-SET-STORE-007
test("Store is listed last in the System group of the Settings screen and opens a page whose parts are in the specified order", async () => {
  const { app } = boot({ section: "store", routes: { "GET /store": { json: INFO } } });
  await screen.findByRole("heading", { name: "Store", level: 1 });
  const nav = screen.getByRole("navigation", { name: "Settings sections" });
  const link = within(nav).getByRole("link", { name: "Store" });
  assert.equal(link.getAttribute("href"), "#settings/store");
  assert.equal(link.getAttribute("aria-current"), "page");
  const groups = [...nav.querySelectorAll("h2")].map((h) => h.textContent);
  assert.equal(groups.at(-1), "System");
  const lastGroup = [...nav.querySelectorAll("ul")].at(-1)!;
  assert.equal([...lastGroup.querySelectorAll("a")].at(-1)!.textContent, "Store");
  await screen.findByRole("region", { name: "Check" });
  const titles = [...document.querySelectorAll("section > h2")].map((h) => h.textContent);
  assert.deepEqual(titles, ["Check", "Backups", "Export", "Import", "Recovery key", "Master key", "Credentials", "Ears listener key"]);
  assert.equal(app.fetch.callsTo("GET /store").length, 1);
  assert.equal(app.fetch.callsTo("GET /store")[0]!.headers.authorization, undefined, "the read sends no token");
});

// @spec DASH-SET-STORE-007
test("Check shows that the store has no problem, or its problems, and Check again reads the state again", async () => {
  const { app } = open();
  await within(await screen.findByRole("region", { name: "Check" })).findByText(/^The settings store has no problem/);
  app.fetch.on("GET /store", { json: { ...INFO, problems: [{ path: "llm.temperature", message: "must be at most 2" }, { path: null, message: "the key file is loose" }] } });
  await userEvent.click(within(part("Check")).getByRole("button", { name: "Check again" }));
  await within(part("Check")).findByText(/must be at most 2/);
  assert.match(part("Check").textContent ?? "", /llm\.temperature/);
  assert.match(part("Check").textContent ?? "", /the key file is loose/);
  assert.equal(within(part("Check")).queryByText(/^The settings store has no problem/), null);
});

// @spec DASH-SET-STORE-007
test("Backups lists the backups with their times, Back up now takes one, and Restore asks first, naming the time and what becomes the backup's", async () => {
  const { app } = open();
  const backups = await screen.findByRole("region", { name: "Backups" });
  assert.deepEqual([...backups.querySelectorAll("time")].map((t) => t.textContent), ["2026-01-02T03:04:05Z", "2026-01-01T00:00:00Z"]);
  app.fetch.on("POST /store/backups", { json: { ok: true, name: "cohost-20260103T000000Z.db", backups: [{ name: "cohost-20260103T000000Z.db", time: "2026-01-03T00:00:00Z" }, ...INFO.backups] } });
  await userEvent.click(within(backups).getByRole("button", { name: "Back up now" }));
  await waitFor(() => assert.equal(part("Backups").querySelectorAll("time").length, 3));
  assert.equal(app.fetch.callsTo("POST /store/restore").length, 0);
  await userEvent.click(within(part("Backups")).getByRole("button", { name: "Restore the backup of 2026-01-01T00:00:00Z" }));
  const dialog = await screen.findByRole("dialog");
  assert.match(dialog.textContent ?? "", /2026-01-01T00:00:00Z/);
  assert.match(dialog.textContent ?? "", /control token and every browser session become those of the backup/);
  assert.equal(app.fetch.callsTo("POST /store/restore").length, 0, "nothing is sent before the confirmation");
  app.fetch.on("POST /store/restore", { json: { ok: true, restart: ["brain", "voice"], again: false } });
  await userEvent.click(within(dialog).getByRole("button", { name: "Restore" }));
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /store/restore").length, 1));
  assert.deepEqual(bodyOf(app, "POST /store/restore"), { backup: "cohost-20260101T000000Z.db" });
  // The running units are offered for a restart, as after a settings save.
  await waitFor(() => assert.deepEqual(awaitRestart(app), ["brain", "voice"]));
  await waitFor(() => assert.equal(app.fetch.callsTo("GET /store").length, 2, "the state is read again"));
});

function awaitRestart(app: TestApp): string[] {
  return settingsFor(app.rt).state.get().restart.units;
}

// @spec DASH-SET-STORE-003, DASH-SET-STORE-007
test("a restore the dashboard cannot run on says it is starting again and reloads the page once the new mode answers", async () => {
  const { app, reloads } = open();
  await screen.findByRole("region", { name: "Backups" });
  app.fetch.on("POST /store/restore", { json: { ok: true, restart: [], again: true } });
  await userEvent.click(within(part("Backups")).getByRole("button", { name: "Restore the backup of 2026-01-02T03:04:05Z" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Restore" }));
  await screen.findByText("cohost is starting again");
  assert.equal(reloads.n, 0, "not before the new mode answers");
  app.fetch.on("GET /setup", { json: { active: true, owner: false, tokenSet: false } });
  await waitFor(() => assert.equal(reloads.n, 1));
});

// @spec DASH-SET-STORE-007
test("Export saves the answer's text as cohost-export-<yyyymmdd>.yaml and asks for a passphrase of 12 characters twice when credentials are included", async () => {
  const { app, saved } = open();
  const exp = await screen.findByRole("region", { name: "Export" });
  app.fetch.on("POST /store/export", { json: { ok: true, text: EXPORT } });
  await userEvent.click(within(exp).getByRole("button", { name: "Export" }));
  await waitFor(() => assert.equal(saved.length, 1));
  assert.deepEqual(saved[0], { name: "cohost-export-20261213.yaml", text: EXPORT });
  assert.deepEqual(bodyOf(app, "POST /store/export"), { secrets: false });
  assert.equal(exportName(new Date(2026, 0, 5)), "cohost-export-20260105.yaml");
  // With credentials: two masked fields, and no request while they are short or differ.
  await userEvent.click(within(exp).getByRole("switch", { name: "Include credentials" }));
  const first = within(exp).getByLabelText("Passphrase") as HTMLInputElement;
  const second = within(exp).getByLabelText("Passphrase again") as HTMLInputElement;
  assert.equal(first.type, "password");
  assert.equal(second.type, "password");
  const button = within(exp).getByRole("button", { name: "Export" }) as HTMLButtonElement;
  assert.equal(button.disabled, true);
  await userEvent.type(first, "eleven char");
  await userEvent.type(second, "eleven char");
  assert.equal(button.disabled, true, "shorter than 12 characters");
  await userEvent.clear(first); await userEvent.clear(second);
  await userEvent.type(first, PASS);
  await userEvent.type(second, `${PASS}x`);
  assert.equal(button.disabled, true, "the two differ");
  assert.match(exp.textContent ?? "", /The two passphrases differ/);
  await userEvent.clear(second);
  await userEvent.type(second, PASS);
  assert.equal(button.disabled, false);
  await userEvent.click(button);
  await waitFor(() => assert.equal(saved.length, 2));
  assert.deepEqual(bodyOf(app, "POST /store/export", 1), { secrets: true, passphrase: PASS });
  // The passphrase and the text are kept nowhere once the file is saved.
  assert.equal((within(exp).getByLabelText("Passphrase") as HTMLInputElement).value, "");
  assert.doesNotMatch(document.body.innerHTML, /cohost_export/);
  for (const storage of [app.local, app.session]) assert.doesNotMatch(JSON.stringify(storage), new RegExp(`${PASS}|cohost_export`));
});

// @spec DASH-SET-STORE-006
test("a picked file larger than 1 MiB or not valid UTF-8 is refused in the page, saying which, and nothing is sent for it", async () => {
  const big = await readImportFile(file("#".repeat(1024 * 1024 + 1)));
  assert.equal(big.ok, false);
  assert.match(big.ok ? "" : big.why, /larger than 1 MiB/);
  const bad = await readImportFile(file(new Uint8Array([0x63, 0xff, 0xfe, 0x0a])));
  assert.equal(bad.ok, false);
  assert.match(bad.ok ? "" : bad.why, /not valid UTF-8/);
  // A byte order mark is kept: the text sent is the file's own.
  const bom = await readImportFile(file(new Uint8Array([0xef, 0xbb, 0xbf, 0x61])));
  assert.deepEqual(bom, { ok: true, text: "﻿a" });
  const exact = await readImportFile(file("#".repeat(1024 * 1024)));
  assert.equal(exact.ok, true);
  const { app } = open();
  const imp = await screen.findByRole("region", { name: "Import" });
  await userEvent.upload(within(imp).getByLabelText("Export file to import"), file(new Uint8Array([0xc3, 0x28])));
  assert.match((await within(imp).findByRole("alert")).textContent ?? "", /not valid UTF-8/);
  await userEvent.upload(within(imp).getByLabelText("Export file to import"), file("#".repeat(1024 * 1024 + 1), "big.yaml"));
  await waitFor(() => assert.match(within(imp).getByRole("alert").textContent ?? "", /larger than 1 MiB/));
  assert.equal(app.fetch.callsTo("POST /store/import").length, 0);
  assert.equal((within(imp).getByRole("button", { name: "Import" }) as HTMLButtonElement).disabled, true);
});

// @spec DASH-SET-STORE-006
test("an accepted file is always planned by a dry run first, the plan is shown, and Import sends the dry run's etag; a 409 offers the dry run again", async () => {
  const { app } = open();
  const imp = await screen.findByRole("region", { name: "Import" });
  app.fetch.on("POST /store/import", { json: { ok: true, etag: "7", plan: PLAN } });
  await userEvent.upload(within(imp).getByLabelText("Export file to import"), file(EXPORT));
  const plan = await within(imp).findByTestId("import-plan");
  assert.deepEqual(bodyOf(app, "POST /store/import"), { text: EXPORT, dryRun: true });
  for (const shown of ["extra", "cohost", "old", "personality", "llm.retired: dropped"]) assert.match(plan.textContent ?? "", new RegExp(shown));
  assert.equal(within(imp).queryByLabelText("Passphrase of the export"), null, "the file holds no credentials");
  assert.equal(app.fetch.callsTo("POST /store/import").length, 1, "only the dry run so far");
  // The store changed in between: nothing is imported, and the plan is offered again.
  app.fetch.on("POST /store/import", { status: 409, json: { ok: false, etag: "8" } });
  await userEvent.click(within(imp).getByRole("button", { name: "Import" }));
  await within(imp).findByText("The settings changed since the plan was made");
  assert.deepEqual(bodyOf(app, "POST /store/import", 1), { text: EXPORT, dryRun: false, etag: "7" });
  assert.equal((within(imp).getByRole("button", { name: "Import" }) as HTMLButtonElement).disabled, true);
  app.fetch.on("POST /store/import", { json: { ok: true, etag: "8", plan: PLAN } });
  await userEvent.click(within(imp).getByRole("button", { name: "Plan again" }));
  await within(imp).findByTestId("import-plan");
  assert.deepEqual(bodyOf(app, "POST /store/import", 2), { text: EXPORT, dryRun: true });
  app.fetch.on("POST /store/import", { json: { ok: true, restart: ["brain"], again: false } });
  await userEvent.click(within(imp).getByRole("button", { name: "Import" }));
  await waitFor(() => assert.equal(app.fetch.callsTo("POST /store/import").length, 4));
  assert.deepEqual(bodyOf(app, "POST /store/import", 3), { text: EXPORT, dryRun: false, etag: "8" });
  await waitFor(() => assert.deepEqual(awaitRestart(app), ["brain"]));
  await waitFor(() => assert.equal(within(imp).queryByTestId("import-plan"), null));
  for (const storage of [app.local, app.session]) assert.doesNotMatch(JSON.stringify(storage), /cohost_export/);
});

// @spec DASH-SET-STORE-006
test("a file that holds credentials shows their paths and a masked passphrase field, and a refused file shows its issues", async () => {
  const { app } = open();
  const imp = await screen.findByRole("region", { name: "Import" });
  app.fetch.on("POST /store/import", { json: { ok: true, etag: "7", plan: { ...PLAN, secrets: ["llm.openai.api_key"] } } });
  await userEvent.upload(within(imp).getByLabelText("Export file to import"), file(EXPORT));
  const plan = await within(imp).findByTestId("import-plan");
  assert.match(plan.textContent ?? "", /llm\.openai\.api_key/);
  const pass = within(imp).getByLabelText("Passphrase of the export") as HTMLInputElement;
  assert.equal(pass.type, "password");
  const button = within(imp).getByRole("button", { name: "Import" }) as HTMLButtonElement;
  assert.equal(button.disabled, true, "not without the passphrase");
  await userEvent.type(pass, PASS);
  app.fetch.on("POST /store/import", { status: 400, json: { ok: false, issues: [{ path: "secrets", message: "the passphrase does not open the credentials" }] } });
  await userEvent.click(button);
  assert.match((await within(imp).findByRole("alert")).textContent ?? "", /the passphrase does not open the credentials/);
  assert.deepEqual(bodyOf(app, "POST /store/import", 1), { text: EXPORT, dryRun: false, etag: "7", passphrase: PASS });
  assert.doesNotMatch(imp.textContent ?? "", new RegExp(PASS));
});

// @spec DASH-SET-STORE-009, DASH-HOST-RCV-029
test("the owner's page shows the recovery key on Show with Copy and Hide and drops it when hidden; another page has no control and is sent to the app's window", async () => {
  const { app } = open({ owner: true, info: { recoveryKeyUnconfirmed: true } });
  const key = await screen.findByRole("region", { name: "Recovery key" });
  app.fetch.on("GET /store/recovery-key", { json: { ok: true, recoveryKey: KEY } });
  await userEvent.click(await within(key).findByRole("button", { name: "Show" }));
  const field = await within(key).findByLabelText("Recovery key") as HTMLInputElement;
  assert.equal(field.value, KEY);
  assert.equal(field.readOnly, true);
  assert.ok(within(key).getByRole("button", { name: "Copy" }));
  assert.equal(app.fetch.callsTo("GET /store/recovery-key")[0]!.headers.authorization, undefined, "the owner session, not a token");
  await userEvent.click(within(key).getByRole("button", { name: "Hide" }));
  assert.equal(within(key).queryByLabelText("Recovery key"), null);
  assert.doesNotMatch(document.body.innerHTML, /cohost-key-1:/);
  // While the key is unconfirmed: the confirmation of DASH-HOST-RCV-029.
  app.fetch.on("POST /recovery/key-confirmed", { status: 204 });
  await userEvent.click(within(key).getByRole("button", { name: "I have saved it" }));
  await waitFor(() => assert.equal(within(key).queryByRole("button", { name: "I have saved it" }), null));
  assert.equal(app.fetch.callsTo("POST /recovery/key-confirmed").length, 1);
  for (const storage of [app.local, app.session]) assert.doesNotMatch(JSON.stringify(storage), /cohost-key-1:/);
  document.body.innerHTML = "";

  const other = open({ owner: false, info: { recoveryKeyUnconfirmed: true } });
  const elsewhere = await screen.findByRole("region", { name: "Recovery key" });
  await settle();
  assert.equal(within(elsewhere).queryByRole("button"), null, "no control");
  assert.match(elsewhere.textContent ?? "", /The key is shown in the cohost app's window, on the machine cohost runs on\./);
  assert.equal(within(part("Master key")).queryByRole("button"), null);
  assert.equal(other.app.fetch.callsTo("GET /store/recovery-key").length, 0);
});

// @spec DASH-HOST-RCV-029, DASH-SET-STORE-009
test("the banner's Show the recovery key is offered to the owner alone, leads to the Store screen and opens the key there", async () => {
  const app = makeApp();
  apps.push(app);
  app.fetch.on("GET /recovery", { json: { active: false, recoveryKeyUnconfirmed: true } });
  app.fetch.on("GET /services/control", { json: { runtime: "compose", advanced: false, unlocked: true, owner: true } });
  app.fetch.on("GET /store", { json: { ...INFO, recoveryKeyUnconfirmed: true } });
  app.fetch.on("GET /store/recovery-key", { json: { ok: true, recoveryKey: KEY } });
  renderApp(<><RecoveryKeyBanner /><StorePage /></>, app);
  const show = await screen.findByRole("link", { name: "Show the recovery key" });
  assert.equal(show.getAttribute("href"), "#settings/store");
  assert.equal(app.fetch.callsTo("GET /store/recovery-key").length, 0);
  show.addEventListener("click", (e) => e.preventDefault());
  await userEvent.click(show);
  assert.equal((await screen.findByRole("textbox", { name: "Recovery key" }) as HTMLInputElement).value, KEY);
  // Confirming on the Store screen ends the banner too.
  app.fetch.on("POST /recovery/key-confirmed", { status: 204 });
  await userEvent.click(within(part("Recovery key")).getByRole("button", { name: "I have saved it" }));
  await waitFor(() => assert.equal(screen.queryByText("A recovery key was created and has not been saved"), null));
  document.body.innerHTML = "";

  const other = makeApp();
  apps.push(other);
  other.fetch.on("GET /recovery", { json: { active: false, recoveryKeyUnconfirmed: true } });
  other.fetch.on("GET /services/control", { json: { runtime: "compose", advanced: false, unlocked: true, owner: false } });
  renderApp(<RecoveryKeyBanner />, other);
  await screen.findByText("A recovery key was created and has not been saved");
  await settle();
  assert.equal(screen.queryByRole("link", { name: "Show the recovery key" }), null);
});

// @spec DASH-SET-STORE-010
test("Rotate the master key is offered to the owner alone behind the typed words, and after it the new key is shown", async () => {
  const { app } = open({ owner: true });
  const master = await screen.findByRole("region", { name: "Master key" });
  await userEvent.click(await within(master).findByRole("button", { name: "Rotate the master key" }));
  assert.match(master.textContent ?? "", /old recovery key stops working for new backups/);
  assert.match(master.textContent ?? "", /new recovery key must be saved/);
  const rotate = within(master).getByRole("button", { name: "Rotate the master key" }) as HTMLButtonElement;
  assert.equal(rotate.disabled, true);
  await userEvent.type(within(master).getByLabelText('Type "rotate key" to confirm'), "rotate ke");
  assert.equal(rotate.disabled, true);
  await userEvent.type(within(master).getByLabelText('Type "rotate key" to confirm'), "y");
  app.fetch.on("POST /store/rotate-key", { json: { ok: true } });
  app.fetch.on("GET /store/recovery-key", { json: { ok: true, recoveryKey: NEW_KEY } });
  await userEvent.click(rotate);
  assert.equal((await within(part("Recovery key")).findByLabelText("Recovery key") as HTMLInputElement).value, NEW_KEY);
  assert.deepEqual(bodyOf(app, "POST /store/rotate-key"), { confirm: "rotate key" });
  assert.equal(app.fetch.callsTo("POST /store/rotate-key")[0]!.headers.authorization, undefined);
  assert.ok(within(part("Recovery key")).getByRole("button", { name: "I have saved it" }), "the new key is unconfirmed");
});

// @spec DASH-SET-STORE-011
test("Delete every stored credential needs the typed words, says what it does, and offers the restart the answer names", async () => {
  const { app } = open();
  const creds = await screen.findByRole("region", { name: "Credentials" });
  for (const said of [/must then be set again on the Settings screen/, /A backup is taken first/, /every browser session ends/, /new recovery key is made, which the cohost app's window shows/]) assert.match(creds.textContent ?? "", said);
  const button = within(creds).getByRole("button", { name: "Delete every stored credential" }) as HTMLButtonElement;
  assert.equal(button.disabled, true);
  await userEvent.type(within(creds).getByLabelText('Type "delete credentials" to confirm'), "delete credentials");
  assert.equal(button.disabled, false);
  app.fetch.on("POST /store/reset-credentials", { json: { ok: true, restart: ["brain"] } });
  await userEvent.click(button);
  await waitFor(() => assert.deepEqual(awaitRestart(app), ["brain"]));
  assert.deepEqual(bodyOf(app, "POST /store/reset-credentials"), { confirm: "delete credentials" });
  assert.equal((within(creds).getByLabelText('Type "delete credentials" to confirm') as HTMLInputElement).value, "");
});

// @spec DASH-SET-STORE-012
test("the ears listener key is shown on Show with Copy and Hide, with what it is for", async () => {
  const { app } = open();
  const ears = await screen.findByRole("region", { name: "Ears listener key" });
  for (const said of [/lets a program send audio to ears and nothing else/, /desktop audio helper is given it by the app/, /changes when the control token is replaced/]) assert.match(ears.textContent ?? "", said);
  app.fetch.on("GET /store/listener-key", { status: 409, json: { ok: false, detail: "the store holds no ears listener key" } });
  await userEvent.click(within(ears).getByRole("button", { name: "Show" }));
  assert.match((await within(ears).findByRole("alert")).textContent ?? "", /holds no ears listener key/);
  app.fetch.on("GET /store/listener-key", { json: { ok: true, listenerKey: LISTENER } });
  await userEvent.click(within(ears).getByRole("button", { name: "Show" }));
  assert.equal((await within(ears).findByLabelText("Ears listener key") as HTMLInputElement).value, LISTENER);
  assert.ok(within(ears).getByRole("button", { name: "Copy" }));
  await userEvent.click(within(ears).getByRole("button", { name: "Hide" }));
  assert.equal(within(ears).queryByLabelText("Ears listener key"), null);
  assert.doesNotMatch(document.body.innerHTML, new RegExp(LISTENER));
  for (const storage of [app.local, app.session]) assert.doesNotMatch(JSON.stringify(storage), new RegExp(LISTENER));
});
