#!/usr/bin/env node
// The first half of `mise run app:edge` (desktop-app "The edge build"; DESK-BLD-026, DESK-BLD-029): makes sure build/edge/ holds the newest
// edge build's AppImage, which the task then runs. It reads the GitHub Release tagged `edge` with no credential and downloads its asset
// cohost-edge-x86_64.AppImage only when the asset's id differs from the one recorded in build/edge/asset-id (each publish uploads a new
// asset) or no AppImage is there. When GitHub cannot be reached or no edge build is published, it keeps the copy downloaded before, with a
// warning, and fails only when there is none. Run from the repository root. COHOST_EDGE_API replaces the GitHub API's address (tests).
// Usage: node scripts/app-edge.mjs   @spec DESK-BLD-026, DESK-BLD-029
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";

const DIR = "build/edge";
const IMAGE = `${DIR}/cohost-edge-x86_64.AppImage`;
const ID_FILE = `${DIR}/asset-id`;
const ASSET = "cohost-edge-x86_64.AppImage";
const API = process.env.COHOST_EDGE_API || "https://api.github.com";
const PREFIX = "mise run app:edge: ";

class Cause extends Error {}

/** The edge release's AppImage asset: its id and download URL. */
async function edgeAsset() {
  let res;
  try {
    res = await fetch(`${API}/repos/codercoco-studios/cohost/releases/tags/edge`, { headers: { accept: "application/vnd.github+json", "x-github-api-version": "2022-11-28" } });
  } catch (e) {
    throw new Cause(`GitHub cannot be reached (${e.cause?.message ?? e.message})`);
  }
  if (res.status === 404) throw new Cause("no edge build is published (GitHub has no release tagged edge)");
  if (!res.ok) throw new Cause(`GitHub's API answered ${res.status} for the release tagged edge`);
  const asset = (await res.json()).assets?.find((a) => a.name === ASSET);
  if (!asset) throw new Cause(`no edge build is published (the release tagged edge has no ${ASSET})`);
  return { id: String(asset.id), url: asset.browser_download_url };
}

/** Downloads `url` to the AppImage through a temporary file renamed into place, so a failed download leaves the copy as it was. */
async function download(url) {
  const part = `${IMAGE}.part`;
  try {
    let res;
    try {
      res = await fetch(url);
    } catch (e) {
      throw new Cause(`the download of ${ASSET} failed (${e.cause?.message ?? e.message})`);
    }
    if (!res.ok) throw new Cause(`the download of ${ASSET} answered ${res.status}`);
    writeFileSync(part, Buffer.from(await res.arrayBuffer()));
    chmodSync(part, 0o755);
    renameSync(part, IMAGE);
  } finally {
    rmSync(part, { force: true });
  }
}

mkdirSync(DIR, { recursive: true });
const have = existsSync(IMAGE);
try {
  const asset = await edgeAsset();
  const recorded = existsSync(ID_FILE) ? readFileSync(ID_FILE, "utf8").trim() : "";
  if (have && recorded === asset.id) {
    console.error(`${PREFIX}the edge build is current (asset ${asset.id})`);
  } else {
    console.error(`${PREFIX}downloading the edge build (asset ${asset.id})`);
    await download(asset.url);
    writeFileSync(ID_FILE, `${asset.id}\n`);
  }
} catch (e) {
  if (!(e instanceof Cause)) throw e;
  if (!have) {
    console.error(`${PREFIX}${e.message}`);
    process.exit(1);
  }
  console.error(`${PREFIX}${e.message}; running the edge build downloaded before`);
}
