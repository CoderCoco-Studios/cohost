/**
 * The callable surface a facade package exports, read from the declaration files `tsc` writes beside its built output: each exported
 * function, and each public method of each exported class as `Class.method`, with whether it is asynchronous (it returns a promise).
 * Types and non-callable values are left out. Used by native-core CORE-BND-003's test, and how its pre-port fixture was taken.
 */
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";

export type Nature = "sync" | "async";

const nature = (returned: string): Nature => (returned.trim().startsWith("Promise<") ? "async" : "sync");

/** The callable exports of the declaration file `index` and of the local modules it re-exports from. */
export function facadeSurface(index: string): Map<string, Nature> {
  const out = new Map<string, Nature>();
  const visit = (file: string, names?: Map<string, string>): void => {
    if (!existsSync(file)) return;
    const s = readFileSync(file, "utf8");
    const want = (n: string): string | undefined => (names ? names.get(n) : n);
    for (const m of s.matchAll(/export \* from "(\.[^"]+)";/g)) if (!names) visit(join(dirname(file), m[1]!.replace(/\.js$/, ".d.ts")));
    for (const m of s.matchAll(/export (?:type )?\{([^}]*)\} from "(\.[^"]+)";/g)) {
      const map = new Map<string, string>();
      for (const part of m[1]!.split(",").map((p) => p.trim()).filter((p) => p && !p.startsWith("type "))) {
        const [from, as] = part.split(/\s+as\s+/) as [string, string | undefined];
        const exported = want(as ?? from);
        if (exported !== undefined) map.set(from, exported);
      }
      if (map.size > 0 && !m[2]!.includes("build/native")) visit(join(dirname(file), m[2]!.replace(/\.js$/, ".d.ts")), map);
    }
    for (const m of s.matchAll(/export declare function (\w+)(?:<[^(]*?>)?\([\s\S]*?\): ([^;]+);/g)) {
      const n = want(m[1]!);
      if (n !== undefined) out.set(n, nature(m[2]!));
    }
    for (const m of s.matchAll(/export declare const (\w+): (?:<[^(]*?>)?\([^)]*\) => ([^;]+);/g)) {
      const n = want(m[1]!);
      if (n !== undefined) out.set(n, nature(m[2]!));
    }
    for (const m of s.matchAll(/export declare (?:abstract )?class (\w+)[^{]*\{([\s\S]*?)\n\}/g)) {
      const n = want(m[1]!);
      if (n === undefined) continue;
      for (const x of m[2]!.matchAll(/^ {4}(?!private |protected |constructor)(?:static )?(?:readonly )?(\w+)(?:<[^(]*?>)?\([^)]*\): ([^;]+);/gm)) out.set(`${n}.${x[1]!}`, nature(x[2]!));
    }
  };
  visit(index);
  return new Map([...out].toSorted(([a], [b]) => a.localeCompare(b)));
}
