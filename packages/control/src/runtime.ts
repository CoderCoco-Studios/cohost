import { execFile as nodeExecFile, spawn } from "node:child_process";
import { findWorkspaceRoot } from "@cohost/config";
import { findService, SERVICE_MANIFEST, type ServiceDef } from "./manifest.js";
import { ComposeBuilder, type ComposeCommand, type GpuState, type StackSettings } from "./compose.js";
import { ensureLogsDir, stderrWarn } from "./logs-dir.js";
import { ComposeProvisioner, storeSource, type DockerRun, type Provisioner } from "./provision.js";

export interface RuntimeResult {
  ok: boolean;
  detail?: string;
}

export interface StartOptions {
  /** The isolation preset (override names to values) for the started service, delivered as `COHOST_ISOLATION`. Only ever comes from the manifest. */
  env?: Readonly<Record<string, string>>;
}

/** Starts and stops services by manifest id. Adapters build argv from manifest fields only. */
export interface Runtime {
  readonly name: "compose";
  start(id: string, opts?: StartOptions): Promise<RuntimeResult>;
  stop(id: string): Promise<RuntimeResult>;
  restart(id: string, opts?: StartOptions): Promise<RuntimeResult>;
}

const unknown = (id: string): RuntimeResult => ({ ok: false, detail: `unknown service: ${JSON.stringify(id)}` });

// ---- compose ----

/** The stream an output chunk came from. */
export type OutputStream = "stdout" | "stderr";

/**
 * Runs a program with an argv (no shell); `input` is written to its standard input, which is then closed. With `onOutput`,
 * each chunk of standard output and standard error is passed to it as it arrives, with the stream it came from (CTRL-STACK-021).
 */
export type ExecFile = (file: string, args: string[], opts: { env: NodeJS.ProcessEnv; cwd?: string; timeoutMs?: number; input?: string; onOutput?: (chunk: string, stream: OutputStream) => void }) => Promise<{ stdout: string; stderr: string }>;

/** How much of each stream a streamed exec keeps for its result. */
export const STREAM_TAIL_CHARS = 65_536;
/** How long a streamed exec waits after SIGTERM at its timeout before it sends SIGKILL. */
export const KILL_GRACE_MS = 10_000;
/** How long a streamed exec waits, after the process exits, for its output pipes to close before it settles anyway. */
export const CLOSE_GRACE_MS = 2_000;

/** A consolidation pass makes model calls and can take minutes; the lifecycle verbs' 120 s would kill it. */
export const CONSOLIDATE_TIMEOUT_MS = 30 * 60_000;
const DEFAULT_TIMEOUT_MS = 120_000;

export const defaultExec: ExecFile = (file, args, opts) => (opts.onOutput ? streamExec(file, args, opts) : bufferedExec(file, args, opts));

/**
 * `spawn` (no shell) that forwards each output chunk and keeps the last `STREAM_TAIL_CHARS` of each stream, so a command that
 * prints without end (a long image build) never hits a buffer limit and never holds all of its output in memory. At its
 * timeout it sends SIGTERM, then SIGKILL after `killGraceMs` unless the process has exited by then. Once the process has
 * exited it waits at most `closeGraceMs` for the output pipes to close (a process it started can hold them open) and then
 * settles with the exit's code and signal, so a caller (and the lifecycle lock it holds) never waits for ever. A settle forced
 * that way closes the pipes, so output still buffered in them (at most the last chunk) is dropped.
 */
// @spec CTRL-STACK-021
export function streamExecWith(killGraceMs = KILL_GRACE_MS, closeGraceMs = CLOSE_GRACE_MS): ExecFile {
  return (file, args, opts) =>
    new Promise((resolve, reject) => {
      const { timeoutMs, input, onOutput, ...rest } = opts;
      const child = spawn(file, args, { ...rest, stdio: ["pipe", "pipe", "pipe"] });
      const tails = { stdout: "", stderr: "" };
      const take = (which: OutputStream) => (chunk: string) => {
        tails[which] = (tails[which] + chunk).slice(-STREAM_TAIL_CHARS);
        try { onOutput?.(chunk, which); } catch { /* a progress callback must not fail the command */ }
      };
      child.stdout.setEncoding("utf8").on("data", take("stdout"));
      child.stderr.setEncoding("utf8").on("data", take("stderr"));
      let timedOut = false;
      let settled = false;
      let exited: { code: number | null; signal: NodeJS.Signals | null } | undefined;
      let kill: NodeJS.Timeout | undefined;
      let closeWait: NodeJS.Timeout | undefined;
      const clearTimers = () => {
        clearTimeout(timer);
        if (kill) clearTimeout(kill);
        if (closeWait) clearTimeout(closeWait);
      };
      const settle = (code: number | null, signal: NodeJS.Signals | null) => {
        if (settled) return;
        settled = true;
        clearTimers();
        if (code === 0 && !timedOut) resolve({ ...tails });
        else reject(Object.assign(new Error(`Command failed: ${file} ${args.join(" ")}${timedOut ? " (timed out)" : signal ? ` (${signal})` : ` (exit ${code})`}`), { code, signal, killed: timedOut }, tails));
      };
      /** Settles on the recorded exit without waiting for `close`: the pipes are held by a process the program started. */
      const forceSettle = () => {
        if (!exited) return;
        child.stdout.destroy();
        child.stderr.destroy();
        settle(exited.code, exited.signal);
      };
      const timer = setTimeout(() => {
        if (exited) { forceSettle(); return; } // it ended in time; only its pipes are still open
        timedOut = true;
        child.kill("SIGTERM");
        kill = setTimeout(() => {
          if (exited) forceSettle();
          else child.kill("SIGKILL");
        }, killGraceMs);
      }, timeoutMs ?? DEFAULT_TIMEOUT_MS);
      child.on("error", (err) => {
        if (settled) return;
        settled = true;
        clearTimers();
        reject(Object.assign(err, tails));
      });
      child.on("exit", (code, signal) => {
        exited = { code, signal };
        closeWait = setTimeout(forceSettle, closeGraceMs);
      });
      child.on("close", settle);
      child.stdin.on("error", () => { /* the program exited before reading: its status reports the failure */ });
      if (input !== undefined) child.stdin.end(input);
      else child.stdin.end();
    });
}

const streamExec = streamExecWith();

const bufferedExec: ExecFile = (file, args, opts) =>
  new Promise((resolve, reject) => {
    // execFile never spawns a shell; args is an argv array.
    const { timeoutMs, input, onOutput: _onOutput, ...rest } = opts;
    const child = nodeExecFile(file, args, { ...rest, timeout: timeoutMs ?? DEFAULT_TIMEOUT_MS, maxBuffer: 16 * 1024 * 1024 }, (err, stdout, stderr) => {
      // oxlint-disable-next-line typescript/prefer-promise-reject-errors -- `err` is node's ExecFileException, an Error
      if (err) reject(Object.assign(err, { stdout, stderr }));
      else resolve({ stdout, stderr });
    });
    // The input (a credentials message) goes to standard input only: never an argument or the environment (STORE-DLV-001).
    child.stdin?.on("error", () => { /* the program exited before reading: its status reports the failure */ });
    if (input !== undefined) child.stdin?.end(input);
    else child.stdin?.end();
  });

export interface ComposeRuntimeOptions {
  exec?: ExecFile;
  manifest?: readonly ServiceDef[];
  /** Directory holding docker-compose.yml (default: cwd). */
  cwd?: string;
  env?: NodeJS.ProcessEnv;
  /** PATH lookup used to find the docker binary (injectable for tests). */
  onPath?: (name: string, env: NodeJS.ProcessEnv) => boolean;
  /** Where a warning goes (the `data/logs` directory could not be created); standard error by default. */
  warn?: (msg: string) => void;
  /** What runs around a command that may start a container: the projections and the delivery; the settings store's by default. */
  provision?: Provisioner;
  /** The observe-scope read of the `stack` section (CTRL-STACK-035); the settings store's by default. */
  observeRead?: () => Promise<StackSettings | undefined>;
  /** The GPU detection state (CTRL-STACK-033); the process's by default. */
  gpu?: GpuState;
}

/** The detail of a failed exec: trimmed stderr, else the error message, cut to 500 characters. */
export function execDetail(err: unknown): string {
  const e = err as { message?: string; stderr?: string };
  return (e.stderr?.trim() || e.message || String(err)).slice(0, 500);
}

/** The Compose argv builder of a runtime or stack controller built from these options (CTRL-STACK-031). */
export function builderOf(o: { exec?: ExecFile; cwd?: string; env?: NodeJS.ProcessEnv; onPath?: (name: string, env: NodeJS.ProcessEnv) => boolean; observeRead?: () => Promise<StackSettings | undefined>; gpu?: GpuState }): ComposeBuilder {
  return new ComposeBuilder({
    exec: o.exec ?? defaultExec, cwd: o.cwd ?? findWorkspaceRoot() ?? process.cwd(), env: o.env ?? process.env,
    ...(o.onPath ? { onPath: o.onPath } : {}), ...(o.observeRead ? { observeRead: o.observeRead } : {}), ...(o.gpu ? { gpu: o.gpu } : {}),
  });
}

/**
 * `docker compose up -d|stop|restart <composeName>` through the docker CLI, each built by the Compose argv builder: `up` and a
 * recreate as start-scope commands, `stop` and a native `restart` as observe-scope commands (CTRL-STACK-032).
 */
// @spec CTRL-RUNTIME-001
export class ComposeRuntime implements Runtime {
  readonly name = "compose" as const;
  private exec: ExecFile;
  private manifest: readonly ServiceDef[];
  private provisioner: Provisioner | undefined;
  /** The Compose argv builder every command of this runtime goes through. */
  readonly builder: ComposeBuilder;
  constructor(private o: ComposeRuntimeOptions = {}) {
    this.exec = o.exec ?? defaultExec;
    this.manifest = o.manifest ?? SERVICE_MANIFEST;
    this.provisioner = o.provision;
    this.builder = builderOf({ ...o, cwd: this.root });
  }

  /** The workspace root: Compose's working directory, where `data/` is. */
  private get root(): string { return this.o.cwd ?? findWorkspaceRoot() ?? process.cwd(); }

  /** The provisioner, built at first use over the settings store and this runtime's builder. */
  private provision(): Provisioner {
    this.provisioner ??= defaultProvisioner(this.exec, this.builder, this.o.env ?? process.env, this.root, this.manifest);
    return this.provisioner;
  }

  /** Runs a built command, or returns why it could not be built. */
  private async runBuilt(cmd: ComposeCommand, timeoutMs?: number): Promise<RuntimeResult> {
    if (!cmd.ok) return { ok: false, detail: cmd.detail };
    try {
      await this.exec(cmd.bin, cmd.args, { env: cmd.env, cwd: this.root, ...(timeoutMs !== undefined ? { timeoutMs } : {}) });
      return { ok: true };
    } catch (err) {
      return { ok: false, detail: execDetail(err) };
    }
  }

  // @spec CTRL-RUNTIME-014, CTRL-RUNTIME-016, CTRL-RUNTIME-003, CTRL-RUNTIME-004, CTRL-RUNTIME-009, CTRL-RUNTIME-013, CTRL-STACK-012, CTRL-STACK-032, CTRL-STACK-037
  private async run(id: string, verb: string[], preset?: Readonly<Record<string, string>>): Promise<RuntimeResult> {
    const def = findService(id, this.manifest);
    if (!def) return unknown(id);
    // CTRL-STACK-037: a leftover .env stops the action before anything, with the refusal's own words.
    const refusal = this.builder.dotEnvRefusal();
    if (refusal) return { ok: false, detail: refusal };
    // `stop` only stops: observe scope, no projection and no delivery (CTRL-RUNTIME-014).
    if (verb[0] === "stop") return this.runBuilt(await this.builder.observe([...verb, def.composeName]));
    const before = await this.provision().before();
    if (!before.ok) return { ok: false, detail: before.detail };
    ensureLogsDir(this.root, this.o.warn ?? stderrWarn); // CTRL-RUNTIME-016
    // A native `restart` is an observe-scope command (CTRL-STACK-032); `up` and a recreate are start-scope commands.
    const args = [...verb, def.composeName];
    const cmd = verb[0] === "restart" ? await this.builder.observe(args)
      : await this.builder.start(before.plan, args, { named: def.composeName, ...(preset ? { isolation: preset } : {}) });
    const r = await this.runBuilt(cmd);
    if (!r.ok) return r;
    return before.after(); // CTRL-RUNTIME-018
  }

  start(id: string, opts: StartOptions = {}) { return this.run(id, ["up", "-d"], opts.env); }
  stop(id: string) { return this.run(id, ["stop"]); }
  // @spec CTRL-RUNTIME-002
  restart(id: string, opts: StartOptions = {}) {
    // `restart` keeps the container's env; recreate through `up` when overrides must be applied.
    return opts.env && Object.keys(opts.env).length > 0 ? this.run(id, ["up", "-d", "--force-recreate"], opts.env) : this.run(id, ["restart"]);
  }

  /**
   * Runs the one-shot viewer-note consolidation (`docker compose run -d --rm --name <name> consolidate`), delivers the memory
   * unit's credentials to it, follows its output and waits for it to exit. A job, not a service: the argv is fixed apart from
   * the generated name and takes nothing from the caller. `run` starts postgres and ollama if they are down.
   */
  // @spec CTRL-RUNTIME-010, CTRL-STACK-012
  consolidate(): Promise<RuntimeResult> { return this.oneShot("consolidate"); }

  /** Runs the one-shot memory re-embedding (`docker compose run -d --rm --name <name> reembed`), a fixed job like `consolidate`. */
  // @spec CTRL-RUNTIME-011
  reembed(): Promise<RuntimeResult> { return this.oneShot("reembed"); }

  // @spec CTRL-RUNTIME-010, CTRL-RUNTIME-011, CTRL-RUNTIME-018, CTRL-STACK-032
  private async oneShot(job: "consolidate" | "reembed"): Promise<RuntimeResult> {
    const refusal = this.builder.dotEnvRefusal(); // CTRL-STACK-037
    if (refusal) return { ok: false, detail: refusal };
    const before = await this.provision().before();
    if (!before.ok) return { ok: false, detail: before.detail };
    ensureLogsDir(this.root, this.o.warn ?? stderrWarn); // CTRL-RUNTIME-016
    const name = oneShotName(job);
    const cmd = await this.builder.start(before.plan, ["run", "-d", "--rm", "--name", name, job], { named: job });
    if (!cmd.ok) return { ok: false, detail: cmd.detail };
    const base = this.o.env ?? process.env;
    const bin = cmd.bin;
    try {
      await this.exec(bin, cmd.args, { env: cmd.env, cwd: this.root });
    } catch (err) {
      return { ok: false, detail: execDetail(err) };
    }
    // Waiting and following start before the delivery, so a pass that ends at once is still seen before Docker removes it.
    const waited = this.exec(bin, ["wait", name], { env: base, cwd: this.root, timeoutMs: CONSOLIDATE_TIMEOUT_MS }).then((r) => ({ ok: true as const, r }), (err: unknown) => ({ ok: false as const, err }));
    const followed = this.exec(bin, ["logs", "-f", name], { env: base, cwd: this.root, timeoutMs: CONSOLIDATE_TIMEOUT_MS }).then((r) => r, (err: unknown) => err as { stdout?: string; stderr?: string });
    const delivered = await before.after({ name, unit: "memory" });
    if (!delivered.ok) {
      try { await this.exec(bin, ["rm", "-f", name], { env: base, cwd: this.root }); } catch { /* already gone */ }
      await Promise.all([waited, followed]);
      return delivered;
    }
    const [w, logs] = await Promise.all([waited, followed]);
    const out = logs.stdout ?? "";
    const tail = (logs.stderr?.trim() || lastLine(out)).slice(0, 500);
    if (!w.ok) {
      // A job that does not end within the wait is removed, so it holds no credentials and no lock beyond the action.
      try { await this.exec(bin, ["rm", "-f", name], { env: base, cwd: this.root }); } catch { /* already gone */ }
      return { ok: false, detail: `${job} did not finish (${execDetail(w.err)}); its container ${name} was removed` };
    }
    const status = Number(w.r.stdout.trim());
    if (status === 0) {
      const last = lastLine(out);
      return last ? { ok: true, detail: last.slice(0, 500) } : { ok: true };
    }
    return { ok: false, detail: tail || `exit ${Number.isNaN(status) ? w.r.stdout.trim() : status}` };
  }
}

/** The name of a one-shot's container: the job and a random suffix, so two runs never collide. */
const oneShotName = (job: string): string => `cohost-${job}-${Date.now().toString(36)}${Math.floor(Math.random() * 1e6).toString(36)}`;

/**
 * The settings store's provisioner under the workspace root `root`: its Compose commands (`ps -q`) are observe-scope commands
 * of `builder`, every other Docker command runs the executable the builder selects with the base environment.
 */
export function defaultProvisioner(exec: ExecFile, builder: ComposeBuilder, env: NodeJS.ProcessEnv, root: string, manifest: readonly ServiceDef[]): Provisioner {
  return new ComposeProvisioner({ root, docker: builderDocker(exec, builder, root), env, source: storeSource(root), manifest });
}

/** A `DockerRun` over `builder`: a `compose` command as an observe-scope command, any other with the builder's executable. */
export function builderDocker(exec: ExecFile, builder: ComposeBuilder, root: string): DockerRun {
  return async (args, opts = {}) => {
    const extra = { cwd: root, ...(opts.timeoutMs !== undefined ? { timeoutMs: opts.timeoutMs } : {}), ...(opts.input !== undefined ? { input: opts.input } : {}) };
    if (args[0] === "compose") {
      const cmd = await builder.observe(args.slice(1));
      if (!cmd.ok) throw new Error(cmd.detail);
      return exec(cmd.bin, cmd.args, { env: cmd.env, ...extra });
    }
    const d = await builder.docker();
    if (!d.ok) throw new Error(d.detail);
    return exec(d.bin, args, { env: d.env, ...extra });
  };
}

const lastLine = (text: string): string => text.split("\n").map((l) => l.trim()).filter(Boolean).at(-1) ?? "";
