// The parity of the two wrapped crates with the TypeScript tests before the port (native-core CORE-PAR-001): every CFG- and STORE- spec
// a test of `@cohost/config` or `@cohost/store` cited at the pre-port commits is cited by a test of today, in TypeScript or in Rust, or
// is no longer a spec, so a test that moved or was deleted asserted a behavior that is now tested elsewhere or no longer exists.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { readRepo, repoRoot } from "./helpers/mise.js";

const FIXTURE = "packages/config/test/fixtures/pre-port-spec-ids.txt";
const ID = /\b(?:CFG|STORE)-[A-Z]+(?:-[A-Z]+)*-\d+\b/g;

/** Every file under a directory of the repository whose name passes `keep`, as paths from the root. */
function files(dir: string, keep: (name: string) => boolean): string[] {
  if (!existsSync(join(repoRoot, dir))) return [];
  return readdirSync(join(repoRoot, dir)).toSorted().flatMap((name) => {
    if (["node_modules", "dist", "target"].includes(name)) return [];
    const rel = `${dir}/${name}`;
    return statSync(join(repoRoot, rel)).isDirectory() ? files(rel, keep) : keep(name) ? [rel] : [];
  });
}

/** The spec ids the tests of today cite: the TypeScript tests of every package and service, and the Rust tests of every crate. */
function citedToday(): Set<string> {
  const ts = (name: string): boolean => /\.(?:ts|tsx|mjs)$/.test(name);
  const rs = (name: string): boolean => name.endsWith(".rs");
  const texts: string[] = [];
  for (const group of ["packages", "services"]) {
    for (const p of readdirSync(join(repoRoot, group))) for (const f of files(`${group}/${p}/test`, ts)) if (f !== FIXTURE) texts.push(readRepo(f));
  }
  for (const c of readdirSync(join(repoRoot, "crates"))) {
    for (const f of files(`crates/${c}/tests`, rs)) texts.push(readRepo(f));
    for (const f of files(`crates/${c}/src`, rs)) {
      const text = readRepo(f);
      const at = text.indexOf("#[cfg(test)]");
      if (at >= 0) texts.push(text.slice(at));
    }
  }
  return new Set(texts.flatMap((t) => t.match(ID) ?? []));
}

/** The spec ids defined today: the bold ids of every specs file under docs/intent. */
function definedToday(): Set<string> {
  const specs = files("docs/intent", (name) => name.endsWith("-specs.md")).map((f) => readRepo(f));
  return new Set(specs.flatMap((t) => [...t.matchAll(/\*\*((?:CFG|STORE)-[A-Z]+(?:-[A-Z]+)*-\d+)\*\*/g)].map((m) => m[1]!)));
}

// @spec CORE-PAR-001
test("every CFG- or STORE- spec a pre-port test of the config or the store package cited is cited by a test of today, or is no longer a spec", () => {
  const before = readRepo(FIXTURE).split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
  assert.ok(before.length > 250, `the fixture holds ${before.length} ids: it was read wrong`);
  const cited = citedToday();
  const defined = definedToday();
  assert.ok(defined.size > 300, `only ${defined.size} CFG- and STORE- specs found: the specs were read wrong`);
  const lost = before.filter((id) => defined.has(id) && !cited.has(id));
  assert.deepEqual(lost, [], "specs the pre-port tests asserted that no test of today cites");
});
