// The edge build's task (desktop-app "The edge build"; DESK-BLD-026 to DESK-BLD-029): `mise run app:edge` runs scripts/app-edge.mjs,
// which downloads the AppImage of the GitHub Release tagged `edge` when its asset changed, then runs it in the installed layout. Here the
// task's commands run as mise runs them from a scratch repository root, against a local stand-in for the GitHub API and its download, with a
// fake AppImage that records how it was started. Nothing leaves the machine.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, statSync, writeFileSync, readdirSync } from "node:fs";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { repoRoot, task } from "./helpers/mise.js";

const IMAGE = "build/edge/cohost-edge-x86_64.AppImage";
const ID_FILE = "build/edge/asset-id";
const RELEASE_PATH = "/repos/codercoco-studios/cohost/releases/tags/edge";

/** A fake AppImage, as the bytes a download serves: it records its arguments and environment and exits with `exit`. */
const fakeImage = (log: string, mark: string, exit = 0): string =>
  `#!/bin/sh\necho "app ${mark} $*" >> "${log}"\necho "env extract=$APPIMAGE_EXTRACT_AND_RUN root=\${COHOST_APP_ROOT-unset} gallium=$GALLIUM_DRIVER gdk=$GDK_BACKEND" >> "${log}"\nexit ${exit}\n`;

/** A stand-in GitHub API serving the edge release (or a status) and its asset's bytes; each request is recorded. */
async function fakeGitHub(release: () => [number, unknown], asset: () => [number, string]) {
  const calls: { url: string; auth?: string }[] = [];
  const server = createServer((req, res) => {
    calls.push({ url: req.url!, auth: req.headers.authorization });
    if (req.url === RELEASE_PATH) {
      const [status, json] = release();
      res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(json));
    } else if (req.url === "/download/redirect") {
      res.writeHead(302, { location: "/download/asset" }).end();
    } else if (req.url === "/download/asset") {
      const [status, body] = asset();
      res.writeHead(status, { "content-type": "application/octet-stream" }).end(body);
    } else res.writeHead(404).end("{}");
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  return { url, calls, close: () => server.close() };
}

const edgeRelease = (url: string, id: number) => ({ tag_name: "edge", assets: [{ id: id + 1, name: "other.txt", browser_download_url: `${url}/nothing` }, { id, name: "cohost-edge-x86_64.AppImage", browser_download_url: `${url}/download/redirect` }] });

/** Runs the task's commands as mise does (each in turn, stopping at the first that fails, `args` appended to the last) from `dir`. */
async function runEdge(dir: string, api: string, opts: { args?: string[]; env?: Record<string, string> } = {}) {
  const cmds = [...task("app:edge").run];
  const extra = (opts.args ?? []).map((a) => `'${a}'`).join(" ");
  if (extra) cmds[cmds.length - 1] += ` ${extra}`;
  let status = 0;
  let stderr = "";
  for (const cmd of cmds.map((c) => c.replace(/\bscripts\/app-edge\.mjs\b/, join(repoRoot, "scripts/app-edge.mjs")))) {
    const r = await new Promise<{ status: number | null; stderr: string }>((resolve) => {
      const child = spawn("sh", ["-c", cmd], { cwd: dir, env: { PATH: process.env.PATH!, HOME: dir, COHOST_EDGE_API: api, ...opts.env } });
      let err = "";
      child.stderr.on("data", (d: Buffer) => (err += d));
      child.on("close", (s) => resolve({ status: s, stderr: err }));
    });
    stderr += r.stderr;
    status = r.status ?? 1;
    if (status !== 0) break;
  }
  const log = join(dir, "calls");
  return { status, stderr, calls: existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : [] };
}

// @spec DESK-BLD-026
test("app:edge downloads the edge AppImage when its asset changed, makes it executable and records the asset's id, and otherwise downloads nothing", async () => {
  const dir = mkdtempSync(join(tmpdir(), "app-edge-"));
  const log = join(dir, "calls");
  let id = 100;
  let body = fakeImage(log, "first");
  const gh = await fakeGitHub(() => [200, edgeRelease(gh.url, id)], () => [200, body]);
  try {
    const first = await runEdge(dir, gh.url);
    assert.equal(first.status, 0, first.stderr);
    assert.equal(readFileSync(join(dir, ID_FILE), "utf8").trim(), "100");
    assert.ok((statSync(join(dir, IMAGE)).mode & 0o111) !== 0, "executable");
    assert.ok(first.calls.some((c) => c.startsWith("app first")), first.calls.join(" | "));
    assert.ok(gh.calls.every((c) => c.auth === undefined), "no credential is sent");
    assert.deepEqual(readdirSync(join(dir, "build/edge")).toSorted(), ["asset-id", "cohost-edge-x86_64.AppImage"], "no temporary file is left");

    // The same asset: nothing is downloaded.
    body = fakeImage(log, "unexpected");
    const downloads = gh.calls.filter((c) => c.url.startsWith("/download/")).length;
    const again = await runEdge(dir, gh.url);
    assert.equal(again.status, 0, again.stderr);
    assert.equal(gh.calls.filter((c) => c.url.startsWith("/download/")).length, downloads, "no download for an unchanged asset");
    assert.ok(again.calls.at(-2)!.startsWith("app first"), again.calls.join(" | "));

    // A new publish: a new asset id, downloaded and recorded.
    id = 200;
    body = fakeImage(log, "second");
    const next = await runEdge(dir, gh.url);
    assert.equal(next.status, 0, next.stderr);
    assert.equal(readFileSync(join(dir, ID_FILE), "utf8").trim(), "200");
    assert.ok(next.calls.at(-2)!.startsWith("app second"), next.calls.join(" | "));
  } finally {
    gh.close();
  }
});

// @spec DESK-BLD-026
test("app:edge downloads again when the AppImage is missing though the asset id is recorded", async () => {
  const dir = mkdtempSync(join(tmpdir(), "app-edge-"));
  mkdirSync(join(dir, "build/edge"), { recursive: true });
  writeFileSync(join(dir, ID_FILE), "100\n");
  const gh = await fakeGitHub(() => [200, edgeRelease(gh.url, 100)], () => [200, fakeImage(join(dir, "calls"), "fresh")]);
  try {
    const r = await runEdge(dir, gh.url);
    assert.equal(r.status, 0, r.stderr);
    assert.ok(r.calls.some((c) => c.startsWith("app fresh")), r.calls.join(" | "));
  } finally {
    gh.close();
  }
});

// @spec DESK-BLD-027, DESK-BLD-028
test("app:edge runs the AppImage with extract-and-run, every argument and its exit status, in the installed layout, and sets no renderer of its own", async () => {
  const dir = mkdtempSync(join(tmpdir(), "app-edge-"));
  const gh = await fakeGitHub(() => [200, edgeRelease(gh.url, 1)], () => [200, fakeImage(join(dir, "calls"), "edge", 6)]);
  try {
    const r = await runEdge(dir, gh.url, { args: ["--host", "0.0.0.0", "--advanced"], env: { COHOST_APP_ROOT: dir, WSL_DISTRO_NAME: "Ubuntu" } });
    assert.equal(r.status, 6, "the app's status is the task's");
    assert.ok(r.calls.includes("app edge --host 0.0.0.0 --advanced"), r.calls.join(" | "));
    assert.ok(r.calls.includes("env extract=1 root=unset gallium= gdk="), r.calls.join(" | "));
    const kept = await runEdge(dir, gh.url, { env: { WSL_DISTRO_NAME: "Ubuntu", GALLIUM_DRIVER: "llvmpipe", GDK_BACKEND: "wayland" } });
    assert.ok(kept.calls.includes("env extract=1 root=unset gallium=llvmpipe gdk=wayland"), kept.calls.join(" | "));
    const outside = await runEdge(dir, gh.url);
    assert.ok(outside.calls.includes("env extract=1 root=unset gallium= gdk="), outside.calls.join(" | "));
  } finally {
    gh.close();
  }
  assert.match(task("app:edge").run.at(-1)!, /\bexec build\/edge\/cohost-edge-x86_64\.AppImage$/, "the app is exec'd, the arguments after it");
  assert.equal(task("app:edge").dir, repoRoot.replace(/\/$/, ""));
  assert.equal(task("app:edge").raw, true, "the app may print to the terminal");
  assert.deepEqual(task("app:edge").depends, [], "it builds nothing");
  assert.ok(!task("app:edge").run.join("\n").includes("mise run"), "it runs no other task");
});

// @spec DESK-BLD-029
test("app:edge runs the copy downloaded before, with a warning, when GitHub fails or no edge build is published, and otherwise fails running nothing", async () => {
  const dir = mkdtempSync(join(tmpdir(), "app-edge-"));
  const log = join(dir, "calls");
  let release: [number, unknown] = [200, {}];
  let asset: [number, string] = [200, fakeImage(log, "kept")];
  const gh = await fakeGitHub(() => release, () => asset);
  try {
    // No copy yet: each cause fails the task, naming it, and runs nothing.
    for (const [r, cause] of [[[404, { message: "Not Found" }], /no edge build is published/], [[500, {}], /answered 500/]] as const) {
      release = r as [number, unknown];
      const failed = await runEdge(dir, gh.url);
      assert.equal(failed.status, 1);
      assert.match(failed.stderr, cause);
      assert.deepEqual(failed.calls, []);
    }
    const unreachable = await runEdge(dir, "http://127.0.0.1:9");
    assert.equal(unreachable.status, 1);
    assert.match(unreachable.stderr, /^mise run app:edge: /m);
    assert.ok(!existsSync(join(dir, IMAGE)));

    release = [200, edgeRelease(gh.url, 5)];
    assert.equal((await runEdge(dir, gh.url)).status, 0);
    const copy = readFileSync(join(dir, IMAGE), "utf8");

    const warn = /^mise run app:edge: .+; running the edge build downloaded before$/m;
    for (const r of [[404, {}], [500, {}], [200, { tag_name: "edge", assets: [] }]] as [number, unknown][]) {
      release = r;
      const fallback = await runEdge(dir, gh.url);
      assert.equal(fallback.status, 0, fallback.stderr);
      assert.match(fallback.stderr, warn);
      assert.ok(fallback.calls.at(-2)!.startsWith("app kept"));
    }
    // A failed download of a new asset leaves the copy and its id as they were.
    release = [200, edgeRelease(gh.url, 6)];
    asset = [500, "broken"];
    const failedDownload = await runEdge(dir, gh.url);
    assert.equal(failedDownload.status, 0, failedDownload.stderr);
    assert.match(failedDownload.stderr, warn);
    assert.equal(readFileSync(join(dir, IMAGE), "utf8"), copy);
    assert.equal(readFileSync(join(dir, ID_FILE), "utf8").trim(), "5");
    assert.deepEqual(readdirSync(join(dir, "build/edge")).toSorted(), ["asset-id", "cohost-edge-x86_64.AppImage"], "no temporary file is left");
    const unreachableWithCopy = await runEdge(dir, "http://127.0.0.1:9");
    assert.equal(unreachableWithCopy.status, 0);
    assert.match(unreachableWithCopy.stderr, warn);
  } finally {
    gh.close();
  }
});
