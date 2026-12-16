// The edge workflow (deployment "Edge builds"; DEPLOY-EDGE-001 to DEPLOY-EDGE-005 and DEPLOY-EDGE-008): .github/workflows/edge.yml, read as
// text and held to the release workflow it shares its build steps with. The release script's edge steps are tested in release.test.ts.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readRepo } from "./helpers/mise.js";

interface Step { id?: string; if?: string; uses?: string; run?: string; with: Record<string, string>; env: Record<string, string> }
interface Job { if?: string; needs?: string; permissions: Record<string, string>; env: Record<string, string>; steps: Step[] }

/** A workflow's jobs, each with its `if`, `needs`, permissions, env and steps, read from the YAML's fixed shape. */
function jobs(file: string): Record<string, Job> {
  const text = readRepo(file);
  const out: Record<string, Job> = {};
  const body = text.slice(text.indexOf("\njobs:\n") + 7);
  const pairs = (block: string): Record<string, string> =>
    Object.fromEntries(block.trim().split("\n").filter(Boolean).map((l) => { const i = l.indexOf(":"); return [l.slice(0, i).trim(), l.slice(i + 1).trim().replace(/^"(.*)"$/, "$1")]; }));
  for (const block of body.split(/^ {2}(?=[a-z-]+:$)/m).filter(Boolean)) {
    const name = /^([a-z-]+):/.exec(block)![1]!;
    const map = (key: string): Record<string, string> => pairs(new RegExp(`^ {4}${key}:\\n((?: {6}.*\\n)+)`, "m").exec(block)?.[1] ?? "");
    const steps = block.slice(block.indexOf("    steps:\n") + 11).split(/^ {6}- /m).filter((s) => s.trim() && !/^\s*#/.test(s.split("\n")[0]!)).map((s) => {
      const key = (k: string) => new RegExp(`^(?: {8})?${k}: (.+)$`, "m").exec(s)?.[1];
      const sub = (k: string) => pairs(new RegExp(`^(?: {8})?${k}:\\n((?: {10}.*\\n?)+)`, "m").exec(s)?.[1] ?? "");
      return { id: key("id"), if: key("if"), uses: key("uses"), run: key("run"), with: sub("with"), env: sub("env") };
    });
    out[name] = { if: /^ {4}if: (.+)$/m.exec(block)?.[1], needs: /^ {4}needs: (.+)$/m.exec(block)?.[1], permissions: map("permissions"), env: map("env"), steps };
  }
  return out;
}
const FILE = ".github/workflows/edge.yml";
const runs = (steps: Step[]): string[] => steps.flatMap((s) => (s.run ? [s.run] : []));

// @spec DEPLOY-EDGE-001
test("the edge workflow runs on every push to main and by hand, queued and never cancelled, and skips a release's bump commit", () => {
  const text = readRepo(FILE);
  assert.match(text, /^on:\n {2}push:\n {4}branches: \[main\]\n {2}workflow_dispatch:\n\n/m, "a push to main, or a dispatch, and nothing else");
  assert.match(text, /^concurrency:\n {2}group: edge\n {2}cancel-in-progress: false$/m);
  assert.match(text, /^permissions:\n {2}contents: read$/m, "read-only unless the job says otherwise");
  const j = jobs(FILE);
  assert.deepEqual(Object.keys(j), ["edge"], "one job");
  assert.equal(j.edge!.if, "github.ref == 'refs/heads/main' && !startsWith(github.event.head_commit.message, 'chore(release):')");
});

// @spec DEPLOY-EDGE-002, DEPLOY-EDGE-003
test("the edge job plans the next version, bumps the checkout to its edge version and runs the release's build steps in order, then publishes", () => {
  const { edge } = jobs(FILE);
  const checkout = edge!.steps[0]!;
  assert.match(checkout.uses ?? "", /^actions\/checkout@/);
  assert.deepEqual(checkout.with, { "fetch-depth": "0", "fetch-tags": "true" }, "the pushed commit, with its history and tags for the plan");
  assert.deepEqual(runs(edge!.steps), ["mise run release:plan", "mise run release:bump", "mise run release:images", "mise run release:check-pull", "mise run release:compose", "mise run release:prune",
    "mise run app:image:load", "COHOST_BUNDLE_COMPOSE=build/release/docker-compose.yml mise run app:bundle", "mise run app:bundle:check", "mise run app:image:save", "mise run edge:publish"]);
  const plan = edge!.steps.find((s) => s.run === "mise run release:plan")!;
  assert.equal(plan.id, "plan");
  assert.deepEqual(plan.env, { GITHUB_TOKEN: "${{ github.token }}", GITHUB_REPO: "${{ github.repository }}" }, "git-cliff's author lookup is authenticated");
  assert.deepEqual(edge!.steps.find((s) => s.run === "mise run release:bump")!.env, { COHOST_RELEASE_TAG: "${{ steps.plan.outputs.tag }}-edge.${{ github.run_number }}" });
  assert.equal(edge!.env.COHOST_RELEASE_PUSH, undefined, "the images are pushed");
  const text = readRepo(FILE);
  for (const never of ["release:version", "release:tag", "release:notes", "release:replay"]) assert.ok(!text.includes(never), never);
});

// @spec DEPLOY-EDGE-004
test("every edge step needs the ones before it: none may fail and none runs after a failure", () => {
  const text = readRepo(FILE);
  assert.ok(!/continue-on-error|always\(\)|failure\(\)/.test(text));
  const { edge } = jobs(FILE);
  assert.equal(edge!.steps.at(-1)!.run, "mise run edge:publish", "the publish is last, after the AppImage's check");
  assert.ok(edge!.steps.filter((s) => s.if).every((s) => s.run === "mise run app:image:save"), "the one conditional step only saves a cache");
});

// @spec DEPLOY-EDGE-005
test("the edge job writes contents and packages only, with GITHUB_TOKEN alone, and pushes no commit and no tag of its own", () => {
  const { edge } = jobs(FILE);
  assert.deepEqual(edge!.permissions, { contents: "write", packages: "write" });
  const text = readRepo(FILE);
  assert.deepEqual([...text.matchAll(/(?:secrets|vars)\.([A-Z_]+)/g)].map((m) => m[1]), ["GITHUB_TOKEN", "GITHUB_TOKEN"], "the GHCR login and the publish");
  const login = edge!.steps.find((s) => s.uses?.startsWith("docker/login-action"))!;
  assert.deepEqual(login.with, { registry: "ghcr.io", username: "${{ github.actor }}", password: "${{ secrets.GITHUB_TOKEN }}" });
  assert.deepEqual(edge!.steps.find((s) => s.run === "mise run edge:publish")!.env, { GITHUB_TOKEN: "${{ secrets.GITHUB_TOKEN }}" });
  assert.ok(!/create-github-app-token|action-gh-release|git push|release:tag/.test(text));
});

// @spec DEPLOY-EDGE-008
test("the edge workflow pins its actions as the release workflow does, and each step is an action or one mise task", () => {
  const pins = (file: string) => new Map(Object.values(jobs(file)).flatMap((j) => j.steps.flatMap((s) => (s.uses ? [s.uses.split("@") as [string, string]] : []))));
  const release = pins(".github/workflows/release.yml");
  for (const [action, version] of pins(FILE)) assert.equal(version, release.get(action), action);
  for (const s of jobs(FILE).edge!.steps) assert.ok(s.uses ? !s.run : /^(?:[A-Z_]+=\S+ )?mise run [a-z:-]+$/.test(s.run ?? ""), JSON.stringify(s));
});
