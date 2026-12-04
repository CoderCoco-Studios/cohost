/**
 * Projections (settings-store STORE-PROJ-*): what a unit may read of the settings, written as plain JSON for the unit's container to
 * mount read-only at `/app/config` and for a host-run unit to read through its `--config-dir` argument. Which units get one, what
 * each holds and the writing are the Rust crate's; a projection holds only the sections and documents the unit declares, never a credential.
 */
import { join } from "node:path";
import type { Projection, UnitSettings } from "@cohost/config";
import { binding, call, json } from "./native.js";
import type { Store } from "./store.js";

/** What a projection is written for: a unit's id and Compose name, and the sections and documents it declares. */
export type ProjectionUnit = Pick<UnitSettings, "id" | "composeName" | "config" | "documents">;

/** The projection of the `models` container (STORE-PROJ-005): the sections `ollamaModels` reads, no document. */
export const MODELS_PROJECTION: ProjectionUnit = json<ProjectionUnit[]>(binding.projectedUnits()).at(-1)!;

/** The directory every projection is written under: `data/projections` under the workspace root `root` (STORE-PROJ-002). */
export const projectionsDir = (root: string): string => join(root, "data", "projections");
/** One unit's projection directory, the one its container mounts at `/app/config`. */
export const projectionDir = (root: string, composeName: string): string => join(projectionsDir(root), composeName);

/** The units that get a projection: every unit that declares a section or a document, then the `models` container. */
export function projectedUnits(): ProjectionUnit[] { return json(call(() => binding.projectedUnits())); }

/** The projection of `unit` from the store (STORE-PROJ-001). */
// @spec STORE-PROJ-001
export function projectionOf(store: Store, unit: ProjectionUnit): Projection { return store.projectionOf(unit) as Projection; }

/**
 * Writes the projections of `only` (default every projected unit, STORE-PROJ-003) under the workspace root `root`, from one read
 * transaction (STORE-PROJ-002).
 */
// @spec STORE-PROJ-002, STORE-PROJ-003, STORE-PROJ-005, DEPLOY-SECRET-010
export function writeProjections(store: Store, root: string, only?: readonly ProjectionUnit[]): void { store.writeProjections(root, only); }

/** The projections of every unit that declares the `personality` document (STORE-PROJ-006, STORE-OUT-002). */
export function personalityUnits(): ProjectionUnit[] { return json(call(() => binding.personalityUnits())); }

/** The projections of every unit that declares the `expressions` document (STORE-PROJ-007): the ones an emotion map save rewrites. */
// @spec STORE-PROJ-007
export function expressionsUnits(): ProjectionUnit[] { return json(call(() => binding.expressionsUnits())); }
