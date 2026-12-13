// The native-core segment's rules that are read from the sources (specs CORE-*): what a wrapper may do and what crosses it, which
// Rust functions have a Rust test, and what the two facade packages may hold in TypeScript.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { readRepo, repoRoot } from "./helpers/mise.js";

const PURE = ["cohost-config", "cohost-store"] as const;

/** Every `.rs` file under a directory of the repository, as paths from the root. */
function rustFiles(dir: string): string[] {
  if (!existsSync(join(repoRoot, dir))) return [];
  return readdirSync(join(repoRoot, dir)).toSorted().flatMap((name) => {
    const rel = `${dir}/${name}`;
    return statSync(join(repoRoot, rel)).isDirectory() ? rustFiles(rel) : name.endsWith(".rs") ? [rel] : [];
  });
}

/** Rust source without its line comments, so a name in prose is not read as a call. */
const code = (text: string): string => text.split("\n").filter((l) => !/^\s*\/\//.test(l)).join("\n");

/** The text of every Rust test of the workspace: the files under each crate's `tests/` and the `#[cfg(test)]` part of a source file. */
function rustTests(): string {
  const crates = readdirSync(join(repoRoot, "crates"));
  const files = crates.flatMap((c) => rustFiles(`crates/${c}/tests`)).map((f) => readRepo(f));
  const inline = crates.flatMap((c) => rustFiles(`crates/${c}/src`)).map((f) => {
    const text = readRepo(f);
    const at = text.indexOf("#[cfg(test)]");
    return at < 0 ? "" : text.slice(at);
  });
  return [...files, ...inline].join("\n");
}

/** The public functions of a pure crate's library (its `generate` program is no part of it). */
function publicFunctions(crate: string): string[] {
  const text = rustFiles(`crates/${crate}/src`).filter((f) => !f.includes("/bin/")).map((f) => readRepo(f)).join("\n");
  return [...new Set([...text.matchAll(/\bpub fn ([a-z_0-9]+)/g)].map((m) => m[1]!))];
}

/** The public functions of `crate` that `source` calls through a path or a value (`api::name(`, `store.name(`) or imports by name. */
function called(crate: string, source: string): string[] {
  const used = [...source.matchAll(new RegExp(`\\buse ${crate.replace("-", "_")}::([^;]+);`, "g"))].map((m) => m[1]!).join(" ");
  return publicFunctions(crate).filter((n) => new RegExp(`(?:::|\\.)${n}\\s*\\(`).test(source) || new RegExp(`\\b${n}\\b`).test(used));
}

const untested = (names: string[], tests: string): string[] => names.filter((n) => !new RegExp(`\\b${n}\\b`).test(tests));

// @spec CORE-LAY-003
test("a wrapper only converts: every crate function it calls has a Rust test, it reads no file, runs no program and opens no database, and a failure is the crate's error JSON", () => {
  const tests = rustTests();
  for (const crate of PURE) {
    const source = code(readRepo(`crates/${crate}-node/src/lib.rs`));
    assert.deepEqual(rustFiles(`crates/${crate}-node/src`), [`crates/${crate}-node/src/lib.rs`], "a wrapper is one file");
    const names = called(crate, source);
    assert.ok(names.length > 30, `${crate}-node calls only ${names.length} functions of ${crate}: the scan missed them`);
    assert.deepEqual(untested(names, tests), [], `functions of ${crate} that ${crate}-node calls and no Rust test names`);
    // Nothing but conversion: the wrapper's own dependencies are napi, JSON and the C library's exit hook, and it does no work of its own.
    const deps = [...readRepo(`crates/${crate}-node/Cargo.toml`).matchAll(/^([\w-]+)\s*=/gm)].map((m) => m[1]!).filter((d) => !["name", "edition", "license", "description", "crate-type"].includes(d));
    assert.deepEqual(deps.filter((d) => ![crate, "napi", "napi-derive", "napi-build", "serde_json", "libc"].includes(d)), [], `${crate}-node's dependencies`);
    for (const work of [/\bstd::fs\b/, /\bfs::/, /\bstd::net\b/, /\bCommand::/, /\brusqlite\b/, /\benv::var\b/, /\bFile::/]) assert.doesNotMatch(source, work, `${crate}-node does ${work.source} itself`);
    // Every error it makes carries the JSON the pure crate encodes.
    const made = [...source.matchAll(/Error::new\(\s*Status::GenericFailure,\s*([^)]*\)?)/g)].map((m) => m[1]!.trim());
    assert.ok(made.length > 0);
    for (const m of made) assert.match(m, /^(?:err\.to_json\(\)|api::error_json(?:_with_out)?\(|json\)|"the job already ran")/, `${crate}-node throws ${m}`);
  }
  // The encoding is a public function of each pure crate, with a Rust test.
  assert.match(readRepo("crates/cohost-config/src/error.rs"), /pub fn encode_error\(/);
  assert.match(readRepo("crates/cohost-store/src/json_api.rs"), /pub fn error_json\(/);
  assert.deepEqual(untested(["encode_error", "to_json", "error_json", "error_json_with_out"], tests), []);
});

// @spec CORE-PAR-002
test("every function of a pure crate that the dashboard server calls is named by a Rust test", () => {
  const server = rustFiles("crates/cohost-dashboard/src").map((f) => code(readRepo(f))).join("\n");
  const tests = rustTests();
  for (const crate of PURE) {
    const names = called(crate, server);
    assert.ok(names.length > 20, `the server calls only ${names.length} functions of ${crate}: the scan missed them`);
    assert.deepEqual(untested(names, tests), [], `functions of ${crate} the server calls and no Rust test names`);
  }
});

/** The Rust type of each parameter and of the result of every function a wrapper exports. */
function exportedSignatures(crate: string): { name: string; types: string[] }[] {
  const source = readRepo(`crates/${crate}-node/src/lib.rs`);
  const found: { name: string; types: string[] }[] = [];
  for (const m of source.matchAll(/#\[napi(?:\([^)]*\))?\]\s*(?:\/\/[^\n]*\n\s*)*pub fn ([a-z_0-9]+)(?:<[^>]*>)?\s*\(([^{;]*?)\)\s*(?:->\s*([^{]+?))?\s*\{/g)) {
    const params = m[2]!.split(/,(?![^<]*>)/).map((p) => p.trim()).filter((p) => p && !/^&?(?:'\w+\s+)?(?:mut\s+)?self$/.test(p)).map((p) => p.slice(p.indexOf(":") + 1).trim());
    found.push({ name: m[1]!, types: [...params, ...(m[3] ? [m[3].trim()] : [])] });
  }
  return found;
}

// @spec CORE-BND-001
test("a wrapper function takes and returns text, a number, a flag, a list of texts or nothing, or a promise of text: no callback, stream or buffer", () => {
  const plain = /^(?:Result<)?(?:Option<)?(?:String|bool|u32|f64|i64|\(\)|Vec<String>|Self)>?>?$/;
  const promise = /^(?:Result<)?(?:AsyncTask<JsonTask>|Object<'(?:env|_)>)>?$/;
  for (const crate of PURE) {
    const fns = exportedSignatures(crate);
    assert.ok(fns.length > 30, `${crate}-node exports only ${fns.length} functions: the scan missed them`);
    for (const f of fns) for (const t of f.types) {
      if (t === "&Env" || t === "&'env Env") continue;
      assert.ok(plain.test(t) || promise.test(t), `${crate}-node ${f.name}: ${t}`);
    }
    assert.doesNotMatch(code(readRepo(`crates/${crate}-node/src/lib.rs`)), /\b(?:Buffer|Uint8Array|ArrayBuffer|JsFunction|Function<|ThreadsafeFunction|FnArgs|ReadableStream|External)\b/, `${crate}-node names a callback, stream or buffer type`);
  }
  // A promise is of text: the two ways the store wrapper makes one resolve with a String.
  const store = readRepo("crates/cohost-store-node/src/lib.rs");
  assert.match(store, /impl Task for JsonTask \{\s*type Output = String;\s*type JsValue = String;/);
  assert.match(store, /create_deferred::<String, Resolver>/);
  assert.doesNotMatch(readRepo("crates/cohost-config-node/src/lib.rs"), /#\[napi\]\s*(?:impl|pub struct)/, "the config wrapper holds no object");
});

// @spec CORE-BND-001
test("the objects that stay live across the boundary are the store handle and the bearer checker, both the store wrapper's", () => {
  const objects = (crate: string): string[] => [...code(readRepo(`crates/${crate}-node/src/lib.rs`)).matchAll(/#\[napi(?:\([^)]*\))?\]\s*pub struct (\w+)/g)].map((m) => m[1]!).toSorted();
  assert.deepEqual(objects("cohost-store"), ["NativeChecker", "StoreHandle"]);
  assert.deepEqual(objects("cohost-config"), []);
});

// @spec CORE-BND-004
test("the store wrapper runs backup, importPlan, importToStore, restoreBackup and checkStore on napi's worker pool and a bearer check on the checker's thread", () => {
  const fns = exportedSignatures("cohost-store");
  const returning = (re: RegExp): string[] => fns.filter((f) => f.types.length > 0 && re.test(f.types.at(-1)!)).map((f) => f.name).toSorted();
  assert.deepEqual(returning(/^AsyncTask<JsonTask>$/), ["backup", "check_store", "import_plan", "import_to_store", "restore_backup"], "the calls that run on the worker pool");
  assert.deepEqual(returning(/^Result<Object<'env>>$/), ["check", "check_bearer"], "the calls a promise settles from another thread");
  const source = code(readRepo("crates/cohost-store-node/src/lib.rs"));
  for (const name of ["check_bearer", "check"]) {
    const at = source.indexOf(`pub fn ${name}<`);
    const body = source.slice(at, source.indexOf("\n    }\n", at));
    assert.match(body, /\.submit\(/, `${name} hands the value to the bearer checker's thread`);
  }
  // The four calls that stay on the Node thread are still asynchronous.
  const facade = readRepo("packages/store/src/store.ts");
  for (const name of ["openStore", "resetCredentials", "dailyBackup", "writeWithRetry"]) assert.match(facade, new RegExp(`(?:async function ${name}\\b|function ${name}\\([^)]*\\)[^{]*:\\s*Promise<|${name}\\([^)]*\\)[^{]*:\\s*Promise<)`), `${name} is asynchronous`);
});

/** The module names a TypeScript file imports or re-exports from. */
const imports = (text: string): string[] => [...text.matchAll(/(?:^|\n)\s*(?:import|export)\b[^;]*?\bfrom\s+"([^"]+)"/g)].map((m) => m[1]!);

// @spec CORE-SCH-001
test("no package but the bus depends on zod or imports it: the settings schema is the crate's", () => {
  const holders: string[] = [];
  const importers: string[] = [];
  const walk = (dir: string): void => {
    for (const name of readdirSync(join(repoRoot, dir))) {
      if (["node_modules", "dist", "dist-ui", "build", "target", ".git", "data"].includes(name)) continue;
      const rel = `${dir}/${name}`;
      if (statSync(join(repoRoot, rel)).isDirectory()) walk(rel);
      else if (name === "package.json") {
        const pkg = JSON.parse(readRepo(rel)) as Record<string, Record<string, string> | undefined>;
        if (["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"].some((k) => pkg[k]?.["zod"] !== undefined)) holders.push(rel);
      } else if (/\.(?:[cm]?ts|tsx|[cm]?js)$/.test(name) && !/\/test\//.test(rel) && imports(readRepo(rel)).includes("zod")) importers.push(rel);
    }
  };
  for (const dir of ["packages", "services", "scripts", "examples"]) if (existsSync(join(repoRoot, dir))) walk(dir);
  assert.ok(!("zod" in ((JSON.parse(readRepo("package.json")) as { dependencies?: object }).dependencies ?? {})));
  assert.deepEqual(holders, ["packages/bus/package.json"]);
  assert.ok(importers.length > 0 && importers.every((f) => f.startsWith("packages/bus/src/")), importers.join(", "));
  // The schema is defined once, in the crate; the facade's parse functions call it.
  assert.ok(existsSync(join(repoRoot, "crates/cohost-config/src/schema/sections.rs")));
  assert.match(readRepo("packages/config/src/schema.ts"), /nativeParseSection\(/);
});

// @spec CORE-SCH-003
test("the config package's settings types are re-exports of the generated config.d.ts, by relative path", () => {
  const schema = readRepo("packages/config/src/schema.ts");
  const generated = readRepo("build/native/config.d.ts");
  const m = /import type \{([^}]+)\} from "\.\.\/\.\.\/\.\.\/build\/native\/config\.js";/.exec(schema);
  assert.ok(m, "schema.ts imports its types from build/native/config.js by relative path");
  const names = m[1]!.split(",").map((s) => s.trim()).filter(Boolean);
  assert.deepEqual(names.toSorted(), ["Config", "Emotion", "ExpressionMap", "LoggingSettings", "ModuleConfig"]);
  assert.match(schema, new RegExp(`export type \\{ ${names.join(", ")} \\};`));
  for (const n of names) {
    assert.match(generated, new RegExp(`export (?:interface|type) ${n}\\b`), `config.d.ts defines ${n}`);
    // No file of the package defines the type itself.
    for (const f of readdirSync(join(repoRoot, "packages/config/src"))) assert.doesNotMatch(readRepo(`packages/config/src/${f}`), new RegExp(`(?:interface|type) ${n}\\s*(?:=|\\{|extends)`), `${f} defines ${n}`);
  }
  assert.match(readRepo("packages/config/src/index.ts"), /export \* from "\.\/schema\.js";/);
});

/** What each source file of a facade package may import beyond the package's own files and the generated ones. */
const CONFIG_FILES: Record<string, string[]> = {
  // TypeScript by design: the logger with its log files and pretty printing, and the outlet the loaders warn through.
  "logging.ts": ["node:fs", "node:os", "node:tty", "node:path", "pino"],
  "log-file.ts": ["node:fs", "node:path"],
  "log-pretty.ts": [],
  "diag.ts": [],
  // `env`, `envOr` and `urls`, and the package's re-exports.
  "index.ts": [],
  // The error class the facade rethrows.
  "errors.ts": [],
  // The addon's loader.
  "native.ts": ["node:module", "node:url"],
  // The entry point of the `models` container, which calls the package and Ollama.
  "pull-models.ts": [],
  // Facades: each is calls into the addon.
  "atomic.ts": [], "editor.ts": [], "egress.ts": [], "models.ts": [], "outbox.ts": [], "paths.ts": [], "pipeline.ts": [], "presentation.ts": [], "projection.ts": [], "schema.ts": [], "units.ts": [],
};
const CONFIG_FACADES = ["atomic.ts", "editor.ts", "egress.ts", "models.ts", "outbox.ts", "paths.ts", "pipeline.ts", "presentation.ts", "projection.ts", "schema.ts", "units.ts"];
const STORE_FILES: Record<string, string[]> = {
  "native.ts": ["node:module", "node:url", "@cohost/config"],
  "errors.ts": [], "index.ts": [],
  "codec.ts": ["@cohost/config"], "deliver.ts": ["@cohost/config"], "keys.ts": [], "outbox.ts": ["@cohost/config"], "paths.ts": ["node:os", "node:path", "@cohost/config"],
  "project.ts": ["node:path", "@cohost/config"], "store.ts": ["@cohost/config"], "token.ts": [],
};

/** The imports of a package's source files that are neither its own files nor the generated ones nor on the file's list. */
function strayImports(dir: string, allowed: Record<string, string[]>): string[] {
  const stray: string[] = [];
  for (const [file, list] of Object.entries(allowed)) for (const from of imports(readRepo(`${dir}/${file}`))) {
    if (/^\.\/[\w-]+\.js$/.test(from) || /^\.\.\/\.\.\/\.\.\/build\/native\/[\w.]+\.js$/.test(from) || list.includes(from)) continue;
    stray.push(`${file}: ${from}`);
  }
  return stray;
}

// @spec CORE-TS-001
test("the config package implements the logger, env, envOr and urls in TypeScript, and every other file is a facade over the addon", () => {
  const dir = "packages/config/src";
  assert.deepEqual(readdirSync(join(repoRoot, dir)).toSorted(), Object.keys(CONFIG_FILES).toSorted());
  assert.deepEqual(strayImports(dir, CONFIG_FILES), []);
  for (const f of CONFIG_FACADES) assert.match(readRepo(`${dir}/${f}`), /from "\.\/native\.js"/, `${f} calls into the addon`);
  // What index.ts itself implements is env, envOr and urls; the rest of it re-exports.
  const index = readRepo(`${dir}/index.ts`);
  assert.deepEqual([...index.matchAll(/^export (?:async )?(?:function|const|class|let) (\w+)/gm)].map((m) => m[1]), ["env", "envOr", "urls"]);
  assert.deepEqual(imports(index).filter((f) => !/^\.\/[\w-]+\.js$/.test(f)), []);
  // The error module holds the class and its types alone, and the logger outlet holds no settings behavior.
  assert.deepEqual([...readRepo(`${dir}/errors.ts`).matchAll(/^export (?:const|function|class) (\w+)/gm)].map((m) => m[1]), ["ConfigError"]);
  assert.deepEqual([...readRepo(`${dir}/diag.ts`).matchAll(/^export (?:const|function|class) (\w+)/gm)].map((m) => m[1]), ["setConfigLogger", "diag"]);
  // No file of the package reads a file, parses YAML or hashes on its own: the logger alone touches the file system.
  for (const f of Object.keys(CONFIG_FILES)) if (!["logging.ts", "log-file.ts"].includes(f)) assert.doesNotMatch(readRepo(`${dir}/${f}`), /\b(?:readFileSync|writeFileSync|createHash|renameSync)\b/, f);
  const pkg = JSON.parse(readRepo("packages/config/package.json")) as { dependencies?: Record<string, string> };
  assert.deepEqual(Object.keys(pkg.dependencies ?? {}), ["pino"], "the package's one dependency is the logger's");
});

// @spec CORE-TS-002
test("the packages of a ported crate hold the listed files alone, and none but the logger reaches past the addon", () => {
  assert.deepEqual(readdirSync(join(repoRoot, "packages/store/src")).toSorted(), Object.keys(STORE_FILES).toSorted());
  assert.deepEqual(strayImports("packages/store/src", STORE_FILES), []);
  assert.deepEqual(strayImports("packages/config/src", CONFIG_FILES), []);
  for (const f of Object.keys(STORE_FILES)) {
    const text = readRepo(`packages/store/src/${f}`);
    // The store's work is the crate's: no file opens a database, encrypts, hashes or reads a file.
    assert.doesNotMatch(text, /node:sqlite|node:crypto|node:fs|\bDatabaseSync\b|\bcreateCipheriv\b|\bscryptSync\b/, f);
    if (!["errors.ts", "index.ts", "native.ts"].includes(f)) assert.match(text, /from "\.\/(?:native|store)\.js"/, `${f} calls into the addon`);
  }
  const pkg = JSON.parse(readRepo("packages/store/package.json")) as { dependencies?: Record<string, string> };
  assert.deepEqual(Object.keys(pkg.dependencies ?? {}), ["@cohost/config"]);
  // The control plane has no TypeScript: its package is the two entry scripts (CORE-LAY-006), and no other package holds a copy.
  assert.deepEqual(readdirSync(join(repoRoot, "packages/control/src")).toSorted(), ["healthcheck.ts", "run-unit.ts"]);
  for (const group of ["packages", "services"]) for (const name of readdirSync(join(repoRoot, group))) {
    const src = `${group}/${name}/src`;
    if (!existsSync(join(repoRoot, src)) || ["packages/store/src", "packages/config/src"].includes(src)) continue;
    const walk = (d: string): string[] => readdirSync(join(repoRoot, d)).flatMap((n) => (statSync(join(repoRoot, d, n)).isDirectory() ? walk(`${d}/${n}`) : /\.(?:ts|tsx)$/.test(n) ? [`${d}/${n}`] : []));
    // No other production file opens the store's database or parses the settings with a schema of its own.
    for (const f of walk(src)) assert.doesNotMatch(readRepo(f), /cohost\.db\b|from "zod"[\s\S]*ConfigSchema|\bmaster\.key\b/, f);
  }
});
