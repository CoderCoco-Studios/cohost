/**
 * The optional services and the one Compose argv builder (control-plane CTRL-STACK-025 to CTRL-STACK-037).
 *
 * Seven Compose services are optional, each in its own profile. Whether one runs is derived from the settings that turn its
 * feature on and from what that feature needs, from one read of the settings store (settings-store STORE-SET-008). Every
 * `docker compose` command the control plane runs is built here: the executable, `compose -f docker-compose.yml`, the GPU
 * overlay when it applies, the profile flags of the command's scope, then the command's own arguments, with an environment
 * that carries `COHOST_ISOLATION` and the engine images and no `COMPOSE_*` variable. It passes no `-p`: the project is the
 * `name: cohost` the Compose file declares, whatever the workspace root directory is called (CTRL-STACK-053).
 */
import { lstatSync, existsSync, statSync } from "node:fs";
import { join } from "node:path";
import { dataDir, earsSources, encodeIsolation, ISOLATION_ENV, type Config } from "@cohost/config";
import { keyFilePath, openStore, peekStore, storeFile, StoreError } from "@cohost/store";
import { onPathDefault, resolveDockerBin } from "./docker.js";
import type { ExecFile } from "./runtime.js";

// ---- the derivation

/** An optional service: one whose Compose profile the control plane turns on only when the settings call for it. */
export type OptionalService = "eyes" | "ears" | "mouth" | "connector-discord" | "tts-pocket" | "stt-nemotron" | "stt-kyutai";

/** The optional services in manifest order, each with its Compose profile (deployment DEPLOY-COMPOSE-004). */
export const OPTIONAL_SERVICES: readonly { service: OptionalService; profile: string }[] = [
  { service: "eyes", profile: "eyes" },
  { service: "ears", profile: "ears" },
  { service: "mouth", profile: "mouth" },
  { service: "connector-discord", profile: "discord" },
  { service: "tts-pocket", profile: "pocket" },
  { service: "stt-nemotron", profile: "nemotron" },
  { service: "stt-kyutai", profile: "kyutai" },
];

/** Every profile the Compose file defines: the optional services' and `maintenance` (the one-shots `consolidate`, `reembed`). */
export const COMPOSE_PROFILES = ["eyes", "ears", "mouth", "discord", "pocket", "nemotron", "kyutai", "maintenance"] as const;

/** The profile of each Compose service that has one. */
const PROFILE_OF: Readonly<Record<string, string>> = {
  ...Object.fromEntries(OPTIONAL_SERVICES.map((s) => [s.service, s.profile])),
  consolidate: "maintenance",
  reembed: "maintenance",
};

/** What the derivation reads (settings-store STORE-SET-008): the validated settings and the secret paths holding a credential. */
export interface StackRead {
  config: Pick<Config, "vision" | "ears" | "mouth" | "voice" | "connections" | "stack">;
  credentials: readonly string[];
}

/** Whether one optional service is on, and why not when it is off. */
export interface ServiceDerivation { service: OptionalService; on: boolean; reason?: string }

/**
 * True when `url` addresses the Compose service `host` on its in-network port `port`: an `http` URL whose host is `host`,
 * compared case-insensitively, and whose port (80 when absent) is `port`, whatever its path.
 */
export function addressesComposeService(url: string, host: string, port: number): boolean {
  let u: URL;
  try { u = new URL(url); } catch { return false; }
  return u.protocol === "http:" && u.hostname.toLowerCase() === host && Number(u.port || "80") === port;
}

/** Why an engine server's URL keeps it off: blank, or another host or port; undefined when it addresses the Compose service. */
function urlReason(key: string, url: string, host: string, port: number): string | undefined {
  if (url.trim() === "") return `${key} is blank`;
  if (addressesComposeService(url, host, port)) return undefined;
  return `${key} does not address the Compose service ${host}:${port}: the engine runs outside Compose`;
}

const off = (service: OptionalService, reason: string): ServiceDerivation => ({ service, on: false, reason });
const onOrOff = (service: OptionalService, reason: string | undefined): ServiceDerivation => (reason === undefined ? { service, on: true } : off(service, reason));

/**
 * The optional services, in manifest order, derived from one read of the settings store: each on or off, with the reason
 * naming the setting or credential that keeps it off. Pure: it reads nothing but `read`, no environment variable and no file.
 */
// @spec CTRL-STACK-025, CTRL-STACK-026, CTRL-STACK-027, CTRL-STACK-028, CTRL-STACK-029, CTRL-STACK-030
export function deriveOptionalServices(read: StackRead): ServiceDerivation[] {
  const { config: c, credentials } = read;

  // CTRL-STACK-026: the first failing condition, in order.
  const d = c.connections.discord;
  const discordReason = !d.enabled ? "connections.discord.enabled is false"
    : !credentials.includes("connections.discord.token") ? "connections.discord.token is not set"
    : d.guild_id === "" ? "connections.discord.guild_id is empty"
    : d.voice_channel_id === "" ? "connections.discord.voice_channel_id is empty"
    : undefined;

  // CTRL-STACK-027: one effective source with its need met.
  const sources = earsSources(c.ears);
  const sourceNeed = (s: string): string | undefined =>
    s === "dir" ? (c.ears.dir.path === "" ? "ears.dir.path is empty" : undefined)
    : s === "discord" ? discordReason
    : undefined; // http, and a connector outside Compose (such as the desktop capture helper), need nothing
  const earsUnmet = sources.map((s) => [s, sourceNeed(s)] as const);
  const earsReason = sources.length === 0 ? "ears.sources is empty"
    : earsUnmet.some(([, r]) => r === undefined) ? undefined
    : earsUnmet.map(([s, r]) => `${s}: ${r}`).join("; ");

  // CTRL-STACK-028: one enabled output with its need met.
  const o = c.mouth.outputs;
  const outputs: Array<[string, boolean, string | undefined]> = [
    ["discord", o.discord.enabled, discordReason],
    ["dryrun", o.dryrun.enabled, undefined],
    ["file", o.file.enabled, undefined],
    ["http", o.http.enabled, o.http.url === "" ? "mouth.outputs.http.url is empty" : undefined],
  ];
  const enabled = outputs.filter(([, e]) => e);
  const mouthReason = enabled.length === 0 ? "no mouth output is enabled"
    : enabled.some(([, , r]) => r === undefined) ? undefined
    : enabled.map(([n, , r]) => `${n}: ${r}`).join("; ");

  // CTRL-STACK-030: the engine chosen and its URL addressing the Compose service.
  const pocketReason = c.voice.engine !== "pocket" ? `voice.engine is ${c.voice.engine}, not pocket`
    : urlReason("voice.pocket.url", c.voice.pocket.url, "tts-pocket", 8000);
  const sttReason = (engine: "nemotron" | "kyutai"): string | undefined => {
    if (c.ears.stt_engine !== engine) return `ears.stt_engine is ${c.ears.stt_engine}, not ${engine}`;
    if (earsReason !== undefined) return `ears.stt_engine is ${engine}, but ears is off (${earsReason})`;
    return urlReason(`ears.${engine}.url`, c.ears[engine].url, `stt-${engine}`, 8080);
  };

  return [
    onOrOff("eyes", c.vision.enabled ? undefined : "vision.enabled is false"), // CTRL-STACK-029
    onOrOff("ears", earsReason),
    onOrOff("mouth", mouthReason),
    onOrOff("connector-discord", discordReason),
    onOrOff("tts-pocket", pocketReason),
    onOrOff("stt-nemotron", sttReason("nemotron")),
    onOrOff("stt-kyutai", sttReason("kyutai")),
  ];
}

// ---- the stack settings

/** The `stack` section with every default filled in (config CFG-SCH-115 to CFG-SCH-117). */
export interface StackSettings {
  gpu: "auto" | "on" | "off";
  images: { kokoro: string; speaches: string };
  docker_bin: "auto" | "docker" | "docker.exe";
}

/** The default of every `stack` key: what an observe-scope command uses while the store cannot be used (CTRL-STACK-035). */
export const STACK_DEFAULTS: StackSettings = Object.freeze({ gpu: "auto", images: Object.freeze({ kokoro: "", speaches: "" }), docker_bin: "auto" }) as StackSettings;

/** The `stack` section of validated settings, with its defaults. */
export function stackSettings(c: Pick<Config, "stack">): StackSettings {
  const s = c.stack;
  if (!s) return STACK_DEFAULTS;
  return { gpu: s.gpu, images: { kokoro: s.images.kokoro, speaches: s.images.speaches }, docker_bin: s.docker_bin };
}

/** What a start-scope command is built from: the stack settings and the derivation of the same store read. */
export interface StartPlan { stack: StackSettings; derivation: readonly ServiceDerivation[] }

/** The start plan of one store read. */
export function startPlan(read: StackRead): StartPlan {
  return { stack: stackSettings(read.config), derivation: deriveOptionalServices(read) };
}

/** The store as the observe-scope read opens it: what `openStore` returns, narrowed to the calls the read makes. */
type StackStore = { stackRead(): { config: Pick<Config, "stack"> }; close(): void };

export interface StoreStackReaderOptions {
  /** The data directory (default: `dataDir()`, read at each call). */
  dataDir?: () => string;
  /** The master key file (default: `keyFilePath()`, read at each call). */
  keyFile?: () => string;
  /** Opens the store (tests); `openStore` by default. */
  open?: (o: { profile: "other"; keyOptional: true; seed: false; createKey: false; warn: (m: string) => void }) => Promise<StackStore>;
  /** Waits between tries of a busy store (tests). */
  sleep?: (ms: number) => Promise<void>;
}

/** Tries of a busy store before the observe read gives up and reports it. */
const BUSY_TRIES = 4;
const BUSY_WAIT_MS = 100;

/** Whether `e` is the store's or SQLite's busy or locked answer: another program is writing; worth another try. */
function isTransient(e: unknown): boolean {
  if (e instanceof StoreError) return e.kind === "busy";
  const code = (e as { errcode?: unknown }).errcode;
  return typeof code === "number" && ((code & 0xff) === 5 || (code & 0xff) === 6);
}

/** Whether `e` says the store cannot be used (a `checkStore` problem: damaged, newer, key, invalid settings, a file error). */
function isUnusable(e: unknown): boolean {
  if (e instanceof StoreError) return e.kind !== "busy";
  const code = (e as NodeJS.ErrnoException).code;
  return typeof code === "string" && /^E[A-Z]+$/.test(code);
}

/** What identifies one state of the store and its key: the store file, its revision and the key file's identity. */
function fingerprint(data: string, keyFile: string): string {
  const stat = (f: string): string => { try { const s = statSync(f); return `${s.ino}:${s.size}:${s.mtimeMs}:${s.mode}`; } catch (e) { return (e as NodeJS.ErrnoException).code ?? "?"; } };
  const file = storeFile(data);
  return [file, stat(file), peekStore({ dataDir: data })?.revision ?? "-", keyFile, stat(keyFile)].join("|");
}

/**
 * The observe-scope read of the `stack` section (CTRL-STACK-035), through a read that writes nothing: undefined when the store
 * cannot be used (any problem `checkStore` reports, including stored settings that fail the schema), so the defaults apply; a
 * missing store is never created, and has no `stack` section. A busy store is tried again and, when it stays busy, the read
 * fails with the reason rather than taking the defaults. A successful answer is kept while the store's revision and the key
 * file are unchanged, so the status probe, run every few seconds, opens the store only after a change; an unusable answer is
 * never kept.
 */
export class StoreStackReader {
  private cached: { key: string; value: StackSettings } | undefined;
  constructor(private readonly o: StoreStackReaderOptions = {}) {}

  async read(): Promise<StackSettings | undefined> {
    let data: string;
    let keyFile: string;
    try {
      data = (this.o.dataDir ?? dataDir)();
      keyFile = (this.o.keyFile ?? keyFilePath)();
    } catch {
      return undefined; // no data directory or key file can be named: no store can be used
    }
    if (!existsSync(storeFile(data))) return undefined;
    const key = fingerprint(data, keyFile);
    if (this.cached?.key === key) return this.cached.value;
    const value = await this.readStore();
    // Only a successful read is kept: an unusable answer can be a transient one (SQLITE_BUSY at open is reported as damaged).
    if (value !== undefined) this.cached = { key, value };
    else this.cached = undefined;
    return value;
  }

  private async readStore(): Promise<StackSettings | undefined> {
    const open = this.o.open ?? ((o) => openStore(o));
    const sleep = this.o.sleep ?? ((ms: number) => new Promise<void>((r) => setTimeout(r, ms)));
    for (let tryNo = 1; ; tryNo++) {
      try {
        const store = await open({ profile: "other", keyOptional: true, seed: false, createKey: false, warn: () => {} });
        try { return stackSettings(store.stackRead().config); } finally { store.close(); }
      } catch (e) {
        if (isUnusable(e)) return undefined;
        if (!isTransient(e) || tryNo >= BUSY_TRIES) throw e;
        await sleep(BUSY_WAIT_MS * tryNo);
      }
    }
  }
}

/** The observe-scope read every builder of this process shares by default. */
const PROCESS_STACK_READER = new StoreStackReader();

/** The process's observe-scope read of the `stack` section (`StoreStackReader.read`). */
export function storeStackSettings(): Promise<StackSettings | undefined> { return PROCESS_STACK_READER.read(); }

// ---- the GPU detection

/**
 * The process's last GPU detection per Docker executable (CTRL-STACK-033). A command whose `stack.gpu` is not `auto` forgets
 * every result, so the next `auto` command detects again.
 */
export class GpuState {
  private readonly found = new Map<string, boolean>();
  /** `known`: results to start from, by executable (tests). */
  constructor(known: Readonly<Record<string, boolean>> = {}) { for (const [bin, v] of Object.entries(known)) this.found.set(bin, v); }
  get(bin: string): boolean | undefined { return this.found.get(bin); }
  set(bin: string, found: boolean): void { this.found.set(bin, found); }
  clear(): void { this.found.clear(); }
}

/** The GPU detection every builder of this process shares by default. */
export const PROCESS_GPU = new GpuState();

const GPU_TIMEOUT_MS = 10_000;

/**
 * Whether a GPU is found: `info --format '{{json .Runtimes}}'` through `bin` names a runtime `nvidia`, or, for `docker.exe`
 * only (Docker Desktop on WSL2 can serve GPUs without registering that runtime), `nvidia-smi` or `nvidia-smi.exe` exits 0. A
 * command that fails, times out or does not parse finds none.
 */
// @spec CTRL-STACK-033
export async function detectGpu(exec: ExecFile, bin: string, env: NodeJS.ProcessEnv, cwd: string, onPath: (name: string, env: NodeJS.ProcessEnv) => boolean): Promise<boolean> {
  try {
    const { stdout } = await exec(bin, ["info", "--format", "{{json .Runtimes}}"], { env, cwd, timeoutMs: GPU_TIMEOUT_MS });
    const runtimes = JSON.parse(stdout.trim()) as unknown;
    if (runtimes !== null && typeof runtimes === "object" && !Array.isArray(runtimes) && Object.hasOwn(runtimes, "nvidia")) return true;
  } catch { /* finds none */ }
  if (!/\.exe$/i.test(bin)) return false;
  for (const smi of ["nvidia-smi", "nvidia-smi.exe"]) {
    if (!onPath(smi, env)) continue;
    try {
      await exec(smi, [], { env, cwd, timeoutMs: GPU_TIMEOUT_MS });
      return true;
    } catch { /* not this one */ }
  }
  return false;
}

// ---- the builder

/** The two scopes of a Compose command (CTRL-STACK-032). */
export type ComposeScope = "start" | "observe";

/** A Compose command ready to run, or why none may run. */
export type ComposeCommand = { ok: true; bin: string; args: string[]; env: NodeJS.ProcessEnv } | { ok: false; detail: string };

/** A Docker command that is not a Compose command (`inspect`, `exec`, `wait`, `logs`, `rm`), with the same executable. */
export type DockerCommand = { ok: true; bin: string; env: NodeJS.ProcessEnv } | { ok: false; detail: string };

export interface ComposeBuilderOptions {
  exec: ExecFile;
  /** The workspace root: Compose's working directory, where `.env` is looked for. */
  cwd: string;
  /** The process environment the command's environment is made from. */
  env: NodeJS.ProcessEnv;
  /** PATH lookup (tests). */
  onPath?: (name: string, env: NodeJS.ProcessEnv) => boolean;
  /** The observe-scope read of the `stack` section, undefined when the store cannot be used; the settings store's by default. */
  observeRead?: () => Promise<StackSettings | undefined>;
  /** The GPU detection state; the process's by default. */
  gpu?: GpuState;
}

/** The variables the builder sets on every Compose process: the isolation preset and the engine images. */
const IMAGE_VARS = { kokoro: "KOKORO_IMAGE", speaches: "SPEACHES_IMAGE" } as const;

/**
 * The environment of a Compose process: `base` without any `COMPOSE_*` variable, with `vars` set over it; for a Windows
 * executable seen from WSL2 (`*.exe`) `WSLENV` lists every name of `vars` once, keeps its other entries and names no
 * `COMPOSE_*` variable, since interop forwards nothing else; for any executable no `COMPOSE_*` entry stays in `WSLENV`.
 */
// @spec CTRL-STACK-036, CTRL-RUNTIME-012, CTRL-STACK-017
export function composeEnv(bin: string, base: NodeJS.ProcessEnv, vars: Readonly<Record<string, string>>): NodeJS.ProcessEnv {
  const out: NodeJS.ProcessEnv = {};
  for (const [name, value] of Object.entries(base)) if (!name.startsWith("COMPOSE_")) out[name] = value;
  Object.assign(out, vars);
  const have = (base.WSLENV ?? "").split(":").filter((e) => e !== "" && !e.startsWith("COMPOSE_"));
  if (!/\.exe$/i.test(bin)) {
    if (base.WSLENV === undefined) return out;
    if (have.length > 0) out.WSLENV = have.join(":");
    else delete out.WSLENV;
    return out;
  }
  const known = new Set(have.map((e) => e.split("/")[0]));
  const names = [...have, ...Object.keys(vars).filter((n) => !known.has(n))];
  if (names.length > 0) out.WSLENV = names.join(":");
  else delete out.WSLENV;
  return out;
}

/**
 * The one builder of every Docker Compose command (CTRL-STACK-031): the executable of CTRL-STACK-012, `compose`,
 * `-f docker-compose.yml`, `-f docker-compose.gpu.yml` where the overlay applies (CTRL-STACK-033), the profile flags of the
 * command's scope (CTRL-STACK-032), then the command's own arguments; no `--env-file` and no `-p`. Every command is refused
 * while `<workspace root>/.env` exists (CTRL-STACK-037).
 */
// @spec CTRL-STACK-031, CTRL-STACK-032, CTRL-STACK-033, CTRL-STACK-035, CTRL-STACK-037, CTRL-STACK-012, CTRL-STACK-053
export class ComposeBuilder {
  private readonly onPath: (name: string, env: NodeJS.ProcessEnv) => boolean;
  private readonly gpu: GpuState;
  constructor(private readonly o: ComposeBuilderOptions) {
    this.onPath = o.onPath ?? onPathDefault;
    this.gpu = o.gpu ?? PROCESS_GPU;
  }

  /** The refusal while `<workspace root>/.env` exists (a file of any type, a link included); its contents are never read. */
  // @spec CTRL-STACK-037
  dotEnvRefusal(): string | undefined {
    const path = join(this.o.cwd, ".env");
    try {
      lstatSync(path);
    } catch (err) {
      const code = (err as NodeJS.ErrnoException).code;
      if (code === "ENOENT" || code === "ENOTDIR") return undefined;
      return `${path} cannot be inspected (${code ?? String(err)}): cohost reads no .env and Compose would apply one; make it readable or delete it`;
    }
    return `${path} exists: cohost reads no .env and Compose would apply it; delete it`;
  }

  /**
   * The stack settings of an observe-scope command: the store's `stack` section, or every default when the store cannot be
   * used; a read that fails otherwise (a store that stays busy) is the command's failure, never a silent default.
   */
  private async observeSettings(): Promise<{ ok: true; stack: StackSettings } | { ok: false; detail: string }> {
    try {
      return { ok: true, stack: (await (this.o.observeRead ?? storeStackSettings)()) ?? STACK_DEFAULTS };
    } catch (err) {
      return { ok: false, detail: `the settings store cannot be read for the stack settings: ${((err as Error).message ?? String(err)).split("\n")[0]}`.slice(0, 500) };
    }
  }

  /** Runs the GPU detection again through the executable `stack` selects: at the start of each launch and rebuild. */
  async detectGpu(stack: StackSettings): Promise<void> {
    if (stack.gpu !== "auto") return;
    const docker = resolveDockerBin(stack.docker_bin, this.o.env, this.onPath);
    if (!docker.ok) return;
    this.gpu.set(docker.bin, await detectGpu(this.o.exec, docker.bin, this.o.env, this.o.cwd, this.onPath));
  }

  /** Whether the GPU overlay applies: `on`, never `off`, and under `auto` the process's last detection (detecting first). */
  private async overlay(stack: StackSettings, bin: string): Promise<boolean> {
    if (stack.gpu !== "auto") {
      this.gpu.clear(); // back under auto, the next command detects again
      return stack.gpu === "on";
    }
    let found = this.gpu.get(bin);
    if (found === undefined) {
      found = await detectGpu(this.o.exec, bin, this.o.env, this.o.cwd, this.onPath);
      this.gpu.set(bin, found);
    }
    return found;
  }

  private async build(stack: StackSettings, profiles: readonly string[], args: readonly string[], isolation?: Readonly<Record<string, string>>): Promise<ComposeCommand> {
    const refusal = this.dotEnvRefusal();
    if (refusal) return { ok: false, detail: refusal };
    const docker = resolveDockerBin(stack.docker_bin, this.o.env, this.onPath);
    if (!docker.ok) return docker;
    const files = ["-f", "docker-compose.yml", ...(await this.overlay(stack, docker.bin) ? ["-f", "docker-compose.gpu.yml"] : [])];
    let preset = "";
    try { preset = isolation ? encodeIsolation(isolation) : ""; } catch (err) { return { ok: false, detail: (err as Error).message }; }
    const env = composeEnv(docker.bin, this.o.env, {
      [ISOLATION_ENV]: preset,
      [IMAGE_VARS.kokoro]: stack.images.kokoro,
      [IMAGE_VARS.speaches]: stack.images.speaches,
    });
    return { ok: true, bin: docker.bin, args: ["compose", ...files, ...profiles.flatMap((p) => ["--profile", p]), ...args], env };
  }

  /**
   * An observe-scope command (status, stop, a native restart, stop-all, the removal before `up`, `ps -q`): every profile, so
   * it sees and acts on every container of the project whatever the settings now derive; the store's `stack` section, or its
   * defaults when the store cannot be used.
   */
  async observe(args: readonly string[]): Promise<ComposeCommand> {
    const refusal = this.dotEnvRefusal();
    if (refusal) return { ok: false, detail: refusal };
    const s = await this.observeSettings();
    if (!s.ok) return s;
    return this.build(s.stack, COMPOSE_PROFILES, args);
  }

  /**
   * A start-scope command (`up`, a recreate, a one-shot's `run`, `cohostctl compose`): the profiles of the services `plan`
   * derives on and, when `named` is a service whose profile is not among them, that profile too. Only a store read makes a
   * plan, so no start-scope command is built while the store cannot be used.
   */
  async start(plan: StartPlan, args: readonly string[], o: { named?: string; isolation?: Readonly<Record<string, string>> } = {}): Promise<ComposeCommand> {
    const profiles = OPTIONAL_SERVICES.filter((s) => plan.derivation.some((d) => d.service === s.service && d.on)).map((s) => s.profile);
    const own = o.named === undefined ? undefined : PROFILE_OF[o.named];
    if (own !== undefined && !profiles.includes(own)) profiles.push(own);
    return this.build(plan.stack, profiles, args, o.isolation);
  }

  /** A Docker command that is not a Compose command, with the executable an observe-scope command would use and the base environment. */
  async docker(): Promise<DockerCommand> {
    const s = await this.observeSettings();
    if (!s.ok) return s;
    const docker = resolveDockerBin(s.stack.docker_bin, this.o.env, this.onPath);
    return docker.ok ? { ok: true, bin: docker.bin, env: this.o.env } : docker;
  }
}
