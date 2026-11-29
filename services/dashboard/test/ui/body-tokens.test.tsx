// The figure's palette: the `--holo-*` tokens, the same in both themes, and the text colour's contrast on the field (design:
// The figure's palette).
//
// The token names these tests read beyond `--holo-field` and `--holo-fg`: one `--holo-<lobe id>` per lobe and one
// `--holo-<category>` per packet category.
import "./helpers/dom";
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const tokens = readFileSync(new URL("../../ui/src/styles/tokens.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

function block(css: string, selector: string): Record<string, string> {
  const esc = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const m = new RegExp(`(?:^|[}\\s])${esc}\\s*\\{([^}]*)\\}`).exec(css);
  assert.ok(m, `no rule for ${selector}`);
  const out: Record<string, string> = {};
  for (const d of m[1]!.split(";")) { const i = d.indexOf(":"); if (i > 0) out[d.slice(0, i).trim()] = d.slice(i + 1).trim(); }
  return out;
}
const root = block(tokens, ":root");
const darkAuto = block(tokens.slice(tokens.indexOf("@media (prefers-color-scheme: dark)")), ':root:not([data-theme="light"])');
const darkManual = block(tokens, ':root[data-theme="dark"]');
const holo = (set: Record<string, string>) => Object.fromEntries(Object.entries(set).filter(([k]) => k.startsWith("--holo-")));

const lum = (hex: string): number => {
  const h = hex.replace("#", "");
  const full = h.length === 3 ? [...h].map((c) => c + c).join("") : h;
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
};
const ratio = (a: string, b: string): number => { const [x, y] = [lum(a), lum(b)].toSorted((p, q) => q - p); return (x! + 0.05) / (y! + 0.05); };

// @spec DASH-SHELL-THEME-010
test("the figure's tokens are defined on :root: field, grid, linework, the six lobe colours, one per category and the text colour", () => {
  const set = holo(root);
  for (const k of ["--holo-field", "--holo-fg"]) assert.ok(set[k], k);
  for (const lobe of ["thinking", "attention", "mood", "persona", "short-term-memory", "long-term-memory"]) assert.ok(set[`--holo-${lobe}`], `lobe ${lobe}`);
  for (const cat of ["sense", "thought", "voice", "control"]) assert.ok(set[`--holo-${cat}`], `category ${cat}`);
  assert.ok(Object.keys(set).some((k) => /grid/.test(k)), "a grid token");
  assert.ok(Object.keys(set).some((k) => /cyan/.test(k)) && Object.keys(set).some((k) => /magenta/.test(k)), "the cyan and magenta linework");
});

// @spec DASH-SHELL-THEME-010
test("the dark sets give the figure's tokens the same values as :root, so the figure looks the same in both themes", () => {
  for (const [name, dark] of [["dark auto", darkAuto], ["dark manual", darkManual]] as const) {
    for (const [k, v] of Object.entries(holo(dark))) assert.equal(v, root[k], `${name} ${k}`);
  }
  assert.ok(Object.keys(holo(root)).length > 0, "the figure's tokens are defined");
});

// @spec DASH-SHELL-THEME-011
test("--holo-fg reaches 4.5:1 on --holo-field", () => {
  const fg = root["--holo-fg"] ?? "", field = root["--holo-field"] ?? "";
  assert.match(fg, /^#[0-9a-fA-F]{3,6}$/);
  assert.match(field, /^#[0-9a-fA-F]{3,6}$/);
  assert.ok(ratio(fg, field) >= 4.5, `${fg} on ${field}: ${ratio(fg, field).toFixed(2)}`);
});
