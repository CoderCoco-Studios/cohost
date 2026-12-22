// The installed app's AppImage (desktop-app design, "The installed app"; specs DESK-BLD-023 to DESK-BLD-025): `mise run app:bundle` stages
// the resources into build/app/resources/ (scripts/app-bundle-stage.mjs) and builds the AppImage with them and the desktop audio helper in
// the app build container (scripts/app-bundle-in-container.sh); `mise run app:bundle:check` unpacks it and checks every resource
// (scripts/app-bundle-check.mjs). The scripts run here over temporary trees; the container build itself runs in CI's release workflow.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { readRepo, repoRoot, task } from "./helpers/mise.js";

const STAGE = join(repoRoot, "scripts/app-bundle-stage.mjs");
const CHECK = join(repoRoot, "scripts/app-bundle-check.mjs");
const DIGEST = `sha256:${"0123456789abcdef".repeat(4)}`;

const put = (root: string, files: Record<string, string>): void => {
  for (const [rel, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, rel)), { recursive: true });
    writeFileSync(join(root, rel), text);
  }
};

/** A checkout holding what the staging reads, with a release Compose file at its default path. */
function checkout(over: Record<string, string> = {}): string {
  const root = mkdtempSync(join(tmpdir(), "cohost-bundle-root-"));
  put(root, {
    "Cargo.toml": '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "1.2.3"\n\n[workspace.dependencies]\nx = { version = "9.9.9" }\n',
    "services/dashboard/dist-ui/index.html": "<html>ui</html>",
    "services/dashboard/dist-ui/assets/app.js": "1",
    "docs/.vitepress/dist/index.html": "<html>docs</html>",
    "config/config.example.yaml": "a: 1\n",
    "config/secrets.example.yaml": "b: 2\n",
    "config/config.yaml": "not a seed\n",
    "build/release/docker-compose.yml": `services:\n  chat:\n    image: ghcr.io/codercoco-studios/cohost-chat:1.2.3@${DIGEST}\n`,
    "docker-compose.yml": "services: {}\n",
    "docker-compose.gpu.yml": "services: {}\n",
    "docker-compose.build.yml": "services: {}\n",
    "docker/tts-pocket/entrypoint.sh": "#!/bin/sh\n",
    "docker/tts-pocket/Dockerfile": "FROM scratch\n",
    "docker/stt-nemotron/Dockerfile": "FROM scratch\n",
    "docker/stt-kyutai/Dockerfile": "FROM scratch\n",
    "docker/stt-kyutai/stt.toml": "[x]\n",
    "docker/stt-kyutai/docker-compose.build.yml": "services: {}\n",
    "docker/app-build/Dockerfile": "FROM scratch\n",
    ...over,
  });
  return root;
}

const stage = (root: string, args: string[] = [], env: Record<string, string> = {}) =>
  spawnSync(process.execPath, [STAGE, ...args], { cwd: root, encoding: "utf8", env: { ...process.env, COHOST_BUNDLE_COMPOSE: "", ...env } });
const staged = (root: string, rel: string): string | undefined => {
  const p = join(root, "build/app/resources", rel);
  return existsSync(p) ? readFileSync(p, "utf8") : undefined;
};

// @spec DESK-BLD-023
test("the staging copies the UI, the docs, the example seeds, the release Compose file, the GPU overlay and the engines' container files", () => {
  const root = checkout();
  const r = stage(root);
  assert.equal(r.status, 0, r.stderr);
  assert.equal(staged(root, "ui/index.html"), "<html>ui</html>");
  assert.equal(staged(root, "ui/assets/app.js"), "1");
  assert.equal(staged(root, "docs/index.html"), "<html>docs</html>");
  assert.equal(staged(root, "seed/config.example.yaml"), "a: 1\n");
  assert.equal(staged(root, "seed/secrets.example.yaml"), "b: 2\n");
  assert.equal(staged(root, "seed/config.yaml"), undefined, "only the example files are seeds");
  assert.match(staged(root, "compose/docker-compose.yml") ?? "", /cohost-chat:1\.2\.3@sha256:/, "the default Compose file is the release's");
  assert.equal(staged(root, "compose/docker-compose.gpu.yml"), "services: {}\n");
  assert.equal(staged(root, "docker/tts-pocket/entrypoint.sh"), "#!/bin/sh\n");
  assert.equal(staged(root, "docker/tts-pocket/Dockerfile"), undefined, "tts-pocket's image is built from a Git URL: only its entrypoint travels");
  assert.equal(staged(root, "docker/stt-nemotron/Dockerfile"), "FROM scratch\n");
  assert.equal(staged(root, "docker/stt-kyutai/stt.toml"), "[x]\n");
  assert.equal(staged(root, "docker/app-build/Dockerfile"), undefined);
});

// @spec DESK-BLD-023
test("the staging never copies the development overlay, and a new run replaces the folder", () => {
  const root = checkout();
  put(root, { "build/app/resources/stale.txt": "old" });
  assert.equal(stage(root).status, 0);
  const bundled = spawnSync("find", [join(root, "build/app/resources"), "-name", "docker-compose.build.yml"], { encoding: "utf8" }).stdout;
  assert.equal(bundled, "", "no development overlay, wherever it sits");
  assert.equal(staged(root, "stale.txt"), undefined, "the folder is new");
});

// @spec DESK-BLD-023
test("the Compose file is the one COHOST_BUNDLE_COMPOSE names when it is set", () => {
  const root = checkout({ "elsewhere/compose.yml": "services: {other: {}}\n" });
  assert.equal(stage(root, [], { COHOST_BUNDLE_COMPOSE: "elsewhere/compose.yml" }).status, 0);
  assert.equal(staged(root, "compose/docker-compose.yml"), "services: {other: {}}\n");
  const abs = join(mkdtempSync(join(tmpdir(), "cohost-bundle-compose-")), "release.yml");
  writeFileSync(abs, "services: {abs: {}}\n");
  assert.equal(stage(root, [], { COHOST_BUNDLE_COMPOSE: abs }).status, 0, "an absolute path is taken as it is");
  assert.equal(staged(root, "compose/docker-compose.yml"), "services: {abs: {}}\n");
});

// @spec DESK-BLD-023
test("a missing source fails the staging, naming it, and leaves no staged folder", () => {
  const root = checkout();
  put(root, { "build/app/resources/old.txt": "x" });
  for (const gone of ["build/release/docker-compose.yml", "docs/.vitepress/dist/index.html", "docker/stt-kyutai/stt.toml"]) {
    spawnSync("rm", ["-rf", join(root, gone === "docker/stt-kyutai/stt.toml" ? "docker/stt-kyutai" : gone)]);
  }
  const r = stage(root);
  assert.equal(r.status, 1);
  for (const named of ["build/release/docker-compose.yml", "docs/.vitepress/dist/index.html", "docker/stt-kyutai"]) assert.match(r.stderr, new RegExp(named.replace(/\./g, "\\.")), r.stderr);
  assert.ok(!existsSync(join(root, "build/app/resources")), "nothing is left staged");
  const noSeeds = checkout();
  spawnSync("rm", ["-rf", join(noSeeds, "config")]);
  assert.match(stage(noSeeds).stderr, /config\/\*\.example\.\*/);
});

// @spec DESK-BLD-024
test("the AppImage is named by the workspace version", () => {
  const r = stage(checkout(), ["--version"]);
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout, "1.2.3\n", "the [workspace.package] version, not a dependency's");
  assert.equal(stage(repoRoot, ["--version"]).stdout.trim(), /^\[workspace\.package\]\nversion = "([^"]+)"/m.exec(readRepo("Cargo.toml"))?.[1]);
});

/** An unpacked AppImage holding what the installed layout reads, the Compose file's application images pinned by digest. */
function unpacked(over: Record<string, string> = {}): string {
  const dir = mkdtempSync(join(tmpdir(), "cohost-bundle-tree-"));
  put(dir, {
    "usr/bin/cohost": "",
    "usr/bin/cohost-desktop-audio": "",
    "usr/lib/cohost/ui/index.html": "",
    "usr/lib/cohost/docs/index.html": "",
    "usr/lib/cohost/seed/config.example.yaml": "",
    "usr/lib/cohost/compose/docker-compose.yml": `services:\n  chat:\n    image: ghcr.io/codercoco-studios/cohost-chat:1.2.3@${DIGEST}\n  redis:\n    image: redis:8.10.3-alpine\n  kyutai:\n    image: cohost-stt-kyutai:0.6.4-\${COHOST_VERSION:?unset}\n`,
    "usr/lib/cohost/compose/docker-compose.gpu.yml": "",
    "usr/lib/cohost/docker/tts-pocket/entrypoint.sh": "",
    "usr/lib/cohost/docker/stt-nemotron/Dockerfile": "",
    "usr/lib/cohost/docker/stt-kyutai/Dockerfile": "",
    "usr/lib/gstreamer-1.0/libgstcoreelements.so": "",
    "usr/lib/gstreamer-1.0/libgstautodetect.so": "",
    "usr/lib/gstreamer-1.0/libgstpulseaudio.so": "",
    "usr/lib/gstreamer-1.0/libgstwavparse.so": "",
    "usr/lib/gstreamer-1.0/libgstplayback.so": "",
    "apprun-hooks/linuxdeploy-plugin-gstreamer.sh": "",
    ...over,
  });
  return dir;
}
const check = (args: string[]) => spawnSync(process.execPath, [CHECK, ...args], { encoding: "utf8" });
const problems = (r: ReturnType<typeof check>): string[] => r.stderr.split("\n").filter(Boolean);

// @spec DESK-BLD-025
test("the check passes a whole tree, whose infrastructure and engine images need no digest", () => {
  const r = check(["--dir", unpacked()]);
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(problems(r), []);
  const spaced = join(mkdtempSync(join(tmpdir(), "cohost bundle é ")), "check.mjs");
  writeFileSync(spaced, readFileSync(CHECK));
  const empty = mkdtempSync(join(tmpdir(), "cohost-bundle-empty-"));
  assert.equal(spawnSync(process.execPath, [spaced, "--dir", empty], { encoding: "utf8" }).status, 1, "the check runs from a path with a space");
});

// @spec DESK-BLD-025, DESK-BLD-030
test("the check names each missing resource, a missing helper, a missing GStreamer plugin or hook, the development overlay and an application image without a digest", () => {
  const dir = unpacked({
    "usr/lib/cohost/docker/stt-kyutai/docker-compose.build.yml": "",
    "usr/lib/cohost/compose/docker-compose.yml": `services:\n  chat:\n    image: "ghcr.io/codercoco-studios/cohost-chat:1.2.3@${DIGEST}" # pinned\n  tools:\n    image: ghcr.io/codercoco-studios/cohost-tools\n  eyes:\n    image: \${EYES_IMAGE:-ghcr.io/codercoco-studios/cohost-eyes:1.2.3}\n  cortex:\n    image: ghcr.io/codercoco-studios/cohost-cortex:\${COHOST_VERSION:?COHOST_VERSION is unset}\n  memory:\n    image: ghcr.io/codercoco-studios/cohost-memory:1.2.3@sha256:abc\n`,
  });
  for (const gone of ["usr/bin/cohost-desktop-audio", "usr/lib/cohost/docs", "usr/lib/cohost/seed", "usr/lib/gstreamer-1.0/libgstautodetect.so", "apprun-hooks/linuxdeploy-plugin-gstreamer.sh"]) spawnSync("rm", ["-rf", join(dir, gone)]);
  const r = check(["--dir", dir]);
  assert.equal(r.status, 1);
  assert.deepEqual(problems(r).toSorted(), [
    "app:bundle:check: apprun-hooks/linuxdeploy-plugin-gstreamer.sh: missing",
    "app:bundle:check: usr/bin/cohost-desktop-audio: missing",
    "app:bundle:check: usr/lib/cohost/compose/docker-compose.yml: ${EYES_IMAGE:-ghcr.io/codercoco-studios/cohost-eyes:1.2.3} is not pinned by digest",
    "app:bundle:check: usr/lib/cohost/compose/docker-compose.yml: ghcr.io/codercoco-studios/cohost-cortex:${COHOST_VERSION:?COHOST_VERSION is unset} is not pinned by digest",
    "app:bundle:check: usr/lib/cohost/compose/docker-compose.yml: ghcr.io/codercoco-studios/cohost-memory:1.2.3@sha256:abc is not pinned by digest",
    "app:bundle:check: usr/lib/cohost/compose/docker-compose.yml: ghcr.io/codercoco-studios/cohost-tools is not pinned by digest",
    "app:bundle:check: usr/lib/cohost/docker/stt-kyutai/docker-compose.build.yml: the development overlay is bundled",
    "app:bundle:check: usr/lib/cohost/docs/index.html: missing",
    "app:bundle:check: usr/lib/cohost/seed/: missing",
    "app:bundle:check: usr/lib/gstreamer-1.0/libgstautodetect.so: missing",
  ]);
  const fileForFolder = unpacked();
  spawnSync("rm", ["-rf", join(fileForFolder, "usr/lib/cohost/docker/stt-nemotron")]);
  put(fileForFolder, { "usr/lib/cohost/docker/stt-nemotron": "" });
  assert.deepEqual(problems(check(["--dir", fileForFolder])), ["app:bundle:check: usr/lib/cohost/docker/stt-nemotron/: missing"]);
});

// @spec DESK-BLD-025
test("the check unpacks the AppImage itself with --appimage-extract in a temporary directory, and fails when that fails or there is none", () => {
  const tree = unpacked();
  const bin = mkdtempSync(join(tmpdir(), "cohost-bundle-img-"));
  const image = join(bin, "cohost-1.2.3-x86_64.AppImage");
  writeFileSync(image, `#!/bin/sh\nset -e\n[ "$1" = --appimage-extract ] || exit 9\necho "$PWD" > ${JSON.stringify(join(bin, "cwd"))}\ncp -r ${JSON.stringify(tree)} squashfs-root\n`);
  chmodSync(image, 0o755);
  const r = check([image]);
  assert.equal(r.status, 0, r.stderr);
  const cwd = readFileSync(join(bin, "cwd"), "utf8").trim();
  assert.ok(cwd.startsWith(tmpdir()) && cwd !== bin, `unpacked in its own temporary directory: ${cwd}`);
  assert.ok(!existsSync(cwd), "which is removed afterwards");
  writeFileSync(image, "#!/bin/sh\nexit 3\n");
  assert.match(check([image]).stderr, /--appimage-extract failed/);
  assert.match(check([join(bin, "absent.AppImage")]).stderr, /no AppImage at/);
});

// @spec DESK-BLD-023, DESK-BLD-024
test("app:bundle builds the UI and the docs, stages, then builds in the app build container with the checkout read-only, stopping at any failure", () => {
  const t = task("app:bundle");
  assert.deepEqual(t.run.slice(0, 3), ["mise run build:ui", "mise run docs:build", "node scripts/app-bundle-stage.mjs"], "no failure is only warned of");
  const build = t.run[3]!;
  assert.match(build, /^set -eu$/m);
  assert.match(build, /name="cohost-\$\(node scripts\/app-bundle-stage\.mjs --version\)-x86_64\.AppImage"/);
  assert.match(build, /cohost-app-build:\$\(sha256sum docker\/app-build\/Dockerfile/, "the same image as app:build");
  assert.match(build, /--user "\$\(id -u\):\$\(id -g\)"/);
  const writable = [...build.matchAll(/--volume "\$PWD([^"]*)"/g)].map((m) => m[1]!).filter((v) => !v.endsWith(":ro"));
  assert.deepEqual(writable, ["/build/app:/work/build/app", "/build/app/cache:/cache"], "only build/app is writable");
  assert.match(build, /--volume "\$PWD:\/work:ro"/);
  assert.match(build, /scripts\/app-bundle-in-container\.sh "\$name"/);
  assert.match(build, /test -f "build\/app\/\$name"$/m);
  assert.equal(t.depends.length, 0);
});

// @spec DESK-BLD-024
test("the container build makes the helper an external program and merges the staged folder in as the bundle's resources", () => {
  const script = readRepo("scripts/app-bundle-in-container.sh");
  assert.equal(statSync(join(repoRoot, "scripts/app-bundle-in-container.sh")).mode & 0o111, 0o111, "the container runs it as a program");
  assert.match(script, /^cargo build --release --locked -p cohost-desktop-audio$/m, "the helper is built in the app's container");
  assert.match(script, /cohost-desktop-audio-x86_64-unknown-linux-gnu/, "named with the target triple the bundler expects");
  const conf = JSON.parse(/<<'EOF'\n([\s\S]*?)\nEOF/.exec(script)![1]!) as { bundle: { resources: Record<string, string>; externalBin: string[] } };
  assert.deepEqual(conf.bundle.resources, { "/work/build/app/resources/": "" }, "the folder's contents are the resources folder, structure kept");
  assert.deepEqual(conf.bundle.externalBin, ["/work/build/app/bundle/bin/cohost-desktop-audio"]);
  assert.match(script, /cp "\$CARGO_TARGET_DIR\/release\/cohost-desktop-audio" "\$bundle\/bin\/cohost-desktop-audio-x86_64-unknown-linux-gnu"/);
  assert.match(script, /^cargo tauri build --ci --bundles appimage --features window --config "\$bundle\/tauri\.bundle\.json" -- --locked$/m);
  assert.match(script, /cp "\$built" "\/work\/build\/app\/\$name"/);
  const product = (JSON.parse(readRepo("crates/cohost-desktop/tauri.conf.json")) as { productName: string }).productName;
  assert.equal(product, "cohost", "the bundler puts resources at usr/lib/<productName>, which the installed layout reads as usr/lib/cohost");
});

// @spec DESK-BLD-025
test("app:bundle:check checks the AppImage app:bundle writes", () => {
  assert.equal(task("app:bundle:check").run[0], 'node scripts/app-bundle-check.mjs "build/app/cohost-$(node scripts/app-bundle-stage.mjs --version)-x86_64.AppImage"');
});

// @spec DESK-BLD-031
test("app:bundle:check then opens the same AppImage's window on a clean ubuntu:24.04 and fails unless it stays open", () => {
  assert.deepEqual(task("app:bundle:check").run.slice(1), ['scripts/app-window-smoke.sh "build/app/cohost-$(node scripts/app-bundle-stage.mjs --version)-x86_64.AppImage"']);
  const script = readRepo("scripts/app-window-smoke.sh");
  assert.match(script, /docker run --rm -i .*-v "\$image:\/cohost\.AppImage:ro" ubuntu:24\.04 sh -s/);
  assert.match(script, /APPIMAGE_EXTRACT_AND_RUN=1/);
  assert.match(script, /xvfb-run -a \/cohost\.AppImage/);
  assert.match(script, /seq 60/, "60 seconds to answer /health");
  assert.match(script, /^sleep 20$/m, "20 seconds with the window open");
  assert.ok(script.includes("the window cannot be opened, so the app runs without one"), "the headless warning fails the smoke");
  assert.ok(script.includes('cat /tmp/err >&2'), "a failure prints the app's standard error");
});

// @spec DEPLOY-HOST-008, DESK-BLD-031
test("the What you need page tells the user to install exactly the host libraries the window smoke installs", () => {
  const libraries = /^HOST_LIBRARIES="([^"]+)"$/m.exec(readRepo("scripts/app-window-smoke.sh"))![1]!;
  assert.deepEqual(libraries.split(" "), ["libegl1", "libgles2", "libgl1", "libgbm1", "libdrm2", "libx11-6", "libx11-xcb1", "libxcb1", "libwayland-client0", "libfontconfig1", "libfreetype6", "libharfbuzz0b", "libfribidi0", "libexpat1"]);
  for (const page of ["docs/guide/install/prerequisites.md", "mintlify/guide/install/prerequisites.mdx"]) {
    assert.ok(readRepo(page).includes(`\`sudo apt install ${libraries}\``), `${page} names the same packages`);
  }
});
