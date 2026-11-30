// The files generated from the Rust schema (CORE-SCH-002 to CORE-SCH-004) against the zod schema they replace: the constants
// are equal, the generated types and the zod-inferred types are assignable to each other, and the JSON Schema has the sections.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { COHOST_CONFIG_VERSION, DEFAULT_VISION_PROMPT, EMOTIONS, LOG_LEVELS, SECRET_PATHS } from "../../../build/native/constants.js";
import type { Config as GeneratedConfig, Emotion as GeneratedEmotion } from "../../../build/native/config.js";
import { ConfigSchema, DEFAULT_VISION_PROMPT as TS_PROMPT, EMOTIONS as TS_EMOTIONS, LOG_LEVELS as TS_LOG_LEVELS, SECRET_PATHS as TS_SECRET_PATHS } from "../src/index.js";
import type { Config as ZodConfig, Emotion as ZodEmotion } from "../src/index.js";
import { repoRoot } from "./helpers/mise.js";

// The two directions of assignability: each type accepts every value of the other. A difference in a key's name, type or
// optionality makes one of these two lines fail to compile (the typecheck of the tests), not only a run.
const toZod = (c: GeneratedConfig): ZodConfig => c;
const toGenerated = (c: ZodConfig): GeneratedConfig => c;
const emotionToZod = (e: GeneratedEmotion): ZodEmotion => e;
const emotionToGenerated = (e: ZodEmotion): GeneratedEmotion => e;
void [toZod, toGenerated, emotionToZod, emotionToGenerated];

// @spec CORE-SCH-002, CORE-SCH-004
test("the generated constants equal the TypeScript ones", () => {
  assert.deepEqual([...EMOTIONS], [...TS_EMOTIONS]);
  assert.deepEqual([...LOG_LEVELS], [...TS_LOG_LEVELS]);
  assert.deepEqual([...SECRET_PATHS], [...TS_SECRET_PATHS]);
  assert.equal(DEFAULT_VISION_PROMPT, TS_PROMPT);
  assert.match(COHOST_CONFIG_VERSION, /^\d+\.\d+\.\d+$/);
});

// @spec CORE-SCH-002
test("the generated JSON Schema describes every top-level section and its bounds and defaults", () => {
  const doc = JSON.parse(readFileSync(join(repoRoot, "build/native/config.schema.json"), "utf8")) as { properties: Record<string, { properties?: Record<string, { default?: unknown; minimum?: number; maximum?: number; enum?: string[] }> }>; required: string[]; additionalProperties: unknown };
  assert.deepEqual(Object.keys(doc.properties), Object.keys(ConfigSchema.shape));
  assert.deepEqual(doc.required, ["cohost", "llm", "vision", "chat", "brain", "voice", "avatar", "ears", "dashboard"], "the required sections are those with no default");
  assert.ok(!doc.required.includes("network") && !doc.required.includes("stack"), "network and stack are optional");
  assert.equal(doc.additionalProperties, false);
  assert.equal(doc.properties["dashboard"]!.properties!["port"]!.default, 3000);
  assert.equal(doc.properties["dashboard"]!.properties!["port"]!.maximum, 65535);
  assert.deepEqual(doc.properties["logging"]!.properties!["level"]!.enum, [...TS_LOG_LEVELS]);
});
