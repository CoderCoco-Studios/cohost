/** The control token's facade (STORE-TOK-*): the scrypt verifier, the bearer check and the listener key are the Rust crate's. */
import { binding, call, callAsync, json } from "./native.js";
import { EARS_LISTENER_LABEL as GENERATED_LABEL, MIN_TOKEN_LENGTH as GENERATED_MIN, TOKEN_SCRYPT as GENERATED_SCRYPT } from "../../../build/native/store.constants.js";

/** The shortest control token the store accepts, after trimming (control-plane CTRL-CONFIG-001). */
export const MIN_TOKEN_LENGTH: number = GENERATED_MIN;

/** The scrypt parameters of the token verifier. */
export const TOKEN_SCRYPT = GENERATED_SCRYPT;

/** `meta.token_verifier` (STORE-TOK-002). */
export interface TokenVerifier { alg: "scrypt"; N: number; r: number; p: number; maxmem: number; salt: string; hash: string }

/** A new control token: 32 random bytes in base64url, 43 characters (STORE-TOK-001). */
export const generateToken = (): string => call(() => binding.generateToken());

/** The verifier of `token` (already trimmed) with a new 16-byte salt (STORE-TOK-002). */
// @spec STORE-TOK-002
export const makeVerifier = (token: string): TokenVerifier => json<TokenVerifier>(call(() => binding.makeVerifier(token)));

/** The verifier `meta.token_verifier` holds, or undefined when the text is not one. */
export function parseVerifier(text: string | undefined): TokenVerifier | undefined {
  if (text === undefined) return undefined;
  const v = call(() => binding.parseVerifier(text));
  return v === null ? undefined : json<TokenVerifier>(v);
}

/** The label the ears listener key is an HMAC of (control-plane CTRL-RUNTIME-017). */
export const EARS_LISTENER_LABEL: string = GENERATED_LABEL;

/** The ears listener key: HMAC-SHA256 keyed with the trimmed token of `EARS_LISTENER_LABEL`, 64 lowercase hex (CTRL-RUNTIME-017). */
// @spec STORE-TOK-002
export const earsListenerKey = (token: string): string => call(() => binding.earsListenerKey(token));

/** What a bearer check answers: verified, refused, or not run because too many checks are waiting. */
export type BearerResult = "ok" | "bad" | "busy";

/**
 * Checks presented bearer values against the verifier (STORE-TOK-003): scrypt in the addon, one computation at a time with at most four
 * waiting, a fifth answered `busy` at once, and the last four values that verified remembered. The checks run on a thread of the
 * checker's own, never on Node's shared thread pool (STORE-TOK-006).
 */
// @spec STORE-TOK-003, STORE-TOK-006
export class BearerChecker {
  static readonly MAX_WAITING = 4;
  static readonly MAX_REMEMBERED = 4;
  private readonly native = new binding.NativeChecker();

  /** `verifier` returns the stored verifier's text each time a check starts. */
  constructor(private readonly verifier: () => string | undefined) {}

  check(value: string): Promise<BearerResult> {
    return callAsync(() => this.native.check(this.verifier(), value)).then((r) => r as BearerResult);
  }
}

/**
 * Why `CONTROL_TOKEN` stops a program (STORE-TOK-005): its own process environment defines it with a value that is not empty after
 * trimming. Names the environment, never the value; undefined when it does not. No file is read. The control plane, the dashboard's
 * recovery check and `mise run dashboard:unlock` all refuse with this text.
 */
// @spec STORE-TOK-005
export function controlTokenRefusal(env: NodeJS.ProcessEnv = process.env): string | undefined {
  if ((env.CONTROL_TOKEN ?? "").trim() === "") return undefined;
  return "CONTROL_TOKEN is set in the environment: the control token belongs in your password manager and is set with mise run config:token -- --stdin; the settings store keeps only its verifier";
}
