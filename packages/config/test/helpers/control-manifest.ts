/**
 * The control plane's manifest as a TypeScript test reads it: `build/native/control.manifest.json`, which the `cohost-control`
 * crate's generate program writes on every `build:native` (control-plane CTRL-MANIFEST-007, native-core CORE-SCH-009). The
 * manifest is Rust; this file is its data, for tests and the dashboard UI's fixtures only.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { repoRoot } from "./mise.js";

export const CONTROL_MANIFEST_PATH = "build/native/control.manifest.json";

export interface UnitTest {
  inputs: readonly string[];
  observe: readonly string[];
}

/** One unit of the manifest, every field; a Compose-only unit has no `pnpmFilter`. */
export interface ServiceDef {
  id: string;
  composeName: string;
  pnpmFilter?: string;
  groups: readonly string[];
  defaultMode: "resume" | "fresh";
  infra: boolean;
  requires: readonly string[];
  isolatedEnv: Readonly<Record<string, string>>;
  config: readonly string[];
  secrets: readonly string[];
  documents: readonly string[];
  stateKey: boolean;
  uses: readonly string[];
  pause: boolean;
  test: UnitTest;
}

/** A unit as `GET /services/manifest` lists it. */
export interface UnitDescriptor {
  id: string;
  config: readonly string[];
  uses: readonly string[];
  requires: readonly string[];
  pause: boolean;
  test: UnitTest;
  infra: boolean;
  defaultMode: "resume" | "fresh";
}

export interface ControlManifest {
  units: readonly ServiceDef[];
  descriptors: readonly UnitDescriptor[];
  appServiceIds: readonly string[];
  oneShots: readonly string[];
  dockerPrograms: readonly string[];
}

let cached: ControlManifest | undefined;

/** The generated file's content; a missing file names the task that writes it. */
export function controlManifest(): ControlManifest {
  if (cached) return cached;
  let text: string;
  try {
    text = readFileSync(join(repoRoot, CONTROL_MANIFEST_PATH), "utf8");
  } catch (err) {
    throw new Error(`cannot read ${CONTROL_MANIFEST_PATH}: run \`mise run build:native\`, which generates it`, { cause: err });
  }
  cached = JSON.parse(text) as ControlManifest;
  return cached;
}

/** Every unit of the manifest, in manifest order. */
export const SERVICE_MANIFEST: readonly ServiceDef[] = controlManifest().units;

/** The unit `id` names, exactly. */
export const findService = (id: string): ServiceDef | undefined => SERVICE_MANIFEST.find((s) => s.id === id);
