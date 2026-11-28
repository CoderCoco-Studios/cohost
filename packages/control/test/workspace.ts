import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { COMPOSE_PROFILES, STACK_DEFAULTS, type StackSettings } from "../src/index.js";

/**
 * A throwaway workspace root for tests that build a `ComposeRuntime` or `StackController`: the control plane writes every
 * unit's projection under its working directory before it starts anything (CTRL-RUNTIME-014), so a test must not point it at
 * the real repository.
 */
export const WS = mkdtempSync(join(tmpdir(), "cohost-ws-"));

/** The repository root. */
export const repo = resolve(import.meta.dirname, "..", "..", "..");

/** The observe-scope read of a test: the `stack` defaults with the GPU overlay off, so no test runs a GPU detection. */
export const NO_GPU: StackSettings = { ...STACK_DEFAULTS, gpu: "off" };
export const noGpu = async (): Promise<StackSettings> => NO_GPU;

/** The prefix every Compose command starts with (no GPU overlay). */
export const BASE = ["compose", "-f", "docker-compose.yml"];
/** The prefix of an observe-scope command: every profile (CTRL-STACK-032). */
export const OBSERVE = [...BASE, ...COMPOSE_PROFILES.flatMap((p) => ["--profile", p])];
