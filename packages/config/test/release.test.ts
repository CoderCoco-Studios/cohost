// The release (deployment "Release"; DEPLOY-REL-001 to DEPLOY-REL-021): scripts/release.mjs behind the `release:*` tasks, run here over
// temporary copies of the repository's files with a fake `docker` first on PATH, over temporary git repositories with a local bare
// `origin`, and against a local stand-in for the GitHub API; and .github/workflows/release.yml and cliff.toml, read as text. No image is
// built and nothing leaves the machine.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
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
  const r = spawnSync(process.execPath, [SCRIPT, step], { cwd: dir, encoding: "utf8", env: { ...process.env, PATH: `${docker.bin}:${process.env.PATH}`, COHOST_RELEASE_TAG: "", COHOST_RELEASE_PUSH: "", FAKE_DOCKER_FAIL: "", ...env } });
  const calls = existsSync(docker.log) ? readFileSync(docker.log, "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l) as { args: string[]; config: string | null; configFiles: string[] | null }) : [];
  return { ...r, calls };
}
const digests = (dir: string): Record<string, string> => JSON.parse(readFileSync(join(dir, "build/release/digests.json"), "utf8")) as Record<string, string>;

// @spec DEPLOY-REL-002
test("release:version passes for the tag of package.json's version and otherwise fails naming both", () => {
  const dir = workdir();
  assert.equal(run(dir, "version", { COHOST_RELEASE_TAG: `v${VERSION}` }).status, 0);
  for (const tag of [VERSION, "v9.9.9", `v${VERSION}-rc.1`, ""]) {
    const r = run(dir, "version", { COHOST_RELEASE_TAG: tag });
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

// @spec DEPLOY-REL-002, DEPLOY-REL-003, DEPLOY-REL-006, DEPLOY-REL-007, DEPLOY-REL-011, DEPLOY-REL-013, DEPLOY-REL-016, DEPLOY-REL-017
// @spec DEPLOY-REL-018, DEPLOY-REL-020
test("each release task runs its step of the release script from the repository root", () => {
  for (const [name, step] of [["release:plan", "plan"], ["release:notes", "notes"], ["release:bump", "bump"], ["release:tag", "tag"], ["release:replay", "replay"], ["release:version", "version"], ["release:images", "images"], ["release:check-pull", "check-pull"], ["release:compose", "compose"], ["release:prune", "prune"]] as const) {
    const t = task(name);
    assert.deepEqual(t.run, [`node scripts/release.mjs ${step}`], name);
    assert.equal(t.dir, repoRoot.replace(/\/$/, ""), name);
  }
});

/** A workflow step: its `id`, `if`, `uses` or `run`, and its `with` and `env` maps. */
interface Step { id?: string; if?: string; uses?: string; run?: string; "continue-on-error"?: string; with: Record<string, string>; env: Record<string, string> }
/** The workflow's jobs, each with its `if`, `needs`, permissions, env, outputs and steps, read from the YAML's fixed shape. */
function jobs(): Record<string, { if?: string; needs?: string; permissions: Record<string, string>; env: Record<string, string>; outputs: Record<string, string>; steps: Step[] }> {
  const text = readRepo(".github/workflows/release.yml");
  const out: ReturnType<typeof jobs> = {};
  const body = text.slice(text.indexOf("\njobs:\n") + 7);
  const pairs = (block: string): Record<string, string> =>
    Object.fromEntries(block.trim().split("\n").filter(Boolean).map((l) => { const i = l.indexOf(":"); return [l.slice(0, i).trim(), l.slice(i + 1).trim().replace(/^"(.*)"$/, "$1")]; }));
  for (const block of body.split(/^ {2}(?=[a-z-]+:$)/m).filter(Boolean)) {
    const name = /^([a-z-]+):/.exec(block)![1]!;
    const map = (key: string): Record<string, string> => pairs(new RegExp(`^ {4}${key}:\\n((?: {6}.*\\n)+)`, "m").exec(block)?.[1] ?? "");
    const steps = block.slice(block.indexOf("    steps:\n") + 11).split(/^ {6}- /m).filter((s) => s.trim() && !/^\s*#/.test(s.split("\n")[0]!)).map((s) => {
      const key = (k: string) => new RegExp(`^(?: {8})?${k}: (.+)$`, "m").exec(s)?.[1];
      const sub = (k: string) => pairs(new RegExp(`^(?: {8})?${k}:\\n((?: {10}.*\\n?)+)`, "m").exec(s)?.[1] ?? "");
      return { id: key("id"), if: key("if"), uses: key("uses"), run: key("run"), "continue-on-error": key("continue-on-error"), with: sub("with"), env: sub("env") };
    });
    out[name] = { if: /^ {4}if: (.+)$/m.exec(block)?.[1], needs: /^ {4}needs: (.+)$/m.exec(block)?.[1], permissions: map("permissions"), env: map("env"), outputs: map("outputs"), steps };
  }
  return out;
}
const runs = (steps: { run?: string }[]): string[] => steps.flatMap((s) => (s.run ? [s.run] : []));
const BUILD_RUNS = ["mise run release:images", "mise run release:check-pull", "mise run release:compose", "mise run release:prune",
  "mise run app:image:load", "COHOST_BUNDLE_COMPOSE=build/release/docker-compose.yml mise run app:bundle", "mise run app:bundle:check", "mise run app:image:save"];

// @spec DEPLOY-REL-001, DEPLOY-REL-012
test("only a dispatch on main publishes, taking bump, from, dry_run, replay and tag; no push of a branch or tag starts the workflow", () => {
  const text = readRepo(".github/workflows/release.yml");
  assert.match(text, /^on:\n {2}workflow_dispatch:\n/m);
  assert.doesNotMatch(text, /^ {2}push:/m, "no push of a branch or a tag starts it");
  assert.match(text, /^permissions:\n {2}contents: read$/m, "read-only unless a job says otherwise");
  const inputs = /^ {4}inputs:\n((?: {6}.*\n)+)/m.exec(text)![1]!;
  assert.deepEqual([...inputs.matchAll(/^ {6}([a-z_]+):$/gm)].map((m) => m[1]), ["bump", "from", "dry_run", "replay", "tag"]);
  assert.match(inputs, / {6}bump:\n(?: {8}.*\n)* {8}options: \[auto, major, minor, patch\]\n {8}default: auto\n/);
  for (const b of ["dry_run", "replay"]) assert.match(inputs, new RegExp(` {6}${b}:\\n(?: {8}.*\\n)* {8}type: boolean\\n {8}default: false\\n`), b);
  const j = jobs();
  assert.equal(j.cut!.if, "github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' && !inputs.dry_run && !inputs.replay");
  assert.equal(j.release!.needs, "cut", "the build job publishes only what the cut tagged");
  assert.ok(!j["dry-run"]!.steps.some((s) => /login-action|action-gh-release|create-github-app-token/.test(s.uses ?? "")) && !runs(j["dry-run"]!.steps).some((r) => /release:(tag|bump|replay)/.test(r)), "a dry run publishes nothing");
  assert.equal(j.replay!.if, "github.event_name == 'workflow_dispatch' && inputs.replay && !inputs.dry_run");
  assert.match(text, /^ {2}cancel-in-progress: \$\{\{ github\.event_name == 'pull_request' \}\}$/m, "a newer dry run replaces an older one; a release run is never cancelled");
});

// @spec DEPLOY-REL-013, DEPLOY-REL-015, DEPLOY-REL-019, DEPLOY-REL-021
test("the cut job plans, summarizes, writes the notes, bumps and tags with the release App's token, and uploads the notes", () => {
  const text = readRepo(".github/workflows/release.yml");
  const { cut } = jobs();
  assert.deepEqual(cut!.permissions, { contents: "write", "id-token": "write" });
  assert.equal(cut!.outputs.tag, "${{ steps.plan.outputs.tag }}");
  const token = cut!.steps[0]!;
  assert.match(token.uses ?? "", /^actions\/create-github-app-token@v\d+\.\d+\.\d+$/);
  assert.deepEqual(token.with, { "client-id": "${{ vars.RELEASE_APP_ID }}", "private-key": "${{ secrets.RELEASE_APP_PRIVATE_KEY }}" });
  const checkout = cut!.steps[1]!;
  assert.match(checkout.uses ?? "", /^actions\/checkout@/);
  assert.deepEqual(checkout.with, { ref: "main", "fetch-depth": "0", "fetch-tags": "true", "persist-credentials": "false" });
  assert.deepEqual(runs(cut!.steps), ["mise run release:plan", "mise run release:notes", "mise run release:bump", "mise run release:tag"]);
  const plan = cut!.steps.find((s) => s.run === "mise run release:plan")!;
  assert.equal(plan.id, "plan");
  assert.equal(plan.env.COHOST_RELEASE_BUMP, "${{ inputs.bump }}");
  assert.equal(plan.env.COHOST_RELEASE_FROM, "${{ inputs.from }}");
  const order = cut!.steps.map((s) => s.uses ?? s.run ?? "");
  const at = (needle: string) => order.findIndex((u) => u.includes(needle));
  assert.ok(at("release:plan") < at("claude-code-action") && at("claude-code-action") < at("release:notes") && at("release:tag") < at("upload-artifact"));
  const tag = cut!.steps.find((s) => s.run === "mise run release:tag")!;
  assert.deepEqual(tag.env, { COHOST_RELEASE_TAG: "${{ steps.plan.outputs.tag }}", COHOST_RELEASE_APP_SLUG: "${{ steps.app-token.outputs.app-slug }}", COHOST_RELEASE_TOKEN: "${{ steps.app-token.outputs.token }}" });
  assert.deepEqual(cut!.steps.find((s) => s.run === "mise run release:bump")!.env, { COHOST_RELEASE_TAG: "${{ steps.plan.outputs.tag }}" });
  assert.equal(text.match(/steps\.app-token\.outputs\.token/g)?.length, 1, "the App's token goes to release:tag alone");
  assert.equal(text.match(/RELEASE_APP_(ID|PRIVATE_KEY)/g)?.length, 2, "no other job uses the App's variable or secret");
  const upload = cut!.steps.at(-1)!;
  assert.match(upload.uses ?? "", /^actions\/upload-artifact@/);
  assert.deepEqual(upload.with, { name: "release-notes", path: "build/release/notes.md", "if-no-files-found": "error" });
});

// @spec DEPLOY-REL-015
test("the summary step runs the Claude action with only Read and Write, and is the one step allowed to fail", () => {
  const j = jobs();
  for (const name of ["cut", "replay"]) {
    const summary = j[name]!.steps.filter((s) => s.uses?.startsWith("anthropics/claude-code-action@"));
    assert.equal(summary.length, 1, name);
    assert.match(summary[0]!.uses!, /@v\d+\.\d+\.\d+$/, "an exact pin");
    assert.equal(summary[0]!["continue-on-error"], "true", name);
    assert.equal(summary[0]!.with.claude_code_oauth_token, "${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}");
    assert.match(summary[0]!.with.claude_args ?? "", /^--allowedTools "Read,Write"/);
    assert.ok(j[name]!.steps.filter((s) => s["continue-on-error"]).length === 1, `${name}: no other step may fail`);
  }
  const text = readRepo(".github/workflows/release.yml");
  assert.match(text, /build\/release\/changelog\.md/);
  assert.match(text, /build\/release\/changelog\.json/);
  assert.match(text, /to build\/release\/summary\.md/);
});

// @spec DEPLOY-REL-002, DEPLOY-REL-008, DEPLOY-REL-009, DEPLOY-REL-021
test("the release job builds the cut's tag in order in one job, logs in to GHCR with GITHUB_TOKEN and attaches the AppImage to a draft release with the notes", () => {
  const { release } = jobs();
  assert.deepEqual(release!.permissions, { contents: "write", packages: "write" });
  assert.deepEqual(release!.env, { COHOST_RELEASE_TAG: "${{ needs.cut.outputs.tag }}" });
  assert.deepEqual(release!.steps[0]!.with, { ref: "refs/tags/${{ needs.cut.outputs.tag }}" }, "the build checks out the tag the cut pushed");
  assert.deepEqual(runs(release!.steps), ["mise run release:version", ...BUILD_RUNS]);
  const uses = release!.steps.map((s) => s.uses ?? s.run);
  const at = (needle: string) => uses.findIndex((u) => u?.includes(needle));
  assert.ok(at("docker/login-action") < at("release:images"), "logged in before the push");
  assert.ok(at("download-artifact") > at("app:bundle:check") && at("download-artifact") < at("action-gh-release"));
  assert.ok(at("action-gh-release") === uses.length - 1, "the release is the last step, after the check");
  const login = release!.steps.find((s) => s.uses?.startsWith("docker/login-action"))!;
  assert.deepEqual(login.with, { registry: "ghcr.io", username: "${{ github.actor }}", password: "${{ secrets.GITHUB_TOKEN }}" });
  const block = readRepo(".github/workflows/release.yml").split(/^ {2}release:$/m)[1]!.split(/^ {2}dry-run:$/m)[0]!;
  assert.deepEqual([...block.matchAll(/secrets\.([A-Z_]+)/g)].map((m) => m[1]), ["GITHUB_TOKEN"], "no other secret");
  const notes = release!.steps.find((s) => s.uses?.startsWith("actions/download-artifact"))!;
  assert.deepEqual(notes.with, { name: "release-notes", path: "build/release" });
  const gh = release!.steps.find((s) => s.uses?.startsWith("softprops/action-gh-release"))!;
  assert.deepEqual(gh.with, { tag_name: "${{ needs.cut.outputs.tag }}", name: "${{ needs.cut.outputs.tag }}", body_path: "build/release/notes.md", draft: "true", files: "build/app/cohost-*-x86_64.AppImage", fail_on_unmatched_files: "true" });
  assert.ok(release!.steps.every((s) => !s["continue-on-error"]) && !/if: always\(\)|if: failure\(\)/.test(block), "a failed step stops every later one");
});

// @spec DEPLOY-REL-010
test("a dispatch with dry_run or a pull request that changes what a release builds from runs the dry run: no push, no login, no release, the AppImage kept", () => {
  const text = readRepo(".github/workflows/release.yml");
  const paths = /^ {2}pull_request:\n {4}paths:\n((?: {6}- .*\n)+)/m.exec(text)?.[1]?.trim().split("\n").map((l) => l.trim().slice(2));
  assert.deepEqual(paths, ["Dockerfile", "docker-compose*.yml", "docker/**", "crates/cohost-desktop/**", ".github/workflows/release.yml", "mise.toml", "package.json", "pnpm-lock.yaml", "Cargo.lock", "rust-toolchain.toml", "cliff.toml", "scripts/release.mjs", "scripts/app-bundle-*", "scripts/fetch-mise.sh"]);
  assert.equal(text.match(/^ {6}- if: steps\.image\.outputs\.cache-hit != 'true'\n {8}run: mise run app:image:save$/gm)?.length, 2, "each job saves the build image only when it was not restored");
  const dry = jobs()["dry-run"]!;
  assert.equal(dry.if, "github.event_name == 'pull_request' || (github.event_name == 'workflow_dispatch' && inputs.dry_run)");
  assert.equal(dry.needs, undefined, "a dry run cuts nothing");
  assert.deepEqual(dry.permissions, {}, "the workflow's read-only token");
  assert.deepEqual(dry.env, { COHOST_RELEASE_PUSH: "0" });
  assert.deepEqual(runs(dry.steps), BUILD_RUNS.filter((r) => r !== "mise run release:check-pull"));
  assert.ok(!dry.steps.some((s) => /login-action|action-gh-release/.test(s.uses ?? "")), "no registry login and no release");
  const upload = dry.steps.at(-1)!;
  assert.match(upload.uses ?? "", /^actions\/upload-artifact@/);
  assert.match(upload.with.name ?? "", /-dryrun$/);
  assert.equal(upload.with.path, "build/app/cohost-*-x86_64.AppImage");
  assert.equal(upload.with["if-no-files-found"], "error");
});

// @spec DEPLOY-REL-020
test("the replay job plans and writes the notes for the given tag and replaces its release's body, building and tagging nothing", () => {
  const { replay } = jobs();
  assert.deepEqual(replay!.permissions, { contents: "write", "id-token": "write" });
  assert.deepEqual(runs(replay!.steps), ["mise run release:plan", "mise run release:notes", "mise run release:replay"]);
  const plan = replay!.steps.find((s) => s.run === "mise run release:plan")!;
  assert.equal(plan.env.COHOST_RELEASE_REPLAY, "true");
  assert.equal(plan.env.COHOST_RELEASE_REPLAY_TAG, "${{ inputs.tag }}");
  assert.equal(replay!.steps.find((s) => s.run === "mise run release:replay")!.env.COHOST_RELEASE_REPLAY_TAG, "${{ inputs.tag }}");
  assert.ok(!replay!.steps.some((s) => /create-github-app-token|action-gh-release|login-action/.test(s.uses ?? "")));
});

// @spec DEPLOY-REL-005
test("no release task or workflow step names an engine image", () => {
  const sources = [readRepo(".github/workflows/release.yml"), readRepo("scripts/release.mjs"), ...["release:version", "release:images", "release:check-pull", "release:compose", "release:prune"].map((n) => task(n).run.join("\n"))];
  for (const s of sources) {
    for (const engine of ["tts-pocket", "stt-nemotron", "stt-kyutai"]) assert.ok(!s.includes(`cohost-${engine}`) && !s.includes(`docker/${engine}`), engine);
  }
  assert.ok(readdirSync(join(repoRoot, "docker")).includes("stt-kyutai"), "the engines are under docker/");
});

// ---------------------------------------------------------------------------------------------------------------------------- cutting

const git = (dir: string, ...args: string[]): string => {
  const r = spawnSync("git", args, { cwd: dir, encoding: "utf8" });
  assert.equal(r.status, 0, `git ${args.join(" ")}: ${r.stderr}`);
  return r.stdout.trim();
};

/** A git repository on `main` holding cliff.toml and a package.json at 0.1.0, with a local bare `origin`, after the given commits. */
function repo(commits: string[]): { dir: string; origin: string } {
  const dir = mkdtempSync(join(tmpdir(), "cohost-cut-"));
  const origin = mkdtempSync(join(tmpdir(), "cohost-origin-"));
  git(origin, "init", "--quiet", "--bare", "--initial-branch=main");
  git(dir, "init", "--quiet", "--initial-branch=main");
  for (const [k, v] of [["user.name", "Owner"], ["user.email", "owner@example.invalid"], ["commit.gpgsign", "false"], ["tag.gpgsign", "false"]]) git(dir, "config", k!, v!);
  cpSync(join(repoRoot, "cliff.toml"), join(dir, "cliff.toml"));
  writeFileSync(join(dir, "package.json"), `{\n  "name": "cohost",\n  "version": "0.1.0"\n}\n`);
  writeFileSync(join(dir, "README.md"), "cohost\n");
  writeFileSync(join(dir, ".gitignore"), "build/\n");
  git(dir, "add", ".");
  git(dir, "commit", "--quiet", "-m", "Initial");
  for (const m of commits) git(dir, "commit", "--quiet", "--allow-empty", "-m", m);
  git(dir, "remote", "add", "origin", origin);
  git(dir, "push", "--quiet", "origin", "main");
  return { dir, origin };
}

/** release:plan in `dir`, returning its status, stderr, the tag it wrote to GITHUB_OUTPUT and the changelog. */
function plan(dir: string, env: Record<string, string> = {}) {
  const out = join(dir, "build/github-output");
  mkdirSync(join(dir, "build"), { recursive: true });
  writeFileSync(out, "");
  // git-cliff reads GITHUB_REPO and GITHUB_TOKEN to look up authors on GitHub; here it stays offline.
  const { GITHUB_REPO: _repo, GITHUB_TOKEN: _token, ...base } = process.env;
  const r = spawnSync(process.execPath, [SCRIPT, "plan"], { cwd: dir, encoding: "utf8", env: { ...base, GITHUB_OUTPUT: out, COHOST_RELEASE_BUMP: "", COHOST_RELEASE_FROM: "", COHOST_RELEASE_REPLAY: "", COHOST_RELEASE_REPLAY_TAG: "", ...env } });
  const changelog = existsSync(join(dir, "build/release/changelog.md")) ? readFileSync(join(dir, "build/release/changelog.md"), "utf8") : "";
  return { status: r.status, stderr: r.stderr, tag: /^tag=(.*)$/m.exec(readFileSync(out, "utf8"))?.[1], changelog };
}

// @spec DEPLOY-REL-013, DEPLOY-REL-014
test("release:plan with no earlier tag covers the whole history, groups the commits and makes v0.1.0", () => {
  const { dir } = repo(["Dashboard: send the policy (#549)\n\nThe pull request's description.", "feat(app): a window", "fix: a crash"]);
  const p = plan(dir);
  assert.equal(p.status, 0, p.stderr);
  assert.equal(p.tag, "v0.1.0");
  const sections = [...p.changelog.matchAll(/^### (.+)$/gm)].map((m) => m[1]);
  assert.deepEqual(sections, ["Features", "Bug Fixes", "Other"], "the fixed group order");
  assert.match(p.changelog, /^- \*\(app\)\* A window \([0-9a-f]{7}\)$/m);
  assert.match(p.changelog, /^- Dashboard: send the policy \(#549\) \([0-9a-f]{7}\)$/m, "a title that is not a Conventional Commit is kept whole under Other");
  assert.match(p.changelog, /^- Initial \(/m, "the first commit is in the range");
  assert.doesNotMatch(p.changelog, /description/, "only a message's first line");
  assert.ok(Array.isArray(JSON.parse(readFileSync(join(dir, "build/release/changelog.json"), "utf8"))), "git-cliff's context");
});

// @spec DEPLOY-REL-013, DEPLOY-REL-014
test("release:plan bumps from the last v* tag by the commits, or by COHOST_RELEASE_BUMP, and skips the release commits", () => {
  const { dir } = repo([]);
  git(dir, "tag", "--annotate", "v0.1.0", "-m", "v0.1.0");
  git(dir, "commit", "--quiet", "--allow-empty", "-m", "App: name the program (#548)");
  assert.equal(plan(dir).tag, "v0.1.1", "anything but a feat or a breaking change is a patch");
  git(dir, "commit", "--quiet", "--allow-empty", "-m", "feat: a screen");
  const p = plan(dir);
  assert.equal(p.tag, "v0.2.0", "a feat is a minor");
  assert.doesNotMatch(p.changelog, /^- Initial/m, "the range starts after the last tag");
  for (const [bump, want] of [["major", "v1.0.0"], ["minor", "v0.2.0"], ["patch", "v0.1.1"], ["auto", "v0.2.0"]] as const) assert.equal(plan(dir, { COHOST_RELEASE_BUMP: bump }).tag, want, bump);
  const bad = plan(dir, { COHOST_RELEASE_BUMP: "huge" });
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /"huge" is not auto, major, minor or patch/);
  git(dir, "commit", "--quiet", "--allow-empty", "-m", "feat!: a new settings shape");
  assert.equal(plan(dir).tag, "v1.0.0", "a breaking change is a major");
  // The release commit and its tag: a rerun of the cut decides the same version and lists no release commit.
  git(dir, "commit", "--quiet", "--allow-empty", "-m", "chore(release): v1.0.0");
  git(dir, "tag", "--annotate", "v1.0.0", "-m", "v1.0.0");
  const again = plan(dir);
  assert.equal(again.tag, "v1.0.0", again.stderr);
  assert.doesNotMatch(again.changelog, /chore\(release\)|v1\.0\.0\)/);
  assert.match(again.changelog, /A new settings shape .*\[\*\*breaking\*\*\]/);
});

// @spec DEPLOY-REL-013
test("release:plan takes the range's start from COHOST_RELEASE_FROM and a replay's end and tag from COHOST_RELEASE_REPLAY_TAG", () => {
  const { dir } = repo(["feat: one"]);
  const one = git(dir, "rev-parse", "HEAD");
  git(dir, "commit", "--quiet", "--allow-empty", "-m", "feat: two");
  git(dir, "tag", "--annotate", "v0.1.0", "-m", "v0.1.0");
  git(dir, "commit", "--quiet", "--allow-empty", "-m", "feat: three");
  const from = plan(dir, { COHOST_RELEASE_FROM: one });
  assert.match(from.changelog, /^- Two /m);
  assert.match(from.changelog, /^- Three /m);
  assert.doesNotMatch(from.changelog, /^- One /m);
  const replay = plan(dir, { COHOST_RELEASE_REPLAY: "true", COHOST_RELEASE_REPLAY_TAG: "v0.1.0" });
  assert.equal(replay.tag, "v0.1.0");
  assert.match(replay.changelog, /^- Two /m);
  assert.doesNotMatch(replay.changelog, /^- Three /m, "the range ends at the replayed tag");
  const none = plan(dir, { COHOST_RELEASE_REPLAY: "true" });
  assert.equal(none.status, 1);
  assert.match(none.stderr, /replay is set but no tag is given/);
  const missing = plan(dir, { COHOST_RELEASE_FROM: "v9.9.9" });
  assert.equal(missing.status, 1);
  assert.match(missing.stderr, /v9\.9\.9 does not resolve to a commit/);
});

// @spec DEPLOY-REL-013
test("release:plan writes a changelog and context far larger than a child process's default output buffer", () => {
  const { dir } = repo([]);
  // 4,000 commits at once through fast-import: the context of the whole history is several MiB, as cohost's first release's is.
  const parent = git(dir, "rev-parse", "HEAD");
  const stream = [`commit refs/heads/main\nmark :1\ncommitter Owner <owner@example.invalid> 1700000000 +0000\ndata 7\nfeat: 0\nfrom ${parent}\n`];
  for (let i = 1; i < 4000; i++) stream.push(`commit refs/heads/main\nmark :${i + 1}\ncommitter Owner <owner@example.invalid> ${1700000000 + i} +0000\ndata ${`feat: ${i}`.length}\nfeat: ${i}\nfrom :${i}\n`);
  const r = spawnSync("git", ["fast-import", "--quiet", "--force"], { cwd: dir, input: stream.join("\n"), encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  git(dir, "reset", "--quiet", "--hard", "main");
  const p = plan(dir);
  assert.equal(p.status, 0, p.stderr);
  assert.equal(p.tag, "v0.1.0");
  assert.match(p.changelog, /^- 3999 \(/m);
  assert.ok(readFileSync(join(dir, "build/release/changelog.json")).length > 1024 * 1024, "the context is over the 1 MiB default");
});

// @spec DEPLOY-REL-014
test("cliff.toml reads Conventional Commits, keeps the rest under Other, skips release commits and starts at v0.1.0; git-cliff is pinned", () => {
  const cliff = readRepo("cliff.toml");
  for (const line of ["conventional_commits = true", "filter_unconventional = false", 'tag_pattern = "v[0-9]*"', "features_always_bump_minor = true", "breaking_always_bump_major = true", 'initial_tag = "v0.1.0"'])
    assert.ok(cliff.split("\n").includes(line), line);
  assert.match(cliff, /\{ message = "\^chore\\\\\(release\\\\\):", skip = true \}/);
  assert.match(cliff, /group_order = \["Features", "Bug Fixes", "Refactoring", "Documentation", "Tests", "Chores", "Performance", "Build System", "Continuous Integration", "Style", "Other"\]/);
  const dev = (JSON.parse(readRepo("package.json")) as { devDependencies: Record<string, string> }).devDependencies;
  assert.match(dev["git-cliff"] ?? "", /^\d+\.\d+\.\d+$/, "an exact version");
  assert.deepEqual(task("release:plan").depends, ["install"]);
});

// @spec DEPLOY-REL-016
test("release:notes puts the summary, or a placeholder, over the changelog folded in a details block", () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-notes-"));
  mkdirSync(join(dir, "build/release"), { recursive: true });
  writeFileSync(join(dir, "build/release/changelog.md"), "\n\n### Features\n\n- A window (abc1234)\n\n");
  const notes = (summary?: string) => {
    if (summary === undefined) rmSync(join(dir, "build/release/summary.md"), { force: true });
    else writeFileSync(join(dir, "build/release/summary.md"), summary);
    const r = spawnSync(process.execPath, [SCRIPT, "notes"], { cwd: dir, encoding: "utf8" });
    assert.equal(r.status, 0, r.stderr);
    return readFileSync(join(dir, "build/release/notes.md"), "utf8");
  };
  const folded = "<details>\n<summary>Full changelog</summary>\n\n### Features\n\n- A window (abc1234)\n</details>\n";
  assert.equal(notes("cohost gets a window.\n\n- A window\n"), `cohost gets a window.\n\n- A window\n\n${folded}`);
  assert.equal(notes(), `_AI summary unavailable._\n\n${folded}`);
  assert.equal(notes(" \n\n"), `_AI summary unavailable._\n\n${folded}`);
});

/** A working directory holding every file of the repository that states the workspace version. */
function versionTree(): string {
  const dir = mkdtempSync(join(tmpdir(), "cohost-bump-"));
  const files = ["package.json", "Cargo.toml", "Cargo.lock", "examples/Cargo.toml", "examples/Cargo.lock", "examples/rust-bus/Cargo.toml", "examples/modules/rust/Cargo.toml",
    ...["packages", "services"].flatMap((d) => readdirSync(join(repoRoot, d)).map((p) => `${d}/${p}/package.json`).filter((f) => existsSync(join(repoRoot, f))))];
  for (const f of files) {
    mkdirSync(join(dir, f, ".."), { recursive: true });
    cpSync(join(repoRoot, f), join(dir, f));
  }
  return dir;
}
const changedLines = (a: string, b: string): string[] => { const x = a.split("\n"), y = b.split("\n"); assert.equal(x.length, y.length); return y.filter((l, i) => l !== x[i]); };

// @spec DEPLOY-REL-017
test("release:bump writes the version to every line DEPLOY-REPO-009 holds to the root and changes nothing else", () => {
  const dir = versionTree();
  const before = new Map(readdirSync(dir, { recursive: true, encoding: "utf8" }).filter((f) => /(package\.json|Cargo\.(toml|lock))$/.test(f)).map((f) => [f, readFileSync(join(dir, f), "utf8")]));
  const bump = (tag: string) => spawnSync(process.execPath, [SCRIPT, "bump"], { cwd: dir, encoding: "utf8", env: { ...process.env, COHOST_RELEASE_TAG: tag } });
  const r = bump("v9.8.7");
  assert.equal(r.status, 0, r.stderr);
  for (const [f, text] of before) {
    const after = readFileSync(join(dir, f), "utf8");
    const lines = changedLines(text, after);
    if (f.endsWith("package.json")) assert.deepEqual(lines, ['  "version": "9.8.7",'], f);
    else if (f === "Cargo.toml" || f.startsWith("examples/") && f.endsWith("Cargo.toml") && f !== "examples/Cargo.toml") assert.deepEqual(lines, ['version = "9.8.7"'], f);
    else if (f.endsWith("Cargo.lock")) {
      const own = after.split(/(?=^\[\[package\]\]$)/m).filter((b) => b.startsWith("[[package]]") && !/^source = /m.test(b));
      assert.ok(own.length > 0 && own.every((b) => /^version = "9\.8\.7"$/m.test(b)), `${f}: every workspace crate`);
      assert.equal(lines.length, own.length, `${f}: only the workspace crates' versions`);
      assert.ok(lines.every((l) => l === 'version = "9.8.7"'), f);
    } else assert.deepEqual(lines, [], f);
  }
  assert.match(readFileSync(join(dir, "Cargo.toml"), "utf8"), /^\[workspace\.package\]\n(?:(?!\[).*\n)*?version = "9\.8\.7"$/m);
  // A second run finds every file at the version and writes nothing.
  const again = bump("v9.8.7");
  assert.equal(again.status, 0);
  assert.match(again.stdout, /every file already states 9\.8\.7/);
  for (const tag of ["9.8.7", "v9.8", "v9.8.7-rc.1", "v9.8.7-edge.0", "v9.8.7-edge.01", "v9.8.7-edge.", "v9.8-edge.1", ""]) {
    const bad = bump(tag);
    assert.equal(bad.status, 1, tag);
    assert.match(bad.stderr, /is neither v followed by an exact x\.y\.z nor such a tag followed by -edge\.<n>/);
  }
});

// @spec DEPLOY-REL-017, DEPLOY-EDGE-002
test("release:bump writes an edge version to the same lines, and the building steps take it as the version", () => {
  const dir = versionTree();
  const r = spawnSync(process.execPath, [SCRIPT, "bump"], { cwd: dir, encoding: "utf8", env: { ...process.env, COHOST_RELEASE_TAG: "v9.8.7-edge.42" } });
  assert.equal(r.status, 0, r.stderr);
  assert.equal((JSON.parse(readFileSync(join(dir, "package.json"), "utf8")) as { version: string }).version, "9.8.7-edge.42");
  assert.match(readFileSync(join(dir, "Cargo.toml"), "utf8"), /^\[workspace\.package\]\n(?:(?!\[).*\n)*?version = "9\.8\.7-edge\.42"$/m);
  cpSync(join(repoRoot, "docker-compose.yml"), join(dir, "docker-compose.yml"));
  const images = run(dir, "images");
  assert.equal(images.status, 0, images.stderr);
  assert.ok(images.calls.every((c) => c.args.includes("VERSION=9.8.7-edge.42") && c.args[c.args.indexOf("--tag") + 1]!.endsWith(":9.8.7-edge.42")));
  assert.equal(run(dir, "compose").status, 0);
  assert.match(readFileSync(join(dir, "build/release/docker-compose.yml"), "utf8"), /ghcr\.io\/codercoco-studios\/cohost-chat:9\.8\.7-edge\.42@sha256:/);
});

// @spec DEPLOY-EDGE-007
test("an edge version is never released: release:version refuses it, release:plan never takes its tag as the last release and git-cliff ignores it", () => {
  const dir = workdir();
  const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8")) as { version: string };
  writeFileSync(join(dir, "package.json"), JSON.stringify({ ...pkg, version: "9.8.7-edge.3" }));
  const r = run(dir, "version", { COHOST_RELEASE_TAG: "v9.8.7-edge.3" });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /names an edge version, which is never released/);
  assert.match(readRepo("cliff.toml"), /^ignore_tags = "-edge\\\\\."$/m);
  const { dir: cut } = repo(["feat: one"]);
  git(cut, "tag", "v0.1.0");
  git(cut, "commit", "--quiet", "--allow-empty", "-m", "fix: two");
  git(cut, "tag", "v0.1.1-edge.7");
  git(cut, "tag", "edge");
  git(cut, "commit", "--quiet", "--allow-empty", "-m", "fix: three");
  const p = plan(cut);
  assert.equal(p.status, 0, p.stderr);
  assert.equal(p.tag, "v0.1.1", "bumped from v0.1.0, the last release");
  assert.match(p.changelog, /Two/, "the commits under an edge tag belong to the next release");
  assert.match(p.changelog, /Three/);
});

/** Runs a release step asynchronously (so a stand-in GitHub API in this process can answer it). */
function runAsync(dir: string, step: string, env: Record<string, string>): Promise<{ status: number | null; stdout: string; stderr: string }> {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, [SCRIPT, step], { cwd: dir, env: { ...process.env, ...env } });
    let stdout = "", stderr = "";
    child.stdout.on("data", (d: Buffer) => (stdout += d));
    child.stderr.on("data", (d: Buffer) => (stderr += d));
    child.on("close", (status) => resolve({ status, stdout, stderr }));
  });
}

/** A stand-in GitHub API: each request is recorded and answered by `handler`. */
async function fakeApi(handler: (method: string, url: string, body: string) => [number, unknown]): Promise<{ url: string; calls: { method: string; url: string; auth?: string; body: string }[]; close: () => void }> {
  const calls: { method: string; url: string; auth?: string; body: string }[] = [];
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (d: Buffer) => (body += d));
    req.on("end", () => {
      calls.push({ method: req.method!, url: req.url!, auth: req.headers.authorization, body });
      const [status, json] = handler(req.method!, req.url!, body);
      res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(json));
    });
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  return { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`, calls, close: () => server.close() };
}

// @spec DEPLOY-REL-018
test("release:tag commits only the version files as the App's bot, pushes main, then tags, and a rerun pushes nothing twice", async () => {
  const { dir, origin } = repo(["feat: a screen"]);
  const api = await fakeApi((_m, url) => (url === "/users/cohost-release%5Bbot%5D" ? [200, { id: 42 }] : [404, {}]));
  try {
    writeFileSync(join(dir, "package.json"), `{\n  "name": "cohost",\n  "version": "0.2.0"\n}\n`);
    writeFileSync(join(dir, "README.md"), "written by the summary step\n");
    const env = { COHOST_RELEASE_TAG: "v0.2.0", COHOST_RELEASE_APP_SLUG: "cohost-release", COHOST_RELEASE_TOKEN: "s3cr3t-token", GITHUB_API_URL: api.url };
    const r = await runAsync(dir, "tag", env);
    assert.equal(r.status, 0, r.stderr);
    assert.deepEqual(api.calls.map((c) => [c.method, c.url, c.auth]), [["GET", "/users/cohost-release%5Bbot%5D", "Bearer s3cr3t-token"]]);
    assert.equal(git(origin, "log", "-1", "--format=%s|%an|%ae", "main"), "chore(release): v0.2.0|cohost-release[bot]|42+cohost-release[bot]@users.noreply.github.com");
    assert.deepEqual(git(origin, "show", "--name-only", "--format=", "main").split("\n"), ["package.json"], "only the version files are committed");
    assert.equal(git(origin, "cat-file", "-t", "v0.2.0"), "tag", "an annotated tag");
    assert.equal(git(origin, "rev-parse", "v0.2.0^{commit}"), git(origin, "rev-parse", "main"), "the tag is on the bump commit");
    assert.match(git(origin, "for-each-ref", "--format=%(taggername)", "refs/tags/v0.2.0"), /^cohost-release\[bot\]$/);
    assert.ok(!readFileSync(join(dir, ".git/config"), "utf8").includes("s3cr3t") && !readFileSync(join(dir, ".git/config"), "utf8").includes("extraheader"), "the token is written to no file");
    const head = git(origin, "rev-parse", "main");
    const again = await runAsync(dir, "tag", env);
    assert.equal(again.status, 0, again.stderr);
    assert.match(again.stdout, /nothing to commit and origin already has v0\.2\.0/);
    assert.equal(git(origin, "rev-parse", "main"), head);
  } finally {
    api.close();
  }
});

// @spec DEPLOY-REL-018
test("release:tag with the version already in place pushes only the tag, and fails naming a push that fails", async () => {
  const { dir, origin } = repo(["feat: a screen"]);
  const api = await fakeApi(() => [200, { id: 7 }]);
  try {
    const env = { COHOST_RELEASE_TAG: "v0.1.0", COHOST_RELEASE_APP_SLUG: "cohost-release", COHOST_RELEASE_TOKEN: "", GITHUB_API_URL: api.url };
    const main = git(origin, "rev-parse", "main");
    const r = await runAsync(dir, "tag", env);
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stdout, /no commit/);
    assert.equal(git(origin, "rev-parse", "main"), main, "no commit for the first release");
    assert.equal(git(origin, "rev-parse", "v0.1.0^{commit}"), main);
    rmSync(origin, { recursive: true, force: true });
    const broken = await runAsync(dir, "tag", { ...env, COHOST_RELEASE_TAG: "v0.1.1" });
    assert.equal(broken.status, 1);
    assert.match(broken.stderr, /pushing the tag v0\.1\.1 failed/);
  } finally {
    api.close();
  }
});

// @spec DEPLOY-REL-020
test("release:replay replaces the body of the tag's release, drafts included, and fails naming a tag with no release", async () => {
  const dir = mkdtempSync(join(tmpdir(), "cohost-replay-"));
  mkdirSync(join(dir, "build/release"), { recursive: true });
  writeFileSync(join(dir, "build/release/notes.md"), "New notes.\n");
  const page = (n: number) => (n === 1 ? Array.from({ length: 100 }, (_, i) => ({ id: i + 1, tag_name: `v0.0.${i}` })) : n === 2 ? [{ id: 900, tag_name: "v0.3.0", draft: true }] : []);
  const api = await fakeApi((method, url) => {
    const m = /^\/repos\/o\/r\/releases\?per_page=100&page=(\d+)$/.exec(url);
    if (method === "GET" && m) return [200, page(Number(m[1]))];
    if (method === "PATCH" && url === "/repos/o/r/releases/900") return [200, {}];
    return [404, {}];
  });
  try {
    const env = { COHOST_RELEASE_REPLAY_TAG: "v0.3.0", GITHUB_REPOSITORY: "o/r", GITHUB_TOKEN: "gh-token", COHOST_RELEASE_TOKEN: "", GITHUB_API_URL: api.url };
    const r = await runAsync(dir, "replay", env);
    assert.equal(r.status, 0, r.stderr);
    const patch = api.calls.find((c) => c.method === "PATCH")!;
    assert.deepEqual(JSON.parse(patch.body), { body: "New notes.\n" });
    assert.equal(patch.auth, "Bearer gh-token");
    const missing = await runAsync(dir, "replay", { ...env, COHOST_RELEASE_REPLAY_TAG: "v9.9.9" });
    assert.equal(missing.status, 1);
    assert.match(missing.stderr, /no GitHub Release has the tag v9\.9\.9/);
    assert.equal(api.calls.filter((c) => c.method === "PATCH").length, 1);
  } finally {
    api.close();
  }
});

// @spec DEPLOY-EDGE-006
test("edge:publish replaces the edge prerelease and its tag with one at the built commit carrying the AppImage under its stable name", async () => {
  const dir = workdir();
  const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8")) as { version: string };
  writeFileSync(join(dir, "package.json"), JSON.stringify({ ...pkg, version: "0.2.0-edge.9" }));
  mkdirSync(join(dir, "build/app"), { recursive: true });
  writeFileSync(join(dir, "build/app/cohost-0.2.0-edge.9-x86_64.AppImage"), "appimage bytes");
  let exists = true;
  const api = await fakeApi((method, url) => {
    if (method === "GET" && url === "/repos/o/r/releases/tags/edge") return exists ? [200, { id: 31 }] : [404, {}];
    if (method === "DELETE" && url === "/repos/o/r/releases/31") return [204, ""];
    if (method === "DELETE" && url === "/repos/o/r/git/refs/tags/edge") return exists ? [204, ""] : [422, {}];
    if (method === "POST" && url === "/repos/o/r/releases") return [201, { id: 32, upload_url: `${api.url}/upload/32/assets{?name,label}` }];
    if (method === "POST" && url === "/upload/32/assets?name=cohost-edge-x86_64.AppImage") return [201, { id: 77 }];
    return [500, {}];
  });
  try {
    const env = { GITHUB_REPOSITORY: "o/r", GITHUB_SHA: "abc123", GITHUB_TOKEN: "gh-token", COHOST_RELEASE_TOKEN: "", GITHUB_API_URL: api.url };
    const r = await runAsync(dir, "edge-publish", env);
    assert.equal(r.status, 0, r.stderr);
    assert.deepEqual(api.calls.map((c) => `${c.method} ${c.url}`), ["GET /repos/o/r/releases/tags/edge", "DELETE /repos/o/r/releases/31", "DELETE /repos/o/r/git/refs/tags/edge", "POST /repos/o/r/releases", "POST /upload/32/assets?name=cohost-edge-x86_64.AppImage"]);
    assert.ok(api.calls.every((c) => c.auth === "Bearer gh-token"));
    const created = JSON.parse(api.calls[3]!.body) as Record<string, unknown>;
    assert.deepEqual({ ...created, body: undefined }, { tag_name: "edge", target_commitish: "abc123", name: "Edge build 0.2.0-edge.9", prerelease: true, make_latest: "false", body: undefined });
    assert.match(created.body as string, /0\.2\.0-edge\.9/);
    assert.match(created.body as string, /abc123/);
    assert.equal(api.calls[4]!.body, "appimage bytes");

    // With no edge release yet, nothing is deleted.
    exists = false;
    api.calls.length = 0;
    const first = await runAsync(dir, "edge-publish", env);
    assert.equal(first.status, 0, first.stderr);
    assert.deepEqual(api.calls.map((c) => c.method), ["GET", "DELETE", "POST", "POST"]);

    // A failed request fails the step, naming it and its status.
    api.calls.length = 0;
    const broken = await runAsync(dir, "edge-publish", { ...env, GITHUB_REPOSITORY: "o/broken" });
    assert.equal(broken.status, 1);
    assert.match(broken.stderr, /GitHub API GET \/repos\/o\/broken\/releases\/tags\/edge answered 500/);

    // No AppImage: fail before anything is deleted.
    rmSync(join(dir, "build/app"), { recursive: true });
    api.calls.length = 0;
    const missing = await runAsync(dir, "edge-publish", env);
    assert.equal(missing.status, 1);
    assert.match(missing.stderr, /build\/app\/cohost-0\.2\.0-edge\.9-x86_64\.AppImage does not exist/);
    assert.deepEqual(api.calls, []);
  } finally {
    api.close();
  }
  const t = task("edge:publish");
  assert.deepEqual(t.run, ["node scripts/release.mjs edge-publish"]);
  assert.equal(t.dir, repoRoot.replace(/\/$/, ""));
});
