/**
 * `mise run dashboard:unlock`: asks the running dashboard for a fresh unlock link and prints it (DASH-SHELL-UNL-007). The request
 * carries the control token (`POST /unlock/link`, DASH-SHELL-UNL-006), so it gives nothing the token does not already give.
 */
import { isIPv4, isIPv6 } from "node:net";
import { configSection } from "@cohost/config";
import { peekStore, processIo, StoreError, type StoreOptions, type StorePeek } from "@cohost/store";

// This file stands alone (dashboard-server DSRV-CUT-003): it imports `@cohost/store`, `@cohost/config` and Node's own modules and no other
// package or file of the repository. What it needs of the dashboard server it carries as its own copies below, held to the server's modules
// by the table of `test/unlock-link-cases.test.ts` and to the Rust crate's rules by the same table (`tests/unlock_link_cases.rs`).

export const UNLOCK_USAGE = "usage: mise run dashboard:unlock [--host <address>]";

/** One RFC 1123 label: 1 to 63 letters, digits and hyphens, neither led nor ended by a hyphen. */
const LABEL = /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?$/;

/**
 * A host name of RFC 1123 labels joined by dots (no empty label, so no leading, trailing or doubled dot), not all digits and
 * dots, which only an IPv4 address may be (so `999.1.1.1` is refused, not looked up), and never led by a hyphen, so an option
 * such as `--open` is never taken for one.
 */
const hostName = (v: string): boolean => v.length <= 253 && !/^[0-9.]+$/.test(v) && v.split(".").every((l) => LABEL.test(l));

/**
 * An IPv4 address of four decimal octets, an IPv6 address literal without brackets and without a zone ID (`%eth0`, which no
 * URL this program builds could carry), or a host name: the forms of `--host` (DASH-SRV-CTRL-012).
 */
export const validHost = (v: string): boolean => isIPv4(v) || (isIPv6(v) && !v.includes("%")) || hostName(v);

/** `--host <address>`, given at most once, and no other argument (DASH-SHELL-UNL-007); the usage rule of DASH-SRV-CTRL-012. */
// @spec DASH-SHELL-UNL-007, DSRV-CUT-004
export function parseUnlockArgs(args: readonly string[]): { ok: true; flags: { host?: string } } | { ok: false; why: string; usage: string } {
  const fail = (why: string): { ok: false; why: string; usage: string } => ({ ok: false, why, usage: UNLOCK_USAGE });
  let host: string | undefined;
  let given = false;
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (a !== "--host") return fail(`unknown argument ${JSON.stringify(a)}`);
    if (given) return fail(`${a} is given more than once`);
    given = true;
    const v = args[i + 1];
    if (v === undefined) return fail("--host needs an address");
    if (!validHost(v)) return fail(`--host ${JSON.stringify(v)} is not an IPv4 address, an IPv6 address or a host name`);
    host = v;
    i++;
  }
  return { ok: true, flags: host !== undefined ? { host } : {} };
}

/**
 * Where the dashboard bound to `bind` is reached from this machine, the base of the request: the bound address, an unspecified one at
 * the loopback address of its family (`0.0.0.0` at `127.0.0.1`, `::` at `::1`), an IPv6 address in brackets (DASH-SHELL-UNL-007).
 */
export function unlockBase(bind: string, port: number): string {
  const host = bind === "0.0.0.0" || bind === "" ? "127.0.0.1" : bind === "::" ? "::1" : bind;
  return `http://${host.includes(":") ? `[${host}]` : host}:${port}`;
}

/** The port of the stored `dashboard` section when the store can be read and the section validates against the `dashboard` schema, else the schema default. */
export function storedPort(peek: StorePeek | undefined): number {
  const schema = configSection("dashboard");
  const parsed = peek?.dashboard === undefined ? undefined : schema.safeParse(peek.dashboard);
  return (parsed?.success ? parsed.data : schema.parse({})).port;
}

/**
 * Why `CONTROL_TOKEN` stops this program (settings-store STORE-TOK-005): its own process environment defines it with a value that is not
 * empty after trimming. Names the environment, never the value; undefined when it does not. The text is the control plane's.
 */
export function controlTokenRefusal(env: NodeJS.ProcessEnv = process.env): string | undefined {
  if ((env.CONTROL_TOKEN ?? "").trim() === "") return undefined;
  return "CONTROL_TOKEN is set in the environment: the control token belongs in your password manager and is set with mise run config:token -- --stdin; the settings store keeps only its verifier";
}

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
  const base = unlockBase(d.host ?? "127.0.0.1", storedPort(peekStore(d.store)));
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
