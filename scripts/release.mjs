#!/usr/bin/env node
// The release's steps (deployment "Release"; DEPLOY-REL-002 to DEPLOY-REL-007), each a `mise run release:<step>` task that the release
// workflow runs in order and a developer can run the same way. Run from the repository root.
//
//   version      fails unless GITHUB_REF_NAME is `v` followed by the root package.json's version
//   images       builds one linux/amd64 image per application build of docker-compose.yml, tagged
//                ghcr.io/codercoco-studios/cohost-<build>:<version>, pushes each unless COHOST_RELEASE_PUSH is 0, and writes
//                build/release/digests.json (placeholder digests when nothing is pushed)
//   check-pull   fetches the manifest of every pushed image with a new, empty Docker configuration, so no credential is presented
//   prune        removes the build cache and every local image, freeing the runner's disk for the AppImage build
//   compose      writes build/release/docker-compose.yml with every application image pinned by version and digest
//
// The engines built under docker/ (tts-pocket, stt-nemotron, stt-kyutai) are not application builds and are never built or pushed here.
// Usage: node scripts/release.mjs <version | images | check-pull | compose | prune>
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const REGISTRY = "ghcr.io/codercoco-studios";
const DIGESTS = "build/release/digests.json";
const COMPOSE_OUT = "build/release/docker-compose.yml";
const PLACEHOLDER = `sha256:${"0".repeat(64)}`;
/** An application image of the base Compose file, tagged with the app's version through `${COHOST_VERSION}` (with or without a `:?` message). */
const APPLICATION_IMAGE = /ghcr\.io\/codercoco-studios\/cohost-([a-z0-9-]+):\$\{COHOST_VERSION(?::\?[^}]*)?\}/g;

const fail = (message) => {
  console.error(`release: ${message}`);
  process.exit(1);
};

/** The version cohost is released at: the root package.json's (DEPLOY-REPO-009 holds every other version equal to it). */
const version = () => {
  const v = JSON.parse(readFileSync("package.json", "utf8")).version;
  if (typeof v !== "string" || !/^\d+\.\d+\.\d+$/.test(v)) fail(`package.json's version ${JSON.stringify(v)} is not an exact x.y.z`);
  return v;
};

/** The application builds the base Compose file names, each once, sorted. */
const builds = () => {
  const names = [...readFileSync("docker-compose.yml", "utf8").matchAll(APPLICATION_IMAGE)].map((m) => m[1]);
  if (names.length === 0) fail("docker-compose.yml names no application image");
  return [...new Set(names)].toSorted();
};

const docker = (args, env = process.env) => spawnSync("docker", args, { stdio: ["ignore", "inherit", "inherit"], env });

// @spec DEPLOY-REL-002
function checkVersion() {
  const tag = process.env.GITHUB_REF_NAME ?? "";
  const want = `v${version()}`;
  if (tag !== want) fail(`the tag ${tag || "(none: GITHUB_REF_NAME is unset)"} is not ${want}, the version package.json states`);
  console.log(`release: tag ${tag} matches package.json`);
}

// @spec DEPLOY-REL-003, DEPLOY-REL-004, DEPLOY-REL-005
function images() {
  const v = version();
  const push = process.env.COHOST_RELEASE_PUSH !== "0";
  const scratch = mkdtempSync(join(tmpdir(), "cohost-release-"));
  const digests = {};
  for (const build of builds()) {
    const ref = `${REGISTRY}/cohost-${build}:${v}`;
    const metadata = join(scratch, `${build}.json`);
    const args = ["buildx", "build", "--platform", "linux/amd64", "--file", "Dockerfile", "--build-arg", `SERVICE=${build}`, "--build-arg", `VERSION=${v}`,
      "--tag", ref, "--provenance=false", "--metadata-file", metadata, ...(push ? ["--push"] : []), "."];
    console.log(`release: building ${ref}${push ? " and pushing it" : " (not pushed)"}`);
    const r = docker(args);
    if (r.status !== 0) fail(`${push ? "building or pushing" : "building"} ${ref} failed (${r.error?.message ?? `status ${r.status}`})`);
    if (!push) {
      digests[build] = PLACEHOLDER;
      continue;
    }
    let digest;
    try {
      digest = JSON.parse(readFileSync(metadata, "utf8"))["containerimage.digest"];
    } catch (e) {
      fail(`${ref} was pushed but its digest cannot be read: ${e.message}`);
    }
    if (!/^sha256:[0-9a-f]{64}$/.test(digest ?? "")) fail(`${ref} was pushed but its digest is ${JSON.stringify(digest)}`);
    digests[build] = digest;
  }
  rmSync(scratch, { recursive: true, force: true });
  mkdirSync("build/release", { recursive: true });
  writeFileSync(DIGESTS, `${JSON.stringify(digests, null, 2)}\n`);
  console.log(`release: wrote ${DIGESTS}`);
}

const readDigests = () => {
  try {
    return JSON.parse(readFileSync(DIGESTS, "utf8"));
  } catch (e) {
    return fail(`${DIGESTS} cannot be read: ${e.message}; run release:images first`);
  }
};

// @spec DEPLOY-REL-006
function checkPull() {
  const digests = readDigests();
  const builds = Object.keys(digests).toSorted();
  if (builds.length === 0) fail(`${DIGESTS} names no image`);
  const config = mkdtempSync(join(tmpdir(), "cohost-anonymous-"));
  // Each image is its own GHCR package with its own visibility, so each is checked; the manifest is enough to prove a pull is allowed.
  const refused = [];
  for (const build of builds) {
    const ref = `${REGISTRY}/cohost-${build}:${version()}@${digests[build]}`;
    const r = docker(["--config", config, "manifest", "inspect", ref], { ...process.env, DOCKER_CONFIG: config });
    if (r.status !== 0) refused.push(ref);
  }
  rmSync(config, { recursive: true, force: true });
  if (refused.length > 0) fail(`these images cannot be pulled with no credential, so a user's Launch could not pull them: ${refused.join(", ")}`);
  console.log(`release: all ${builds.length} images pull with no credential`);
}

// @spec DEPLOY-REL-011
function prune() {
  for (const args of [["buildx", "prune", "--all", "--force"], ["image", "prune", "--all", "--force"]]) {
    const r = docker(args);
    if (r.status !== 0) fail(`docker ${args.join(" ")} failed (${r.error?.message ?? `status ${r.status}`})`);
  }
}

// @spec DEPLOY-REL-007
function compose() {
  const v = version();
  const digests = readDigests();
  const text = readFileSync("docker-compose.yml", "utf8");
  const missing = builds().filter((b) => !/^sha256:[0-9a-f]{64}$/.test(digests[b] ?? ""));
  if (missing.length > 0) fail(`${DIGESTS} has no digest for ${missing.join(", ")}`);
  const out = text.replace(APPLICATION_IMAGE, (_, build) => `${REGISTRY}/cohost-${build}:${v}@${digests[build]}`);
  const left = [...out.matchAll(/ghcr\.io\/codercoco-studios\/cohost-([a-z0-9-]+):[^\s"']*\$\{COHOST_VERSION/g)].map((m) => m[1]);
  if (left.length > 0) fail(`the written Compose file still names ${[...new Set(left)].join(", ")} through \${COHOST_VERSION}`);
  mkdirSync("build/release", { recursive: true });
  writeFileSync(COMPOSE_OUT, out);
  console.log(`release: wrote ${COMPOSE_OUT}`);
}

const steps = { version: checkVersion, images, "check-pull": checkPull, compose, prune };
const step = steps[process.argv[2] ?? ""];
if (!step || process.argv.length > 3) fail(`usage: release.mjs <${Object.keys(steps).join(" | ")}>`);
step();
