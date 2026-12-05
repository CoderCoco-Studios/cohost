/**
 * The reflection pass's personality outbox (settings-store STORE-OUT-001): `reflect` cannot write the settings store, so it
 * leaves the whole new personality text here with the SHA-256 of the text it started from, and a store-owning program applies
 * it when the stored document still has that hash (STORE-OUT-002).
 */
import { nativeOutboxPath, nativeReadPersonalityOutbox, nativeSha256Hex, nativeWritePersonalityOutbox } from "./native.js";
import { dataDir } from "./paths.js";

/** The outbox's content: `base` the SHA-256 (hex) of the personality the pass read, `text` the whole new personality. */
export interface PersonalityOutbox { base: string; text: string }

/** The SHA-256 of a text's UTF-8 bytes, as lower-case hex. */
export const sha256Hex = (text: string): string => nativeSha256Hex(text);

/** `<data>/memory/personality-outbox.json`. */
export const outboxPath = (data: string = dataDir()): string => nativeOutboxPath(data);

/**
 * Writes `{base, text}` to the outbox with mode 0600 through a rename, `base` the SHA-256 of `readText`, the personality the
 * pass read from its projection, and `text` the new whole text. Returns the file written. A text that holds an unpaired UTF-16
 * surrogate is refused, and nothing is written (STORE-OUT-003).
 */
// @spec STORE-OUT-001, STORE-OUT-003
export function writePersonalityOutbox(readText: string, text: string, data: string = dataDir()): string {
  return nativeWritePersonalityOutbox(readText, text, data);
}

/** The outbox at `file` (default the outbox path), or undefined when there is none; one that is not `{base, text}` throws naming the file. */
// @spec STORE-OUT-002
export function readPersonalityOutbox(data: string = dataDir(), file: string = outboxPath(data)): PersonalityOutbox | undefined {
  return nativeReadPersonalityOutbox(data, file);
}
