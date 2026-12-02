// The desktop app's build and start tasks (desktop-app design, "Build and distribution"; specs DESK-BLD-*): `mise run app:build`
// builds the AppImage in a container and writes it to build/app/cohost.AppImage, and `mise run app` runs it unpacked, with
// the owner's flags, building it first only when it is missing.
//
// Phase 5 of #365: the app crate and its build container do not exist yet (they land with the app epic, after the settings
// store and dashboard server epics, #416 and #417), so each test that needs them is a node:test `todo`: it runs, its failure
// is printed and does not fail the suite, and it becomes an ordinary test when the todo option is removed in the app epic.
//
// Layout these tests fix for the app epic: the app crate is crates/cohost-desktop (its Tauri config beside it,
// tauri.conf.json) and the build container is docker/app-build/Dockerfile.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readRepo, repoRoot, task } from "./helpers/mise.js";
import { dockerInstructions, installsExactVersion, isPinnedImage, unpinnedImages } from "./helpers/pins.js";

const APPIMAGE = "build/app/cohost.AppImage";
const TODO = "the app crate and its build container land with the app epic (#365 after #416 and #417)";
const appTask = (name: string) => task(name);
const joined = (name: string): string => appTask(name).run.join("\n");

// @spec DESK-BLD-007
test("build/ is git-ignored", () => {
  assert.match(readRepo(".gitignore"), /^build\/$/m);
});

// @spec DESK-BLD-001
test("app:build builds inside a container and installs no package on the host", { todo: TODO }, () => {
  const run = joined("app:build");
  assert.match(run, /\bdocker\b/, "the build runs through the container runtime the repository already uses");
  assert.doesNotMatch(run, /\b(?:sudo|apt-get|apt|dnf|yum|pacman)\b/, "no host package is installed");
  assert.ok(existsSync(join(repoRoot, "docker/app-build/Dockerfile")), "the build container is docker/app-build/Dockerfile");
  assert.match(readRepo("docker/app-build/Dockerfile"), /webkit2gtk/, "the container holds Tauri's system packages");
});

// @spec DESK-BLD-001, DESK-BLD-007
test("app:build writes one AppImage at build/app/cohost.AppImage", { todo: TODO }, () => {
  assert.ok(joined("app:build").includes(APPIMAGE), "the task names the output path");
});

// @spec DESK-BLD-002
test("the Tauri config builds an AppImage that bundles the webview's libraries", { todo: TODO }, () => {
  const conf = JSON.parse(readRepo("crates/cohost-desktop/tauri.conf.json")) as { bundle?: { targets?: unknown; linux?: { appimage?: Record<string, unknown> } } };
  const targets = conf.bundle?.targets;
  assert.ok(targets === "appimage" || (Array.isArray(targets) && targets.length === 1 && targets[0] === "appimage"), "the one bundle target is appimage");
  assert.ok(conf.bundle?.linux?.appimage, "the AppImage bundle is configured, so the bundler gathers the webview's shared libraries");
});

// @spec DESK-BLD-003
test("app runs the AppImage with its extract-and-run option", { todo: TODO }, () => {
  assert.match(joined("app"), /--appimage-extract-and-run|APPIMAGE_EXTRACT_AND_RUN=1/);
});

// @spec DESK-BLD-004
test("an image is pinned by a digest or by a tag that starts with a full version number", () => {
  for (const ref of ["ubuntu:24.04", "debian:13.8-slim", "node:26.13.1-trixie-slim", "nvidia/cuda:12.8.2-devel-ubuntu24.04", "ghcr.io/tauri-apps/tauri:v2.1.0", "registry.example:5000/rust:1.100.0-bookworm", `rust@sha256:${"a".repeat(64)}`, `rust:1.100.0@sha256:${"0123456789abcdef".repeat(4)}`]) {
    assert.ok(isPinnedImage(ref), `${ref} is pinned`);
  }
  for (const ref of ["ubuntu", "ubuntu:latest", "rust:1", "node:26-slim", "debian:trixie-slim", "rust:stable", "registry.example:5000/rust", "rust@sha256:abc", "rust:${RUST_VERSION}", "${BASE_IMAGE}"]) {
    assert.ok(!isPinnedImage(ref), `${ref} is not pinned`);
  }
});

// @spec DESK-BLD-004
test("every FROM of a Dockerfile names a pinned image or an earlier stage", () => {
  const digest = `sha256:${"b".repeat(64)}`;
  assert.deepEqual(unpinnedImages(`# FROM ubuntu:latest\nFROM ubuntu:24.04 AS base\nFROM --platform=linux/amd64 rust@${digest} AS tools\nFROM base AS build\nFROM scratch\n`), []);
  assert.deepEqual(unpinnedImages("FROM ubuntu:24.04 AS base\nFROM ubuntu AS other\nfrom debian:trixie-slim\nFROM later\nFROM base AS later\n"), ["FROM ubuntu AS other", "from debian:trixie-slim", "FROM later"]);
});

// @spec DESK-BLD-004
test("a cargo install is exact when it names one full version, with or without the equals sign", () => {
  for (const cmd of [
    "cargo install tauri-cli@2.1.0 --locked",
    "cargo install tauri-cli --version 2.1.0 --locked",
    'cargo install tauri-cli --version "=2.1.0" --locked',
    "cargo install tauri-cli@=2.1.0 --locked",
    "cargo install tauri-cli --version =2.1.0 --locked",
    "cargo install --locked --version=2.1.0 tauri-cli",
    "cargo install --locked --version 2.1.0-rc.2 tauri-cli",
  ]) assert.ok(installsExactVersion(cmd, "tauri-cli"), cmd);
  for (const cmd of [
    "cargo install tauri-cli --locked",
    "cargo install tauri-cli@2 --locked",
    "cargo install tauri-cli@2.1 --locked",
    "cargo install tauri-cli@^2.1.0 --locked",
    "cargo install tauri-cli --version ~2.1.0 --locked",
    'cargo install tauri-cli --version ">=2.1.0" --locked',
    "cargo install tauri-cli --version 2.1.0,2.2.0 --locked",
    "cargo install tauri-cli-extras@2.1.0 --locked",
    "cargo install other@2.1.0 tauri-cli --locked",
  ]) assert.ok(!installsExactVersion(cmd, "tauri-cli"), cmd);
});

// @spec DESK-BLD-004
test("a Dockerfile's instructions are read with their continuation lines joined and comments dropped", () => {
  assert.deepEqual(dockerInstructions("# build\nFROM ubuntu:24.04\nRUN cargo install \\\n    tauri-cli@2.1.0 \\\n    # the CLI\n    --locked\n\nUSER app\n"), ["FROM ubuntu:24.04", "RUN cargo install tauri-cli@2.1.0 --locked", "USER app"]);
});

// @spec DESK-BLD-004
test("the build container, the Tauri CLI and the Rust toolchain are each pinned", { todo: TODO }, () => {
  const dockerfile = readRepo("docker/app-build/Dockerfile");
  assert.deepEqual(unpinnedImages(dockerfile), [], "every image is pinned");
  const installs = dockerInstructions(dockerfile).filter((l) => /cargo install/.test(l) && /tauri-cli/.test(l));
  assert.ok(installs.length > 0, "the container installs the Tauri CLI");
  for (const l of installs) {
    assert.ok(installsExactVersion(l, "tauri-cli"), `an exact CLI version: ${l}`);
    assert.match(l, /--locked/);
  }
  assert.match(readRepo("rust-toolchain.toml"), /channel\s*=\s*"\d+\.\d+\.\d+"/, "the Rust toolchain is one exact version");
});

/**
 * Runs the app task's commands as mise does (each in turn, stopping at the first that fails) from a scratch repository root,
 * with a fake mise (that builds the AppImage when asked to) and a fake AppImage (that records its arguments and exits as
 * told). `args` are appended to the last command, as mise appends the arguments after the task name.
 */
function runApp(opts: { hasImage: boolean; appExit?: number; args?: string[] }) {
  const dir = mkdtempSync(join(tmpdir(), "app-task-"));
  const log = join(dir, "calls");
  const image = join(dir, APPIMAGE);
  const fakeImage = `#!/bin/sh\necho "app $*" >> "${log}"\nexit ${opts.appExit ?? 0}\n`;
  mkdirSync(join(dir, "build/app"), { recursive: true });
  if (opts.hasImage) {
    writeFileSync(image, fakeImage);
    chmodSync(image, 0o755);
  }
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "mise"), `#!/bin/sh\necho "mise $*" >> "${log}"\nif [ "$2" = app:build ]; then printf '%s' '${fakeImage.replace(/'/g, "'\\''")}' > "${image}"; chmod 755 "${image}"; fi\n`);
  chmodSync(join(bin, "mise"), 0o755);
  const cmds = [...appTask("app").run];
  const extra = (opts.args ?? []).map((a) => `'${a}'`).join(" ");
  if (extra) cmds[cmds.length - 1] += ` ${extra}`;
  let status = 0;
  for (const cmd of cmds) {
    const r = spawnSync("sh", ["-c", cmd], { cwd: dir, env: { PATH: `${bin}:/usr/bin:/bin`, HOME: dir }, encoding: "utf8" });
    status = r.status ?? 1;
    if (status !== 0) break;
  }
  const calls = existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : [];
  return { status, calls };
}

// @spec DESK-BLD-005
test("app passes every argument after the task name to the app and exits with the app's status", { todo: TODO }, () => {
  const r = runApp({ hasImage: true, appExit: 7, args: ["--host", "0.0.0.0", "--advanced"] });
  assert.equal(r.status, 7);
  assert.ok(r.calls.some((c) => c.startsWith("app ") && c.includes("--host 0.0.0.0 --advanced")), `the app received the flags: ${r.calls.join(" | ")}`);
});

// @spec DESK-BLD-006
test("app builds the AppImage first when it does not exist", { todo: TODO }, () => {
  const r = runApp({ hasImage: false });
  const build = r.calls.findIndex((c) => c === "mise run app:build");
  const start = r.calls.findIndex((c) => c.startsWith("app "));
  assert.ok(build >= 0, "app:build ran");
  assert.ok(start > build, "the app started after the build");
});

// @spec DESK-BLD-006
test("app does not rebuild an AppImage that exists", { todo: TODO }, () => {
  const r = runApp({ hasImage: true });
  assert.ok(!r.calls.includes("mise run app:build"), `no rebuild: ${r.calls.join(" | ")}`);
  assert.ok(r.calls.some((c) => c.startsWith("app ")));
});
