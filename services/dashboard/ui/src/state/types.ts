/** Wire types of the dashboard's HTTP routes and `/ws` feed, as the UI uses them (design: HTTP surface, Feed and health). */

export type HealthState = "up" | "degraded" | "stale" | "down" | "unknown" | "crash-looping";

export interface Heartbeat {
  service: string;
  mode?: string;
  detail?: string;
  startedAt?: number;
  deps?: Record<string, string>;
  [key: string]: unknown;
}

export interface ServiceHealth {
  service: string;
  state: HealthState;
  heartbeat?: Heartbeat;
  /** Milliseconds since the latest heartbeat, at the moment the snapshot was sent. */
  lastSeenAgeMs?: number;
  restarts: number;
  containerRestarts?: number;
  needs?: { service: string; state: HealthState }[];
}

export type StackState = "docker-unavailable" | "down" | "starting" | "up" | "degraded" | "stopping";
export type StackActionKind = "launch" | "stop" | "restart" | "consolidate" | "rebuild" | "reembed" | "reflect";

export interface StackSnapshot {
  state: StackState;
  docker: { ok: boolean; detail?: string };
  bus: "connected" | "unreachable";
  action: null | { kind: StackActionKind; phase: string; startedAt: number };
  /** `personality`: what became of the personality outbox after a reflect that ended ok; no other kind carries it (DASH-HOST-STACK-028). */
  last: null | { kind: StackActionKind; ok: boolean; detail?: string; services?: { service: string; status: string; health?: string }[]; personality?: "applied" | "kept" | "none"; finishedAt: number };
  /** `version`: the version label of the container's image, where the probe read one (control-plane CTRL-STACK-067). */
  services: { service: string; status: string; health?: string; restartCount?: number; overrides?: Record<string, string>; stale?: boolean; oneShot?: boolean; exitCode?: number; version?: string }[];
  /** Whether the next Launch runs each optional service and, when not, the setting that keeps it off; absent while the store cannot be read (DASH-HOST-STACK-018). */
  derived?: { service: string; on: boolean; reason?: string }[];
  /** The app's own version and, only while the stack runs another, the versions its containers carry, sorted (DASH-HOST-STACK-029). */
  version: { app: string; stack?: string[] };
}

/** One host helper of `GET /helpers` and the `helpers` message (DASH-HOST-HELPER-002): a program the app runs on the host, outside Compose. */
export interface HelperEntry {
  id: string;
  state: "unavailable" | "stopped" | "running" | "stopping";
  /** Why the helper is `unavailable`. */
  detail?: string;
  pid?: number;
  startedAt?: number;
  /** The device the running process captures, else the stored one; empty for the default output. */
  device: string;
  /** The stored `desktop_audio.device`, which the next start captures whatever a running process captures; empty for the default output. */
  storedDevice: string;
  autostart: boolean;
  last?: { ok: boolean; exitCode?: number; signal?: string; detail?: string; finishedAt: number };
}

export type ProgressRowState =
  | "pulling" | "pulled" | "building" | "cached" | "built"
  | "creating" | "created" | "starting" | "started" | "waiting" | "healthy"
  | "failed" | "restarting" | "done";

/** One service of the launch progress dialog (DASH-HOST-UI-055). */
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

/** The `stack-progress` record of the last launch, rebuild or restart-all (DASH-HOST-FEED-013). */
export interface StackProgress {
  kind: StackActionKind;
  startedAt: number;
  running: boolean;
  ok?: boolean;
  finishedAt?: number;
  rows: ProgressRow[];
  /** Every plain line the record's build log has produced, dropped ones included (DASH-HOST-STACK-020). */
  logLines: number;
  failure?: { service?: string; lines: string[] };
}

/**
 * A `stack-log` message (DASH-HOST-FEED-014, DASH-HOST-FEED-015): a delta (one frame's bytes, `seq` counting up from 1 within the run
 * `run`, the record's `startedAt`) or, with `reset`, a snapshot of the record's terminal holding the deltas up to `seq`.
 */
export interface StackLog {
  type: "stack-log";
  run: number;
  seq: number;
  reset?: true;
  data: string;
}

/** A bus event as `/ws` carries it; `replay` is set by the server on the connect replay only. */
export interface FeedEvent {
  id: string;
  type: string;
  ts: number;
  source: string;
  data: Record<string, unknown>;
  replay?: boolean;
}

/** The `GET /services/control` answer. */
export interface ControlInfo {
  /** The container runtime: always `compose`. */
  runtime: string;
  /** True only when the dashboard was started with `--advanced` (DASH-SRV-CTRL-007). */
  advanced: boolean;
  /** The request carried a valid session cookie: this browser was unlocked by the unlock link (DASH-SRV-CTRL-007). */
  unlocked: boolean;
  /** The request is an owner request: this page is in the app's window (DASH-SHELL-OWN-006). */
  owner: boolean;
}

/** The `GET /services/manifest` unit descriptors (only what the shell and screens read). */
export interface UnitDescriptor {
  id: string;
  config: unknown;
  uses: string[];
  requires: string[];
  pause: boolean;
  test: unknown;
  infra: boolean;
  defaultMode: string;
}

/** The dashboard's one token, `CONTROL_TOKEN`. */
export type TokenKind = "control";
