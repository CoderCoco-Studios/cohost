// The desktop app's build and start tasks (desktop-app design, "Build and distribution"; specs DESK-BLD-*): `mise run app:build`
// builds the AppImage in a container and writes it to build/app/cohost.AppImage, and `mise run app` runs it unpacked, with
// the owner's flags, building it first only when it is missing.
//
// Layout these tests hold: the app crate is crates/cohost-desktop (its Tauri config beside it, tauri.conf.json), the build
// container is docker/app-build/Dockerfile, and CI builds and smoke-starts the AppImage in .github/workflows/app.yml.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readRepo, rel, repoRoot, task } from "./helpers/mise.js";
import { createHash } from "node:crypto";
import { DISPLAY_CAUSE, HEADLESS_WARNING, NO_WINDOW_LAYER_CAUSE, USAGE_LINE, badArgumentDockerArgs, badArgumentFailures, bundlesWebview, imageContentsDockerArgs, imageContentsFailures, imageTag, missingMediaFramework, SIGTERM_STATUS, siteFiles, smokeFailures, wrapperScript } from "../../../scripts/dev/app-smoke-checks.js";
import { dockerInstructions, installsExactVersion, isPinnedImage, unpinnedImages } from "./helpers/pins.js";

const APPIMAGE = "build/app/cohost.AppImage";
const appTask = (name: string) => task(name);
const joined = (name: string): string => appTask(name).run.join("\n");

// @spec DESK-BLD-007
test("build/ is git-ignored", () => {
  assert.match(readRepo(".gitignore"), /^build\/$/m);
});

// @spec DESK-BLD-001
test("app:build builds inside a container and installs no package on the host", () => {
  const run = joined("app:build");
  assert.match(run, /\bdocker\b/, "the build runs through the container runtime the repository already uses");
  assert.doesNotMatch(run, /\b(?:sudo|apt-get|apt|dnf|yum|pacman)\b/, "no host package is installed");
  assert.ok(existsSync(join(repoRoot, "docker/app-build/Dockerfile")), "the build container is docker/app-build/Dockerfile");
  assert.match(readRepo("docker/app-build/Dockerfile"), /webkit2gtk/, "the container holds Tauri's system packages");
});

// @spec DESK-BLD-001, DESK-BLD-007
test("app:build writes one AppImage at build/app/cohost.AppImage", () => {
  assert.ok(joined("app:build").includes(APPIMAGE), "the task names the output path");
});

// @spec DESK-BLD-002
test("the Tauri config builds an AppImage that bundles the webview's libraries", () => {
  const conf = JSON.parse(readRepo("crates/cohost-desktop/tauri.conf.json")) as { bundle?: { targets?: unknown; linux?: { appimage?: Record<string, unknown> } } };
  const targets = conf.bundle?.targets;
  assert.ok(targets === "appimage" || (Array.isArray(targets) && targets.length === 1 && targets[0] === "appimage"), "the one bundle target is appimage");
  assert.ok(conf.bundle?.linux?.appimage, "the AppImage bundle is configured, so the bundler gathers the webview's shared libraries");
});

// @spec DESK-BLD-030
test("the AppImage bundles the build container's GStreamer core elements, base and good plugins and PulseAudio sink", () => {
  const conf = JSON.parse(readRepo("crates/cohost-desktop/tauri.conf.json")) as { bundle?: { linux?: { appimage?: { bundleMediaFramework?: unknown } } } };
  assert.equal(conf.bundle?.linux?.appimage?.bundleMediaFramework, true, "the bundler gathers GStreamer's plugins and installs the launcher hook that points GStreamer at them");
  const dockerfile = readRepo("docker/app-build/Dockerfile");
  for (const pkg of ["gstreamer1.0-plugins-base", "gstreamer1.0-plugins-good", "gstreamer1.0-pulseaudio"]) {
    assert.match(dockerfile, new RegExp(`(^|\\s)${pkg.replace(/\./g, "\\.")}(\\s|$)`, "m"), `the build container holds ${pkg}`);
  }
  assert.doesNotMatch(dockerfile, /gstreamer1\.0-plugins-ugly/, "no plugin whose licence makes it hard to redistribute");
});

// @spec DESK-BLD-030
test("an AppImage bundles the media framework when its tree holds the plugins a clip plays through and the launcher's GStreamer hook", () => {
  const all = ["usr/lib/gstreamer-1.0/libgstcoreelements.so", "usr/lib/gstreamer-1.0/libgstautodetect.so", "usr/lib/gstreamer-1.0/libgstpulseaudio.so", "usr/lib/gstreamer-1.0/libgstwavparse.so", "usr/lib/gstreamer-1.0/libgstplayback.so", "apprun-hooks/linuxdeploy-plugin-gstreamer.sh"];
  assert.deepEqual(missingMediaFramework(all), []);
  assert.deepEqual(missingMediaFramework(all.filter((f) => !f.endsWith("libgstautodetect.so"))), ["usr/lib/gstreamer-1.0/libgstautodetect.so"]);
  assert.deepEqual(missingMediaFramework(["usr/lib/libgstreamer-1.0.so.0"]), all, "GStreamer's core library alone is not the media framework");
});

// @spec DESK-BLD-003
test("app runs the AppImage with its extract-and-run option", () => {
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
test("the build container, the Tauri CLI and the Rust toolchain are each pinned", () => {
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

/** The mounts of a `RUN` instruction: its leading `--mount=` options, each as its key=value fields. */
function mountsOf(run: string): Map<string, string>[] {
  const options = /^RUN((?:\s+--\S+)*)/.exec(run)?.[1] ?? "";
  return options.split(/\s+/).filter((o) => o.startsWith("--mount=")).map((o) => new Map(o.slice("--mount=".length).split(",").map((f) => { const [k = "", ...v] = f.split("="); return [k, v.join("=")] as [string, string]; })));
}
const targetOf = (m: Map<string, string>): string => (m.get("target") ?? m.get("dst") ?? m.get("destination") ?? "").replace(/(?<=.)\/+$/, "");

/**
 * What is wrong with how a Dockerfile installs the Tauri CLI, as the specs that own each rule name it: every `RUN` that installs
 * the CLI (DESK-BLD-020) mounts a cache on `registry` below the `CARGO_HOME` in force at that `RUN` (the last `ENV` before it) and sets
 * no `CARGO_HOME` of its own, and (DESK-BLD-019) mounts nothing over `CARGO_HOME`, its `bin` or a parent of either, since a mount
 * there would leave the image without the CLI.
 */
function installProblems(dockerfile: string): string[] {
  const out: string[] = [];
  let home: string | undefined;
  let installs = 0;
  for (const line of dockerInstructions(dockerfile)) {
    if (/^ENV\b/.test(line)) home = /\bCARGO_HOME=(\S+)/.exec(line)?.[1] ?? home;
    if (!/^RUN\b/.test(line) || !/cargo install/.test(line) || !/tauri-cli/.test(line)) continue;
    installs += 1;
    const mounts = mountsOf(line);
    if (home === undefined) { out.push("DESK-BLD-020: no ENV CARGO_HOME before the install"); continue; }
    const bin = `${home}/bin`;
    if (/\bCARGO_HOME=/.test(line.replace(/^RUN(\s+--\S+)*/, ""))) out.push("DESK-BLD-020: the install sets its own CARGO_HOME");
    if (!mounts.some((m) => m.get("type") === "cache" && targetOf(m) === `${home}/registry`)) out.push(`DESK-BLD-020: no cache mount on ${home}/registry`);
    for (const m of mounts) {
      const t = targetOf(m);
      if (t === home || t === bin || t.startsWith(`${bin}/`) || home.startsWith(`${t === "/" ? "" : t}/`)) out.push(`DESK-BLD-019: a mount on ${t} hides the CLI`);
    }
  }
  if (installs === 0) out.push("DESK-BLD-020: the container does not install the Tauri CLI");
  return out;
}

const INSTALL_ENV = "ENV RUSTUP_HOME=/opt/rustup \\\n    CARGO_HOME=/opt/cargo \\\n    PATH=/opt/cargo/bin:$PATH\n";
const installRun = (opts: string, tail = " && chmod -R a+rX /opt/cargo", env = INSTALL_ENV) => `${env}RUN ${opts}cargo install tauri-cli --version =2.13.0 --locked \\\n   ${tail}\n`;
const REGISTRY_MOUNT = "--mount=type=cache,target=/opt/cargo/registry \\\n    ";

// @spec DESK-BLD-019
test("no mount on the Tauri CLI's install hides the CLI", () => {
  const p = (d: string) => installProblems(d).filter((x) => x.startsWith("DESK-BLD-019"));
  assert.deepEqual(p(installRun(REGISTRY_MOUNT)), []);
  assert.deepEqual(p(installRun("--mount=type=cache,target=/opt/cargo/registry,sharing=locked --mount=type=cache,target=/opt/cargo/git ")), [], "a sibling of bin is no obstacle");
  for (const target of ["/opt/cargo/bin", "/opt/cargo/bin/", "/opt/cargo", "/opt", "/", "/opt/cargo/bin/sub"]) {
    assert.equal(p(installRun(`${REGISTRY_MOUNT}--mount=type=cache,target=${target} `)).length, 1, `a mount on ${target}`);
  }
  assert.equal(p(installRun("--mount=type=tmpfs,dst=/opt/cargo/bin ")).length, 1, "any mount type, spelled dst=");
  assert.equal(p(installRun("--mount=type=cache,destination=/opt/cargo ")).length, 1, "spelled destination=");
});

// @spec DESK-BLD-020
test("every install of the Tauri CLI keeps cargo's registry out of its layer", () => {
  const p = (d: string) => installProblems(d).filter((x) => x.startsWith("DESK-BLD-020"));
  assert.deepEqual(p(installRun(REGISTRY_MOUNT)), []);
  assert.deepEqual(p(installRun("--mount=target=/opt/cargo/registry,type=cache,sharing=locked ")), []);
  assert.deepEqual(p(installRun(REGISTRY_MOUNT) + installRun(REGISTRY_MOUNT, undefined, "")), [], "two installs, both mounted");
  assert.equal(p(installRun("")).length, 1, "an install with no mount leaves the registry in the layer");
  assert.equal(p(installRun("", "&& rm -rf /opt/cargo/registry")).length, 1, "a deletion in the same RUN is not the mount chosen");
  assert.equal(p(installRun("--mount=type=cache,target=/opt/cargo/git ")).length, 1, "a mount on another path");
  assert.equal(p(installRun("--mount=type=cache,target=/root/.cargo/registry ")).length, 1, "a mount on the default CARGO_HOME");
  assert.equal(p(installRun("--mount=type=bind,target=/opt/cargo/registry ")).length, 1, "a mount that is not a cache");
  assert.equal(p(installRun(REGISTRY_MOUNT) + installRun("", undefined, "")).length, 1, "a second install without the mount");
  assert.equal(p(`${INSTALL_ENV}RUN --mount=type=cache,target=/opt/cargo/registry apt-get update\nRUN cargo install tauri-cli --version =2.13.0 --locked\n`).length, 1, "a mount on another RUN");
  assert.equal(p(`RUN ${REGISTRY_MOUNT}cargo install tauri-cli --version =2.13.0 --locked\n`).length, 1, "no CARGO_HOME to name the registry");
  assert.equal(p(`${INSTALL_ENV}ENV CARGO_HOME=/other\n${installRun(REGISTRY_MOUNT, undefined, "")}`).length, 1, "the CARGO_HOME in force at the install is the last ENV before it");
  assert.equal(p(`${INSTALL_ENV}RUN ${REGISTRY_MOUNT}CARGO_HOME=/other cargo install tauri-cli --version =2.13.0 --locked\n`).length, 1, "an inline CARGO_HOME moves the registry");
  assert.equal(p("RUN true\n").length, 1, "no install at all");
});

// @spec DESK-BLD-019, DESK-BLD-020
test("the container file installs the Tauri CLI with its registry outside the layer and the CLI in place", () => {
  assert.deepEqual(installProblems(readRepo("docker/app-build/Dockerfile")), []);
});

/**
 * Runs the app task's commands as mise does (each in turn, stopping at the first that fails) from a scratch repository root,
 * with a fake mise (that builds the AppImage when asked to) and a fake AppImage (that records its arguments and exits as
 * told). `args` are appended to the last command, as mise appends the arguments after the task name.
 */
function runApp(opts: { hasImage: boolean; appExit?: number; args?: string[]; uiExit?: number; docsExit?: number; buildExit?: number; helperExit?: number; env?: Record<string, string> }) {
  const dir = mkdtempSync(join(tmpdir(), "app-task-"));
  const log = join(dir, "calls");
  const image = join(dir, APPIMAGE);
  const fakeImage = `#!/bin/sh\necho "app $*" >> "${log}"\necho "cwd $PWD extract=$APPIMAGE_EXTRACT_AND_RUN root=$COHOST_APP_ROOT" >> "${log}"\necho "gfx gallium=$GALLIUM_DRIVER gdk=$GDK_BACKEND" >> "${log}"\nexit ${opts.appExit ?? 0}\n`;
  mkdirSync(join(dir, "build/app"), { recursive: true });
  if (opts.hasImage) {
    writeFileSync(image, fakeImage);
    chmodSync(image, 0o755);
  }
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "mise"), `#!/bin/sh\necho "mise $*" >> "${log}"\nif [ "$2" = build:ui ]; then exit ${opts.uiExit ?? 0}; fi\nif [ "$2" = docs:build ]; then echo "docs output" >&2; exit ${opts.docsExit ?? 0}; fi\nif [ "$2" = build:helper ]; then echo "helper output" >&2; exit ${opts.helperExit ?? 0}; fi\nif [ "$2" = app:build ]; then if [ ${opts.buildExit ?? 0} -ne 0 ]; then exit ${opts.buildExit ?? 0}; fi; printf '%s' '${fakeImage.replace(/'/g, "'\\''")}' > "${image}"; chmod 755 "${image}"; fi\n`);
  chmodSync(join(bin, "mise"), 0o755);
  const cmds = [...appTask("app").run];
  const extra = (opts.args ?? []).map((a) => `'${a}'`).join(" ");
  if (extra) cmds[cmds.length - 1] += ` ${extra}`;
  let status = 0;
  let stderr = "";
  for (const cmd of cmds) {
    const r = spawnSync("sh", ["-c", cmd], { cwd: dir, env: { PATH: `${bin}:/usr/bin:/bin`, HOME: dir, ...opts.env }, encoding: "utf8" });
    stderr += r.stderr;
    status = r.status ?? 1;
    if (status !== 0) break;
  }
  const calls = existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : [];
  return { status, calls, stderr, dir };
}

// @spec DESK-BLD-005, DEPLOY-TOOL-025
test("app passes every argument after the task name to the app and exits with the app's status", () => {
  const r = runApp({ hasImage: true, appExit: 7, args: ["--host", "0.0.0.0", "--advanced"] });
  assert.equal(r.status, 7);
  assert.ok(r.calls.some((c) => c.startsWith("app ") && c.includes("--host 0.0.0.0 --advanced")), `the app received the flags: ${r.calls.join(" | ")}`);
});

// @spec DESK-BLD-006
test("app runs app:build on every start, before the AppImage, whether or not an AppImage exists", () => {
  for (const hasImage of [false, true]) {
    const r = runApp({ hasImage });
    const build = r.calls.findIndex((c) => c === "mise run app:build");
    const start = r.calls.findIndex((c) => c.startsWith("app "));
    assert.ok(build >= 0, `app:build ran (image present: ${hasImage})`);
    assert.ok(start > build, "the app started after the build");
  }
  assert.doesNotMatch(joined("app"), /\btest -[a-z]\b/, "the task does not decide by itself whether the AppImage is current: app:build does");
});

// @spec DESK-BLD-006
test("a failed app build stops the task with the build's status and runs no AppImage", () => {
  for (const hasImage of [false, true]) {
    const r = runApp({ hasImage, buildExit: 4 });
    assert.equal(r.status, 4);
    assert.ok(!r.calls.some((l) => l.startsWith("app ")), r.calls.join(" | "));
  }
});

// @spec DESK-BLD-006
test("app:build is skipped by mise while nothing it builds from changed since the AppImage was written: it declares its sources and its output", () => {
  const build = appTask("app:build");
  assert.deepEqual(build.outputs, [APPIMAGE]);
  assert.deepEqual(build.sources.map(rel), ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates/**", "docker/app-build/**", "scripts/app-build-in-container.sh"]);
  assert.ok(existsSync(join(repoRoot, "crates/cohost-desktop/tauri.conf.json")), "the app crate's config and icons are under crates/**");
  assert.ok(!build.sources.some((x) => rel(x).startsWith("build/")), "the output is not among the sources");
});

// @spec DESK-BLD-003, DESK-BLD-011
test("app runs the AppImage unpacked, from the repository root, wherever mise was started", () => {
  assert.equal(appTask("app").dir, repoRoot.replace(/\/$/, ""), "the task runs from the repository root");
  assert.ok(joined("app").split("\n").every((c) => !/\bcd\b/.test(c)), "no command changes the directory");
  const r = runApp({ hasImage: true });
  assert.ok(r.calls.some((c) => /^cwd \S+ extract=1 root=\S+$/.test(c)), `the app ran with extract-and-run: ${r.calls.join(" | ")}`);
});

// @spec DESK-BLD-018
test("app names the repository root to the AppImage in COHOST_APP_ROOT", () => {
  const r = runApp({ hasImage: true });
  const line = r.calls.find((c) => c.startsWith("cwd "))!;
  const m = /^cwd (\S+) extract=1 root=(\S+)$/.exec(line);
  assert.ok(m, line);
  assert.equal(realpathSync(m![2]!), realpathSync(r.dir), "the variable is the directory the task ran in");
  assert.equal(m![2], m![1], "the variable is the directory the app starts in");
  assert.match(appTask("app").run.at(-1)!, /\bexec build\/app\/cohost\.AppImage/, "the app is still exec'd");
});

// @spec DESK-BLD-022
test("app sets the GPU renderer and the X11 backend inside WSL, keeps the caller's values and sets neither outside WSL", () => {
  const gfx = (r: ReturnType<typeof runApp>) => r.calls.find((c) => c.startsWith("gfx "));
  assert.equal(gfx(runApp({ hasImage: true, env: { WSL_DISTRO_NAME: "Ubuntu" } })), "gfx gallium=d3d12 gdk=x11");
  assert.equal(gfx(runApp({ hasImage: true, env: { WSL_DISTRO_NAME: "Ubuntu", GALLIUM_DRIVER: "llvmpipe", GDK_BACKEND: "wayland" } })), "gfx gallium=llvmpipe gdk=wayland");
  assert.equal(gfx(runApp({ hasImage: true })), "gfx gallium= gdk=");
});

// @spec DESK-BLD-010, DESK-BLD-016
test("app builds the UI, then the docs, then runs the app; a failed UI build stops it with that status and starts no app", () => {
  const ok = runApp({ hasImage: true });
  const at = (c: string) => ok.calls.findIndex((l) => l === c);
  assert.ok(at("mise run build:ui") >= 0 && at("mise run build:ui") < at("mise run docs:build"), ok.calls.join(" | "));
  assert.ok(at("mise run docs:build") < ok.calls.findIndex((l) => l.startsWith("app ")), ok.calls.join(" | "));
  const failed = runApp({ hasImage: true, uiExit: 3 });
  assert.equal(failed.status, 3);
  assert.ok(!failed.calls.some((l) => l.startsWith("app ") || l === "mise run docs:build" || l === "mise run app:build"), failed.calls.join(" | "));
});

// @spec DESK-BLD-017
test("app warns and goes on when the docs build fails", () => {
  const r = runApp({ hasImage: true, docsExit: 1, appExit: 5 });
  assert.ok(r.stderr.split("\n").includes("mise run app: the docs build failed (see above); starting the app anyway"), r.stderr);
  assert.ok(r.calls.some((l) => l.startsWith("app ")), "the app started");
  assert.equal(r.status, 5, "and the task's status is the app's");
  assert.ok(!runApp({ hasImage: true }).stderr.includes("the docs build failed"), "no warning when the docs build passes");
});

// @spec DESK-BLD-021, DEPLOY-TOOL-031
test("app builds the desktop audio helper before it runs the AppImage, and only warns, once, when that build fails", () => {
  const ok = runApp({ hasImage: true });
  const helper = ok.calls.findIndex((l) => l === "mise run build:helper");
  assert.ok(helper >= 0 && helper < ok.calls.findIndex((l) => l.startsWith("app ")), ok.calls.join(" | "));
  assert.ok(!ok.stderr.includes("helper build failed"), "no warning when the helper build passes");
  const r = runApp({ hasImage: true, helperExit: 101, appExit: 5 });
  const warnings = r.stderr.split("\n").filter((l) => l.startsWith("mise run app:"));
  assert.deepEqual(warnings, ["mise run app: the desktop audio helper build failed (see above); starting the app anyway, the helper shows as unavailable"]);
  assert.ok(r.calls.some((l) => l === "mise run app:build") && r.calls.some((l) => l.startsWith("app ")), "the app was built and started all the same");
  assert.equal(r.status, 5, "and the task's status is the app's");
});

// @spec DESK-BLD-001, DESK-BLD-007, DESK-BLD-009
test("app:build runs the build as the caller's user with the window feature, and its cache is not the host's target directory", () => {
  const run = joined("app:build");
  assert.match(run, /--user "\$\(id -u\):\$\(id -g\)"/, "no root-owned file is left in the checkout");
  assert.match(run, /build\/app\/cache/, "the container's cargo cache lives under build/");
  assert.match(run, /--volume "\$PWD:\/work:ro"/, "the checkout is read-only in the container");
  const writable = [...run.matchAll(/--volume "\$PWD([^"]*)"/g)].map((m) => m[1]!).filter((v) => !v.endsWith(":ro"));
  assert.deepEqual(writable, ["/build/app:/work/build/app", "/build/app/cache:/cache"], "only build/app is writable");
  assert.doesNotMatch(run, /\btarget\b(?!\/)|\$PWD\/target/, "the host's target/ is not the container's");
  const script = readRepo("scripts/app-build-in-container.sh");
  assert.match(script, /cargo tauri build\b[^\n]*--features window[^\n]*-- --locked/, "the window feature is on");
  assert.match(script, /--bundles appimage/, "the one bundle is the AppImage");
  assert.match(script, /--features window -- --locked$/m, "the lockfile is not written");
  assert.match(script, /CARGO_TARGET_DIR=\/cache\/target/);
  assert.match(script, /cohost\.AppImage/);
  assert.match(readRepo(".gitignore"), /^build\/$/m);
});

// @spec DESK-BLD-012
test("the AppImage build bundles no UI and no docs", () => {
  const script = readRepo("scripts/app-build-in-container.sh");
  assert.doesNotMatch(script, /dist-ui|vitepress|--config|resources/i);
  const conf = JSON.parse(readRepo("crates/cohost-desktop/tauri.conf.json")) as { build: Record<string, unknown>; bundle: { resources?: unknown } };
  assert.deepEqual(Object.keys(conf.build), [], "no frontend is named");
  assert.equal(conf.bundle.resources, undefined);
});

// @spec DESK-BLD-004
test("the container's Rust version is the toolchain file's and the rustup installer is checked against its checksum", () => {
  const dockerfile = readRepo("docker/app-build/Dockerfile");
  const toolchain = /channel\s*=\s*"(\d+\.\d+\.\d+)"/.exec(readRepo("rust-toolchain.toml"))?.[1];
  assert.ok(toolchain);
  assert.match(dockerfile, new RegExp(`^ARG RUST_VERSION=${toolchain.replace(/\./g, "\\.")}$`, "m"));
  assert.match(dockerfile, /sha256sum --check/, "the rustup installer is checked against its checksum");
});

/** The workflow's steps as `[name or uses, run]`, in order. */
function steps(): { uses?: string; run?: string; if?: string }[] {
  const text = readRepo(".github/workflows/app.yml");
  const out: { uses?: string; run?: string; if?: string }[] = [];
  for (const block of text.split(/^\s+- /m).slice(1)) {
    out.push({
      uses: /uses:\s*(\S+)/.exec(block)?.[1],
      run: /^\s*(?:- )?run:\s*(.+)$/m.exec(block)?.[1]?.trim(),
      if: /^\s*(?:if:)\s*(.+)$/m.exec(block)?.[1]?.trim(),
    });
  }
  return out;
}

// @spec DESK-BLD-013, DESK-BLD-014, DESK-BLD-015
test("CI builds the AppImage with mise run app:build and then smoke-starts it with mise run app:smoke", () => {
  const runs = steps().map((s) => s.run).filter((r): r is string => r !== undefined);
  assert.ok(runs.includes("mise run app:build"));
  assert.ok(runs.includes("mise run app:smoke"));
  assert.ok(runs.indexOf("mise run app:build") < runs.indexOf("mise run app:smoke"), "built before it is started");
  assert.ok(runs.every((r) => /^mise run \S+$/.test(r)), `every run step is one mise run: ${runs.join(" | ")}`);
  const smoke = task("app:smoke");
  assert.ok(smoke.depends.includes("build"), "the smoke start has the built workspace and UI the daemon needs");
  assert.deepEqual(smoke.run, ["tsx scripts/dev/app-smoke.ts"]);
});

// @spec DESK-BLD-013
test("the workflow's token may read the repository and nothing else", () => {
  const text = readRepo(".github/workflows/app.yml");
  assert.match(text, /^permissions:\n {2}contents: read\n/m);
  assert.doesNotMatch(text, /^\s*[\w-]+:\s*write\s*$/m);
});

// @spec DESK-BLD-014, DESK-BLD-015
test("the smoke script starts the AppImage only through the conformance daemon's test-run start", () => {
  const script = readRepo("scripts/dev/app-smoke.ts");
  assert.match(script, /startServer\(/, "the daemon starts it: a cleared environment, COHOST_TEST_ENV, COHOST_TEST_ROOT, a seeded store, free ports");
  assert.doesNotMatch(script, /\bspawn\(|execSync|DISPLAY/, "no other start, and no display is given");
  assert.equal(script.match(/execFileSync\(/g)?.length, 1, "one other process is the AppImage's own unpack");
  assert.equal(script.match(/spawnSync\(/g)?.length, 2, "the others are the AppImage file run with a bad argument and the build image's contents check");
  assert.match(script, /spawnSync\("docker", badArgumentDockerArgs\(/);
  assert.match(script, /spawnSync\("docker", imageContentsDockerArgs\(/);
  const daemon = readRepo("services/dashboard/test/conformance/daemon.ts");
  assert.match(daemon, /COHOST_TEST_ENV: "1"/);
  assert.match(daemon, /COHOST_TEST_ROOT: root/);
});

// @spec DESK-BLD-014, DESK-BLD-015
test("the smoke start fails unless /health answers 200, the headless warning is on standard error and SIGTERM ends it with 143", () => {
  const good = { health: 200, stderr: `cohost: ${HEADLESS_WARNING}: ${DISPLAY_CAUSE}: Failed to initialize GTK\n`, exit: { code: SIGTERM_STATUS, signal: null } };
  assert.deepEqual(smokeFailures(good), []);
  assert.equal(smokeFailures({ ...good, health: 503 }).length, 1);
  assert.equal(smokeFailures({ ...good, health: undefined }).length, 1);
  assert.equal(smokeFailures({ ...good, stderr: "cohost: something else\n" }).length, 1);
  assert.equal(smokeFailures({ ...good, exit: { code: 0, signal: null } }).length, 1);
  assert.equal(smokeFailures({ ...good, exit: { code: null, signal: "SIGKILL" } }).length, 1);
  assert.equal(smokeFailures({ health: 404, stderr: "", exit: { code: 1, signal: null } }).length, 3, "every failure is named");
});

// @spec DESK-BLD-009
test("the smoke start fails when the warning's cause is the windowless build's, or any cause but the window layer's display", () => {
  const exit = { code: SIGTERM_STATUS, signal: null };
  const windowless = smokeFailures({ health: 200, stderr: `cohost: ${HEADLESS_WARNING}: ${NO_WINDOW_LAYER_CAUSE}\n`, exit });
  assert.equal(windowless.length, 1);
  assert.match(windowless[0]!, /without the cargo feature window/);
  const other = smokeFailures({ health: 200, stderr: `cohost: ${HEADLESS_WARNING}: the window toolkit could not start: x\n`, exit });
  assert.equal(other.length, 1);
  assert.match(other[0]!, /did not try the display/);
});

// @spec DESK-BLD-003
test("the AppImage file run with extract-and-run and a bad argument must end with the usage line and status 2", () => {
  assert.deepEqual(badArgumentFailures({ status: 2, stderr: `cohost: unknown argument\n${USAGE_LINE}\n` }), []);
  assert.equal(badArgumentFailures({ status: 0, stderr: USAGE_LINE }).length, 1);
  assert.equal(badArgumentFailures({ status: 2, stderr: "" }).length, 1);
  assert.equal(badArgumentFailures({ status: null, stderr: "" }).length, 2);
  const args = badArgumentDockerArgs("/w/build/app/cohost.AppImage", "img:1", "1000:1000");
  assert.deepEqual(args.slice(0, 4), ["run", "--rm", "--user", "1000:1000"]);
  assert.ok(args.includes("APPIMAGE_EXTRACT_AND_RUN=1"), "extract-and-run, so no FUSE is needed");
  assert.equal(args.at(-2), "/w/build/app/cohost.AppImage", "the AppImage file is the program");
  assert.ok(!args.includes("sh") && !args.includes("/bin/sh"), "nothing wraps it");
  assert.ok(args.includes("/w/build/app:/w/build/app:ro"));
  // The usage text of the app is the one the check expects.
  assert.ok(readRepo("crates/cohost-desktop/src/args.rs").includes(`pub const USAGE: &str = "${USAGE_LINE}";`));
});

// @spec DESK-BLD-019, DESK-BLD-020
test("the build image, run as the caller, must run the Tauri CLI and hold no cargo registry", () => {
  assert.deepEqual(imageContentsFailures({ status: 0, stdout: "cli-runs\nno-registry\n" }), []);
  assert.equal(imageContentsFailures({ status: 1, stdout: "no-registry\n" }).length, 1, "the CLI is missing or does not run");
  assert.equal(imageContentsFailures({ status: 1, stdout: "cli-runs\n" }).length, 1, "a registry directory is in the image");
  assert.equal(imageContentsFailures({ status: null, stdout: "" }).length, 2, "nothing ran");
  const args = imageContentsDockerArgs("img:1", "1000:1000");
  assert.deepEqual(args.slice(0, 5), ["run", "--rm", "--user", "1000:1000", "img:1"]);
  const script = args.at(-1) ?? "";
  assert.match(script, /cargo tauri --version/, "the CLI is run, not only found");
  assert.match(script, /\/opt\/cargo\/registry/, "the registry directory is the one the install would have left");
  assert.match(script, /! -e/, "it must not exist");
});

// @spec DESK-BLD-012
test("an unpacked AppImage carries no dashboard UI bundle and no docs site", () => {
  assert.deepEqual(siteFiles(["usr/bin/cohost", "usr/lib/libwebkit2gtk-4.1.so.0", "usr/share/icons/cohost.png", "AppRun"]), []);
  assert.deepEqual(siteFiles(["usr/bin/cohost", "dist-ui/index.html"]), ["dist-ui/index.html"]);
  assert.ok(siteFiles(["usr/share/cohost/dist-ui/assets/a.js"]).length === 1);
  assert.ok(siteFiles(["usr/share/docs/.vitepress/dist/index.html"]).length >= 1);
  assert.ok(siteFiles(["usr/share/avatar.html"]).length === 1);
});

// @spec DESK-BLD-014, DESK-BLD-003
test("the wrapper that stands in for the AppImage runs it unpacked in the build image with the daemon's environment, and execs docker", () => {
  const dir = mkdtempSync(join(tmpdir(), "app-wrapper-"));
  const image = join(dir, "it's an image.AppImage");
  const wrapper = join(dir, "cohost");
  writeFileSync(wrapper, wrapperScript(image, "cohost-app-build:0123456789abcdef"));
  chmodSync(wrapper, 0o755);
  assert.match(readFileSync(wrapper, "utf8"), /^exec docker run /m);
  // Docker is never run here: the script is read, not executed.
  const text = readFileSync(wrapper, "utf8");
  assert.ok(text.indexOf('PATH="/usr/bin:/bin:$PATH"') < text.indexOf("exec docker run"), "the system directories come before the daemon's fake directory");
  for (const part of ["--network host", '--user "$(id -u):$(id -g)"', "--env APPIMAGE_EXTRACT_AND_RUN=1", "--env HOME=/home/cohost-smoke", "cohost-app-build:0123456789abcdef", `'${dir}/it'\\''s an image.AppImage'`, '"$@"']) assert.ok(text.includes(part), part);
  assert.ok(text.includes('--volume "$TMPDIR:$TMPDIR"') && text.includes(":ro"), "the daemon's work directory is visible and the AppImage's directory is read-only");
  assert.ok(!text.includes(`'${tmpdir()}':'${tmpdir()}'`), "not the whole temporary directory");
  assert.ok(text.includes(" /bin/sh -c "), "the shell is named by path: the daemon's PATH holds none");
  assert.match(text, /--appimage-extract[^\n]*mkdir -p squashfs-root\/usr\/bin squashfs-root\/usr\/sbin squashfs-root\/usr\/games squashfs-root\/bin squashfs-root\/sbin[^\n]*dirname readlink[^\n]*PATH="\$d\/squashfs-root\/usr\/bin:\$P" exec \/bin\/bash "\$d\/squashfs-root\/AppRun" "\$@"/, "the AppImage is unpacked and its AppRun run");
  assert.ok(text.includes('--env PATH="$APP_PATH"') && text.includes('APP_PATH="$PATH"\nPATH='), "the app gets the daemon's PATH, not the system's");
  assert.match(text, /PATH\|HOME\|/, "the daemon's HOME, its temporary directory, is not the container's home");
  assert.match(text, /--env \$name/, "every variable of the daemon's environment is passed by name, never by value on a command line");
  assert.equal(imageTag(Buffer.from("FROM x\n")), "cohost-app-build:" + createHash("sha256").update("FROM x\n").digest("hex").slice(0, 16));
});

// @spec DESK-BLD-002
test("an AppImage bundles the webview when its tree holds WebKitGTK and JavaScriptCore", () => {
  assert.ok(bundlesWebview(["usr/bin/cohost", "usr/lib/libwebkit2gtk-4.1.so.0", "usr/lib/x86_64-linux-gnu/libjavascriptcoregtk-4.1.so.0"]));
  assert.ok(!bundlesWebview(["usr/bin/cohost", "usr/lib/libwebkit2gtk-4.1.so.0"]));
  assert.ok(!bundlesWebview(["usr/bin/cohost"]));
});
