/**
 * Ports for code under test (event-bus BUS-TEST-013). `node --test` runs test files in parallel processes, so a port found
 * by binding port 0 and closing the socket can be taken by another file, or by an outgoing connection, before the code
 * under test binds it. `reservePort` picks ports below the kernel's ephemeral range, which the kernel never hands out on
 * its own, and claims each one across processes with an exclusively created lock file before probing that it binds.
 */
import { closeSync, mkdirSync, openSync, readFileSync, unlinkSync, writeSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** Where the locks live: one file per held port, named for the port and holding the holder's process id. */
export const PORT_LOCK_DIR = join(tmpdir(), "cohost-test-ports");

/** The lowest port of the ephemeral range: Linux's `ip_local_port_range`, else 32768 (below the IANA range as well). */
export function ephemeralLow(): number {
  try {
    const low = Number(readFileSync("/proc/sys/net/ipv4/ip_local_port_range", "utf8").trim().split(/\s+/)[0]);
    if (Number.isInteger(low) && low > 1024) return low;
  } catch { /* not Linux */ }
  return 32768;
}

const held = new Set<string>();
let cleanup = false;
function releaseOnExit(): void {
  if (cleanup) return;
  cleanup = true;
  process.on("exit", () => { for (const f of held) { try { unlinkSync(f); } catch { /* gone already */ } } });
}

/** Whether the process that wrote a lock still runs. */
function alive(pid: number): boolean {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try { process.kill(pid, 0); return true; } catch (err) { return (err as NodeJS.ErrnoException).code === "EPERM"; }
}

/** Creates the lock file exclusively, taking over one whose process is gone; false when a live process holds it. */
function lock(file: string): boolean {
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      const fd = openSync(file, "wx");
      writeSync(fd, String(process.pid));
      closeSync(fd);
      return true;
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== "EEXIST") throw err;
      let pid = NaN;
      try { pid = Number(readFileSync(file, "utf8")); } catch { continue; } // removed meanwhile: try again
      if (pid === process.pid || alive(pid)) return false;
      try { unlinkSync(file); } catch { /* another process took it over first */ }
    }
  }
  return false;
}

const binds = (port: number): Promise<boolean> => new Promise((resolve) => {
  const s = net.createServer();
  s.once("error", () => resolve(false));
  s.listen(port, () => s.close(() => resolve(true)));
});

/** Claims a port in `[from, to)` under `dir`, starting at a random offset; throws when none can be claimed. */
export async function claimPort(from: number, to: number, dir: string): Promise<number> {
  mkdirSync(dir, { recursive: true });
  releaseOnExit();
  const span = to - from;
  const start = Math.floor(Math.random() * span);
  for (let i = 0; i < span; i++) {
    const port = from + ((start + i) % span);
    const file = join(dir, String(port));
    if (held.has(file) || !lock(file)) continue;
    held.add(file);
    if (await binds(port)) return port;
    held.delete(file);
    try { unlinkSync(file); } catch { /* already gone */ }
  }
  throw new Error(`no free port to reserve in ${from}-${to - 1}`);
}

/** A TCP port no other test process holds, below the ephemeral range, free to bind; held until this process exits. */
// @spec BUS-TEST-013
export function reservePort(): Promise<number> {
  const low = ephemeralLow();
  const to = Math.min(low, 32768);
  const from = to - 1024 > 20000 ? 20000 : 1024;
  return claimPort(from, to, PORT_LOCK_DIR);
}
