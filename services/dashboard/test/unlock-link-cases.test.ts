// The unlock-link CLI stands alone (dashboard-server DSRV-CUT-003): it carries its own copies of the rules it needs of the dashboard server: the
// `--host` forms and usage rule of DASH-SRV-CTRL-012, the base address it calls and the stored port with its schema default. One table of cases
// is answered by the CLI's copies and recorded as the golden file `crates/cohost-dashboard/tests/golden/unlock-link-cases.json`, which holds the
// CLI to the table and, through the Rust test `tests/unlock_link_cases.rs`, the crate's rules to the same answers. Rewrite the golden file after
// a deliberate change of the CLI's rules with
//   COHOST_BLESS_UNLOCK_LINK=1 TSX_TSCONFIG_PATH=tsconfig.test.json pnpm exec tsx --test services/dashboard/test/unlock-link-cases.test.ts
// and read the diff: it is the gate on a change of an answer.
import { test } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { blessingRefused } from "./conformance/recorded.js";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { openStore, type StorePeek } from "@cohost/store";
import { reservePort } from "@cohost/testing";
import * as own from "../src/unlock-link.js";

const here = dirname(fileURLToPath(import.meta.url));
const golden = join(here, "../../../crates/cohost-dashboard/tests/golden/unlock-link-cases.json");
const source = join(here, "../src/unlock-link.ts");
const repo = resolve(here, "../../..");
const TOKEN = "s3cret-control-token-0123456789abcdef";

const label63 = "a".repeat(63);
const HOSTS = [
  "127.0.0.1", "0.0.0.0", "255.255.255.255", "192.168.1.20", "10.0.0.1", "999.1.1.1", "1.2.3", "1.2.3.4.5", "01.2.3.4", "1.2.3.4 ", "",
  "::", "::1", "::ffff:127.0.0.1", "::FFFF:127.0.0.1", "::ffff:127.0.0.01", "127.000.0.1", "2001:DB8::1", "fe80::1", "fe80::1%eth0", "2001:db8::1", "2001:db8:0:0:0:0:0:1", "[::1]", "[::]", "[2001:db8::1]", "1::2::3", "12345::1", ":::",
  "localhost", "streampc", "stream-pc", "Stream.PC.local", "a.b.c", "-a", "a-", "a..b", ".a", "a.", "a_b", "a b", "a/b", "a:80", "a@b", "ünï.example", "0x7f.1", "123", "1.2", "1.2.3.", label63, `${label63}a`, `${"a.".repeat(100)}a`, "--open", "--host",
];
const BINDS = ["", "0.0.0.0", "::", "127.0.0.1", "::1", "192.168.1.20", "2001:db8::1", "streampc", "localhost", "[::1]", "fe80::1"];
const PORTS = [3000, 1, 80, 65535, 4242];
const ARGS: string[][] = [
  [], ["--host", "0.0.0.0"], ["--host", "::"], ["--host", "::1"], ["--host", "streampc"], ["--host", "127.0.0.1"], ["--host", "[::1]"], ["--host", "fe80::1%eth0"], ["--host", ""],
  ["--host"], ["--host", "--host"], ["--host", "a", "--host", "b"], ["--host", "--open"], ["--host", "not a host"], ["--host", "999.1.1.1"],
  ["--bogus"], ["--HOST", "a"], ["-h"], ["x"], ["--host=a"], ["--host="], ["--host", 'a"b'], ["--host", "ünï.example"], ["--host", "ü"], ["a"], ["--", "--host", "a"],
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

const result = (p: ReturnType<typeof own.parseUnlockArgs>): unknown => (p.ok ? { ok: true, host: p.flags.host ?? null } : { ok: false, why: p.why, usage: p.usage });
/** A word of the arguments is read the same by the dashboard's own parser: the table marks the rows the crate's `--host` rules can be held to. */
const serverReads = (args: string[]): boolean => !args.some((a, i) => (a === "--advanced" || a === "--open") && args[i - 1] !== "--host");

/** What the CLI's copies answer for the table: the golden file's content. */
interface Rules {
  validHost(v: string): boolean;
  unlockBase(bind: string, port: number): string;
  parseUnlockArgs(args: readonly string[]): ReturnType<typeof own.parseUnlockArgs>;
  port(peek: StorePeek | undefined): number;
}
const OWN: Rules = { validHost: own.validHost, unlockBase: own.unlockBase, parseUnlockArgs: own.parseUnlockArgs, port: own.storedPort };
function answers(r: Rules): unknown {
  return {
    hosts: HOSTS.map((host) => ({ host, valid: r.validHost(host) })),
    bases: BINDS.flatMap((bind) => PORTS.map((port) => ({ bind, port, base: r.unlockBase(bind, port) }))),
    args: ARGS.map((args) => ({ args, server: serverReads(args), ...(result(r.parseUnlockArgs(args)) as object) })),
    ports: PORT_CASES.map((c) => ({ name: c.name, peek: c.peek, ...(c.peek === "section" ? { dashboard: c.dashboard } : {}), port: r.port(peekOf(c)) })),
  };
}
const text = (v: unknown): string => `${JSON.stringify(v, null, 1)}\n`;

// @spec DSRV-CUT-004, DSRV-CUT-005, DSRV-CUT-007
test("the golden file the crate reads is what the CLI's own copies answer for every row of the table", () => {
  assert.equal(own.UNLOCK_USAGE, "usage: mise run dashboard:unlock [--host <address>]");
  if (process.env.COHOST_BLESS_UNLOCK_LINK === "1") {
    assert.equal(blessingRefused(process.env), false, "the golden file is not rewritten when CI is set: bless it on a developer's machine and review the diff");
    writeFileSync(golden, text(answers(OWN)));
    return;
  }
  assert.equal(readFileSync(golden, "utf8"), text(answers(OWN)), "the CLI's own copies differ from the golden file: run with COHOST_BLESS_UNLOCK_LINK=1 to record the table's answers");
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

const quiet = { isTTY: false, write: () => undefined, warn: () => undefined };
/** A store of its own in a temporary directory whose `dashboard` section holds `port`, closed again: the CLI reads the port from it. */
async function storeWithPort(port: number): Promise<{ dataDir: string }> {
  const dir = mkdtempSync(join(tmpdir(), "cohost-unlock-store-"));
  const opts = { dataDir: join(dir, "data"), keyFile: join(dir, "key", "master.key"), seedDir: join(repo, "config"), notice: quiet, warn: () => undefined };
  const store = await openStore({ ...opts, profile: "dashboard" });
  store.setToken(TOKEN);
  if (!store.setKey("dashboard.port", port).ok) throw new Error("cannot set dashboard.port");
  store.close();
  return { dataDir: opts.dataDir };
}
const freshUnlockLink = own.freshUnlockLink;


// @spec DASH-SHELL-UNL-007, STORE-TOK-005
test("freshUnlockLink takes the token from standard input (a hidden prompt or a pipe), trimmed, refuses CONTROL_TOKEN in its environment, and takes the port from the stored dashboard section", async () => {
  const port = await reservePort();
  const store = await storeWithPort(port);
  const seen: (string | undefined)[] = [];
  const server = http.createServer((req, res) => {
    seen.push(req.headers.authorization);
    const ok = req.method === "POST" && req.url === "/unlock/link" && req.headers.authorization === `Bearer ${TOKEN}`;
    res.writeHead(ok ? 200 : 401, { "content-type": "application/json" });
    res.end(JSON.stringify(ok ? { ok: true, url: `http://127.0.0.1:${port}/unlock?n=abc` } : { ok: false, detail: "unauthorized" }));
  });
  await new Promise<void>((r) => server.listen(port, "127.0.0.1", r));
  try {
    assert.deepEqual(await freshUnlockLink({ env: {}, store, readToken: async () => ` ${TOKEN}\n` }), { ok: true, url: `http://127.0.0.1:${port}/unlock?n=abc` }, "read from standard input and trimmed");
    for (const value of [TOKEN, "any value at all"]) {
      const refused = await freshUnlockLink({ env: { CONTROL_TOKEN: value }, store, readToken: () => { throw new Error("nothing is read"); } });
      assert.equal(refused.ok, false);
      assert.match((refused as { why: string }).why, /^CONTROL_TOKEN is set in the environment: the control token belongs in your password manager/, "the text of the dashboard's and the control plane's refusal");
      assert.ok(!(refused as { why: string }).why.includes(value), "the value is never repeated");
    }
    assert.equal(seen.length, 1, "a refused run sends nothing");
    assert.deepEqual(await freshUnlockLink({ env: { CONTROL_TOKEN: "  " }, store, readToken: async () => TOKEN }), { ok: true, url: `http://127.0.0.1:${port}/unlock?n=abc` }, "a variable empty after trimming is no token");
    for (const blank of ["", "  \n"]) {
      assert.deepEqual(await freshUnlockLink({ env: {}, store, readToken: async () => blank }), { ok: false, why: "no control token given: type it at the prompt, or pipe it to standard input" });
    }
    const wrong = await freshUnlockLink({ env: {}, store, readToken: async () => "not-the-token-0123456789abcdef-0123" });
    assert.equal(wrong.ok, false);
    assert.match((wrong as { why: string }).why, /refused the control token/);
    assert.ok(!(wrong as { why: string }).why.includes("not-the-token"), "the token is never repeated");
    assert.ok(seen.every((h) => h?.startsWith("Bearer ")));
  } finally { server.close(); }
  const down = await freshUnlockLink({ env: {}, readToken: async () => TOKEN, store });
  assert.equal(down.ok, false);
  assert.match((down as { why: string }).why, new RegExp(["not running.*start it with", "mise run", "app\\b"].join(" ")));
});

// @spec DASH-SHELL-UNL-007
test("freshUnlockLink finds the dashboard at its --host address (127.0.0.1 by default, 0.0.0.0 at 127.0.0.1, :: at [::1]) and reads no DASHBOARD_HOST", async () => {
  const port = await reservePort();
  const store = await storeWithPort(port);
  const server = http.createServer((_req, res) => { res.writeHead(200, { "content-type": "application/json" }); res.end(JSON.stringify({ ok: true, url: "http://x/unlock?n=abc" })); });
  await new Promise<void>((r) => server.listen(port, "127.0.0.1", r));
  const env = { DASHBOARD_HOST: "10.255.255.1" };
  const readToken = async (): Promise<string> => TOKEN;
  try {
    assert.deepEqual(await freshUnlockLink({ env, store, readToken }), { ok: true, url: "http://x/unlock?n=abc" }, "127.0.0.1 by default, whatever DASHBOARD_HOST holds");
    assert.deepEqual(await freshUnlockLink({ env, store, readToken, host: "0.0.0.0" }), { ok: true, url: "http://x/unlock?n=abc" }, "0.0.0.0 is reached at 127.0.0.1");
    assert.deepEqual(await freshUnlockLink({ env, store, readToken, host: "127.0.0.1" }), { ok: true, url: "http://x/unlock?n=abc" });
  } finally { server.close(); }
  const six = await freshUnlockLink({ env, store, readToken, host: "::" });
  assert.equal(six.ok, false);
  assert.match((six as { why: string }).why, new RegExp(`not running at http://\\[::1\\]:${port}`), ":: is reached at ::1, in brackets");
  const named = await freshUnlockLink({ env, store, readToken, host: "fe80::1" });
  assert.match((named as { why: string }).why, new RegExp(`http://\\[fe80::1\\]:${port}`));
});

// @spec DASH-SHELL-UNL-007
test("the built dashboard:unlock refuses an unknown argument or a --host without a valid address with its usage, exit 2", () => {
  for (const args of [["--bogus"], ["--host"], ["--host", "not a host"], ["--advanced"]]) {
    const r = spawnSync(process.execPath, [join(repo, "services", "dashboard", "dist", "unlock-link.js"), ...args], { cwd: repo, env: { PATH: process.env.PATH ?? "", COHOST_TEST_ENV: "1", COHOST_DATA_DIR: join(tmpdir(), "cohost-unlock-args-none"), COHOST_KEY_FILE: join(tmpdir(), "cohost-unlock-args-none.key") }, encoding: "utf8" });
    assert.equal(r.status, 2, `${args.join(" ")}: ${r.stderr}`);
    assert.match(r.stderr, /usage: mise run dashboard:unlock \[--host <address>\]/);
    assert.equal(r.stdout, "");
  }
});
