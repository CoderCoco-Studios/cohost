/**
 * Which files of a checkout load a native-core addon (native-core CORE-LAY-005). Only a facade's `src/native.ts` may; the
 * layout test compares this list with the facades.
 */
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

/** Directories that hold installed or built files, by name anywhere and by path from the root. */
const SKIPPED_NAMES = new Set([".git", "node_modules", "dist", "dist-ui", "build", "target", "data"]);
const SKIPPED_PATHS = new Set(["docs/.vitepress/cache", ".claude/worktrees", ".remember"]);

/** Every script file under `root` (TypeScript and JavaScript, tests, benchmarks and hidden directories included), as paths relative to it. */
export function scriptFiles(root: string, dir = ""): string[] {
  const out: string[] = [];
  for (const name of readdirSync(join(root, dir))) {
    const rel = dir ? `${dir}/${name}` : name;
    if (SKIPPED_NAMES.has(name) || SKIPPED_PATHS.has(rel)) continue;
    if (statSync(join(root, rel)).isDirectory()) out.push(...scriptFiles(root, rel));
    else if (/\.(?:[cm]?ts|tsx|[cm]?js|jsx)$/.test(name)) out.push(rel);
  }
  return out;
}

/** A call or statement that can load a `.node` file: `require`, `createRequire`, `process.dlopen`, or an import of one. */
const LOADS = /\bcreateRequire\s*\(|\brequire\s*\(|\bprocess\s*\.\s*dlopen\s*\(|\bimport\b[^;\n]*\.node["'`]/;
/**
 * A mention of a native-core addon: a wrapper's name, or `build/native` as a path or as the parts of one (`"build", "native"`),
 * unless the path goes on to one of the generated JavaScript, type or JSON files, which any file may import.
 */
const NAMES_ADDON = /\bcohost-(?:config|store|control)-node\b|["'`]build["'`]\s*,\s*["'`]native["'`]|\bbuild\/native(?!\/[\w.-]+\.(?:js|ts|json)\b)/;

/**
 * Whether a script's text loads a native-core addon: it both mentions one and holds a call that can load it. A file that
 * only names an addon (to copy it, or to check that it exists) loads nothing, and neither does one that loads another file.
 */
export function loadsAddon(text: string): boolean {
  return LOADS.test(text) && NAMES_ADDON.test(text);
}

/** The script files under `root` that load a native-core addon, sorted. */
export function addonLoaders(root: string): string[] {
  return scriptFiles(root).filter((f) => loadsAddon(readFileSync(join(root, f), "utf8"))).toSorted();
}
