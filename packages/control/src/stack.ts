import { findWorkspaceRoot, ISOLATION_ENV, ISOLATION_OVERRIDES } from "@cohost/config";
import type { ServiceController } from "./controller.js";
import { SERVICE_MANIFEST, type ServiceDef } from "./manifest.js";
import { ensureLogsDir, stderrWarn } from "./logs-dir.js";
import { decodeBuildLine, type BuildEvent } from "./build-progress.js";
import { ComposeRuntime, defaultExec, defaultProvisioner, execDetail, type ExecFile, type OutputStream, type RuntimeResult } from "./runtime.js";
import type { Provisioner } from "./provision.js";
import { OPTIONAL_SERVICES, type ComposeBuilder, type ComposeCommand, type GpuState, type StackSettings, type StartPlan } from "./compose.js";

/** One container of the Compose project, as `docker compose ps` reports it. */
export interface ContainerStatus {
  service: string;
  status: string;
  /** The container ID Compose reports, so a caller can tell a recreated container from the one before it. */
  id?: string;
  health?: string;
  exitCode?: number;
  /** Compose's restart count for the container, when `statusWithRestarts` read it. */
  restartCount?: number;
  /**
   * The isolation overrides the container was started with (`COHOST_ISOLATION`, CFG-ISO-006 names with non-empty values), an
   * empty object when it sets none; absent where `statusWithRestarts` could not read them.
   */
  overrides?: Record<string, string>;
}

export interface StackStatus {
  docker: { ok: boolean; detail?: string };
  services: ContainerStatus[];
}

export type StackActionKind = "launch" | "rebuild" | "stop" | "restart" | "consolidate";
export type StackState = "docker-unavailable" | "stopping" | "starting" | "down" | "up" | "degraded";

export interface RestartOutcome { id: string; ok: boolean; detail?: string }

export interface StackResult {
  ok: boolean;
  detail?: string;
  /** The last status the action saw (launch, restart-all). */
  services?: ContainerStatus[];
  /** Per-unit outcomes of restart-all, in manifest order. */
  restarts?: RestartOutcome[];
}

export interface StackControllerOptions {
  exec?: ExecFile;
  /** Compose's working directory: the workspace root, else the process cwd. */
  cwd?: string;
  env?: NodeJS.ProcessEnv;
  manifest?: readonly ServiceDef[];
  onPhase?: (kind: StackActionKind, phase: string) => void;
  /** Each line the `docker compose up` of a launch or rebuild prints, decoded into a build event (CTRL-STACK-020, CTRL-STACK-039). */
  onOutput?: (kind: StackActionKind, event: BuildEvent) => void;
  /** PATH lookup used to find the docker binary (injectable for tests). */
  onPath?: (name: string, env: NodeJS.ProcessEnv) => boolean;
  sleep?: (ms: number) => Promise<void>;
  now?: () => number;
  /** What runs around Launch and Rebuild: the projections and the delivery; the settings store's by default, shared with the runtime. */
  provision?: Provisioner;
  /** Where a warning goes (the `data/logs` directory could not be created); standard error by default. */
  warn?: (msg: string) => void;
  /** The observe-scope read of the `stack` section (CTRL-STACK-035); the settings store's by default. */
  observeRead?: () => Promise<StackSettings | undefined>;
  /** The GPU detection state (CTRL-STACK-033); the process's by default. */
  gpu?: GpuState;
}

/** Containers that run to completion; they are never waited for and never count as down or degraded. */
export const ONE_SHOTS: readonly string[] = ["models", "consolidate", "reembed"];

export const LAUNCH_TIMEOUT_MS = 30 * 60_000;
export const READY_TIMEOUT_MS = 180_000;
export const POLL_INTERVAL_MS = 2000;
export const STOP_TIMEOUT_MS = 300_000;
export const STATUS_TIMEOUT_MS = 10_000;
export const REMOVE_TIMEOUT_MS = 120_000;

const CONTAINER_ID = /^[0-9a-f]{12,64}$/;
/** One line per container: Compose service, restart count and the environment as a JSON array of `NAME=value` entries. */
const INSPECT_FORMAT = '{{index .Config.Labels "com.docker.compose.service"}} {{.RestartCount}} {{json .Config.Env}}';

/**
 * The isolation overrides in one container's environment (a JSON array of `NAME=value`): the `COHOST_ISOLATION` entry's object
 * kept to the names of `ISOLATION_OVERRIDES` that have a non-empty string value, `{}` when the entry is absent or empty (the usual case), undefined when
 * the environment or the entry is not what it should be. Every other entry is dropped here and never returned or logged.
 */
function isolationOf(envJson: string): Record<string, string> | undefined {
  let env: unknown;
  try { env = JSON.parse(envJson); } catch { return undefined; }
  if (env === null) return {};
  if (!Array.isArray(env)) return undefined;
  const prefix = `${ISOLATION_ENV}=`;
  const entry = env.find((e): e is string => typeof e === "string" && e.startsWith(prefix));
  const text = entry?.slice(prefix.length).trim();
  if (text === undefined || text === "") return {};
  let value: unknown;
  try { value = JSON.parse(text); } catch { return undefined; }
  if (value === null || typeof value !== "object" || Array.isArray(value)) return undefined;
  const out: Record<string, string> = {};
  for (const [name, v] of Object.entries(value)) if (Object.hasOwn(ISOLATION_OVERRIDES, name) && typeof v === "string" && v !== "") out[name] = v;
  return out;
}

const isLongRunning = (c: ContainerStatus): boolean => !ONE_SHOTS.includes(c.service);
const isReady = (c: ContainerStatus): boolean => c.status === "running" && (c.health === undefined || c.health === "healthy");
const describe = (c: ContainerStatus): string => `${c.service} (${c.status}${c.health ? `, ${c.health}` : ""})`;

/** Parses `docker compose ps --format json`: a JSON array, or one JSON object per line. Throws on anything else. */
function parsePs(stdout: string): ContainerStatus[] {
  const text = stdout.trim();
  if (text === "") return [];
  const rows: unknown[] = text.startsWith("[") ? JSON.parse(text) : text.split("\n").filter((l) => l.trim()).map((l) => JSON.parse(l));
  if (!Array.isArray(rows)) throw new Error("unexpected output from docker compose ps");
  return rows.map((r) => {
    const o = r as { ID?: unknown; Service?: unknown; State?: unknown; Health?: unknown; ExitCode?: unknown };
    if (typeof o.Service !== "string" || typeof o.State !== "string") throw new Error("unexpected output from docker compose ps");
    return {
      service: o.Service, status: o.State,
      ...(typeof o.ID === "string" && o.ID !== "" ? { id: o.ID } : {}),
      ...(typeof o.Health === "string" && o.Health !== "" ? { health: o.Health } : {}),
      ...(o.State === "exited" && typeof o.ExitCode === "number" ? { exitCode: o.ExitCode } : {}),
    };
  });
}

/** The longest output line kept (UTF-16 code units); a longer one is dropped as it arrives and stands as a text line. */
export const LINE_MAX_CHARS = 1_048_576;

/** One line of a stream: its text, or how long a dropped over-long line was. */
export type SplitLine = { line: string } | { dropped: number };

/**
 * Splits one stream's chunks into lines on `\n`, one trailing `\r` removed, holding a partial line until its end arrives or
 * `end()` is called. A line longer than `LINE_MAX_CHARS` is dropped as it arrives, no more of it held, and stands as its length.
 */
// @spec CTRL-STACK-038
export class LineSplitter {
  private rest = "";
  /** The length of the line being dropped, when the held line has passed the limit. */
  private dropping?: number;

  push(chunk: string): SplitLine[] {
    const out: SplitLine[] = [];
    let from = 0;
    for (let nl = chunk.indexOf("\n"); nl !== -1; nl = chunk.indexOf("\n", from)) {
      out.push(this.close(chunk.slice(from, nl)));
      from = nl + 1;
    }
    this.hold(chunk.slice(from));
    return out;
  }

  end(): SplitLine[] {
    if (this.dropping === undefined && this.rest === "") return [];
    return [this.close("")];
  }

  private hold(part: string): void {
    if (this.dropping !== undefined) { this.dropping += part.length; return; }
    if (this.rest.length + part.length > LINE_MAX_CHARS) {
      this.dropping = this.rest.length + part.length;
      this.rest = "";
      return;
    }
    this.rest += part;
  }

  private close(part: string): SplitLine {
    this.hold(part);
    const dropped = this.dropping;
    let line = this.rest;
    this.rest = "";
    this.dropping = undefined;
    if (dropped !== undefined) return { dropped };
    if (line.endsWith("\r")) line = line.slice(0, -1);
    return { line };
  }
}

/** The message of a thrown error, without the captured output an exec attaches to it. */
const errorMessage = (err: unknown): string => (err instanceof Error ? err.message : typeof err === "string" ? err : "");

/** The last non-empty line of a text, trimmed. */
const lastNonEmpty = (text: string): string => text.split("\n").map((l) => l.trim()).filter(Boolean).at(-1) ?? "";

/**
 * The one stack state a status and the running action (if any) add up to. Pure, so the dashboard and
 * `cohostctl launch` share the readiness test.
 */
// @spec CTRL-STACK-011
export function stackState(status: StackStatus, running?: "launch" | "stop"): StackState {
  if (!status.docker.ok) return "docker-unavailable";
  if (running === "stop") return "stopping";
  if (running === "launch") return "starting";
  const long = status.services.filter(isLongRunning);
  if (!long.some((c) => c.status === "running")) return "down";
  const notReady = long.filter((c) => !isReady(c));
  if (notReady.length === 0) return "up";
  return notReady.every((c) => c.status === "running" && c.health === "starting") ? "starting" : "degraded";
}

/**
 * Whole-stack actions (launch, stop-all, restart-all, consolidate) and the Compose status probe, shared by the
 * dashboard and cohostctl. Every command is a fixed argv run without a shell; nothing a caller passes reaches one.
 */
// @spec CTRL-STACK-001, CTRL-STACK-009, CTRL-STACK-010
export class StackController {
  private exec: ExecFile;
  private cwd: string;
  private env: NodeJS.ProcessEnv;
  private manifest: readonly ServiceDef[];
  private sleep: (ms: number) => Promise<void>;
  private now: () => number;
  private runtime: ComposeRuntime;
  private provisioner: Provisioner | undefined;
  private builder: ComposeBuilder;

  constructor(private o: StackControllerOptions = {}) {
    this.exec = o.exec ?? defaultExec;
    this.cwd = o.cwd ?? findWorkspaceRoot() ?? process.cwd();
    this.env = o.env ?? process.env;
    this.manifest = o.manifest ?? SERVICE_MANIFEST;
    this.sleep = o.sleep ?? ((ms) => new Promise((r) => setTimeout(r, ms)));
    this.now = o.now ?? Date.now;
    this.provisioner = o.provision;
    this.runtime = new ComposeRuntime({
      exec: this.exec, manifest: this.manifest, cwd: this.cwd, env: this.env, ...(o.onPath ? { onPath: o.onPath } : {}), ...(o.warn ? { warn: o.warn } : {}),
      ...(o.provision ? { provision: o.provision } : {}), ...(o.observeRead ? { observeRead: o.observeRead } : {}), ...(o.gpu ? { gpu: o.gpu } : {}),
    });
    this.builder = this.runtime.builder;
  }

  private phase(kind: StackActionKind, phase: string): void {
    try { this.o.onPhase?.(kind, phase); } catch { /* a progress callback must not fail the action */ }
  }

  /**
   * Runs one Compose command built by the Compose argv builder: an observe-scope command, or a start-scope one from `plan`.
   * `COHOST_ISOLATION` is the empty string on every one (CTRL-STACK-017): the stack controller never carries a preset.
   */
  // @spec CTRL-STACK-017, CTRL-STACK-031
  private async compose(args: string[], timeoutMs: number, o: { plan?: StartPlan; onOutput?: (chunk: string, stream: OutputStream) => void } = {}): Promise<{ ok: true; stdout: string } | { ok: false; detail: string; err?: unknown }> {
    const cmd: ComposeCommand = o.plan ? await this.builder.start(o.plan, args) : await this.builder.observe(args);
    if (!cmd.ok) return { ok: false, detail: cmd.detail };
    try {
      const { stdout } = await this.exec(cmd.bin, cmd.args, { env: cmd.env, cwd: this.cwd, timeoutMs, ...(o.onOutput ? { onOutput: o.onOutput } : {}) });
      return { ok: true, stdout };
    } catch (err) {
      return { ok: false, detail: execDetail(err), err };
    }
  }

  // @spec CTRL-STACK-008
  status(): Promise<StackStatus> { return this.readStatus(); }

  /** The status probe itself; `statusWithRestarts` reads it through here so a subclass's `status` sees only its own callers. */
  protected async readStatus(): Promise<StackStatus> {
    const r = await this.compose(["ps", "--all", "--format", "json"], STATUS_TIMEOUT_MS);
    if (!r.ok) return { docker: { ok: false, detail: r.detail }, services: [] };
    try {
      return { docker: { ok: true }, services: parsePs(r.stdout) };
    } catch (err) {
      return { docker: { ok: false, detail: `cannot read docker compose ps output: ${err instanceof Error ? err.message : String(err)}`.slice(0, 500) }, services: [] };
    }
  }

  /** Appends `<service> exited <code>` for each one-shot that exited non-zero. */
  private withOneShotWarnings(res: StackResult, services: ContainerStatus[]): StackResult {
    const warn = services.filter((c) => ONE_SHOTS.includes(c.service) && c.status === "exited" && c.exitCode !== undefined && c.exitCode !== 0).map((c) => `${c.service} exited ${c.exitCode}`);
    if (warn.length === 0) return res;
    return { ...res, detail: [res.detail, ...warn].filter(Boolean).join("; ") };
  }

  /**
   * `status` plus each container's Compose restart count and isolation overrides, read with two more fixed commands (`ps -q`,
   * then one `docker inspect` over the ids it printed). A failure of either leaves the status as `status` returned it. The
   * inspect output holds every container's whole environment, tokens included: only the isolation data is kept from it.
   */
  // @spec CTRL-STACK-014, CTRL-STACK-016
  async statusWithRestarts(): Promise<StackStatus> {
    const st = await this.readStatus();
    if (!st.docker.ok) return st;
    const ids = await this.compose(["ps", "--all", "-q"], STATUS_TIMEOUT_MS);
    if (!ids.ok) return st;
    const list = ids.stdout.split("\n").map((l) => l.trim()).filter((l) => CONTAINER_ID.test(l));
    if (list.length === 0) return st;
    const docker = await this.builder.docker();
    if (!docker.ok) return st;
    let stdout: string;
    try {
      ({ stdout } = await this.exec(docker.bin, ["inspect", "--format", INSPECT_FORMAT, ...list], { env: docker.env, cwd: this.cwd, timeoutMs: STATUS_TIMEOUT_MS }));
    } catch {
      return st;
    }
    const counts = new Map<string, number>();
    const overrides = new Map<string, Record<string, string> | undefined>();
    for (const line of stdout.split("\n")) {
      const m = /^(\S+) (\d+) (.+)$/.exec(line.trim());
      if (!m) continue;
      const service = m[1]!;
      counts.set(service, Math.max(counts.get(service) ?? 0, Number(m[2])));
      const iso = isolationOf(m[3]!);
      const prior = overrides.get(service);
      overrides.set(service, iso === undefined ? prior : { ...prior, ...iso });
    }
    return {
      ...st,
      services: st.services.map((c) => {
        const found = overrides.get(c.service);
        return counts.has(c.service) ? { ...c, restartCount: counts.get(c.service)!, ...(found ? { overrides: found } : {}) } : c;
      }),
    };
  }

  /** The same as `launch`, reported under kind `rebuild`: both build, so images never lag the code. */
  // @spec CTRL-STACK-013
  rebuild(): Promise<StackResult> { return this.bringUp("rebuild"); }

  // @spec CTRL-STACK-002, CTRL-STACK-003, CTRL-STACK-004, CTRL-STACK-005, CTRL-STACK-018
  launch(): Promise<StackResult> { return this.bringUp("launch"); }

  /**
   * Removes the containers of the optional services `plan` derives off (CTRL-STACK-034): the status probe, then, when one of
   * them has a container, phase `removing` and `rm --stop --force <service>...` in manifest order as an observe-scope command,
   * which keeps every volume. Undefined when it went through (or there was nothing to remove), else the failure's detail.
   */
  // @spec CTRL-STACK-034
  private async removeDerivedOff(kind: "launch" | "rebuild", plan: StartPlan): Promise<string | undefined> {
    const offNames = OPTIONAL_SERVICES.map((s) => s.service).filter((s) => plan.derivation.some((d) => d.service === s && !d.on));
    const st = await this.readStatus();
    if (!st.docker.ok) return `cannot remove the containers of the services the settings turn off (${offNames.join(", ") || "none"}): ${st.docker.detail ?? "docker unavailable"}`.slice(0, 500);
    const present = new Set(st.services.map((c) => c.service));
    const remove = offNames.filter((s) => present.has(s));
    if (remove.length === 0) return undefined;
    this.phase(kind, "removing");
    const r = await this.compose(["rm", "--stop", "--force", ...remove], REMOVE_TIMEOUT_MS);
    if (r.ok) return undefined;
    const e = r.err as { stdout?: string; stderr?: string } | undefined;
    return `cannot remove ${remove.join(", ")}: ${lastNonEmpty(e?.stderr ?? "") || lastNonEmpty(e?.stdout ?? "") || r.detail}`.slice(0, 500);
  }

  // @spec CTRL-RUNTIME-016, CTRL-RUNTIME-014, CTRL-RUNTIME-018, CTRL-STACK-020, CTRL-STACK-033, CTRL-STACK-034, CTRL-STACK-037, CTRL-STACK-038
  private async bringUp(kind: "launch" | "rebuild"): Promise<StackResult> {
    const refusal = this.builder.dotEnvRefusal(); // CTRL-STACK-037: before the projections, in its own words
    if (refusal) return { ok: false, detail: refusal };
    this.provisioner ??= defaultProvisioner(this.exec, this.builder, this.env, this.cwd, this.manifest);
    const before = await this.provisioner.before();
    if (!before.ok) return { ok: false, detail: before.detail };
    await this.builder.detectGpu(before.plan.stack); // CTRL-STACK-033: each launch and rebuild detects again
    const removal = await this.removeDerivedOff(kind, before.plan);
    if (removal !== undefined) return { ok: false, detail: removal };
    this.phase(kind, "compose-build");
    ensureLogsDir(this.cwd, this.o.warn ?? stderrWarn); // CTRL-RUNTIME-016
    // One splitter per stream: a partial line of standard output is never joined to one of standard error.
    const splitters: Record<OutputStream, LineSplitter> = { stdout: new LineSplitter(), stderr: new LineSplitter() };
    let lastError: string | undefined;
    let lastText: string | undefined;
    const emit = (stream: OutputStream, l: SplitLine) => {
      const event: BuildEvent | undefined = "dropped" in l
        ? { type: "text", stream, line: `[output line of ${l.dropped} characters dropped]` }
        : decodeBuildLine(l.line, stream);
      if (!event) return;
      if (event.type === "compose-error") lastError = event.message;
      else if (event.type === "text") lastText = event.line;
      try { this.o.onOutput?.(kind, event); } catch { /* a progress callback must not fail the action */ }
    };
    const up = await this.compose(["--progress", "json", "up", "-d", "--build", "--remove-orphans"], LAUNCH_TIMEOUT_MS, { plan: before.plan, onOutput: (chunk, stream) => {
      for (const l of splitters[stream].push(chunk)) emit(stream, l);
    } });
    for (const stream of ["stdout", "stderr"] as const) for (const l of splitters[stream].end()) emit(stream, l);
    if (!up.ok) {
      // Compose ends a failed build with its error object; the line that says why is the last of its message.
      const errorLine = lastError === undefined ? "" : lastNonEmpty(lastError);
      const detail = errorLine || lastText || errorMessage(up.err) || up.detail;
      return { ok: false, detail: detail.slice(0, 500) };
    }
    const delivered = await before.after();
    if (!delivered.ok) return { ok: false, detail: delivered.detail ?? "a delivery failed" };
    this.phase(kind, "waiting");
    const started = this.now();
    for (;;) {
      const st = await this.status();
      if (!st.docker.ok) return { ok: false, detail: `docker unavailable while waiting: ${st.docker.detail ?? "unknown error"}` };
      const notReady = st.services.filter((c) => isLongRunning(c) && !isReady(c));
      if (notReady.length === 0) return this.withOneShotWarnings({ ok: true, services: st.services }, st.services);
      if (this.now() - started >= READY_TIMEOUT_MS) {
        const detail = `not ready after ${READY_TIMEOUT_MS / 1000}s: ${notReady.map(describe).join(", ")}`;
        return this.withOneShotWarnings({ ok: false, detail, services: st.services }, st.services);
      }
      await this.sleep(POLL_INTERVAL_MS);
    }
  }

  // @spec CTRL-STACK-006
  async stopAll(): Promise<StackResult> {
    this.phase("stop", "stopping");
    const r = await this.compose(["stop"], STOP_TIMEOUT_MS);
    return r.ok ? { ok: true } : { ok: false, detail: r.detail };
  }

  // @spec CTRL-STACK-007
  async restartAll(controller: Pick<ServiceController, "restart">): Promise<StackResult> {
    const st = await this.status();
    if (!st.docker.ok) return { ok: false, detail: st.docker.detail ?? "docker unavailable" };
    const running = new Set(st.services.filter((c) => c.status === "running").map((c) => c.service));
    const restarts: RestartOutcome[] = [];
    for (const def of this.manifest) {
      if (!def.pnpmFilter || !running.has(def.composeName)) continue;
      this.phase("restart", `restarting ${def.id}`);
      const r = await controller.restart(def.id);
      restarts.push({ id: def.id, ok: r.ok, ...(r.detail ? { detail: r.detail } : {}) });
    }
    if (restarts.length === 0) return { ok: false, detail: "no application service is running", services: st.services, restarts };
    const failed = restarts.filter((x) => !x.ok);
    return {
      ok: failed.length === 0,
      ...(failed.length ? { detail: failed.map((x) => `${x.id}${x.detail ? `: ${x.detail}` : " failed"}`).join("; ") } : {}),
      services: st.services, restarts,
    };
  }

  /** The viewer-note one-shot through the per-unit runtime, which already runs the same docker binary and cwd. */
  // @spec CTRL-STACK-009
  async consolidate(): Promise<RuntimeResult> {
    this.phase("consolidate", "running");
    return this.runtime.consolidate();
  }
}
