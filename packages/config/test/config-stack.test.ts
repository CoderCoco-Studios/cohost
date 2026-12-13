import { test } from "node:test";
import assert from "node:assert/strict";
import { PRESENTATION, parseYaml, safeParseConfig } from "../src/index.js";
import { MINIMAL_YAML, captureWarnings, exampleYaml, isolateEnv, loadSettings } from "./helpers/config-sandbox.js";

// The `stack` section: the Compose choices the control plane makes on the host (config design, Schema: key groups).

isolateEnv();

const baseCfg = () => ({
  cohost: { name: "a", streamer: "b" }, llm: { model: "m", embed_model: "e" }, vision: { model: "v", obs: {} }, chat: { twitch: {} },
  voice: {}, avatar: { vtube_studio: { host: "h" }, vmc: { host: "h" } }, ears: {}, dashboard: {}, brain: {},
});
const parse = (stack: unknown) => safeParseConfig({ ...baseCfg(), stack });
const stackOf = (stack: unknown) => {
  const r = parse(stack);
  assert.ok(r.success, JSON.stringify(r.error?.issues));
  return (r.data as unknown as { stack: { gpu: string; images: { kokoro: string; speaches: string }; docker_bin: string } }).stack;
};
const issuePaths = (stack: unknown): string[] => {
  const r = parse(stack);
  return r.success ? [] : r.error.issues.map((i) => i.path.join("."));
};

// @spec CFG-SCH-115
test("stack is an optional section; stack.gpu is auto, on or off, blank or absent to auto, anything else fails naming the key", () => {
  assert.equal(safeParseConfig(baseCfg()).success, true, "settings without a stack section load");
  assert.equal(stackOf({}).gpu, "auto");
  assert.equal(stackOf({ gpu: "" }).gpu, "auto");
  assert.equal(stackOf({ gpu: null }).gpu, "auto");
  for (const v of ["auto", "on", "off"]) assert.equal(stackOf({ gpu: v }).gpu, v);
  for (const v of ["yes", "ON", "nvidia", 1, true]) assert.deepEqual(issuePaths({ gpu: v }), ["stack.gpu"], String(v));
});

// @spec CFG-SCH-116
test("stack.images.kokoro and stack.images.speaches are blank or a reference with a tag other than latest or a sha256 digest", () => {
  assert.deepEqual(stackOf({}).images, { kokoro: "", speaches: "" });
  const digest = `sha256:${"a1".repeat(32)}`;
  const good = [
    "ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126",
    "ghcr.io/speaches-ai/speaches:0.8.3-cuda",
    "localhost:5000/my/kokoro:dev_1",
    "kokoro:1",
    `ghcr.io/remsky/kokoro-fastapi-cpu@${digest}`,
    `ghcr.io/remsky/kokoro-fastapi-cpu:v0.10.0@${digest}`,
    `${"a".repeat(255 - ":1".length)}:1`,
  ];
  for (const v of good) {
    assert.equal(stackOf({ images: { kokoro: v } }).images.kokoro, v, v);
    assert.equal(stackOf({ images: { speaches: v } }).images.speaches, v, v);
  }
  const bad = [
    "ghcr.io/remsky/kokoro-fastapi-gpu", // no tag or digest
    "ghcr.io/remsky/kokoro-fastapi-gpu:latest",
    "Ghcr.io/Remsky/kokoro:v1", // upper case in the repository path
    "kokoro:v1 ", " kokoro:v1", "kokoro :v1",
    "kokoro@sha256:abc", // a short digest
    `kokoro@sha256:${"A1".repeat(32)}`, // upper-case hex
    `kokoro@md5:${"a1".repeat(16)}`,
    "kokoro:", "kokoro:-x", "kokoro:v1;rm -rf /", "-kokoro:v1", "/kokoro:v1",
    `${"a".repeat(256 - ":1".length)}:1`, // 256 characters
  ];
  for (const v of bad) {
    assert.deepEqual(issuePaths({ images: { kokoro: v } }), ["stack.images.kokoro"], JSON.stringify(v));
    assert.deepEqual(issuePaths({ images: { speaches: v } }), ["stack.images.speaches"], JSON.stringify(v));
  }
});

// @spec CFG-SCH-117
test("stack.docker_bin is auto, docker or docker.exe, blank or absent to auto; a path or any other name fails naming the key", () => {
  assert.equal(stackOf({}).docker_bin, "auto");
  assert.equal(stackOf({ docker_bin: "" }).docker_bin, "auto");
  for (const v of ["auto", "docker", "docker.exe"]) assert.equal(stackOf({ docker_bin: v }).docker_bin, v);
  for (const v of ["/usr/bin/docker", "podman", "Docker", "docker.EXE", "C:\\docker.exe", "sh"]) assert.deepEqual(issuePaths({ docker_bin: v }), ["stack.docker_bin"], v);
});

// @spec CFG-PRES-022
test("the stack section is shown in group System as Stack, says when each key applies, and explains every key", () => {
  const s = PRESENTATION.sections.stack;
  assert.ok(s, "stack has a presentation entry");
  assert.equal(s.group, "System");
  assert.equal(s.title, "Stack");
  assert.match(s.about, /docker_bin|Docker program/i);
  assert.match(s.about, /next Docker command/);
  assert.match(s.about, /next command that creates or starts a container/);
  for (const w of ["Launch", "Rebuild", "Start", "Restart", "the run of a one-shot"]) assert.ok(s.about.includes(w), `about names ${w}`);
  assert.doesNotMatch(s.about, /cohostctl|mise run|infra:/, "names no command and no task");
  assert.match(s.about, /restarts nothing/);
  for (const k of ["stack.gpu", "stack.images.kokoro", "stack.images.speaches", "stack.docker_bin"]) assert.ok(PRESENTATION.keys[k]?.help, k);
  const kokoro = PRESENTATION.keys["stack.images.kokoro"]!.help;
  assert.match(kokoro, /blank|empty/i);
  assert.match(kokoro, /Compose file/);
  assert.ok(kokoro.includes("ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126"), kokoro);
  assert.match(kokoro, /GTX 9xx|GTX 10xx/);
  assert.match(kokoro, /R570/);
  const options = (k: string) => {
    const w = PRESENTATION.keys[k]!.widget;
    assert.equal(w?.type, "options", k);
    return w?.type === "options" ? w.options : [];
  };
  assert.deepEqual(options("stack.gpu").map((o) => o.value), ["auto", "on", "off"]);
  assert.deepEqual(options("stack.docker_bin").map((o) => o.value), ["auto", "docker", "docker.exe"]);
  for (const o of [...options("stack.gpu"), ...options("stack.docker_bin")]) assert.ok(o.label.length > o.value.length, `${o.value} has a plain-language label`);
  assert.equal(PRESENTATION.keys["stack.gpu"]!.sensitive, undefined);
});

// @spec CFG-USR-023
test("the shipped example writes the stack section as commented literals and loads with no warning", () => {
  const text = exampleYaml();
  const stack = (parseYaml(text) as { stack?: unknown }).stack;
  assert.deepEqual(stack, { gpu: "auto", images: { kokoro: "", speaches: "" }, docker_bin: "auto" });
  const block = text.slice(text.indexOf("\nstack:"));
  for (const k of ["gpu: auto", 'kokoro: ""', 'speaches: ""', "docker_bin: auto"]) {
    const line = block.split("\n").find((l) => l.trim().startsWith(k));
    assert.ok(line && /#\s*\S/.test(line), `${k} carries a comment`);
  }
  const gpu = block.split("\n").find((l) => l.trim().startsWith("gpu:"))!;
  assert.match(gpu, /NVIDIA/);
  const kokoro = block.split("\n").find((l) => l.trim().startsWith("kokoro:"))!;
  assert.match(kokoro, /CUDA 12\.6|cu126/);
  const warnings = captureWarnings(() => { loadSettings(text); });
  assert.deepEqual(warnings, []);
  assert.equal(loadSettings(MINIMAL_YAML).cohost.name, "Coco");
});
