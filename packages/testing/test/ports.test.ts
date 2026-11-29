// Tests of reservePort (BUS-TEST-013, BUS-TEST-015) and of the rule that tests take their ports from it (BUS-TEST-014).
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { reservePort } from "../src/index.js";
import { claimPort, ephemeralLow, lockPort, MIN_PORTS, PORT_FLOOR, PORT_LOCK_DIR, portRange, sweep } from "../src/ports.js";

const INDEX = new URL("../src/index.ts", import.meta.url).href;
const bindsOnAllInterfaces = (port: number): Promise<boolean> => new Promise((resolve) => {
  const s = net.createServer();
  s.once("error", () => resolve(false));
  s.listen(port, () => s.close(() => resolve(true)));
});
const scratch = (): string => mkdtempSync(join(tmpdir(), "port-locks-"));

// @spec BUS-TEST-013, BUS-TEST-015
test("reservePort hands out distinct ports from 12000 to below the ephemeral range, each locked to this process and free to bind", async () => {
  const low = ephemeralLow();
  const ports = [await reservePort(), await reservePort(), await reservePort()];
  assert.equal(new Set(ports).size, 3, `distinct: ${ports.join(",")}`);
  assert.match(PORT_LOCK_DIR, new RegExp(`cohost-test-ports-${process.getuid?.() ?? "user"}$`));
  for (const p of ports) {
    assert.ok(p >= PORT_FLOOR && p < low, `${p} is in [${PORT_FLOOR}, ${low})`);
    assert.equal(readFileSync(join(PORT_LOCK_DIR, String(p)), "utf8"), String(process.pid));
    assert.ok(await bindsOnAllInterfaces(p), `${p} binds`);
  }
});

// @spec BUS-TEST-013
test("the range comes from the kernel's ephemeral low end, 32768 without the file, and is refused when it leaves fewer than 1024 ports above the floor", () => {
  const dir = scratch();
  try {
    const f = join(dir, "range");
    writeFileSync(f, "32768\t60999\n");
    assert.equal(ephemeralLow(f), 32768);
    writeFileSync(f, "1024 65535\n");
    assert.equal(ephemeralLow(f), 1024, "a low end of 1024 is reported as it is, not replaced");
    assert.equal(ephemeralLow(join(dir, "missing")), 32768);
    writeFileSync(f, "nonsense");
    assert.throws(() => ephemeralLow(f), /does not start with a port number/);
    if (existsSync("/proc/sys/net/ipv4/ip_local_port_range")) {
      assert.equal(ephemeralLow(), Number(readFileSync("/proc/sys/net/ipv4/ip_local_port_range", "utf8").trim().split(/\s+/)[0]));
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
  assert.deepEqual(portRange(32768), { from: PORT_FLOOR, to: 32768 });
  assert.deepEqual(portRange(PORT_FLOOR + MIN_PORTS), { from: PORT_FLOOR, to: PORT_FLOOR + MIN_PORTS });
  for (const low of [1024, 1100, 9000, 12000, PORT_FLOOR + MIN_PORTS - 1]) {
    assert.throws(() => portRange(low), /fewer than 1024 ports/, String(low));
  }
});

// @spec BUS-TEST-013, BUS-TEST-015
test("a port another process holds is never handed out, and that process's locks go when it exits", async () => {
  const mine = await Promise.all(Array.from({ length: 10 }, () => reservePort()));
  const child = `
    import { reservePort } from ${JSON.stringify(INDEX)};
    const got = [];
    for (let i = 0; i < 10; i++) got.push(await reservePort());
    console.log(JSON.stringify(got));
  `;
  const r = spawnSync(process.execPath, ["--import", "tsx", "--input-type=module", "-e", child], { encoding: "utf8", timeout: 30_000 });
  assert.equal(r.status, 0, r.stderr);
  const theirs = JSON.parse(r.stdout.trim().split("\n").at(-1)!) as number[];
  assert.equal(theirs.filter((p) => mine.includes(p)).length, 0, "no port of this process was handed to the child");
  for (const p of theirs) assert.ok(!existsSync(join(PORT_LOCK_DIR, String(p))), `the child's lock for ${p} was removed when it exited`);
});

// @spec BUS-TEST-015
test("a process ended by SIGTERM removes its locks", async () => {
  const child = spawn(process.execPath, ["--import", "tsx", "--input-type=module", "-e", `
    import { reservePort } from ${JSON.stringify(INDEX)};
    console.log(await reservePort());
    setInterval(() => {}, 1000);
  `], { stdio: ["ignore", "pipe", "inherit"] });
  const port = await new Promise<number>((resolve, reject) => {
    child.stdout.on("data", (d: Buffer) => resolve(Number(String(d).trim())));
    child.once("exit", () => reject(new Error("the child ended before reserving")));
  });
  assert.ok(existsSync(join(PORT_LOCK_DIR, String(port))));
  const ended = new Promise<NodeJS.Signals | null>((r) => child.once("exit", (_c, sig) => r(sig)));
  child.kill("SIGTERM");
  assert.equal(await ended, "SIGTERM", "the signal still ends the process");
  assert.ok(!existsSync(join(PORT_LOCK_DIR, String(port))), "its lock is gone");
});

// @spec BUS-TEST-015
test("a process whose own once-handler of SIGTERM was registered first is left to that handler, and its locks still go", async () => {
  const child = spawn(process.execPath, ["--import", "tsx", "--input-type=module", "-e", `
    import { reservePort } from ${JSON.stringify(INDEX)};
    process.once("SIGTERM", () => { console.log("own handler"); setTimeout(() => process.exit(7), 200); });
    console.log(await reservePort());
    setInterval(() => {}, 1000);
  `], { stdio: ["ignore", "pipe", "inherit"] });
  let out = "";
  const port = await new Promise<number>((resolve, reject) => {
    child.stdout.on("data", (d: Buffer) => { out += String(d); const n = Number(out.trim().split("\n")[0]); if (n > 0) resolve(n); });
    child.once("exit", () => reject(new Error("the child ended before reserving")));
  });
  const ended = new Promise<{ code: number | null; sig: NodeJS.Signals | null }>((r) => child.once("exit", (code, sig) => r({ code, sig })));
  child.kill("SIGTERM");
  assert.deepEqual(await ended, { code: 7, sig: null }, "the process ended through its own handler, not the re-raised signal");
  assert.match(out, /own handler/);
  assert.ok(!existsSync(join(PORT_LOCK_DIR, String(port))), "its lock is gone");
});

// @spec BUS-TEST-015
test("three contenders for one stale lock, interleaved: a contender that read the stale holder before another took it over does not remove the new lock", () => {
  const dir = scratch();
  try {
    const file = join(dir, "20000");
    writeFileSync(file, "111"); // a dead holder
    const isAlive = (pid: number): boolean => pid !== 111;
    const results: Record<string, boolean> = {};
    // B reads the dead holder; before B takes the mutex, C takes the lock over completely, and D tries while C holds it.
    results.B = lockPort(dir, file, { pid: 2, isAlive, step: (at) => {
      if (at !== "read") return;
      results.C = lockPort(dir, file, { pid: 3, isAlive });
      results.D = lockPort(dir, file, { pid: 4, isAlive });
    } });
    assert.deepEqual(results, { C: true, D: false, B: false });
    assert.equal(readFileSync(file, "utf8"), "3", "C's lock stands");

    // While B holds the mutex, a contender E that reads the same stale holder cannot take the mutex and leaves the port.
    writeFileSync(file, "111");
    const r2: Record<string, boolean> = {};
    r2.B = lockPort(dir, file, { pid: 2, isAlive, step: (at) => { if (at === "mutex") r2.E = lockPort(dir, file, { pid: 5, isAlive }); } });
    assert.deepEqual(r2, { E: false, B: true });
    assert.equal(readFileSync(file, "utf8"), "2");
    assert.deepEqual(readdirSync(dir).toSorted(), ["20000"], "no mutex or private file is left");
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

// @spec BUS-TEST-015
test("a sweep removes a dead process's private files and its mutex once it is 5 s old, and leaves a live one's and every lock", () => {
  const dir = scratch();
  try {
    const isAlive = (pid: number): boolean => pid === 42;
    const old = (f: string): void => { const t = new Date(Date.now() - 10_000); utimesSync(join(dir, f), t, t); };
    for (const [f, text] of [[".lock-111-abc", "111"], [".stale-111-def", "111"], [".lock-42-ghi", "42"], ["20000.takeover", "111"], ["20001.takeover", "111"], ["20002.takeover", "42"], ["20003", "111"]] as const) {
      writeFileSync(join(dir, f), text);
    }
    old("20000.takeover"); old("20002.takeover");
    sweep(dir, isAlive);
    assert.deepEqual(readdirSync(dir).toSorted(), [".lock-42-ghi", "20001.takeover", "20002.takeover", "20003"]);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

// @spec BUS-TEST-015
test("claimPort skips a live, an empty, an unparsable and an unwritable lock and a bound port, and takes over a lock whose process is gone", async () => {
  // Candidates from reservePort, so no other test process can be using them; the locks under test live in a private directory.
  const [live, empty, junk, bound, dead] = await Promise.all(Array.from({ length: 5 }, () => reservePort())) as [number, number, number, number, number];
  const dir = scratch();
  const blocker = net.createServer();
  await new Promise<void>((r) => blocker.listen(bound, r));
  try {
    writeFileSync(join(dir, String(live)), String(process.pid));
    writeFileSync(join(dir, String(empty)), "");
    writeFileSync(join(dir, String(junk)), "not a pid");
    writeFileSync(join(dir, String(dead)), "999999999");
    const got = await claimPort([live, empty, junk, bound, dead], dir);
    assert.equal(got, dead, "only the dead process's port is taken");
    assert.equal(readFileSync(join(dir, String(dead)), "utf8"), String(process.pid));
    assert.equal(readFileSync(join(dir, String(empty)), "utf8"), "", "an empty lock is left alone");
    assert.ok(!readdirSync(dir).includes(String(bound)), "no lock is kept for a port that would not bind");
    assert.deepEqual(readdirSync(dir).filter((f) => f.startsWith(".") || f.endsWith(".takeover")), [], "no private file or mutex is left");
    await assert.rejects(claimPort([live, empty, junk, bound], dir), /no free port/);

    // A directory the process may not write to: every port is skipped, none throws.
    if (process.getuid?.() !== 0) {
      const locked = scratch();
      chmodSync(locked, 0o500);
      try { await assert.rejects(claimPort([live], locked), /no free port/); } finally { chmodSync(locked, 0o700); rmSync(locked, { recursive: true, force: true }); }
    }
  } finally {
    blocker.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

// @spec BUS-TEST-015
test("two processes racing for one stale lock: exactly one takes it over", async () => {
  const port = await reservePort();
  for (let round = 0; round < 3; round++) {
    const dir = scratch();
    try {
      writeFileSync(join(dir, String(port)), "999999999");
      const run = () => new Promise<string>((resolve) => {
        const c = spawn(process.execPath, ["--import", "tsx", "--input-type=module", "-e", `
          import { claimPort } from ${JSON.stringify(new URL("../src/ports.ts", import.meta.url).href)};
          try { console.log("won " + await claimPort([${port}], ${JSON.stringify(dir)})); setTimeout(() => {}, 2000); }
          catch { console.log("lost"); }
        `], { stdio: ["ignore", "pipe", "inherit"] });
        let out = "";
        c.stdout.on("data", (d: Buffer) => { out += String(d); });
        c.once("exit", () => resolve(out.trim()));
      });
      const results = await Promise.all([run(), run()]);
      assert.equal(results.filter((r) => r.startsWith("won")).length, 1, `round ${round}: ${results.join(" / ")}`);
    } finally { rmSync(dir, { recursive: true, force: true }); }
  }
});

/** Every test source file under `services/*\/test` and `packages/*\/test`, as `[path, code]`. */
function testFiles(): [string, string][] {
  const root = fileURLToPath(new URL("../../../", import.meta.url));
  const out: [string, string][] = [];
  for (const top of ["services", "packages"]) {
    for (const unit of readdirSync(join(root, top))) {
      const dir = join(root, top, unit, "test");
      if (!existsSync(dir)) continue;
      for (const f of readdirSync(dir, { recursive: true }) as string[]) {
        if (!/\.tsx?$/.test(f) || f.includes("node_modules")) continue;
        out.push([`${top}/${unit}/test/${f}`, readFileSync(join(dir, f), "utf8")]);
      }
    }
  }
  return out;
}
const FREE_PORT_HELPER = /\b(function|const|let)\s+freePort\b/;
/** A server's address read, then that server closed in the next statement: a port found by binding port 0 and letting it go. */
const PORT_ZERO_PROBE = /\.address\(\)[^;]*;\s*(?:await\s+new Promise[^;]*?)?\b\w+\.close\(/;

// @spec BUS-TEST-014
test("the probe checks find a freePort helper and an inline port-0 probe, and pass a server closed later", () => {
  assert.ok(FREE_PORT_HELPER.test("async function freePort(): Promise<number> {"));
  assert.ok(PORT_ZERO_PROBE.test("const port = (s.address() as { port: number }).port; await new Promise((r) => s.close(r));"));
  assert.ok(PORT_ZERO_PROBE.test("const { port } = s.address() as net.AddressInfo;\n  await new Promise<void>((r) => s.close(() => r()));"));
  assert.ok(PORT_ZERO_PROBE.test("s.listen(0, () => { const p = (s.address() as AddressInfo).port; s.close(() => res(p)); });"));
  assert.ok(!PORT_ZERO_PROBE.test("await new Promise<void>((r) => s.listen(0, r));\n  after(() => s.close());\n  return (s.address() as AddressInfo).port;\n}"));
  assert.ok(!PORT_ZERO_PROBE.test("const url = `http://127.0.0.1:${(s.address() as AddressInfo).port}`;\n  const r = await fetch(url);\n  s.close();"));
});

// @spec BUS-TEST-014
test("no test file under services/ or packages/ defines a freePort helper or probes port 0 inline", () => {
  const offenders = testFiles().filter(([f, code]) => f !== "packages/testing/test/ports.test.ts" && (FREE_PORT_HELPER.test(code) || PORT_ZERO_PROBE.test(code))).map(([f]) => f);
  assert.deepEqual(offenders, [], "take the port from reservePort() (BUS-TEST-013) instead");
});
