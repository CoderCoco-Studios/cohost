// The AppImage's smoke start (desktop-app DESK-BLD-014, DESK-BLD-015; the build image's check DESK-BLD-019, DESK-BLD-020), the last step of CI's app job and `mise run app:smoke`: starts
// build/app/cohost.AppImage with no display as a test run over a seeded test root, exactly as the conformance suite starts the server (its
// daemon: a cleared environment, a temporary data directory seeded from config/, free ports, `COHOST_TEST_ENV` and `COHOST_TEST_ROOT`, a fake
// `docker`), then checks `GET /health`, the headless warning and its display cause on standard error, and the status of a stop by SIGTERM; the
// AppImage's bundled libraries and that it holds no UI or docs site; and that the AppImage file, run with extract-and-run, answers a bad
// argument with the usage line and status 2; and that the build image runs the Tauri CLI as the caller's user and holds no cargo registry (DESK-BLD-019, DESK-BLD-020). Exits 1 with every reason when one fails. It never starts the app any other way, so the app resolves no default location and builds no real Docker executor.
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { badArgumentDockerArgs, badArgumentFailures, bundlesWebview, imageContentsDockerArgs, imageContentsFailures, imageTag, missingMediaFramework, siteFiles, smokeFailures, wrapperScript } from "./app-smoke-checks.js";

const repo = fileURLToPath(new URL("../../", import.meta.url));
const appImage = process.argv[2] ?? join(repo, "build/app/cohost.AppImage");
if (!existsSync(appImage)) {
  console.error(`app-smoke: ${appImage} does not exist; run \`mise run app:build\` first`);
  process.exit(1);
}

console.log(`app-smoke: ${appImage} is ${(statSync(appImage).size / 1048576).toFixed(1)} MiB`);
const imageName = (): string => imageTag(readFileSync(join(repo, "docker/app-build/Dockerfile")));
const work = mkdtempSync(join(tmpdir(), "app-smoke-"));
const wrapper = join(work, "cohost");
writeFileSync(wrapper, wrapperScript(appImage, imageName()));
chmodSync(wrapper, 0o755);
// The daemon reads the binary's name when it is loaded, so it is named first and loaded after.
process.env.COHOST_APP_BIN = wrapper;
const { startServer } = await import("../../services/dashboard/test/conformance/daemon.js");

/** Runs a program of the system with no display and a minimal environment; its standard output, or "" when it fails. */
function run(program: string, args: string[], cwd: string, env: Record<string, string> = {}): string {
  try {
    return execFileSync(program, args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], env: { PATH: "/usr/bin:/bin", ...env } });
  } catch {
    return "";
  }
}

/** The AppImage unpacked below the work directory: its files as paths below its root (DESK-BLD-002). */
function unpackedFiles(): string[] {
  const into = join(work, "unpacked");
  mkdirSync(into);
  run(appImage, ["--appimage-extract"], into, { APPIMAGE_EXTRACT_AND_RUN: "1" });
  const root = join(into, "squashfs-root");
  return existsSync(root) ? readdirSync(root, { recursive: true }).map(String) : [];
}

let failures: string[];
try {
  const files = unpackedFiles();
  // DESK-BLD-003: the AppImage file itself, run with extract-and-run in the build image, answers a bad argument before it needs anything else.
  const user = `${process.getuid?.() ?? 0}:${process.getgid?.() ?? 0}`;
  const bad = spawnSync("docker", badArgumentDockerArgs(appImage, imageName(), user), { encoding: "utf8", timeout: 120_000 });
  // DESK-BLD-019, DESK-BLD-020: the build image runs the Tauri CLI as the caller and holds no cargo registry of its install.
  const contents = spawnSync("docker", imageContentsDockerArgs(imageName(), user), { encoding: "utf8", timeout: 120_000 });
  const server = await startServer();
  let health: number | undefined;
  try {
    health = (await fetch(`http://127.0.0.1:${server.port}/health`, { signal: AbortSignal.timeout(10_000) })).status;
  } catch (e) {
    console.error(`app-smoke: GET /health failed: ${String(e)}`);
  }
  const exit = await server.stop();
  const stderr = server.stderr.join("");
  failures = smokeFailures({ health, stderr, exit });
  if (!bundlesWebview(files)) failures.push("the AppImage bundles no WebKitGTK and JavaScriptCore libraries");
  for (const f of missingMediaFramework(files)) failures.push(`the AppImage lacks ${f}, so the window cannot play audio`);
  for (const f of siteFiles(files).slice(0, 5)) failures.push(`the AppImage carries ${f}, a file of the dashboard UI or the docs site`);
  const badFailures = badArgumentFailures({ status: bad.status, stderr: bad.stderr ?? "" });
  if (badFailures.length > 0) console.error(`app-smoke: the bad-argument run's standard error was:\n${bad.stderr ?? ""}${bad.error ? String(bad.error) : ""}`);
  failures.push(...badFailures, ...imageContentsFailures({ status: contents.status, stdout: contents.stdout ?? "" }));
  if (failures.length > 0) console.error(`app-smoke: standard error was:\n${stderr}`);
} catch (e) {
  failures = [`the app did not start as a test run: ${String(e)}`];
} finally {
  rmSync(work, { recursive: true, force: true });
}

if (failures.length > 0) {
  for (const f of failures) console.error(`app-smoke: ${f}`);
  process.exit(1);
}
console.log("app-smoke: the AppImage answered /health, wrote the headless warning and exited 143 on SIGTERM");
process.exit(0);
