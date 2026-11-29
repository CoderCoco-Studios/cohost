import type { Logger } from "@cohost/config";
import {
  BuildProgress, BuildTerminal, ONE_SHOTS, SERVICE_MANIFEST, StackController, containerService, stackState,
  type BuildEvent, type ContainerStatus, type RuntimeResult, type ServiceController, type StackActionKind, type StackControllerOptions,
  deriveOptionalServices, type LockResult, type ServiceDerivation, type StackRead, type StackResult, type StackState, type StackStatus,
} from "@cohost/control";
import { StoreError } from "@cohost/store";
import { PlainLog, createScreen, type Screen } from "./build-log.js";

export type BusState = "connected" | "unreachable";

export interface StackSnapshot {
  state: StackState;
  docker: { ok: boolean; detail?: string };
  bus: BusState;
  action: null | { kind: StackActionKind; phase: string; startedAt: number };
  last: null | { kind: StackActionKind; ok: boolean; detail?: string; services?: ContainerStatus[]; finishedAt: number };
  /**
   * Per container; `overrides` (CTRL-STACK-016) is empty for a container that sets none and absent where the probe could not read it;
   * `stale` marks, while a launch builds, a previous run's container Compose has not yet acted on (DASH-HOST-STACK-014);
   * `oneShot` marks a one-shot job's container, and `exitCode` is its code once it has exited (DASH-HOST-STACK-001).
   */
  services: { service: string; status: string; health?: string; restartCount?: number; overrides?: Record<string, string>; stale?: true; oneShot?: true; exitCode?: number }[];
  /**
   * Whether the next Launch runs each optional service, and why not (control-plane CTRL-STACK-025 to CTRL-STACK-030); absent
   * while the settings store cannot be read (DASH-HOST-STACK-018).
   */
  derived?: ServiceDerivation[];
}

/** SQLite's primary result code for a lock another connection holds. */
const SQLITE_BUSY = 5;

/** Whether a failed read only met another connection's lock: the store's own `busy`, or SQLite's `SQLITE_BUSY`. */
function busy(e: unknown): boolean {
  if (e instanceof StoreError) return e.kind === "busy";
  const code = (e as { errcode?: unknown } | undefined)?.errcode;
  return typeof code === "number" && (code & 0xff) === SQLITE_BUSY;
}

/**
 * The optional services' derivation from one read of the settings store (settings-store STORE-SET-008). A read that fails only
 * because the store is busy answers the last derivation, so lock contention does not drop it; any other failure means the store
 * cannot be used, and answers undefined. The read carries which credentials are set, never a value, and the derivation names
 * settings only.
 */
// @spec DASH-HOST-STACK-018
export function storeDerivation(store: { stackRead(): StackRead }): () => ServiceDerivation[] | undefined {
  let last: ServiceDerivation[] | undefined;
  return () => {
    try {
      last = deriveOptionalServices(store.stackRead());
    } catch (e) {
      if (!busy(e)) last = undefined;
    }
    return last;
  };
}

export type ProgressRowState =
  | "pulling" | "pulled" | "building" | "cached" | "built"
  | "creating" | "created" | "starting" | "started" | "waiting" | "healthy"
  | "failed" | "restarting" | "done";

/** One service of the launch progress dialog: a build (launch, rebuild) or a unit restart (restart-all). */
export interface ProgressRow {
  service: string;
  state: ProgressRowState;
  step?: number;
  of?: number;
  total?: number;
  done?: number;
  cached?: number;
  current?: string;
  /** A pull's bytes downloaded and its size, where known (control-plane CTRL-STACK-054). */
  downloaded?: number;
  size?: number;
  detail?: string;
}

/** The progress record of the last launch, rebuild or restart-all (DASH-HOST-STACK-011), sent as `stack-progress` (DASH-HOST-FEED-013). */
export interface StackProgress {
  kind: StackActionKind;
  startedAt: number;
  running: boolean;
  ok?: boolean;
  finishedAt?: number;
  rows: ProgressRow[];
  /** Every plain line the record's `BuildTerminal` has yielded, dropped ones included (DASH-HOST-STACK-020). */
  logLines: number;
  failure?: { service?: string; lines: string[] };
}

/**
 * A `stack-log` message's body (DASH-HOST-FEED-014 to 017): a delta (one frame's bytes, `seq` counting up from 1 within the run
 * `run`, the record's `startedAt`) or, with `reset`, a snapshot of the record's headless terminal holding the deltas up to `seq`.
 */
export interface StackLogMessage {
  run: number;
  seq: number;
  reset?: true;
  data: string;
}

/** The record's plain-text log as `GET /stack/log` answers it (DASH-HOST-STACK-021). */
export interface StackLogFile {
  name: string;
  text: string;
}

/** A container row's states before it is up: once an action has ended well each reads healthy or started (DASH-HOST-STACK-011). */
const CONTAINER_STARTING: ReadonlySet<ProgressRowState> = new Set(["creating", "created", "starting", "started", "waiting"]);

/**
 * A build row as the record shows it (DASH-HOST-STACK-011): a started or waiting container takes its health from `health` (the
 * latest stack status, or the action's result once it has ended); after an ok action a row still building, pulling or
 * starting reads built, pulled, or healthy or started.
 */
// @spec DASH-HOST-STACK-011
export function shownRow(b: ProgressRow, health: ReadonlyMap<string, string | undefined>, ok: boolean | undefined): ProgressRow {
  const h = health.get(b.service);
  if (ok === true) {
    if (b.state === "building") return { ...b, state: "built" };
    if (b.state === "pulling") return { ...b, state: "pulled" };
    if (CONTAINER_STARTING.has(b.state)) return { ...b, state: h === "healthy" ? "healthy" : "started" };
    return b;
  }
  if (b.state !== "started" && b.state !== "waiting") return b;
  if (h === "healthy") return { ...b, state: "healthy" };
  if (h === "starting") return { ...b, state: "waiting" };
  if (h === "unhealthy") return { ...b, state: "failed", detail: "unhealthy" };
  return b;
}

/** The kinds that keep a progress record. */
const RECORDED: ReadonlySet<StackActionKind> = new Set(["launch", "rebuild", "restart"]);
export const PROGRESS_MS = 250;
/** How often the record's `BuildTerminal` is asked for a frame (DASH-HOST-STACK-019). */
export const FRAME_MS = 100;
const FAILURE_LINES = 10;
export const WAITING_LINE = "waiting for the containers to be ready";

interface ProgressState {
  kind: StackActionKind;
  startedAt: number;
  running: boolean;
  /** Set once the end sequence (DASH-HOST-STACK-024) has begun: no more output is taken. */
  ending: boolean;
  ok?: boolean;
  finishedAt?: number;
  parser?: BuildProgress;
  /** The containers of the action's result, once it has ended: the health its rows end on (DASH-HOST-STACK-011). */
  ended?: ContainerStatus[];
  restarts: ProgressRow[];
  failure?: { service?: string; lines: string[] };
  terminal: BuildTerminal;
  screen: Screen;
  log: PlainLog;
  /** The number of the last delta written to `screen` (DASH-HOST-FEED-015). */
  seq: number;
  frames?: NodeJS.Timeout;
}

/** The slice of `StackController` the service drives. */
export interface StackOps {
  status(): Promise<StackStatus>;
  /** `status` with Compose restart counts; a probe uses it when present. */
  statusWithRestarts?(): Promise<StackStatus>;
  launch(): Promise<StackResult>;
  rebuild(): Promise<StackResult>;
  stopAll(): Promise<StackResult>;
  restartAll(controller: Pick<ServiceController, "restart">): Promise<StackResult>;
  consolidate(): Promise<RuntimeResult>;
}

/** What `request` answers: started, or refused with the HTTP status the route sends. */
export type StackRequest = { ok: true; action: StackActionKind } | { ok: false; status: 409 | 503; detail: string };

/** Callbacks the stack controller reports through (DASH-HOST-STACK-007). */
export interface StackHooks {
  onPhase(kind: StackActionKind, phase: string): void;
  /** One output line of a launch's or rebuild's `docker compose up`, decoded into a build event (control-plane CTRL-STACK-020). */
  onOutput(kind: StackActionKind, event: BuildEvent): void;
  /** Takes a status the controller read itself (the launch readiness wait) as the current one. */
  observe(status: StackStatus): void;
  /** Runs `fn` after every earlier exclusive job, so two status probes never overlap. */
  exclusive<T>(fn: () => Promise<T>): Promise<T>;
}

export interface StackServiceOptions {
  log: Pick<Logger, "info" | "warn" | "error">;
  /** The feed's bus reachability (DASH-SRV-FEED-009). */
  bus: () => BusState;
  now?: () => number;
  probeMs?: number;
  /** The control plane's lifecycle lock, shared with cohostctl (DASH-HOST-STACK-009); absent means no cross-process lock. */
  lock?: { tryAcquire(action: string): LockResult };
  /** This process's pid, named as the holder in an in-process busy refusal; `process.pid` by default. */
  pid?: number;
  /** The least time between two `stack-progress` pushes (default 250 ms); 0 pushes every change. */
  progressMs?: number;
  /** The optional services' derivation (DASH-HOST-STACK-018), read at each `rederive`; undefined while the store cannot be read. */
  derive?: () => ServiceDerivation[] | undefined;
}

export const PROBE_MS = 5000;
const NOT_PROBED = "stack status has not been probed yet";

const isReady = (c: ContainerStatus): boolean => c.status === "running" && (c.health === undefined || c.health === "healthy");
const message = (err: unknown): string => (err instanceof Error ? err.message : String(err));

/**
 * The dashboard's stack state: the latest Compose status probe, the one action slot, the last result.
 * It validates and starts stack actions (the routes only map its answer to HTTP), and tells listeners (the
 * `/ws` feed) whenever the snapshot changes.
 */
// @spec DASH-HOST-STACK-001, DASH-HOST-STACK-002, DASH-HOST-STACK-003, DASH-HOST-STACK-004, DASH-HOST-STACK-005, DASH-HOST-STACK-006, DASH-HOST-STACK-007, DASH-HOST-STACK-009
export class StackService {
  private ops?: StackOps;
  private status?: StackStatus;
  private derived?: ServiceDerivation[];
  private slot?: string;
  private unlock?: () => void;
  private foreign?: string;
  private action: StackSnapshot["action"] = null;
  private last: StackSnapshot["last"] = null;
  private waiting = false;
  private probing = false;
  private chain: Promise<unknown> = Promise.resolve();
  private listeners = new Set<(s: StackSnapshot) => void>();
  private lastKey = "";
  private timer?: NodeJS.Timeout;
  private now: () => number;
  private record?: ProgressState;
  private progressListeners = new Set<(p: StackProgress) => void>();
  private progressTimer?: NodeJS.Timeout;
  private progressDirty = false;
  private logListeners = new Set<(m: StackLogMessage) => void>();
  /** The last restart count of each container, by container id, for the containers of the latest status (DASH-HOST-STACK-016). */
  private counts = new Map<string, number>();

  constructor(private o: StackServiceOptions) {
    this.now = o.now ?? Date.now;
  }

  attach(ops: StackOps): void { this.ops = ops; }

  readonly hooks: StackHooks = {
    onPhase: (kind, phase) => this.onPhase(kind, phase),
    onOutput: (kind, line) => this.onOutput(kind, line),
    observe: (s) => this.observe(s),
    exclusive: (fn) => {
      const run = this.chain.then(fn, fn);
      this.chain = run.catch(() => {});
      return run;
    },
  };

  // @spec DASH-HOST-STACK-001, DASH-HOST-STACK-010
  snapshot(): StackSnapshot {
    const st = this.status;
    const running = this.action?.kind === "launch" || this.action?.kind === "rebuild" ? "launch" : this.action?.kind === "stop" ? "stop" : undefined;
    const docker = st ? st.docker : { ok: false, detail: NOT_PROBED };
    const stale = this.staleServices();
    return {
      state: st ? stackState(st, running) : "docker-unavailable",
      docker,
      bus: this.o.bus(),
      action: this.action ? { ...this.action } : null,
      last: this.last ? { ...this.last } : null,
      services: (st?.services ?? [])
        .map((c) => {
          const oneShot = ONE_SHOTS.includes(c.service);
          return {
            service: c.service, status: c.status, ...(c.health ? { health: c.health } : {}), ...(c.restartCount !== undefined ? { restartCount: c.restartCount } : {}),
            ...(c.overrides ? { overrides: { ...c.overrides } } : {}), ...(stale?.(c) ? { stale: true as const } : {}),
            ...(oneShot ? { oneShot: true as const } : {}), ...(oneShot && c.exitCode !== undefined ? { exitCode: c.exitCode } : {}),
          };
        })
        .toSorted((a, b) => (a.service < b.service ? -1 : a.service > b.service ? 1 : 0)),
      ...(this.derived ? { derived: this.derived.map((d) => ({ ...d })) } : {}),
    };
  }

  /**
   * Reads the derivation again (one read of the settings store) and tells listeners when the snapshot changed: called after each
   * status probe and after each successful settings or secret write, never by `GET /stack` (DASH-HOST-STACK-018).
   */
  // @spec DASH-HOST-STACK-018, DASH-SRV-FEED-008
  rederive(): void {
    if (!this.o.derive) return;
    this.derived = this.o.derive();
    this.refresh();
  }

  // @spec DASH-SRV-FEED-008
  onChange(cb: (s: StackSnapshot) => void): () => void {
    this.listeners.add(cb);
    return () => { this.listeners.delete(cb); };
  }

  /** Recomputes the snapshot and tells listeners when it differs from the last one told. */
  refresh(): void {
    const snap = this.snapshot();
    const key = JSON.stringify(snap);
    if (key === this.lastKey) return;
    this.lastKey = key;
    for (const cb of this.listeners) cb(snap);
  }

  /**
   * While a launch or rebuild builds, the test for a previous run's container: not running, and its service named by no
   * Compose container line of this run (DASH-HOST-STACK-014). Undefined at any other time.
   */
  // @spec DASH-HOST-STACK-014
  private staleServices(): ((c: ContainerStatus) => boolean) | undefined {
    const a = this.action;
    const parser = this.record?.running ? this.record.parser : undefined;
    if (!a || (a.kind !== "launch" && a.kind !== "rebuild") || a.phase === "waiting" || !parser) return undefined;
    const names = (this.status?.services ?? []).map((c) => c.service);
    const touched = new Set(parser.touched().map((n) => containerService(n, names)));
    return (c) => c.status !== "running" && !touched.has(c.service);
  }

  /** Takes a status as current, keeping each container's restart count across reads that lack one (DASH-HOST-STACK-016). */
  // @spec DASH-HOST-STACK-016
  private observe(s: StackStatus): void {
    if (!s.docker.ok) { // a failed read lists no containers: it says nothing about the counts, so they are kept
      this.status = s;
      this.rederive();
      this.refresh();
      return;
    }
    // Rebuilt from each status, so a container that is gone (recreated under a new id, or removed) leaves no count behind.
    const next = new Map<string, number>();
    const services = s.services.map((c) => {
      if (c.id === undefined) return c;
      const prior = this.counts.get(c.id);
      const count = c.restartCount === undefined ? prior : Math.max(c.restartCount, prior ?? 0);
      if (count === undefined) return c;
      next.set(c.id, count);
      return { ...c, restartCount: count };
    });
    this.counts = next;
    const live = this.record?.running && this.record.parser ? JSON.stringify(this.progress()?.rows) : undefined;
    this.status = { ...s, services };
    this.rederive();
    this.refresh();
    // A started row takes its container's health from this status (DASH-HOST-STACK-011).
    if (live !== undefined && JSON.stringify(this.progress()?.rows) !== live) this.progressChanged();
  }

  /** The progress record of the last launch, rebuild or restart-all, or null before the first (DASH-HOST-STACK-011). */
  // @spec DASH-HOST-STACK-011, DASH-HOST-STACK-013, DASH-HOST-STACK-017
  progress(): StackProgress | null {
    const r = this.record;
    if (!r) return null;
    const rows: ProgressRow[] = r.parser
      ? r.parser.rows().map((b) => shownRow(b, new Map((r.ended ?? this.status?.services ?? []).map((c) => [c.service, c.health])), r.ok))
      : r.restarts.map((x) => ({ ...x }));
    return {
      kind: r.kind, startedAt: r.startedAt, running: r.running,
      ...(r.ok !== undefined ? { ok: r.ok } : {}), ...(r.finishedAt !== undefined ? { finishedAt: r.finishedAt } : {}),
      rows, logLines: r.log.count,
      ...(r.failure ? { failure: { ...r.failure, lines: [...r.failure.lines] } } : {}),
    };
  }

  /** Hears each change of the progress record, at most one per `progressMs`, and the end at once (DASH-HOST-FEED-013). */
  onProgress(cb: (p: StackProgress) => void): () => void {
    this.progressListeners.add(cb);
    return () => { this.progressListeners.delete(cb); };
  }

  private emitProgress(): void {
    this.progressDirty = false;
    const p = this.progress();
    if (p) for (const cb of this.progressListeners) cb(p);
  }

  /** Leading and trailing throttle: a change with no push in the window goes at once; later ones wait for the window's end. */
  // @spec DASH-HOST-FEED-013
  private progressChanged(flush = false): void {
    const ms = this.o.progressMs ?? PROGRESS_MS;
    if (ms <= 0) {
      this.emitProgress();
      return;
    }
    if (flush) {
      if (this.progressTimer) clearTimeout(this.progressTimer);
      this.progressTimer = undefined;
      this.emitProgress();
      // A record that has just started opens a window, so the output that follows at once waits for its end.
      if (this.record?.running) this.openWindow(ms);
      return;
    }
    if (this.progressTimer) {
      this.progressDirty = true;
      return;
    }
    this.emitProgress();
    this.openWindow(ms);
  }

  /** Starts a throttle window; at its end the latest record goes out when it changed meanwhile, and the next window opens. */
  private openWindow(ms: number): void {
    const window = () => {
      this.progressTimer = undefined;
      if (!this.progressDirty) return;
      this.emitProgress();
      this.openWindow(ms);
    };
    this.progressTimer = setTimeout(window, ms);
    this.progressTimer.unref?.();
  }

  /** Hears each `stack-log` delta and each new record's empty snapshot (DASH-HOST-FEED-015, DASH-HOST-FEED-017). */
  onLog(cb: (m: StackLogMessage) => void): () => void {
    this.logListeners.add(cb);
    return () => { this.logListeners.delete(cb); };
  }

  /** Hands `m` to every listener; one that throws is logged and does not stop the others (this runs inside xterm's write callbacks). */
  private emitLog(m: StackLogMessage): void {
    for (const cb of this.logListeners) {
      try { cb(m); } catch (err) { this.o.log.error({ err }, "stack-log listener failed"); }
    }
  }

  /**
   * A `reset` snapshot of the record's headless terminal, taken from the completion callback of a write issued after every
   * earlier frame's, so it holds every delta up to its `seq` and none after it (DASH-HOST-FEED-014). `done` is called synchronously
   * inside that callback, before the callback of any frame written after it, so a receiver that sends the snapshot there sends
   * it ahead of the next delta; with null at once when there is no record. A `done` that throws is logged.
   */
  // @spec DASH-HOST-FEED-014
  logSnapshot(done: (m: StackLogMessage | null) => void): void {
    const call = (m: StackLogMessage | null): void => {
      try { done(m); } catch (err) { this.o.log.error({ err }, "stack-log snapshot receiver failed"); }
    };
    const r = this.record;
    if (!r) { call(null); return; }
    const seq = r.seq;
    r.screen.write("", () => call({ run: r.startedAt, seq, reset: true, data: r.screen.serialize() }));
  }

  /** The record's plain-text log as a file, or null when there is no record (DASH-HOST-STACK-021). */
  // @spec DASH-HOST-STACK-021
  logFile(): StackLogFile | null {
    const r = this.record;
    return r ? { name: `cohost-${r.kind}-${r.startedAt}.log`, text: r.log.text() } : null;
  }

  /** A new record: its `BuildTerminal`, headless terminal and plain-text log, and the 100 ms frames (DASH-HOST-STACK-011, -019). */
  // @spec DASH-HOST-STACK-011, DASH-HOST-STACK-012, DASH-HOST-STACK-019, DASH-HOST-STACK-020
  private newRecord(kind: StackActionKind, startedAt: number): ProgressState {
    const log = new PlainLog();
    const r: ProgressState = {
      kind, startedAt, running: true, ending: false, restarts: [], seq: 0, log, screen: createScreen(),
      terminal: new BuildTerminal({
        start: startedAt,
        onPlain: (line) => {
          log.add(line);
          this.o.log.info(`${kind} | ${line}`);
        },
      }),
      ...(kind === "restart" ? {} : { parser: new BuildProgress([...SERVICE_MANIFEST.map((d) => d.composeName), ...ONE_SHOTS]) }),
    };
    r.frames = setInterval(() => void this.writeFrame(r), FRAME_MS);
    r.frames.unref?.();
    return r;
  }

  /** Asks the record's `BuildTerminal` for a frame and writes a non-empty one; its delta goes out once written (DASH-HOST-FEED-015). */
  // @spec DASH-HOST-STACK-019, DASH-HOST-FEED-015
  private writeFrame(r: ProgressState): Promise<void> {
    const data = r.terminal.frame(this.now());
    if (data === "") return Promise.resolve();
    const seq = ++r.seq;
    return new Promise((resolve) => r.screen.write(data, () => {
      this.emitLog({ run: r.startedAt, seq, data });
      resolve();
    }));
  }

  /** One decoded `up` output line: to the record's `BuildTerminal` and the parser (DASH-HOST-STACK-011). */
  // @spec DASH-HOST-STACK-011
  private onOutput(kind: StackActionKind, event: BuildEvent): void {
    const r = this.record;
    if (!r || !r.running || r.ending || r.kind !== kind) return;
    const before = r.log.count;
    r.terminal.push(event);
    const rowsChanged = r.parser?.push(event) ?? false;
    if (rowsChanged) this.refresh(); // a container line can end a container's stale mark
    if (rowsChanged || r.log.count !== before) this.progressChanged();
  }

  private onPhase(kind: StackActionKind, phase: string): void {
    if (!this.action || this.action.kind !== kind) return;
    this.action.phase = phase;
    const r = this.record;
    const live = r?.running && !r.ending && r.kind === kind ? r : undefined;
    if (kind === "restart" && live && phase.startsWith("restarting ")) { // DASH-HOST-STACK-013
      const id = phase.slice("restarting ".length);
      for (const row of live.restarts) if (row.state === "restarting") row.state = "done";
      live.restarts.push({ service: id, state: "restarting" });
      live.terminal.line(phase);
      this.progressChanged();
    }
    if ((kind === "launch" || kind === "rebuild") && phase === "waiting") {
      this.waiting = true;
      if (live) { // DASH-HOST-STACK-023
        live.terminal.line(WAITING_LINE);
        this.progressChanged();
      }
    }
    this.refresh();
    if (!this.waiting) void this.probe();
  }

  /** One status probe; skipped while another is in flight or a launch's readiness wait supplies the statuses. */
  // @spec DASH-HOST-STACK-007
  async probe(): Promise<void> {
    if (!this.ops || this.probing || this.waiting) return;
    this.probing = true;
    try {
      this.observe(await (this.ops.statusWithRestarts ? this.ops.statusWithRestarts() : this.ops.status()));
    } catch (err) {
      this.observe({ docker: { ok: false, detail: message(err).slice(0, 500) }, services: [] });
    } finally {
      this.probing = false;
    }
  }

  /** Probes now and then every `probeMs` (default 5000) until `stop()`. */
  start(): void {
    void this.probe();
    this.timer = setInterval(() => void this.probe(), this.o.probeMs ?? PROBE_MS);
    this.timer.unref?.();
  }

  stop(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = undefined;
  }

  /** Claims the one action slot for a per-service lifecycle request; the returned function frees it. Undefined when busy. */
  // @spec DASH-HOST-STACK-003, DASH-HOST-STACK-009
  tryAcquire(kind: string): (() => void) | undefined {
    if (this.slot) return undefined;
    const held = this.takeLock(kind);
    if (!held.ok) return undefined;
    this.slot = kind;
    return () => { if (this.slot === kind) { this.slot = undefined; held.release(); } };
  }

  /** What holds the slot now (a stack action's kind or `service-<action>`), if anything. */
  busyKind(): string | undefined { return this.slot; }

  /** The `detail` of a refused claim: the in-process holder, else the other process holding the lock. */
  busyDetail(): string { return this.slot ? this.inProcessDetail(this.slot) : this.foreign ?? "busy"; }

  /** The lock's refusal text (CTRL-LOCK-002) for the action this process is running. */
  private inProcessDetail(kind: string): string { return `busy: ${kind} held by dashboard (pid ${this.o.pid ?? process.pid})`; }

  /** Takes the cross-process lock; a refusal is remembered as the `busy` detail. */
  private takeLock(kind: string): LockResult {
    this.foreign = undefined;
    const r = this.o.lock?.tryAcquire(kind) ?? { ok: true as const, release: () => {} };
    if (!r.ok) this.foreign = r.detail;
    return r;
  }

  /** Validates a stack action (DASH-HOST-STACK-003 to 005) and, when allowed, starts it in the background. */
  // @spec DASH-HOST-STACK-002, DASH-HOST-STACK-003, DASH-HOST-STACK-004, DASH-HOST-STACK-005, DASH-HOST-STACK-009
  request(kind: StackActionKind, restarter: Pick<ServiceController, "restart">): StackRequest {
    if (this.slot) return { ok: false, status: 409, detail: this.inProcessDetail(this.slot) };
    const st = this.status;
    if (!st || !st.docker.ok || !this.ops) return { ok: false, status: 503, detail: st?.docker.detail ?? NOT_PROBED };
    if (kind === "restart" && stackState(st) === "down") return { ok: false, status: 409, detail: "the stack is down: nothing to restart; launch it first" };
    if (kind === "consolidate" && st.services.some((c) => c.service === "memory" && c.status === "running")) {
      return { ok: false, status: 409, detail: "the memory service is running and consolidates on its own; stop the stack (or memory) first" };
    }
    const held = this.takeLock(kind);
    if (!held.ok) return { ok: false, status: 409, detail: held.detail };
    this.slot = kind;
    this.unlock = held.release;
    this.action = { kind, phase: "starting", startedAt: this.now() };
    if (RECORDED.has(kind)) {
      const old = this.record;
      const r = this.newRecord(kind, this.action.startedAt);
      this.record = r;
      // Disposed once every write queued on it (a connect's snapshot included) has completed.
      old?.screen.write("", () => old.screen.dispose());
      this.emitLog({ run: r.startedAt, seq: 0, reset: true, data: r.screen.serialize() }); // DASH-HOST-FEED-017: before its first stack-progress
      this.progressChanged(true);
    }
    this.o.log.info({ kind }, `stack ${kind} started`);
    this.refresh();
    void this.run(kind, this.ops, restarter);
    return { ok: true, action: kind };
  }

  // @spec DASH-HOST-STACK-006
  private async run(kind: StackActionKind, ops: StackOps, restarter: Pick<ServiceController, "restart">): Promise<void> {
    let res: StackResult | RuntimeResult;
    try {
      res = kind === "launch" ? await ops.launch()
        : kind === "rebuild" ? await ops.rebuild()
        : kind === "stop" ? await ops.stopAll()
        : kind === "restart" ? await ops.restartAll(restarter)
        : await ops.consolidate();
    } catch (err) {
      res = { ok: false, detail: message(err) };
    }
    const r = this.record;
    if (r?.running && r.kind === kind) {
      try {
        await this.endRecord(r, res);
      } catch (err) { // the slot and the lock below are freed whatever happens here
        this.o.log.error({ err, kind }, `stack ${kind}: ending its progress record failed`);
      }
    }
    const notReady = ((res as StackResult).services ?? [])
      .filter((c) => !ONE_SHOTS.includes(c.service) && !isReady(c))
      .map((c) => ({ service: c.service, status: c.status, ...(c.health ? { health: c.health } : {}) }));
    this.last = { kind, ok: res.ok, ...(res.detail ? { detail: res.detail } : {}), ...(notReady.length ? { services: notReady } : {}), finishedAt: this.now() };
    if (r?.running && r.kind === kind) {
      r.running = false;
      r.ok = res.ok;
      r.finishedAt = this.now();
    }
    this.slot = undefined;
    this.unlock?.();
    this.unlock = undefined;
    this.action = null;
    this.waiting = false;
    if (res.ok) this.o.log.info({ kind, detail: res.detail }, `stack ${kind} finished`);
    else this.o.log.warn({ kind, detail: res.detail }, `stack ${kind} failed`);
    this.refresh();
    if (r?.kind === kind) this.progressChanged(true);
    void this.probe();
  }

  /**
   * The end of a record's action, in the order of DASH-HOST-STACK-024: restart-all's per-unit outcomes and their lines; the failure;
   * the result's detail line of a launch or rebuild; then the `BuildTerminal` stream ended and its last frame written at once,
   * resolving once that frame's delta has gone out (DASH-HOST-FEED-018), so the final `stack-progress` follows it.
   */
  // @spec DASH-HOST-STACK-013, DASH-HOST-STACK-017, DASH-HOST-STACK-019, DASH-HOST-STACK-023, DASH-HOST-STACK-024, DASH-HOST-FEED-018
  private async endRecord(r: ProgressState, res: StackResult | RuntimeResult): Promise<void> {
    r.ending = true;
    if (r.frames) clearInterval(r.frames);
    r.frames = undefined;
    if (r.kind === "restart") {
      for (const o of (res as StackResult).restarts ?? []) {
        let row = r.restarts.find((x) => x.service === o.id);
        if (!row) {
          row = { service: o.id, state: "restarting" };
          r.restarts.push(row);
        }
        row.state = o.ok ? "done" : "failed";
        if (!o.ok) row.detail = o.detail ?? "failed";
        r.terminal.line(o.ok ? `${o.id} restarted` : `${o.id} failed: ${o.detail ?? "failed"}`);
      }
      const failed = r.restarts.find((x) => x.state === "failed");
      if (failed) r.failure = { service: failed.service, lines: [failed.detail ?? "failed"] };
      else if (!res.ok) r.failure = { lines: [res.detail ?? "failed"] };
    } else {
      r.ended = (res as StackResult).services ?? this.status?.services ?? [];
      if (!res.ok) {
        const built = r.log.tail(FAILURE_LINES);
        r.failure = r.parser?.failure() ?? (built.length ? { lines: built } : { lines: [res.detail ?? "failed"] });
      }
      if (res.detail) r.terminal.line(res.detail);
    }
    r.terminal.finish(res.ok, this.now());
    await this.writeFrame(r);
  }
}

/** A `StackController` whose every status read (the launch readiness wait's included) is serialised and reported to the service. */
export class ObservedStackController extends StackController {
  constructor(options: StackControllerOptions, private hooks: Pick<StackHooks, "observe" | "exclusive">) {
    super(options);
  }

  override status(): Promise<StackStatus> {
    return this.hooks.exclusive(async () => {
      const s = await super.status();
      this.hooks.observe(s);
      return s;
    });
  }

  /** Serialised like `status`, but observed only by its caller: the plain read inside it never reaches the snapshot (DASH-HOST-STACK-015). */
  // @spec DASH-HOST-STACK-015
  override statusWithRestarts(): Promise<StackStatus> {
    return this.hooks.exclusive(() => super.statusWithRestarts());
  }
}
