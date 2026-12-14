// scripts/check-image-imports.mjs (deployment DEPLOY-IMG-015) over fixture trees laid out as a built image is: workspace links
// under each project's node_modules, third-party packages in pnpm's virtual store with their dependencies beside them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parse as parseYaml } from "yaml";
import { readRepo, repoRoot } from "./helpers/mise.js";

const script = readRepo("scripts/check-image-imports.mjs");
const write = (root: string, file: string, text: string): void => { mkdirSync(join(root, file, ".."), { recursive: true }); writeFileSync(join(root, file), text); };
const json = (root: string, file: string, value: unknown): void => write(root, file, JSON.stringify(value));
const link = (root: string, from: string, to: string): void => { mkdirSync(join(root, from, ".."), { recursive: true }); symlinkSync(to, join(root, from)); };

interface Options {
  /** The source of services/a/dist/index.js. */
  entry?: string;
  /** Extra files, by path under the root. */
  files?: Record<string, string>;
  /** Paths under the root to delete after the tree is built. */
  without?: string[];
  tpDependencies?: Record<string, string>;
}

/** A healthy tree: service `a` imports a workspace package, a third-party package (with a declared dependency, an optional and a peer one that are absent) and a sibling file. */
function image(o: Options = {}): string {
  const root = mkdtempSync(join(tmpdir(), "image-imports-"));
  json(root, "package.json", { name: "cohost", type: "module" });
  json(root, "services/a/package.json", { name: "@cohost/a", type: "module", dependencies: { "@cohost/lib": "workspace:*", tp: "1" } });
  write(root, "services/a/dist/index.js", o.entry ?? 'import { lib } from "@cohost/lib";\nimport tp from "tp";\nimport "./other.js";\nexport const x = [lib, tp];\n');
  write(root, "services/a/dist/other.js", "export const other = 1;\n");
  json(root, "packages/lib/package.json", { name: "@cohost/lib", type: "module", main: "dist/index.js", exports: { ".": "./dist/index.js" } });
  write(root, "packages/lib/dist/index.js", 'export const lib = 1;\n');
  link(root, "services/a/node_modules/@cohost/lib", "../../../../packages/lib");
  const tp = "node_modules/.pnpm/tp@1/node_modules";
  json(root, `${tp}/tp/package.json`, { name: "tp", version: "1.0.0", main: "index.js", dependencies: { dep: "1", ...o.tpDependencies }, optionalDependencies: { opt: "1" }, peerDependencies: { peer: "1" } });
  write(root, `${tp}/tp/index.js`, 'try { require("opt"); } catch {}\nmodule.exports = require("dep");\n');
  json(root, `${tp}/dep/package.json`, { name: "dep", version: "1.0.0", main: "index.js" });
  write(root, `${tp}/dep/index.js`, "module.exports = 1;\n");
  link(root, "services/a/node_modules/tp", "../../../node_modules/.pnpm/tp@1/node_modules/tp");
  for (const [f, t] of Object.entries(o.files ?? {})) write(root, f, t);
  for (const f of o.without ?? []) rmSync(join(root, f), { recursive: true, force: true });
  return root;
}

const FLAG = "--experimental-import-meta-resolve";
/** Runs the check as the smoke does: from the image's root, the script on standard input, the entries as arguments. */
function check(root: string, entries = ["services/a/dist/index.js"]) {
  return spawnSync("node", [FLAG, "--input-type=module", "-", ...entries], { cwd: root, input: script, encoding: "utf8" });
}
const failsWith = (root: string, ...needles: (string | RegExp)[]): void => {
  const r = check(root);
  assert.notEqual(r.status, 0, `the check fails: ${r.stdout}${r.stderr}`);
  for (const n of needles) assert.match(r.stderr, typeof n === "string" ? new RegExp(n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")) : n);
};
const withImage = (o: Options, f: (root: string) => void): void => { const root = image(o); try { f(root); } finally { rmSync(root, { recursive: true, force: true }); } };

// @spec DEPLOY-IMG-015
test("a healthy tree passes, and the check reads no service's source from the image: its own source arrives on standard input", () => {
  withImage({}, (root) => {
    const r = check(root);
    assert.equal(r.status, 0, r.stdout + r.stderr);
    assert.match(r.stdout, /checked \d+ first-party files and \d+ packages from 1 entries/);
  });
});

// @spec DEPLOY-IMG-015
test("text that looks like an import inside a string or a comment does not fail a healthy tree", () => {
  const entry = [
    'import { lib } from "@cohost/lib";',
    '// import nothing from "./not-there.js" and require("not-a-package")',
    '/* import("./gone.js"); export * from "gone" */',
    'export const text = "import x from \\"./missing.js\\"; const y = require(\\"missing\\")";',
    "export const more = `from \"also-missing\"`;",
    "export const x = lib;", "",
  ].join("\n");
  withImage({ entry }, (root) => assert.equal(check(root).status, 0, check(root).stderr));
});

// @spec DEPLOY-IMG-015
test("a first-party relative import that does not exist fails, naming the importing file and the specifier", () => {
  withImage({ without: ["services/a/dist/other.js"] }, (root) => failsWith(root, "services/a/dist/index.js", "./other.js"));
});

// @spec DEPLOY-IMG-015
test("a relative import whose target is a directory fails, as Node's ESM loader rejects it, naming the importing file and the specifier", () => {
  withImage({ entry: 'import "./sub";\n', files: { "services/a/dist/sub/index.js": "export const sub = 1;\n" } }, (root) => failsWith(root, "services/a/dist/index.js", "./sub"));
  withImage({ entry: 'import "./sub/index.js";\n', files: { "services/a/dist/sub/index.js": "export const sub = 1;\n" } }, (root) => assert.equal(check(root).status, 0));
});

// @spec DEPLOY-IMG-015
test("a bare import no node_modules provides fails: a lost workspace link, a package the install lacks, and a dynamic import with a literal", () => {
  withImage({ without: ["services/a/node_modules/@cohost"] }, (root) => failsWith(root, "services/a/dist/index.js", "@cohost/lib"));
  withImage({ without: ["services/a/node_modules/tp"] }, (root) => failsWith(root, "services/a/dist/index.js", '"tp"'));
  withImage({ entry: 'export const load = () => import("ws");\n' }, (root) => failsWith(root, "services/a/dist/index.js", '"ws"'));
  withImage({ entry: 'import { createRequire } from "node:module";\nconst require = createRequire(import.meta.url);\nrequire("ws");\n' }, (root) => failsWith(root, "services/a/dist/index.js", '"ws"'));
  withImage({ entry: 'export * from "ws";\n' }, (root) => failsWith(root, "services/a/dist/index.js", '"ws"'));
});

// @spec DEPLOY-IMG-015
test("a third-party package fails when a dependency it declares is missing, and passes when only its optional or peer dependencies are", () => {
  withImage({ without: ["node_modules/.pnpm/tp@1/node_modules/dep"] }, (root) => failsWith(root, "dep", "tp"));
  withImage({}, (root) => assert.equal(check(root).status, 0, "opt and peer are declared by tp and absent from the tree"));
  withImage({ tpDependencies: { gone: "1" } }, (root) => failsWith(root, "gone"));
});

// @spec DEPLOY-IMG-015
test("a new URL(<literal>, import.meta.url) file that does not exist fails, naming the file and the path; one that exists passes", () => {
  const entry = 'import { fileURLToPath } from "node:url";\nexport const proto = fileURLToPath(new URL("../proto/p.proto", import.meta.url));\n';
  withImage({ entry, files: { "services/a/proto/p.proto": "syntax" } }, (root) => assert.equal(check(root).status, 0, check(root).stderr));
  withImage({ entry }, (root) => failsWith(root, "services/a/dist/index.js", "../proto/p.proto"));
});

// @spec DEPLOY-IMG-015
test("a template-literal addon path names a directory that must hold a .node file", () => {
  const entry = 'export const addon = (file) => new URL(`../native/${file}`, import.meta.url).pathname;\n';
  withImage({ entry, files: { "services/a/native/a.linux-x64-gnu.node": "x" } }, (root) => assert.equal(check(root).status, 0, check(root).stderr));
  withImage({ entry, files: { "services/a/native/readme.txt": "x" } }, (root) => failsWith(root, "services/a/dist/index.js", ".node"));
  withImage({ entry }, (root) => failsWith(root, "services/a/dist/index.js", "native"));
});

// @spec DEPLOY-IMG-015
test("an entry module that does not exist fails, naming it", () => {
  withImage({}, (root) => {
    const r = check(root, ["services/a/dist/index.js", "services/b/dist/index.js"]);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /services\/b\/dist\/index\.js/);
  });
});

// @spec DEPLOY-IMG-015
test("the check fails when it is given no entry module, so an empty list never passes", () => {
  withImage({}, (root) => {
    const r = check(root, []);
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /no entry module/i);
  });
});

// A `docker compose config --format json` of the shape Compose prints: contexts as absolute paths, `$` written `$$`.
const composeJson = (cwd: string, services: Record<string, unknown>): string => JSON.stringify({ name: "cohost", services });
const entries = (cwd: string, config: string): string[] => {
  const r = spawnSync("node", [join(repoRoot, "scripts/check-image-imports.mjs"), "--entries"], { cwd, input: config, encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  return r.stdout.split("\n").filter(Boolean);
};

// @spec DEPLOY-IMG-015
test("--entries prints, for each service built from the context, the .js files after node in its command and healthcheck test, with SERVICE from its build argument", () => {
  const cwd = mkdtempSync(join(tmpdir(), "entries-"));
  try {
    const built = (service: string, extra: Record<string, unknown> = {}) => ({ build: { context: cwd, dockerfile: "Dockerfile", args: { SERVICE: service } }, ...extra });
    const hc = { healthcheck: { test: ["CMD-SHELL", "node packages/control/dist/healthcheck.js $$SERVICE"] } };
    const config = composeJson(cwd, {
      redis: { image: "redis:8" },
      salience: built("salience", { command: ["sh", "-c", "exec node services/$$SERVICE/dist/index.js --config-dir /app/config"], ...hc }),
      consolidate: built("memory", { command: ["node", "services/memory/dist/consolidate.js", "--config-dir", "/app/config"] }),
      models: built("memory", { command: ["node", "packages/config/dist/pull-models.js"] }),
      bare: built("mouth", hc),
      pocket: { build: { context: "https://github.com/x/y.git#abc", args: {} } },
      kyutai: { build: { context: join(cwd, "docker/stt-kyutai") } },
    });
    assert.deepEqual(entries(cwd, config).toSorted(), [
      "packages/config/dist/pull-models.js", "packages/control/dist/healthcheck.js", "services/memory/dist/consolidate.js", "services/mouth/dist/index.js", "services/salience/dist/index.js",
    ]);
  } finally { rmSync(cwd, { recursive: true, force: true }); }
});

// @spec DEPLOY-IMG-015
test("--entries over the repository's own Compose files names the entry module of every service built from the root Dockerfile, in every profile", () => {
  // The base file with the development overlay, as a checkout runs them: the overlay gives each published-image service its build.
  type Service = { build?: { context?: string; dockerfile?: string; args?: { SERVICE?: string } }; image?: string };
  const compose = parseYaml(readRepo("docker-compose.yml"), { merge: true }) as { services: Record<string, Service> };
  const overlay = parseYaml(readRepo("docker-compose.build.yml"), { merge: true }) as { services: Record<string, Service> };
  const resolved = Object.fromEntries(Object.entries(compose.services).map(([n, s]) => {
    const built = overlay.services[n]?.build;
    return [n, built ? { ...s, ...overlay.services[n], build: { ...built, context: repoRoot.replace(/\/$/, "") } } : s];
  }));
  const root = Object.keys(overlay.services);
  assert.ok(root.length >= 15, `the services built from the root Dockerfile: ${root.join(" ")}`);
  const got = entries(repoRoot, composeJson(repoRoot, resolved));
  for (const s of ["chat", "salience", "affect", "memory", "cortex", "voice", "tools", "avatar", "eyes", "ears", "mouth", "connector-discord"]) assert.ok(got.includes(`services/${s}/dist/index.js`), `services/${s}/dist/index.js`);
  for (const f of ["services/memory/dist/consolidate.js", "services/memory/dist/reembed.js", "services/memory/dist/reflect.js", "packages/config/dist/pull-models.js", "packages/control/dist/healthcheck.js"]) assert.ok(got.includes(f), f);
  assert.deepEqual(got.filter((f) => !/^(services\/[a-z-]+\/dist\/(index|consolidate|reembed|reflect)|packages\/(config\/dist\/pull-models|control\/dist\/healthcheck))\.js$/.test(f)), []);
});

// @spec DEPLOY-IMG-015
test("--entries exits non-zero with a message when no service is built from the context, and for a Compose file with no service", () => {
  const cwd = mkdtempSync(join(tmpdir(), "entries-none-"));
  try {
    for (const config of [composeJson(cwd, { redis: { image: "redis:8" }, other: { build: { context: join(cwd, "docker/x") } } }), composeJson(cwd, {}), "{}"]) {
      const r = spawnSync("node", [join(repoRoot, "scripts/check-image-imports.mjs"), "--entries"], { cwd, input: config, encoding: "utf8" });
      assert.notEqual(r.status, 0);
      assert.equal(r.stdout, "");
      assert.match(r.stderr, /no entry module/i);
    }
  } finally { rmSync(cwd, { recursive: true, force: true }); }
});

// @spec DEPLOY-IMG-015
test("--entries finds a service whatever way Compose prints its build: a dockerfile of Dockerfile, ./Dockerfile or an absolute path to the root Dockerfile, and a context that is the working directory by any path", () => {
  const cwd = mkdtempSync(join(tmpdir(), "entries-shapes-"));
  const via = join(tmpdir(), `entries-link-${process.pid}`);
  try {
    writeFileSync(join(cwd, "Dockerfile"), "FROM scratch\n");
    symlinkSync(cwd, via);
    const svc = (name: string, build: Record<string, unknown>) => ({ build: { args: { SERVICE: name }, ...build }, command: ["node", `services/${name}/dist/index.js`] });
    const config = composeJson(cwd, {
      plain: svc("plain", { context: cwd, dockerfile: "Dockerfile" }),
      dotted: svc("dotted", { context: cwd, dockerfile: "./Dockerfile" }),
      absolute: svc("absolute", { context: cwd, dockerfile: join(cwd, "Dockerfile") }),
      unset: svc("unset", { context: cwd }),
      relative: svc("relative", { context: ".", dockerfile: "Dockerfile" }),
      trailing: svc("trailing", { context: `${cwd}/`, dockerfile: "Dockerfile" }),
      linked: svc("linked", { context: via, dockerfile: "Dockerfile" }),
      elsewhere: svc("elsewhere", { context: cwd, dockerfile: "docker/Other.Dockerfile" }),
    });
    assert.deepEqual(entries(cwd, config).toSorted(), ["absolute", "dotted", "linked", "plain", "relative", "trailing", "unset"].map((n) => `services/${n}/dist/index.js`));
  } finally { rmSync(via, { force: true }); rmSync(cwd, { recursive: true, force: true }); }
});
