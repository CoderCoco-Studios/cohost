import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseDashboardArgs, parseUnlockArgs } from "../src/args.js";
import { repo } from "./store-fixture.js";

const flags = (args: string[]) => {
  const r = parseDashboardArgs(args);
  assert.ok(r.ok, JSON.stringify(r));
  return r.flags;
};
const refused = (args: string[]) => {
  const r = parseDashboardArgs(args);
  assert.equal(r.ok, false, JSON.stringify(args));
  return r as { ok: false; why: string; usage: string };
};

// @spec DASH-SRV-CTRL-012
test("the dashboard takes --host <address>, --advanced and --open, each at most once and in any order", () => {
  assert.deepEqual(flags([]), { advanced: false, open: false });
  assert.deepEqual(flags(["--open"]), { advanced: false, open: true });
  assert.deepEqual(flags(["--advanced", "--host", "0.0.0.0", "--open"]), { host: "0.0.0.0", advanced: true, open: true });
  assert.deepEqual(flags(["--host", "192.168.1.5"]), { host: "192.168.1.5", advanced: false, open: false });
  for (const host of ["::", "::1", "fe80::1", "2001:db8::42", "cohost-pc", "pc.lan", "localhost", "127.0.0.1"]) {
    assert.equal(flags(["--host", host]).host, host, host);
  }
});

// @spec DASH-SRV-CTRL-012
test("an unknown argument, a --host without a valid value and an option given twice are refused with a usage line naming the three options", () => {
  const label63 = "a".repeat(63);
  for (const host of ["fe80::1%eth0", "fe80::1%25eth0", "-pc", "pc-", "a..b", ".pc", "pc.", "a.-b", `${label63}b`, "999.1.1.1", "1.2.3", "12345", "256.0.0.1"]) {
    assert.equal(parseDashboardArgs(["--host", host]).ok, false, host);
  }
  for (const host of ["a-b", "x1", "1pc", label63, `${label63}.lan`, "0.0.0.0", "10.0.0.1"]) assert.equal(parseDashboardArgs(["--host", host]).ok, true, host);
  for (const args of [["--bogus"], ["open"], ["--host"], ["--host", ""], ["--host", "[::1]"], ["--host", "a b"], ["--host", "x_y"], ["--host=0.0.0.0"],
    ["--open", "--open"], ["--advanced", "--advanced"], ["--host", "a", "--host", "b"], ["--host", "--open"]]) {
    const r = refused(args);
    assert.match(r.usage, /--host <address>/);
    assert.match(r.usage, /--advanced/);
    assert.match(r.usage, /--open/);
  }
});

// @spec DASH-SHELL-UNL-007
test("dashboard:unlock takes --host <address> only", () => {
  assert.deepEqual(parseUnlockArgs([]), { ok: true, flags: {} });
  assert.deepEqual(parseUnlockArgs(["--host", "::"]), { ok: true, flags: { host: "::" } });
  for (const args of [["--advanced"], ["--host"], ["--host", "a/b"], ["--host", "a", "--host", "b"]]) {
    const r = parseUnlockArgs(args);
    assert.equal(r.ok, false, JSON.stringify(args));
    assert.match((r as { usage: string }).usage, /dashboard:unlock \[--host <address>\]/);
  }
});

// @spec DASH-SRV-CTRL-012
test("the built dashboard given a bad argument writes the usage to stderr and exits 2 before it opens the settings store", () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-dash-args-"));
  const data = join(dir, "data");
  const env = { PATH: process.env.PATH ?? "", COHOST_TEST_ENV: "1", COHOST_DATA_DIR: data, COHOST_KEY_FILE: join(dir, "master.key"), CONFIG_DIR: join(dir, "config") };
  for (const args of [["--bogus"], ["--host"], ["--host", "not a host"], ["--open", "--open"]]) {
    const r = spawnSync(process.execPath, [join(repo, "services", "dashboard", "dist", "index.js"), ...args], { cwd: repo, env, encoding: "utf8", timeout: 30_000 });
    assert.equal(r.status, 2, `${args.join(" ")}: ${r.stderr}`);
    assert.match(r.stderr, /usage: mise run dashboard \[--host <address>\] \[--advanced\] \[--open\]/);
    assert.equal(r.stdout, "");
    assert.equal(existsSync(data), false, "the settings store was not opened");
  }
});
