import type { HealthState, ProgressRowState, ServiceHealth, StackActionKind, StackProgress, StackSnapshot, UnitDescriptor } from "../../state/types";
import { needsAttention } from "../../state/derive";
import type { StatusInfo } from "../../components/Status";

/** `45s`, or `2m 05s` from a minute up. Negative spans (a skewed clock) read as `0s`. */
export function elapsed(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
}

/** A service's last-seen age at page time `now`: the snapshot's age plus the time since it arrived; `never` when no heartbeat was seen. */
export function lastSeen(s: Pick<ServiceHealth, "lastSeenAgeMs">, arrivedAt: number, now: number): string {
  return s.lastSeenAgeMs == null ? "never" : `${elapsed(s.lastSeenAgeMs + Math.max(0, now - arrivedAt))} ago`;
}

const STATE_WHY: Partial<Record<HealthState, string>> = {
  stale: "Heartbeats have stopped; the service may be hung or stopped.",
  down: "No heartbeat for a long time; it is probably not running.",
  degraded: "It reports a problem without saying what.",
};

export interface Why { /** The plain sentence for a service that is not ok, or a note on it; absent for an ok one. */ lead?: string; /** Muted: mode, dependency states and the heartbeat detail. */ rest?: string }

/**
 * The why cell of a service row (DASH-SHELL-UI-007): a plain sentence first for a service that needs attention, in the
 * design's order of preference (a crash-loop, what it needs, the state itself), then, muted, the heartbeat's mode and
 * dependency states and its detail. A service never seen says it has not been started; the dashboard's own row says it is
 * this page.
 */
// @spec DASH-SHELL-UI-007
export function whyOf(s: ServiceHealth): Why {
  if (s.service === "dashboard") return { lead: "This page. Runs on the host, so it has no controls here." };
  const hb = s.heartbeat;
  if (!hb && s.state !== "crash-looping" && !s.needs?.length) return { lead: "No heartbeat yet. It has not been started." };
  let lead: string | undefined;
  if (s.state === "crash-looping") lead = `${s.restarts} ${s.restarts === 1 ? "restart" : "restarts"} in the last minute`;
  else if (s.needs?.length) lead = `Needs ${s.needs.map((n) => `${n.service} (${n.state})`).join(", ")}`;
  else if (!(s.state === "degraded" && hb?.state === "starting")) lead = STATE_WHY[s.state];
  const deps = Object.entries(hb?.deps ?? {}).map(([k, v]) => `${k} ${v}`);
  const rest = [typeof hb?.mode === "string" ? hb.mode : "", deps.length ? `deps: ${deps.join(", ")}` : "", typeof hb?.detail === "string" ? hb.detail : ""].filter(Boolean).join(" · ");
  return { lead, rest: rest || undefined };
}

/** A past span in plain words: `42 seconds`, `1 minute`, `14 minutes`, `3 hours`. */
export function agoWords(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const unit = (n: number, w: string) => `${n} ${w}${n === 1 ? "" : "s"}`;
  return s < 60 ? unit(s, "second") : s < 3600 ? unit(Math.floor(s / 60), "minute") : unit(Math.floor(s / 3600), "hour");
}

/** Rows needing attention (down, crash-looping, stale) first, an Off one never (DASH-HOST-UI-071); each group keeps the snapshot's (manifest) order. */
export function sortServices(list: readonly ServiceHealth[], off: ReadonlyMap<string, string> = new Map()): ServiceHealth[] {
  const attn = (s: ServiceHealth) => !off.has(s.service) && needsAttention(s);
  return [...list.filter(attn), ...list.filter((s) => !attn(s))];
}

/** What a stack action's phase means, in words (DASH-HOST-UI-020, DASH-HOST-UI-085). */
// @spec DASH-HOST-UI-085
export function phaseWords(phase: string): string {
  if (phase === "pulling") return "Pulling images";
  if (phase === "removing") return "removing the containers of services turned off";
  if (phase === "compose-build") return "building images and starting containers";
  if (phase === "waiting") return "waiting for every service";
  if (phase === "starting") return "starting";
  return phase; // `stopping`, `running`, `restarting <service>` read as they are
}

/** The step of a launch or rebuild: 1 while removing, pulling and building, 2 while waiting; other kinds have none. */
export function stackStep(kind: StackActionKind, phase: string): 1 | 2 | undefined {
  if (kind !== "launch" && kind !== "rebuild") return undefined;
  return phase === "waiting" ? 2 : 1;
}

/** The stack card's notice of a stack of another cohost version than the app (DASH-HOST-UI-084), or none while the versions agree. */
export function versionNotice(v: StackSnapshot["version"] | undefined): string | undefined {
  if (!v?.stack?.length) return undefined;
  const found = v.stack.length === 1 ? `version ${v.stack[0]}` : `versions ${v.stack.join(", ")}`;
  return `The stack runs cohost ${found}; this app is ${v.app}. Launch brings it to ${v.app}.`;
}

/** A container of the stack snapshot. */
export type Container = StackSnapshot["services"][number];

/**
 * An Infrastructure row's state from Docker's view (DASH-HOST-UI-065, DASH-HOST-UI-066): an exited one-shot reads `completed` on exit 0
 * and `failed (exit n)` otherwise; a running container is ok unless its health says otherwise; the word carries the health.
 */
// @spec DASH-HOST-UI-065, DASH-HOST-UI-066
export function containerStatus(c: Pick<Container, "status" | "health" | "oneShot" | "exitCode">): StatusInfo {
  if (c.oneShot && c.status === "exited" && c.exitCode !== undefined) {
    return c.exitCode === 0 ? { status: "ok", word: "completed" } : { status: "bad", word: `failed (exit ${c.exitCode})` };
  }
  const word = c.health ? `${c.status}, ${c.health}` : c.status;
  if (c.status === "running") return { status: c.health === "unhealthy" ? "bad" : c.health === "starting" ? "building" : "ok", word };
  if (c.status === "restarting") return { status: "warn", word };
  if (c.status === "dead") return { status: "bad", word };
  return { status: "stopped", word };
}

/** A row of the Infrastructure group: a container, or an optional service derived off that has no container (DASH-HOST-UI-071). */
export type InfraEntry = { kind: "container"; c: Container } | { kind: "off"; service: string; reason: string };

/**
 * The containers of the snapshot that have no row of their own in the `services` message, and the Off services without such a
 * row (the engine servers), together by service name (DASH-HOST-UI-065, DASH-HOST-UI-071).
 */
export function infraContainers(stack: StackSnapshot | null, services: readonly Pick<ServiceHealth, "service">[] | null, off: ReadonlyMap<string, string> = new Map()): InfraEntry[] {
  const rows = new Set((services ?? []).map((s) => s.service));
  const entries: InfraEntry[] = [
    ...(stack?.services ?? []).filter((c) => !rows.has(c.service)).map((c) => ({ kind: "container" as const, c })),
    ...[...off].filter(([service]) => !rows.has(service)).map(([service, reason]) => ({ kind: "off" as const, service, reason })),
  ];
  const name = (e: InfraEntry) => (e.kind === "container" ? e.c.service : e.service);
  return entries.toSorted((a, b) => (name(a) < name(b) ? -1 : name(a) > name(b) ? 1 : 0));
}

/** A launch progress row's state in words (DASH-HOST-UI-055). */
export function rowStateWords(s: ProgressRowState): string {
  return s; // every state (pulling to healthy, failed, restarting, done) reads as it is
}

/** Whether the recorded action is running, finished or failed (DASH-HOST-UI-055). */
export function outcomeWords(p: Pick<StackProgress, "running" | "ok">): string {
  return p.running ? "running" : p.ok ? "finished" : "failed";
}

/** The Docker restart count of a service row, `1 restart` or `n restarts`; empty when the probe has not given one (DASH-HOST-UI-059). */
// @spec DASH-HOST-UI-059
export function restartLine(s: Pick<ServiceHealth, "containerRestarts">): string {
  const n = s.containerRestarts;
  return n === undefined ? "" : `${n} ${n === 1 ? "restart" : "restarts"}`;
}

// @spec DASH-HOST-UI-080
export const KIND_LABEL: Record<StackActionKind, string> = { launch: "Launch", rebuild: "Rebuild", restart: "Restart all", stop: "Stop", consolidate: "Consolidation", reembed: "Re-embed", reflect: "Reflection" };
/** What a control says once its stack action was accepted. */
export const STARTED: Record<StackActionKind, string> = { launch: "Launch started", rebuild: "Rebuild started", restart: "Restart started", stop: "Stop started", consolidate: "Consolidation started", reembed: "Re-embed started", reflect: "Reflection started" };

type Last = StackSnapshot["last"];
/** A stack action a control sent and that was accepted, with the `last` result shown when it was sent. */
export interface SentAction { kind: StackActionKind; before: Last }

/** What a finished reflection did to the personality, from its `last.personality` (DASH-HOST-UI-080). */
const REFLECTED: Record<NonNullable<NonNullable<Last>["personality"]>, string> = {
  applied: "the personality was updated",
  kept: "the personality was edited while the pass ran, so its block was not applied",
  none: "the personality needed no change",
};

/**
 * The result of a sent action once a later `last` names its kind: `Launch finished`, `Rebuild failed: <detail>` (DASH-HOST-UI-068),
 * and after `Reflection finished` what the pass did to the personality (DASH-HOST-UI-080).
 */
// @spec DASH-HOST-UI-068, DASH-HOST-UI-080
export function sentOutcome(sent: SentAction | null, last: Last): string | undefined {
  if (!sent || !last || last.kind !== sent.kind) return undefined;
  const b = sent.before;
  if (b && b.kind === last.kind && b.finishedAt === last.finishedAt && b.ok === last.ok) return undefined; // the result shown when it was sent
  if (!last.ok) return `${KIND_LABEL[sent.kind]} failed${last.detail ? `: ${last.detail}` : ""}`;
  const did = last.kind === "reflect" && last.personality ? REFLECTED[last.personality] : undefined;
  return `${KIND_LABEL[sent.kind]} finished${did ? `: ${did}` : ""}`;
}

/** The two memory one-shots the stack card's Memory maintenance group and the labs offer. */
export type MaintenanceKind = "reembed" | "reflect";
export interface Ask { title: string; body: string; confirm: string; danger?: boolean }
/** Each maintenance action's button, what it does in a sentence, and its confirmation dialog (DASH-HOST-UI-078). */
// @spec DASH-HOST-UI-078
export const MAINTENANCE: Record<MaintenanceKind, { button: string; about: string; ask: Ask }> = {
  reembed: {
    button: "Re-embed memory",
    about: "Every stored memory is embedded again with the configured embedder. This is needed after the embedder was changed to one with another vector size.",
    ask: { title: "Re-embed the memory store?", body: "Every stored memory is embedded again with the configured embedder. This is needed after the embedder was changed to one with another vector size. It can take up to 30 minutes.", confirm: "Re-embed memory" },
  },
  reflect: {
    button: "Run reflection pass",
    about: "The co-host reads its recent memories and may rewrite the block of the personality the pass owns.",
    ask: { title: "Run the reflection pass?", body: "The co-host reads its recent memories and may rewrite the block of the personality the pass owns. It can take up to 30 minutes.", confirm: "Run reflection pass" },
  },
};

export const MEMORY_RUNNING = "Stop the memory service first";

/** The sentence of cause under the stack's state (DASH-HOST-UI-018). */
export function stackCause(s: StackSnapshot): string[] {
  const out: string[] = [];
  if (s.state === "docker-unavailable" || !s.docker.ok) out.push(`Docker is unavailable${s.docker.detail ? `: ${s.docker.detail}` : "."}`);
  else if (s.state === "down") out.push("Nothing is running. The stack is down.");
  else out.push("Docker is running.");
  if (s.bus === "unreachable") out.push("The bus (Redis) is not reachable. Mute, say and test inputs cannot be sent.");
  else if (s.docker.ok && s.state !== "down") out.push("The bus (Redis) is connected.");
  return out;
}

/** Services whose derived state is up, of all listed but the Off ones (DASH-HOST-UI-071): `2 of 3 services healthy`. */
export function healthySummary(list: readonly Pick<ServiceHealth, "service" | "state">[], off: ReadonlyMap<string, string> = new Map()): string {
  const counted = list.filter((x) => !off.has(x.service));
  return `${counted.filter((x) => x.state === "up").length} of ${counted.length} services healthy`;
}

/** Why a start, restart, stop or stack action cannot be sent right now, or undefined (DASH-SHELL-UI-008). */
export function blockReason(stack: StackSnapshot | null): string | undefined {
  if (!stack) return undefined;
  if (stack.action) return "A stack action is running.";
  if (!stack.docker.ok) return `Docker is unavailable${stack.docker.detail ? `: ${stack.docker.detail}` : "."}`;
  return undefined;
}

/** Whether a declared test input is a bus event type (`chat.message`) rather than a service-level kind (`text`, `image`, `audio`). */
export const isBusInput = (input: string): boolean => input.includes(".");

export interface UnitTest { inputs: string[]; observe: string[] }
/** The unit's declared test inputs and observed event types, whatever shape the manifest sent. */
export function unitTest(u: UnitDescriptor): UnitTest {
  const t = (u.test ?? {}) as { inputs?: unknown; observe?: unknown };
  const strs = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
  return { inputs: strs(t.inputs), observe: strs(t.observe) };
}
