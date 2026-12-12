import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { spawn, spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { PRESENTATION, parseConfig } from "../src/index.js";

// Structural checks of the optional engine servers (tts-pocket, stt-nemotron, stt-kyutai): the Compose files and the
// Dockerfiles and script under docker/. Docker is not run: the files are parsed as YAML with merge keys resolved. No test
// names a commit SHA or a version beyond the ones the specs fix: the pins are looked up and written by the implementation.

const root = (rel: string) => fileURLToPath(new URL(`../../../${rel}`, import.meta.url));
const read = (rel: string) => readFileSync(root(rel), "utf8");

interface Svc {
  image?: string;
  build?: { context?: string; dockerfile?: string; args?: Record<string, string> | string[] } | string;
  ports?: string[];
  volumes?: string[];
  restart?: string;
  profiles?: string[];
  entrypoint?: string | string[];
  command?: string | string[];
  environment?: Record<string, string> | string[];
  env_file?: string | string[];
  healthcheck?: { test: string[] | string; interval?: string; timeout?: string; retries?: number; start_period?: string };
  depends_on?: Record<string, { condition?: string; required?: boolean }>;
  deploy?: { resources?: { reservations?: { devices?: Array<{ driver?: string; count?: number | string; capabilities?: string[] }> } } };
}
interface File { services: Record<string, Svc>; volumes?: Record<string, unknown> }
const load = (f: string) => parse(read(f), { merge: true }) as File;
const base = load("docker-compose.yml");
const gpu = load("docker-compose.gpu.yml");

const POCKET = base.services["tts-pocket"]!;
const NEMOTRON = base.services["stt-nemotron"]!;
const KYUTAI = base.services["stt-kyutai"]!;
const ENGINES = { "tts-pocket": POCKET, "stt-nemotron": NEMOTRON, "stt-kyutai": KYUTAI } as const;

const FULL_SHA = /[0-9a-f]{40}/;
const contextOf = (s: Svc): string => (typeof s.build === "string" ? s.build : s.build?.context ?? "");
const joined = (v: string | string[] | undefined): string => (Array.isArray(v) ? v.join(" ") : v ?? "");
/** The non-comment text of a file. */
const code = (text: string) => text.split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");

/** Every Dockerfile under docker/, as repo-relative paths. */
function dockerfiles(dir = "docker"): string[] {
  if (!existsSync(root(dir))) return [];
  return readdirSync(root(dir)).toSorted().flatMap((n) => {
    const rel = `${dir}/${n}`;
    if (statSync(root(rel)).isDirectory()) return dockerfiles(rel);
    return n === "Dockerfile" ? [rel] : [];
  });
}
const lines = (rel: string) => read(rel).split("\n");

// @spec DEPLOY-ENG-001, DEPLOY-ENG-002, DEPLOY-ENG-003
test("each engine server is built, not pulled, and its image is cohost-<service>:<upstream version>", () => {
  assert.equal(POCKET.image, "cohost-tts-pocket:4.0.1");
  assert.equal(NEMOTRON.image, "cohost-stt-nemotron:0.3.0");
  assert.equal(KYUTAI.image, "cohost-stt-kyutai:0.6.4");
  for (const [name, s] of Object.entries(ENGINES)) assert.ok(contextOf(s), `${name} has a build context`);
});

// @spec DEPLOY-ENG-004
test("the tts-pocket build context is the Pocket TTS repository at a full commit SHA, with tag v4.0.1 named in a comment beside it", () => {
  const ctx = contextOf(POCKET);
  assert.match(ctx, /^https:\/\/github\.com\/[^/]+\/[^/#]*pocket-tts[^#]*#[0-9a-f]{40}$/i, "a Git URL whose ref is a full SHA");
  const line = lines("docker-compose.yml").find((l) => l.includes(ctx) && !l.trimStart().startsWith("#"))!;
  assert.match(line, /#\s*.*v4\.0\.1/, "the tag is named in a comment on that line");
});

// @spec DEPLOY-ENG-005
test("the stt-nemotron build fetches NeMo-Speech.cpp at a full commit SHA, with tag v0.3.0 named in a comment beside it", () => {
  assert.equal(contextOf(NEMOTRON).replace(/\/$/, "").replace(/^\.\//, ""), "docker/stt-nemotron", "built from cohost's own Dockerfile");
  const docker = lines("docker/stt-nemotron/Dockerfile");
  const at = docker.findIndex((l) => /nemo-speech\.cpp/i.test(l) && FULL_SHA.test(l) && !l.trimStart().startsWith("#"));
  assert.ok(at >= 0, "a line names the NeMo-Speech.cpp repository and a full SHA");
  assert.match([docker[at - 1] ?? "", docker[at]!].join("\n"), /v0\.3\.0/, "tag v0.3.0 is named in a comment beside the SHA");
});

// @spec DEPLOY-ENG-006
test("the stt-kyutai image is built from docker/stt-kyutai/Dockerfile: cargo install moshi-server =0.6.4 --locked on an exact CUDA 12.8 devel base, with its server config beside it", () => {
  assert.equal(contextOf(KYUTAI).replace(/\/$/, "").replace(/^\.\//, ""), "docker/stt-kyutai");
  const dockerfile = code(read("docker/stt-kyutai/Dockerfile"));
  const install = dockerfile.split("\n").find((l) => /cargo install/.test(l))!;
  assert.ok(install, "a cargo install line");
  assert.match(install, /moshi-server/);
  assert.match(install, /=0\.6\.4\b/, "exactly 0.6.4");
  assert.match(install, /--locked/);
  const from = dockerfile.split("\n").filter((l) => /^\s*FROM\s/i.test(l));
  assert.ok(from.some((l) => /nvidia\/cuda:12\.8\.\d+-devel/.test(l)), `a CUDA 12.8 devel base at an exact tag: ${from.join(" | ")}`);
  const beside = readdirSync(root("docker/stt-kyutai")).filter((n) => n !== "Dockerfile");
  assert.ok(beside.some((n) => /\.(toml|ya?ml|json)$/.test(n)), `a server configuration file is committed beside the Dockerfile: ${beside.join(",")}`);
});

// @spec DEPLOY-ENG-007
test("every base image named by a Dockerfile under docker/ carries an exact version tag", () => {
  const files = dockerfiles();
  assert.ok(files.length >= 2, `found ${files.join(",")}`);
  for (const f of files) {
    const stages = new Set<string>();
    for (const l of lines(f)) {
      const m = /^\s*FROM\s+(?:--platform=\S+\s+)?(\S+)(?:\s+AS\s+(\S+))?/i.exec(l);
      if (!m) continue;
      const image = m[1]!;
      if (!stages.has(image.toLowerCase()) && image !== "scratch") {
        const tag = image.slice(image.lastIndexOf("/") + 1).split(":")[1];
        assert.ok(tag, `${f}: ${image} has a tag`);
        assert.doesNotMatch(tag, /^latest/, `${f}: ${image} is not latest`);
        // A digest names one image exactly, as a three-number tag does (the Ubuntu images carry no such tag).
        if (!/@sha256:[0-9a-f]{64}$/.test(image)) assert.match(tag, /\d+\.\d+\.\d+/, `${f}: ${image} names an exact version`);
      }
      if (m[2]) stages.add(m[2].toLowerCase());
    }
  }
});

// @spec DEPLOY-ENG-008
test("the engine servers publish on loopback only: 8881 to 8000, 8081 to 8080 and 8082 to 8080", () => {
  assert.deepEqual(POCKET.ports, ["127.0.0.1:8881:8000"]);
  assert.deepEqual(NEMOTRON.ports, ["127.0.0.1:8081:8080"]);
  assert.deepEqual(KYUTAI.ports, ["127.0.0.1:8082:8080"]);
});

// @spec DEPLOY-ENG-001, DEPLOY-ENG-002, DEPLOY-ENG-003
test("each engine server is behind its own profile: pocket, nemotron, kyutai", () => {
  assert.deepEqual(POCKET.profiles, ["pocket"]);
  assert.deepEqual(NEMOTRON.profiles, ["nemotron"]);
  assert.deepEqual(KYUTAI.profiles, ["kyutai"]);
});

// @spec DEPLOY-ENG-009, DEPLOY-COMPOSE-009
test("each engine server mounts a named volume of its own at an absolute cache path, and the volumes are declared top-level", () => {
  const want = { "tts-pocket": "tts-pocket-cache", "stt-nemotron": "stt-nemotron-cache", "stt-kyutai": "stt-kyutai-cache" } as const;
  for (const [name, volume] of Object.entries(want)) {
    const mounts = ENGINES[name as keyof typeof ENGINES].volumes!.filter((v) => v.startsWith(`${volume}:`));
    assert.equal(mounts.length, 1, `${name} mounts ${volume} once`);
    assert.match(mounts[0]!, /^[a-z-]+:\/[^:]+$/, `${name}: ${mounts[0]} mounts at an absolute path`);
    assert.ok(base.volumes && volume in base.volumes, `${volume} is a declared volume`);
  }
  for (const v of ["redis-data", "pg18-data", "ollama-data", "stt-cache"]) assert.ok(v in base.volumes!, `${v} stays declared`);
});

// @spec DEPLOY-ENG-010
test("the GPU overlay reserves the NVIDIA device for stt-nemotron and stt-kyutai and not for tts-pocket", () => {
  for (const name of ["stt-nemotron", "stt-kyutai"]) {
    const devices = gpu.services[name]?.deploy?.resources?.reservations?.devices;
    assert.ok(devices?.some((d) => d.driver === "nvidia" && d.capabilities?.includes("gpu")), `${name} reserves the GPU`);
  }
  assert.equal(gpu.services["tts-pocket"], undefined, "tts-pocket is absent from the overlay");
  assert.equal(base.services["tts-pocket"]!.deploy, undefined);
});

// @spec DEPLOY-ENG-011
test("the engine servers restart unless stopped", () => {
  for (const [name, s] of Object.entries(ENGINES)) assert.equal(s.restart, "unless-stopped", name);
});

// @spec DEPLOY-ENG-012
test("healthchecks: tts-pocket GET /health, stt-nemotron GET /ready, stt-kyutai a TCP connection, each with a 10 minute start period", () => {
  assert.match(joined(POCKET.healthcheck?.test), /\/health\b/);
  assert.match(joined(NEMOTRON.healthcheck?.test), /\/ready\b/);
  const tcp = joined(KYUTAI.healthcheck?.test);
  assert.match(tcp, /8080/, "probes the server's port");
  assert.doesNotMatch(tcp, /https?:\/\/|\/health|\/ready/, "no HTTP request: a TCP connection only");
  for (const [name, s] of Object.entries(ENGINES)) {
    assert.equal(s.healthcheck?.start_period, "10m", `${name} start period`);
    assert.ok(s.healthcheck?.interval && s.healthcheck?.timeout && s.healthcheck?.retries, `${name} has an interval, timeout and retries`);
  }
});

// @spec DEPLOY-ENG-013, DEPLOY-COMPOSE-005
test("voice and ears list the engine servers as service_started, required: false, and keep their other dependencies", () => {
  const optional = { condition: "service_started", required: false };
  assert.deepEqual(base.services.voice!.depends_on!["tts-pocket"], optional);
  assert.deepEqual(base.services.ears!.depends_on!["stt-nemotron"], optional);
  assert.deepEqual(base.services.ears!.depends_on!["stt-kyutai"], optional);
  assert.equal(base.services.voice!.depends_on!["stt-nemotron"], undefined, "voice waits for no STT server");
  assert.equal(base.services.ears!.depends_on!["tts-pocket"], undefined, "ears waits for no TTS server");
  assert.deepEqual(base.services.voice!.depends_on!.redis, { condition: "service_healthy" });
  assert.deepEqual(base.services.voice!.depends_on!.tts, { condition: "service_started" });
  assert.deepEqual(base.services.ears!.depends_on!.redis, { condition: "service_healthy" });
  assert.deepEqual(base.services.ears!.depends_on!.stt, { condition: "service_started" });
});

// @spec DEPLOY-COMPOSE-005
test("no service outside voice and ears depends on an engine server", () => {
  const edges = Object.entries(base.services).flatMap(([n, s]) => Object.keys(s.depends_on ?? {}).filter((d) => d in ENGINES).map((d) => `${n}>${d}`));
  assert.deepEqual(edges.toSorted(), ["ears>stt-kyutai", "ears>stt-nemotron", "voice>tts-pocket"]);
});

// @spec DEPLOY-ENG-014
test("tts-pocket's entrypoint is docker/tts-pocket/entrypoint.sh, mounted read-only and named by entrypoint:", () => {
  const mount = POCKET.volumes!.find((v) => v.startsWith("./docker/tts-pocket/entrypoint.sh:"))!;
  assert.ok(mount, "the script is bind-mounted");
  const [, target, mode] = mount.split(":");
  assert.equal(mode, "ro");
  assert.deepEqual(POCKET.entrypoint, ["/bin/sh", target], "entrypoint: the shell runs the mounted script, so no exec bit or line ending is needed");
  assert.ok(existsSync(root("docker/tts-pocket/entrypoint.sh")));
});

const TOKEN = "/run/cohost/hf_token";

// @spec DEPLOY-ENG-014
test("the entrypoint waits with no timeout for /run/cohost/hf_token, reads it, deletes it, exports a non-empty value as HF_TOKEN and execs the command", () => {
  const script = code(read("docker/tts-pocket/entrypoint.sh"));
  assert.match(script, /^TOKEN_FILE=\/run\/cohost\/hf_token$/m, "the token file is /run/cohost/hf_token");
  assert.match(script, /while \[ ! -f "\$TOKEN_FILE" \]; do sleep \d+; done/, "it waits for the file");
  assert.doesNotMatch(script, /\btimeout\b|\s-(gt|ge|lt|le)\s|\$\(\(/, "no timeout, counter or deadline bounds the wait");
  const readAt = script.indexOf('HF_TOKEN="$(cat "$TOKEN_FILE")"');
  const rmAt = script.indexOf('rm -f "$TOKEN_FILE"');
  const exportAt = script.indexOf('if [ -n "$HF_TOKEN" ]; then export HF_TOKEN; else unset HF_TOKEN; fi');
  assert.ok(readAt >= 0, "it reads the file's content");
  assert.ok(rmAt > readAt, "it deletes the file after reading it");
  assert.ok(exportAt >= 0, "HF_TOKEN is exported only when not empty, and unset otherwise");
  assert.equal(script.trimEnd().split("\n").at(-1), 'exec "$@"', "it ends by replacing the shell with the command, unchanged");
  const trapAt = script.indexOf("trap 'exit 143' TERM INT");
  assert.ok(trapAt >= 0 && trapAt < script.indexOf("while"), "a stop while it waits ends it with 143, before the wait starts");
});

// @spec DEPLOY-ENG-014
test("a SIGTERM while the entrypoint waits for the token ends it with status 143", async () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-entry-"));
  try {
    const script = join(dir, "entrypoint.sh");
    writeFileSync(script, read("docker/tts-pocket/entrypoint.sh").replaceAll(TOKEN, join(dir, "hf_token")));
    const child = spawn("sh", [script, "true"], { env: { PATH: process.env.PATH ?? "" }, stdio: "ignore" });
    await new Promise((r) => setTimeout(r, 300));
    child.kill("SIGTERM");
    const status = await new Promise<number | null>((resolve) => child.once("exit", (code) => resolve(code)));
    assert.equal(status, 143);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

/** Runs the entrypoint with the token path redirected into `dir` (the file already written, so the wait ends at once). */
function runEntry(dir: string, ...cmd: string[]) {
  const text = read("docker/tts-pocket/entrypoint.sh").replaceAll(TOKEN, join(dir, "hf_token"));
  const script = join(dir, "entrypoint.sh");
  writeFileSync(script, text);
  return spawnSync("sh", [script, ...cmd], { encoding: "utf8", env: { PATH: process.env.PATH ?? "" }, timeout: 10_000 });
}

// @spec DEPLOY-ENG-014
test("with the token file present, the entrypoint passes a non-empty token as HF_TOKEN, leaves it unset for an empty file, deletes the file and execs the command", () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-entry-"));
  try {
    const probe = ["sh", "-c", 'printf "%s|%s" "${HF_TOKEN-unset}" "$1"', "sh", "arg-kept"];
    writeFileSync(join(dir, "hf_token"), "hf_secret_value\n");
    const present = runEntry(dir, ...probe);
    assert.equal(present.status, 0, present.stderr);
    assert.equal(present.stdout, "hf_secret_value|arg-kept", "the file's content, without its trailing newline");
    assert.ok(!existsSync(join(dir, "hf_token")), "the file is deleted");
    writeFileSync(join(dir, "hf_token"), "");
    const empty = runEntry(dir, ...probe);
    assert.equal(empty.status, 0, empty.stderr);
    assert.equal(empty.stdout, "unset|arg-kept", "an empty file: HF_TOKEN stays unset and the command runs with its arguments");
    writeFileSync(join(dir, "hf_token"), "");
    assert.equal(runEntry(dir, "sh", "-c", "exit 7").status, 7, "the command is exec'd, so its exit status is the container's");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// @spec DEPLOY-ENG-015
test("no Compose file or Dockerfile carries the Pocket token as an environment entry, a build argument or an image layer", () => {
  for (const f of ["docker-compose.yml", "docker-compose.gpu.yml"]) {
    for (const [name, s] of Object.entries(load(f).services)) {
      const env = Array.isArray(s.environment) ? s.environment.map((e) => e.split("=")[0]!) : Object.keys(s.environment ?? {});
      for (const k of env) assert.doesNotMatch(k, /^HF_|HUGGING/i, `${f} ${name} sets ${k}`);
      const b = typeof s.build === "object" ? s.build.args : undefined;
      const args = Array.isArray(b) ? b.map((a) => a.split("=")[0]!) : Object.keys(b ?? {});
      for (const k of args) assert.doesNotMatch(k, /^HF_|HUGGING|TOKEN/i, `${f} ${name} passes build arg ${k}`);
    }
    assert.doesNotMatch(code(read(f)), /hf_token|HF_TOKEN/, `${f} names the token nowhere`);
  }
  for (const f of dockerfiles()) assert.doesNotMatch(code(read(f)), /HF_TOKEN|hf_token|HUGGING_?FACE_HUB_TOKEN/i, f);
});

// @spec DEPLOY-ENG-016
test("the Compose service names are the hosts of the default engine URLs", () => {
  // The schema requires the sections that have no defaults (cohost, llm, vision, chat, avatar); the engine URLs default.
  const cfg = parseConfig({
    cohost: { name: "a", streamer: "b" }, llm: { model: "m", embed_model: "e" }, vision: { model: "v", obs: {} }, chat: { twitch: {} },
    voice: {}, avatar: { vtube_studio: { host: "h" }, vmc: { host: "h" } }, ears: {}, dashboard: {}, brain: {},
  });
  const hosts = [new URL(cfg.voice.pocket.url), new URL(cfg.ears.nemotron.url), new URL(cfg.ears.kyutai.url)];
  assert.deepEqual(hosts.map((u) => u.hostname), ["tts-pocket", "stt-nemotron", "stt-kyutai"]);
  for (const u of hosts) assert.ok(base.services[u.hostname], `${u.hostname} is a Compose service`);
  assert.deepEqual(hosts.map((u) => u.port), ["8000", "8080", "8080"], "the container ports");
});

// @spec DEPLOY-COMPOSE-010
test("the GPU overlay reserves every NVIDIA device for ollama, tts and stt and switches tts and stt to the GPU images", () => {
  for (const name of ["ollama", "tts", "stt"]) {
    const devices = gpu.services[name]?.deploy?.resources?.reservations?.devices;
    assert.ok(devices?.some((d) => d.driver === "nvidia" && d.count === "all" && d.capabilities?.includes("gpu")), `${name} reserves every NVIDIA device`);
  }
  assert.equal(gpu.services.tts!.image, "${KOKORO_IMAGE:-ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu128}");
  assert.equal(gpu.services.stt!.image, "${SPEACHES_IMAGE:-ghcr.io/speaches-ai/speaches:0.8.3-cuda}");
});

// @spec DEPLOY-ENG-017
test("the GPU overlay's tts defaults to Kokoro-FastAPI v0.10.0-cu128 with a dated reason naming stack.images.kokoro; latest-cu128 is named nowhere; the setting's help offers v0.10.0-cu126", () => {
  assert.equal(gpu.services.tts!.image, "${KOKORO_IMAGE:-ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu128}");
  const lines = read("docker-compose.gpu.yml").split("\n");
  const at = lines.findIndex((l) => /^\s*image:.*kokoro-fastapi-gpu:v0\.10\.0-cu128/.test(l));
  assert.ok(at >= 0, "the overlay's tts image line");
  // The comment block directly above the image line gives the reason and the date the tag was looked up.
  let from = at;
  while (from > 0 && lines[from - 1]!.trimStart().startsWith("#")) from--;
  const comment = lines.slice(from, at).join("\n");
  assert.match(comment, /RTX 50/, "the reason names RTX 50-series cards");
  assert.match(comment, /\b\d{4}-\d{2}-\d{2}\b/, "the comment dates the lookup");
  assert.match(comment, /stack\.images\.kokoro/, "the comment names the setting that chooses another build");
  assert.doesNotMatch(comment, /\.env\b|KOKORO_IMAGE=/, "no env file or variable to edit");
  const help = PRESENTATION.keys["stack.images.kokoro"]!.help;
  for (const [name, text] of [["docker-compose.yml", read("docker-compose.yml")], ["docker-compose.gpu.yml", read("docker-compose.gpu.yml")], ["stack.images.kokoro help", help]] as const) assert.doesNotMatch(text, /latest-cu128/, name);
  assert.ok(help.includes("ghcr.io/remsky/kokoro-fastapi-gpu:v0.10.0-cu126"), "the help names the CUDA 12.6 build");
});

// @spec DEPLOY-ENG-019, DEPLOY-COMPOSE-033, DEPLOY-COMPOSE-034
test("tts-pocket mounts no projection and nothing under ./data (only its cache and the read-only entrypoint), and has the /run/cohost tmpfs and no core file", () => {
  const vols = POCKET.volumes!;
  for (const v of vols) assert.equal(typeof v, "string", "no long-syntax mount: no projection bind");
  for (const v of vols) assert.doesNotMatch(v, /(^|:)\.\/config\b|\/app\/config|projections|^\.\/data\b|\/run\/cohost/, `mount ${v}`);
  assert.deepEqual(vols.toSorted(), ["./docker/tts-pocket/entrypoint.sh:/cohost/entrypoint.sh:ro", "tts-pocket-cache:/root/.cache"]);
  const pocket = POCKET as Svc & { tmpfs?: string[]; ulimits?: { core?: unknown } };
  assert.deepEqual(pocket.tmpfs, ["/run/cohost:mode=0700,size=1m"], "the token arrives in RAM");
  assert.equal(pocket.ulimits?.core, 0);
});

// ---------------------------------------------------------------------------------------------------------------
// The two-stage engine images (DEPLOY-ENG-006, -021 to -027, -030 to -033, -036). Each check parses a Dockerfile into stages
// and judges the build stage or the final stage, never the whole file, and each is run against a bad fixture it must refuse.

interface Instruction { op: string; args: string }
interface Stage { base: string; name: string | undefined; ins: Instruction[] }

/** A Dockerfile as stages: comments dropped, `\` continuations joined, one entry per instruction. */
function parseStages(text: string): Stage[] {
  const out: Stage[] = [];
  let pending = "";
  for (const raw of text.split("\n")) {
    if (pending === "" && (raw.trim() === "" || raw.trimStart().startsWith("#"))) continue;
    const line = pending + raw.trim();
    if (line.endsWith("\\")) { pending = `${line.slice(0, -1).trim()} `; continue; }
    pending = "";
    const m = /^(\S+)\s*(.*)$/.exec(line)!;
    const op = m[1]!.toUpperCase();
    const args = m[2]!;
    if (op === "FROM") {
      const f = /^(?:--platform=\S+\s+)?(\S+)(?:\s+AS\s+(\S+))?/i.exec(args)!;
      out.push({ base: f[1]!, name: f[2], ins: [] });
    } else if (out.length > 0) out.at(-1)!.ins.push({ op, args });
  }
  return out;
}
const dockerStages = (rel: string) => parseStages(read(rel));
/** The command text of each RUN, with its leading `--mount=...` style options kept apart (see `cacheMounts`, which reads them from the RUN's whole text). */
const runs = (s: Stage) => s.ins.filter((i) => i.op === "RUN").map((i) => i.args);
const runBody = (run: string) => run.replace(/^(?:--\S+\s+)+/, "");
const idx = (s: Stage, pred: (i: Instruction) => boolean) => s.ins.findIndex(pred);
const hasCmd = (args: string, re: RegExp) => runBody(args).split(/&&|;/).some((c) => re.test(c.trim()));

/** The packages an `apt-get install` RUN names (flags and the `-y` style options dropped) and whether it passes --no-install-recommends. */
function aptInstalls(s: Stage): { packages: string[]; noRecommends: boolean }[] {
  return runs(s).flatMap((r) => runBody(r).split("&&").map((c) => c.trim()).filter((c) => /^apt-get\s+install\b/.test(c)).map((c) => {
    const toks = c.split(/\s+/).slice(2);
    return { packages: toks.filter((t) => !t.startsWith("-")), noRecommends: toks.includes("--no-install-recommends") };
  }));
}
const aptPackages = (s: Stage) => aptInstalls(s).flatMap((i) => i.packages);

const DEFAULT_PATH = ["/usr/local/sbin", "/usr/local/bin", "/usr/sbin", "/usr/bin", "/sbin", "/bin"];
/** The directories a final stage's PATH holds: the system defaults plus those its `ENV PATH=` instructions put first. */
function pathDirs(s: Stage): string[] {
  const dirs = [...DEFAULT_PATH];
  for (const i of s.ins.filter((x) => x.op === "ENV")) {
    const m = /(?:^|\s)PATH=(\S+)/.exec(i.args);
    if (m) dirs.unshift(...m[1]!.split(":").filter((d) => d !== "" && !d.startsWith("$")));
  }
  return dirs;
}
const fromCopies = (s: Stage) => s.ins.filter((i) => i.op === "COPY" && /--from=/.test(i.args)).map((i) => {
  const t = i.args.replace(/--\S+\s+/g, "").trim().split(/\s+/);
  return { src: t.slice(0, -1), dest: t.at(-1)! };
});
const dirOf = (p: string) => p.slice(0, p.lastIndexOf("/")) || "/";

const DEVEL = /^nvidia\/cuda:12\.8\.\d+-devel-ubuntu\d+\.\d+$/;
const cacheMounts = (run: string) => [...run.matchAll(/--mount=type=cache,([^\s]+)/g)].map((m) => Object.fromEntries(m[1]!.split(",").map((kv) => kv.split("=") as [string, string])));

/** ENG-006 and ENG-021: the stage that builds the server is not the final one and sits on a CUDA 12.8 development base at an exact tag. */
function buildStageProblems(st: Stage[], builds: (run: string) => boolean): string[] {
  const at = st.findIndex((s) => runs(s).some(builds));
  if (at < 0) return ["no stage builds the server"];
  const problems: string[] = [];
  if (at === st.length - 1) problems.push("the server is built in the final stage, not a build stage");
  if (!DEVEL.test(st[at]!.base)) problems.push(`the build stage's base ${st[at]!.base} is not an exact CUDA 12.8 devel tag`);
  return problems;
}
const installsMoshi = (r: string) => hasCmd(r, /^(?:\w+=\S+\s+)*cargo\s+install\b/) && /\bmoshi-server\b/.test(r) && /--version\s+=0\.6\.4\b/.test(r) && /--locked\b/.test(r);
const buildsNemo = (r: string) => /scripts\/configure\.sh\s+cuda-server\b/.test(r) || /cmake\s+--preset\s+cuda-server\b/.test(r) || /cmake\s+--build\s+--preset\s+cuda-server\b/.test(r);

/** ENG-022. */
function finalBaseProblems(st: Stage[]): string[] {
  if (st.length < 2) return ["the Dockerfile has one stage"];
  const want = st[0]!.base.replace("-devel-", "-base-");
  return st.at(-1)!.base === want && want !== st[0]!.base ? [] : [`the final stage's base ${st.at(-1)!.base} is not ${want}`];
}
/** ENG-023 and ENG-025: the final stage takes one thing from the build stage, and the server resolves on PATH. */
function copyProblems(st: Stage[], source: RegExp, resolves: (s: Stage, copied: { src: string[]; dest: string }) => boolean): string[] {
  if (st.length < 2) return ["the Dockerfile has one stage"];
  const copies = fromCopies(st.at(-1)!);
  if (copies.length !== 1 || copies[0]!.src.length !== 1 || !source.test(copies[0]!.src[0]!)) return [`the final stage's COPY --from lines are ${JSON.stringify(copies)}`];
  return resolves(st.at(-1)!, copies[0]!) ? [] : ["the server is not on the final stage's PATH"];
}
const kyutaiOnPath = (s: Stage, c: { src: string[]; dest: string }) => pathDirs(s).includes(c.dest.endsWith("moshi-server") ? dirOf(c.dest) : c.dest.replace(/\/$/, ""));
const nemoOnPath = (s: Stage) => pathDirs(s).includes("/opt/nemo-speech/bin");
/** ENG-026 and ENG-027: the final stage's one apt-get install, with --no-install-recommends, names exactly these packages. */
function packageProblems(st: Stage[], expected: (string | RegExp)[]): string[] {
  if (st.length < 2) return ["the Dockerfile has one stage"];
  const installs = aptInstalls(st.at(-1)!);
  if (installs.length !== 1) return [`the final stage has ${installs.length} apt-get install commands`];
  const problems: string[] = [];
  if (!installs[0]!.noRecommends) problems.push("no --no-install-recommends");
  const got = installs[0]!.packages;
  const left = [...got];
  for (const e of expected) {
    const at = left.findIndex((p) => (typeof e === "string" ? p === e : e.test(p)));
    if (at < 0) problems.push(`missing ${String(e)}`); else left.splice(at, 1);
  }
  if (left.length > 0) problems.push(`extra packages ${left.join(", ")}`);
  return problems;
}
/** ENG-031. */
function kyutaiCacheProblems(st: Stage[]): string[] {
  const run = runs(st[0]!).find(installsMoshi);
  if (st.length < 2 || !run) return ["no build stage installs moshi-server"];
  const mounts = cacheMounts(run);
  const problems: string[] = [];
  if (!mounts.some((m) => /^\/usr\/local\/cargo\/registry\/?$/.test(m.target ?? ""))) problems.push("no cache mount for the cargo registry");
  const dir = /--target-dir[= ]\s*(\S+)/.exec(run)?.[1] ?? /CARGO_TARGET_DIR=(\S+)/.exec(run)?.[1] ?? "";
  if (!dir.includes("CUDA_COMPUTE_CAP")) problems.push(`the target directory ${dir || "(none)"} is not named by CUDA_COMPUTE_CAP`);
  else if (!mounts.some((m) => m.target !== undefined && dir.startsWith(m.target) && !/registry/.test(m.target))) problems.push("the target directory is under no cache mount");
  return problems;
}
const nemoRun = (st: Stage[]) => runs(st[0]!).find(buildsNemo);
/** ENG-032. */
function nemoCacheProblems(st: Stage[]): string[] {
  const run = nemoRun(st);
  if (st.length < 2 || !run) return ["no build stage builds NeMo-Speech.cpp"];
  const m = cacheMounts(run).find((x) => x.target === "/src/build/cuda-server");
  if (!m) return ["no cache mount at /src/build/cuda-server"];
  return m.sharing === "locked" ? [] : ["the cache mount is not sharing=locked"];
}
/** ENG-036: the cache file is removed before the configure. */
function nemoCleanProblems(st: Stage[]): string[] {
  const run = nemoRun(st);
  if (!run) return ["no build stage builds NeMo-Speech.cpp"];
  const parts = runBody(run).split("&&").map((c) => c.trim());
  const rm = parts.findIndex((c) => /^rm\s+-f\s+\S*build\/cuda-server\/CMakeCache\.txt$/.test(c));
  const configure = parts.findIndex((c) => /configure\.sh\s+cuda-server\b|cmake\s+--preset\s+cuda-server\b/.test(c));
  return rm >= 0 && configure > rm ? [] : ["CMakeCache.txt is not removed before the configure"];
}
/** ENG-030. */
function cmakeProblems(st: Stage[]): string[] {
  return st.length >= 2 && aptPackages(st[0]!).includes("cmake") ? [] : ["the build stage does not install cmake"];
}
/** ENG-033: every ARG comes after the build stage's package RUN. */
function argProblems(st: Stage[], arg: string): string[] {
  const s = st[0]!;
  const a = idx(s, (i) => i.op === "ARG" && i.args.startsWith(`${arg}=`));
  const apt = idx(s, (i) => i.op === "RUN" && /apt-get\s+install/.test(i.args));
  if (a < 0 || apt < 0) return [`the build stage has no ${arg} ARG or no package RUN`];
  return a > apt ? [] : [`ARG ${arg} is declared above the package RUN`];
}

const KYUTAI_FILE = "docker/stt-kyutai/Dockerfile";
const NEMOTRON_FILE = "docker/stt-nemotron/Dockerfile";
const kyutaiStages = () => dockerStages(KYUTAI_FILE);
const nemotronStages = () => dockerStages(NEMOTRON_FILE);

const GOOD_KYUTAI = `
FROM nvidia/cuda:12.8.2-devel-ubuntu24.04 AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake build-essential && rm -rf /var/lib/apt/lists/*
ARG CUDA_COMPUTE_CAP=120
RUN --mount=type=cache,target=/usr/local/cargo/registry \\
    --mount=type=cache,target=/tmp/moshi-target,sharing=locked \\
    cargo install --locked --version =0.6.4 --features cuda --target-dir /tmp/moshi-target/sm\${CUDA_COMPUTE_CAP} moshi-server --root /usr/local
FROM nvidia/cuda:12.8.2-base-ubuntu24.04
RUN apt-get update && apt-get install -y --no-install-recommends libpython3.12t64 libcublas-12-8 libcurand-12-8 && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/moshi-server /usr/local/bin/moshi-server
COPY stt.toml /etc/moshi/stt.toml
`;
const GOOD_NEMOTRON = `
FROM nvidia/cuda:12.8.2-devel-ubuntu24.04 AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake git && rm -rf /var/lib/apt/lists/*
ARG CUDA_ARCH=120
RUN --mount=type=cache,target=/src/build/cuda-server,sharing=locked \\
    rm -f build/cuda-server/CMakeCache.txt \\
    && scripts/configure.sh cuda-server -DCMAKE_CUDA_ARCHITECTURES=\${CUDA_ARCH} \\
    && cmake --build --preset cuda-server
FROM nvidia/cuda:12.8.2-base-ubuntu24.04
RUN apt-get update && apt-get install -y --no-install-recommends curl libsentencepiece0 libgomp1 libcublas-12-8 libnccl2=2.26.2-1+cuda12.8 && rm -rf /var/lib/apt/lists/*
COPY --from=build /opt/nemo-speech /opt/nemo-speech
ENV PATH=/opt/nemo-speech/bin:\${PATH}
`;
/** A fixture changed by one replacement, which must make \`check\` report a problem. */
const mutate = (good: string, from: string | RegExp, to: string) => { const bad = good.replace(from, to); assert.notEqual(bad, good, "the mutation changed the fixture"); return parseStages(bad); };
const KYUTAI_PACKAGES = ["libpython3.12t64", "libcublas-12-8", "libcurand-12-8"];
const NEMOTRON_PACKAGES = ["curl", "libsentencepiece0", "libgomp1", "libcublas-12-8", /^libnccl2=\S+\+cuda12\.8$/];
const SINGLE_STAGE_KYUTAI = `FROM nvidia/cuda:12.8.2-devel-ubuntu24.04\nRUN apt-get install -y --no-install-recommends build-essential\nARG CUDA_COMPUTE_CAP=120\nRUN cargo install --locked --version =0.6.4 --features cuda moshi-server --root /usr/local\n`;

// @spec DEPLOY-ENG-006
test("the stt-kyutai build stage, not the final stage, installs moshi-server =0.6.4 --locked on an exact CUDA 12.8 devel base", () => {
  assert.deepEqual(buildStageProblems(kyutaiStages(), installsMoshi), []);
  assert.deepEqual(buildStageProblems(parseStages(GOOD_KYUTAI), installsMoshi), []);
  assert.notDeepEqual(buildStageProblems(parseStages(SINGLE_STAGE_KYUTAI), installsMoshi), [], "a single-stage file");
  assert.notDeepEqual(buildStageProblems(mutate(GOOD_KYUTAI, "devel-ubuntu24.04 AS build", "runtime-ubuntu24.04 AS build"), installsMoshi), [], "a runtime build base");
  assert.notDeepEqual(buildStageProblems(parseStages(GOOD_KYUTAI), () => false), [], "no stage builds the server");
});

// @spec DEPLOY-ENG-021
test("the stt-nemotron build stage, not the final stage, builds NeMo-Speech.cpp with the cuda-server preset on an exact CUDA 12.8 devel base", () => {
  assert.deepEqual(buildStageProblems(nemotronStages(), buildsNemo), []);
  assert.deepEqual(buildStageProblems(parseStages(GOOD_NEMOTRON), buildsNemo), []);
  const single = "FROM nvidia/cuda:12.8.2-devel-ubuntu24.04\nRUN scripts/configure.sh cuda-server && cmake --build --preset cuda-server\n";
  assert.notDeepEqual(buildStageProblems(parseStages(single), buildsNemo), [], "a single-stage file");
  assert.notDeepEqual(buildStageProblems(mutate(GOOD_NEMOTRON, "devel-ubuntu24.04 AS build", "runtime-ubuntu24.04 AS build"), buildsNemo), [], "a runtime build base");
});

// @spec DEPLOY-ENG-022
test("each engine's final stage is the build stage's base image with devel replaced by base", () => {
  for (const st of [kyutaiStages(), nemotronStages()]) assert.deepEqual(finalBaseProblems(st), []);
  assert.deepEqual(finalBaseProblems(parseStages(GOOD_KYUTAI)), []);
  assert.notDeepEqual(finalBaseProblems(mutate(GOOD_KYUTAI, "12.8.2-base-ubuntu24.04", "12.8.2-runtime-ubuntu24.04")), [], "a runtime final base");
  assert.notDeepEqual(finalBaseProblems(mutate(GOOD_KYUTAI, "12.8.2-base-ubuntu24.04", "12.8.1-base-ubuntu24.04")), [], "another CUDA version");
  assert.notDeepEqual(finalBaseProblems(mutate(GOOD_KYUTAI, "12.8.2-base-ubuntu24.04", "12.8.2-base-ubuntu22.04")), [], "another Ubuntu release");
  assert.notDeepEqual(finalBaseProblems(parseStages(SINGLE_STAGE_KYUTAI)), [], "a single-stage file");
});

// @spec DEPLOY-ENG-023
test("the stt-kyutai final stage copies only moshi-server from the build stage, into a PATH directory", () => {
  const good = (st: Stage[]) => copyProblems(st, /(^|\/)moshi-server$/, kyutaiOnPath);
  assert.deepEqual(good(kyutaiStages()), []);
  assert.deepEqual(good(parseStages(GOOD_KYUTAI)), []);
  assert.notDeepEqual(good(mutate(GOOD_KYUTAI, "COPY --from=build /usr/local/bin/moshi-server /usr/local/bin/moshi-server", "COPY --from=build /usr/local /usr/local")), [], "copies a whole tree");
  assert.notDeepEqual(good(mutate(GOOD_KYUTAI, "moshi-server /usr/local/bin/moshi-server", "moshi-server /opt/moshi/moshi-server")), [], "a directory not on PATH");
  assert.notDeepEqual(good(parseStages(SINGLE_STAGE_KYUTAI)), [], "a single-stage file");
});

// @spec DEPLOY-ENG-024
test("the stt-kyutai final stage copies the committed configuration file to /etc/moshi/stt.toml, the path the service's command names", () => {
  const placed = (st: Stage[]) => st.length > 1 && st.at(-1)!.ins.some((i) => i.op === "COPY" && !/--from=/.test(i.args) && /^stt\.toml\s+\/etc\/moshi\/stt\.toml$/.test(i.args.trim()));
  assert.ok(placed(kyutaiStages()));
  assert.ok(placed(parseStages(GOOD_KYUTAI)));
  assert.ok(existsSync(root("docker/stt-kyutai/stt.toml")));
  assert.ok(joined(KYUTAI.command).includes("/etc/moshi/stt.toml"));
  assert.ok(!placed(mutate(GOOD_KYUTAI, "COPY stt.toml /etc/moshi/stt.toml", "COPY stt.toml /etc/stt.toml")), "another path");
  assert.ok(!placed(mutate(GOOD_KYUTAI, "COPY stt.toml /etc/moshi/stt.toml\n", "")) , "no copy");
  assert.ok(!placed(parseStages(GOOD_KYUTAI.replace("FROM nvidia/cuda:12.8.2-base-ubuntu24.04", "FROM nvidia/cuda:12.8.2-base-ubuntu24.04\nWORKDIR /\n").replace("COPY stt.toml /etc/moshi/stt.toml\n", "").replace("RUN --mount", "COPY stt.toml /etc/moshi/stt.toml\nRUN --mount"))), "copied in the build stage only");
});

// @spec DEPLOY-ENG-025
test("the stt-nemotron final stage copies only /opt/nemo-speech from the build stage and puts its bin on PATH", () => {
  const good = (st: Stage[]) => copyProblems(st, /^\/opt\/nemo-speech\/?$/, nemoOnPath);
  assert.deepEqual(good(nemotronStages()), []);
  assert.deepEqual(good(parseStages(GOOD_NEMOTRON)), []);
  assert.notDeepEqual(good(mutate(GOOD_NEMOTRON, "COPY --from=build /opt/nemo-speech /opt/nemo-speech", "COPY --from=build /src /src")), [], "copies the source tree");
  assert.notDeepEqual(good(mutate(GOOD_NEMOTRON, "ENV PATH=/opt/nemo-speech/bin:${PATH}\n", "")), [], "bin is not on PATH");
  assert.notDeepEqual(good(parseStages("FROM nvidia/cuda:12.8.2-devel-ubuntu24.04\nRUN true\n")), [], "a single-stage file");
});

// @spec DEPLOY-ENG-026
test("the stt-kyutai final stage's apt-get install names exactly libpython3.12t64, libcublas-12-8 and libcurand-12-8, with --no-install-recommends", () => {
  assert.deepEqual(packageProblems(kyutaiStages(), KYUTAI_PACKAGES), []);
  assert.deepEqual(packageProblems(parseStages(GOOD_KYUTAI), KYUTAI_PACKAGES), []);
  assert.notDeepEqual(packageProblems(mutate(GOOD_KYUTAI, "libcurand-12-8 &&", "libcurand-12-8 build-essential &&"), KYUTAI_PACKAGES), [], "an extra package");
  assert.notDeepEqual(packageProblems(mutate(GOOD_KYUTAI, "libpython3.12t64 libcublas-12-8", "libcublas-12-8"), KYUTAI_PACKAGES), [], "a missing package");
  assert.notDeepEqual(packageProblems(mutate(GOOD_KYUTAI, /install -y --no-install-recommends libpython/, "install -y libpython"), KYUTAI_PACKAGES), [], "recommends allowed");
  assert.notDeepEqual(packageProblems(parseStages(SINGLE_STAGE_KYUTAI), KYUTAI_PACKAGES), [], "a single-stage file");
});

// @spec DEPLOY-ENG-027
test("the stt-nemotron final stage's apt-get install names exactly curl, libsentencepiece0, libgomp1, libcublas-12-8 and libnccl2 pinned to a +cuda12.8 build", () => {
  assert.deepEqual(packageProblems(nemotronStages(), NEMOTRON_PACKAGES), []);
  assert.deepEqual(packageProblems(parseStages(GOOD_NEMOTRON), NEMOTRON_PACKAGES), []);
  assert.notDeepEqual(packageProblems(mutate(GOOD_NEMOTRON, "libnccl2=2.26.2-1+cuda12.8", "libnccl2"), NEMOTRON_PACKAGES), [], "an unpinned libnccl2");
  assert.notDeepEqual(packageProblems(mutate(GOOD_NEMOTRON, "libnccl2=2.26.2-1+cuda12.8", "libnccl2=2.32.7-1+cuda13.5"), NEMOTRON_PACKAGES), [], "a CUDA 13 libnccl2");
  assert.notDeepEqual(packageProblems(mutate(GOOD_NEMOTRON, "libgomp1 libcublas", "libgomp1 git libcublas"), NEMOTRON_PACKAGES), [], "an extra package");
  assert.notDeepEqual(packageProblems(mutate(GOOD_NEMOTRON, "curl libsentencepiece0", "libsentencepiece0"), NEMOTRON_PACKAGES), [], "no curl");
});

// @spec DEPLOY-ENG-030
test("the stt-kyutai build stage installs cmake", () => {
  assert.deepEqual(cmakeProblems(kyutaiStages()), []);
  assert.deepEqual(cmakeProblems(parseStages(GOOD_KYUTAI)), []);
  assert.notDeepEqual(cmakeProblems(mutate(GOOD_KYUTAI, "cmake build-essential", "build-essential")), [], "no cmake");
  assert.notDeepEqual(cmakeProblems(parseStages(SINGLE_STAGE_KYUTAI)), [], "a single-stage file");
});

// @spec DEPLOY-ENG-031
test("the moshi-server install mounts cache mounts for the cargo registry and a target directory named by CUDA_COMPUTE_CAP", () => {
  assert.deepEqual(kyutaiCacheProblems(kyutaiStages()), []);
  assert.deepEqual(kyutaiCacheProblems(parseStages(GOOD_KYUTAI)), []);
  assert.notDeepEqual(kyutaiCacheProblems(mutate(GOOD_KYUTAI, "--target-dir /tmp/moshi-target/sm${CUDA_COMPUTE_CAP}", "--target-dir /tmp/moshi-target")), [], "a shared target directory");
  assert.notDeepEqual(kyutaiCacheProblems(mutate(GOOD_KYUTAI, "--mount=type=cache,target=/usr/local/cargo/registry \\\n    ", "")), [], "no registry mount");
  assert.notDeepEqual(kyutaiCacheProblems(mutate(GOOD_KYUTAI, "--mount=type=cache,target=/tmp/moshi-target,sharing=locked", "--mount=type=cache,target=/tmp/other")), [], "the target directory is under no mount");
  assert.notDeepEqual(kyutaiCacheProblems(parseStages(SINGLE_STAGE_KYUTAI)), [], "no mounts at all");
  assert.notDeepEqual(kyutaiCacheProblems(mutate(GOOD_KYUTAI, "--target-dir /tmp/moshi-target/sm${CUDA_COMPUTE_CAP} ", "")), [], "no target directory");
  const viaEnv = GOOD_KYUTAI.replace(/--target-dir \S+ /, "").replace("cargo install", "CARGO_TARGET_DIR=/tmp/moshi-target/sm${CUDA_COMPUTE_CAP} cargo install");
  assert.deepEqual(kyutaiCacheProblems(parseStages(viaEnv)), [], "CARGO_TARGET_DIR is an equivalent form");
});

// @spec DEPLOY-ENG-032
test("the NeMo-Speech.cpp build mounts /src/build/cuda-server as a locked cache mount", () => {
  assert.deepEqual(nemoCacheProblems(nemotronStages()), []);
  assert.deepEqual(nemoCacheProblems(parseStages(GOOD_NEMOTRON)), []);
  assert.notDeepEqual(nemoCacheProblems(mutate(GOOD_NEMOTRON, ",sharing=locked", "")), [], "not locked");
  assert.notDeepEqual(nemoCacheProblems(mutate(GOOD_NEMOTRON, "--mount=type=cache,target=/src/build/cuda-server,sharing=locked", "--mount=type=cache,target=/src/build,sharing=locked")), [], "another directory");
  assert.notDeepEqual(nemoCacheProblems(parseStages("FROM nvidia/cuda:12.8.2-devel-ubuntu24.04\nRUN scripts/configure.sh cuda-server\n")), [], "no mount");
});

// @spec DEPLOY-ENG-036
test("the NeMo-Speech.cpp build removes CMakeCache.txt before it configures", () => {
  assert.deepEqual(nemoCleanProblems(nemotronStages()), []);
  assert.deepEqual(nemoCleanProblems(parseStages(GOOD_NEMOTRON)), []);
  assert.notDeepEqual(nemoCleanProblems(mutate(GOOD_NEMOTRON, "    rm -f build/cuda-server/CMakeCache.txt \\\n    && scripts", "    scripts")), [], "never removed");
  assert.notDeepEqual(nemoCleanProblems(mutate(GOOD_NEMOTRON, /rm -f build\/cuda-server\/CMakeCache\.txt \\\n\s+&& (scripts\/configure\.sh[^\n]*\\\n\s+&& cmake --build --preset cuda-server)/, "$1 && rm -f build/cuda-server/CMakeCache.txt")), [], "removed after the configure");
});

// @spec DEPLOY-ENG-033
test("each engine Dockerfile declares its build ARG after the build stage's package RUN", () => {
  assert.deepEqual(argProblems(kyutaiStages(), "CUDA_COMPUTE_CAP"), []);
  assert.deepEqual(argProblems(nemotronStages(), "CUDA_ARCH"), []);
  const above = GOOD_KYUTAI.replace("ARG CUDA_COMPUTE_CAP=120\n", "").replace("RUN apt-get", "ARG CUDA_COMPUTE_CAP=120\nRUN apt-get");
  assert.notDeepEqual(argProblems(parseStages(above), "CUDA_COMPUTE_CAP"), [], "ARG above the package RUN");
  assert.notDeepEqual(argProblems(mutate(GOOD_NEMOTRON, "ARG CUDA_ARCH=120\n", ""), "CUDA_ARCH"), [], "no ARG");
});
