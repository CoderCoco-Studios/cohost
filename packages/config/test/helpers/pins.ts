/**
 * What "pinned" means for the two things a build container names by version (desktop-app DESK-BLD-004): the image of a
 * `FROM` instruction and a crate installed with `cargo install`.
 */

/** A Dockerfile's instructions: comment lines dropped and backslash-continued lines joined into one. */
export function dockerInstructions(text: string): string[] {
  const out: string[] = [];
  let open: string | undefined;
  for (const raw of text.split("\n")) {
    const line = raw.trim();
    if (line.startsWith("#") || (line === "" && open === undefined)) continue;
    const more = line.endsWith("\\");
    const part = (more ? line.slice(0, -1) : line).trim();
    open = [open, part].filter((p) => p !== undefined && p !== "").join(" ");
    if (more) continue;
    if (open !== "") out.push(open);
    open = undefined;
  }
  if (open) out.push(open);
  return out;
}

/**
 * Whether an image reference names one image and not whatever a tag points at next: a `sha256` digest, or a tag that
 * starts with a version of at least two numbers (`24.04`, `13.8-slim`, `v2.1.0`), the form every image of the repository
 * uses. No tag, `latest`, a bare major (`26-slim`), a codename (`trixie-slim`) and a variable are not pins.
 */
export function isPinnedImage(ref: string): boolean {
  if (ref.includes("$")) return false;
  const at = ref.indexOf("@");
  if (at >= 0) return /^sha256:[0-9a-f]{64}$/.test(ref.slice(at + 1));
  const name = ref.slice(ref.lastIndexOf("/") + 1);
  const colon = name.indexOf(":");
  return colon >= 0 && /^v?\d+(?:\.\d+)+(?:[-_][\w.-]+)?$/.test(name.slice(colon + 1));
}

/** The `FROM` instructions of a Dockerfile whose image is neither pinned (isPinnedImage), `scratch`, nor an earlier stage. */
export function unpinnedImages(dockerfile: string): string[] {
  const stages = new Set(["scratch"]);
  const out: string[] = [];
  for (const line of dockerInstructions(dockerfile)) {
    const m = /^FROM\s+(?:--\S+\s+)*(\S+)(?:\s+AS\s+(\S+))?/i.exec(line);
    if (!m) continue;
    if (!stages.has(m[1]!) && !isPinnedImage(m[1]!)) out.push(line);
    if (m[2]) stages.add(m[2]);
  }
  return out;
}

/**
 * Whether a `cargo install` command installs exactly one version of `crate`: `crate@<version>` or `--version <version>`
 * where the version is all three numbers, with or without a leading `=`. Cargo reads a full version as exact and anything
 * shorter (`2`, `2.1`), or with another operator, as a range.
 */
export function installsExactVersion(command: string, crate: string): boolean {
  const words = command.split(/\s+/).map((w) => w.replace(/^["']|["']$/g, ""));
  const exact = (v: string | undefined): boolean => v !== undefined && /^=?\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/.test(v.replace(/^["']|["']$/g, ""));
  const named = words.filter((w) => w === crate || w.startsWith(`${crate}@`));
  if (named.length !== 1) return false;
  if (named[0] !== crate) return exact(named[0]!.slice(crate.length + 1));
  const flag = words.findIndex((w) => /^--vers(?:ion)?(?:=|$)/.test(w));
  if (flag < 0) return false;
  const eq = words[flag]!.indexOf("=");
  return exact(eq >= 0 ? words[flag]!.slice(eq + 1) : words[flag + 1]);
}
