// The files generated from the Rust schema (CORE-SCH-002 to CORE-SCH-004): the constants, the JSON Schema and the types.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { COHOST_CONFIG_VERSION, EMOTIONS } from "../../../build/native/constants.js";
import { CONFIG_SECTIONS, DEFAULT_VISION_PROMPT, LOG_LEVELS, SECRET_PATHS } from "../src/index.js";
import type { Config, Emotion } from "../src/index.js";
import { repoRoot } from "./helpers/mise.js";

// The types the package exports are the generated ones: a value of the generated shape is a `Config`, and an emotion is one of the nine.
const emotion: Emotion = EMOTIONS[0];
const thinking: Config["avatar"]["driver"] = "null";
void [emotion, thinking];

// @spec CORE-SCH-002, CORE-SCH-004
test("the generated constants are the nine emotions, the log levels, the secret paths and the default vision prompt", () => {
  assert.deepEqual([...EMOTIONS], ["neutral", "happy", "laugh", "surprised", "smug", "sad", "angry", "confused", "think"]);
  assert.deepEqual([...LOG_LEVELS], ["fatal", "error", "warn", "info", "debug", "trace", "silent"]);
  assert.ok(SECRET_PATHS.includes("tools.servers.*.token") && SECRET_PATHS.length === 17);
  assert.match(DEFAULT_VISION_PROMPT, /reply exactly: SAME$/);
  assert.match(COHOST_CONFIG_VERSION, /^\d+\.\d+\.\d+$/);
});

// @spec CORE-SCH-002
test("the generated JSON Schema describes every top-level section and its bounds and defaults", () => {
  const doc = JSON.parse(readFileSync(join(repoRoot, "build/native/config.schema.json"), "utf8")) as { properties: Record<string, { properties?: Record<string, { default?: unknown; minimum?: number; maximum?: number; enum?: string[] }> }>; required: string[]; additionalProperties: unknown };
  assert.deepEqual(Object.keys(doc.properties), [...CONFIG_SECTIONS]);
  assert.deepEqual(doc.required, ["cohost", "llm", "vision", "chat", "brain", "voice", "avatar", "ears", "dashboard"], "the required sections are those with no default");
  assert.equal(doc.additionalProperties, false);
  assert.equal(doc.properties["dashboard"]!.properties!["port"]!.default, 3000);
  assert.equal(doc.properties["dashboard"]!.properties!["port"]!.maximum, 65535);
  assert.deepEqual(doc.properties["logging"]!.properties!["level"]!.enum, [...LOG_LEVELS]);
});
