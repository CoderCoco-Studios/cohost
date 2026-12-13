#!/usr/bin/env node
// Copies the files the services read at run time, built output only, into <dest> (`mise run stage:runtime` passes build/runtime),
// at their paths under the workspace root: the dist of every project under packages/ and services/ but the ones that hold no TypeScript
// program, three asset directories and the
// run-time files of build/native. The Dockerfile's `runtime` stage copies <dest> over the production dependencies.
// Usage: node scripts/stage-runtime.mjs <dest>   @spec DEPLOY-TOOL-028
import { cpSync, existsSync, mkdirSync, readdirSync, rmSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";

/** Projects with a package.json and no TypeScript program, so no dist: the dashboard package is the Rust server's UI and tests. */
const NO_PROGRAM = ["services/dashboard"];

/** Directories the built code reads by position (bus loads its addon, chat its proto, ears its VAD model), copied whole. */
const ASSET_DIRECTORIES = ["packages/bus/native", "services/chat/proto", "services/ears/models"];

const dest = process.argv[2];
if (!dest) { console.error("usage: stage-runtime.mjs <dest>"); process.exit(2); }

// Under dist only: declarations, source maps, incremental-build state, and the compiled-test directories next to the output.
const leftOutOfDist = (distDir, path) => {
  const name = path.slice(path.lastIndexOf(sep) + 1);
  if (/\.d\.[mc]?ts$|\.d\.[mc]?ts\.map$|\.[mc]?js\.map$|\.tsbuildinfo$/.test(name)) return true;
  const [top] = relative(distDir, path).split(sep);
  return top.startsWith("test-") && statSync(join(distDir, top)).isDirectory();
};

const copyTo = (from, to, keep = () => true) => cpSync(from, join(dest, to), { recursive: true, filter: (path) => keep(path) });

rmSync(dest, { recursive: true, force: true });
mkdirSync(dest, { recursive: true });
for (const group of ["packages", "services"]) {
  for (const entry of readdirSync(group, { withFileTypes: true })) {
    if (!entry.isDirectory() || !existsSync(join(group, entry.name, "package.json"))) continue;
    if (NO_PROGRAM.includes(`${group}/${entry.name}`)) continue;
    const dist = join(group, entry.name, "dist");
    if (!existsSync(dist)) { console.error(`stage-runtime: the project ${group}/${entry.name} has a package.json and no dist (was it built?)`); process.exit(1); }
    copyTo(dist, dist, (path) => !leftOutOfDist(dist, path));
  }
}
for (const dir of ASSET_DIRECTORIES) {
  if (!existsSync(dir)) { console.error(`stage-runtime: the asset directory ${dir} does not exist`); process.exit(1); }
  copyTo(dir, dir);
}
if (!existsSync("build/native")) { console.error("stage-runtime: the directory build/native does not exist"); process.exit(1); }
for (const file of readdirSync("build/native")) if (/\.(node|js)$/.test(file)) copyTo(join("build/native", file), join("build/native", file));
