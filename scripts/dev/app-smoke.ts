// The AppImage's smoke start (desktop-app DESK-BLD-014, DESK-BLD-015), the last step of CI's app job and `mise run app:smoke`: starts
// build/app/cohost.AppImage with no display as a test run over a seeded test root, exactly as the conformance suite starts the server (its
// daemon: a cleared environment, a temporary data directory seeded from config/, free ports, `COHOST_TEST_ENV` and `COHOST_TEST_ROOT`, a fake
// `docker`), then checks `GET /health`, the headless warning on standard error, and the status of a stop by SIGTERM. Exits 1 with every
// reason when one fails. It never starts the app any other way, so the app resolves no default location and builds no real Docker executor.
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { bundlesWebview, smokeFailures, wrapperScript } from "./app-smoke-checks.js";

const repo = fileURLToPath(new URL("../../", import.meta.url));
const appImage = process.argv[2] ?? join(repo, "build/app/cohost.AppImage");
if (!existsSync(appImage)) {
  console.error(`app-smoke: ${appImage} does not exist; run \`mise run app:build\` first`);
  process.exit(1);
}

console.log(`app-smoke: ${appImage} is ${(statSync(appImage).size / 1048576).toFixed(1)} MiB`);
const work = mkdtempSync(join(tmpdir(), "app-smoke-"));
const wrapper = join(work, "cohost");
writeFileSync(wrapper, wrapperScript(appImage));
chmodSync(wrapper, 0o755);
// The daemon reads the binary's name when it is loaded, so it is named first and loaded after.
process.env.COHOST_APP_BIN = wrapper;
const { startServer } = await import("../../services/dashboard/test/conformance/daemon.js");

/** Every file of the AppImage's unpacked tree, as paths below its root (DESK-BLD-002). */
function unpackedFiles(): string[] {
  const into = join(work, "unpacked");
  mkdirSync(into);
  execFileSync(appImage, ["--appimage-extract"], { cwd: into, stdio: "ignore", env: { PATH: "/usr/bin:/bin", APPIMAGE_EXTRACT_AND_RUN: "1" } });
  return readdirSync(join(into, "squashfs-root"), { recursive: true }).map(String);
}

let failures: string[];
try {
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
  if (!bundlesWebview(unpackedFiles())) failures.push("the AppImage bundles no WebKitGTK and JavaScriptCore libraries");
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
