/**
 * The presentation table: everything the Settings screen needs to name and explain a setting, beside the schema it
 * describes. Data only: it holds no value and no default. A test (`presentation.test.ts`) fails when a section or key of
 * the schema has no entry here, or an entry here names something the schema does not have, so a new setting cannot ship
 * unexplained. `sectionPresentation` (editor.ts) joins this table to what `GET /config/schema` serves, and `sectionJsonSchema`
 * uses each key's `help` as its JSON Schema `description`, so help has this one source.
 *
 * Writing help: one or two plain sentences an operator who is not a programmer can act on: what the setting changes in what
 * the co-host does, and what a higher or lower, on or off value means. Read the code that consumes the key before writing it.
 */
// @spec CFG-PRES-001, CFG-PRES-012, CFG-PRES-013, CFG-PRES-002, CFG-PRES-003, CFG-PRES-004, CFG-PRES-005, CFG-PRES-006, CFG-PRES-009, CFG-PRES-010, CFG-PRES-011, CFG-SCH-026

import { nativePresentation } from "./native.js";

const TABLE = nativePresentation();

/** The sidebar groups of the Settings screen, in order. */
export const GROUPS = TABLE.groups as unknown as readonly ["Identity", "Brain", "Senses", "Voice and body", "System"];
export type Group = (typeof GROUPS)[number];

export type ModelKind = "chat" | "small" | "vision" | "embed" | "stt";

/** A control hint from a closed set; the page treats any other as absent. */
export type Widget =
  | { type: "timezone" }
  | { type: "voice" }
  | { type: "sources" }
  | { type: "textarea" }
  | { type: "model"; kind: ModelKind }
  | { type: "options"; options: { value: string; label: string }[] }
  | { type: "mcp-servers" }
  | { type: "tool-list" }
  /** The `.vrm` models in the dashboard's model store, chosen by name. */
  | { type: "avatar-model" }
  /**
   * A number between the key's schema minimum and maximum, moved by a slider. `step` is the slider's step; the page takes
   * the integer step of an integer key and 0.01 or 0.05 otherwise when it is absent.
   */
  | { type: "slider"; step?: number };

/** One property of an array-of-objects key's item. */
export interface ItemPresentation { help: string; label?: string; unit?: string }

export interface KeyPresentation {
  /** One or two plain sentences: what the setting changes and what a higher or lower, on or off value means. */
  help: string;
  /** Display name when the key name is not plain. */
  label?: string;
  /** `ms`, `bytes`, `days` and the like. */
  unit?: string;
  widget?: Widget;
  /** Only on an array of objects: the help of each property of an item. */
  items?: Record<string, ItemPresentation>;
  /** The key decides where a secret-bearing or private request goes, so changing it needs the control token. */
  sensitive?: true;
}

export interface SectionPresentation {
  title: string;
  group: Group;
  about: string;
  /** Another section whose screen shows this one. */
  page?: string;
  /** Only `renderer`: its keys apply to a running unit without a restart (CFG-LOAD-008). */
  live?: true;
}

/** The declared sections, in screen order: each top-level key of the schema except `brain`, plus the brain parts. */
export const SECTION_PATHS: readonly string[] = TABLE.sectionPaths;

/** The table (`crates/cohost-config/src/presentation.json`), as the crate holds it. */
export const PRESENTATION: { sections: Record<string, SectionPresentation>; keys: Record<string, KeyPresentation> } = { sections: TABLE.sections as Record<string, SectionPresentation>, keys: TABLE.keys as Record<string, KeyPresentation> };
