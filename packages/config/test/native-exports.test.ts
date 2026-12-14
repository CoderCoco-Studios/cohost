// The facades' exports against the ones before the port (native-core CORE-BND-003): every function and public class method
// `@cohost/config` exported at 2063891 and `@cohost/store` at 1282363 is still exported with the same sync or async nature, but the
// ones the port dropped, each named here with why.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { readRepo, repoRoot } from "./helpers/mise.js";
import { facadeSurface } from "./helpers/facade-surface.js";

/** The exports the port dropped, and why each is gone: its behavior is the crate's alone, or its caller was removed. */
const DROPPED: Record<string, Record<string, string>> = {
  config: {
    schemaAt: "answered a zod schema, and the settings schema is the crate's (CORE-SCH-001)",
    settableSchema: "answered a zod schema, and the settings schema is the crate's (CORE-SCH-001)",
    findWorkspaceRoot: "walked up to a pnpm-workspace.yaml; no location depends on a workspace root (config CFG-DIR-011)",
    unknownKeys: "compared a raw tree with a zod-parsed one; the crate reads unknown keys against its schema, exported as unknownConfigKeys (CORE-SCH-007)",
  },
  store: {
    processIo: "the store command line's terminal, removed with the command line",
    "Store.installKey": "a step of opening the store, which the crate does inside openStore",
    "Store.loadKey": "a step of opening the store, which the crate does inside openStore",
    "Store.migrate": "a step of opening the store, which the crate does inside openStore",
    "Store.seed": "a step of opening the store, which the crate does inside openStore",
  },
};

// @spec CORE-BND-003
test("every function and class method a facade exported before the port keeps its name and its sync or async nature, but the listed drops", () => {
  const before = JSON.parse(readRepo("packages/config/test/fixtures/pre-port-facade-surface.json")) as Record<string, Record<string, string>>;
  for (const pkg of ["config", "store"] as const) {
    const index = join(repoRoot, `packages/${pkg}/dist/index.d.ts`);
    assert.ok(existsSync(index), `${index} is built (mise run build)`);
    const now = facadeSurface(index);
    assert.ok(now.size > 40, `@cohost/${pkg}: only ${now.size} callable exports read: the declarations were read wrong`);
    const was = Object.entries(before[pkg]!);
    assert.ok(was.length > 40, `the fixture holds ${was.length} exports of @cohost/${pkg}`);
    for (const name of Object.keys(DROPPED[pkg]!)) {
      assert.ok(before[pkg]![name] !== undefined, `@cohost/${pkg}: ${name} is listed as dropped but was not exported before the port`);
      assert.equal(now.get(name), undefined, `@cohost/${pkg}: ${name} is listed as dropped but is exported`);
    }
    const changed = was.filter(([name, nature]) => DROPPED[pkg]![name] === undefined && now.get(name) !== nature).map(([name, nature]) => `${name}: ${nature} before, ${now.get(name) ?? "not exported"} now`);
    assert.deepEqual(changed, [], `@cohost/${pkg}`);
  }
});

// @spec CFG-DIR-011
test("no non-test source of @cohost/config looks up a workspace root", () => {
  const dir = join(repoRoot, "packages/config/src");
  for (const name of readdirSync(dir, { recursive: true }) as string[]) {
    if (!name.endsWith(".ts")) continue;
    const text = readFileSync(join(dir, name), "utf8");
    for (const banned of ["findWorkspaceRoot", "find_workspace_root", "pnpm-workspace.yaml"]) {
      assert.ok(!text.includes(banned), `${name} names ${banned}`);
    }
  }
});
