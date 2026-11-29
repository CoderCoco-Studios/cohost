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
import { linkSync, mkdirSync, readdirSync, readFileSync, statSync, unlinkSync, writeFileSync } from "node:fs";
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
    // Prepended, so it runs before any other handler of the signal, `once` handlers included, while those are still counted.
    const onSignal = (): void => {
      const others = process.listenerCount(sig) - 1;
      releaseAll();
      if (others > 0) return; // the process's own handler decides how it ends
      // Only this hook was listening: end the process the way the signal would have.
      process.removeListener(sig, onSignal);
      process.kill(process.pid, sig);
    };
    process.prependListener(sig, onSignal);
  }
}

/** Whether the process that wrote a lock still runs. */
function alive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (err) { return (err as NodeJS.ErrnoException).code === "EPERM"; }
}

const tryUnlink = (f: string): void => { try { unlinkSync(f); } catch { /* gone already */ } };

/** The pid a file holds, or undefined when it is empty or unparsable (a lock so read counts as held), or null when it is gone. */
function holder(file: string): number | undefined | null {
  let text: string;
  try { text = readFileSync(file, "utf8"); } catch (err) { if ((err as NodeJS.ErrnoException).code === "ENOENT") return null; throw err; }
  const pid = Number(text);
  return /^\d+$/.test(text) && pid > 0 ? pid : undefined;
}

/** How old a takeover mutex of a dead process must be before a sweep removes it, ms. */
const STALE_MUTEX_MS = 5000;

/**
 * Removes what a process that died mid-claim left in `dir`: its private `.lock-<pid>-*` files (and `.stale-<pid>-*` ones),
 * named for their pid, and a `<port>.takeover` mutex that holds a dead pid and is older than 5 s.
 */
export function sweep(dir: string, isAlive: (pid: number) => boolean = alive): void {
  let names: string[];
  try { names = readdirSync(dir); } catch { return; }
  for (const name of names) {
    const own = /^\.(?:lock|stale)-(\d+)-/.exec(name);
    if (own) { if (!isAlive(Number(own[1]))) tryUnlink(join(dir, name)); continue; }
    if (!/^\d+\.takeover$/.test(name)) continue;
    const f = join(dir, name);
    const pid = holder(f);
    if (typeof pid !== "number" || isAlive(pid)) continue;
    try { if (Date.now() - statSync(f).mtimeMs >= STALE_MUTEX_MS) unlinkSync(f); } catch { /* gone already */ }
  }
}

/** What `lockPort` can be given instead of the real process: its pid, a liveness check, and a hook at each step (for tests). */
export interface LockOptions {
  pid?: number;
  isAlive?: (pid: number) => boolean;
  /** Called at `read` (a dead holder was read, before the mutex) and `mutex` (the mutex is held, before the re-check). */
  step?: (at: "read" | "mutex") => void;
}

/**
 * Creates the lock `file` atomically: the pid is written to a private file that is then hard-linked into place, so the lock
 * never exists without its pid. A lock whose process is gone is taken over only under the port's `<file>.takeover` mutex,
 * itself created by a hard link, so one contender at a time re-checks the stale lock, removes it and links its own; a
 * contender that cannot take the mutex leaves the port. False when a live process holds the lock, the lock cannot be read,
 * or the port's files are not ours to make.
 */
export function lockPort(dir: string, file: string, o: LockOptions = {}): boolean {
  const pid = o.pid ?? process.pid;
  const isAlive = o.isAlive ?? alive;
  const mine = join(dir, `.lock-${pid}-${Math.random().toString(36).slice(2)}`);
  try {
    writeFileSync(mine, String(pid), { flag: "wx" });
    for (let attempt = 0; attempt < 2; attempt++) {
      try { linkSync(mine, file); return true; } catch (err) { if ((err as NodeJS.ErrnoException).code !== "EEXIST") throw err; }
      const was = holder(file);
      if (was === null) continue; // released meanwhile: link again
      if (was === undefined || was === pid || isAlive(was)) return false;
      o.step?.("read");
      const mutex = `${file}.takeover`;
      try { linkSync(mine, mutex); } catch (err) { if ((err as NodeJS.ErrnoException).code === "EEXIST") return false; throw err; }
      try {
        o.step?.("mutex");
        const now = holder(file);
        if (now !== null) {
          if (now !== was) return false; // taken over by another contender before the mutex was ours
          unlinkSync(file); // only the mutex holder removes a stale lock
        }
        try { linkSync(mine, file); return true; } catch (err) { if ((err as NodeJS.ErrnoException).code === "EEXIST") return false; throw err; }
      } finally {
        tryUnlink(mutex);
      }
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
  sweep(dir);
  const start = Math.floor(Math.random() * candidates.length);
  for (let i = 0; i < candidates.length; i++) {
    const port = candidates[(start + i) % candidates.length]!;
    const file = join(dir, String(port));
    if (held.has(file) || !lockPort(dir, file)) continue;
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
