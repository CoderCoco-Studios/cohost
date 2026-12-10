// The unlock-link CLI carries its own copies of the rules it used to import from the server (dashboard-server DSRV-CUT-003): the `--host`
// forms and usage rule of DASH-SRV-CTRL-012, the base address it calls, the stored port with its schema default and the CONTROL_TOKEN
// refusal. One table of cases holds the CLI's copies to the originals (`access.ts`, `recovery.ts`, `args.ts`, `@cohost/control`) while the
// originals exist, and, as the golden file `crates/cohost-dashboard/tests/golden/unlock-link-cases.json`, to the crate's rules, which the
// Rust test `tests/unlock_link_cases.rs` reads. The golden file is what the originals answer for the table; regenerate it with
//   COHOST_BLESS_UNLOCK_LINK=1 TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx --test services/dashboard/test/unlock-link-cases.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { controlTokenRefusal } from "@cohost/control";
import type { StorePeek } from "@cohost/store";
import * as own from "../src/unlock-link.js";
import { parseUnlockArgs, validHost } from "../src/args.js";
import { unlockBase } from "../src/access.js";
import { recoveryAddress } from "../src/recovery.js";

const here = dirname(fileURLToPath(import.meta.url));
const golden = join(here, "../../../crates/cohost-dashboard/tests/golden/unlock-link-cases.json");
const source = join(here, "../src/unlock-link.ts");

const label63 = "a".repeat(63);
const HOSTS = [
  "127.0.0.1", "0.0.0.0", "255.255.255.255", "192.168.1.20", "10.0.0.1", "999.1.1.1", "1.2.3", "1.2.3.4.5", "01.2.3.4", "1.2.3.4 ", "",
  "::", "::1", "::ffff:127.0.0.1", "fe80::1", "fe80::1%eth0", "2001:db8::1", "2001:db8:0:0:0:0:0:1", "[::1]", "[::]", "[2001:db8::1]", "1::2::3", "12345::1", ":::",
  "localhost", "streampc", "stream-pc", "Stream.PC.local", "a.b.c", "-a", "a-", "a..b", ".a", "a.", "a_b", "a b", "a/b", "a:80", "a@b", "ünï.example", "0x7f.1", "123", "1.2", "1.2.3.", label63, `${label63}a`, `${"a.".repeat(100)}a`, "--open", "--host",
];
const BINDS = ["", "0.0.0.0", "::", "127.0.0.1", "::1", "192.168.1.20", "2001:db8::1", "streampc", "localhost", "[::1]", "fe80::1"];
const PORTS = [3000, 1, 80, 65535, 4242];
const ARGS: string[][] = [
  [], ["--host", "0.0.0.0"], ["--host", "::"], ["--host", "::1"], ["--host", "streampc"], ["--host", "127.0.0.1"], ["--host", "[::1]"], ["--host", "fe80::1%eth0"], ["--host", ""],
  ["--host"], ["--host", "--host"], ["--host", "a", "--host", "b"], ["--host", "--open"], ["--host", "not a host"], ["--host", "999.1.1.1"],
  ["--bogus"], ["--HOST", "a"], ["-h"], ["x"], ["--host=a"], ["a"], ["--", "--host", "a"],
  ["--advanced"], ["--open"], ["--advanced", "--host", "a"], ["--host", "a", "--open"], ["--open", "--advanced"], ["--host", "a", "--advanced", "--open"],
];
/** A stored `dashboard` section (or none), as `peekStore` reads it: `peek` undefined when the store cannot be read. */
interface PortCase { name: string; peek: "unreadable" | "none" | "section"; dashboard?: unknown }
const PORT_CASES: PortCase[] = [
  { name: "the store cannot be read", peek: "unreadable" },
  { name: "the store holds no dashboard section", peek: "none" },
  { name: "an empty section", peek: "section", dashboard: {} },
  { name: "a stored port", peek: "section", dashboard: { port: 4242 } },
  { name: "a stored port and the other keys", peek: "section", dashboard: { port: 4242, lan_port: 4243, allowed_hosts: ["streampc"] } },
  { name: "the lowest port", peek: "section", dashboard: { port: 1 } },
  { name: "the highest port", peek: "section", dashboard: { port: 65535 } },
  { name: "port 0 is not valid", peek: "section", dashboard: { port: 0 } },
  { name: "a port over 65535", peek: "section", dashboard: { port: 65536 } },
  { name: "a port that is a text", peek: "section", dashboard: { port: "4242" } },
  { name: "a port with a fraction", peek: "section", dashboard: { port: 4242.5 } },
  { name: "a valid port beside an invalid key", peek: "section", dashboard: { port: 4242, allowed_hosts: "streampc" } },
  { name: "a key the schema does not define", peek: "section", dashboard: { port: 4242, retired_key: true } },
  { name: "a section that is null", peek: "section", dashboard: null },
  { name: "a section that is a list", peek: "section", dashboard: [4242] },
];
const peekOf = (c: PortCase): StorePeek | undefined => (c.peek === "unreadable" ? undefined : { verifier: undefined, revision: undefined, dashboard: c.peek === "none" ? undefined : c.dashboard });
const ENVS: NodeJS.ProcessEnv[] = [{}, { CONTROL_TOKEN: "" }, { CONTROL_TOKEN: "  \t" }, { CONTROL_TOKEN: "x" }, { CONTROL_TOKEN: "  fake-token-for-the-test  " }, { PATH: "/bin", HOME: "/x" }, { control_token: "x" }];

const result = (p: ReturnType<typeof parseUnlockArgs>): unknown => (p.ok ? { ok: true, host: p.flags.host ?? null } : { ok: false, why: p.why, usage: p.usage });
/** A word of the arguments is read the same by the dashboard's own parser: the table marks the rows the crate's `--host` rules can be held to. */
const serverReads = (args: string[]): boolean => !args.some((a, i) => (a === "--advanced" || a === "--open") && args[i - 1] !== "--host");

/** What each implementation answers for the table: the golden file's content. */
interface Rules {
  validHost(v: string): boolean;
  unlockBase(bind: string, port: number): string;
  parseUnlockArgs(args: readonly string[]): ReturnType<typeof parseUnlockArgs>;
  port(peek: StorePeek | undefined): number;
  refusal(env: NodeJS.ProcessEnv): string | undefined;
}
const ORIGINALS: Rules = { validHost, unlockBase, parseUnlockArgs, port: (p) => recoveryAddress(p).port, refusal: controlTokenRefusal };
const OWN: Rules = { validHost: own.validHost, unlockBase: own.unlockBase, parseUnlockArgs: own.parseUnlockArgs, port: own.storedPort, refusal: own.controlTokenRefusal };
function answers(r: Rules): unknown {
  return {
    hosts: HOSTS.map((host) => ({ host, valid: r.validHost(host) })),
    bases: BINDS.flatMap((bind) => PORTS.map((port) => ({ bind, port, base: r.unlockBase(bind, port) }))),
    args: ARGS.map((args) => ({ args, server: serverReads(args), ...(result(r.parseUnlockArgs(args)) as object) })),
    ports: PORT_CASES.map((c) => ({ name: c.name, peek: c.peek, ...(c.peek === "section" ? { dashboard: c.dashboard } : {}), port: r.port(peekOf(c)) })),
    tokens: ENVS.map((env) => ({ env, refusal: r.refusal(env) ?? null })),
  };
}
const text = (v: unknown): string => `${JSON.stringify(v, null, 1)}\n`;

// @spec DSRV-CUT-004
test("the CLI's own copies answer every row of the table as the server's modules do", () => {
  assert.deepEqual(answers(OWN), answers(ORIGINALS));
  assert.equal(own.UNLOCK_USAGE, "usage: mise run dashboard:unlock [--host <address>]");
});

// @spec DSRV-CUT-004
test("the refusal names the environment and never the value, and a CONTROL_TOKEN that is empty after trimming is no refusal", () => {
  const e = { CONTROL_TOKEN: "fake-token-for-the-test" };
  assert.equal(own.controlTokenRefusal(e), controlTokenRefusal(e));
  assert.ok(!own.controlTokenRefusal(e)!.includes("fake-token-for-the-test"));
  assert.equal(own.controlTokenRefusal({}), undefined);
  assert.equal(own.controlTokenRefusal({ CONTROL_TOKEN: " \t" }), undefined);
});

// @spec DSRV-CUT-004, DSRV-CUT-005
test("the golden file the crate reads is what the server's modules answer for the table, and what the CLI's own copies answer", () => {
  if (process.env.COHOST_BLESS_UNLOCK_LINK === "1") { writeFileSync(golden, text(answers(ORIGINALS))); return; }
  const committed = readFileSync(golden, "utf8");
  assert.equal(committed, text(answers(ORIGINALS)), "the server's modules differ from the golden file: run with COHOST_BLESS_UNLOCK_LINK=1 to record the table's answers");
  assert.equal(committed, text(answers(OWN)), "the CLI's own copies differ from the golden file");
});

// @spec DSRV-CUT-006
test("unlock-link.ts imports @cohost/store, @cohost/config and Node's own modules, and no other package or file of the repository", () => {
  const text = readFileSync(source, "utf8");
  const specs = [...text.matchAll(/^\s*(?:import|export)\b[^;]*?\bfrom\s+"([^"]+)"/gms)].map((m) => m[1]!);
  const dynamic = [...text.matchAll(/\b(?:import|require)\(\s*["']([^"']+)["']/g)].map((m) => m[1]!);
  assert.deepEqual(dynamic, [], "no dynamic import");
  const repo = specs.filter((s) => !s.startsWith("node:"));
  assert.deepEqual([...new Set(repo)].toSorted(), ["@cohost/config", "@cohost/store"]);
  assert.deepEqual(specs.filter((s) => s.startsWith("node:")).toSorted(), ["node:net"]);
});
