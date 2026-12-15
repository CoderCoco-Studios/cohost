#!/usr/bin/env node
// The release's steps (deployment "Release"; DEPLOY-REL-002 to DEPLOY-REL-020), each a `mise run release:<step>` task that the release
// workflow runs in order and a developer can run the same way. Run from the repository root.
//
// Cutting (the workflow's `cut` and `replay` jobs):
//   plan         resolves the changelog range, writes build/release/changelog.md and changelog.json with git-cliff under cliff.toml, and
//                writes the release's tag (git-cliff's next version, or COHOST_RELEASE_REPLAY_TAG) to GITHUB_OUTPUT
//   notes        writes build/release/notes.md: the summary in build/release/summary.md, or a placeholder, over the folded changelog
//   bump         writes the version of COHOST_RELEASE_TAG to every file that states the workspace version
//   tag          commits the bump as the release App's bot and pushes it to main, then creates and pushes the tag, unless origin has it
//   replay       replaces the body of COHOST_RELEASE_REPLAY_TAG's GitHub Release with build/release/notes.md
//
// Building (the `release` and `dry-run` jobs):
//   version      fails unless COHOST_RELEASE_TAG is `v` followed by the root package.json's version
//   images       builds one linux/amd64 image per application build of docker-compose.yml, tagged
//                ghcr.io/codercoco-studios/cohost-<build>:<version>, pushes each unless COHOST_RELEASE_PUSH is 0, and writes
//                build/release/digests.json (placeholder digests when nothing is pushed)
//   check-pull   fetches the manifest of every pushed image with a new, empty Docker configuration, so no credential is presented
//   prune        removes the build cache and every local image, freeing the runner's disk for the AppImage build
//   compose      writes build/release/docker-compose.yml with every application image pinned by version and digest
//
// Publishing an edge build (the edge workflow; deployment "Edge builds", DEPLOY-EDGE-006): the workflow bumps the checkout to the edge version
// `<next>-edge.<n>` (never committed) and runs the building steps above, then:
//   edge-publish replaces the GitHub prerelease tagged `edge` with one at GITHUB_SHA carrying build/app/cohost-<version>-x86_64.AppImage
//                as cohost-edge-x86_64.AppImage
//
// The engines built under docker/ (tts-pocket, stt-nemotron, stt-kyutai) are not application builds and are never built or pushed here.
// Usage: node scripts/release.mjs <plan | notes | bump | tag | replay | version | images | check-pull | compose | prune | edge-publish>
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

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

/**
 * The version cohost is built at: the root package.json's (DEPLOY-REPO-009 holds every other version equal to it), an exact x.y.z, or an
 * edge version x.y.z-edge.<n> in an edge build's checkout (DEPLOY-EDGE-002).
 */
const version = () => {
  const v = JSON.parse(readFileSync("package.json", "utf8")).version;
  if (typeof v !== "string" || !/^\d+\.\d+\.\d+(?:-edge\.[1-9]\d*)?$/.test(v)) fail(`package.json's version ${JSON.stringify(v)} is not an exact x.y.z or an edge version x.y.z-edge.<n>`);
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
  const tag = process.env.COHOST_RELEASE_TAG ?? "";
  const want = `v${version()}`;
  if (tag !== want) fail(`the tag ${tag || "(none: COHOST_RELEASE_TAG is unset)"} is not ${want}, the version package.json states`);
  // @spec DEPLOY-EDGE-007
  if (!TAG.test(tag)) fail(`the tag ${tag} names an edge version, which is never released`);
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


// ------------------------------------------------------------------------------------------------------------------------- cutting

const CHANGELOG = "build/release/changelog.md";
const CONTEXT = "build/release/changelog.json";
const SUMMARY = "build/release/summary.md";
const NOTES = "build/release/notes.md";
const GIT_CLIFF = join(dirname(fileURLToPath(import.meta.url)), "../node_modules/.bin/git-cliff");
const TAG = /^v(\d+\.\d+\.\d+)$/;
/** A release tag, or an edge version's (DEPLOY-EDGE-002), which only `bump` takes. */
const BUMP_TAG = /^v(\d+\.\d+\.\d+(?:-edge\.[1-9]\d*)?)$/;

/** Runs a command, returning its trimmed stdout, or undefined when it fails and `failure` is not given; with `failure`, fails naming it. */
const sh = (cmd, args, failure) => {
  const r = spawnSync(cmd, args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
  if (r.status !== 0) return failure ? fail(`${failure} (${cmd} ${args.join(" ")}: ${r.error?.message ?? `status ${r.status}`})`) : undefined;
  return r.stdout.trim();
};
const commitOf = (ref) => sh("git", ["rev-parse", "--verify", "--quiet", `${ref}^{commit}`], `${ref} does not resolve to a commit`);
const releaseTag = () => {
  const tag = process.env.COHOST_RELEASE_TAG ?? "";
  if (!TAG.test(tag)) fail(`COHOST_RELEASE_TAG ${JSON.stringify(tag)} is not v followed by an exact x.y.z`);
  return tag;
};

// @spec DEPLOY-REL-013
function plan() {
  const replay = process.env.COHOST_RELEASE_REPLAY_TAG ?? "";
  if (process.env.COHOST_RELEASE_REPLAY === "true" && !replay) fail("replay is set but no tag is given: replay rewrites the notes of an existing tag");
  const bump = process.env.COHOST_RELEASE_BUMP ?? "";
  // git-cliff's range parser takes commits, not symbolic refs, so both ends are resolved here.
  const to = commitOf(replay || "main");
  // An edge version's tag is never the last release (DEPLOY-EDGE-007).
  const described = spawnSync("git", ["describe", "--tags", "--abbrev=0", "--match", "v*", "--exclude", "*-edge.*", `${to}^`], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
  const fromRef = process.env.COHOST_RELEASE_FROM || (described.status === 0 ? described.stdout.trim() : "");
  // `A..B` excludes A, so with no earlier tag the range is `to` alone: everything reachable from it, the first commit included.
  const range = fromRef ? `${commitOf(fromRef)}..${to}` : to;
  const cliff = (...extra) => sh(GIT_CLIFF, ["--config", "cliff.toml", range, ...extra], `git-cliff failed over ${range}`);
  mkdirSync("build/release", { recursive: true });
  // git-cliff writes the changelog and its context itself: over a long history they are megabytes, more than a pipe's buffer here holds.
  cliff("--output", CHANGELOG);
  cliff("--context", "--output", CONTEXT);
  let tag = replay;
  if (!replay) {
    if (bump && !["auto", "major", "minor", "patch"].includes(bump)) fail(`COHOST_RELEASE_BUMP ${JSON.stringify(bump)} is not auto, major, minor or patch`);
    tag = cliff(...(bump && bump !== "auto" ? ["--bump", bump] : []), "--bumped-version").split("\n").at(-1) ?? "";
  }
  if (!TAG.test(tag)) fail(`the release's tag ${JSON.stringify(tag)} is not v followed by an exact x.y.z`);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `tag=${tag}\n`);
  console.log(`release: ${tag} over ${fromRef ? `${fromRef}..` : "the whole history to "}${replay || "main"}; wrote ${CHANGELOG} and ${CONTEXT}`);
}

// @spec DEPLOY-REL-016
function notes() {
  const summary = existsSync(SUMMARY) ? readFileSync(SUMMARY, "utf8").trim() : "";
  if (!summary) console.error("release: no summary, so the notes carry a placeholder above the changelog");
  let changelog;
  try {
    changelog = readFileSync(CHANGELOG, "utf8").replace(/^\s*\n/, "").trimEnd();
  } catch (e) {
    fail(`${CHANGELOG} cannot be read: ${e.message}; run release:plan first`);
  }
  const body = [summary || "_AI summary unavailable._", "", "<details>", "<summary>Full changelog</summary>", "", changelog, "</details>", ""];
  writeFileSync(NOTES, body.join("\n"));
  console.log(`release: wrote ${NOTES}`);
}

/** The files that state the workspace version, each with a function that returns its text at version `v`. */
function versionFiles(v) {
  const json = (text) => text.replace(/^( {2}"version": )"[^"]*"/m, `$1"${v}"`);
  const section = (name) => (text) =>
    text.replace(new RegExp(`(^\\[${name.replace(/\./g, "\\.")}\\]\\n(?:(?!\\[).*\\n)*?version = )"[^"]*"`, "m"), `$1"${v}"`);
  // A lockfile package with no `source` is one of the workspace's own crates.
  const lock = (text) =>
    text.split(/(?=^\[\[package\]\]$)/m).map((block) => (/^source = /m.test(block) ? block : block.replace(/^(version = )"[^"]*"/m, `$1"${v}"`))).join("");
  const workspaces = ["packages", "services"].flatMap((d) =>
    existsSync(d) ? readdirSync(d).map((p) => join(d, p, "package.json")).filter((f) => existsSync(f)) : []);
  const examples = existsSync("examples/Cargo.toml")
    ? [...(/^members = \[([^\]]*)\]/m.exec(readFileSync("examples/Cargo.toml", "utf8"))?.[1] ?? "").matchAll(/"([^"]+)"/g)].map((m) => join("examples", m[1], "Cargo.toml"))
    : [];
  return [
    ["package.json", json], ...workspaces.map((f) => [f, json]),
    ["Cargo.toml", section("workspace.package")], ...examples.map((f) => [f, section("package")]),
    ["Cargo.lock", lock], ["examples/Cargo.lock", lock],
  ].filter(([f]) => existsSync(f));
}

// @spec DEPLOY-REL-017, DEPLOY-EDGE-002
function bump() {
  const tag = process.env.COHOST_RELEASE_TAG ?? "";
  const v = BUMP_TAG.exec(tag)?.[1];
  if (!v) fail(`COHOST_RELEASE_TAG ${JSON.stringify(tag)} is neither v followed by an exact x.y.z nor such a tag followed by -edge.<n>`);
  const changed = [];
  for (const [file, set] of versionFiles(v)) {
    const before = readFileSync(file, "utf8");
    const after = set(before);
    if (after !== before) {
      writeFileSync(file, after);
      changed.push(file);
    }
  }
  console.log(changed.length ? `release: set ${v} in ${changed.join(", ")}` : `release: every file already states ${v}`);
}

/** A GitHub API request; a path is under GITHUB_API_URL, a full URL (an upload) is taken as it is. Any status but `allowed` fails the step. */
const request = async (path, init = {}, allowed = []) => {
  const token = process.env.COHOST_RELEASE_TOKEN || process.env.GITHUB_TOKEN;
  const url = /^https?:/.test(path) ? path : `${process.env.GITHUB_API_URL || "https://api.github.com"}${path}`;
  const res = await fetch(url, {
    ...init,
    headers: { accept: "application/vnd.github+json", "x-github-api-version": "2022-11-28", ...(token ? { authorization: `Bearer ${token}` } : {}), ...init.headers },
  });
  if (!res.ok && !allowed.includes(res.status)) fail(`GitHub API ${init.method ?? "GET"} ${path} answered ${res.status}`);
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
};
const api = async (path, init = {}) => (await request(path, init)).json;

// @spec DEPLOY-REL-018
async function tag() {
  const name = releaseTag();
  const token = process.env.COHOST_RELEASE_TOKEN ?? "";
  // The token goes to each push on its command line, never into .git/config, where the summary step's tools could read it.
  const auth = token ? ["-c", `http.https://github.com/.extraheader=AUTHORIZATION: basic ${Buffer.from(`x-access-token:${token}`).toString("base64")}`] : [];
  // Only the version files are committed: the summary step could have written to any other file of the checkout.
  sh("git", ["add", "--", ...versionFiles(TAG.exec(name)[1]).map(([f]) => f)], "staging the version files failed");
  const dirty = spawnSync("git", ["diff", "--cached", "--quiet"]).status !== 0;
  const tagged = spawnSync("git", [...auth, "ls-remote", "--exit-code", "--tags", "origin", `refs/tags/${name}`], { stdio: "ignore" }).status === 0;
  if (!dirty && tagged) return console.log(`release: nothing to commit and origin already has ${name}`);
  const slug = process.env.COHOST_RELEASE_APP_SLUG ?? "";
  if (!slug) fail("COHOST_RELEASE_APP_SLUG is unset: the release commit and tag are made as the release App's bot");
  const { id } = await api(`/users/${encodeURIComponent(`${slug}[bot]`)}`);
  const who = ["-c", `user.name=${slug}[bot]`, "-c", `user.email=${id}+${slug}[bot]@users.noreply.github.com`];
  if (dirty) {
    sh("git", [...who, "commit", "--quiet", "-m", `chore(release): ${name}`], "committing the version bump failed");
    sh("git", [...auth, "push", "origin", "HEAD:refs/heads/main"], "pushing the version bump to main failed");
    console.log(`release: pushed chore(release): ${name} to main`);
  } else {
    console.log("release: every file already states the version; no commit");
  }
  if (tagged) return console.log(`release: origin already has ${name}`);
  sh("git", [...who, "tag", "--annotate", name, "-m", name], `creating the tag ${name} failed`);
  sh("git", [...auth, "push", "origin", `refs/tags/${name}`], `pushing the tag ${name} failed`);
  console.log(`release: pushed the tag ${name}`);
}

// @spec DEPLOY-REL-020
async function replay() {
  const name = process.env.COHOST_RELEASE_REPLAY_TAG ?? "";
  const repo = process.env.GITHUB_REPOSITORY ?? "";
  if (!name || !repo) fail("COHOST_RELEASE_REPLAY_TAG and GITHUB_REPOSITORY must both be set");
  let body;
  try {
    body = readFileSync(NOTES, "utf8");
  } catch (e) {
    fail(`${NOTES} cannot be read: ${e.message}; run release:notes first`);
  }
  // A draft has no public tag URL, so the release is found in the list, which holds drafts too.
  let release;
  for (let page = 1; !release; page++) {
    const list = await api(`/repos/${repo}/releases?per_page=100&page=${page}`);
    if (list.length === 0) fail(`no GitHub Release has the tag ${name}; replay only rewrites an existing release's notes`);
    release = list.find((r) => r.tag_name === name);
  }
  await api(`/repos/${repo}/releases/${release.id}`, { method: "PATCH", body: JSON.stringify({ body }), headers: { "content-type": "application/json" } });
  console.log(`release: replaced the notes of ${name}`);
}

// @spec DEPLOY-EDGE-006
async function edgePublish() {
  const v = version();
  const repo = process.env.GITHUB_REPOSITORY ?? "";
  const sha = process.env.GITHUB_SHA ?? "";
  if (!repo || !sha) fail("GITHUB_REPOSITORY and GITHUB_SHA must both be set");
  const image = `build/app/cohost-${v}-x86_64.AppImage`;
  if (!existsSync(image)) fail(`${image} does not exist; run app:bundle first. The published edge build is left as it is`);
  const old = await request(`/repos/${repo}/releases/tags/edge`, {}, [404]);
  if (old.status !== 404) {
    await request(`/repos/${repo}/releases/${old.json.id}`, { method: "DELETE" });
    console.log("release: deleted the previous edge release");
  }
  if ((await request(`/repos/${repo}/git/refs/tags/edge`, { method: "DELETE" }, [404, 422])).status < 300) console.log("release: deleted the tag edge");
  const body = [`The edge build of \`main\` at ${sha}, version \`${v}\`.`, "", "Not a release: run it from a checkout with `mise run app:edge`.", ""].join("\n");
  const created = await api(`/repos/${repo}/releases`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ tag_name: "edge", target_commitish: sha, name: `Edge build ${v}`, body, prerelease: true, make_latest: "false" }),
  });
  const upload = `${created.upload_url.replace(/\{[^}]*\}$/, "")}?name=cohost-edge-x86_64.AppImage`;
  await api(upload, { method: "POST", headers: { "content-type": "application/octet-stream" }, body: readFileSync(image) });
  console.log(`release: published the edge build ${v} at ${sha}`);
}

const steps = { plan, notes, bump, tag, replay, version: checkVersion, images, "check-pull": checkPull, compose, prune, "edge-publish": edgePublish };
const step = steps[process.argv[2] ?? ""];
if (!step || process.argv.length > 3) fail(`usage: release.mjs <${Object.keys(steps).join(" | ")}>`);
await step();
