import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";
import { composeText } from "./helpers/compose-data.js";

// Structural checks of the deployment half of the standalone dashboard: Compose has no dashboard
// service, voice is published on loopback, containers reach the host dashboard through the host
// gateway, no service reads an env file, and the smoke script matches. Docker is not run.

const root = (rel: string) => fileURLToPath(new URL(`../../../${rel}`, import.meta.url));
interface Svc {
  ports?: string[];
  env_file?: string;
  environment?: Record<string, string>;
  extra_hosts?: string[];
  profiles?: string[];
  build?: { context?: string; dockerfile?: string; args: { SERVICE: string } };
  restart?: string;
  volumes?: unknown[];
  tmpfs?: string[];
  depends_on?: Record<string, { condition?: string }>;
  healthcheck?: { test?: string[]; interval?: string };
  image?: string;
  command?: string[];
  entrypoint?: unknown;
}
const compose = parse(composeText(readFileSync(root("docker-compose.yml"), "utf8")), { merge: true }) as { services: Record<string, Svc> };
/** The version every image the app runs carries, as the base file interpolates it: the app sets COHOST_VERSION, or Compose stops. */
const VERSION = "${COHOST_VERSION:?COHOST_VERSION is unset; the cohost app sets it}";
/** The published image of a `SERVICE` build of the root Dockerfile (DEPLOY-COMPOSE-037). */
const published = (build: string) => `ghcr.io/codercoco-studios/cohost-${build}:${VERSION}`;
/** The twelve builds of the root Dockerfile (DEPLOY-COMPOSE-044). */
const BUILDS = ["affect", "avatar", "chat", "connector-discord", "cortex", "ears", "eyes", "memory", "mouth", "salience", "tools", "voice"];
/** The services that run a published image: the application services and the four one-shots, which run the memory build. */
const ONE_SHOTS = ["consolidate", "models", "reembed", "reflect"];
/** The engine services built under docker/, with the upstream version their image carries (DEPLOY-COMPOSE-014). */
const ENGINES: Record<string, string> = { "tts-pocket": "4.0.1", "stt-nemotron": "0.3.0", "stt-kyutai": "0.6.4" };
const names = Object.keys(compose.services).toSorted();

// @spec DEPLOY-COMPOSE-001
test("compose defines infra, one-shots and one app service per services/ directory except dashboard, and no dashboard", () => {
  assert.deepEqual(
    names,
    ["affect", "avatar", "chat", "connector-discord", "consolidate", "cortex", "ears", "eyes", "memory", "models", "mouth", "ollama", "postgres", "redis", "reembed", "reflect", "salience", "stt", "stt-kyutai", "stt-nemotron", "tools", "tts", "tts-pocket", "voice"],
  );
  assert.equal(compose.services.dashboard, undefined);
});

// @spec DEPLOY-COMPOSE-002, DEPLOY-COMPOSE-003
test("app services get no DASHBOARD_URL (uploads reach eyes and ears over Redis) and keep the host-gateway extra host", () => {
  for (const s of ["chat", "voice", "eyes", "ears"]) {
    const svc = compose.services[s]!;
    assert.equal(svc.environment?.DASHBOARD_URL, undefined, s);
    assert.ok(svc.extra_hosts?.includes("host.docker.internal:host-gateway"), `${s} has the host-gateway extra host`);
  }
});

/** The application services: one per `services/` directory except the host-run dashboard. */
const appServices = readdirSync(root("services"), { withFileTypes: true })
  .filter((d) => d.isDirectory() && d.name !== "dashboard")
  .map((d) => d.name)
  .toSorted();
/** The in-network literals of every application service except `tools`, which gets only the bus one (DEPLOY-COMPOSE-026). */
const IN_NETWORK = {
  REDIS_URL: "redis://redis:6379",
  DATABASE_URL: "postgres://cohost:cohost@postgres:5432/cohost",
  OLLAMA_URL: "http://ollama:11434",
  TTS_URL: "http://tts:8880",
  STT_URL: "http://stt:8000",
  VOICE_URL: "http://voice:8700",
};
const TOOLS_ENVIRONMENT = ["COHOST_ISOLATION", "REDIS_URL"];
/** The command of every application service: the image's start command with the config directory argument (DEPLOY-COMPOSE-038). */
const SERVICE_COMMAND = ["sh", "-c", "exec node services/$$SERVICE/dist/index.js --config-dir /app/config"];
/** The command a service states: the anchor's, which `ears` restates with its listener's address after it (DEPLOY-COMPOSE-043). */
const commandOf = (name: string): string[] => (name === "ears" ? [...SERVICE_COMMAND.slice(0, 2), `${SERVICE_COMMAND[2]} --http-host 0.0.0.0`] : SERVICE_COMMAND);
/** The long-syntax mount of a unit's projection, read-only at /app/config and never created by Compose (DEPLOY-COMPOSE-025). */
const projectionMount = (unit: string) => ({ type: "bind", source: `$DATA/projections/${unit}`, target: "/app/config", read_only: true, bind: { create_host_path: false } });

// @spec DEPLOY-COMPOSE-002
test("every application service runs the published image of its build and inherits the shared x-ts-service settings", () => {
  assert.ok(appServices.includes("tools") && appServices.length >= 12, `found the services/ directories: ${appServices.join(",")}`);
  for (const name of appServices) {
    const svc = compose.services[name];
    assert.ok(svc, `${name} is a compose service`);
    assert.equal(svc.image, published(name), `${name}: the published image of its own build`);
    assert.equal(svc.build, undefined, `${name}: built only through the development overlay`);
    assert.equal(svc.restart, "unless-stopped", `${name}: restart`);
    assert.equal(svc.env_file, undefined, `${name}: no env_file (DEPLOY-COMPOSE-035)`);
    if (name !== "tools") {
      for (const [k, v] of Object.entries(IN_NETWORK)) assert.equal(svc.environment?.[k], v, `${name}: ${k}`);
    }
    assert.deepEqual(svc.volumes?.filter((m) => typeof m !== "string"), [projectionMount(name)], `${name}: its own projection, read-only at /app/config`);
    assert.ok(!svc.volumes?.some((m) => typeof m === "string" && m.includes("/app/config")), `${name}: no other mount at /app/config`);
    assert.equal(svc.volumes?.includes("$DATA/logs:/var/lib/cohost/logs"), name !== "tools", `${name}: the logs bind mount`);
    assert.ok(svc.extra_hosts?.includes("host.docker.internal:host-gateway"), `${name}: host-gateway`);
    assert.equal(svc.depends_on?.redis?.condition, "service_healthy", `${name}: redis healthy`);
    assert.ok(svc.healthcheck?.test?.join(" ").includes("healthcheck.js $$SERVICE"), `${name}: the container healthcheck`);
    assert.equal(svc.environment?.DASHBOARD_URL, undefined, `${name}: no dashboard address`);
    assert.deepEqual(svc.command, commandOf(name), `${name}: the anchor's command (DEPLOY-COMPOSE-038)`);
  }
  // the memory image's one-shots run the memory build's image too
  for (const name of ONE_SHOTS) assert.equal(compose.services[name]!.image, published("memory"), name);
});

// @spec DEPLOY-COMPOSE-003
test("the in-network addresses are literal constants in each application service's environment block, and no block sets CONFIG_DIR or COHOST_DATA_DIR", () => {
  for (const name of appServices.filter((n) => n !== "tools")) {
    const env = compose.services[name]!.environment ?? {};
    for (const [k, v] of Object.entries(IN_NETWORK)) {
      assert.equal(env[k], v, `${name}: ${k} is set in environment`);
      assert.ok(!env[k].includes("${"), `${name}: ${k} is a constant, not an interpolation`);
    }
  }
  for (const [name, svc] of Object.entries(compose.services)) {
    assert.equal(svc.environment?.COHOST_DATA_DIR, undefined, `${name}: the data folder is /var/lib/cohost, the image's own (config CFG-DIR-007, DEPLOY-IMG-017)`);
    assert.equal(svc.environment?.CONFIG_DIR, undefined, `${name}: the config directory is an argument of the command (DEPLOY-COMPOSE-038)`);
  }
});

// @spec DEPLOY-COMPOSE-038
test("every service that mounts a projection names /app/config once as the --config-dir argument of its command, the healthcheck takes none and no Compose file sets CONFIG_DIR", () => {
  const mountsProjection = (svc: Svc): boolean => (svc.volumes ?? []).some((m) => typeof m !== "string" && (m as { target?: string }).target === "/app/config");
  const readers = Object.entries(compose.services).filter(([, svc]) => mountsProjection(svc));
  assert.deepEqual(readers.map(([n]) => n).toSorted(), [...appServices, "consolidate", "models", "reembed", "reflect"].toSorted(), "the application services and the four one-shots");
  for (const [name, svc] of readers) {
    assert.equal(svc.entrypoint, undefined, `${name}: the command is the whole start line`);
    const own = ["models", "consolidate", "reembed", "reflect"].includes(name);
    if (own) {
      assert.equal(svc.command?.[0], "node", name);
      assert.deepEqual(svc.command?.slice(-2), ["--config-dir", "/app/config"], `${name}: its own command ends with the argument`);
    } else {
      assert.deepEqual(svc.command, commandOf(name), `${name}: the anchor's command`);
    }
    const words = (svc.command ?? []).flatMap((part) => part.split(/\s+/));
    assert.equal(words.filter((w) => w === "--config-dir" || w.startsWith("--config-dir=")).length, 1, `${name}: the argument is given once`);
    assert.ok(!(svc.healthcheck?.test ?? []).join(" ").includes("--config-dir"), `${name}: the healthcheck reads no projection`);
  }
  // The anchor's command is the image's own start command with the argument added (DEPLOY-IMG-002).
  assert.match(readFileSync(root("Dockerfile"), "utf8"), /^CMD \["sh", "-c", "exec node services\/\$\{SERVICE\}\/dist\/index\.js"\]$/m);
  for (const file of ["docker-compose.yml", "docker-compose.gpu.yml"]) {
    const code = readFileSync(root(file), "utf8").split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
    assert.doesNotMatch(code, /CONFIG_DIR/, `${file} sets no CONFIG_DIR`);
  }
});

/** The Compose files' text with comments removed and `$$` escapes dropped: what Compose interpolates. */
const interpolated = (text: string): { line: number; name: string }[] =>
  text.split("\n").flatMap((raw, i) => {
    const code = raw.replace(/(^|\s)#.*$/, "").replaceAll("$$", "");
    return [...code.matchAll(/\$\{?([A-Za-z_][A-Za-z0-9_]*)/g)].map((m) => ({ line: i + 1, name: m[1]! }));
  });

// @spec DEPLOY-COMPOSE-036
test("the base Compose file names the project cohost and the GPU overlay names none, so the project never follows the directory", () => {
  const base = parse(readFileSync(root("docker-compose.yml"), "utf8"), { merge: true }) as { name?: unknown };
  assert.equal(base.name, "cohost", "a top-level name: cohost");
  const gpu = parse(readFileSync(root("docker-compose.gpu.yml"), "utf8"), { merge: true }) as { name?: unknown };
  assert.equal(gpu.name, undefined, "the overlay leaves the name to the base file");
});

// @spec DEPLOY-COMPOSE-037, DEPLOY-COMPOSE-044
test("the application services and one-shots run the twelve published images at the app's version, the engines cohost-<service>:<upstream>-<version>, and the GPU overlay renames none", () => {
  const runs = Object.entries(compose.services).filter(([, s]) => s.image?.startsWith("ghcr.io/codercoco-studios/"));
  assert.deepEqual(runs.map(([n]) => n).toSorted(), [...appServices, ...ONE_SHOTS].toSorted(), "the services that run a published image");
  assert.deepEqual(runs.filter(([, s]) => s.build !== undefined).map(([n]) => n), [], "no published-image service has a build section");
  assert.deepEqual([...new Set(runs.map(([, s]) => s.image))].toSorted(), BUILDS.map(published).toSorted(), "exactly twelve distinct images, one per build");
  assert.deepEqual(appServices, BUILDS, "one build per services/ directory except the dashboard");
  for (const [name, upstream] of Object.entries(ENGINES)) assert.equal(compose.services[name]!.image, `cohost-${name}:${upstream}-${VERSION}`, name);
  const gpu = parse(readFileSync(root("docker-compose.gpu.yml"), "utf8"), { merge: true }) as { services?: Record<string, Svc> };
  const renamed = Object.entries(gpu.services ?? {}).filter(([n, s]) => (runs.some(([r]) => r === n) || n in ENGINES) && s.image !== undefined).map(([n]) => n);
  assert.deepEqual(renamed, []);
});

// @spec DEPLOY-COMPOSE-045
test("each engine keeps its build section, stt-* with the context docker/<service> and tts-pocket its pinned Git URL, and labels its image with the app's version", () => {
  for (const name of Object.keys(ENGINES)) {
    const build = compose.services[name]!.build as { context?: string; labels?: Record<string, string> } | undefined;
    if (name === "tts-pocket") assert.match(build?.context ?? "", /^https:\/\/github\.com\/.+\.git#[0-9a-f]{40}$/, name);
    else assert.equal(build?.context, `docker/${name}`, name);
    assert.deepEqual(build?.labels, { "dev.codercoco.cohost.version": "${COHOST_VERSION}", "org.opencontainers.image.version": "${COHOST_VERSION}" }, name);
  }
});

// @spec DEPLOY-COMPOSE-046
test("the development overlay gives every published-image service a build of the root Dockerfile from COHOST_SOURCE_DIR and a cohost-<build>:dev image, and changes nothing else", () => {
  const overlay = parse(readFileSync(root("docker-compose.build.yml"), "utf8"), { merge: true }) as { name?: unknown; services: Record<string, Record<string, unknown>> };
  assert.equal(overlay.name, undefined, "no top-level name");
  const runs = Object.entries(compose.services).filter(([, s]) => s.image?.startsWith("ghcr.io/codercoco-studios/"));
  assert.deepEqual(Object.keys(overlay.services).toSorted(), runs.map(([n]) => n).toSorted());
  for (const [name, svc] of runs) {
    const build = /cohost-([a-z-]+):/.exec(svc.image!)![1]!;
    assert.deepEqual(overlay.services[name], {
      image: `cohost-${build}:dev`,
      build: { context: "${COHOST_SOURCE_DIR:?COHOST_SOURCE_DIR is unset; the cohost app sets it in a checkout}", dockerfile: "Dockerfile", args: { SERVICE: build, VERSION: "${COHOST_VERSION}" } },
    }, name);
  }
});

// @spec DEPLOY-IMG-016
test("the runtime stage takes VERSION, fails without it, and labels the image with the version and the repository", () => {
  const dockerfile = readFileSync(root("Dockerfile"), "utf8");
  const runtime = dockerfile.slice(dockerfile.indexOf("AS runtime"));
  assert.match(runtime, /^ARG VERSION$/m);
  assert.match(runtime, /^RUN test -n "\$VERSION" \|\| \{ echo "[^"]+" >&2; exit 1; \}$/m);
  const label = /^LABEL ((?:.*\\\n)*.*)$/m.exec(runtime)?.[1]?.replaceAll("\\\n", " ") ?? "";
  assert.match(label, /dev\.codercoco\.cohost\.version="\$\{VERSION\}"/);
  assert.match(label, /org\.opencontainers\.image\.version="\$\{VERSION\}"/);
  assert.match(label, /org\.opencontainers\.image\.source="https:\/\/github\.com\/CoderCoco-Studios\/cohost"/);
  assert.ok(runtime.indexOf("ARG VERSION") > runtime.lastIndexOf("COPY "), "after the copies, so a new version reuses their layers");
});

// @spec DEPLOY-COMPOSE-035
test("no Compose file carries an env_file key, and the only variables they interpolate are COHOST_ISOLATION, KOKORO_IMAGE, SPEACHES_IMAGE, COHOST_DATA_DIR, COHOST_VERSION and, in the overlay alone, COHOST_SOURCE_DIR", () => {
  for (const file of ["docker-compose.yml", "docker-compose.gpu.yml", "docker-compose.build.yml"]) {
    const text = readFileSync(root(file), "utf8");
    const envFile = text.split("\n").map((l, i) => [i + 1, l.replace(/(^|\s)#.*$/, "")] as const).filter(([, l]) => /^\s*env_file\s*:/.test(l));
    assert.deepEqual(envFile.map(([n]) => `${file}:${n}`), [], "no env_file key");
    const parsed = parse(text, { merge: true }) as { services: Record<string, Svc> };
    for (const [n, s] of Object.entries(parsed.services)) assert.equal(s.env_file, undefined, `${file}: ${n}`);
    const allowed = ["COHOST_ISOLATION", "KOKORO_IMAGE", "SPEACHES_IMAGE", "COHOST_DATA_DIR", "COHOST_VERSION", ...(file === "docker-compose.build.yml" ? ["COHOST_SOURCE_DIR"] : [])];
    const other = interpolated(text).filter((v) => !allowed.includes(v.name));
    assert.deepEqual(other.map((v) => `${file}:${v.line} ${v.name}`), [], "an interpolation of another variable");
  }
  assert.deepEqual(interpolated("a: ${COHOST_ISOLATION:-}\nb: $$SERVICE # ${NOT_THIS}\nc: ${OTHER}\nd: $BARE").map((v) => v.name), ["COHOST_ISOLATION", "OTHER", "BARE"], "the scan itself");
});

// @spec DEPLOY-COMPOSE-003
test("no service pins CONTROL_ENABLED (the containerised dashboard it guarded is gone)", () => {
  for (const [n, s] of Object.entries(compose.services)) assert.equal(s.environment?.CONTROL_ENABLED, undefined, n);
});

// @spec DEPLOY-COMPOSE-006, DEPLOY-COMPOSE-007
test("every published port is loopback-only, and voice publishes 8700", () => {
  const all = Object.entries(compose.services).flatMap(([n, s]) => (s.ports ?? []).map((p) => [n, p] as const));
  for (const [n, p] of all) assert.match(p, /^127\.0\.0\.1:/, `${n} publishes ${p}`);
  assert.deepEqual(compose.services.voice!.ports, ["127.0.0.1:8700:8700"]);
  assert.deepEqual(all.map(([n]) => n).toSorted(), ["ears", "ollama", "postgres", "redis", "stt", "stt-kyutai", "stt-nemotron", "tts", "tts-pocket", "voice"]); // the engine servers publish on loopback too (DEPLOY-ENG-008), and ears its audio listener (DEPLOY-COMPOSE-042)
});

// @spec DEPLOY-COMPOSE-042
test("ears publishes its audio listener on the host's loopback at the default of ears.http.port, and nowhere else", () => {
  assert.deepEqual(compose.services.ears!.ports, ["127.0.0.1:8765:8765"]);
});

// @spec DEPLOY-COMPOSE-043
test("ears alone restates the anchor's command with --http-host 0.0.0.0, so its listener binds every interface of the container behind the loopback port", () => {
  assert.deepEqual(compose.services.ears!.command, ["sh", "-c", "exec node services/$$SERVICE/dist/index.js --config-dir /app/config --http-host 0.0.0.0"]);
  for (const file of ["docker-compose.yml", "docker-compose.gpu.yml"]) {
    const doc = parse(readFileSync(root(file), "utf8"), { merge: true }) as { services?: Record<string, { command?: string[] | string }> };
    for (const [name, svc] of Object.entries(doc.services ?? {})) {
      if (name !== "ears") assert.ok(![svc.command ?? []].flat().join(" ").includes("--http-host"), `${file} ${name}: no --http-host`);
    }
  }
});

// @spec DEPLOY-CI-002
test("compose-smoke.sh no longer expects a compose dashboard", () => {
  const sh = readFileSync(root("scripts/compose-smoke.sh"), "utf8");
  assert.match(sh, /SERVICES=\(salience affect avatar\)/);
  const code = sh.split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
  assert.doesNotMatch(code, /dashboard/);
});

// @spec DEPLOY-IMG-004, DEPLOY-IMG-005
test(".dockerignore keeps data/ (the settings store, its backups and the projections) and the build outputs out of the build context, names no .env, and keeps the examples in", () => {
  const lines = readFileSync(root(".dockerignore"), "utf8").split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
  for (const f of ["node_modules", "**/dist", ".git", "data", "**/*.tsbuildinfo", "**/*.log", "**/*.node", "target", "build", ".claude", "docs", "graphify-out"]) assert.ok(lines.includes(f), `${f} is excluded`);
  assert.ok(!lines.some((l) => /(^|\/)\.env\b/.test(l)), "no .env pattern: there is no such file (DEPLOY-REPO-008)");
  assert.ok(!lines.some((l) => l === "config" || l === "config/*" || (/example/.test(l) && !l.startsWith("!"))), "the config/*.example.* files stay in the context");
});

/** Whether a path is ignored by the patterns of an ignore file, the last matching pattern deciding (a `!` pattern re-includes). */
function ignored(lines: readonly string[], path: string): boolean {
  let out = false;
  for (const raw of lines) {
    const neg = raw.startsWith("!");
    const pat = (neg ? raw.slice(1) : raw).replace(/\/$/, "");
    const re = new RegExp(`^${pat.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, "[^/]*")}(/.*)?$`);
    if (re.test(path)) out = !neg;
  }
  return out;
}

// @spec DEPLOY-REPO-007
test(".gitignore and .dockerignore keep the plaintext settings and credential files of before the settings store out, and the examples in", () => {
  for (const file of [".gitignore", ".dockerignore"]) {
    const lines = readFileSync(root(file), "utf8").split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
    for (const p of ["secrets/secrets.yaml", "secrets/units/ears/secrets.yaml", "config/config.yaml", "config/personality.md", "config/expressions.yaml", "config/secrets.yaml", "config/.vts-token"]) {
      assert.ok(ignored(lines, p), `${file} ignores ${p}`);
    }
    for (const p of ["config/config.example.yaml", "config/personality.example.md", "config/expressions.example.yaml", "config/secrets.example.yaml"]) assert.ok(!ignored(lines, p), `${file} keeps ${p}`);
  }
});

// @spec DEPLOY-CI-002
test("compose-smoke.sh seeds no .env, sets no operator setting and needs no credential", () => {
  const sh = readFileSync(root("scripts/compose-smoke.sh"), "utf8");
  const code = sh.split("\n").filter((l) => !l.trimStart().startsWith("#")).join("\n");
  assert.doesNotMatch(code, /\.env\b/, "no .env is read, written or copied");
  assert.doesNotMatch(code, /COHOST_ISOLATION|LLM_PROVIDER|CHAT_SOURCE|AVATAR_DRIVER|DISCORD_TOKEN|cohostctl/);
  // the services it starts need no model, credential or optional profile
  for (const s of ["salience", "affect", "avatar"]) assert.equal(compose.services[s]!.profiles, undefined, s);
});

// @spec DEPLOY-COMPOSE-026
test("tools runs the cohost-tools image, belongs to no profile, publishes no port, mounts only its projection read-only beside its /run/cohost tmpfs, and depends on redis healthy alone", () => {
  const tools = compose.services.tools!;
  assert.ok(tools, "tools is a compose service");
  assert.equal(tools.image, published("tools"));
  assert.equal(tools.build, undefined);
  assert.equal(tools.env_file, undefined, "least privilege: no env_file");
  assert.deepEqual(Object.keys(tools.environment ?? {}).toSorted(), TOOLS_ENVIRONMENT, "least privilege: the bus URL and the isolation pass-through only");
  assert.ok(tools.extra_hosts?.includes("host.docker.internal:host-gateway"), "host-side MCP servers are reached through the host gateway");
  assert.equal(tools.profiles, undefined, "no profile: a tool the owner enabled must never silently not run");
  assert.equal(tools.ports, undefined);
  assert.deepEqual(tools.volumes, [projectionMount("tools")], "its projection alone, long syntax, read-only, the source never created (DEPLOY-COMPOSE-025)");
  assert.deepEqual(tools.tmpfs, ["/run/cohost:mode=0700,size=1m"], "its credentials arrive in RAM (DEPLOY-COMPOSE-033)");
  assert.equal(tools.environment?.REDIS_URL, "redis://redis:6379");
  assert.equal(tools.environment?.COHOST_ISOLATION, "${COHOST_ISOLATION:-}");
  assert.deepEqual(Object.keys(tools.depends_on ?? {}), ["redis"]);
  assert.equal(tools.depends_on?.redis?.condition, "service_healthy");
});

// @spec DEPLOY-COMPOSE-026
test("tools gets no more host access than the other application services: no privileged mode, added capability, host network or pid namespace, device or docker socket, and no data volume", () => {
  const tools = compose.services.tools as Svc & Record<string, unknown>;
  assert.ok(tools, "tools is a compose service");
  for (const k of ["privileged", "cap_add", "network_mode", "pid", "ipc", "devices", "security_opt"]) assert.equal(tools[k], undefined, `tools sets no ${k}`);
  assert.ok(!(tools.volumes ?? []).some((v) => ((s) => /docker\.sock|^\//.test(s) || (/\$DATA/.test(s) && s !== "$DATA/projections/tools"))(String(typeof v === "string" ? v : (v as { source?: string }).source))), "no docker socket, no data-folder mount beyond its projection and no absolute host path");
});

// @spec DEPLOY-COMPOSE-027
test("the Compose file names no profile `tools`, so the service named tools and a profile of that name never both exist", () => {
  assert.ok(compose.services.tools, "the tools service exists");
  const profiles = new Set(Object.values(compose.services).flatMap((s) => s.profiles ?? []));
  assert.ok(!profiles.has("tools"), `profiles in use: ${[...profiles].toSorted().join(", ")}`);
});

// @spec DEPLOY-REPO-001
test("the root tsconfig.json is a solution file referencing the 9 packages, the 13 services, the two test projects and nothing else", () => {
  const ts = JSON.parse(readFileSync(root("tsconfig.json"), "utf8")) as { files: string[]; references: { path: string }[] };
  assert.deepEqual(ts.files, []);
  const paths = ts.references.map((r) => r.path);
  const dir = (d: string) => readdirSync(root(d), { withFileTypes: true }).filter((e) => e.isDirectory() && e.name !== "node_modules").map((e) => `${d}/${e.name}`);
  const packages = dir("packages"), services = dir("services");
  assert.equal(packages.length, 9, packages.join(","));
  assert.equal(services.length, 13, services.join(","));
  assert.ok(services.includes("services/tools"));
  assert.deepEqual([...paths].toSorted(), [...packages, ...services, "services/voice/tsconfig.test.json", "services/avatar/test"].toSorted());
});

/**
 * Runs compose-smoke.sh against a copy of the repository's scripts and Compose file with a stand-in `docker`.
 * The stand-in logs every command to `cmds.txt`: a Compose command run as `docker compose -f docker-compose.yml <args>` is
 * logged as `compose <args>`, any other Compose command as `BARE compose ...`. It answers every health probe healthy (the container of service `tools` as
 * `TOOLS_STATE`), and answers `compose exec ... <name>`: a name containing `salience` exits SALIENCE_EXIT (default 1: it does
 * not resolve), one containing `redis` exits REDIS_EXIT (default 0: it resolves). `compose --profile * config --format json` prints the
 * services of CONFIG (a JSON file in the work directory), any other `compose config` fails. `compose run` of the import check
 * exits IMPORTS_EXIT (default 0) and `compose run` of the development-package check exits SENTINEL_EXIT (default 0).
 */
function smoke(env: Record<string, string> = {}) {
  const work = mkdtempSync(join(tmpdir(), "cohost-smoke-"));
  mkdirSync(join(work, "scripts"));
  copyFileSync(root("scripts/compose-smoke.sh"), join(work, "scripts", "compose-smoke.sh"));
  copyFileSync(root("scripts/check-image-imports.mjs"), join(work, "scripts", "check-image-imports.mjs"));
  copyFileSync(root("docker-compose.yml"), join(work, "docker-compose.yml"));
  copyFileSync(root("docker-compose.build.yml"), join(work, "docker-compose.build.yml"));
  copyFileSync(root("package.json"), join(work, "package.json"));
  const bin = join(work, "bin");
  mkdirSync(bin);
  const cmds = join(work, "cmds.txt");
  // The Compose config of the services built from the root Dockerfile, as `docker compose config --format json` prints them (contexts absolute, `$` doubled).
  const built = (service: string, extra: Record<string, unknown> = {}) => ({ build: { context: work, dockerfile: "Dockerfile", args: { SERVICE: service } }, command: ["sh", "-c", "exec node services/$$SERVICE/dist/index.js --config-dir /app/config"], healthcheck: { test: ["CMD-SHELL", "node packages/control/dist/healthcheck.js $$SERVICE"] }, ...extra });
  writeFileSync(join(work, "config.json"), JSON.stringify({ name: "cohost", services: {
    redis: { image: "redis:8" }, ...(env.EMPTY_CONFIG ? {} : { salience: built("salience"), affect: built("affect"), avatar: built("avatar"), ears: built("ears"), mouth: built("mouth"),
    consolidate: built("memory", { command: ["node", "services/memory/dist/consolidate.js", "--config-dir", "/app/config"] }),
    models: built("memory", { command: ["node", "packages/config/dist/pull-models.js", "--config-dir", "/app/config"], healthcheck: undefined }),
    pocket: { build: { context: "https://github.com/x/y.git#abc" } } }),
  } }));
  writeFileSync(join(bin, "docker"), [
    "#!/bin/bash",
    'if [ "$1" = compose ]; then if [ "$2" = -p ] && [ "$3" = cohost-smoke ] && [ "$4" = -f ] && [ "$5" = docker-compose.yml ] && [ "$6" = -f ] && [ "$7" = docker-compose.build.yml ] && [ "$8" != -f ]; then set -- compose "${@:8}"; else echo "BARE $*" >> "' + cmds + '"; exit 0; fi; fi',
    `echo "$*" >> "${cmds}"`,
    'if [ "$1 $2" = "compose up" ]; then echo "DATA $COHOST_DATA_DIR VERSION $COHOST_VERSION SOURCE $COHOST_SOURCE_DIR" >> "' + join(work, "data.txt") + '"; fi',
    'if [ "$1" = exec ]; then cat > /dev/null; fi',
    'case "$1 $2" in',
    '  "compose up") exit 0;;',
    '  "compose ps") echo "cid-$4"; exit 0;;',
    '  "compose config") exit 1;;',
    '  "compose --profile") if [ "$*" = "compose --profile * config --format json" ]; then cat "' + join(work, "config.json") + '"; exit 0; fi; exit 1;;',
    '  "compose run") case "$*" in *--input-type=module*) exit "${IMPORTS_EXIT:-0}";; *typescript*) exit "${SENTINEL_EXIT:-0}";; esac; exit 0;;',
    '  "compose exec") case "$*" in *salience*) exit "${SALIENCE_EXIT:-1}";; *redis*) exit "${REDIS_EXIT:-0}";; esac; exit 0;;',
    "esac",
    'case "$1" in inspect) if [ "$4" = "cid-tools" ]; then echo "${TOOLS_STATE:-running healthy restarts=0}"; else echo "running healthy restarts=0"; fi; exit 0;; esac',
    "exit 0",
  ].join("\n"));
  chmodSync(join(bin, "docker"), 0o755);
  // The projection step the script runs before its first `up` (DEPLOY-SECRET-011): `tsx` is recorded with its arguments, and `mise`, which
  // the script has no use for, is recorded too.
  for (const name of ["tsx", "mise"]) {
    writeFileSync(join(bin, name), ["#!/bin/bash", `echo "${name} $*" >> "${cmds}"`, "exit 0"].join("\n"));
    chmodSync(join(bin, name), 0o755);
  }
  const r = spawnSync("bash", [join(work, "scripts", "compose-smoke.sh")], { cwd: work, encoding: "utf8", env: { PATH: `${bin}:${process.env.PATH}`, HOME: process.env.HOME ?? "/", SMOKE_WAIT: "3", ...env } });
  const log = existsSync(cmds) ? readFileSync(cmds, "utf8").trim().split("\n") : [];
  return { work, r, log };
}

// @spec DEPLOY-SECRET-011
test("compose-smoke.sh runs scripts/dev/smoke-project.ts through tsx before its first up, runs no mise task, and delivers an empty message to each waiting service", () => {
  const { r, log } = smoke();
  assert.equal(r.status, 0, r.stdout + r.stderr);
  const project = log.findIndex((l) => l.startsWith("tsx scripts/dev/smoke-project.ts "));
  const up = log.findIndex((l) => l.startsWith("compose up"));
  assert.ok(project >= 0 && project < up, `the projection step runs before the first up: ${log.join(" | ")}`);
  assert.deepEqual(log.filter((l) => l.startsWith("mise ")), [], "the script runs no mise task");
  const delivered = log.filter((l) => /^exec -i cid-\S+ sh -c umask 077 && cat > \/run\/cohost\/\.credentials\.json\.tmp && mv /.test(l)).map((l) => l.split(" ")[2]);
  assert.deepEqual(delivered, ["cid-salience", "cid-affect", "cid-avatar", "cid-tools"]);
});

// @spec DEPLOY-CI-002, DEPLOY-COMPOSE-047
test("compose-smoke.sh gives Compose a new temporary data folder, the checkout as the overlay's source and the workspace version, projects into that folder, and removes it at the end", () => {
  const { work, r, log } = smoke();
  assert.equal(r.status, 0, r.stdout + r.stderr);
  const seen = readFileSync(join(work, "data.txt"), "utf8").trim().split("\n");
  const version = (JSON.parse(readFileSync(root("package.json"), "utf8")) as { version: string }).version;
  const dirs = new Set(seen.map((l) => /^DATA (\S+) VERSION (\S+) SOURCE (\S+)$/.exec(l)).map((m) => {
    assert.equal(m?.[2], version, "the workspace version");
    assert.equal(m?.[3], work, "the checkout the script runs from");
    return m![1]!;
  }));
  assert.equal(dirs.size, 1, "one data folder for the whole run");
  const [data] = [...dirs];
  assert.match(data!, /cohost-smoke-data\./);
  assert.ok(log.includes(`tsx scripts/dev/smoke-project.ts ${data}`), log.join(" | "));
  assert.equal(existsSync(data!), false, "the temporary data folder is removed");
});

// @spec DEPLOY-SECRET-011
test("smoke-project.ts writes, from a temporary store seeded from the examples, the projection of every directory the Compose file mounts, and leaves no store behind", () => {
  const work = mkdtempSync(join(tmpdir(), "cohost-smoke-project-"));
  const target = join(work, "data-folder");
  const temp = join(work, "tmp");
  mkdirSync(target);
  mkdirSync(temp);
  // An environment of the test's own: no owner's store or key is named in it, and the script names its own (DEPLOY-TOOL-022).
  const r = spawnSync(root("node_modules/.bin/tsx"), [root("scripts/dev/smoke-project.ts"), target], { cwd: root("."), encoding: "utf8", env: { PATH: process.env.PATH, HOME: work, TMPDIR: temp, COHOST_TEST_ENV: "1", COHOST_KEY_FILE: join(work, "unused.key") } });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  const mounted = new Set<string>();
  for (const svc of Object.values(compose.services)) for (const v of (svc.volumes ?? []) as unknown[]) {
    const m = /^\$DATA\/projections\/([^:/]+)$/.exec(typeof v === "string" ? "" : String((v as { source?: string }).source));
    if (m) mounted.add(m[1]!);
  }
  assert.ok(mounted.size > 10, `the Compose file mounts ${mounted.size} projection directories`);
  for (const name of mounted) assert.ok(existsSync(join(target, "projections", name, "settings.json")), `the projection of ${name}`);
  // tsx keeps a cache directory of its own under TMPDIR.
  assert.deepEqual(readdirSync(temp).filter((n) => !n.startsWith("tsx-")), [], "the temporary store and its key are removed");
  assert.ok(!existsSync(join(work, "unused.key")) && !existsSync(join(work, ".config")), "no key is created outside the temporary store");
  assert.deepEqual(readdirSync(target), ["projections"], "the store is not under the data folder");
  const bare = spawnSync(root("node_modules/.bin/tsx"), [root("scripts/dev/smoke-project.ts")], { cwd: root("."), encoding: "utf8", env: { PATH: process.env.PATH, HOME: work, TMPDIR: temp } });
  assert.equal(bare.status, 2, "the data folder is required");
  assert.match(bare.stderr, /usage: smoke-project\.ts <data folder>/);
});

// @spec DEPLOY-CI-002
test("compose-smoke.sh runs every Compose command as docker compose -p cohost-smoke -f docker-compose.yml -f docker-compose.build.yml, with no GPU overlay, no profile and no cohostctl", () => {
  const { r, log } = smoke();
  assert.equal(r.status, 0, r.stdout + r.stderr);
  assert.deepEqual(log.filter((l) => l.startsWith("BARE")), [], "a Compose command without -p cohost-smoke and exactly the base file and the development overlay");
  assert.ok(log.some((l) => l.startsWith("compose up")) && log.some((l) => l.startsWith("compose down -v")), log.join(" | "));
  assert.ok(!log.some((l) => /docker-compose\.gpu/.test(l)));
  assert.deepEqual(log.filter((l) => /--profile/.test(l)), ["compose --profile * config --format json"], "the one profile is the wildcard of the config listing, which starts nothing");
});

// @spec DEPLOY-IMG-015, DEPLOY-CI-002
test("compose-smoke.sh runs the import check in a built image over the entry modules of every service the Compose file builds from the root Dockerfile, in every profile, with the check's source on standard input", () => {
  const { r, log, work } = smoke();
  assert.equal(r.status, 0, r.stdout + r.stderr);
  const run = log.find((l) => /^compose run .*--input-type=module/.test(l));
  assert.ok(run, `an import check ran: ${log.join(" | ")}`);
  assert.match(run!, /--no-deps -T --entrypoint node salience /, "in an image the smoke built, without starting a service");
  assert.match(run!, /--experimental-import-meta-resolve --input-type=module - /);
  const entries = run!.split(" - ")[1]!.split(" ").toSorted();
  assert.deepEqual(entries, ["packages/config/dist/pull-models.js", "packages/control/dist/healthcheck.js", "services/affect/dist/index.js", "services/avatar/dist/index.js", "services/ears/dist/index.js", "services/memory/dist/consolidate.js", "services/mouth/dist/index.js", "services/salience/dist/index.js"]);
  assert.ok(readFileSync(join(work, "scripts", "compose-smoke.sh"), "utf8").includes("scripts/check-image-imports.mjs"), "the script's source is what it sends");
  assert.equal(smoke({ IMPORTS_EXIT: "1" }).r.status, 1, "a failing check fails the smoke");
  assert.match(smoke({ IMPORTS_EXIT: "1" }).r.stdout, /FAIL .*import/i);
});

// @spec DEPLOY-IMG-015
test("compose-smoke.sh fails, naming the entry modules, when the Compose config yields none, and never runs the import check", () => {
  const { r, log } = smoke({ EMPTY_CONFIG: "1" });
  assert.equal(r.status, 1);
  assert.match(r.stdout, /FAIL .*entry modules/i);
  assert.ok(!log.some((l) => l.includes("--input-type=module")), "the check is not run with no entry");
});

// @spec DEPLOY-IMG-011, DEPLOY-IMG-013, DEPLOY-IMG-002
test("compose-smoke.sh checks a built image for the development-only packages typescript, vite and three, for src, tsconfig, declaration and tsbuildinfo files outside node_modules, and for the entry module every service's package.json names", () => {
  const { r, log } = smoke();
  assert.equal(r.status, 0, r.stdout + r.stderr);
  const sentinel = log.find((l) => /^compose run .*typescript/.test(l));
  assert.ok(sentinel, `a check of the virtual store ran: ${log.join(" | ")}`);
  assert.match(sentinel!, /node_modules\/\.pnpm/);
  for (const w of ["typescript", "vite", "three"]) assert.match(sentinel!, new RegExp(w));
  const files = log.find((l) => /^compose run .*tsbuildinfo/.test(l));
  assert.ok(files, "a check of the files outside node_modules ran");
  for (const w of ["src", "tsconfig", "\\.d\\.ts"]) assert.match(files!, new RegExp(w));
  assert.ok(log.some((l) => /readdirSync\("\/app\/services"\)/.test(l)) && log.some((l) => /if \(main && !fs\.existsSync/.test(l)), "every service directory holds the entry module its package.json names");
  assert.equal(smoke({ SENTINEL_EXIT: "1" }).r.status, 1, "a development package in the image fails the smoke");
});

// @spec DEPLOY-CI-002
test("compose-smoke.sh runs down -v on exit when the run fails too, so a failed smoke leaves no containers or volumes", () => {
  const { r, log } = smoke({ TOOLS_STATE: "running unhealthy restarts=0" });
  assert.notEqual(r.status, 0);
  assert.equal(log.at(-1), "compose down -v", log.join(" | "));
});

// @spec DEPLOY-NET-004
test("compose-smoke.sh starts tools after the named services are healthy, waits for it to be healthy, then resolves redis (must succeed) and salience (must fail) with dns.lookup through docker compose exec", () => {
  const { r, log } = smoke();
  assert.equal(r.status, 0, r.stdout + r.stderr);
  const at = (needle: RegExp) => log.findIndex((l) => needle.test(l));
  const upDefault = at(/^compose up -d --build redis salience affect avatar/);
  const upTools = at(/^compose up -d\b.*\btools\b/);
  const psTools = at(/^compose ps -aq tools/);
  const inspectTools = at(/^inspect .*cid-tools/);
  const execRedis = at(/^compose exec -T tools node -e .*dns\.lookup.*\bredis\b|^compose exec -T tools node -e .*\bredis\b.*dns\.lookup/);
  const execSalience = at(/^compose exec -T tools node -e .*\bsalience\b/);
  const inspectLast = log.map((l, i) => (/^inspect .*cid-(salience|affect|avatar)/.test(l) ? i : -1)).reduce((a, b) => Math.max(a, b), -1);
  for (const [name, i] of Object.entries({ upDefault, upTools, psTools, inspectTools, execRedis, execSalience })) assert.ok(i >= 0, `${name} ran: ${log.join(" | ")}`);
  assert.ok(upDefault < inspectLast && inspectLast < upTools, "tools starts after the named services are healthy");
  assert.ok(upTools < inspectTools && inspectTools < execRedis, "and the lookups wait for tools to be healthy");
  assert.ok(log.some((l) => /dns\.lookup/.test(l)), "the script calls dns.lookup");
  assert.match(r.stdout, /ok\s+tools/);
});

// @spec DEPLOY-NET-004
test("compose-smoke.sh fails the run when salience resolves from tools, when redis does not, and when tools is not healthy", () => {
  const leaky = smoke({ SALIENCE_EXIT: "0" });
  assert.notEqual(leaky.r.status, 0, "a salience that resolves means tools shares a network with it");
  assert.match(leaky.r.stdout + leaky.r.stderr, /salience/);
  const cut = smoke({ REDIS_EXIT: "1" });
  assert.notEqual(cut.r.status, 0, "a redis that does not resolve means tools cannot reach the bus");
  const sick = smoke({ TOOLS_STATE: "running unhealthy restarts=0" });
  assert.notEqual(sick.r.status, 0);
  assert.ok(!sick.log.some((l) => l.startsWith("compose exec")), "no lookup runs against an unhealthy tools");
  const restarted = smoke({ TOOLS_STATE: "running healthy restarts=2" });
  assert.notEqual(restarted.r.status, 0, "a restart of tools fails the run");
});

/** Every file under `dir` (relative to the repository root), recursively, skipping dependencies and build output. */
function filesUnder(dir: string): string[] {
  const out: string[] = [];
  const walk = (rel: string) => {
    for (const e of readdirSync(root(rel), { withFileTypes: true })) {
      const p = `${rel}/${e.name}`;
      if (e.isDirectory()) { if (!["node_modules", "dist", "cache", ".vitepress"].includes(e.name)) walk(p); }
      else out.push(p);
    }
  };
  walk(dir);
  return out;
}

/** In prose: a command that copies, reads, writes or sources a `.env` file, or names its template. */
const DOTENV_USE = /\.env\.example|\bcp\s+\S*\s*\.env\b|>>?\s*\.env\b|<\s*\.env\b|\b(?:source|grep|sed|cat|awk)\b[^\n]*\s\.env\b|^\s*\.\s+\.env\b|env_file|COHOST_ENV_FILE/m;
/** In code (a script, a workflow, a task, a fenced block of a doc): any path ending in `.env`, or an env-file option. */
const DOTENV_CODE = /(^|[\s"'`/=$}(<>])\.env\b|--env-file|env_file|COHOST_ENV_FILE/;
/** A whole-line comment of a script, a TOML or YAML file or a JavaScript, TypeScript or Rust source. */
const COMMENT = /^\s*(#|\/\/|\/\*|\*)/;
/** The tracked files that run something: every shell script, the repository's scripts, examples, crates and workflows. */
const codeFile = (f: string): boolean =>
  ["mise.toml", "Dockerfile", "docker-compose.yml", "docker-compose.gpu.yml"].includes(f) ||
  (/\.(sh|bash|mjs|cjs|js|ts|tsx|rs|py|toml|ya?ml)$/.test(f) && (/\.(sh|bash)$/.test(f) || /^(scripts|examples|crates|\.github)\//.test(f) || /^services\/[^/]+\/scripts\//.test(f)));
// The docs check's own refusals name the file they refuse (DOCS-README-003).
const REFUSAL = /DOCS-README-003/;
/** The refusal of a leftover `.env` (control-plane CTRL-STACK-037): an existence test (the shell's `-e`, the Rust crate's `symlink_metadata` of the one path it builds) and its message, which read nothing. */
const LEFTOVER = /-[eL]\s+"?[^"\s]*\.env"?|\/\.env exists|cohost reads no \.env|let path = self\.cwd\.join\("\.env"\);/g;

/** `<file>:<line>` of each use of a `.env` file in `text`: code lines in code files, fenced lines and prose commands in docs. */
function dotenvUses(file: string, text: string): string[] {
  const doc = file.endsWith(".md");
  let fenced = false;
  const out: string[] = [];
  text.split("\n").forEach((line, i) => {
    if (doc && /^\s*(```|~~~)/.test(line)) { fenced = !fenced; return; }
    const bad = doc ? (fenced ? DOTENV_CODE.test(line) : DOTENV_USE.test(line)) : !COMMENT.test(line) && !REFUSAL.test(line) && DOTENV_CODE.test(line.replace(LEFTOVER, ""));
    if (bad) out.push(`${file}:${i + 1}`);
  });
  return out;
}

// @spec DEPLOY-REPO-008
test("the repository holds no .env.example and no .env, and no doc, script, workflow or mise task copies, reads or writes one", () => {
  const tracked = spawnSync("git", ["ls-files"], { cwd: root(""), encoding: "utf8" });
  assert.equal(tracked.status, 0, tracked.stderr);
  const files = tracked.stdout.split("\n").filter(Boolean);
  assert.deepEqual(files.filter((f) => /(^|\/)\.env(\.example)?$/.test(f)), [], "a tracked .env or .env.example");
  assert.equal(existsSync(root(".env.example")), false);
  // The tests of the refusal itself (`test/` of a package, `tests/` of a crate) create a .env to see it refused.
  const code = files.filter((f) => codeFile(f) && !f.includes("/test/") && !f.includes("/tests/") && existsSync(root(f)));
  assert.ok(code.includes("scripts/install.sh") && code.includes("mise.toml") && code.some((f) => f.startsWith("crates/")) && code.some((f) => f.startsWith("examples/")), "the scan sees the scripts, the tasks, the crates and the examples");
  const docs = ["README.md", ...filesUnder("docs").filter((f) => f.endsWith(".md") && !/^docs\/(intent|decisions|arrows|project|plans)\//.test(f))];
  const offenders = [...code, ...docs].flatMap((f) => dotenvUses(f, readFileSync(root(f), "utf8")));
  assert.deepEqual(offenders, []);
});

// @spec DEPLOY-REPO-008
test("the .env scan catches every way a script or a doc's code names one, and passes the environment object and prose that says there is none", () => {
  const sh = (line: string) => dotenvUses("scripts/x.sh", line);
  for (const bad of ["cp .env.example .env", "echo X=1 >> .env", "grep -E '^A=' .env", "[ -f .env ] || cp x .env", "env_file: .env", ". .env",
    'cp "$x" ./.env', 'source "$ROOT/.env"', "docker compose --env-file x up", "[ -e .env ] && source .env", 'x=$(<.env)', 'f="${root}/.env"', "set -a; . ./.env; set +a", "cat .env | head"]) assert.deepEqual(sh(bad), ["scripts/x.sh:1"], bad);
  assert.deepEqual(dotenvUses("crates/a/src/x.rs", 'let p = root.join(".env");'), ["crates/a/src/x.rs:1"]);
  assert.deepEqual(dotenvUses("examples/x.ts", 'readFileSync(join(root, ".env"))'), ["examples/x.ts:1"]);
  for (const fine of ['if [ -e .env ] || [ -L .env ]; then echo "$(pwd)/.env exists: cohost reads no .env and Compose would apply it; delete it" >&2; exit 1; fi', 'if [[ -e "$ROOT/.env" || -L "$ROOT/.env" ]]; then', "process.env.PATH", "const e = import.meta.env;", "# a comment about .env", "// cohost reads no .env", "x = foo.env.bar"]) assert.deepEqual(sh(fine), [], fine);
  assert.deepEqual(dotenvUses("docs/x.md", "Text.\n\n```bash\nsource .env\n```\n"), ["docs/x.md:4"], "a fenced command");
  assert.deepEqual(dotenvUses("docs/x.md", "cohost reads no `.env` file.\n\n```bash\nmise run app\n```\n"), [], "prose that says there is none");
  assert.deepEqual(dotenvUses("docs/x.md", "Run `cp .env.example .env`.\n"), ["docs/x.md:1"], "a command in prose");
});

/** The `compose-smoke` job's steps that matter to the Cargo cache: the index of the one that restores it (`actions/cache` whose path holds `target`) and of the smoke. */
function smokeCacheOrder(workflow: string): { cache: number; smoke: number; paths: string } {
  const steps = (parse(workflow) as { jobs: { smoke: { steps: Array<{ uses?: string; run?: string; with?: { path?: string } }> } } }).jobs.smoke.steps;
  const cache = steps.findIndex((s) => (s.uses ?? "").startsWith("actions/cache@") && /(^|\s)target(\s|$)/.test(s.with?.path ?? ""));
  const smoke = steps.findIndex((s) => s.run?.trim() === "mise run smoke");
  return { cache, smoke, paths: steps[cache]?.with?.path ?? "" };
}

// @spec DEPLOY-CI-018
test("the compose-smoke workflow restores the Cargo cache before it runs mise run smoke, whose projection step builds the addons on the runner", () => {
  const { cache, smoke, paths } = smokeCacheOrder(readFileSync(root(".github/workflows/compose-smoke.yml"), "utf8"));
  assert.ok(smoke >= 0, "a `mise run smoke` step");
  assert.ok(cache >= 0, "an actions/cache step whose path holds target");
  assert.ok(cache < smoke, `the Cargo cache step (${cache}) comes before the smoke step (${smoke})`);
  for (const p of ["~/.local/share/mise/cargo/registry/index", "~/.local/share/mise/cargo/registry/cache", "~/.local/share/mise/cargo/git/db"]) assert.ok(paths.includes(p), `the cache holds ${p}`);
  // The smoke task depends on build:native (its projection step imports @cohost/store), so the cache is not an arbitrary step: the
  // dependency is what the order serves.
  const toml = readFileSync(root("mise.toml"), "utf8");
  assert.match(toml, /\[tasks\.smoke\][^[]*depends = \[[^\]]*"build:native"/);
  // The check itself fails on the other order.
  const swapped = "jobs:\n  smoke:\n    steps:\n      - run: mise run smoke\n      - uses: actions/cache@v6.1.0\n        with:\n          path: |\n            target\n";
  const bad = smokeCacheOrder(swapped);
  assert.ok(bad.cache > bad.smoke, "the checker sees the cache after the smoke in the swapped text");
});

/**
 * The comment lines of a Compose file that give the reader a command: `mise run ` followed by a task, or a
 * `docker compose ` command line (the program's name with a subcommand or a flag after it). `file:line` each.
 */
function commandComments(file: string, text: string): string[] {
  const out: string[] = [];
  text.split("\n").forEach((line, i) => {
    const at = line.indexOf("#");
    if (at < 0) return;
    // A whole-line comment, or one after a value: a `#` inside a quoted value is not a comment, and no value of these files holds " #".
    const comment = line.slice(0, at).trim() === "" || /\s$/.test(line.slice(0, at)) ? line.slice(at) : "";
    const task = /mise run (?:-\S+ )*[A-Za-z0-9:_-]+/.test(comment);
    if (task || /docker compose\s+-{0,2}[a-z]/.test(comment)) out.push(`${file}:${i + 1}`);
  });
  return out;
}

// @spec DEPLOY-COMPOSE-041
test("the Compose files' comments name the app as what runs Compose and give no command for a person to run", () => {
  for (const file of ["docker-compose.yml", "docker-compose.gpu.yml"]) {
    const text = readFileSync(root(file), "utf8");
    assert.deepEqual(commandComments(file, text), [], "a comment that names a mise task or a docker compose command line");
    assert.match(text, /^#.*The cohost app[^\n]* runs? /m, `${file} names the app as what runs Compose`);
    assert.doesNotMatch(text, /cohostctl/, file);
  }
  // The check itself, by file and line.
  const sample = [
    "# The cohost app runs Compose (`mise run app` in a checkout).",
    "#   mise run cohostctl -- compose up -d",
    "services:",
    "  redis:  # for `mise run dev` outside docker",
    "    image: redis  # see `docker compose logs`",
    "    # the `docker compose` process gets the preset",
    "    # docker compose --profile ears up -d",
    '    command: ["sh", "-c", "docker compose up"]',
  ].join("\n");
  assert.deepEqual(commandComments("x.yml", sample), ["x.yml:1", "x.yml:2", "x.yml:4", "x.yml:5", "x.yml:7"]);
});
