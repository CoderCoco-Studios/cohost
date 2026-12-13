/**
 * Another program's writes to a running server's settings store, past the store's validation (the way a damaged or hand-edited store
 * comes about): a child process, because the addon's SQLite and `node:sqlite`'s are two library copies whose file locks and WAL
 * clean-up do not see each other inside one process.
 */
import { execFileSync } from "node:child_process";
import { join } from "node:path";

const file = (dataDir: string): string => join(dataDir, "store", "cohost.db");

/** The stored document of section `path`, undefined when none is stored. */
export function readSection(dataDir: string, path: string): unknown {
  const out = execFileSync(process.execPath, ["-e", `
    const { DatabaseSync } = require("node:sqlite");
    const [file, path] = process.argv.slice(1);
    const db = new DatabaseSync(file, { timeout: 5000 });
    const row = db.prepare("SELECT doc FROM sections WHERE path = ?").get(path);
    db.close();
    process.stdout.write(row ? String(row.doc) : "");
  `, file(dataDir), path], { encoding: "utf8" });
  return out === "" ? undefined : JSON.parse(out);
}

/** Writes the document of section `path` as it is (`undefined` removes it) and raises the revision. */
export function writeSection(dataDir: string, path: string, doc: unknown): void {
  execFileSync(process.execPath, ["-e", `
    const { DatabaseSync } = require("node:sqlite");
    const [file, path, doc] = process.argv.slice(1);
    const db = new DatabaseSync(file, { timeout: 5000 });
    if (doc === "") db.prepare("DELETE FROM sections WHERE path = ?").run(path);
    else db.prepare("INSERT INTO sections (path, doc, updated_at) VALUES (?, ?, ?) ON CONFLICT (path) DO UPDATE SET doc = excluded.doc").run(path, doc, new Date().toISOString());
    db.exec("UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'");
    db.close();
  `, file(dataDir), path, doc === undefined ? "" : JSON.stringify(doc)], { stdio: ["ignore", "ignore", "inherit"] });
}

/** The stored document of section `path` as the text the store holds it, undefined when none is stored: the bytes a save wrote. */
export function readSectionText(dataDir: string, path: string): string | undefined {
  const out = execFileSync(process.execPath, ["-e", `
    const { DatabaseSync } = require("node:sqlite");
    const [file, path] = process.argv.slice(1);
    const db = new DatabaseSync(file, { timeout: 5000 });
    const row = db.prepare("SELECT doc FROM sections WHERE path = ?").get(path);
    db.close();
    process.stdout.write(row ? "=" + String(row.doc) : "");
  `, file(dataDir), path], { encoding: "utf8" });
  return out === "" ? undefined : out.slice(1);
}

/** Removes the control token's verifier, as a store that was never given a token holds none (settings-store STORE-TOK-002). */
export function dropVerifier(dataDir: string): void {
  execFileSync(process.execPath, ["-e", `
    const { DatabaseSync } = require("node:sqlite");
    const db = new DatabaseSync(process.argv[1], { timeout: 5000 });
    db.exec("DELETE FROM meta WHERE key = 'token_verifier'");
    db.close();
  `, file(dataDir)], { stdio: ["ignore", "ignore", "inherit"] });
}
