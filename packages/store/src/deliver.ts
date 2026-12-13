/**
 * The credentials message of a unit (settings-store STORE-DLV-002): what the control plane hands a started unit in memory, never on disk.
 * Built in the Rust crate, because only the store can decrypt; carried by the app, and by the unit runner of `@cohost/control` for the one unit it starts.
 */
import type { UnitSettings } from "@cohost/config";
import { MAX_MESSAGE_BYTES as GENERATED_MAX, POCKET_TOKEN_PATH as GENERATED_POCKET } from "../../../build/native/store.constants.js";
import { StoreError } from "./errors.js";
import type { Store } from "./store.js";

/** The largest message a unit accepts, bytes (STORE-DLV-002; `@cohost/shared` refuses a larger one). */
export const MAX_MESSAGE_BYTES: number = GENERATED_MAX;

/** The credential the `tts-pocket` container receives as `/run/cohost/hf_token` (STORE-DLV-006). */
export const POCKET_TOKEN_PATH: string = GENERATED_POCKET;

/** A unit's credentials message (STORE-DLV-002). */
export interface CredentialsMessage {
  format: 1;
  unit: string;
  revision: number;
  credentials: Record<string, string>;
  state_key?: string;
}

/** Whether `unit` gets a credentials message: it declares a secret path or a state key (STORE-DLV-002). */
export function getsMessage(unit: Pick<UnitSettings, "secrets" | "stateKey">): boolean {
  return unit.secrets.length > 0 || unit.stateKey;
}

/** The message of the unit `unitId`, or undefined for a unit that declares no secret path and no state key (STORE-DLV-002, STORE-STATE-001). */
// @spec STORE-DLV-002, STORE-STATE-001
export function credentialsMessage(store: Store, unitId: string): CredentialsMessage | undefined {
  return store.credentialsMessage(unitId) as CredentialsMessage | undefined;
}

/** The message's text, refused when it is larger than `MAX_MESSAGE_BYTES` (the error names the unit, never a value). */
export function messageText(message: CredentialsMessage): string {
  const text = JSON.stringify(message);
  if (Buffer.byteLength(text, "utf8") > MAX_MESSAGE_BYTES) throw new StoreError("usage", `the credentials message of ${message.unit} is larger than ${MAX_MESSAGE_BYTES} bytes`);
  return text;
}

/** The Pocket engine's token (STORE-DLV-006): `voice.pocket.hf_token`, or the empty string when the store holds none. */
// @spec STORE-DLV-006
export function pocketToken(store: Store): string { return store.pocketToken(); }
