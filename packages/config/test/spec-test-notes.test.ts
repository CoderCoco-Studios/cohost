import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync, existsSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { execFileSync } from "node:child_process";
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
          const id = def?.[1];
          if (!id) return;
          for (const n of line.matchAll(NOTE)) {
            for (const raw of (n[1] ?? "").split(",")) {
              const path = raw.trim().replace(/\s.*$/, "");
              if (path) found.push({ where: `${relative(root, join(root, file)).split(sep).join("/")}:${i + 1}`, id, path });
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

/** The server's leaf prefixes (the preamble of the dashboard-server specs) and the module-contract specs of `POST /inject/event`. */
const SERVER_LEAF = /^(?:DASH-(?:SRV|HOST|SET|VIEWERS|SAY|AV|BODY|SHELL-UNL)-|MOD-TEST-00[2-6]$)/;
const ID = /\b[A-Z][A-Z0-9]*(?:-[A-Z][A-Z0-9]*)+-\d{3}\b/g;
/** The `[x]` server leaves that no test of the crate or of the kept TypeScript cites, each with the reason a test cannot hold it. */
const EXEMPT: Record<string, string> = {
  "DASH-AV-BUILD-011": "a rule about the renderer page's own modules importing no DOM, held by the page's build",
  "DASH-SRV-DOCS-013": "the content of a documentation page",
  "DASH-SRV-DOCS-014": "the content of a documentation page",
  "DASH-SRV-DOCS-015": "the content of a documentation page",
  "DASH-SRV-DOCS-016": "the content of a documentation page",
};

function testSources(): string[] {
  const files = execFileSync("git", ["ls-files", "--", "crates/cohost-dashboard/tests", "services/dashboard/test"], { cwd: root, encoding: "utf8" })
    .split("\n")
    .filter((f) => /\.(?:rs|ts|tsx|mts)$/.test(f) && existsSync(join(root, f)));
  assert.ok(files.length > 50, `only ${files.length} test files found`);
  return files;
}

/** Every id cited in an `@spec` comment of the files: the comment line and the comment lines that follow it. */
function cited(files: string[]): Set<string> {
  const found = new Set<string>();
  for (const f of files) {
    let inComment = false;
    for (const line of readFileSync(join(root, f), "utf8").split("\n")) {
      if (/@spec\b/.test(line)) inComment = true;
      else if (inComment && !/^\s*(?:\/\/|\*|#|\/\*)/.test(line)) inComment = false;
      if (inComment) for (const id of line.match(ID) ?? []) found.add(id);
    }
  }
  return found;
}

/** The server leaf ids that a spec file under `docs/intent` defines, with their marks and whether the line is retired. */
function serverLeaves(): { id: string; mark: string; retired: boolean }[] {
  const out: { id: string; mark: string; retired: boolean }[] = [];
  const walk = (dir: string): void => {
    for (const name of readdirSync(join(root, dir)).toSorted()) {
      const p = `${dir}/${name}`;
      if (statSync(join(root, p)).isDirectory()) walk(p);
      else if (name.endsWith("-specs.md")) {
        for (const line of readFileSync(join(root, p), "utf8").split("\n")) {
          const m = /^\s*- \[([ xD])\] \*\*([A-Z0-9-]+-\d{3})\*\*:\s*(.*)/.exec(line);
          const [, mark = "", id = "", text = ""] = m ?? [];
          if (m && SERVER_LEAF.test(id)) out.push({ id, mark, retired: /^Retired\b/.test(text) });
        }
      }
    }
  };
  walk("docs/intent");
  return out;
}

// @spec DSRV-PAR-001, DSRV-PAR-003
test("every server leaf spec marked [x] and not retired is cited by a test of the crate or of the kept TypeScript, bar the listed exceptions", () => {
  const leaves = serverLeaves();
  assert.ok(leaves.length > 600, `the scan found only ${leaves.length} server leaves: the specs or the pattern moved`);
  const citedIds = cited(testSources());
  const problems: string[] = [];
  for (const { id, mark, retired } of leaves) {
    if (mark !== "x" || retired) continue;
    if (id in EXEMPT) {
      if (citedIds.has(id)) problems.push(`${id} is cited by a test now: drop it from the exceptions`);
    } else if (!citedIds.has(id)) problems.push(`${id} is marked [x] and no test of the crate or of services/dashboard/test cites it`);
  }
  for (const id of Object.keys(EXEMPT)) if (!leaves.some((l) => l.id === id && l.mark === "x")) problems.push(`${id} is excepted but is not an [x] server leaf`);
  assert.deepEqual(problems, []);
});

function markdownFiles(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(join(root, dir)).toSorted()) {
    const p = `${dir}/${name}`;
    if (statSync(join(root, p)).isDirectory()) markdownFiles(p, out);
    else if (name.endsWith(".md")) out.push(p);
  }
  return out;
}

// @spec DSRV-PAR-004
test("no spec or design text of the dashboard segments names the Node server, node:http, the Node process or a source file of a TypeScript server", () => {
  const forbidden =
    /node server|node:http|the node process|createDashboardHandler|(?<![\w/.-])(?:index|routes|feed|access|service|body|args|stack|recovery)\.ts\b/i;
  const hits: string[] = [];
  let scanned = 0;
  for (const seg of SEGMENTS) {
    for (const file of markdownFiles(seg)) {
      scanned++;
      readFileSync(join(root, file), "utf8")
        .split("\n")
        .forEach((line, i) => {
          // The line that states this rule names the forbidden words, and the measurement's baseline row is the recorded
          // baseline of the previous server.
          if (/\*\*DSRV-PAR-004\*\*/.test(line) || /\bbaseline\b/i.test(line)) return;
          if (forbidden.test(line)) hits.push(`${file}:${i + 1}: ${line.slice(0, 120)}`);
        });
    }
  }
  assert.ok(scanned > 20, `only ${scanned} markdown files scanned`);
  assert.deepEqual(hits, []);
});
