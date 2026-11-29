/**
 * The build events of `docker compose --progress json up --build` and the per-service rows they add up to.
 *
 * Compose writes one JSON object per line on both streams: BuildKit's `SolveStatus` objects (the build steps, their
 * progress, output and warnings) on standard output, and Compose's own events (`Image ...`, `Container ...`, and a last
 * `{"error": true, "message"}` on a failure) on standard error. The format is not a documented contract, so whatever is not
 * recognised degrades to a text line and changes no row.
 */
import { plainOutputLine } from "./build-terminal.js";
import type { OutputStream } from "./runtime.js";

/** One build step record (a `vertexes` entry); a step is sent again each time it changes. */
export interface SolveVertex {
  digest: string;
  name: string;
  inputs?: string[];
  started?: string;
  completed?: string;
  cached?: boolean;
  error?: string;
}

/** Progress inside a step (a pull, an export), with `total` when the size is known. */
export interface SolveStatusEntry {
  id: string;
  vertex: string;
  name?: string;
  current: number;
  total?: number;
  timestamp?: string;
  started?: string;
  completed?: string;
}

/** A step's output, its base64 `data` decoded as UTF-8 (cut anywhere, not at line ends). */
export interface SolveLog {
  vertex: string;
  stream: number;
  text: string;
  timestamp?: string;
}

/** A build warning, its base64 `short` decoded as `text` and each `detail` entry decoded. */
export interface SolveWarning {
  vertex?: string;
  level?: number;
  text: string;
  detail: string[];
  url?: string;
}

/** One decoded line of the `up` of a launch or rebuild (CTRL-STACK-039). */
export type BuildEvent =
  | { type: "compose-error"; message: string }
  | { type: "solve"; vertexes: SolveVertex[]; statuses: SolveStatusEntry[]; logs: SolveLog[]; warnings: SolveWarning[] }
  /** Compose's own event; a pull's layer event names its image as `parent` and carries its byte counts. */
  | { type: "compose"; id: string; status: string; text: string; parent?: string; details?: string; current?: number; total?: number; percent?: number }
  | { type: "text"; stream: OutputStream; line: string };

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown): string | undefined => (typeof v === "string" ? v : undefined);
const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);
const base64 = (v: unknown): string => (typeof v === "string" ? Buffer.from(v, "base64").toString("utf8") : "");
const objects = (v: unknown): Obj[] => (Array.isArray(v) ? v.filter(isObj) : []);
/** Copies the optional string fields `keys` of `o` that are strings. */
const pick = (o: Obj, keys: readonly string[]): Record<string, string> =>
  Object.fromEntries(keys.flatMap((k) => (typeof o[k] === "string" ? [[k, o[k]]] : [])));

function solveEvent(o: Obj): BuildEvent {
  const vertexes: SolveVertex[] = objects(o.vertexes).flatMap((v) => {
    const digest = str(v.digest);
    if (digest === undefined) return [];
    return [{
      digest, name: str(v.name) ?? "",
      ...(Array.isArray(v.inputs) ? { inputs: v.inputs.filter((i): i is string => typeof i === "string") } : {}),
      ...pick(v, ["started", "completed", "error"]),
      ...(v.cached === true ? { cached: true } : {}),
    }];
  });
  const statuses: SolveStatusEntry[] = objects(o.statuses).flatMap((s) => {
    const id = str(s.id);
    const vertex = str(s.vertex);
    if (id === undefined || vertex === undefined) return [];
    const total = num(s.total);
    return [{ id, vertex, current: num(s.current) ?? 0, ...(total !== undefined ? { total } : {}), ...pick(s, ["name", "timestamp", "started", "completed"]) }];
  });
  const logs: SolveLog[] = objects(o.logs).flatMap((l) => {
    const vertex = str(l.vertex);
    if (vertex === undefined) return [];
    return [{ vertex, stream: num(l.stream) ?? 1, text: base64(l.data), ...pick(l, ["timestamp"]) }];
  });
  const warnings: SolveWarning[] = objects(o.warnings).map((w) => {
    const level = num(w.level);
    return {
      text: base64(w.short), detail: Array.isArray(w.detail) ? w.detail.map(base64) : [],
      ...(level !== undefined ? { level } : {}), ...pick(w, ["vertex", "url"]),
    };
  });
  return { type: "solve", vertexes, statuses, logs, warnings };
}

/**
 * Decodes one line of the `up` of a launch or rebuild, parsed as JSON whichever stream it came on; the first matching shape
 * wins, and anything else, a line that is not JSON included, is a text line. An empty text line is undefined. Never throws.
 */
// @spec CTRL-STACK-039
export function decodeBuildLine(line: string, stream: OutputStream): BuildEvent | undefined {
  let o: unknown;
  try { o = JSON.parse(line); } catch { o = undefined; }
  if (isObj(o)) {
    if (o.error === true && typeof o.message === "string") return { type: "compose-error", message: o.message };
    if (["vertexes", "statuses", "logs", "warnings"].some((k) => Array.isArray(o[k]))) return solveEvent(o);
    if (typeof o.id === "string" && typeof o.status === "string") {
      const parent = str(o.parent_id);
      const details = str(o.details);
      const nums = Object.fromEntries((["current", "total", "percent"] as const).flatMap((k) => (num(o[k]) === undefined ? [] : [[k, num(o[k])!]])));
      return { type: "compose", id: o.id, status: o.status, text: str(o.text) ?? "", ...(parent !== undefined ? { parent } : {}), ...(details !== undefined ? { details } : {}), ...nums };
    }
  }
  const text = line.trimEnd();
  return text === "" ? undefined : { type: "text", stream, line: text };
}

export type BuildRowState =
  | "pulling" | "pulled" | "building" | "cached" | "built"
  | "creating" | "created" | "starting" | "started" | "waiting" | "healthy"
  | "failed";

/** One Compose service's build. */
export interface BuildRow {
  service: string;
  state: BuildRowState;
  /** The numbered step started most recently, and the step count of its stage. */
  step?: number;
  of?: number;
  /** Every stage's step count, summed. */
  total: number;
  /** Numbered steps done, and how many of them were cache hits. */
  done: number;
  cached: number;
  /** The latest step's text, cut to 120 characters; for a pull, its latest layer's text. */
  current?: string;
  /** A pull's bytes downloaded and its size, summed over the layers whose size is known (CTRL-STACK-054). */
  downloaded?: number;
  size?: number;
  /** Why a container failed: Compose's text, then `: ` and its details (CTRL-STACK-024). */
  detail?: string;
}

export interface BuildFailure {
  /** The service whose step failed; absent when the failing step belongs to no service. */
  service?: string;
  lines: string[];
}

/** The longest service name in `services` that `base` equals or ends with as `-<service>`. */
function longestSuffix(base: string, services: readonly string[]): string | undefined {
  // The longest matching service wins, so `connector-discord` is not read as `discord`.
  return services.filter((s) => base === s || base.endsWith(`-${s}`)).toSorted((a, b) => b.length - a.length)[0];
}

/** The Compose service a container name belongs to: the service itself, or `<project>-<service>-<n>`. */
export function containerService(name: string, services: readonly string[]): string | undefined {
  if (services.includes(name)) return name;
  const base = /^(.+)-\d+$/.exec(name)?.[1];
  return base === undefined ? undefined : services.filter((s) => base.endsWith(`-${s}`) || base === s).toSorted((a, b) => b.length - a.length)[0];
}

/** The service an image belongs to: a `docker.io/library/` prefix and the tag removed, then equal to or ending in `-<service>`; else the image name itself. */
export function imageService(image: string, services: readonly string[]): string {
  let name = image.startsWith("docker.io/library/") ? image.slice("docker.io/library/".length) : image;
  const colon = name.lastIndexOf(":");
  if (colon > name.lastIndexOf("/")) name = name.slice(0, colon);
  return longestSuffix(name, services) ?? name;
}

const BRACKETS = /^\[([^\]]*)\]\s*(.*)$/;
const MULTI_MARK = /^\[\S+ internal\]/;
const NUMBERED = /^(\d+)\/(\d+)$/;
const ERROR_LINES = 10;
/** The longest partial output line held for a step while waiting for its end. */
const HELD_MAX = 1_048_576;
const TEXT_MAX = 120;

interface NumberedStep { n: number; m: number; stage: string; text: string; started: boolean; done: boolean; cached: boolean }

interface Row {
  service: string;
  state: BuildRowState;
  stages: Map<string, number>;
  steps: Map<string, NumberedStep>;
  latest?: string;
  /** A pulled image's layers: each one's latest bytes and size, and its latest text. */
  layers?: Map<string, { current: number; total?: number }>;
  layerText?: string;
  detail?: string;
}

/** The row state each container event text names (CTRL-STACK-024); a status of `Error` fails the row whatever its text. */
const CONTAINER_STATE: Readonly<Record<string, BuildRowState>> = {
  Creating: "creating", Recreate: "creating", Created: "created", Recreated: "created",
  Starting: "starting", Started: "started", Running: "started", Waiting: "waiting", Healthy: "healthy",
};

/** Layer texts that mean the layer is fully present. */
const LAYER_DONE: ReadonlySet<string> = new Set(["Download complete", "Pull complete", "Already exists"]);

/** A step, identified by digest and name, and its service once attributed (`null` for none). */
interface Step { key: string; name: string; service?: string | null }

/** The parts of a step name: the words inside its leading brackets and the text after them. */
function nameParts(name: string): { words: string[]; text: string } | undefined {
  const m = BRACKETS.exec(name);
  return m ? { words: m[1]!.trim().split(/\s+/).filter(Boolean), text: m[2]! } : undefined;
}

/**
 * Collects the build events of a launch's or rebuild's `up` into per-service rows, the first failure and the containers
 * Compose acted on. Pure: it holds what the events said and nothing else; an event it does not recognise changes no row.
 * `services` are the Compose service names it may meet (the manifest's Compose names and the one-shots).
 */
// @spec CTRL-STACK-022, CTRL-STACK-023, CTRL-STACK-024, CTRL-STACK-040, CTRL-STACK-045, CTRL-STACK-046, CTRL-STACK-047, CTRL-STACK-048, CTRL-STACK-054
export class BuildProgress {
  private rowsBy = new Map<string, Row>();
  private steps = new Map<string, Step>();
  /** Step records of steps not yet attributed, in arrival order, applied in that order once their service is known. */
  private waiting: Array<{ step: Step; v: SolveVertex }> = [];
  private multi = false;
  private image?: string;
  /** Each digest's plain output: its last complete lines and the partial line waiting for its end. */
  private output = new Map<string, { lines: string[]; rest: string }>();
  private fail?: { step: Step; lines: string[] };
  private containers: string[] = [];

  constructor(private readonly services: readonly string[]) {}

  /** Takes one event; true when a row, the failure or the touched containers changed. */
  push(event: BuildEvent): boolean {
    if (event.type === "solve") {
      if (event.logs.length === 0 && event.vertexes.length === 0) return false;
      for (const l of event.logs) this.onLog(l);
      if (event.vertexes.length === 0) return false;
      const before = this.signature();
      for (const v of event.vertexes) this.onVertex(v);
      return this.signature() !== before;
    }
    if (event.type !== "compose") return false;
    const before = this.signature();
    if (event.parent !== undefined) {
      this.onLayer(event);
      return this.signature() !== before;
    }
    const [kind, ...rest] = event.id.split(" ");
    const name = rest.join(" ");
    if (kind === "Image" && name !== "") {
      if (event.text === "Pulling" || event.text === "Pulled" || event.status === "Error") {
        this.onPull(name, event.text, event.status);
      } else if (event.text === "Building" && this.image === undefined) {
        this.image = imageService(name, this.services);
        this.attributePending();
      } else if (event.text === "Built") {
        const r = this.rowsBy.get(imageService(name, this.services));
        if (r && r.state !== "failed") r.state = "built";
      }
    } else if (kind === "Container" && name !== "") {
      if (this.containers.length === 0) {
        for (const r of this.rowsBy.values()) {
          if (r.state === "building") r.state = "built";
          else if (r.state === "pulling") r.state = "pulled";
        }
      }
      if (!this.containers.includes(name)) this.containers.push(name);
      this.onContainer(name, event);
    }
    return this.signature() !== before;
  }

  rows(): BuildRow[] {
    return [...this.rowsBy.values()].map((r) => {
      if (r.layers) {
        const sized = [...r.layers.values()].filter((l) => l.total !== undefined);
        return {
          service: r.service, state: r.state, total: 0, done: 0, cached: 0, ...(r.detail !== undefined ? { detail: r.detail } : {}),
          ...(r.layerText !== undefined ? { current: r.layerText } : {}),
          ...(sized.length > 0 ? { downloaded: sized.reduce((a, l) => a + l.current, 0), size: sized.reduce((a, l) => a + l.total!, 0) } : {}),
        };
      }
      const latest = r.latest === undefined ? undefined : r.steps.get(r.latest);
      const done = [...r.steps.values()].filter((s) => s.done);
      return {
        service: r.service, state: r.state,
        ...(latest ? { step: latest.n, of: latest.m } : {}),
        total: total(r), done: done.length, cached: done.filter((s) => s.cached).length,
        ...(latest ? { current: latest.text } : {}),
        ...(r.detail !== undefined ? { detail: r.detail } : {}),
      };
    });
  }

  /** The first failed step: its service (as attributed now) and its last output lines, then `ERROR: <error>`. */
  failure(): BuildFailure | undefined {
    if (!this.fail) return undefined;
    const service = this.fail.step.service;
    return { ...(typeof service === "string" ? { service } : {}), lines: [...this.fail.lines] };
  }

  /** The container names Compose has acted on, in first-seen order. */
  touched(): string[] { return [...this.containers]; }

  /** The known services of the touched containers, in first-seen order. */
  touchedServices(): string[] {
    return [...new Set(this.containers.flatMap((n) => containerService(n, this.services) ?? []))];
  }

  private signature(): string {
    return JSON.stringify([this.rows(), this.failure(), this.containers.length]);
  }

  /** A container's lifecycle event: its service's row, added if it has none, takes the state the event names (CTRL-STACK-024). */
  private onContainer(name: string, e: Extract<BuildEvent, { type: "compose" }>): void {
    const state = e.status === "Error" ? "failed" : CONTAINER_STATE[e.text];
    if (state === undefined) return;
    const r = this.row(containerService(name, this.services) ?? name);
    if (r.state === "failed") return;
    r.state = state;
    if (state === "failed") r.detail = e.details ? `${e.text}: ${e.details}` : e.text;
  }

  /** An `Image <ref>` pull event: `Pulling` adds the image's row, `Pulled` ends it, an `Error` status fails it (CTRL-STACK-054). */
  private onPull(ref: string, text: string, status: string): void {
    const service = imageService(ref, this.services);
    let r = this.rowsBy.get(service);
    if (text === "Pulling" && status !== "Error") {
      if (r) return;
      r = this.row(service);
      r.state = "pulling";
      r.layers = new Map();
      return;
    }
    if (!r?.layers || r.state === "failed") return;
    r.state = status === "Error" ? "failed" : "pulled";
  }

  /** One layer of a pull: its bytes while downloading, complete once present; the row's text follows it (CTRL-STACK-054). */
  private onLayer(e: Extract<BuildEvent, { type: "compose" }>): void {
    const [kind, ...rest] = e.parent!.split(" ");
    if (kind !== "Image" || rest.length === 0) return;
    const r = this.rowsBy.get(imageService(rest.join(" "), this.services));
    if (!r?.layers) return;
    const l = r.layers.get(e.id) ?? { current: 0 };
    if (e.text === "Downloading") {
      if (e.current !== undefined) l.current = e.current;
      if (e.total !== undefined) l.total = e.total;
    } else if (LAYER_DONE.has(e.text) && l.total !== undefined) {
      l.current = l.total;
    }
    r.layers.set(e.id, l);
    if (e.text !== "") r.layerText = e.text.slice(0, TEXT_MAX);
  }

  private onLog(l: SolveLog): void {
    const o = this.output.get(l.vertex) ?? { lines: [], rest: "" };
    const parts = (o.rest + l.text).split("\n");
    const rest = parts.pop() ?? "";
    o.rest = rest.slice(rest.lastIndexOf("\r") + 1).slice(0, HELD_MAX); // only the text after the last \r is ever shown
    for (const line of parts) o.lines.push(plainOutputLine(line));
    if (o.lines.length > ERROR_LINES) o.lines.splice(0, o.lines.length - ERROR_LINES);
    this.output.set(l.vertex, o);
  }

  private onVertex(v: SolveVertex): void {
    if (MULTI_MARK.test(v.name) && !this.multi) {
      this.multi = true;
      this.attributePending();
    }
    const key = `${v.digest}\n${v.name}`;
    let step = this.steps.get(key);
    if (!step) {
      step = { key, name: v.name };
      this.steps.set(key, step);
    }
    if (v.error !== undefined && !this.fail) {
      const o = this.output.get(v.digest);
      const lines = [...(o?.lines ?? []), ...(o?.rest ? [plainOutputLine(o.rest)] : [])].slice(-ERROR_LINES);
      this.fail = { step, lines: [...lines, `ERROR: ${v.error}`] };
    }
    if (this.settle(step)) {
      if (step.service !== null) this.apply(this.row(step.service!), step, v);
    } else {
      this.waiting.push({ step, v });
    }
  }

  /** Attributes every step still waiting for a service, now that the run's kind or its image is known. */
  private attributePending(): void {
    const waiting = this.waiting;
    this.waiting = [];
    for (const w of waiting) {
      if (!this.settle(w.step)) this.waiting.push(w);
      else if (w.step.service !== null) this.apply(this.row(w.step.service!), w.step, w.v);
    }
  }

  /** Settles a step's service if it can be known now; false while it cannot (a single-target run with no image named yet). */
  private settle(step: Step): boolean {
    if (step.service !== undefined) return true;
    if (this.multi) {
      const words = nameParts(step.name)?.words ?? [];
      step.service = words.length === 0 || (words.length === 1 && words[0] === "internal") ? null : words[0]!;
      return true;
    }
    if (this.image === undefined) return false;
    step.service = this.image;
    return true;
  }

  private row(service: string): Row {
    let r = this.rowsBy.get(service);
    if (!r) {
      r = { service, state: "building", stages: new Map(), steps: new Map() };
      this.rowsBy.set(service, r);
    }
    return r;
  }

  private apply(r: Row, step: Step, v: SolveVertex): void {
    if (v.error !== undefined) r.state = "failed";
    const parts = nameParts(step.name);
    const last = parts?.words.at(-1);
    const numbered = last === undefined ? null : NUMBERED.exec(last);
    if (!parts || !numbered) return;
    const words = this.multi ? parts.words.slice(1, -1) : parts.words.slice(0, -1);
    let s = r.steps.get(step.key);
    if (!s) {
      s = { n: Number(numbered[1]), m: Number(numbered[2]), stage: words.join(" "), text: parts.text.slice(0, TEXT_MAX), started: false, done: false, cached: false };
      r.steps.set(step.key, s);
      r.stages.set(s.stage, s.m);
    }
    if (v.cached) s.cached = true;
    if (v.started !== undefined && !s.started) {
      s.started = true;
      r.latest = step.key;
      if (r.state === "cached" || r.state === "built") r.state = "building";
    }
    if (v.completed !== undefined && v.error === undefined) s.done = true;
    if (r.state !== "building" && r.state !== "cached" && r.state !== "built") return; // failed, or its container has taken over
    const done = [...r.steps.values()].filter((x) => x.done);
    if (done.length > 0 && done.length === total(r)) r.state = done.every((x) => x.cached) ? "cached" : "built";
  }
}

const total = (r: Row): number => [...r.stages.values()].reduce((a, b) => a + b, 0);
