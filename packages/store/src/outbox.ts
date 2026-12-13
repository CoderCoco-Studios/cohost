import { dataDir } from "@cohost/config";
import type { Store } from "./store.js";

/** What applying the reflection outbox did (STORE-OUT-002): nothing to apply, applied, or kept, with a message saying why. */
export type OutboxResult =
  | { outcome: "none" }
  | { outcome: "applied"; revision: number }
  | { outcome: "kept"; reason: "conflict" | "invalid"; message: string };

/** The part of the store the applier uses. */
export type OutboxStore = Pick<Store, "applyPersonalityOutbox">;

/**
 * Applies the reflection pass's outbox (STORE-OUT-002): claims it by renaming it, writes its `text` as the `personality` document only
 * when the SHA-256 of the current personality equals its `base` and the store has not changed, then deletes it; otherwise puts it back
 * and reports why. The caller rewrites the personality projections after an apply.
 */
// @spec STORE-OUT-002
export function applyPersonalityOutbox(store: OutboxStore, data: string = dataDir()): OutboxResult {
  return store.applyPersonalityOutbox(data) as OutboxResult;
}
