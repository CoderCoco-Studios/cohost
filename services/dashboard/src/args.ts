/**
 * The dashboard's start options (DASH-CTRL-012) and `mise run dashboard:unlock`'s (DASH-UNL-007), from their command-line
 * arguments alone: no environment variable chooses an address or switches advanced control on.
 */
import { isIPv4, isIPv6 } from "node:net";

/** What `mise run dashboard` passes on: the full-surface address, advanced control and the browser opener. */
export interface DashboardFlags {
  /** `--host <address>`: the full-surface address (DASH-CTRL-003); absent means `127.0.0.1`. */
  host?: string;
  /** `--advanced`: Redis and Postgres can be restarted and stopped from the dashboard (DASH-CTRL-008). */
  advanced: boolean;
  /** `--open`: the start unlock link goes to the browser opener (DASH-UNL-014). */
  open: boolean;
}

export const DASHBOARD_USAGE = "usage: mise run dashboard [--host <address>] [--advanced] [--open]";
export const UNLOCK_USAGE = "usage: mise run dashboard:unlock [--host <address>]";

export type Parsed<T> = { ok: true; flags: T } | { ok: false; why: string; usage: string };

/** A host name: letters, digits, hyphens and dots, led by a letter or digit (so an option such as `--open` is never taken for one). */
const HOST_NAME = /^[A-Za-z0-9][A-Za-z0-9.-]*$/;

/** An IPv4 address of four decimal octets, an IPv6 address literal without brackets, or a host name of letters, digits, hyphens and dots. */
export const validHost = (v: string): boolean => isIPv4(v) || isIPv6(v) || HOST_NAME.test(v);

/**
 * Reads `args` (the arguments after the program) against the options `known`: each `--host` takes the next argument as its
 * value, every other option is a switch; each is given at most once, in any order.
 */
function parse(args: readonly string[], known: readonly string[], usage: string): Parsed<{ host?: string; switches: Set<string> }> {
  const seen = new Set<string>();
  let host: string | undefined;
  const fail = (why: string): Parsed<never> => ({ ok: false, why, usage });
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (!known.includes(a)) return fail(`unknown argument ${JSON.stringify(a)}`);
    if (seen.has(a)) return fail(`${a} is given more than once`);
    seen.add(a);
    if (a === "--host") {
      const v = args[i + 1];
      if (v === undefined) return fail("--host needs an address");
      if (!validHost(v)) return fail(`--host ${JSON.stringify(v)} is not an IPv4 address, an IPv6 address or a host name`);
      host = v;
      i++;
    }
  }
  return { ok: true, flags: { ...(host !== undefined ? { host } : {}), switches: seen } };
}

/** The dashboard's own arguments (`process.argv.slice(2)`): `--host <address>`, `--advanced`, `--open` (DASH-CTRL-012). */
// @spec DASH-CTRL-012
export function parseDashboardArgs(args: readonly string[]): Parsed<DashboardFlags> {
  const r = parse(args, ["--host", "--advanced", "--open"], DASHBOARD_USAGE);
  if (!r.ok) return r;
  const { host, switches } = r.flags;
  return { ok: true, flags: { ...(host !== undefined ? { host } : {}), advanced: switches.has("--advanced"), open: switches.has("--open") } };
}

/** `mise run dashboard:unlock`'s arguments: `--host <address>` only (DASH-UNL-007). */
// @spec DASH-UNL-007
export function parseUnlockArgs(args: readonly string[]): Parsed<{ host?: string }> {
  const r = parse(args, ["--host"], UNLOCK_USAGE);
  if (!r.ok) return r;
  return { ok: true, flags: r.flags.host !== undefined ? { host: r.flags.host } : {} };
}
