//! The settings store (STORE-DB-005 to -007, STORE-SET-001 to -008, STORE-RCV-001, -002, STORE-KEY-002 to -006): the tables, the one
//! write operation for settings, documents and credentials, the reads, and the check of whether the store can be used.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use cohost_config::json_text::holds_unpaired_surrogate;
use cohost_config::pipeline::{
    PathIssue, coerce_empty_numbers, concrete_keys, join_path, placeholder_issues, unknown_keys_in,
};
use cohost_config::projection::SECTION_PATHS;
use cohost_config::schema::engine::UNPAIRED_SURROGATE;
use cohost_config::schema::sections::{SECRET_PATHS, config_schema, config_sections};
use cohost_config::schema::{parse_expression_map, parse_section};
use cohost_config::secrets::secret_path_of;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::db::{Db, DbOptions, is_busy};
use crate::error::{StoreError, StoreIssue};
use crate::keys::{
    Key, Sealed, aad_of, check_private_dir, create_key_file, key_file_path, key_id, loose_mode,
    open as open_sealed, read_key_file, seal,
};
use crate::paths::{iso, store_dir, store_file};
pub use crate::recovery::{
    BackupFile, StorePeek, daily_backup, list_backups, move_damaged_aside, peek_store,
    restore_backup,
};

/// The newest schema version this build knows (STORE-DB-007).
pub const SCHEMA_VERSION: i64 = 1;

/// One step of the store's schema: it takes the tables of one version to the next, inside the migration's transaction.
pub type Migration = fn(&Connection) -> Result<(), StoreError>;

/// The store's migrations, oldest first: `MIGRATIONS[i]` takes schema version `i + 1` to `i + 2`, so there are
/// `SCHEMA_VERSION - 1` of them (STORE-DB-007).
pub const MIGRATIONS: &[Migration] = &[];

/// The tables of the LLD § Tables (STORE-DB-005).
const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS sections (path TEXT PRIMARY KEY, doc TEXT NOT NULL, updated_at TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS documents (
  name TEXT PRIMARY KEY CHECK (name IN ('personality', 'expressions')), body TEXT NOT NULL, updated_at TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS secrets (
  path TEXT PRIMARY KEY, nonce BLOB NOT NULL, tag BLOB NOT NULL, ciphertext BLOB NOT NULL, key_id TEXT NOT NULL, updated_at TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS keys (
  name TEXT PRIMARY KEY, nonce BLOB NOT NULL, tag BLOB NOT NULL, ciphertext BLOB NOT NULL, key_id TEXT NOT NULL, updated_at TEXT NOT NULL
) STRICT;
";
const TABLES: [&str; 5] = ["meta", "sections", "documents", "secrets", "keys"];

/// The longest personality the store holds, in bytes of UTF-8, as the personality route allows.
pub const PERSONALITY_MAX_BYTES: usize = 64 * 1024;

/// The message the store gives for a store newer than this build (STORE-DB-004).
pub const NEWER_MESSAGE: &str = "the settings store is newer than this build: update cohost";

/// Which program opens the store: the dashboard's busy timeout is 250 ms, every other program's 5000 ms (STORE-DB-003).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    Dashboard,
    #[default]
    Other,
}

impl Profile {
    pub fn busy_timeout_ms(self) -> u64 {
        match self {
            Profile::Dashboard => 250,
            Profile::Other => 5000,
        }
    }
}

/// Where a warning goes.
pub type Warn = Box<dyn Fn(&str)>;

pub struct StoreOptions {
    /// The data directory.
    pub data_dir: PathBuf,
    /// The master key file; the default of STORE-KEY-001 when absent.
    pub key_file: Option<PathBuf>,
    pub profile: Profile,
    /// Where the store's warnings go (a loose file mode); standard error by default.
    pub warn: Option<Warn>,
    /// Open even when the master key is missing, wrong or readable by others: `key_problem` then says why, and every operation
    /// that needs the key fails with it. The recovery tasks and `check_store` open this way.
    pub key_optional: bool,
    /// Whether a missing key file may be created (STORE-KEY-002); true by default.
    pub create_key: bool,
    /// Whether a store this call creates is seeded from the examples (STORE-IO-005); false for the new store that replaces a damaged one.
    pub seed: bool,
    /// Where the seed examples are (STORE-IO-005): the opener names it, and a new store that is to be seeded fails without it.
    pub seed_dir: Option<PathBuf>,
}

impl StoreOptions {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            key_file: None,
            profile: Profile::Other,
            warn: None,
            key_optional: false,
            create_key: true,
            seed: true,
            seed_dir: None,
        }
    }
}

/// A change for `write`: sections, documents and credentials to set (a value) or remove (`None` or null).
#[derive(Default, Clone)]
pub struct StoreChange {
    /// Section documents by section path, sparse; `Value::Null` removes the section's row.
    pub sections: Option<Map<String, Value>>,
    /// Remove every section `sections` does not name (an import of settings).
    pub replace_sections: bool,
    /// The personality's Markdown; `Some(None)` removes it.
    pub personality: Option<Option<String>>,
    /// The emotion map; `Some(None)` removes it.
    pub expressions: Option<Option<Value>>,
    /// Credentials by concrete secret path; `None` clears one.
    pub secrets: Option<BTreeMap<String, Option<String>>>,
    /// Remove every credential `secrets` does not name (an import of credentials).
    pub replace_secrets: bool,
}

/// A change prints its credential paths, never their values (STORE-SET-007).
impl std::fmt::Debug for StoreChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreChange")
            .field(
                "sections",
                &self.sections.as_ref().map(|s| s.keys().collect::<Vec<_>>()),
            )
            .field("replace_sections", &self.replace_sections)
            .field(
                "personality",
                &self.personality.as_ref().map(|p| p.as_ref().map(|_| "…")),
            )
            .field(
                "expressions",
                &self.expressions.as_ref().map(|e| e.as_ref().map(|_| "…")),
            )
            .field(
                "secrets",
                &self.secrets.as_ref().map(|s| s.keys().collect::<Vec<_>>()),
            )
            .field("replace_secrets", &self.replace_secrets)
            .finish()
    }
}

/// The revision a writer says it last read (STORE-SET-003).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpectedRevision {
    Is(i64),
    /// A value that is no integer the store can hold (a fraction, a number beyond 64 bits, a value that is not a number): it equals
    /// no revision, so the write is a conflict.
    NoRevision,
}

#[derive(Default, Clone, Debug)]
pub struct WriteOptions {
    /// The revision the writer last read (the settings editor's etag); a different current revision applies nothing (STORE-SET-003).
    /// `None` is a write that gives none, the only unconditional one.
    pub expected_revision: Option<ExpectedRevision>,
    /// The keys this write sets or removes. While the stored settings already fail the schema, only issues at or under these keys
    /// stop the write, so the first fix of a store with several failing keys can be made (STORE-RCV-002).
    pub only: Option<Vec<String>>,
    /// Validate and report as a write would, then roll back.
    pub dry_run: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteResult {
    Committed { revision: i64 },
    Conflict { revision: i64 },
    Invalid { issues: Vec<StoreIssue> },
}

/// A problem that stops the store's use (STORE-RCV-001): the cause is `damaged`, `newer`, `key` or `settings`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreProblem {
    pub cause: String,
    pub message: String,
    pub path: Option<String>,
}

/// The stack read (STORE-SET-008).
#[derive(Clone, Debug)]
pub struct StackRead {
    pub config: Value,
    pub credentials: Vec<String>,
}

type Doc = Map<String, Value>;

fn now() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    iso(ms)
}

pub(crate) fn config_error(e: cohost_config::error::CoreError) -> StoreError {
    StoreError::new("usage", e.message)
}

// ------------------------------------------------------------------------------------------------ tree helpers

fn get_in<'a>(root: &'a Value, segs: &[String]) -> Option<&'a Value> {
    let mut cur = root;
    for s in segs {
        cur = cur.as_object()?.get(s)?;
    }
    Some(cur)
}

fn set_in(root: &mut Doc, segs: &[&str], value: Value) {
    let (last, parents) = segs.split_last().expect("a path has a segment");
    let mut cur = root;
    for s in parents {
        let entry = cur
            .entry((*s).to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        cur = entry.as_object_mut().expect("just made an object");
    }
    cur.insert((*last).to_string(), value);
}

/// Deletes the key at `segs` and every parent mapping the deletion leaves empty.
fn delete_in(root: &mut Doc, segs: &[String]) {
    let Some((head, rest)) = segs.split_first() else {
        return;
    };
    if rest.is_empty() {
        root.shift_remove(head);
        return;
    }
    let Some(child) = root.get_mut(head).and_then(Value::as_object_mut) else {
        return;
    };
    delete_in(child, rest);
    if child.is_empty() {
        root.shift_remove(head);
    }
}

/// The section a dotted path belongs to (`brain.salience.cooldown_ms` → `brain.salience`), or `None`.
pub fn section_of(path: &str) -> Option<&'static str> {
    SECTION_PATHS
        .iter()
        .filter(|s| path == **s || path.starts_with(&format!("{s}.")))
        .max_by_key(|s| s.len())
        .copied()
}

/// Removes every value at a secret path from a section document: an empty one silently, a set one reported by path (never its
/// value). Settings documents never hold a credential.
fn strip_secrets(section: &str, doc: &mut Value) -> Vec<String> {
    let mut held = Vec::new();
    let Some(map) = doc.as_object_mut() else {
        return held;
    };
    for pattern in SECRET_PATHS {
        let Some(rest) = pattern.strip_prefix(&format!("{section}.")) else {
            continue;
        };
        let segs: Vec<&str> = rest.split('.').collect();
        let snapshot = Value::Object(map.clone());
        for keys in concrete_keys(&snapshot, &segs, &[]) {
            if let Some(v) = get_in(&snapshot, &keys)
                && !v.is_null()
                && v != ""
            {
                held.push(format!("{section}.{}", keys.join(".")));
            }
            delete_in(map, &keys);
        }
    }
    held
}

/// The examples a new store is seeded from (STORE-IO-005).
pub const SEED_SETTINGS: &str = "config.example.yaml";
pub const SEED_PERSONALITY: &str = "personality.example.md";
pub const SEED_EXPRESSIONS: &str = "expressions.example.yaml";

/// The result of splitting a settings tree into section documents.
pub struct Split {
    pub sections: Doc,
    pub issues: Vec<StoreIssue>,
    /// The paths of credentials the tree held, which were removed from it.
    pub credentials: Vec<String>,
}

/// Splits a settings tree, nested as the schema nests it, into section documents (STORE-DB-005). A top-level key or `brain` key that
/// names no section is an issue, as is a section that is not a mapping; values at secret paths are removed and listed.
pub fn split_settings(tree: &Value) -> Split {
    let mut out = Split {
        sections: Map::new(),
        issues: Vec::new(),
        credentials: Vec::new(),
    };
    let map = match tree {
        Value::Null => return out,
        Value::Object(m) => m,
        _ => {
            out.issues.push(StoreIssue {
                path: String::new(),
                message: "the settings must be a mapping of sections".into(),
            });
            return out;
        }
    };
    let mut take = |path: String, value: &Value| {
        if !SECTION_PATHS.contains(&path.as_str()) {
            out.issues.push(StoreIssue {
                path,
                message: "not a settings section of this build".into(),
            });
            return;
        }
        if value.is_null() {
            return;
        }
        let mut doc = coerce_empty_numbers(value);
        if doc.is_object() {
            out.credentials.extend(strip_secrets(&path, &mut doc));
            if doc.as_object().is_some_and(Map::is_empty) {
                return;
            }
        }
        out.sections.insert(path, doc);
    };
    for (k, v) in map {
        match (k.as_str(), v) {
            ("brain", Value::Object(sub)) => sub
                .iter()
                .for_each(|(s, sv)| take(format!("brain.{s}"), sv)),
            ("brain", Value::Null) => {}
            _ => take(k.clone(), v),
        }
    }
    out
}

/// The nested settings tree of section documents, sparse: what an export's `settings` holds.
pub fn assemble_settings(sections: &Doc) -> Doc {
    let mut tree = Map::new();
    for path in SECTION_PATHS {
        if let Some(doc) = sections.get(*path)
            && !doc.is_null()
        {
            let segs: Vec<&str> = path.split('.').collect();
            set_in(&mut tree, &segs, doc.clone());
        }
    }
    tree
}

/// Fills each top-level section the stored settings do not hold with an empty mapping, so its keys take their schema defaults:
/// a section with no stored key is no row (STORE-DB-005), not a missing section.
fn with_all_sections(tree: &mut Doc) {
    for name in config_sections() {
        tree.entry(name.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
}

fn whole_tree(sections: &Doc) -> Doc {
    let mut tree = match coerce_empty_numbers(&Value::Object(assemble_settings(sections))) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    with_all_sections(&mut tree);
    tree
}

fn unknown_issues(raw: &Doc) -> Vec<StoreIssue> {
    unknown_keys_in(&Value::Object(raw.clone()), config_schema(), "")
        .into_iter()
        .map(|path| StoreIssue {
            path,
            message: "not a setting of this build".into(),
        })
        .collect()
}

/// Every issue of an assembled tree against the settings schema, null values dropped, unknown keys included.
fn settings_issues(sections: &Doc) -> Result<Vec<StoreIssue>, StoreError> {
    let tree = whole_tree(sections);
    let r = parse_section("", Some(&Value::Object(tree.clone()))).map_err(config_error)?;
    if r.issues.is_empty() {
        return Ok(unknown_issues(&tree));
    }
    let issues: Vec<StoreIssue> = r
        .issues
        .iter()
        .map(|i| StoreIssue {
            path: join_path(&i.path),
            message: i.message.clone(),
        })
        .collect();
    // Unknown keys are found against a parse that succeeds: drop the failing keys from a copy and parse it again, so one write
    // reports both kinds.
    let mut rest = tree;
    for i in &r.issues {
        let segs: Vec<String> = i
            .path
            .iter()
            .map(|s| join_path(std::slice::from_ref(s)))
            .collect();
        delete_in(&mut rest, &segs);
    }
    with_all_sections(&mut rest);
    let again = parse_section("", Some(&Value::Object(rest.clone()))).map_err(config_error)?;
    Ok(if again.issues.is_empty() {
        let mut all = issues;
        all.extend(unknown_issues(&rest));
        all
    } else {
        issues
    })
}

fn covers(only: &[String], path: &str) -> bool {
    only.iter().any(|k| {
        path == k || path.starts_with(&format!("{k}.")) || k.starts_with(&format!("{path}."))
    })
}

/// The issue of a text no schema reads (the personality, a credential, the text of an import's file) that holds an unpaired UTF-16
/// surrogate, as the config crate's reader of boundary JSON marks one (STORE-SET-009, STORE-IO-007): the problem the schema reports
/// for a setting's text (config CFG-SCH-120), at `path`.
// @spec STORE-SET-009
pub fn text_issue(path: &str, text: &str) -> Option<StoreIssue> {
    holds_unpaired_surrogate(text).then(|| StoreIssue {
        path: path.into(),
        message: UNPAIRED_SURROGATE.into(),
    })
}

fn personality_issue(text: &str) -> Option<StoreIssue> {
    text_issue("personality", text).or_else(|| {
        (text.len() > PERSONALITY_MAX_BYTES).then(|| StoreIssue {
            path: "personality".into(),
            message: format!("is longer than {PERSONALITY_MAX_BYTES} bytes"),
        })
    })
}

fn expressions_issues(value: &Value) -> Result<Vec<StoreIssue>, StoreError> {
    let r = parse_expression_map(Some(value));
    Ok(r.issues
        .iter()
        .map(|i| {
            let mut p = vec!["expressions".to_string()];
            p.extend(i.path.iter().map(|s| join_path(std::slice::from_ref(s))));
            StoreIssue {
                path: p.join("."),
                message: i.message.clone(),
            }
        })
        .collect())
}

/// C0 control characters and DEL: never part of a credential (STORE-SET-005).
fn has_control_char(s: &str) -> bool {
    s.chars().any(|c| c < '\u{20}' || c == '\u{7f}')
}

fn path_issue(p: PathIssue) -> StoreIssue {
    StoreIssue {
        path: p.path,
        message: p.message,
    }
}

// ------------------------------------------------------------------------------------------------ rows over a connection

pub(crate) fn meta_get(c: &Connection, key: &str) -> Result<Option<String>, StoreError> {
    Ok(
        c.query_row("SELECT value FROM meta WHERE key = ?", [key], |r| r.get(0))
            .optional()?,
    )
}

pub(crate) fn meta_set(c: &Connection, key: &str, value: &str) -> Result<(), StoreError> {
    c.execute(
        "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        (key, value),
    )?;
    Ok(())
}

pub(crate) fn revision_of(c: &Connection) -> Result<i64, StoreError> {
    match meta_get(c, "revision")? {
        None => Ok(0),
        Some(v) => v.parse().map_err(|_| {
            StoreError::new(
                "damaged",
                "the settings store is damaged: meta.revision is not a number",
            )
        }),
    }
}

/// Sets the revision to one more than `before` (STORE-DB-006, STORE-DB-011); call inside a write transaction.
pub(crate) fn bump(c: &Connection, before: i64) -> Result<i64, StoreError> {
    meta_set(c, "revision", &(before + 1).to_string())?;
    Ok(before + 1)
}

pub(crate) fn read_sections(c: &Connection) -> Result<Doc, StoreError> {
    let mut stmt = c.prepare("SELECT path, doc FROM sections ORDER BY path")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Map::new();
    for row in rows {
        let (path, doc) = row?;
        let value = serde_json::from_str(&doc).map_err(|e| {
            StoreError::new(
                "damaged",
                format!("the settings store is damaged: sections.{path} is not JSON ({e})"),
            )
        })?;
        out.insert(path, value);
    }
    Ok(out)
}

pub(crate) fn read_document(c: &Connection, name: &str) -> Result<Option<String>, StoreError> {
    Ok(
        c.query_row("SELECT body FROM documents WHERE name = ?", [name], |r| {
            r.get(0)
        })
        .optional()?,
    )
}

pub(crate) fn secret_paths_of(c: &Connection) -> Result<Vec<String>, StoreError> {
    let mut stmt = c.prepare("SELECT path FROM secrets ORDER BY path")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What opens a sealed row: the key (or why there is none) and the store the rows belong to.
pub(crate) struct Vault<'a> {
    pub(crate) key: Option<&'a Key>,
    pub(crate) problem: Option<&'a StoreError>,
    pub(crate) store_id: &'a str,
    pub(crate) file: &'a Path,
}

impl Vault<'_> {
    pub(crate) fn key(&self) -> Result<&Key, StoreError> {
        self.key.ok_or_else(|| {
            self.problem.cloned().unwrap_or_else(|| {
                StoreError::new(
                    "key-missing",
                    format!("the master key of {} is not available", self.file.display()),
                )
            })
        })
    }

    pub(crate) fn put(
        &self,
        c: &Connection,
        table: &str,
        name: &str,
        plain: &[u8],
    ) -> Result<(), StoreError> {
        let key = self.key()?;
        let id = key_id(key);
        if meta_get(c, "key_id")?.is_none() {
            meta_set(c, "key_id", &id)?;
        }
        let s = seal(key, &aad_of(self.store_id, table, name), plain)?;
        let col = if table == "secrets" { "path" } else { "name" };
        c.execute(
            &format!(
                "INSERT INTO {table} ({col}, nonce, tag, ciphertext, key_id, updated_at) VALUES (?, ?, ?, ?, ?, ?) \
                 ON CONFLICT ({col}) DO UPDATE SET nonce = excluded.nonce, tag = excluded.tag, ciphertext = excluded.ciphertext, \
                 key_id = excluded.key_id, updated_at = excluded.updated_at"
            ),
            (name, s.nonce.as_slice(), s.tag.as_slice(), s.ciphertext.as_slice(), id, now()),
        )?;
        Ok(())
    }

    pub(crate) fn unseal(
        &self,
        table: &str,
        name: &str,
        row: &SealedRow,
    ) -> Result<Vec<u8>, StoreError> {
        let key = self.key()?;
        if row.key_id != key_id(key) {
            return Err(StoreError::new(
                "key-wrong",
                format!(
                    "{table}.{name} in the settings store {} is encrypted under the key {}, not the current key {}",
                    self.file.display(),
                    row.key_id,
                    key_id(key)
                ),
            ));
        }
        let damaged = || {
            StoreError::new(
                "damaged",
                format!(
                    "the settings store {} is damaged: {table}.{name} does not decrypt under the master key",
                    self.file.display()
                ),
            )
        };
        let sealed = Sealed {
            nonce: row.nonce.as_slice().try_into().map_err(|_| damaged())?,
            tag: row.tag.as_slice().try_into().map_err(|_| damaged())?,
            ciphertext: row.ciphertext.clone(),
        };
        open_sealed(key, &aad_of(self.store_id, table, name), &sealed).ok_or_else(damaged)
    }

    pub(crate) fn row(
        &self,
        c: &Connection,
        table: &str,
        name: &str,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        let col = if table == "secrets" { "path" } else { "name" };
        let row = c
            .query_row(
                &format!("SELECT nonce, tag, ciphertext, key_id FROM {table} WHERE {col} = ?"),
                [name],
                SealedRow::from_row,
            )
            .optional()?;
        row.map(|r| self.unseal(table, name, &r)).transpose()
    }

    /// Decrypts every row of `secrets` and `keys`, failing with a `damaged` error naming the first that does not (STORE-KEY-006).
    fn verify(&self, c: &Connection) -> Result<(), StoreError> {
        for table in ["secrets", "keys"] {
            let col = if table == "secrets" { "path" } else { "name" };
            let mut stmt = c.prepare(&format!(
                "SELECT {col}, nonce, tag, ciphertext, key_id FROM {table} ORDER BY {col}"
            ))?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, SealedRow::from_offset(r, 1)?))
            })?;
            for row in rows {
                let (name, sealed) = row?;
                self.unseal(table, &name, &sealed)?;
            }
        }
        Ok(())
    }
}

pub(crate) struct SealedRow {
    pub(crate) nonce: Vec<u8>,
    pub(crate) tag: Vec<u8>,
    pub(crate) ciphertext: Vec<u8>,
    pub(crate) key_id: String,
}

impl SealedRow {
    pub(crate) fn from_offset(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            nonce: r.get(at)?,
            tag: r.get(at + 1)?,
            ciphertext: r.get(at + 2)?,
            key_id: r.get(at + 3)?,
        })
    }
    fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Self::from_offset(r, 0)
    }
}

// ------------------------------------------------------------------------------------------------ the store

pub struct Store {
    pub(crate) db: Db,
    pub(crate) data: PathBuf,
    pub(crate) file: PathBuf,
    pub(crate) key_file: PathBuf,
    pub(crate) busy_timeout_ms: u64,
    pub(crate) store_id: String,
    pub(crate) key: Option<Key>,
    pub(crate) key_problem: Option<StoreError>,
    /// The session key and the revision it was read at (STORE-TOK-004).
    pub(crate) session: Option<(i64, Option<Key>)>,
}

/// The first failure of the integrity, table and meta checks of STORE-DB-004, named by `file` (the store, or the backup the owner
/// gave when `db` reads a private copy of it); returns the schema version.
pub(crate) fn check_shape(db: &Db, file: &Path) -> Result<i64, StoreError> {
    let damaged = |why: String| {
        StoreError::new(
            "damaged",
            format!("the settings store {} is damaged: {why}", file.display()),
        )
    };
    db.check_integrity_as(file)?;
    let c = db.conn();
    let mut stmt = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .map_err(|e| damaged(e.to_string()))?;
    let present: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .map_err(|e| damaged(e.to_string()))?
        .collect::<Result<_, _>>()
        .map_err(|e| damaged(e.to_string()))?;
    let missing: Vec<&str> = TABLES
        .iter()
        .copied()
        .filter(|t| !present.iter().any(|p| p == t))
        .collect();
    if !missing.is_empty() {
        return Err(damaged(format!(
            "the table{} {} {} missing",
            if missing.len() > 1 { "s" } else { "" },
            missing.join(", "),
            if missing.len() > 1 { "are" } else { "is" }
        )));
    }
    let version = meta_get(c, "schema_version")?
        .ok_or_else(|| damaged("meta.schema_version is missing".into()))?;
    if meta_get(c, "store_id")?.is_none() {
        return Err(damaged("meta.store_id is missing".into()));
    }
    let n: i64 = version
        .parse()
        .ok()
        .filter(|v| *v >= 1)
        .ok_or_else(|| damaged(format!("meta.schema_version is not a version: {version}")))?;
    if n > SCHEMA_VERSION {
        return Err(StoreError::new(
            "newer",
            format!(
                "{NEWER_MESSAGE} ({} has schema version {n}; this build knows {SCHEMA_VERSION})",
                file.display()
            ),
        ));
    }
    Ok(n)
}

fn warn_loose_modes(file: &Path, warn: &dyn Fn(&str)) {
    let name = file.display().to_string();
    let loose: Vec<String> = [name.clone(), format!("{name}-wal"), format!("{name}-shm")]
        .into_iter()
        .filter(|f| fs::metadata(f).is_ok_and(|m| loose_mode(m.mode())))
        .collect();
    if !loose.is_empty() {
        warn(&format!(
            "the settings store {} {} can be read by other users; run: chmod 600 {}",
            if loose.len() > 1 { "files" } else { "file" },
            loose.join(", "),
            loose.join(" ")
        ));
    }
}

fn random_hex(bytes: usize) -> Result<String, StoreError> {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).map_err(|e| StoreError::new("io", format!("no randomness: {e}")))?;
    Ok(hex::encode(b))
}

/// The key files beside `key_file` that an earlier rotation, restore or discard kept (`master.key.<label>-<stamp>`).
pub(crate) fn kept_key_files(key_file: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (
        key_file.parent(),
        key_file.file_name().and_then(|n| n.to_str()),
    ) else {
        return Vec::new();
    };
    let stamped = |s: &str| {
        s.len() == 16
            && s.bytes().enumerate().all(|(i, b)| {
                if i == 8 {
                    b == b'T'
                } else if i == 15 {
                    b == b'Z'
                } else {
                    b.is_ascii_digit()
                }
            })
    };
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut kept: Vec<PathBuf> = read
        .filter_map(Result::ok)
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.strip_prefix(&format!("{name}."))
                .and_then(|r| r.split_once('-'))
                .is_some_and(|(label, st)| {
                    ["rotated", "replaced", "discarded"].contains(&label) && stamped(st)
                })
        })
        .map(|e| e.path())
        .collect();
    kept.sort();
    kept.reverse();
    kept
}

/// The default master key file of STORE-KEY-001, from `HOME` and `COHOST_KEY_FILE` as `key_file_path` reads them. The dashboard's start path
/// calls it only outside a test run (DSRV-LOC-003).
pub fn default_key_file() -> Result<PathBuf, StoreError> {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .ok_or_else(|| StoreError::new("usage", "HOME is not set, so the master key file's place (~/.config/cohost/master.key) is unknown; set HOME or name the key file"))?;
    key_file_path(
        std::env::var_os("COHOST_TEST_ENV").is_some_and(|v| !v.is_empty()),
        std::env::var("COHOST_KEY_FILE").ok().as_deref(),
        Path::new(&home),
    )
}

impl Store {
    pub(crate) fn default_key_file() -> Result<PathBuf, StoreError> {
        default_key_file()
    }

    /// Opens the store, creating and seeding it when it does not exist (STORE-DB-002 to -004, -007, -009; STORE-KEY-002 to -005).
    // @spec STORE-DB-002, STORE-DB-003, STORE-DB-004, STORE-DB-007, STORE-DB-009, STORE-KEY-002, STORE-KEY-003, STORE-KEY-004
    // @spec STORE-IO-005
    pub fn open(opts: &StoreOptions) -> Result<Store, StoreError> {
        let warn_default = |m: &str| eprintln!("{m}");
        let warn: &dyn Fn(&str) = match &opts.warn {
            Some(w) => w.as_ref(),
            None => &warn_default,
        };
        let busy = opts.profile.busy_timeout_ms();
        let dir = store_dir(&opts.data_dir);
        if fs::metadata(&dir).is_ok_and(|m| loose_mode(m.mode())) {
            warn(&format!(
                "the settings store directory {} can be read by other users; run: chmod 700 {}",
                dir.display(),
                dir.display()
            ));
        }
        let key_file = match &opts.key_file {
            Some(k) => k.clone(),
            None => default_key_file()?,
        };
        let file = store_file(&opts.data_dir);
        if opts.seed && opts.seed_dir.is_none() && !file.exists() {
            // Refused before the database or the master key is made, so a refused open leaves nothing behind.
            return Err(no_seed_dir());
        }
        // A file SQLite cannot open, set up or read is a damaged store, whatever the reason; one another program holds locked is not.
        let unusable = |what: &str| {
            let (file, what) = (file.clone(), what.to_string());
            move |e: StoreError| {
                if e.kind == "sqlite" && !is_busy(&e) {
                    StoreError::new(
                        "damaged",
                        format!(
                            "the settings store {} {what}: {}",
                            file.display(),
                            e.message
                        ),
                    )
                } else {
                    e
                }
            }
        };
        let mut db = Db::open_in(
            &opts.data_dir,
            DbOptions {
                busy_timeout_ms: busy,
                read_only: false,
            },
        )
        .map_err(unusable("cannot be opened"))?;
        let empty: i64 = db
            .read_one("SELECT count(*) FROM sqlite_master")
            .map_err(unusable("is damaged"))?;
        let mut created = false;
        if empty == 0 {
            // A new file has no tables: create them and the meta rows in one transaction; a program that loses the race finds them made.
            let store_id = random_hex(16)?;
            created = db.immediate(|c| {
                c.execute_batch(SCHEMA_SQL)?;
                if meta_get(c, "schema_version")?.is_some() {
                    return Ok(false);
                }
                meta_set(c, "schema_version", &SCHEMA_VERSION.to_string())?;
                meta_set(c, "store_id", &store_id)?;
                meta_set(c, "revision", "0")?;
                meta_set(c, "created_at", &now())?;
                Ok(true)
            })?;
        }
        let opened = Self::finish_open(db, opts, file.clone(), key_file, created, warn);
        if created && opened.is_err() {
            // Creating a store is whole or nothing (STORE-DB-009): one left with tables and no seed would be taken for an existing
            // store at the next open and stay empty. The connection is closed by now.
            for f in [
                file.display().to_string(),
                format!("{}-wal", file.display()),
                format!("{}-shm", file.display()),
            ] {
                let _ = fs::remove_file(f);
            }
        }
        opened
    }

    /// The rest of an open, once the tables exist: the checks of STORE-DB-004, the master key and, for a store this open created,
    /// the seed. The connection is closed when this returns a failure.
    fn finish_open(
        db: Db,
        opts: &StoreOptions,
        file: PathBuf,
        key_file: PathBuf,
        created: bool,
        warn: &dyn Fn(&str),
    ) -> Result<Store, StoreError> {
        let version = check_shape(&db, &file)?;
        warn_loose_modes(&file, warn);
        let store_id = meta_get(db.conn(), "store_id")?.unwrap_or_default();
        let mut store = Store {
            db,
            data: opts.data_dir.clone(),
            file,
            key_file,
            busy_timeout_ms: opts.profile.busy_timeout_ms(),
            store_id,
            key: None,
            key_problem: None,
            session: None,
        };
        if version < SCHEMA_VERSION {
            store.migrate(version, &MIGRATIONS[(version - 1) as usize..])?;
        }
        store.load_key(opts.key_optional, opts.create_key)?;
        if created && opts.seed {
            // The seed directory is the opener's to name (the app's layout, DSRV-LOC-005): the store has none of its own.
            let Some(dir) = opts.seed_dir.clone() else {
                drop(store);
                return Err(no_seed_dir());
            };
            let seeded = store.seed(&dir);
            let issues = match &seeded {
                Ok(i) => i.clone(),
                Err(_) => Vec::new(),
            };
            if seeded.is_err() || !issues.is_empty() {
                drop(store);
                seeded?;
                let list = issues
                    .iter()
                    .map(|i| {
                        format!(
                            "  {}: {}",
                            if i.path.is_empty() { "(file)" } else { &i.path },
                            i.message
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(StoreError::invalid(
                    format!("the seed examples do not validate:\n{list}"),
                    issues,
                ));
            }
        }
        Ok(store)
    }

    /// Seeds a new store from the committed examples (STORE-IO-005); returns the issues that stop it.
    // @spec STORE-IO-005
    pub fn seed(&mut self, dir: &Path) -> Result<Vec<StoreIssue>, StoreError> {
        let read = |name: &str| fs::read_to_string(dir.join(name)).ok();
        let issue = |message: String| {
            vec![StoreIssue {
                path: String::new(),
                message,
            }]
        };
        let Some(settings_text) = read(SEED_SETTINGS) else {
            return Ok(issue(format!(
                "no seed: {} cannot be read",
                dir.join(SEED_SETTINGS).display()
            )));
        };
        let yaml = |text: &str| {
            cohost_config::yaml::parse_yaml(text)
                .map_err(|e| format!("a seed example is not valid YAML: {}", e.message()))
        };
        let tree = match yaml(&settings_text) {
            Ok(t) => t,
            Err(m) => return Ok(issue(m)),
        };
        let expressions = match read(SEED_EXPRESSIONS).map(|t| yaml(&t)).transpose() {
            Ok(e) => e,
            Err(m) => return Ok(issue(m)),
        };
        let split = split_settings(&tree);
        if !split.issues.is_empty() {
            return Ok(split.issues);
        }
        let change = StoreChange {
            sections: Some(split.sections),
            replace_sections: true,
            personality: read(SEED_PERSONALITY).map(Some),
            expressions: expressions.filter(|e| !e.is_null()).map(Some),
            ..StoreChange::default()
        };
        Ok(match self.write(&change, &WriteOptions::default())? {
            WriteResult::Committed { .. } => Vec::new(),
            WriteResult::Invalid { issues } => issues,
            WriteResult::Conflict { .. } => {
                issue("the store changed while it was being seeded".into())
            }
        })
    }

    pub fn file(&self) -> &Path {
        &self.file
    }
    pub fn key_file(&self) -> &Path {
        &self.key_file
    }
    pub fn data_dir(&self) -> &Path {
        &self.data
    }
    pub fn store_id(&self) -> Result<String, StoreError> {
        Ok(self.store_id.clone())
    }
    pub fn busy_timeout_ms(&self) -> u64 {
        self.busy_timeout_ms
    }
    /// Why the master key cannot be used, when the store was opened with `key_optional`.
    pub fn key_problem(&self) -> Option<&StoreError> {
        self.key_problem.as_ref()
    }

    pub(crate) fn vault(&self) -> Vault<'_> {
        Vault {
            key: self.key.as_ref(),
            problem: self.key_problem.as_ref(),
            store_id: &self.store_id,
            file: &self.file,
        }
    }

    /// `meta.revision`: incremented by every committed write (STORE-DB-006); the settings editor's etag.
    pub fn revision(&self) -> Result<i64, StoreError> {
        revision_of(self.db.conn())
    }

    /// Takes the store from schema version `from` through each of `migrations`: a backup first (STORE-DB-008), then every step
    /// and the new `meta.schema_version` in one transaction. A step that fails rolls the whole transaction back, so the file is
    /// as it was, and the store is refused as damaged (STORE-DB-007). No steps is no backup and no change.
    // @spec STORE-DB-007
    pub fn migrate(&mut self, from: i64, migrations: &[Migration]) -> Result<(), StoreError> {
        if migrations.is_empty() {
            return Ok(());
        }
        self.backup(None)?;
        let file = self.file.clone();
        let to = from + migrations.len() as i64;
        self.immediate(|c| {
            for (step, m) in (from..).zip(migrations) {
                m(c).map_err(|e| {
                    StoreError::new(
                        "damaged",
                        format!(
                            "the settings store {} could not be migrated from schema version {step} to {}: {}; it was left as it was",
                            file.display(),
                            step + 1,
                            e.message
                        ),
                    )
                })?;
            }
            meta_set(c, "schema_version", &to.to_string())
        })
    }

    /// Runs `f` in one `BEGIN IMMEDIATE` transaction, naming the store when another program holds the lock (STORE-SET-004).
    pub(crate) fn immediate<T>(
        &mut self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let file = self.file.clone();
        self.db.immediate(f).map_err(|e| {
            if is_busy(&e) {
                StoreError::new(
                    "busy",
                    format!(
                        "the settings store {} is busy: another program is writing (SQLITE_BUSY); nothing was changed",
                        file.display()
                    ),
                )
            } else {
                e
            }
        })
    }

    fn credential_counts(&self) -> Result<(i64, i64), StoreError> {
        let c = self.db.conn();
        Ok((
            c.query_row("SELECT count(*) FROM secrets", [], |r| r.get(0))?,
            c.query_row("SELECT count(*) FROM keys", [], |r| r.get(0))?,
        ))
    }

    /// Reads, or creates, the master key, and checks it against `meta.key_id` (STORE-KEY-002 to -005).
    fn load_key(&mut self, optional: bool, create: bool) -> Result<(), StoreError> {
        match self.try_load_key(create) {
            Ok(key) => {
                self.key = Some(key);
                self.key_problem = None;
                Ok(())
            }
            Err(e) if optional && !is_unexpected(&e) => {
                self.key = None;
                self.key_problem = Some(e);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// A key this call creates is written to the key file alone: the store sets `meta.recovery_key_unconfirmed` and its caller shows
    /// the key (STORE-KEY-002, STORE-KEY-010).
    fn try_load_key(&mut self, create: bool) -> Result<Key, StoreError> {
        if let Some(dir) = self.key_file.parent() {
            check_private_dir(dir, "master key")?;
        }
        let key = match read_key_file(&self.key_file)? {
            Some(k) => k,
            None => {
                let (secrets, keys) = self.credential_counts()?;
                if secrets + keys > 0 {
                    return Err(StoreError::new(
                        "key-missing",
                        format!(
                            "the master key file {} is missing and the settings store {} holds {secrets} stored credential{} and {keys} generated key{} encrypted under it. {}\
                             The app's recovery screen restores the key from the recovery key, which is a key file's text, or resets the credentials",
                            self.key_file.display(),
                            self.file.display(),
                            if secrets == 1 { "" } else { "s" },
                            if keys == 1 { "" } else { "s" },
                            self.kept_keys_hint()
                        ),
                    ));
                }
                if !create {
                    return Err(StoreError::new(
                        "key-missing",
                        format!("the master key file {} is missing", self.key_file.display()),
                    ));
                }
                // A store whose last credential was cleared still records the old key's id; no row needs it now, and a new key would
                // otherwise be refused against it.
                self.immediate(|c| {
                    c.execute("DELETE FROM meta WHERE key = 'key_id'", [])?;
                    Ok(())
                })?;
                let (made, created) = create_key_file(&self.key_file)?;
                if created {
                    self.immediate(|c| {
                        meta_set(c, "recovery_key_unconfirmed", "1")?;
                        let r = revision_of(c)?;
                        bump(c, r).map(|_| ())
                    })?;
                }
                made
            }
        };
        if let Some(recorded) = meta_get(self.db.conn(), "key_id")?
            && recorded != key_id(&key)
        {
            return Err(StoreError::new(
                "key-wrong",
                format!(
                    "the master key file {} holds the key {}, but the settings store {} was encrypted under the key {recorded}: \
                     the app's recovery screen restores the right key from the recovery key, or resets the credentials",
                    self.key_file.display(),
                    key_id(&key),
                    self.file.display()
                ),
            ));
        }
        Ok(key)
    }

    /// A sentence naming the key files an earlier rotation, restore or discard kept beside the key file, or nothing.
    fn kept_keys_hint(&self) -> String {
        let kept = kept_key_files(&self.key_file);
        let name = self
            .key_file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if kept.is_empty() {
            format!("No kept key file ({name}.rotated-…, .replaced-…, .discarded-…) is beside it. ")
        } else {
            format!(
                "Kept key files beside it may hold the key: {}. ",
                kept.iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }

    // -------------------------------------------------------------------------------------------- reads

    /// The stored section documents by section path, sparse (STORE-DB-005).
    pub fn sections(&self) -> Result<Doc, StoreError> {
        read_sections(self.db.conn())
    }

    /// The stored settings nested as the schema nests them, sparse.
    pub fn settings_tree(&self) -> Result<Doc, StoreError> {
        Ok(assemble_settings(&self.sections()?))
    }

    /// The configuration (STORE-DB-010): every stored section assembled and validated with the settings schema, null values dropped,
    /// no isolation override and no credential. Fails as `invalid`, listing every issue, when the stored settings fail the schema.
    // @spec STORE-DB-005, STORE-DB-010
    pub fn config(&self) -> Result<Value, StoreError> {
        config_of(self.db.conn())
    }

    /// Every issue of the stored settings and documents against this build's schemas (STORE-RCV-001).
    pub fn issues(&self) -> Result<Vec<StoreIssue>, StoreError> {
        issues_of(self.db.conn())
    }

    /// The personality's Markdown, or `None` when none is stored.
    pub fn personality(&self) -> Result<Option<String>, StoreError> {
        read_document(self.db.conn(), "personality")
    }

    /// The stored emotion map as written (no defaults filled in), or `None` when none is stored.
    pub fn expressions_raw(&self) -> Result<Option<Value>, StoreError> {
        read_document(self.db.conn(), "expressions")?
            .map(|b| {
                serde_json::from_str(&b).map_err(|e| {
                    StoreError::new("damaged", format!("documents.expressions is not JSON: {e}"))
                })
            })
            .transpose()
    }

    /// The secret paths the store holds a credential for, sorted.
    pub fn secret_paths(&self) -> Result<Vec<String>, StoreError> {
        secret_paths_of(self.db.conn())
    }

    /// The credential at `path`, or `None` when none is stored.
    pub fn secret(&self, path: &str) -> Result<Option<String>, StoreError> {
        let plain = self.vault().row(self.db.conn(), "secrets", path)?;
        Ok(plain.map(|p| String::from_utf8_lossy(&p).into_owned()))
    }

    /// Every stored credential by path.
    pub fn secret_values(&self) -> Result<BTreeMap<String, String>, StoreError> {
        let mut out = BTreeMap::new();
        for p in self.secret_paths()? {
            if let Some(v) = self.secret(&p)? {
                out.insert(p, v);
            }
        }
        Ok(out)
    }

    /// Decrypts every row of `secrets` and `keys`, failing with a `damaged` error naming the first that does not (STORE-KEY-006).
    pub fn verify_rows(&self) -> Result<(), StoreError> {
        self.vault().verify(self.db.conn())
    }

    /// The stack read (STORE-SET-008): from one read transaction, the validated configuration and the secret paths that hold a
    /// credential, never a value. Fails as `check_store` reports when the store cannot be used.
    // @spec STORE-SET-008
    pub fn stack_read(&mut self) -> Result<StackRead, StoreError> {
        let key = self.key;
        let problem = self.key_problem.clone();
        let (store_id, file) = (self.store_id.clone(), self.file.clone());
        self.db.read(|c| {
            stack_read_in(
                c,
                &Vault {
                    key: key.as_ref(),
                    problem: problem.as_ref(),
                    store_id: &store_id,
                    file: &file,
                },
            )
        })
    }

    // -------------------------------------------------------------------------------------------- the write operation

    /// The one write operation for settings, documents and credentials (STORE-SET-001): one `BEGIN IMMEDIATE` transaction that
    /// compares the expected revision, applies the change, validates the whole assembled configuration and the documents, and
    /// commits only when everything passes, incrementing `meta.revision` (STORE-SET-002, -003, -005, -006; STORE-DB-006). Issues
    /// name paths, never a credential (STORE-SET-007).
    // @spec STORE-SET-001, STORE-SET-002, STORE-SET-003, STORE-SET-005, STORE-SET-006, STORE-SET-007, STORE-DB-006, STORE-RCV-002, CFG-ENV-011
    pub fn write(
        &mut self,
        change: &StoreChange,
        opts: &WriteOptions,
    ) -> Result<WriteResult, StoreError> {
        let key = self.key;
        let problem = self.key_problem.clone();
        let (store_id, file) = (self.store_id.clone(), self.file.clone());
        let mut early: Option<WriteResult> = None;
        let outcome = self.immediate(|c| {
            let vault = Vault {
                key: key.as_ref(),
                problem: problem.as_ref(),
                store_id: &store_id,
                file: &file,
            };
            let before = revision_of(c)?;
            if let Some(expected) = opts.expected_revision
                && expected != ExpectedRevision::Is(before)
            {
                early = Some(WriteResult::Conflict { revision: before });
                return Err(rollback());
            }
            let applied = apply(c, &vault, change, opts, before)?;
            match applied {
                Applied::Refused(issues) => {
                    early = Some(WriteResult::Invalid { issues });
                    Err(rollback())
                }
                Applied::Done if opts.dry_run => {
                    early = Some(WriteResult::Committed { revision: before });
                    Err(rollback())
                }
                Applied::Done => Ok(bump(c, before)?),
            }
        });
        match outcome {
            Ok(revision) => Ok(WriteResult::Committed { revision }),
            Err(e) if e.kind == ROLLBACK => Ok(early.expect("a rollback carries its result")),
            Err(e) => Err(e),
        }
    }

    /// `write` for the dashboard (STORE-SET-004): a write blocked past the 250 ms busy timeout is retried after 50, 100, 200, 400
    /// and 800 ms before it fails naming the store.
    // @spec STORE-SET-004
    pub fn write_with_retry(
        &mut self,
        change: &StoreChange,
        opts: &WriteOptions,
    ) -> Result<WriteResult, StoreError> {
        let mut i = 0;
        loop {
            match self.write(change, opts) {
                Err(e) if e.kind == "busy" && i < BUSY_RETRY_MS.len() => {
                    std::thread::sleep(std::time::Duration::from_millis(BUSY_RETRY_MS[i]));
                    i += 1;
                }
                other => return other,
            }
        }
    }

    /// Sets one setting (a whole section when `path` is a section) through `write` (STORE-TASK-002).
    pub fn set_key(
        &mut self,
        path: &str,
        value: &Value,
        opts: &WriteOptions,
    ) -> Result<WriteResult, StoreError> {
        let Some(section) = section_of(path) else {
            return Ok(refuse(path, "is not in a settings section of this build"));
        };
        if secret_path_of(path).is_some() {
            return Ok(refuse(
                path,
                "is a credential: set it in its masked field on the Settings screen",
            ));
        }
        let only = WriteOptions {
            only: Some(vec![path.to_string()]),
            ..opts.clone()
        };
        if path == section {
            return self.write(&sections_change([(section, value.clone())]), &only);
        }
        let mut doc = self
            .sections()?
            .get(section)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let segs: Vec<&str> = path[section.len() + 1..].split('.').collect();
        set_in(&mut doc, &segs, value.clone());
        self.write(&sections_change([(section, Value::Object(doc))]), &only)
    }

    /// Removes one setting so its default applies (a whole section when `path` is a section) (STORE-TASK-002, STORE-RCV-002).
    pub fn reset_key(
        &mut self,
        path: &str,
        opts: &WriteOptions,
    ) -> Result<WriteResult, StoreError> {
        let Some(section) = section_of(path) else {
            return Ok(refuse(path, "is not in a settings section of this build"));
        };
        let only = WriteOptions {
            only: Some(vec![path.to_string()]),
            ..opts.clone()
        };
        if path == section {
            return self.write(&sections_change([(section, Value::Null)]), &only);
        }
        let mut doc = self
            .sections()?
            .get(section)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let segs: Vec<String> = path[section.len() + 1..]
            .split('.')
            .map(String::from)
            .collect();
        delete_in(&mut doc, &segs);
        let value = if doc.is_empty() {
            Value::Null
        } else {
            Value::Object(doc)
        };
        self.write(&sections_change([(section, value)]), &only)
    }

    /// Removes several settings in one write, so each default applies (STORE-RCV-002): the dashboard's recovery "reset all".
    pub fn reset_keys(
        &mut self,
        paths: &[String],
        opts: &WriteOptions,
    ) -> Result<WriteResult, StoreError> {
        let stored = self.sections()?;
        let mut next: Doc = Map::new();
        for path in paths {
            let Some(section) = section_of(path) else {
                return Ok(refuse(path, "is not in a settings section of this build"));
            };
            if path == section {
                next.insert(section.to_string(), Value::Null);
                continue;
            }
            if next.get(section).is_some_and(Value::is_null) {
                continue;
            }
            let mut doc = next
                .get(section)
                .or_else(|| stored.get(section))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let segs: Vec<String> = path[section.len() + 1..]
                .split('.')
                .map(String::from)
                .collect();
            delete_in(&mut doc, &segs);
            next.insert(section.to_string(), Value::Object(doc));
        }
        for v in next.values_mut() {
            if v.as_object().is_some_and(Map::is_empty) {
                *v = Value::Null;
            }
        }
        let only = WriteOptions {
            only: Some(paths.to_vec()),
            ..opts.clone()
        };
        self.write(
            &StoreChange {
                sections: Some(next),
                ..StoreChange::default()
            },
            &only,
        )
    }
}

/// The stack read inside a read transaction (STORE-SET-008).
pub(crate) fn stack_read_in(c: &Connection, vault: &Vault<'_>) -> Result<StackRead, StoreError> {
    if let Some(p) = vault.problem {
        return Err(p.clone());
    }
    vault.verify(c)?;
    let issues = issues_of(c)?;
    if !issues.is_empty() {
        return Err(invalid_error(&issues));
    }
    Ok(StackRead {
        config: config_of(c)?,
        credentials: secret_paths_of(c)?,
    })
}

/// The dashboard's retry delays for a write blocked past its timeout (STORE-SET-004).
pub const BUSY_RETRY_MS: [u64; 5] = [50, 100, 200, 400, 800];

const ROLLBACK: &str = "rollback";

fn rollback() -> StoreError {
    StoreError::new(ROLLBACK, "rolled back")
}

/// A key problem that stays an error even with the key optional: anything but the key's own failures.
fn is_unexpected(e: &StoreError) -> bool {
    !matches!(e.kind.as_str(), "key-missing" | "key-wrong" | "key-mode")
}

fn refuse(path: &str, message: &str) -> WriteResult {
    WriteResult::Invalid {
        issues: vec![StoreIssue {
            path: path.into(),
            message: message.into(),
        }],
    }
}

fn sections_change<const N: usize>(pairs: [(&str, Value); N]) -> StoreChange {
    StoreChange {
        sections: Some(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()),
        ..StoreChange::default()
    }
}

fn invalid_error(issues: &[StoreIssue]) -> StoreError {
    StoreError::invalid(
        format!(
            "the stored settings fail the schema:\n{}",
            issues
                .iter()
                .map(|i| format!("  {}: {}", i.path, i.message))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        issues.to_vec(),
    )
}

fn config_of(c: &Connection) -> Result<Value, StoreError> {
    let tree = whole_tree(&read_sections(c)?);
    let r = parse_section("", Some(&Value::Object(tree))).map_err(config_error)?;
    if r.issues.is_empty() {
        return Ok(r.value.unwrap_or(Value::Null));
    }
    let issues: Vec<StoreIssue> = r
        .issues
        .iter()
        .map(|i| StoreIssue {
            path: join_path(&i.path),
            message: i.message.clone(),
        })
        .collect();
    Err(invalid_error(&issues))
}

fn issues_of(c: &Connection) -> Result<Vec<StoreIssue>, StoreError> {
    let mut out = settings_issues(&read_sections(c)?)?;
    if let Some(body) = read_document(c, "expressions")? {
        let value: Value = serde_json::from_str(&body).map_err(|e| {
            StoreError::new("damaged", format!("documents.expressions is not JSON: {e}"))
        })?;
        out.extend(expressions_issues(&value)?);
    }
    Ok(out)
}

enum Applied {
    Done,
    Refused(Vec<StoreIssue>),
}

/// The body of a write inside its transaction (STORE-SET-002): applies the change and validates what results. Returns the issues that
/// stop it, having written nothing the caller will not roll back.
fn apply(
    c: &Connection,
    vault: &Vault<'_>,
    change: &StoreChange,
    opts: &WriteOptions,
    _before: i64,
) -> Result<Applied, StoreError> {
    let mut issues: Vec<StoreIssue> = Vec::new();
    let current = read_sections(c)?;
    let mut next: Doc = if change.replace_sections {
        Map::new()
    } else {
        current.clone()
    };
    let mut written = Map::new();
    for (path, doc) in change.sections.iter().flatten() {
        if !SECTION_PATHS.contains(&path.as_str()) {
            issues.push(StoreIssue {
                path: path.clone(),
                message: "not a settings section of this build".into(),
            });
            continue;
        }
        if doc.is_null() {
            next.shift_remove(path);
            continue;
        }
        written.insert(path.clone(), doc.clone());
        let mut clean = coerce_empty_numbers(doc);
        if clean.is_object() {
            for p in strip_secrets(path, &mut clean) {
                issues.push(StoreIssue {
                    path: p,
                    message:
                        "is a credential: set it in its masked field on the Settings screen, not as a setting"
                            .into(),
                });
            }
            if clean.as_object().is_some_and(Map::is_empty) {
                next.shift_remove(path);
                continue;
            }
        }
        next.insert(path.clone(), clean);
    }
    // A `${NAME}` placeholder in a value the change writes is refused, never substituted (config CFG-ENV-011).
    issues.extend(
        placeholder_issues(&Value::Object(assemble_settings(&written)), "")
            .into_iter()
            .map(path_issue),
    );
    let mut found = settings_issues(&next)?;
    if let Some(only) = &opts.only
        && !found.is_empty()
        && !settings_issues(&current)?.is_empty()
    {
        found.retain(|i| covers(only, &i.path));
    }
    issues.extend(found);

    if let Some(Some(text)) = &change.personality
        && let Some(i) = personality_issue(text)
    {
        issues.push(i);
    }
    if let Some(Some(value)) = &change.expressions {
        issues.extend(expressions_issues(value)?);
    }

    // Credentials: no unpaired surrogate (STORE-SET-009), trimmed, non-empty, no control character, a path of SECRET_PATHS, and a server token only for a server the
    // stored tools section holds once this write applies (STORE-SET-005).
    let tools = next.get("tools").cloned().unwrap_or(Value::Null);
    let servers: Vec<String> = get_in(&tools, &["servers".to_string()])
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let mut puts: Vec<(String, String)> = Vec::new();
    let mut clears: Vec<String> = Vec::new();
    for (path, value) in change.secrets.iter().flatten() {
        let bad = |message: String| StoreIssue {
            path: path.clone(),
            message,
        };
        let Some(pattern) = secret_path_of(path) else {
            issues.push(bad("is not a credential path".into()));
            continue;
        };
        let Some(value) = value else {
            clears.push(path.clone());
            continue;
        };
        if let Some(i) = text_issue(path, value) {
            issues.push(i);
            continue;
        }
        let v = value.trim();
        if v.is_empty() {
            issues.push(bad("is empty".into()));
            continue;
        }
        if has_control_char(v) {
            issues.push(bad("holds a control character".into()));
            continue;
        }
        let server = path.split('.').nth(2).unwrap_or_default();
        if pattern.contains('*') && !servers.iter().any(|s| s == server) {
            issues.push(bad(format!("the tools section holds no server {server}")));
            continue;
        }
        puts.push((path.clone(), v.to_string()));
    }
    if !issues.is_empty() {
        return Ok(Applied::Refused(issues));
    }

    let stamp_now = now();
    for path in current.keys() {
        if !next.contains_key(path) {
            c.execute("DELETE FROM sections WHERE path = ?", [path])?;
        }
    }
    for (path, doc) in &next {
        let text = doc.to_string();
        if current.get(path).map(Value::to_string).as_deref() == Some(text.as_str()) {
            continue;
        }
        c.execute(
            "INSERT INTO sections (path, doc, updated_at) VALUES (?, ?, ?) ON CONFLICT (path) DO UPDATE SET doc = excluded.doc, updated_at = excluded.updated_at",
            (path, text, &stamp_now),
        )?;
    }
    let put_doc = |name: &str, body: Option<String>| -> Result<(), StoreError> {
        match body {
            None => c.execute("DELETE FROM documents WHERE name = ?", [name])?,
            Some(b) => c.execute(
                "INSERT INTO documents (name, body, updated_at) VALUES (?, ?, ?) ON CONFLICT (name) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at",
                (name, b, &stamp_now),
            )?,
        };
        Ok(())
    };
    if let Some(p) = &change.personality {
        put_doc("personality", p.clone())?;
    }
    if let Some(e) = &change.expressions {
        put_doc("expressions", e.as_ref().map(Value::to_string))?;
    }
    if change.replace_secrets {
        for p in secret_paths_of(c)? {
            if !puts.iter().any(|(k, _)| *k == p) {
                c.execute("DELETE FROM secrets WHERE path = ?", [p])?;
            }
        }
    }
    for p in &clears {
        c.execute("DELETE FROM secrets WHERE path = ?", [p])?;
    }
    for (p, v) in &puts {
        vault.put(c, "secrets", p, v.as_bytes())?;
    }
    // A removed tools.servers entry takes its token with it (STORE-SET-006).
    for p in secret_paths_of(c)? {
        if secret_path_of(&p) == Some("tools.servers.*.token")
            && !servers
                .iter()
                .any(|s| Some(s.as_str()) == p.split('.').nth(2))
        {
            c.execute("DELETE FROM secrets WHERE path = ?", [p])?;
        }
    }
    Ok(Applied::Done)
}

/// The problems that stop the store's use (STORE-RCV-001), of one cause, the first that applies in the order damaged store, newer
/// store, missing or wrong key (or a key file others can read), invalid settings; an empty list when the store can be used. A
/// store that does not exist has no problem: it is created when a program opens it. Nor has one whose key file is missing while it
/// holds no row in `secrets` or `keys`: a program that opens it makes the key, and this check makes none.
// @spec STORE-RCV-001
pub fn check_store(opts: &StoreOptions) -> Result<Vec<StoreProblem>, StoreError> {
    if !store_file(&opts.data_dir).exists() {
        return Ok(Vec::new());
    }
    let problem = |cause: &str, e: &StoreError| StoreProblem {
        cause: cause.into(),
        message: e.message.clone(),
        path: None,
    };
    let store = {
        let mut o = StoreOptions::new(&opts.data_dir);
        o.key_file = opts.key_file.clone();
        o.profile = opts.profile;
        o.key_optional = true;
        o.create_key = false;
        o.seed = false;
        o.warn = Some(Box::new(|_| {}));
        match Store::open(&o) {
            Ok(s) => s,
            Err(e) if e.kind == "damaged" => return Ok(vec![problem("damaged", &e)]),
            Err(e) if e.kind == "newer" => return Ok(vec![problem("newer", &e)]),
            Err(e) if e.kind == "io" => {
                return Ok(vec![StoreProblem {
                    cause: "damaged".into(),
                    message: format!(
                        "the settings store under {} cannot be used: {}",
                        store_dir(&opts.data_dir).display(),
                        e.message
                    ),
                    path: None,
                }]);
            }
            Err(e) => return Err(e),
        }
    };
    if let Some(p) = store.key_problem() {
        // A missing key file stops nothing while no row needs a key: the next program to open the store makes one (STORE-KEY-002).
        let unneeded = p.kind == "key-missing" && store.credential_counts()? == (0, 0);
        if !unneeded {
            return Ok(vec![problem("key", p)]);
        }
    }
    match store.verify_rows() {
        Ok(()) => {}
        Err(e) if e.kind == "damaged" => return Ok(vec![problem("damaged", &e)]),
        Err(e) if e.kind == "key-wrong" => return Ok(vec![problem("key", &e)]),
        Err(e) => return Err(e),
    }
    Ok(store
        .issues()?
        .into_iter()
        .map(|i| StoreProblem {
            cause: "settings".into(),
            message: i.message,
            path: Some(i.path),
        })
        .collect())
}

/// The refusal of a new store whose opener names no seed directory (STORE-IO-005).
fn no_seed_dir() -> StoreError {
    StoreError::new(
        "store-seed",
        "a new store is seeded from the seed directory its opener names, and none was named",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // @spec STORE-SET-008
    #[test]
    fn a_read_transaction_does_not_see_a_write_another_connection_commits_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let keys = dir.path().join("keys");
        fs::create_dir_all(&keys).unwrap();
        let open = |seed: bool| {
            let mut o = StoreOptions::new(&dir.path().join("data"));
            o.key_file = Some(keys.join("master.key"));
            o.seed = seed;
            o.warn = Some(Box::new(|_| {}));
            Store::open(&o).unwrap()
        };
        let mut reader = open(false);
        let mut other = open(false);
        let change = StoreChange {
            secrets: Some([("llm.openai.api_key".to_string(), Some("sk".to_string()))].into()),
            ..StoreChange::default()
        };
        let seen = reader
            .db
            .read(|c| {
                let before = secret_paths_of(c)?;
                // Another program writes in the middle of the read; the schema's required keys are absent, so the write is refused and
                // the credential is written straight through the other connection instead.
                let _ = other.write(&change, &WriteOptions::default());
                other
                    .db
                    .conn()
                    .execute_batch("INSERT INTO meta (key, value) VALUES ('mid-read', '1')")?;
                Ok((before, secret_paths_of(c)?, meta_get(c, "mid-read")?))
            })
            .unwrap();
        assert_eq!(seen.0, seen.1);
        assert_eq!(
            seen.2, None,
            "a later write does not reach the transaction already reading"
        );
        assert_eq!(
            meta_get(reader.db.conn(), "mid-read").unwrap().as_deref(),
            Some("1"),
            "a later read sees it"
        );
    }
}
