import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync, existsSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../../", import.meta.url));

/** The spec files of the dashboard segments: the dashboard leaves and the dashboard server. */
const SEGMENTS = ["docs/intent/dashboard", "docs/intent/dashboard-server"];

function specFiles(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(join(root, dir)).toSorted()) {
    const p = `${dir}/${name}`;
    if (statSync(join(root, p)).isDirectory()) specFiles(p, out);
    else if (name.endsWith("-specs.md")) out.push(p);
  }
  return out;
}

const DEFINITION = /^\s*- \[[ xD]\] \*\*([A-Z][A-Z0-9]*(?:-[A-Z][A-Z0-9]*)+-\d{3})\*\*/;
const NOTE = /<!--\s*test:\s*([^>]*?)-->/g;

/** Every `<!-- test: -->` path of every spec line, with the line's spec id and where it stands. */
function notes(): { where: string; id: string; path: string }[] {
  const found: { where: string; id: string; path: string }[] = [];
  for (const seg of SEGMENTS) {
    for (const file of specFiles(seg)) {
      readFileSync(join(root, file), "utf8")
        .split("\n")
        .forEach((line, i) => {
          const def = DEFINITION.exec(line);
          if (!def) return;
          for (const n of line.matchAll(NOTE)) {
            for (const raw of n[1].split(",")) {
              const path = raw.trim().replace(/\s.*$/, "");
              if (path) found.push({ where: `${relative(root, join(root, file)).split(sep).join("/")}:${i + 1}`, id: def[1], path });
            }
          }
        });
    }
  }
  return found;
}

// @spec DSRV-PAR-001, DSRV-PAR-003
test("every test note of a dashboard spec line names an existing file that mentions the line's spec id", () => {
  const all = notes();
  assert.ok(all.length > 500, `the scan found only ${all.length} note paths: the specs or the pattern moved`);
  const problems: string[] = [];
  for (const { where, id, path } of all) {
    const file = join(root, path);
    if (!existsSync(file) || !statSync(file).isFile()) problems.push(`${where}: ${id} names ${path}, which is not a file`);
    else if (!readFileSync(file, "utf8").includes(id)) problems.push(`${where}: ${id} names ${path}, which never mentions it`);
  }
  assert.deepEqual(problems, []);
});
