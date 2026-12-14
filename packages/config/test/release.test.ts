// The release (deployment "Release"; DEPLOY-REL-001 to DEPLOY-REL-010): scripts/release.mjs behind the `release:*` tasks, run here over
// temporary copies of the repository's package.json and Compose file with a fake `docker` first on PATH, and .github/workflows/release.yml,
// read as text. No image is built and nothing is pushed.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readRepo, repoRoot, task } from "./helpers/mise.js";

const SCRIPT = join(repoRoot, "scripts/release.mjs");
const VERSION = (JSON.parse(readRepo("package.json")) as { version: string }).version;
const BUILDS = ["affect", "avatar", "chat", "connector-discord", "cortex", "ears", "eyes", "memory", "mouth", "salience", "tools", "voice"];
const digestOf = (build: string): string => `sha256:${build.length.toString(16).padStart(2, "0").repeat(32)}`;
const ZERO = `sha256:${"0".repeat(64)}`;

/**
 * A fake `docker` that logs each call (its arguments and DOCKER_CONFIG) and, for `buildx build`, writes the metadata file buildx writes,
 * with a digest made from the build name; it fails a call whose arguments contain FAKE_DOCKER_FAIL.
 */
function fakeDocker(): { bin: string; log: string } {
  const bin = mkdtempSync(join(tmpdir(), "cohost-release-bin-"));
  const log = join(bin, "calls.log");
  writeFileSync(join(bin, "docker"), `#!/usr/bin/env node
const fs = require("node:fs");
const args = process.argv.slice(2);
fs.appendFileSync(${JSON.stringify(log)}, JSON.stringify({ args, config: process.env.DOCKER_CONFIG ?? null, configFiles: process.env.DOCKER_CONFIG ? fs.readdirSync(process.env.DOCKER_CONFIG) : null }) + "\\n");
if (process.env.FAKE_DOCKER_FAIL && args.join(" ").includes(process.env.FAKE_DOCKER_FAIL)) process.exit(7);
const at = args.indexOf("--metadata-file");
if (at >= 0) {
  const build = args.find((a) => a.startsWith("SERVICE=")).slice(8);
  fs.writeFileSync(args[at + 1], JSON.stringify({ "containerimage.digest": "sha256:" + build.length.toString(16).padStart(2, "0").repeat(32) }));
}
`);
  chmodSync(join(bin, "docker"), 0o755);
  return { bin, log };
}

/** A working directory holding the repository's package.json and Compose file. */
function workdir(): string {
  const dir = mkdtempSync(join(tmpdir(), "cohost-release-"));
  for (const f of ["package.json", "docker-compose.yml"]) cpSync(join(repoRoot, f), join(dir, f));
  return dir;
}

function run(dir: string, step: string, env: Record<string, string> = {}, docker = fakeDocker()) {
  const r = spawnSync(process.execPath, [SCRIPT, step], { cwd: dir, encoding: "utf8", env: { ...process.env, PATH: `${docker.bin}:${process.env.PATH}`, GITHUB_REF_NAME: "", COHOST_RELEASE_PUSH: "", FAKE_DOCKER_FAIL: "", ...env } });
  const calls = existsSync(docker.log) ? readFileSync(docker.log, "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l) as { args: string[]; config: string | null; configFiles: string[] | null }) : [];
  return { ...r, calls };
}
const digests = (dir: string): Record<string, string> => JSON.parse(readFileSync(join(dir, "build/release/digests.json"), "utf8")) as Record<string, string>;

// @spec DEPLOY-REL-002
test("release:version passes for the tag of package.json's version and otherwise fails naming both", () => {
  const dir = workdir();
  assert.equal(run(dir, "version", { GITHUB_REF_NAME: `v${VERSION}` }).status, 0);
  for (const tag of [VERSION, "v9.9.9", `v${VERSION}-rc.1`, ""]) {
    const r = run(dir, "version", { GITHUB_REF_NAME: tag });
    assert.equal(r.status, 1, tag);
    assert.match(r.stderr, new RegExp(`is not v${VERSION.replace(/\./g, "\\.")}`), r.stderr);
    if (tag) assert.ok(r.stderr.includes(`tag ${tag} `), r.stderr);
  }
});

// @spec DEPLOY-REL-003, DEPLOY-REL-004, DEPLOY-REL-005
test("release:images builds and pushes one linux/amd64 image per application build, tagged with the version, and records each digest", () => {
  const dir = workdir();
  const r = run(dir, "images");
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(r.calls.map((c) => c.args.find((a) => a.startsWith("SERVICE="))), BUILDS.map((b) => `SERVICE=${b}`), "the twelve builds, each once, and no engine");
  for (const c of r.calls) {
    const build = c.args.find((a) => a.startsWith("SERVICE="))!.slice(8);
    assert.deepEqual(c.args.slice(0, 4), ["buildx", "build", "--platform", "linux/amd64"]);
    assert.ok(c.args.includes(`VERSION=${VERSION}`), "the version label's value");
    assert.equal(c.args[c.args.indexOf("--tag") + 1], `ghcr.io/codercoco-studios/cohost-${build}:${VERSION}`);
    assert.equal(c.args[c.args.indexOf("--file") + 1], "Dockerfile");
    assert.ok(c.args.includes("--provenance=false"), "the digest names the image, not an index with an attestation");
    assert.ok(c.args.includes("--push"));
    assert.equal(c.args.at(-1), ".", "the repository root is the context");
  }
  assert.deepEqual(digests(dir), Object.fromEntries(BUILDS.map((b) => [b, digestOf(b)])));
  for (const engine of ["tts-pocket", "stt-nemotron", "stt-kyutai"]) assert.ok(!r.calls.some((c) => c.args.join(" ").includes(engine)), `${engine} is never built`);
});

// @spec DEPLOY-REL-003, DEPLOY-REL-004
test("with COHOST_RELEASE_PUSH=0 release:images builds every image, pushes none and records placeholder digests", () => {
  const dir = workdir();
  const r = run(dir, "images", { COHOST_RELEASE_PUSH: "0" });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.calls.length, BUILDS.length);
  assert.ok(r.calls.every((c) => !c.args.includes("--push")));
  assert.deepEqual(digests(dir), Object.fromEntries(BUILDS.map((b) => [b, ZERO])));
});

// @spec DEPLOY-REL-003
test("release:images stops at the first build or push that fails, naming the image, and writes no digests", () => {
  const dir = workdir();
  const r = run(dir, "images", { FAKE_DOCKER_FAIL: "SERVICE=cortex" });
  assert.equal(r.status, 1);
  assert.match(r.stderr, new RegExp(`building or pushing ghcr\\.io/codercoco-studios/cohost-cortex:${VERSION.replace(/\./g, "\\.")} failed`));
  assert.equal(r.calls.length, BUILDS.indexOf("cortex") + 1, "nothing after it is built");
  assert.ok(!existsSync(join(dir, "build/release/digests.json")));
});

// @spec DEPLOY-REL-006
test("release:check-pull fetches every pushed image's manifest by version and digest with a new, empty Docker configuration, naming each refused", () => {
  const dir = workdir();
  assert.equal(run(dir, "images").status, 0);
  const r = run(dir, "check-pull");
  assert.equal(r.status, 0, r.stderr);
  const refs = BUILDS.map((b) => `ghcr.io/codercoco-studios/cohost-${b}:${VERSION}@${digestOf(b)}`);
  assert.deepEqual(r.calls.map((c) => c.args), refs.map((ref) => ["--config", r.calls[0]!.config!, "manifest", "inspect", ref]));
  assert.ok(r.calls.every((c) => c.configFiles!.length === 0 && c.config === r.calls[0]!.config), "the configuration holds no credential");
  assert.ok(r.calls[0]!.config!.startsWith(tmpdir()) && !existsSync(r.calls[0]!.config!), "a new directory, removed afterwards");
  const failed = run(dir, "check-pull", { FAKE_DOCKER_FAIL: "cohost-eyes" });
  assert.equal(failed.status, 1);
  assert.equal(failed.calls.length, BUILDS.length, "every image is checked");
  assert.ok(failed.stderr.includes(`cannot be pulled with no credential, so a user's Launch could not pull them: ${refs[BUILDS.indexOf("eyes")]}`), failed.stderr);
});

// @spec DEPLOY-REL-011
test("release:prune removes the builder's cache, then every local image, and fails naming a command that fails", () => {
  const dir = workdir();
  const r = run(dir, "prune");
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(r.calls.map((c) => c.args), [["buildx", "prune", "--all", "--force"], ["image", "prune", "--all", "--force"]]);
  const failed = run(dir, "prune", { FAKE_DOCKER_FAIL: "image prune" });
  assert.equal(failed.status, 1);
  assert.match(failed.stderr, /docker image prune --all --force failed/);
});

// @spec DEPLOY-REL-007, DEPLOY-COMPOSE-014
test("release:compose pins every application image by version and digest and changes nothing else", () => {
  const dir = workdir();
  assert.equal(run(dir, "images").status, 0);
  assert.equal(run(dir, "compose").status, 0);
  const base = readRepo("docker-compose.yml").split("\n");
  const out = readFileSync(join(dir, "build/release/docker-compose.yml"), "utf8").split("\n");
  assert.equal(out.length, base.length);
  const changed = base.map((line, i) => [line, out[i]!] as const).filter(([a, b]) => a !== b);
  assert.ok(changed.length >= BUILDS.length);
  for (const [was, now] of changed) {
    const m = /^(\s*image: )ghcr\.io\/codercoco-studios\/cohost-([a-z-]+):\$\{COHOST_VERSION:\?[^}]+\}$/.exec(was);
    assert.ok(m, `only an application image line changes: ${was}`);
    assert.equal(now, `${m[1]}ghcr.io/codercoco-studios/cohost-${m[2]}:${VERSION}@${digestOf(m[2]!)}`);
  }
  assert.ok(!/ghcr\.io\/codercoco-studios\/cohost-[a-z-]+:\$\{COHOST_VERSION/.test(out.join("\n")), "no application image is left on ${COHOST_VERSION}");
  assert.ok(out.some((l) => /cohost-stt-kyutai:[\d.]+-\$\{COHOST_VERSION/.test(l)), "the engines built locally keep the app's version");
});

// @spec DEPLOY-REL-007
test("release:compose fails naming a build with no digest, and when it has no digests at all", () => {
  const dir = workdir();
  assert.match(run(dir, "compose").stderr, /digests\.json cannot be read/);
  mkdirSync(join(dir, "build/release"), { recursive: true });
  const some = Object.fromEntries(BUILDS.filter((b) => b !== "tools" && b !== "eyes").map((b) => [b, digestOf(b)]));
  writeFileSync(join(dir, "build/release/digests.json"), JSON.stringify({ ...some, eyes: "sha256:abc" }));
  const r = run(dir, "compose");
  assert.equal(r.status, 1);
  assert.match(r.stderr, /has no digest for eyes, tools/);
  assert.ok(!existsSync(join(dir, "build/release/docker-compose.yml")));
});

// @spec DEPLOY-REL-002, DEPLOY-REL-003, DEPLOY-REL-006, DEPLOY-REL-007, DEPLOY-REL-011
test("each release task runs its step of the release script from the repository root", () => {
  for (const [name, step] of [["release:version", "version"], ["release:images", "images"], ["release:check-pull", "check-pull"], ["release:compose", "compose"], ["release:prune", "prune"]] as const) {
    const t = task(name);
    assert.deepEqual(t.run, [`node scripts/release.mjs ${step}`], name);
    assert.equal(t.dir, repoRoot.replace(/\/$/, ""), name);
  }
});

/** The workflow's jobs, each with its `if`, permissions, env and steps (`uses` or `run`, and `with`), read from the YAML's fixed shape. */
function jobs(): Record<string, { if?: string; permissions: Record<string, string>; env: Record<string, string>; steps: { uses?: string; run?: string; with: Record<string, string> }[] }> {
  const text = readRepo(".github/workflows/release.yml");
  const out: ReturnType<typeof jobs> = {};
  const body = text.slice(text.indexOf("\njobs:\n") + 7);
  for (const block of body.split(/^ {2}(?=[a-z-]+:$)/m).filter(Boolean)) {
    const name = /^([a-z-]+):/.exec(block)![1]!;
    const map = (key: string): Record<string, string> => {
      const m = new RegExp(`^ {4}${key}:\\n((?: {6}.*\\n)+)`, "m").exec(block);
      return Object.fromEntries((m?.[1] ?? "").trim().split("\n").filter(Boolean).map((l) => l.trim().split(/:\s*/, 2) as [string, string]).map(([k, v]) => [k, v.replace(/^"(.*)"$/, "$1")]));
    };
    const steps = block.slice(block.indexOf("    steps:\n") + 11).split(/^ {6}- /m).filter((s) => s.trim()).map((s) => {
      const uses = /^(?:if: .*\n {8})?uses: (.+)$/m.exec(s)?.[1];
      const run = /^(?:if: .*\n {8})?run: (.+)$/m.exec(s)?.[1];
      const w = /^ {8}with:\n((?: {10}.*\n?)+)/m.exec(s)?.[1] ?? "";
      return { uses, run, with: Object.fromEntries(w.trim().split("\n").filter(Boolean).map((l) => { const i = l.indexOf(":"); return [l.slice(0, i).trim(), l.slice(i + 1).trim()]; })) };
    });
    out[name] = { if: /^ {4}if: (.+)$/m.exec(block)?.[1], permissions: map("permissions"), env: map("env"), steps };
  }
  return out;
}
const runs = (steps: { run?: string }[]): string[] => steps.flatMap((s) => (s.run ? [s.run] : []));

// @spec DEPLOY-REL-001, DEPLOY-REL-008, DEPLOY-REL-009
test("a v* tag runs the release job: the steps in order in one job, GHCR logged in to with GITHUB_TOKEN, the AppImage attached to the tag's release", () => {
  const text = readRepo(".github/workflows/release.yml");
  assert.match(text, /^on:\n {2}push:\n {4}tags: \["v\*"\]\n/m, "a push publishes only for a v* tag; no branch push triggers it");
  assert.match(text, /^permissions:\n {2}contents: read$/m, "read-only unless a job says otherwise");
  const { release } = jobs();
  assert.equal(release!.if, "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')");
  assert.deepEqual(release!.permissions, { contents: "write", packages: "write" });
  assert.deepEqual(runs(release!.steps), [
    "mise run release:version", "mise run release:images", "mise run release:check-pull", "mise run release:compose", "mise run release:prune",
    "mise run app:image:load", "COHOST_BUNDLE_COMPOSE=build/release/docker-compose.yml mise run app:bundle", "mise run app:bundle:check", "mise run app:image:save",
  ]);
  const uses = release!.steps.map((s) => s.uses ?? s.run);
  const at = (needle: string) => uses.findIndex((u) => u?.includes(needle));
  assert.ok(at("docker/login-action") < at("release:images"), "logged in before the push");
  assert.ok(at("action-gh-release") === uses.length - 1, "the release is the last step, after the check");
  const login = release!.steps.find((s) => s.uses?.startsWith("docker/login-action"))!;
  assert.deepEqual(login.with, { registry: "ghcr.io", username: "${{ github.actor }}", password: "${{ secrets.GITHUB_TOKEN }}" });
  assert.deepEqual([...text.matchAll(/secrets\.([A-Z_]+)/g)].map((m) => m[1]), ["GITHUB_TOKEN"], "no other secret");
  const gh = release!.steps.find((s) => s.uses?.startsWith("softprops/action-gh-release"))!;
  assert.equal(gh.with.files, "build/app/cohost-*-x86_64.AppImage");
  assert.equal(gh.with.tag_name, "${{ github.ref_name }}");
  assert.equal(gh.with.fail_on_unmatched_files, "true");
  assert.ok(release!.steps.every((s) => !("continue-on-error" in s.with)) && !/continue-on-error|if: always\(\)|if: failure\(\)/.test(text), "a failed step stops every later one");
});

// @spec DEPLOY-REL-010
test("a dispatch or a pull request that changes what a release builds from runs the dry run: no push, no login, no release, the AppImage kept", () => {
  const text = readRepo(".github/workflows/release.yml");
  assert.match(text, /^ {2}workflow_dispatch:$/m);
  const paths = /^ {2}pull_request:\n {4}paths:\n((?: {6}- .*\n)+)/m.exec(text)?.[1]?.trim().split("\n").map((l) => l.trim().slice(2));
  assert.deepEqual(paths, ["Dockerfile", "docker-compose*.yml", "docker/**", "crates/cohost-desktop/**", ".github/workflows/release.yml", "mise.toml", "package.json", "pnpm-lock.yaml", "Cargo.lock", "rust-toolchain.toml", "scripts/release.mjs", "scripts/app-bundle-*", "scripts/fetch-mise.sh"]);
  assert.equal(text.match(/^ {6}- if: steps\.image\.outputs\.cache-hit != 'true'\n {8}run: mise run app:image:save$/gm)?.length, 2, "each job saves the build image only when it was not restored");
  assert.match(text, /^ {2}cancel-in-progress: \$\{\{ github\.event_name != 'push' \}\}$/m, "a newer dry run replaces an older one; a release run is never cancelled");
  const dry = jobs()["dry-run"]!;
  assert.equal(dry.if, "github.event_name != 'push'");
  assert.deepEqual(dry.permissions, {}, "the workflow's read-only token");
  assert.deepEqual(dry.env, { COHOST_RELEASE_PUSH: "0" });
  assert.deepEqual(runs(dry.steps), ["mise run release:images", "mise run release:compose", "mise run release:prune", "mise run app:image:load", "COHOST_BUNDLE_COMPOSE=build/release/docker-compose.yml mise run app:bundle", "mise run app:bundle:check", "mise run app:image:save"]);
  assert.ok(!dry.steps.some((s) => /login-action|action-gh-release/.test(s.uses ?? "")), "no registry login and no release");
  const upload = dry.steps.at(-1)!;
  assert.match(upload.uses ?? "", /^actions\/upload-artifact@/);
  assert.match(upload.with.name ?? "", /-dryrun$/);
  assert.equal(upload.with.path, "build/app/cohost-*-x86_64.AppImage");
  assert.equal(upload.with["if-no-files-found"], "error");
});

// @spec DEPLOY-REL-005
test("no release task or workflow step names an engine image", () => {
  const sources = [readRepo(".github/workflows/release.yml"), readRepo("scripts/release.mjs"), ...["release:version", "release:images", "release:check-pull", "release:compose", "release:prune"].map((n) => task(n).run.join("\n"))];
  for (const s of sources) {
    for (const engine of ["tts-pocket", "stt-nemotron", "stt-kyutai"]) assert.ok(!s.includes(`cohost-${engine}`) && !s.includes(`docker/${engine}`), engine);
  }
  assert.ok(readdirSync(join(repoRoot, "docker")).includes("stt-kyutai"), "the engines are under docker/");
});
