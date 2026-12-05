/**
 * `mise run dashboard:unlock`: asks the running dashboard for a fresh unlock link and prints it (DASH-SHELL-UNL-007). The request
 * carries the control token (`POST /unlock/link`, DASH-SHELL-UNL-006), so it gives nothing the token does not already give.
 */
import { controlTokenRefusal } from "@cohost/control";
import { peekStore, processIo, StoreError, type StoreOptions } from "@cohost/store";
import { unlockBase } from "./access.js";
import { recoveryAddress } from "./recovery.js";
import { parseUnlockArgs } from "./args.js";

export interface UnlockLinkDeps {
  /** Looked at only to refuse a control token in it (STORE-TOK-005); this process's environment by default. */
  env?: NodeJS.ProcessEnv;
  /** The `--host <address>` the dashboard was started with (DASH-SRV-CTRL-012); `127.0.0.1` when absent. */
  host?: string;
  /** Reads the token from standard input: asked for without echo on a terminal, read to its end otherwise. */
  readToken?: () => Promise<string>;
  /** Where the settings store is (tests); the default otherwise. */
  store?: Pick<StoreOptions, "dataDir">;
}

/** Standard input as the token's one source: a hidden prompt on a terminal, the whole of a pipe otherwise. */
function readTokenFromStdin(): Promise<string> {
  const io = processIo();
  return io.stdinIsTTY ? io.askHidden("control token: ") : io.readStdin();
}

/**
 * The link, or why there is none. The token comes from standard input, asked for without echo on a terminal and read to its
 * end from a pipe (`op read <reference> | mise run dashboard:unlock`), never from an argument or the environment: a
 * `CONTROL_TOKEN` defined there is refused before anything is read, as the dashboard and the control plane refuse it. The
 * dashboard is found at the `--host` address (default `127.0.0.1`) and the port read from the stored `dashboard` section
 * through a read-only open, the schema default when the store cannot be read, as config recovery mode reads it. No other
 * environment variable is read.
 */
// @spec DASH-SHELL-UNL-007, STORE-TOK-005
export async function freshUnlockLink(d: UnlockLinkDeps = {}): Promise<{ ok: true; url: string } | { ok: false; why: string }> {
  const refusal = controlTokenRefusal(d.env ?? process.env);
  if (refusal !== undefined) return { ok: false, why: refusal };
  let token: string;
  try { token = (await (d.readToken ?? readTokenFromStdin)()).trim(); } catch (e) {
    // Standard input that is not valid UTF-8 is not a token: nothing is sent (settings-store STORE-TASK-008).
    if (e instanceof StoreError) return { ok: false, why: "the control token on standard input is not valid UTF-8" };
    throw e;
  }
  if (token === "") return { ok: false, why: "no control token given: type it at the prompt, or pipe it to standard input" };
  const base = unlockBase(d.host ?? "127.0.0.1", recoveryAddress(peekStore(d.store)).port);
  let res: Response;
  try {
    res = await fetch(`${base}/unlock/link`, { method: "POST", headers: { authorization: `Bearer ${token}` }, signal: AbortSignal.timeout(5000) });
  } catch {
    return { ok: false, why: `the dashboard is not running at ${base}: start it with mise run dashboard (it prints an unlock link itself)` };
  }
  const body = (await res.json().catch(() => ({}))) as { url?: unknown; detail?: unknown };
  if (res.ok && typeof body.url === "string") return { ok: true, url: body.url };
  if (res.status === 401) return { ok: false, why: `the dashboard at ${base} refused the control token: check it against your password manager (mise run config:token sets a new one)` };
  return { ok: false, why: `the dashboard at ${base} answered ${res.status}${typeof body.detail === "string" ? `: ${body.detail}` : ""}` };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const parsed = parseUnlockArgs(process.argv.slice(2));
  if (!parsed.ok) {
    process.stderr.write(`dashboard:unlock: ${parsed.why}\n${parsed.usage}\n`);
    process.exit(2);
  }
  const r = await freshUnlockLink(parsed.flags);
  if (r.ok) { process.stdout.write(`Unlock this browser: ${r.url}\n`); process.exit(0); }
  process.stderr.write(`dashboard:unlock: ${r.why}\n`);
  process.exit(1);
}
