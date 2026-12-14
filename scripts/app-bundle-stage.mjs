#!/usr/bin/env node
// Stages the installed app's resources into build/app/resources/ under the working directory, the repository root (`mise run app:bundle`
// runs it there after building the UI and the docs site): the UI bundle as ui/, the docs site as docs/, the committed config/*.example.*
// files as seed/, the Compose file `COHOST_BUNDLE_COMPOSE` names (default build/release/docker-compose.yml, the release's) as
// compose/docker-compose.yml with the GPU overlay beside it, and the container files of the locally built engine images under docker/.
// The development overlay docker-compose.build.yml is never staged. A missing source fails the run, naming it, and leaves no staged folder.
// `--version` prints the workspace version (Cargo.toml's [workspace.package]) instead, which names the AppImage.
// Usage: node scripts/app-bundle-stage.mjs [--version]   @spec DESK-BLD-023
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const root = process.cwd();
const fail = (message) => { console.error(`app:bundle: ${message}`); process.exit(1); };

/** The workspace version, which every crate inherits and the AppImage's name carries. */
function workspaceVersion() {
  const cargo = readFileSync(join(root, "Cargo.toml"), "utf8");
  const section = /^\[workspace\.package\]\s*$([\s\S]*?)(?=^\[|(?![\s\S]))/m.exec(cargo)?.[1] ?? "";
  const version = /^version\s*=\s*"([^"]+)"\s*$/m.exec(section)?.[1];
  if (!version) fail("Cargo.toml names no [workspace.package] version");
  return version;
}

if (process.argv[2] === "--version") {
  console.log(workspaceVersion());
  process.exit(0);
}
if (process.argv.length > 2) fail(`unexpected argument ${process.argv[2]}; usage: app-bundle-stage.mjs [--version]`);

const compose = process.env.COHOST_BUNDLE_COMPOSE || "build/release/docker-compose.yml";
const seeds = existsSync(join(root, "config"))
  ? readdirSync(join(root, "config")).filter((f) => /\.example\./.test(f)).toSorted().map((f) => [`config/${f}`, `seed/${f}`])
  : [];

/** What is staged, as [source under the root, target under resources/]; a source that is a directory is copied whole. */
const STAGED = [
  ["services/dashboard/dist-ui", "ui"],
  ["docs/.vitepress/dist", "docs"],
  ...seeds,
  [compose, "compose/docker-compose.yml"],
  ["docker-compose.gpu.yml", "compose/docker-compose.gpu.yml"],
  ["docker/tts-pocket/entrypoint.sh", "docker/tts-pocket/entrypoint.sh"],
  ["docker/stt-nemotron", "docker/stt-nemotron"],
  ["docker/stt-kyutai", "docker/stt-kyutai"],
];

/** Files the built UI and docs must hold, so a build that wrote nothing is caught here and not at the app's start. */
const REQUIRED = ["services/dashboard/dist-ui/index.html", "docs/.vitepress/dist/index.html"];

const out = join(root, "build/app/resources");
rmSync(out, { recursive: true, force: true });
const absent = (p) => !existsSync(resolve(root, p));
const missing = STAGED.map(([from]) => from).filter(absent);
missing.push(...REQUIRED.filter((p) => absent(p) && !missing.some((m) => p.startsWith(`${m}/`))));
if (seeds.length === 0) missing.push("config/*.example.*");
if (missing.length > 0) fail(`missing ${missing.join(", ")}`);

for (const [from, to] of STAGED) {
  const src = resolve(root, from);
  const dest = join(out, to);
  mkdirSync(dirname(dest), { recursive: true });
  // Links are followed, so the bundle holds files; the development overlay never travels, whatever folder it would sit in.
  cpSync(src, dest, { recursive: statSync(src).isDirectory(), dereference: true, filter: (p) => !p.endsWith("docker-compose.build.yml") });
}
console.log(`app:bundle: staged ${STAGED.length} resources in build/app/resources (compose from ${compose})`);
