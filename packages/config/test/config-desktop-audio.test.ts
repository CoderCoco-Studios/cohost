import { test } from "node:test";
import assert from "node:assert/strict";
import { PRESENTATION, SECTION_PATHS, parseYaml, safeParseConfig, sectionKeyPaths } from "../src/index.js";
import { MINIMAL_YAML, captureWarnings, exampleYaml, isolateEnv, loadSettings } from "./helpers/config-sandbox.js";
import { SERVICE_MANIFEST } from "./helpers/control-manifest.js";

// The `desktop_audio` section: what the app reads on the host to start the desktop audio helper (config design, Schema: key groups).

isolateEnv();

const baseCfg = () => ({
  cohost: { name: "a", streamer: "b" }, llm: { model: "m", embed_model: "e" }, vision: { model: "v", obs: {} }, chat: { twitch: {} },
  voice: {}, avatar: { vtube_studio: { host: "h" }, vmc: { host: "h" } }, ears: {}, dashboard: {}, brain: {},
});
const parse = (desktop_audio: unknown) => safeParseConfig({ ...baseCfg(), desktop_audio });
const sectionOf = (input: unknown) => {
  const r = parse(input);
  assert.ok(r.success, JSON.stringify(r.error?.issues));
  return (r.data as unknown as { desktop_audio: { autostart: boolean; device: string } }).desktop_audio;
};
const issuePaths = (input: unknown): string[] => {
  const r = parse(input);
  return r.success ? [] : r.error.issues.map((i) => i.path.join("."));
};

// @spec CFG-SCH-122
test("desktop_audio is an optional section read by no unit: autostart defaults to false and device to the empty string", () => {
  const without = safeParseConfig(baseCfg());
  assert.ok(without.success, "settings without the section load");
  assert.deepEqual((without.data as unknown as { desktop_audio: unknown }).desktop_audio, { autostart: false, device: "" }, "with the defaults");
  assert.deepEqual(sectionOf({}), { autostart: false, device: "" });
  assert.deepEqual(sectionOf({ autostart: true, device: "alsa_output.usb-headset.monitor" }), { autostart: true, device: "alsa_output.usb-headset.monitor" });
  for (const v of ["yes", 1, "true"]) assert.deepEqual(issuePaths({ autostart: v }), ["desktop_audio.autostart"], String(v));
  for (const v of [1, true, ["a"]]) assert.deepEqual(issuePaths({ device: v }), ["desktop_audio.device"], String(v));
  assert.ok(SECTION_PATHS.includes("desktop_audio"), "a declared section path");
  assert.deepEqual(sectionKeyPaths("desktop_audio").toSorted(), ["desktop_audio.autostart", "desktop_audio.device"]);
  for (const unit of SERVICE_MANIFEST) assert.ok(!unit.config.includes("desktop_audio"), `${unit.id} does not declare it, so no projection carries it`);
});

// @spec CFG-SCH-122
test("a desktop_audio.device longer than 256 characters or holding a control character fails naming the key", () => {
  assert.equal(sectionOf({ device: "d".repeat(256) }).device.length, 256);
  assert.deepEqual(issuePaths({ device: "d".repeat(257) }), ["desktop_audio.device"]);
  for (const v of ["a\nb", "a\u0000b", "\tsink", "a\u007fb", "a\u0085b", "a\u001bb"]) assert.deepEqual(issuePaths({ device: v }), ["desktop_audio.device"], JSON.stringify(v));
  assert.equal(sectionOf({ device: "Monitor of Built-in Audio (2)" }).device, "Monitor of Built-in Audio (2)", "spaces and punctuation are a name");
});

// @spec CFG-PRES-023
test("the desktop_audio section is shown in group Senses as Desktop audio and says what a save does and when each key applies", () => {
  const s = PRESENTATION.sections.desktop_audio;
  assert.ok(s, "desktop_audio has a presentation entry");
  assert.equal(s.group, "Senses");
  assert.equal(s.title, "Desktop audio");
  assert.match(s.about, /app starts and stops the helper/);
  assert.match(s.about, /desktop audio/);
  assert.match(s.about, /ears/);
  assert.match(s.about, /restarts no service/);
  const autostart = PRESENTATION.keys["desktop_audio.autostart"]!.help;
  assert.match(autostart, /starts with the app/);
  assert.match(autostart, /app's next start/);
  const device = PRESENTATION.keys["desktop_audio.device"]!.help;
  assert.match(device, /[Bb]lank captures the default output/);
  assert.match(device, /Linux source name/);
  assert.match(device, /next time the helper starts/);
  for (const text of [s.about, autostart, device]) assert.doesNotMatch(text, /mise run|cohostctl/, "names no task and no command line tool");
});

// @spec CFG-USR-024
test("the shipped example writes the desktop_audio section as commented literals and loads with no warning", () => {
  const text = exampleYaml();
  assert.deepEqual((parseYaml(text) as { desktop_audio?: unknown }).desktop_audio, { autostart: false, device: "" });
  const block = text.slice(text.indexOf("\ndesktop_audio:"));
  for (const k of ["autostart: false", 'device: ""']) {
    const line = block.split("\n").find((l) => l.trim().startsWith(k));
    assert.ok(line && /#\s*\S/.test(line), `${k} carries a comment`);
  }
  const device = block.split("\n").find((l) => l.trim().startsWith("device:"))!;
  assert.match(device, /blank/);
  assert.match(device, /default output's monitor/);
  const warnings = captureWarnings(() => { loadSettings(text); });
  assert.deepEqual(warnings, []);
  assert.equal(loadSettings(MINIMAL_YAML).cohost.name, "Coco");
});

// @spec CFG-PRES-024
test("the help of ears.http.host says the address is for an ears run outside Docker and that the stack's container ignores it", () => {
  const help = PRESENTATION.keys["ears.http.host"]!.help;
  assert.match(help, /outside Docker/);
  assert.match(help, /In the stack's container this setting changes nothing/);
  assert.match(help, /every address of the container/);
  assert.match(help, /publishes the port on this computer only/);
  assert.doesNotMatch(help, /use 0\.0\.0\.0|publish the port\b/);
});
