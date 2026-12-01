/**
 * The master key's text forms and the recovery-key notice's outlets. The key file, its checks and the encryption of a value are the Rust
 * crate `cohost-store`'s (native-core); this file holds what the facade's callers name.
 */
import { binding, call, json } from "./native.js";
import { KEY_PREFIX as GENERATED_KEY_PREFIX } from "../../../build/native/store.constants.js";

/** The prefix of the key file's one line, and of the recovery key, which is the same text (STORE-KEY-001). */
export const KEY_PREFIX: string = GENERATED_KEY_PREFIX;

/** The key file's text for `key`: `cohost-key-1:` and the key in base64url without padding. */
export const formatKey = (key: Buffer): string => `${KEY_PREFIX}${key.toString("base64url")}`;

/** The 32-byte key a key file's text or a recovery key holds, or undefined when the text is not of that form. */
export function parseKey(text: string): Buffer | undefined {
  const key = binding.parseKey(text);
  return key === null ? undefined : Buffer.from(key, "base64url");
}

/** The key id: the first 16 lowercase hex digits of HMAC-SHA256 keyed with the key of `cohost/key-id/v1` (STORE-KEY-004). */
// @spec STORE-KEY-004
export const keyId = (key: Buffer): string => call(() => binding.keyId(key.toString("base64url")));

/**
 * Creates the master key file with a new random key, or, when another program created it first, reads that program's key
 * (STORE-KEY-002). Returns the key and whether this call made it.
 */
// @spec STORE-KEY-002
export function createKeyFile(file: string): { key: Buffer; created: boolean } {
  const r = json<{ key: string; created: boolean }>(call(() => binding.createKeyFile(file)));
  return { key: Buffer.from(r.key, "base64url"), created: r.created };
}

/**
 * Where the recovery-key notice goes: standard output when it is a terminal (`write`), and the pointer that replaces the key
 * otherwise on standard error (`warn`), so a redirected standard output (`config:export > file`) never receives it.
 */
export interface NoticeOut { isTTY?: boolean | undefined; write(text: string): unknown; warn(text: string): unknown }
