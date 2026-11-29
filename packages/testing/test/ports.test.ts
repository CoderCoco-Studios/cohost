// Tests of reservePort (BUS-TEST-013) and of the rule that test rigs take their ports from it (BUS-TEST-014).
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { reservePort } from "../src/index.js";
import { claimPort, ephemeralLow, PORT_LOCK_DIR } from "../src/ports.js";

const bindsOnAllInterfaces = (port: number): Promise<boolean> => new Promise((resolve) => {
  const s = net.createServer();
  s.once("error", () => resolve(false));
  s.listen(port, () => s.close(() => resolve(true)));
});

// @spec BUS-TEST-013
test("reservePort hands out distinct ports below the ephemeral range, each locked to this process and free to bind", async () => {
  const low = ephemeralLow();
  if (existsSync("/proc/sys/net/ipv4/ip_local_port_range")) {
    assert.equal(low, Number(readFileSync("/proc/sys/net/ipv4/ip_local_port_range", "utf8").trim().split(/\s+/)[0]));
  }
  const ports = [await reservePort(), await reservePort(), await reservePort()];
  assert.equal(new Set(ports).size, 3, `distinct: ${ports.join(",")}`);
  for (const p of ports) {
    assert.ok(p >= 1024 && p < low, `${p} is below the ephemeral range (${low})`);
    assert.equal(readFileSync(join(PORT_LOCK_DIR, String(p)), "utf8"), String(process.pid));
    assert.ok(await bindsOnAllInterfaces(p), `${p} binds`);
  }
});

// @spec BUS-TEST-013
test("a port another process holds is never handed out, and that process's locks go when it exits", async () => {
  const mine = await Promise.all(Array.from({ length: 10 }, () => reservePort()));
  const child = `
    import { reservePort } from ${JSON.stringify(new URL("../src/index.ts", import.meta.url).href)};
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

// @spec BUS-TEST-013
test("claimPort skips a port held by a live process or bound by anyone, and takes over a lock whose process is gone", async () => {
  const dir = mkdtempSync(join(tmpdir(), "port-locks-"));
  try {
    // Three candidate ports in a range of three: one locked by a live process (this one), one bound, one locked by a dead pid.
    const held = net.createServer();
    await new Promise<void>((r) => held.listen(0, r));
    const base = 20000 + Math.floor(Math.random() * 10000);
    const live = base, bound = base + 1, dead = base + 2;
    writeFileSync(join(dir, String(live)), String(process.pid));
    writeFileSync(join(dir, String(dead)), "999999999");
    const blocker = net.createServer();
    const bindable = await new Promise<boolean>((r) => { blocker.once("error", () => r(false)); blocker.listen(bound, () => r(true)); });
    try {
      const got = await claimPort(base, base + 3, dir);
      assert.equal(got, dead, "the dead process's port is taken over; the live lock and the bound port are skipped");
      assert.equal(readFileSync(join(dir, String(dead)), "utf8"), String(process.pid));
      if (bindable) assert.ok(!readdirSync(dir).includes(String(bound)), "no lock is kept for a port that would not bind");
    } finally {
      blocker.close(); held.close();
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// @spec BUS-TEST-014
test("no test file under services/ or packages/ defines a freePort helper", () => {
  const root = fileURLToPath(new URL("../../../", import.meta.url));
  const offenders: string[] = [];
  for (const top of ["services", "packages"]) {
    for (const unit of readdirSync(join(root, top))) {
      const dir = join(root, top, unit, "test");
      if (!existsSync(dir)) continue;
      for (const f of readdirSync(dir, { recursive: true }) as string[]) {
        if (!/\.tsx?$/.test(f) || f.includes("node_modules")) continue;
        const code = readFileSync(join(dir, f), "utf8");
        if (/\b(function|const|let)\s+freePort\b/.test(code)) offenders.push(`${top}/${unit}/test/${f}`);
      }
    }
  }
  assert.deepEqual(offenders, [], "take the port from reservePort() (BUS-TEST-013) instead");
});
