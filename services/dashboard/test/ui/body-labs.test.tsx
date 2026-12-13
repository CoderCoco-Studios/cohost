// The labs of the Body page: each lab's sections, the cards they rehome from the old Live screen, and the Wiring lists
// (design: The Body page, Labs). Each lab section is a region named by its heading.
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { act, fireEvent, screen, userEvent, within, type TestApp } from "./helpers/render";
import { boot, frame, go, inLab, rows, section, services, settle } from "./body-fixture";
import { UNITS as MANIFEST } from "./services-fixtures";
import { FakeAudio } from "./helpers/fakes";
import { WIRING } from "../../ui/src/screens/body/wiring";
import { PARTS } from "../../ui/src/screens/body/parts";

/** The names of the open lab's sections, in order (the lab is the `<article>` its `<h1>` heads; the feed after it is not part of it). */
const regionNames = () => {
  const lab = screen.getByRole("heading", { level: 1 }).closest("article") ?? document.body;
  return within(lab as HTMLElement).queryAllByRole("region").map((r) => r.getAttribute("aria-label") ?? document.getElementById(r.getAttribute("aria-labelledby") ?? "")?.textContent ?? "");
};
const bodyOf = (call: { body?: string } | undefined) => JSON.parse(call?.body ?? "null") as Record<string, unknown>;
/** A say's body with its minted line id checked (a UUID version 4, DASH-SAY-010) and left out. */
const sayOf = (call: { body?: string } | undefined) => {
  const { id, ...rest } = bodyOf(call);
  assert.match(String(id), /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  return rest;
};
const settingsLink = (region: HTMLElement) => [...region.querySelectorAll("a")].map((a) => a.getAttribute("href") ?? "").find((h) => h.startsWith("#settings/"));

// --- Wiring (LAB-004, LAB-005) -----------------------------------------------------------------------------------------------

// @spec DASH-BODY-LAB-004, DASH-BODY-LAB-005
test("wiring.ts holds one Wiring list per lab, each line marked Exists today or Needs backend", () => {
  assert.equal(PARTS.length, 12);
  for (const p of PARTS) {
    const list = WIRING[p.id] ?? [];
    assert.ok(list.length > 0, `${p.id} has a Wiring list`);
    for (const e of list) {
      assert.ok(e.call.trim().length > 0, `${p.id}: a call is named`);
      assert.ok(["Exists today", "Needs backend"].includes(e.status), `${p.id}: ${e.status}`);
    }
  }
  assert.ok((WIRING.mouth ?? []).some((e) => e.status === "Needs backend"), "the Mouth lab lists the call it waits for (Pitch)");
});

// @spec DASH-BODY-LAB-005
test("no other UI module writes out a Wiring status: the lists are data in wiring.ts alone", () => {
  const root = fileURLToPath(new URL("../../ui/src/", import.meta.url));
  const files: string[] = [];
  const walk = (dir: string) => { for (const f of readdirSync(dir)) { const p = join(dir, f); if (statSync(p).isDirectory()) walk(p); else if (/\.tsx?$/.test(f)) files.push(p); } };
  walk(root);
  const offenders = files.filter((f) => !f.endsWith(join("screens", "body", "wiring.ts")) && /["'`]Exists today["'`]/.test(readFileSync(f, "utf8")));
  assert.deepEqual(offenders, []);
  assert.ok(files.some((f) => f.endsWith(join("screens", "body", "wiring.ts"))), "wiring.ts exists");
});

// @spec DASH-BODY-LAB-004
test("every lab ends with its Wiring list, each line saying Exists today or Needs backend in words and a shape", () => {
  assert.equal(PARTS.length, 12);
  for (const p of PARTS) {
    const { unmount } = boot(p.hash);
    inLab(p.name);
    const names = regionNames();
    assert.equal(names.at(-1), "Wiring", `${p.id}: the last section is Wiring (${names.join(", ")})`);
    const wiring = section("Wiring");
    const items = within(wiring).getAllByRole("listitem");
    assert.equal(items.length, (WIRING[p.id] ?? []).length, p.id);
    for (const li of items) {
      assert.match(li.textContent!, /Exists today|Needs backend/, p.id);
      assert.ok(li.querySelector("svg"), `${p.id}: the mark has a shape, not colour alone`);
    }
    unmount();
  }
});

// --- Mouth (LAB-003, 010, 015, 017, 019, 020, 021, UI-023, UI-054, AVS-010) ------------------------------------------------------

// @spec DASH-BODY-LAB-010
test("the Mouth lab holds Pick a voice, Give it a line, What happened, Outputs and Avatar in that order, then Wiring", () => {
  boot("#body/mouth");
  inLab("Mouth");
  const names = regionNames().filter((n) => ["Pick a voice", "Give it a line", "What happened", "Outputs", "Avatar", "Wiring"].includes(n));
  assert.deepEqual(names, ["Pick a voice", "Give it a line", "What happened", "Outputs", "Avatar", "Wiring"]);
  const timeline = (WIRING.mouth ?? []).find((e) => /timeline/i.test(e.call));
  assert.equal(timeline?.status, "Exists today", "the say timeline is listed as Exists today");
});

/** The voice settings the Mouth lab reads, and the voice list (DASH-BODY-LAB-011 to 014). */
const voiceRoutes = (keys: { voice?: string; speed?: number; engine?: string }, voices: string[] | null = ["af_heart", "am_adam", "bf_emma"]) => (app: TestApp) => {
  app.fetch.on("GET /config/voice", { json: { section: "voice", etag: "e", keys: {
    voice: { value: keys.voice ?? "af_heart" }, speed: { value: keys.speed ?? 1.05 }, engine: { value: keys.engine ?? "kokoro" },
  } } });
  app.fetch.on("GET /options/voices", voices ? { json: { voices } } : { status: 502, json: { ok: false, detail: "no voice list" } });
};
/** Types a line into Give it a line and presses Say on stream; returns the say's body without its id. */
async function sayLine(app: ReturnType<typeof boot>["app"], user: ReturnType<typeof userEvent.setup>, text: string) {
  await user.type(within(section("Give it a line")).getByRole("textbox", { name: /line/i }), text);
  await user.click(within(section("Give it a line")).getByRole("button", { name: "Say on stream" }));
  await settle();
  return sayOf(app.fetch.callsTo("POST /control").at(-1));
}

// @spec DASH-BODY-LAB-003
test("the voice select and Speed are enabled with no Needs backend note, and Preview is shown exactly when its entry is Exists today", async () => {
  boot("#body/mouth", voiceRoutes({}));
  inLab("Mouth");
  await settle();
  const voice = section("Pick a voice");
  assert.equal((within(voice).getByRole("combobox", { name: /voice/i }) as HTMLSelectElement).disabled, false);
  assert.equal((within(voice).getByRole("slider", { name: /speed/i }) as HTMLInputElement).disabled, false);
  assert.doesNotMatch(voice.textContent!, /Needs backend/);
  const preview = (WIRING.mouth ?? []).find((e) => /Preview in this tab/.test(e.call));
  assert.equal(preview?.status, "Exists today");
  assert.ok(screen.queryByRole("button", { name: "Preview in this tab" }), "Preview is offered once its entry is Exists today");
  assert.equal((WIRING.mouth ?? []).find((e) => /voice and speed/i.test(e.call))?.status, "Exists today");
});

// @spec DASH-BODY-LAB-011
test("the voice select lists GET /options/voices with a Custom mix, starts at the saved voice, and its shown voice rides every line without saving a setting", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/mouth", voiceRoutes({ voice: "af_heart", speed: 1.05 }));
  inLab("Mouth");
  await settle();
  const select = within(section("Pick a voice")).getByRole("combobox", { name: /voice/i }) as HTMLSelectElement;
  assert.equal(select.value, "af_heart");
  assert.deepEqual([...select.options].map((o) => o.value).slice(0, 3), ["af_heart", "am_adam", "bf_emma"]);
  assert.ok([...select.options].some((o) => /Custom mix/.test(o.textContent!)));
  assert.deepEqual(await sayLine(app, user, "saved"), { cmd: "say", text: "saved", voice: "af_heart", speed: 1.05 }, "the shown voice and speed ride every line");
  await user.selectOptions(select, "am_adam");
  assert.deepEqual(await sayLine(app, user, "picked"), { cmd: "say", text: "picked", voice: "am_adam", speed: 1.05 });
  await user.selectOptions(select, "Custom mix…");
  await user.type(within(section("Pick a voice")).getByRole("textbox", { name: "Custom mix" }), "af_bella(2)+af_sky");
  assert.deepEqual(await sayLine(app, user, "mixed"), { cmd: "say", text: "mixed", voice: "af_bella(2)+af_sky", speed: 1.05 });
  assert.equal(app.fetch.calls.filter((c) => c.method === "PUT").length, 0, "no setting is written");
});

// @spec DASH-BODY-LAB-011, DASH-BODY-LAB-013
test("before the saved settings load the lab sends neither, and showing the lab again reloads them", async () => {
  const user = userEvent.setup();
  let release!: () => void;
  const held = new Promise<void>((r) => { release = r; });
  const { app } = boot("#body/mouth", (a) => {
    voiceRoutes({ voice: "af_heart", speed: 1.05 })(a);
    a.fetch.on("GET /config/voice", async () => { await held; return { json: { section: "voice", etag: "e", keys: { voice: { value: "af_heart" }, speed: { value: 1.05 }, engine: { value: "kokoro" } } } }; });
  });
  inLab("Mouth");
  const pick = section("Pick a voice");
  assert.equal((within(pick).getByRole("combobox", { name: /voice/i }) as HTMLSelectElement).disabled, true, "the voice select waits for the settings");
  assert.equal((within(pick).getByRole("slider", { name: /speed/i }) as HTMLInputElement).disabled, true, "Speed waits for the settings");
  assert.deepEqual(await sayLine(app, user, "early"), { cmd: "say", text: "early" }, "nothing is sent before the settings load");
  release();
  await settle();
  // The voice settings change elsewhere; the lab reads them again when it is shown again.
  app.fetch.on("GET /config/voice", { json: { section: "voice", etag: "f", keys: { voice: { value: "bf_emma" }, speed: { value: 1.5 }, engine: { value: "kokoro" } } } });
  go("#body/eyes");
  await settle();
  go("#body/mouth");
  await settle();
  assert.equal((within(section("Pick a voice")).getByRole("combobox", { name: /voice/i }) as HTMLSelectElement).value, "bf_emma");
  assert.deepEqual(await sayLine(app, user, "later"), { cmd: "say", text: "later", voice: "bf_emma", speed: 1.5 });
});

// @spec DASH-BODY-LAB-011, DASH-BODY-LAB-013
test("the Mouth lab reads the saved voice settings again when the window regains focus", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/mouth", voiceRoutes({ voice: "af_heart", speed: 1.05 }));
  inLab("Mouth");
  await settle();
  const reads = app.fetch.callsTo("GET /config/voice").length;
  app.fetch.on("GET /config/voice", { json: { section: "voice", etag: "f", keys: { voice: { value: "am_adam" }, speed: { value: 2 }, engine: { value: "kokoro" } } } });
  act(() => { window.dispatchEvent(new Event("focus")); });
  await settle();
  assert.equal(app.fetch.callsTo("GET /config/voice").length, reads + 1, "one more read on focus");
  assert.equal((within(section("Pick a voice")).getByRole("combobox", { name: /voice/i }) as HTMLSelectElement).value, "am_adam");
  assert.equal((within(section("Pick a voice")).getByRole("slider", { name: /speed/i }) as HTMLInputElement).value, "2");
  assert.deepEqual(await sayLine(app, user, "after focus"), { cmd: "say", text: "after focus", voice: "am_adam", speed: 2 });
});

// @spec DASH-BODY-LAB-012
test("when GET /options/voices fails, the voice select holds only the configured voice and says the list is unavailable for the engine", async () => {
  boot("#body/mouth", voiceRoutes({ voice: "nova", engine: "openai" }, null));
  inLab("Mouth");
  await settle();
  const voice = section("Pick a voice");
  const select = within(voice).getByRole("combobox", { name: /voice/i }) as HTMLSelectElement;
  assert.deepEqual([...select.options].map((o) => o.value), ["nova"]);
  assert.match(voice.textContent!, /Voice list unavailable for openai/);
});

// @spec DASH-BODY-LAB-012, DASH-BODY-LAB-014
test("when GET /config/voice fails, the engine is unknown: Speed is disabled, the list note names no engine, and no voice or speed is sent", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/mouth", (a) => {
    a.fetch.on("GET /config/voice", { status: 500, json: { ok: false, detail: "settings unreadable" } });
    a.fetch.on("GET /options/voices", { status: 502, json: { ok: false, detail: "no voice list" } });
  });
  inLab("Mouth");
  await settle();
  const voice = section("Pick a voice");
  assert.equal((within(voice).getByRole("slider", { name: /speed/i }) as HTMLInputElement).disabled, true);
  assert.match(voice.textContent!, /Voice list unavailable(?! for)/);
  assert.doesNotMatch(voice.textContent!, /unavailable for/);
  assert.deepEqual(await sayLine(app, user, "hi"), { cmd: "say", text: "hi" });
});

// @spec DASH-BODY-LAB-013
test("Speed runs 0.25 to 4 from the saved speed, and its shown speed rides every line without saving a setting", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/mouth", voiceRoutes({ speed: 1.05 }));
  inLab("Mouth");
  await settle();
  const speed = within(section("Pick a voice")).getByRole("slider", { name: /speed/i }) as HTMLInputElement;
  assert.deepEqual([speed.min, speed.max, speed.value], ["0.25", "4", "1.05"]);
  fireEvent.change(speed, { target: { value: "2.5" } });
  assert.deepEqual(await sayLine(app, user, "faster"), { cmd: "say", text: "faster", voice: "af_heart", speed: 2.5 });
  assert.equal(app.fetch.calls.filter((c) => c.method === "PUT").length, 0, "no setting is written");
});

// @spec DASH-BODY-LAB-014
test("under the pocket engine the Speed slider is disabled with a note, and no speed is sent", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/mouth", voiceRoutes({ voice: "alba", engine: "pocket" }, null));
  inLab("Mouth");
  await settle();
  const voice = section("Pick a voice");
  assert.equal((within(voice).getByRole("slider", { name: /speed/i }) as HTMLInputElement).disabled, true);
  assert.match(voice.textContent!, /The pocket engine ignores speed\./);
  assert.deepEqual(await sayLine(app, user, "hi"), { cmd: "say", text: "hi", voice: "alba" });
});

// @spec DASH-BODY-LAB-015
test("Pitch is a disabled slider labelled 'Deferred: planned, not built' that sends nothing", async () => {
  const { app } = boot("#body/mouth");
  inLab("Mouth");
  const pitch = within(section("Pick a voice")).getByRole("slider", { name: /pitch/i }) as HTMLInputElement;
  assert.equal(pitch.disabled, true);
  assert.match(section("Pick a voice").textContent!, /Deferred: planned, not built/);
  await userEvent.setup().click(pitch);
  assert.equal(app.fetch.calls.filter((c) => c.method !== "GET").length, 0);
});

// @spec DASH-BODY-LAB-017, DASH-BODY-UI-023, DASH-SAY-010
test("Say on stream sends the line as a say with no route; Enter in the line field does the same", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/mouth");
  inLab("Mouth");
  const line = within(section("Give it a line")).getByRole("textbox", { name: /line/i });
  await user.type(line, "hello chat");
  await user.click(within(section("Give it a line")).getByRole("button", { name: "Say on stream" }));
  await settle();
  assert.deepEqual(sayOf(app.fetch.callsTo("POST /control")[0]), { cmd: "say", text: "hello chat" });
  await user.type(within(section("Give it a line")).getByRole("textbox", { name: /line/i }), "second{Enter}");
  await settle();
  assert.deepEqual(sayOf(app.fetch.callsTo("POST /control")[1]), { cmd: "say", text: "second" });
});

// @spec DASH-BODY-LAB-018, DASH-SAY-010, DASH-SAY-021
test("Preview in this tab sends the line as a preview, with no route and the picked voice, and plays it here with audio off", async () => {
  const user = userEvent.setup();
  FakeAudio.reset();
  const { app } = boot("#body/mouth", voiceRoutes({ voice: "af_heart", speed: 1.05 }), { createAudio: (src) => new FakeAudio(src) as unknown as HTMLAudioElement });
  app.fetch.on("POST /control", { status: 202, json: {} });
  app.fetch.on("POST /sink", { status: 204 });
  inLab("Mouth");
  await settle();
  await user.selectOptions(within(section("Pick a voice")).getByRole("combobox", { name: /voice/i }), "am_adam");
  const give = section("Give it a line");
  await user.click(within(give).getByText("Send to specific outputs"));
  await user.click(within(give).getByRole("checkbox", { name: /^file\b/ }));
  await user.type(within(give).getByRole("textbox", { name: /line/i }), "how do I sound");
  await user.click(within(give).getByRole("button", { name: "Preview in this tab" }));
  await settle();
  const call = app.fetch.callsTo("POST /control").at(-1);
  assert.deepEqual(sayOf(call), { cmd: "say", text: "how do I sound", preview: true, voice: "am_adam", speed: 1.05 }, "no route: the dashboard routes a preview to itself");
  const id = String(bodyOf(call).id);
  assert.equal(app.rt.audio.state.get().enabled, false);
  frame(app, "voice.utterance", { id, seq: 0, text: "how do I sound", emotion: "neutral", route: ["dashboard"], preview: true, durationMs: 10, envelopeHz: 30, envelope: [0], audioUrl: "x", sampleRate: 24000 });
  await settle();
  assert.deepEqual(FakeAudio.instances.map((a) => a.src), [`/audio/${id}-0.wav`], "played in this tab with audio off");
});

// @spec DASH-SAY-025
test("Preview in this tab unlocks audio within the press, and a preview the browser refuses says so on its timeline and leaves audio alone", async () => {
  const user = userEvent.setup();
  FakeAudio.reset();
  const { app } = boot("#body/mouth", voiceRoutes({}), { createAudio: (src) => new FakeAudio(src) as unknown as HTMLAudioElement });
  app.fetch.on("POST /control", { status: 202, json: {} });
  inLab("Mouth");
  await settle();
  let unlocks = 0;
  app.rt.audio.unlock = () => { unlocks++; };
  await user.type(within(section("Give it a line")).getByRole("textbox", { name: /line/i }), "test");
  await user.click(within(section("Give it a line")).getByRole("button", { name: "Preview in this tab" }));
  await settle();
  assert.equal(unlocks, 1, "the press started the silent clip");
  const id = String(bodyOf(app.fetch.callsTo("POST /control").at(-1)).id);
  FakeAudio.refuse = true;
  frame(app, "voice.utterance", { id, seq: 0, text: "test", emotion: "neutral", route: ["dashboard"], preview: true, durationMs: 10, envelopeHz: 30, envelope: [0], audioUrl: "x", sampleRate: 24000 });
  await settle();
  FakeAudio.refuse = false;
  assert.match(section("What happened").textContent!, /Not spoken: the browser refused to play the preview in this tab\./);
  assert.equal(app.rt.audio.state.get().blocked, false);
  assert.equal(app.rt.audio.state.get().enabled, false);
});

// @spec DASH-BODY-UI-023, DASH-BODY-LAB-017
test("the Send to specific outputs disclosure narrows the say to the checked outputs", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/mouth");
  inLab("Mouth");
  const give = section("Give it a line");
  await user.click(within(give).getByText("Send to specific outputs"));
  await user.click(within(give).getByRole("checkbox", { name: /^file\b/ }));
  await user.click(within(give).getByRole("checkbox", { name: /^http\b/ }));
  await user.type(within(give).getByRole("textbox", { name: /line/i }), "archived");
  await user.click(within(give).getByRole("button", { name: "Say on stream" }));
  await settle();
  assert.deepEqual(sayOf(app.fetch.callsTo("POST /control")[0]), { cmd: "say", text: "archived", route: ["file", "http"] });
});

// @spec DASH-BODY-LAB-019
test("while the co-host is muted, or a pausable unit reports paused, the Mouth lab says operator lines are still spoken", async () => {
  const note = /The co-host is muted\. Lines you send from here are still spoken: an operator line overrides mute\./;
  const { app, unmount } = boot("#body/mouth");
  inLab("Mouth");
  assert.doesNotMatch(document.querySelector("main")!.textContent!, note);
  frame(app, "control", { cmd: "mute" });
  assert.match(document.querySelector("main")!.textContent!, note);
  frame(app, "control", { cmd: "unmute" });
  assert.doesNotMatch(document.querySelector("main")!.textContent!, note);
  unmount();
  const paused = boot("#body/mouth", (a) => a.fetch.on("GET /services/manifest", { json: { units: MANIFEST } }));
  inLab("Mouth");
  await settle();
  act(() => { services(paused.app, { cortex: { detail: "paused" } }); });
  assert.match(document.querySelector("main")!.textContent!, note);
});

// @spec DASH-BODY-LAB-020
test("Outputs lists each running mouth output from mouth's heartbeat with a live switch, and a gain for Discord, sent with POST /mouth/routing", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/mouth", (a) => a.fetch.on("POST /mouth/routing", { status: 204 }));
  inLab("Mouth");
  act(() => { services(app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":-3},"file":{"enabled":false}}' } }); });
  const outputs = section("Outputs");
  const discord = within(outputs).getByRole("switch", { name: /discord/i }) as HTMLInputElement;
  const file = within(outputs).getByRole("switch", { name: /file/i }) as HTMLInputElement;
  assert.equal(discord.checked, true);
  assert.equal(file.checked, false);
  assert.equal(within(outputs).queryByRole("switch", { name: /http/i }), null, "only running outputs are listed");
  assert.ok(within(outputs).getByRole("slider", { name: /gain/i }), "Discord has its gain");
  await user.click(file);
  await settle();
  assert.deepEqual(bodyOf(app.fetch.callsTo("POST /mouth/routing")[0]), { outputs: { file: { enabled: true } } });
});

// @spec DASH-BODY-LAB-021, DASH-SAY-UI-054
test("the Avatar section shows the face drawn from avatar.state, the driver and its connection, and the emotion with its note", () => {
  const { app } = boot("#body/mouth");
  inLab("Mouth");
  frame(app, "avatar.state", { driver: "vmc", connected: true, headX: 0, headY: 0, headZ: 0, blink: 0, eyeX: 0, eyeY: 0, mouthOpen: 0, mouthSmile: 0, emotion: "happy" });
  const avatar = section("Avatar");
  assert.ok(within(avatar).getByRole("img", { name: /^Avatar preview/ }));
  assert.match(avatar.textContent!, /vmc connected/);
  assert.match(avatar.textContent!, /happy/);
  assert.match(avatar.textContent!, /Mirrors what the avatar driver receives/);
});

// @spec DASH-AV-AVS-010, DASH-BODY-LAB-021
test("under the browser driver the Avatar section shows the renderer line", async () => {
  const { app } = boot("#body/mouth", (a) => a.fetch.on("GET /avatar/renderer", { json: { state: "live", driver: "browser", fps: 30, applied: { model: null, configuredModel: "", zoom: 1, offsetY: 0, turn: 0 }, pages: [{ sentFps: 30, model: null, since: 0 }], previews: 0, maxPages: 8, maxPreviews: 4 } }));
  inLab("Mouth");
  frame(app, "avatar.state", { driver: "browser", connected: true, headX: 0, headY: 0, headZ: 0, blink: 0, eyeX: 0, eyeY: 0, mouthOpen: 0, mouthSmile: 0, emotion: "neutral" });
  await act(async () => { await new Promise((r) => setTimeout(r, 50)); });
  assert.equal(within(section("Avatar")).queryByText(/^Renderer:/)?.textContent, "Renderer: 1 page · 30 fps");
});

// --- Ears and Eyes (LAB-030, 031, 040, 041, UI-034, UI-036) -----------------------------------------------------------------------

// @spec DASH-BODY-LAB-030, DASH-BODY-UI-034
test("the Ears lab's Where to listen offers an audio file picker that states its limit and sends with POST /inject/audio", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/ears", (a) => { a.fetch.on("GET /config/dashboard", { status: 500, text: "boom" }); a.fetch.on("POST /inject/audio", { status: 202, json: { id: "r1" } }); });
  inLab("Ears");
  await settle();
  const listen = section("Where to listen");
  assert.match(listen.textContent!, /25 MiB/, "the default limit when the read fails");
  const input = listen.querySelector<HTMLInputElement>("input[type=file]")!;
  assert.ok(input, "a real file input");
  await user.upload(input, new File(["x"], "clip.wav", { type: "audio/wav" }));
  await user.click(within(listen).getByRole("button", { name: /Send/ }));
  await settle();
  assert.equal(app.fetch.calls.filter((c) => c.method === "POST" && c.path.startsWith("/inject/audio")).length, 1);
});

// @spec DASH-BODY-UI-034
test("a file over the limit is refused beside the picker before any request", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/eyes", (a) => a.fetch.on("GET /config/dashboard", { json: { section: "dashboard", etag: "e", keys: { "inject.max_image_bytes": { value: 1024 * 1024 }, "inject.max_audio_bytes": { value: 1024 * 1024 } } } }));
  inLab("Eyes");
  await settle();
  const frameSection = section("Show it a frame");
  assert.match(frameSection.textContent!, /1 MiB/);
  const big = new File(["x"], "big.png", { type: "image/png" });
  Object.defineProperty(big, "size", { value: 2 * 1024 * 1024 });
  await user.upload(frameSection.querySelector<HTMLInputElement>("input[type=file]")!, big);
  await user.click(within(frameSection).getByRole("button", { name: /Send/ }));
  await settle();
  assert.equal(app.fetch.calls.filter((c) => c.path.startsWith("/inject/image")).length, 0);
  assert.match(frameSection.textContent!, /larger|too large|limit/i);
});

// @spec DASH-BODY-UI-036
test("where MediaRecorder and getUserMedia exist, the Ears lab offers a record button", () => {
  const g = globalThis as { MediaRecorder?: unknown };
  const nav = navigator as unknown as { mediaDevices?: unknown };
  const had = { rec: g.MediaRecorder, dev: nav.mediaDevices };
  g.MediaRecorder = function FakeRecorder() { /* never constructed: only its presence is read */ };
  Object.defineProperty(navigator, "mediaDevices", { value: { getUserMedia: async () => ({ getTracks: () => [] }) }, configurable: true });
  try {
    boot("#body/ears");
    inLab("Ears");
    assert.ok(within(section("Where to listen")).getByRole("button", { name: /record/i }));
  } finally {
    g.MediaRecorder = had.rec;
    Object.defineProperty(navigator, "mediaDevices", { value: had.dev, configurable: true });
  }
});

// @spec DASH-BODY-LAB-031
test("What the ears heard shows the latest partial as a guess the next replaces, then each speech.heard with its source", () => {
  const { app } = boot("#body/ears");
  inLab("Ears");
  frame(app, "speech.partial", { text: "hel", source: "mic" });
  frame(app, "speech.partial", { text: "hello th", source: "mic" });
  const heard = section("What the ears heard");
  assert.match(heard.textContent!, /hello th/);
  assert.doesNotMatch(heard.textContent!, /\bhel\b/);
  frame(app, "speech.heard", { speaker: "ada", text: "hello there", source: "discord" });
  assert.match(heard.textContent!, /hello there/);
  assert.match(heard.textContent!, /discord/);
});

// @spec DASH-BODY-LAB-040
test("the Eyes lab's Show it a frame offers the image picker (PNG, JPEG, WebP) and a Store in memory switch", () => {
  boot("#body/eyes");
  inLab("Eyes");
  const s = section("Show it a frame");
  assert.equal(s.querySelector<HTMLInputElement>("input[type=file]")?.accept, "image/png,image/jpeg,image/webp");
  assert.equal((within(s).getByRole("switch", { name: "Store in memory" }) as HTMLInputElement).checked, false);
});

// @spec DASH-BODY-LAB-041, DASH-BODY-LAB-002
test("What the eyes saw shows each vision.summary with whether the screen changed, and links to the vision settings", () => {
  const { app } = boot("#body/eyes");
  inLab("Eyes");
  frame(app, "vision.summary", { text: "a cat on a keyboard", changed: true });
  const saw = section("What the eyes saw");
  assert.match(saw.textContent!, /a cat on a keyboard/);
  assert.match(saw.textContent!, /changed/i);
  assert.match(settingsLink(saw) ?? "", /^#settings\/vision/);
});

// --- Spine (LAB-050, 051, 052) ----------------------------------------------------------------------------------------------------

// @spec DASH-BODY-LAB-050
test("the Spine lab sends a raw event: a unit with bus test inputs, one of its types and an editable JSON sample, via POST /inject/event", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/spine", (a) => { a.fetch.on("GET /services/manifest", { json: { units: MANIFEST } }); a.fetch.on("POST /inject/event", { status: 202, json: { id: "9-0" } }); });
  inLab("Spine");
  await settle();
  const raw = section("Send a raw event to one part");
  const unit = within(raw).getByRole("combobox", { name: /unit/i }) as HTMLSelectElement;
  const offered = [...unit.options].map((o) => o.value);
  assert.ok(offered.includes("salience") && offered.includes("cortex"), "units that declare a bus type");
  assert.ok(!offered.includes("chat") && !offered.includes("memory"), "units with no bus test input are not offered");
  await user.selectOptions(unit, "cortex");
  const type = within(raw).getByRole("combobox", { name: /type/i }) as HTMLSelectElement;
  assert.deepEqual([...type.options].map((o) => o.value), ["attention.focus"]);
  assert.ok(within(raw).getByRole("textbox", { name: /JSON/i }));
  await user.click(within(raw).getByRole("button", { name: /Send/ }));
  await settle();
  const body = bodyOf(app.fetch.callsTo("POST /inject/event")[0]);
  assert.equal(body.unit, "cortex");
  assert.equal(body.type, "attention.focus");
});

// @spec DASH-BODY-UI-078, DASH-BODY-LAB-050
test("#body/spine?unit=<unit>&type=<type> opens the Spine lab with that unit and type chosen in its raw event form", async () => {
  boot("#body/spine?unit=salience&type=speech.heard", (a) => a.fetch.on("GET /services/manifest", { json: { units: MANIFEST } }));
  inLab("Spine");
  await settle();
  const raw = section("Send a raw event to one part");
  assert.equal((within(raw).getByRole("combobox", { name: /unit/i }) as HTMLSelectElement).value, "salience");
  assert.equal((within(raw).getByRole("combobox", { name: /type/i }) as HTMLSelectElement).value, "speech.heard", "not the unit's first type");
  assert.match((within(raw).getByRole("textbox", { name: /JSON/i }) as HTMLTextAreaElement).value, /"speaker"/, "the type's sample");
});

// @spec DASH-BODY-UI-078, DASH-BODY-LAB-050
test("a unit or type the manifest does not offer falls back to the first unit and that unit's first type", async () => {
  const { unmount } = boot("#body/spine?unit=nope&type=nope.type", (a) => a.fetch.on("GET /services/manifest", { json: { units: MANIFEST } }));
  await settle();
  let raw = section("Send a raw event to one part");
  const unit = within(raw).getByRole("combobox", { name: /unit/i }) as HTMLSelectElement;
  assert.equal(unit.value, unit.options[0]!.value, "the first offered unit");
  unmount();
  boot("#body/spine?unit=salience&type=attention.focus", (a) => a.fetch.on("GET /services/manifest", { json: { units: MANIFEST } }));
  await settle();
  raw = section("Send a raw event to one part");
  assert.equal((within(raw).getByRole("combobox", { name: /unit/i }) as HTMLSelectElement).value, "salience");
  assert.equal((within(raw).getByRole("combobox", { name: /type/i }) as HTMLSelectElement).value, "chat.message", "a type salience does not declare falls back to its first");
});

// @spec DASH-BODY-UI-078
test("choosing a unit or type in the raw event form keeps the hash's unit and type in step", async () => {
  const user = userEvent.setup();
  boot("#body/spine?unit=salience&type=speech.heard", (a) => a.fetch.on("GET /services/manifest", { json: { units: MANIFEST } }));
  await settle();
  const raw = section("Send a raw event to one part");
  await user.selectOptions(within(raw).getByRole("combobox", { name: /type/i }), "vision.summary");
  assert.equal(location.hash, "#body/spine?unit=salience&type=vision.summary");
  await user.selectOptions(within(raw).getByRole("combobox", { name: /unit/i }), "cortex");
  assert.equal(location.hash, "#body/spine?unit=cortex&type=attention.focus");
});

// @spec DASH-BODY-LAB-051
test("Follow one line lists every event of a pasted line id, in order", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/spine");
  inLab("Spine");
  frame(app, "brain.say", { id: "L1", text: "hi", emotion: "happy", reason: "chat" });
  frame(app, "chat.message", { user: "ada", text: "noise" });
  frame(app, "voice.utterance", { id: "L1", seq: 0, durationMs: 900 });
  frame(app, "voice.playing", { id: "L1", seq: 0, sink: "discord" });
  frame(app, "voice.playing", { id: "L2", seq: 0, sink: "discord" });
  const follow = section("Follow one line");
  await user.type(within(follow).getByRole("textbox", { name: /line id/i }), "L1");
  const items = within(follow).getAllByRole("listitem").map((li) => li.textContent ?? "");
  assert.equal(items.length, 3);
  assert.match(items[0]!, /brain\.say|Co-host/);
  assert.match(items[2]!, /discord/);
});

// @spec DASH-BODY-LAB-052
test("the Spine lab shows the bus reachability and the services on the bus", () => {
  const { app } = boot("#body/spine");
  inLab("Spine");
  const main = () => document.querySelector("main")!.textContent!;
  assert.match(main(), /connected/i);
  assert.match(main(), /salience/);
  act(() => { app.socket().message({ type: "stack", state: "up", docker: { ok: true }, bus: "unreachable", action: null, last: null, services: [] }); });
  assert.match(main(), /unreachable/i);
});

// --- Nerves (LAB-060, 061, UI-009) ------------------------------------------------------------------------------------------------

// @spec DASH-BODY-LAB-060
test("Connections to the outside shows chat and the Discord connector with their status and heartbeat detail", () => {
  const { app } = boot("#body/nerves");
  inLab("Nerves");
  act(() => { services(app, { "connector-discord": { state: "degraded", detail: "voice channel empty" } }); });
  const c = section("Connections to the outside");
  assert.match(c.textContent!, /chat/);
  assert.match(c.textContent!, /connector-discord|Discord/);
  assert.match(c.textContent!, /voice channel empty/);
  assert.match(c.textContent!, /Degraded/);
});

// @spec DASH-BODY-UI-009
test("Pretend to be a viewer holds the text test input, sent through the real pipeline as chat", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/nerves", (a) => a.fetch.on("POST /inject/text", { status: 202, json: { id: "r1" } }));
  inLab("Nerves");
  const p = section("Pretend to be a viewer");
  within(p).getByRole("textbox", { name: /Viewer name/ });
  assert.deepEqual([...(within(p).getByRole("combobox", { name: "Platform" }) as HTMLSelectElement).options].map((o) => o.value), ["twitch", "youtube", "discord"]);
  assert.ok(within(p).getByRole("switch", { name: "Moderator" }) && within(p).getByRole("switch", { name: "Subscriber" }));
  assert.equal((within(p).getByRole("switch", { name: "Store in memory" }) as HTMLInputElement).checked, false);
  assert.match(p.textContent!, /Advanced: skip perception and publish straight to the bus/);
  assert.match(p.textContent!, /real|aloud/i);
  await user.type(within(p).getByRole("textbox", { name: /message/i }), "hi co-host");
  await user.click(within(p).getAllByRole("button", { name: "Send" })[0]!);
  await settle();
  const body = bodyOf(app.fetch.callsTo("POST /inject/text")[0]);
  assert.equal(body.level, "service");
  assert.equal(body.as, "chat");
  assert.equal(body.text, "hi co-host");
});

// @spec DASH-BODY-LAB-061
test("Pretend to be a viewer also takes a clip sent as if spoken in the Discord channel", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/nerves", (a) => a.fetch.on("POST /inject/audio", { status: 202, json: { id: "r1" } }));
  inLab("Nerves");
  const p = section("Pretend to be a viewer");
  const clip = [...p.querySelectorAll<HTMLInputElement>("input[type=file]")].find((i) => i.accept === "" || i.accept.startsWith("audio"));
  assert.ok(clip, "an audio clip picker");
  await user.upload(clip, new File(["x"], "clip.ogg", { type: "audio/ogg" }));
  const send = within(clip.closest("form") ?? p).getAllByRole("button", { name: /Send/ }).at(-1)!;
  await user.click(send);
  await settle();
  assert.ok(app.fetch.calls.some((c) => c.method === "POST" && c.path === "/inject/audio?target=connector-discord"));
});

// --- Brain and its lobes (LAB-070 to LAB-132, UI-028) -----------------------------------------------------------------------------

// @spec DASH-BODY-LAB-070
test("the Brain lab describes the lobes and has one tile per lobe that opens its lab", async () => {
  const user = userEvent.setup();
  boot("#body/brain");
  inLab("Brain");
  const main = document.querySelector("main")!;
  for (const name of ["Thinking", "Attention", "Mood", "Persona", "Short-term memory", "Long-term memory"]) {
    assert.ok(within(main).getAllByRole("button", { name: new RegExp(`^${name}\\b`) }).length >= 1, name);
  }
  const lab = screen.getByRole("heading", { level: 1 }).closest("section, article, div")!;
  await user.click(within(lab as HTMLElement).getByRole("button", { name: /^Persona\b/ }));
  assert.equal(location.hash, "#body/brain/persona");
});

// @spec DASH-BODY-LAB-080, DASH-BODY-LAB-002
test("the Thinking lab's Model section shows the language-model settings and links to them on the Settings screen", () => {
  boot("#body/brain/thinking");
  inLab("Thinking");
  assert.ok(settingsLink(section("Model")), "a link to the Settings section");
});

// @spec DASH-BODY-LAB-081, DASH-BODY-LAB-090
test("Thinking and Attention offer the test input: chat through the real pipeline, or chat, speech or vision onto the bus", () => {
  for (const [hash, name] of [["#body/brain/thinking", "Give it something to react to"], ["#body/brain/attention", "Would the co-host answer this?"]] as const) {
    const { unmount } = boot(hash);
    const s = section(name);
    assert.ok(within(s).getByRole("textbox", { name: /message/i }), hash);
    assert.match(s.textContent!, /Advanced: skip perception and publish straight to the bus/, hash);
    unmount();
  }
});

// @spec DASH-BODY-LAB-082
test("What the brain did shows the latest brain.status, each brain.say with its reason and clauses, and the tool rows", () => {
  const { app } = boot("#body/brain/thinking");
  inLab("Thinking");
  frame(app, "brain.status", { state: "thinking", detail: "reading chat" });
  frame(app, "brain.say", { id: "L9", text: "First part.", emotion: "happy", reason: "chat mention", seq: 0 });
  frame(app, "brain.clause", { id: "L9", seq: 1, text: "Second part." });
  frame(app, "tool.request", { id: "t1", tool: "weather", arguments: {}, origin: "chat" });
  const did = section("What the brain did");
  assert.match(did.textContent!, /reading chat/);
  assert.match(did.textContent!, /chat mention/);
  assert.match(did.textContent!, /First part\. Second part\./);
  assert.match(did.textContent!, /weather/);
});

// @spec DASH-BODY-LAB-083
test("a line with timing stamps shows one bar per stage they measure; a line without stamps shows none", () => {
  const { app } = boot("#body/brain/thinking");
  inLab("Thinking");
  frame(app, "brain.say", { id: "op", text: "operator line", emotion: "neutral", reason: "operator" });
  const did = section("What the brain did");
  const stageBars = () => within(did).queryAllByRole("listitem").map((li) => li.getAttribute("aria-label") ?? "").filter((l) => /^(recall and lookups|model|critic|tools)\b/i.test(l));
  assert.equal(stageBars().length, 0, "no stamps, no bars");
  frame(app, "brain.say", { id: "L1", text: "a reply", emotion: "happy", reason: "chat", timing: { focusedAt: 1000, llmStartedAt: 1100, llmEndedAt: 1900, criticEndedAt: 2000 } });
  const bars = stageBars();
  assert.deepEqual(bars, ["recall and lookups 100 ms", "model 800 ms", "critic 100 ms"], "one labelled bar per measured stage, in order; no tools bar without tool stamps");
  frame(app, "brain.say", { id: "L2", text: "with a tool", emotion: "happy", reason: "chat", timing: { focusedAt: 0, llmStartedAt: 50, llmEndedAt: 650, toolStartedAt: 200, toolEndedAt: 500 } });
  assert.ok(stageBars().includes("tools 300 ms"), `a tools bar: ${stageBars().join(" | ")}`);
});

/** The Attention lab's line saying what attention did with the last test input. */
const attentionDid = () => within(section("Would the co-host answer this?")).getByRole("status", { name: "What attention did" });
async function sendAttention(app: TestApp, user: ReturnType<typeof userEvent.setup>, bus: boolean) {
  const s = section("Would the co-host answer this?");
  await user.type(within(s).getByRole("textbox", { name: /message/i }), "hey Coco");
  if (bus) await user.click(within(s).getByRole("radio", { name: "Bus only" }));
  await user.click(within(s).getByRole("button", { name: "Send" }));
  await settle();
  assert.equal(app.fetch.callsTo("POST /inject/text").length, 1);
}

// @spec DASH-BODY-LAB-092
test("at bus level the Attention lab shows the attention.focus naming the answer's bus id, and no other focus", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/attention", (a) => a.fetch.on("POST /inject/text", { status: 202, json: { id: "9-0" } }));
  inLab("Attention");
  await sendAttention(app, user, true);
  assert.match(attentionDid().textContent!, /waiting/i);
  frame(app, "attention.focus", { reason: "engaged", score: 0.4, focus: { kind: "chat", who: "eve", text: "other line", mention: false, eventId: "8-0" } });
  assert.doesNotMatch(attentionDid().textContent!, /other line/);
  frame(app, "attention.focus", { reason: "mentioned", score: 0.9, focus: { kind: "chat", who: "injected_viewer", text: "hey Coco", mention: true, eventId: "9-0" } });
  assert.match(attentionDid().textContent!, /mentioned/);
  assert.match(attentionDid().textContent!, /hey Coco/);
});

// @spec DASH-BODY-LAB-092
test("through the real pipeline the Attention lab follows the eventId of chat's inject.result, matching a focus that came first", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/attention", (a) => a.fetch.on("POST /inject/text", { status: 202, json: { id: "req-1" } }));
  inLab("Attention");
  await sendAttention(app, user, false);
  frame(app, "attention.focus", { reason: "mentioned", score: 0.8, focus: { kind: "chat", who: "injected_viewer", text: "hey Coco", mention: true, eventId: "5-0" } });
  assert.doesNotMatch(attentionDid().textContent!, /mentioned/, "not matched before the event's id is known");
  frame(app, "inject.result", { id: "req-1", ok: true, eventId: "5-0" });
  assert.match(attentionDid().textContent!, /mentioned/);
});

// @spec DASH-BODY-LAB-092
test("when no attention.focus names the event within 10 s of learning its id, the Attention lab says none followed", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/attention", (a) => a.fetch.on("POST /inject/text", { status: 202, json: { id: "9-0" } }));
  inLab("Attention");
  await sendAttention(app, user, true);
  act(() => app.clock.tick(9_999));
  assert.doesNotMatch(attentionDid().textContent!, /none followed/);
  act(() => app.clock.tick(1));
  assert.match(attentionDid().textContent!, /none followed/);
  frame(app, "attention.focus", { reason: "late", score: 0.9, focus: { kind: "chat", text: "hey Coco", mention: false, eventId: "9-0" } });
  assert.match(attentionDid().textContent!, /none followed/, "a focus after the wait changes nothing");
});

// @spec DASH-BODY-LAB-092
test("a new send clears what the Attention lab showed for the last one", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/attention", (a) => a.fetch.on("POST /inject/text", { status: 202, json: { id: "9-0" } }));
  inLab("Attention");
  await sendAttention(app, user, true);
  frame(app, "attention.focus", { reason: "mentioned", score: 0.9, focus: { kind: "chat", text: "hey Coco", mention: true, eventId: "9-0" } });
  assert.match(attentionDid().textContent!, /mentioned/);
  app.fetch.on("POST /inject/text", { status: 202, json: { id: "10-0" } });
  const s = section("Would the co-host answer this?");
  await user.click(within(s).getByRole("button", { name: "Send" }));
  await settle();
  assert.doesNotMatch(attentionDid().textContent!, /mentioned/, "the last send's focus is gone");
  assert.match(attentionDid().textContent!, /waiting/i);
});

// @spec DASH-BODY-LAB-091, DASH-BODY-LAB-002
test("the Attention lab's Barge-in section links to the salience settings", () => {
  boot("#body/brain/attention");
  inLab("Attention");
  assert.match(settingsLink(section("Barge-in")) ?? "", /^#settings\/brain\.salience/);
});

// @spec DASH-BODY-LAB-100
test("Mood right now shows the latest affect.state's valence, arousal and mood word", () => {
  const { app } = boot("#body/brain/mood");
  inLab("Mood");
  frame(app, "affect.state", { valence: 0.25, arousal: 0.75, mood: "excited" });
  const now = section("Mood right now");
  assert.match(now.textContent!, /0\.25/);
  assert.match(now.textContent!, /0\.75/);
  assert.match(now.textContent!, /excited/);
});

// @spec DASH-BODY-LAB-101, DASH-BODY-LAB-002
test("What moved it lists the affect.state events seen, newest first, then the affect settings", () => {
  const { app } = boot("#body/brain/mood");
  inLab("Mood");
  frame(app, "affect.state", { valence: 0.1, arousal: 0.2, mood: "calm", cause: "said: first" });
  frame(app, "affect.state", { valence: 0.3, arousal: 0.4, mood: "happy", cause: "sub: ada" });
  const moved = section("What moved it");
  const text = moved.textContent!;
  assert.ok(text.indexOf("sub: ada") >= 0 && text.indexOf("sub: ada") < text.indexOf("said: first"), "newest first");
  assert.ok(settingsLink(moved), "the affect settings link");
});

// @spec DASH-BODY-LAB-110
test("the Persona lab is the personality editor, loaded from GET /personality", async () => {
  boot("#body/brain/persona", (a) => a.fetch.on("GET /personality", { text: "# Coco\nfriendly" }));
  inLab("Persona");
  await settle();
  const editor = screen.getByRole("textbox", { name: /personality/i }) as HTMLTextAreaElement;
  assert.equal(editor.value, "# Coco\nfriendly");
  assert.ok(screen.getByRole("button", { name: /Save/ }));
});

// @spec DASH-BODY-LAB-120, DASH-BODY-UI-028, DASH-BODY-LAB-002
test("Short-term memory shows the working-memory settings and the Wipe context section, sent only on confirmation", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/short-term-memory");
  inLab("Short-term memory");
  assert.match(settingsLink(section("What the brain has in view")) ?? "", /^#settings\/brain/);
  const wipe = section("Wipe context");
  assert.match(wipe.textContent!, /The co-host forgets the current conversation\. Viewer notes are kept\./);
  const btn = within(wipe).getByRole("button", { name: "Wipe context" });
  assert.match(btn.className, /danger/);
  await user.click(btn);
  const dialog = screen.getByRole("dialog");
  assert.match(dialog.textContent!, /forgets the current conversation/);
  assert.match(dialog.textContent!, /Viewer notes are kept/);
  assert.equal(app.fetch.callsTo("POST /control").length, 0, "nothing sent before confirming");
  await user.click(within(dialog).getByRole("button", { name: "Wipe context" }));
  await settle();
  assert.deepEqual(bodyOf(app.fetch.callsTo("POST /control")[0]), { cmd: "forget_context" });
});

// @spec DASH-BODY-LAB-130
test("the Long-term memory lab's viewer search opens #viewers?q=<text>", async () => {
  const user = userEvent.setup();
  boot("#body/brain/long-term-memory");
  inLab("Long-term memory");
  const s = section("What it knows about a viewer");
  await user.type(within(s).getByRole("searchbox"), "ada lovelace{Enter}");
  assert.equal(location.hash, "#viewers?q=ada%20lovelace");
});

// @spec DASH-BODY-LAB-131
test("Recall test sends a memory.recall.request to memory with POST /inject/event and shows the reply matched by its id", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/long-term-memory", (a) => a.fetch.on("POST /inject/event", { status: 202, json: { id: "9-0" } }));
  inLab("Long-term memory");
  const s = section("Recall test");
  await user.type(within(s).getByRole("textbox"), "who likes chess");
  await user.click(within(s).getByRole("button", { name: /Send|Recall/ }));
  await settle();
  const body = bodyOf(app.fetch.callsTo("POST /inject/event")[0]);
  assert.equal(body.unit, "memory");
  assert.equal(body.type, "memory.recall.request");
  const id = (body.data as { id?: string }).id;
  assert.ok(id, "the request carries an id");
  assert.equal((body.data as { query?: string }).query, "who likes chess");
  frame(app, "memory.recall.reply", { id: "someone-else", memories: [{ ts: 1, kind: "note", who: "Bo", text: "not this one" }] });
  frame(app, "memory.recall.reply", { id, memories: [{ ts: 1, kind: "note", who: "Ada", text: "plays chess" }] });
  assert.match(s.textContent!, /Ada: plays chess/);
  assert.doesNotMatch(s.textContent!, /not this one/);
});

// @spec DASH-BODY-LAB-132
test("Consolidation offers Run consolidation pass while the stack is stopped after a stop that finished ok", () => {
  const { app } = boot("#body/brain/long-term-memory");
  inLab("Long-term memory");
  assert.equal(within(section("Consolidation")).queryByRole("button", { name: "Run consolidation pass" }), null, "not while the stack runs");
  act(() => { app.socket().message({ type: "stack", state: "down", docker: { ok: true }, bus: "connected", action: null, last: { kind: "stop", ok: true, finishedAt: 1 }, services: [] }); });
  assert.ok(within(section("Consolidation")).getByRole("button", { name: "Run consolidation pass" }));
});

const stackFrame = (over: Record<string, unknown> = {}) => ({ type: "stack", state: "down", docker: { ok: true }, bus: "connected", action: null, last: null, services: [], ...over });

// @spec DASH-BODY-LAB-133
test("the Long-term memory lab's Re-embed section offers Re-embed memory with its explanation, the stack card's dialog and conditions, and posts /stack/reembed", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/long-term-memory", (a) => a.fetch.on("POST /stack/reembed", { status: 202, json: { ok: true, action: "reembed" } }));
  inLab("Long-term memory");
  assert.ok(regionNames().indexOf("Re-embed") > regionNames().indexOf("Consolidation"), "beside Consolidation");
  const re = () => section("Re-embed");
  const btn = () => within(re()).getByRole("button", { name: "Re-embed memory" }) as HTMLButtonElement;
  assert.match(re().textContent!, /Every stored memory is embedded again with the configured embedder/);
  assert.match(re().textContent!, /needed after the embedder was changed to one with another vector size/);
  act(() => { app.socket().message(stackFrame({ state: "up", services: [{ service: "memory", status: "running" }] })); });
  assert.equal(btn().disabled, true);
  assert.match(re().textContent!, /Stop the memory service first/);
  act(() => { app.socket().message(stackFrame({ state: "starting", action: { kind: "launch", phase: "waiting", startedAt: 1 } })); });
  assert.equal(btn().disabled, true, "while an action runs");
  act(() => { app.socket().message(stackFrame({ state: "docker-unavailable", docker: { ok: false, detail: "no docker" } })); });
  assert.equal(within(re()).queryByRole("button", { name: "Re-embed memory" }), null, "not offered while Docker is unavailable");
  act(() => { app.socket().message(stackFrame({ services: [{ service: "memory", status: "exited" }] })); });
  assert.equal(btn().disabled, false);
  assert.doesNotMatch(re().textContent!, /Stop the memory service first/);
  await user.click(btn());
  const dialog = screen.getByRole("dialog", { name: "Re-embed the memory store?" });
  assert.match(dialog.textContent!, /Every stored memory is embedded again with the configured embedder/);
  assert.match(dialog.textContent!, /another vector size/);
  assert.match(dialog.textContent!, /up to 30 minutes/);
  assert.equal(app.fetch.callsTo("POST /stack/reembed").length, 0, "nothing sent before confirming");
  await user.click(within(dialog).getByRole("button", { name: "Re-embed memory" }));
  await settle();
  assert.equal(app.fetch.callsTo("POST /stack/reembed").length, 1);
  assert.match(re().textContent!, /Re-embed started/);
  assert.ok((WIRING["long-term-memory"] ?? []).some((e) => e.call.startsWith("POST /stack/reembed") && e.status === "Exists today"));
});

// @spec DASH-BODY-LAB-111
test("the Persona lab's Reflection section offers Run reflection pass with its explanation, the stack card's dialog and conditions, posts /stack/reflect and words the outcome", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/persona", (a) => {
    a.fetch.on("GET /personality", { text: "# Coco\n" });
    a.fetch.on("POST /stack/reflect", { status: 202, json: { ok: true, action: "reflect" } });
  });
  inLab("Persona");
  await settle();
  assert.ok(regionNames().indexOf("Reflection") > regionNames().indexOf("Who the co-host is"), "beside the personality editor");
  const rf = () => section("Reflection");
  const btn = () => within(rf()).getByRole("button", { name: "Run reflection pass" }) as HTMLButtonElement;
  assert.match(rf().textContent!, /The co-host reads its recent memories and may rewrite the block of the personality the pass owns/);
  act(() => { app.socket().message(stackFrame({ state: "up", services: [{ service: "memory", status: "running" }] })); });
  assert.equal(btn().disabled, true);
  assert.match(rf().textContent!, /Stop the memory service first/);
  act(() => { app.socket().message(stackFrame({ state: "docker-unavailable", docker: { ok: false } })); });
  assert.equal(within(rf()).queryByRole("button", { name: "Run reflection pass" }), null, "not offered while Docker is unavailable");
  act(() => { app.socket().message(stackFrame()); });
  assert.equal(btn().disabled, false);
  await user.click(btn());
  const dialog = screen.getByRole("dialog", { name: "Run the reflection pass?" });
  assert.match(dialog.textContent!, /may rewrite the block of the personality the pass owns/);
  assert.match(dialog.textContent!, /up to 30 minutes/);
  await user.click(within(dialog).getByRole("button", { name: "Run reflection pass" }));
  await settle();
  assert.equal(app.fetch.callsTo("POST /stack/reflect").length, 1);
  assert.match(rf().textContent!, /Reflection started/);
  act(() => { app.socket().message(stackFrame({ action: { kind: "reflect", phase: "running", startedAt: 1 } })); });
  assert.equal(btn().disabled, true, "while it runs");
  act(() => { app.socket().message(stackFrame({ last: { kind: "reflect", ok: true, personality: "none", finishedAt: 5 } })); });
  await settle();
  assert.match(rf().textContent!, /Reflection finished: the personality needed no change/);
  assert.ok((WIRING.persona ?? []).some((e) => e.call.startsWith("POST /stack/reflect") && e.status === "Exists today"));
});

// @spec DASH-SET-041, DASH-BODY-LAB-110
test("in the Persona lab an editor with no unsaved text reads the personality again when a reflect's block was applied", async () => {
  const { app } = boot("#body/brain/persona", (a) => a.fetch.on("GET /personality", { text: "# Coco\n" }));
  inLab("Persona");
  await settle();
  const editor = () => screen.getByRole("textbox", { name: /personality/i }) as HTMLTextAreaElement;
  assert.equal(editor().value, "# Coco\n");
  app.fetch.on("GET /personality", { text: "# Coco\n\n## Learned\n- likes tea\n" });
  act(() => { app.socket().message(stackFrame({ last: { kind: "reflect", ok: true, personality: "applied", finishedAt: 7 } })); });
  await settle();
  await settle();
  assert.equal(editor().value, "# Coco\n\n## Learned\n- likes tea\n");
  assert.equal(app.fetch.callsTo("GET /personality").length, 2);
});

// --- Every lab (LAB-001) ----------------------------------------------------------------------------------------------------------

// @spec DASH-BODY-LAB-001
test("a lab action that gets a 401 opens the Access dialog and reports beside itself", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/short-term-memory", (a) => a.fetch.on("POST /control", { status: 401, text: "unauthorized" }));
  inLab("Short-term memory");
  await user.click(within(section("Wipe context")).getByRole("button", { name: "Wipe context" }));
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Wipe context" }));
  await settle();
  const accessDialog = screen.getAllByRole("dialog").find((d) => /token|Access/i.test(d.textContent ?? ""));
  assert.ok(accessDialog, "the Access dialog opened");
  assert.equal(app.fetch.callsTo("POST /control").length, 1);
  await user.click(within(accessDialog).getByRole("button", { name: "Cancel" }));
  await settle();
  const outcome = within(section("Wipe context")).queryAllByRole("status").concat(within(section("Wipe context")).queryAllByRole("alert"))
    .concat(screen.getAllByRole("dialog").flatMap((d) => within(d).queryAllByRole("alert")));
  assert.ok(outcome.some((o) => /401|unauthori[sz]ed|token|locked/i.test(o.textContent ?? "")), "the failure is reported beside the action");
});

// @spec DASH-BODY-020
test("a lab's feed shows only its part's rows", () => {
  const { app } = boot("#body/nerves");
  inLab("Nerves");
  frame(app, "chat.message", { user: "ada", text: "hi" });
  frame(app, "vision.summary", { text: "a red car" });
  frame(app, "chat.removed", { id: "m1" });
  assert.equal(rows().length, 2);
  assert.doesNotMatch(rows().map((r) => r.textContent).join(" "), /red car/, "the vision row is not the Nerves lab's");
  go("#body");
  assert.equal(rows().length, 2, "the overview shows chat.message and vision.summary, not chat.removed");
  assert.match(rows().map((r) => r.textContent).join(" "), /red car/);
});

// @spec DASH-BODY-046, DASH-BODY-LAB-031
test("the Ears lab keeps what it heard while it is open, even after the feed has dropped those rows", () => {
  const { app } = boot("#body/ears");
  inLab("Ears");
  frame(app, "speech.heard", { speaker: "ada", text: "kept line", source: "discord" });
  for (let i = 0; i < 310; i++) frame(app, "brain.status", { state: `s${i}` });
  assert.match(section("What the ears heard").textContent!, /kept line/);
});

// @spec DASH-BODY-046, DASH-BODY-LAB-131
test("the recall reply stays shown after the feed has dropped it", async () => {
  const user = userEvent.setup();
  const { app } = boot("#body/brain/long-term-memory", (a) => a.fetch.on("POST /inject/event", { status: 202, json: { id: "9-0" } }));
  inLab("Long-term memory");
  const s = section("Recall test");
  await user.type(within(s).getByRole("textbox"), "chess");
  await user.click(within(s).getByRole("button", { name: /Send/ }));
  await settle();
  const id = (JSON.parse(app.fetch.callsTo("POST /inject/event")[0]!.body!) as { data: { id: string } }).data.id;
  frame(app, "memory.recall.reply", { id, memories: [{ ts: 1, kind: "note", who: "Ada", text: "plays chess" }] });
  for (let i = 0; i < 320; i++) frame(app, "memory.recall.reply", { id: `other${i}`, memories: [] });
  assert.match(s.textContent!, /Ada: plays chess/);
});

// --- The Discord gain (DASH-BODY-LAB-020) ---------------------------------------------------------------------------------------------

function bootGain(reply?: Parameters<ReturnType<typeof boot>["app"]["fetch"]["on"]>[1]) {
  const r = boot("#body/mouth", (a) => a.fetch.on("POST /mouth/routing", reply ?? { status: 204 }));
  act(() => { services(r.app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":-3}}' } }); });
  const gain = () => within(section("Outputs")).getByRole("slider", { name: /gain/i }) as HTMLInputElement;
  const posts = () => r.app.fetch.callsTo("POST /mouth/routing").map((c) => JSON.parse(c.body!) as unknown);
  return { ...r, gain, posts };
}
const wait = (ms: number) => act(async () => { await new Promise((res) => setTimeout(res, ms)); });

// @spec DASH-BODY-LAB-020
test("dragging the gain sends one request, 250 ms after the last move, with the last value", async () => {
  const { gain, posts } = bootGain();
  for (const v of ["-5", "-6", "-7", "-8"]) fireEvent.change(gain(), { target: { value: v } });
  assert.equal(gain().value, "-8", "the slider follows the drag");
  assert.equal(posts().length, 0, "nothing while dragging");
  await wait(300);
  assert.deepEqual(posts(), [{ outputs: { discord: { gain_db: -8 } } }]);
});

// @spec DASH-BODY-LAB-020
test("releasing the gain commits at once", async () => {
  const { gain, posts } = bootGain();
  fireEvent.change(gain(), { target: { value: "2" } });
  fireEvent.pointerUp(gain());
  await settle();
  assert.deepEqual(posts(), [{ outputs: { discord: { gain_db: 2 } } }]);
  await wait(300);
  assert.equal(posts().length, 1, "the debounce does not send it again");
});

// @spec DASH-BODY-LAB-020
test("one gain request at a time: a value set while one is in flight is sent after it, the last one only", async () => {
  let release!: () => void;
  const { gain, posts } = bootGain(() => new Promise((r) => { release = () => r({ status: 204 }); }));
  fireEvent.change(gain(), { target: { value: "1" } });
  fireEvent.pointerUp(gain());
  await settle();
  fireEvent.change(gain(), { target: { value: "4" } });
  fireEvent.pointerUp(gain());
  fireEvent.change(gain(), { target: { value: "5" } });
  fireEvent.pointerUp(gain());
  await settle();
  assert.equal(posts().length, 1, "the second waits for the first");
  await act(async () => { release(); });
  await settle();
  assert.deepEqual(posts().map((p) => (p as { outputs: { discord: { gain_db: number } } }).outputs.discord.gain_db), [1, 5]);
});

// @spec DASH-BODY-LAB-020
test("a gain that is not a number in -40 to 12 is never sent", async () => {
  const { posts } = bootGain();
  const box = within(section("Outputs")).getByRole("spinbutton", { name: /gain/i });
  fireEvent.change(box, { target: { value: "99" } });
  fireEvent.blur(box);
  fireEvent.change(box, { target: { value: "" } });
  fireEvent.blur(box);
  await wait(300);
  assert.equal(posts().length, 0);
});

// @spec DASH-BODY-LAB-020
test("once mouth's heartbeat reports the sent gain, the slider follows the heartbeat again", async () => {
  const { app, gain } = bootGain();
  fireEvent.change(gain(), { target: { value: "-10" } });
  fireEvent.pointerUp(gain());
  await settle();
  act(() => { services(app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":-10}}' } }); });
  act(() => { services(app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":6}}' } }); });
  assert.equal(gain().value, "6", "the local value was cleared when the heartbeat caught up");
});

// @spec DASH-BODY-LAB-020
test("after a failed gain send, sending the same value again goes out, and the slider shows the reported value", async () => {
  let fail = true;
  const { gain, posts } = bootGain(() => (fail ? { status: 500, text: "boom" } : { status: 204 }));
  fireEvent.change(gain(), { target: { value: "-12" } });
  fireEvent.pointerUp(gain());
  await settle();
  assert.equal(posts().length, 1);
  assert.equal(gain().value, "-3", "a failed send drops the local value: the slider shows what mouth reports");
  fail = false;
  fireEvent.change(gain(), { target: { value: "-12" } });
  fireEvent.pointerUp(gain());
  await settle();
  assert.deepEqual(posts().map((p) => (p as { outputs: { discord: { gain_db: number } } }).outputs.discord.gain_db), [-12, -12]);
});

// @spec DASH-BODY-LAB-020
test("a value sent before is sent again after the gain changed elsewhere", async () => {
  const { app, gain, posts } = bootGain();
  fireEvent.change(gain(), { target: { value: "-10" } });
  fireEvent.pointerUp(gain());
  await settle();
  act(() => { services(app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":-10}}' } }); });
  act(() => { services(app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":0}}' } }); });
  fireEvent.change(gain(), { target: { value: "-10" } });
  fireEvent.pointerUp(gain());
  await settle();
  assert.deepEqual(posts().map((p) => (p as { outputs: { discord: { gain_db: number } } }).outputs.discord.gain_db), [-10, -10]);
});

// @spec DASH-BODY-LAB-020
test("a gain the heartbeat reports before its request resolves still gives way to the heartbeat", async () => {
  let release!: () => void;
  const { app, gain } = bootGain(() => new Promise((r) => { release = () => r({ status: 204 }); }));
  fireEvent.change(gain(), { target: { value: "-10" } });
  fireEvent.pointerUp(gain());
  await settle();
  act(() => { services(app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":-10}}' } }); });
  await act(async () => { release(); });
  await settle();
  act(() => { services(app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":0}}' } }); });
  assert.equal(gain().value, "0");
});

// @spec DASH-BODY-LAB-020
test("dragging back to the reported gain while another value is accepted but not yet reported sends it", async () => {
  const { app, gain, posts } = bootGain();
  act(() => { services(app, { mouth: { detail: 'routing {"discord":{"enabled":true,"gain_db":0}}' } }); });
  fireEvent.change(gain(), { target: { value: "-10" } });
  fireEvent.pointerUp(gain());
  await settle();
  fireEvent.change(gain(), { target: { value: "0" } });
  fireEvent.pointerUp(gain());
  await settle();
  assert.deepEqual(posts().map((p) => (p as { outputs: { discord: { gain_db: number } } }).outputs.discord.gain_db), [-10, 0]);
});
