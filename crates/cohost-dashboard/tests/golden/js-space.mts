// Records what JavaScript treats as whitespace, for the Rust helpers that must match `String.prototype.trim` and `/\s+/` (DSRV-JS-001,
// DSRV-JS-002): `js-space.json` holds the ranges of code points that `/\s/` matches (checked here to be the ones `trim` removes), and
// the trim and split of a table of inputs. Plain Node, no dependencies; run from the repository root:
//   node crates/cohost-dashboard/tests/golden/js-space.mts
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const ranges: [number, number][] = [];
for (let c = 0; c <= 0x10ffff; c++) {
  if (c >= 0xd800 && c <= 0xdfff) continue; // a lone surrogate is not text a Rust string holds
  const ch = String.fromCodePoint(c);
  const byClass = /\s/.test(ch);
  const byTrim = ch.trim() === "";
  if (byClass !== byTrim) throw new Error(`U+${c.toString(16)}: \\s says ${byClass}, trim says ${byTrim}`);
  if (!byClass) continue;
  const last = ranges.at(-1);
  if (last && last[1] === c - 1) last[1] = c; else ranges.push([c, c]);
}

const inputs = [
  "", " ", "a", " a ", "\ta\n", "a b", "a  b", "a \t\n b", " a b ", "  ", " a ", "﻿a﻿", "\u0085a\u0085", "a\u0085b",
  "a﻿b", "a b", "a  b", "᠎", "a᠎b", "​", "a​b", "　x　y　", "     ", "a\u000bb\u000cc",
  "x\u001fy", "\u001cx", "é é", "😀 😀", " 😀", "a\r\nb", "\r\n", "a  b",
];
const trim = inputs.map((input) => ({ input, output: input.trim() }));
const split = inputs.map((input) => ({ input, output: input.split(/\s+/) }));
writeFileSync(join(here, "js-space.json"), `${JSON.stringify({ whitespace: ranges, trim, split })}\n`);
