// Checks that every Compose service's entry modules can resolve what they import, in a built image, without starting a service.
//
// In the image (the script is not in it; the smoke gives its source on standard input), from the image's workspace root:
//   node --experimental-import-meta-resolve --input-type=module - <entry.js>... < scripts/check-image-imports.mjs
// walks each entry's imports through first-party code (files whose real path is outside node_modules) and checks third-party
// packages by their declared `dependencies`; exits 1 and names each file and specifier that does not resolve.
//
// On the host: node scripts/check-image-imports.mjs --entries < <(docker compose config --format json)
// prints the entry modules of every service built from this directory's Dockerfile, one per line.
// @spec DEPLOY-IMG-015
import { existsSync, readFileSync, readdirSync, realpathSync, statSync } from "node:fs";
import { builtinModules, findPackageJSON } from "node:module";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const args = process.argv.slice(2);

// ------------------------------------------------------------------------------------------------ the entry modules of a Compose file

/** The `.js` files that follow `node` in a command line. */
const nodeFiles = (text) => [...text.matchAll(/\bnode\s+(?:-{1,2}\S+\s+)*([^\s"']+\.js)\b/g)].map((m) => m[1]);

function entries(config) {
  const out = new Set();
  const here = realpathSync(process.cwd());
  /** True when `path` (absolute, or relative to the working directory) is the same file or directory as `target`, by real path where it exists. */
  const real = (path) => { try { return realpathSync(resolve(path)); } catch { return resolve(path); } };
  const same = (path, target) => real(path) === real(target);
  for (const service of Object.values(config.services ?? {})) {
    const build = service.build;
    if (!build || typeof build.context !== "string" || /^[a-z][a-z+.-]*:\/\//i.test(build.context)) continue;
    if (!same(build.context, here)) continue;
    // The root Dockerfile, named as Compose prints it: absent, `Dockerfile`, `./Dockerfile` or an absolute path.
    if (build.dockerfile && !same(resolve(build.context, build.dockerfile), join(here, "Dockerfile"))) continue;
    const name = build.args?.SERVICE;
    const words = (v) => (Array.isArray(v) ? v.join(" ") : typeof v === "string" ? v : "");
    const command = words(service.command), health = words(service.healthcheck?.test);
    const files = [...nodeFiles(command), ...nodeFiles(health)];
    if (command === "" && name) files.push(`services/${name}/dist/index.js`);
    for (const f of files) out.add(f.replace(/\$\$?\{?SERVICE\}?/g, name ?? "SERVICE"));
  }
  return [...out];
}

if (args[0] === "--entries") {
  const text = readFileSync(0, "utf8");
  const found = entries(JSON.parse(text));
  if (found.length === 0) { console.error("check-image-imports: no entry module: no service of the Compose config is built from this directory's Dockerfile with a node file to run"); process.exit(1); }
  for (const e of found) console.log(e);
  process.exit(0);
}

// ------------------------------------------------------------------------------------------------ a small JavaScript tokenizer

/**
 * The code tokens of `src`: identifiers, punctuation, and string and template literals as `{ s: value }` / `{ tpl: raw }`.
 * Comments are skipped and a string or template never yields tokens of its own, so `from "x"` inside text is not an import.
 */
function tokens(src) {
  const out = [];
  let i = 0;
  const regexAllowed = () => {
    const last = out.at(-1);
    return !last || (typeof last === "string" && !/^[\w$)\]]/.test(last)) || ["return", "typeof", "case", "in", "of", "delete", "void", "throw", "new", "else", "do"].includes(last);
  };
  /** Scans the template literal that starts after the backtick at `i - 1`; substitutions are skipped as code. */
  const template = () => {
    const start = i;
    while (i < src.length && src[i] !== "`") {
      if (src[i] === "\\") i += 2;
      else if (src[i] === "$" && src[i + 1] === "{") { i += 2; skipBraces(); }
      else i++;
    }
    return src.slice(start, i++);
  };
  /** Skips the code of a template substitution, to its closing brace. */
  const skipBraces = () => {
    let depth = 1;
    while (i < src.length && depth > 0) {
      const c = src[i];
      if (c === "{") depth++;
      else if (c === "}") depth--;
      else if (c === '"' || c === "'") { i = endOfString(i); continue; }
      else if (c === "`") { i++; template(); continue; }
      i++;
    }
  };
  const endOfString = (at) => {
    const q = src[at];
    let j = at + 1;
    while (j < src.length && src[j] !== q && src[j] !== "\n") j += src[j] === "\\" ? 2 : 1;
    return j + 1;
  };
  while (i < src.length) {
    const c = src[i];
    if (/\s/.test(c)) i++;
    else if (c === "/" && src[i + 1] === "/") { while (i < src.length && src[i] !== "\n") i++; }
    else if (c === "/" && src[i + 1] === "*") { const e = src.indexOf("*/", i + 2); i = e < 0 ? src.length : e + 2; }
    else if (c === '"' || c === "'") { const e = endOfString(i); out.push({ s: src.slice(i + 1, e - 1).replace(/\\(.)/g, "$1") }); i = e; }
    else if (c === "`") { i++; out.push({ tpl: template() }); }
    else if (c === "/" && regexAllowed()) {
      let j = i + 1, cls = false;
      while (j < src.length && (src[j] !== "/" || cls) && src[j] !== "\n") { if (src[j] === "\\") j++; else if (src[j] === "[") cls = true; else if (src[j] === "]") cls = false; j++; }
      i = j + 1;
      while (/[a-z]/.test(src[i] ?? "")) i++;
      out.push("/re/");
    }
    else if (/[\w$]/.test(c)) { let j = i; while (/[\w$]/.test(src[j] ?? "")) j++; out.push(src.slice(i, j)); i = j; }
    else { out.push(c); i++; }
  }
  return out;
}

/** Each literal import specifier of `src` ("from", a bare import, import() and require()), and each new URL(<literal>, import.meta.url) argument. */
function references(src) {
  const t = tokens(src), specs = new Set(), urls = [];
  const str = (x) => (x && typeof x === "object" && "s" in x ? x.s : undefined);
  for (let i = 0; i < t.length; i++) {
    const w = t[i];
    if (w === "from" && str(t[i + 1]) !== undefined) specs.add(str(t[i + 1]));
    else if (w === "import" && str(t[i + 1]) !== undefined) specs.add(str(t[i + 1]));
    else if ((w === "import" || w === "require") && t[i + 1] === "(" && str(t[i + 2]) !== undefined && t[i + 3] === ")") specs.add(str(t[i + 2]));
    else if (w === "new" && t[i + 1] === "URL" && t[i + 2] === "(" && t[i + 4] === "," && t[i + 5] === "import" && t[i + 7] === "meta" && t[i + 9] === "url") {
      const a = t[i + 3];
      if (a && typeof a === "object") urls.push("s" in a ? { literal: a.s } : { template: a.tpl });
    }
  }
  return { specs, urls };
}

// ------------------------------------------------------------------------------------------------ the walk

const builtins = new Set(builtinModules);
const seenFiles = new Set(), seenPackages = new Set(), problems = [];
const nameOf = (spec) => spec.replace(/^((?:@[^/]+\/)?[^/]+).*/, "$1");

/** A third-party package: it resolves from `from`, and so does each entry of its `dependencies`, recursively. */
function checkPackage(name, from) {
  let manifest;
  try { manifest = findPackageJSON(name, pathToFileURL(from)); } catch { /* reported below */ }
  if (!manifest) { problems.push(`${from}: package ${name} not found`); return; }
  const real = realpathSync(manifest);
  if (seenPackages.has(real)) return;
  seenPackages.add(real);
  for (const dep of Object.keys(JSON.parse(readFileSync(real, "utf8")).dependencies ?? {})) checkPackage(dep, real);
}

function walk(file) {
  file = realpathSync(file);
  if (seenFiles.has(file) || !/\.(m?js|cjs)$/.test(file)) return;
  seenFiles.add(file);
  const { specs, urls } = references(readFileSync(file, "utf8"));
  for (const spec of specs) {
    if (spec.startsWith("node:") || builtins.has(spec)) continue;
    if (spec.startsWith(".")) {
      const target = resolve(dirname(file), spec);
      if (!existsSync(target)) problems.push(`${file}: "${spec}" does not exist`);
      else if (statSync(target).isDirectory()) problems.push(`${file}: "${spec}" is a directory, which Node's ESM loader does not import`);
      else walk(target);
      continue;
    }
    let target;
    try { target = fileURLToPath(import.meta.resolve(spec, pathToFileURL(file).href)); }
    catch (e) { problems.push(`${file}: cannot resolve "${spec}": ${String(e.message).split("\n")[0]}`); continue; }
    if (realpathSync(target).includes("/node_modules/")) checkPackage(nameOf(spec), file); else walk(target);
  }
  for (const u of urls) {
    if ("literal" in u) {
      if (!existsSync(resolve(dirname(file), u.literal))) problems.push(`${file}: the file ${u.literal} named by new URL() does not exist`);
    } else {
      const dir = resolve(dirname(file), u.template.slice(0, u.template.includes("${") ? u.template.indexOf("${") : u.template.lastIndexOf("/") + 1));
      if (!existsSync(dir)) problems.push(`${file}: the directory of \`${u.template}\` does not exist`);
      else if (!readdirSync(dir).some((f) => f.endsWith(".node"))) problems.push(`${file}: no .node file in ${dir} (\`${u.template}\`)`);
    }
  }
}

if (args.length === 0) { console.error("check-image-imports: no entry module given"); process.exit(1); }
for (const entry of args) {
  if (existsSync(entry)) walk(resolve(entry));
  else problems.push(`the entry module ${entry} does not exist`);
}
console.log(`checked ${seenFiles.size} first-party files and ${seenPackages.size} packages from ${args.length} entries`);
if (problems.length > 0) { console.error(problems.join("\n")); process.exit(1); }
