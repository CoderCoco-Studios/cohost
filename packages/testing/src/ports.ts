/**
 * Ports for code under test (event-bus BUS-TEST-013). `node --test` runs test files in parallel processes, so a port found
 * by binding port 0 and closing the socket can be taken by another file, or by an outgoing connection, before the code
 * under test binds it. `reservePort` picks ports between a floor above cohost's own ports and the kernel's ephemeral range,
 * which the kernel never hands out on its own, and claims each one across processes with a lock file before probing that
 * it binds.
 *
 * A lock names its holder by process id. A process in another PID namespace (a container sharing the temporary directory)
 * whose id happens to match a live local process makes its stale lock look held; that port is then skipped, never stolen.
 */
import { linkSync, mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PROC_RANGE = "/proc/sys/net/ipv4/ip_local_port_range";

/** The lowest port `reservePort` hands out: above every port cohost itself listens on by default (Ollama's 11434 the highest). */
export const PORT_FLOOR = 12000;

/** The fewest ports the range must hold; a smaller range throws rather than hand out ports something else may use. */
export const MIN_PORTS = 1024;

/** Where the locks live, one directory per user: one file per held port, named for the port and holding the holder's pid. */
export const PORT_LOCK_DIR = join(tmpdir(), `cohost-test-ports-${process.getuid?.() ?? "user"}`);

/** The lowest port of the ephemeral range: the first number of `file` (Linux's `ip_local_port_range`), else 32768. */
export function ephemeralLow(file = PROC_RANGE): number {
  let text: string;
  try { text = readFileSync(file, "utf8"); } catch { return 32768; }
  const low = Number(text.trim().split(/\s+/)[0]);
  if (!Number.isInteger(low) || low < 1 || low > 65535) throw new Error(`${file} does not start with a port number: ${JSON.stringify(text)}`);
  return low;
}

/** The ports `reservePort` hands out, `[PORT_FLOOR, low)`; throws when that holds fewer than `MIN_PORTS`. */
export function portRange(low: number): { from: number; to: number } {
  if (low - PORT_FLOOR < MIN_PORTS) {
    throw new Error(`the ephemeral port range starts at ${low}, leaving fewer than ${MIN_PORTS} ports above ${PORT_FLOOR} for tests to reserve`);
  }
  return { from: PORT_FLOOR, to: low };
}

const held = new Set<string>();
let hooked = false;
function releaseAll(): void {
  for (const f of held) { try { unlinkSync(f); } catch { /* gone already */ } }
  held.clear();
}
function releaseOnExit(): void {
  if (hooked) return;
  hooked = true;
  process.on("exit", releaseAll);
  for (const sig of ["SIGINT", "SIGTERM"] as const) {
    process.once(sig, () => {
      releaseAll();
      // Only this hook was listening: end the process the way the signal would have.
      if (process.listenerCount(sig) === 0) process.kill(process.pid, sig);
    });
  }
}

/** Whether the process that wrote a lock still runs. */
function alive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (err) { return (err as NodeJS.ErrnoException).code === "EPERM"; }
}

const unique = (dir: string, kind: string): string => join(dir, `.${kind}-${process.pid}-${Math.random().toString(36).slice(2)}`);
const tryUnlink = (f: string): void => { try { unlinkSync(f); } catch { /* gone already */ } };

/** The pid a lock holds, or undefined when it is empty or unparsable (treated as held) or gone (null). */
function holder(file: string): number | undefined | null {
  let text: string;
  try { text = readFileSync(file, "utf8"); } catch (err) { if ((err as NodeJS.ErrnoException).code === "ENOENT") return null; throw err; }
  const pid = Number(text);
  return /^\d+$/.test(text) && pid > 0 ? pid : undefined;
}

/**
 * Creates the lock for `file` atomically: the pid is written to a private file that is then hard-linked into place, so the
 * lock never exists without its pid. A lock whose process is gone is taken over by renaming it aside first, which only one
 * contender can do. False when a live process holds the lock, the lock cannot be read, or the port's file is not ours to make.
 */
function lock(dir: string, file: string): boolean {
  const mine = unique(dir, "lock");
  try {
    writeFileSync(mine, String(process.pid), { flag: "wx" });
    for (let attempt = 0; attempt < 2; attempt++) {
      try { linkSync(mine, file); return true; } catch (err) {
        const code = (err as NodeJS.ErrnoException).code;
        if (code === "EACCES" || code === "EPERM") return false;
        if (code !== "EEXIST") throw err;
      }
      const pid = holder(file);
      if (pid === null) continue; // released meanwhile: link again
      if (pid === undefined || pid === process.pid || alive(pid)) return false;
      // Stale: rename it aside (one contender wins), check it is still the dead holder's, then link again.
      const aside = unique(dir, "stale");
      try { renameSync(file, aside); } catch { continue; } // another contender moved it first
      if (holder(aside) !== pid) {
        // A live lock replaced the stale one between the read and the rename: put it back, and leave the port.
        try { linkSync(aside, file); } catch { /* a newer lock is in place */ }
        tryUnlink(aside);
        return false;
      }
      tryUnlink(aside);
    }
    return false;
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code === "EACCES" || code === "EPERM") return false;
    throw err;
  } finally {
    tryUnlink(mine);
  }
}

const binds = (port: number): Promise<boolean> => new Promise((resolve) => {
  const s = net.createServer();
  s.once("error", () => resolve(false));
  s.listen(port, () => s.close(() => resolve(true)));
});

/** Claims one of `candidates` under `dir`, starting at a random one; throws when none can be claimed. */
export async function claimPort(candidates: readonly number[], dir: string): Promise<number> {
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  releaseOnExit();
  const start = Math.floor(Math.random() * candidates.length);
  for (let i = 0; i < candidates.length; i++) {
    const port = candidates[(start + i) % candidates.length]!;
    const file = join(dir, String(port));
    if (held.has(file) || !lock(dir, file)) continue;
    held.add(file);
    if (await binds(port)) return port;
    held.delete(file);
    tryUnlink(file);
  }
  throw new Error(`no free port to reserve among ${candidates.length} candidates`);
}

/** A TCP port no other test process holds, below the ephemeral range and above cohost's own ports, free to bind; held until this process ends. */
// @spec BUS-TEST-013
export function reservePort(): Promise<number> {
  const { from, to } = portRange(ephemeralLow());
  return claimPort(Array.from({ length: to - from }, (_, i) => from + i), PORT_LOCK_DIR);
}
