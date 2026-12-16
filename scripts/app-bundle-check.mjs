#!/usr/bin/env node
// Checks the installed app's AppImage (`mise run app:bundle:check`): unpacks it into a new temporary directory with its own
// `--appimage-extract` and fails, naming each path, unless every resource and the desktop audio helper is where the installed layout looks
// for it (dashboard-server DSRV-LOC-023): usr/lib/cohost beside usr/bin, and unless GStreamer's bundled plugins and their launcher hook are there. The development overlay must be absent, and every application
// image the bundled Compose file names must be pinned by digest. With `--dir <unpacked>` it checks an unpacked tree instead.
// Usage: node scripts/app-bundle-check.mjs [<AppImage> | --dir <unpacked>]   @spec DESK-BLD-025, DESK-BLD-030
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const RESOURCES = "usr/lib/cohost";
/** Files and folders (a trailing `/`) the unpacked AppImage must hold. */
const REQUIRED = [
  `${RESOURCES}/ui/index.html`,
  `${RESOURCES}/docs/index.html`,
  `${RESOURCES}/seed/`,
  `${RESOURCES}/compose/docker-compose.yml`,
  `${RESOURCES}/compose/docker-compose.gpu.yml`,
  `${RESOURCES}/docker/tts-pocket/entrypoint.sh`,
  `${RESOURCES}/docker/stt-nemotron/`,
  `${RESOURCES}/docker/stt-kyutai/`,
  "usr/bin/cohost",
  "usr/bin/cohost-desktop-audio",
  // DESK-BLD-030: the GStreamer plugins a clip plays through, and the launcher hook that names their folder as GStreamer's only plugin path.
  "usr/lib/gstreamer-1.0/libgstcoreelements.so",
  "usr/lib/gstreamer-1.0/libgstautodetect.so",
  "usr/lib/gstreamer-1.0/libgstpulseaudio.so",
  "usr/lib/gstreamer-1.0/libgstwavparse.so",
  "usr/lib/gstreamer-1.0/libgstplayback.so",
  "apprun-hooks/linuxdeploy-plugin-gstreamer.sh",
];
/** An application image, published by the release workflow; any other image is an infrastructure or engine image. */
const APPLICATION_IMAGE = /ghcr\.io\/codercoco-studios\/cohost-[a-z0-9-]+(?:[:@][^\s}]*)?/g;
const DIGEST_PINNED = /@sha256:[0-9a-f]{64}$/;

/** Every path under `dir`, relative, folders included. */
function walk(dir, at = "") {
  return readdirSync(join(dir, at), { withFileTypes: true }).flatMap((e) => {
    const p = at ? `${at}/${e.name}` : e.name;
    return e.isDirectory() ? [p, ...walk(dir, p)] : [p];
  });
}

/** What is wrong with the unpacked AppImage at `dir`, one line per path; empty when nothing is. */
export function bundleProblems(dir) {
  const out = [];
  for (const p of REQUIRED) {
    const path = join(dir, p);
    const folder = p.endsWith("/");
    if (!existsSync(path) || statSync(path).isDirectory() !== folder) out.push(`${p}: missing`);
  }
  for (const p of walk(dir)) if (p.split("/").at(-1) === "docker-compose.build.yml") out.push(`${p}: the development overlay is bundled`);
  const compose = join(dir, `${RESOURCES}/compose/docker-compose.yml`);
  if (existsSync(compose)) {
    for (const m of readFileSync(compose, "utf8").matchAll(/^\s*image:\s*(.+?)\s*$/gm)) {
      const ref = m[1].replace(/\s+#.*$/, "").replace(/^(["'])(.*)\1$/, "$2");
      // An application image anywhere in the value, a variable's default included, must be the whole value and pinned by digest.
      const named = ref.match(APPLICATION_IMAGE) ?? [];
      if (named.length > 0 && !(named.length === 1 && named[0] === ref && DIGEST_PINNED.test(ref))) {
        out.push(`${RESOURCES}/compose/docker-compose.yml: ${ref} is not pinned by digest`);
      }
    }
  }
  return out;
}

function main(args) {
  let dir;
  let scratch;
  if (args[0] === "--dir" && args[1]) {
    dir = resolve(args[1]);
  } else {
    const image = resolve(args[0] ?? "");
    if (!args[0] || !existsSync(image)) {
      console.error(`app:bundle:check: no AppImage at ${args[0] ?? "(none given)"}`);
      return 1;
    }
    scratch = mkdtempSync(join(tmpdir(), "cohost-bundle-"));
    const r = spawnSync(image, ["--appimage-extract"], { cwd: scratch, stdio: ["ignore", "ignore", "inherit"] });
    if (r.status !== 0) {
      console.error(`app:bundle:check: ${image} --appimage-extract failed (${r.error?.message ?? `status ${r.status}`})`);
      rmSync(scratch, { recursive: true, force: true });
      return 1;
    }
    dir = join(scratch, "squashfs-root");
  }
  const problems = bundleProblems(dir);
  if (scratch) rmSync(scratch, { recursive: true, force: true });
  for (const p of problems) console.error(`app:bundle:check: ${p}`);
  if (problems.length === 0) console.log("app:bundle:check: every resource and the helper are in place");
  return problems.length === 0 ? 0 : 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) process.exit(main(process.argv.slice(2)));
