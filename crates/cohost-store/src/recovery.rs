//! Backups, the master key's recovery operations and the restore of a backup (STORE-DB-008, -011; STORE-KEY-007 to -010;
//! STORE-TASK-005, -006).

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::db::{Db, DbOptions};
use crate::error::StoreError;
use crate::keys::{
    Key, check_private_dir, create_key_file, format_key, keep_key_file, key_id, link_key_file,
    move_key_aside, new_key, parse_key, read_key_file, stage_key_file,
};
use crate::paths::{backup_dir, iso, stamp, store_dir, store_file};
use crate::store::{
    SCHEMA_VERSION, SealedRow, Store, StoreOptions, Vault, bump, check_shape, kept_key_files,
    meta_get, meta_set, revision_of,
};

const TABLES: [(&str, &[&str]); 5] = [
    ("meta", &["key", "value"]),
    ("sections", &["path", "doc", "updated_at"]),
    ("documents", &["name", "body", "updated_at"]),
    (
        "secrets",
        &["path", "nonce", "tag", "ciphertext", "key_id", "updated_at"],
    ),
    (
        "keys",
        &["name", "nonce", "tag", "ciphertext", "key_id", "updated_at"],
    ),
];

/// How many backups the store keeps (STORE-DB-008).
const KEEP_BACKUPS: usize = 10;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A backup file's name: `cohost-<yyyymmddThhmmssZ>.db`.
fn is_backup_name(n: &str) -> bool {
    let Some(mid) = n
        .strip_prefix("cohost-")
        .and_then(|r| r.strip_suffix(".db"))
    else {
        return false;
    };
    mid.len() == 16
        && mid.bytes().enumerate().all(|(i, b)| match i {
            8 => b == b'T',
            15 => b == b'Z',
            _ => b.is_ascii_digit(),
        })
}

/// One backup file (STORE-DB-012): its name and the UTC time its name states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupFile {
    pub name: String,
    pub time: String,
}

/// The backups of the store under `data`, newest first (STORE-DB-012): read from `<data>/store/backups/` alone, so the list is the
/// same whether or not the store can be used. It opens neither the database nor the key file; a file whose name is not a backup's
/// is not listed, and a missing directory holds none.
// @spec STORE-DB-012
pub fn list_backups(data: &Path) -> Vec<BackupFile> {
    let Ok(read) = fs::read_dir(backup_dir(data)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_backup_name(n))
        .collect();
    names.sort();
    names.reverse();
    names
        .into_iter()
        .map(|name| {
            let m = &name[7..23];
            let time = format!(
                "{}-{}-{}T{}:{}:{}Z",
                &m[0..4],
                &m[4..6],
                &m[6..8],
                &m[9..11],
                &m[11..13],
                &m[13..15]
            );
            BackupFile { name, time }
        })
        .collect()
}

/// Deletes all but the ten newest backups of `dir` (STORE-DB-008), never `keep` (the backup a restore is reading).
fn prune_backups(dir: &Path, keep: Option<&Path>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = read
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_backup_name(n))
        .collect();
    names.sort();
    let excess = names.len().saturating_sub(KEEP_BACKUPS);
    for n in names.into_iter().take(excess) {
        let path = dir.join(&n);
        if keep.is_some_and(|k| fs::canonicalize(k).ok() == fs::canonicalize(&path).ok()) {
            continue;
        }
        let _ = fs::remove_file(path);
    }
}

/// Moves a damaged store aside as `cohost.db.damaged-<stamp>`, with its WAL and shared-memory files (STORE-TASK-006).
// @spec STORE-TASK-006
pub fn move_damaged_aside(data: &Path) -> Result<PathBuf, StoreError> {
    let file = store_file(data);
    let suffix = format!(".damaged-{}", stamp(now_secs()));
    for f in [
        file.clone(),
        PathBuf::from(format!("{}-wal", file.display())),
        PathBuf::from(format!("{}-shm", file.display())),
    ] {
        if f.exists() {
            fs::rename(&f, PathBuf::from(format!("{}{suffix}", f.display())))?;
        }
    }
    Ok(PathBuf::from(format!("{}{suffix}", file.display())))
}

/// Takes the day's first backup (STORE-DB-008): a backup when the store holds none named for today's UTC date.
pub fn daily_backup(store: &Store, now_unix_secs: i64) -> Result<Option<PathBuf>, StoreError> {
    let day = iso(now_unix_secs * 1000)[..10].to_string();
    if list_backups(store.data_dir())
        .iter()
        .any(|b| b.time.starts_with(&day))
    {
        return Ok(None);
    }
    store.backup(None).map(Some)
}

impl Store {
    /// Takes a backup with SQLite's online backup to `<data>/store/backups/cohost-<yyyymmddThhmmssZ>.db`, mode 0600, then keeps the
    /// ten newest (STORE-DB-008). Returns the file written.
    // @spec STORE-DB-008
    pub fn backup(&self, keep: Option<&Path>) -> Result<PathBuf, StoreError> {
        let dir = backup_dir(&self.data);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        // Two backups in one second must not overwrite each other: the later one takes the next free second.
        let mut at = now_secs();
        while dir.join(format!("cohost-{}.db", stamp(at))).exists() {
            at += 1;
        }
        loop {
            let file = dir.join(format!("cohost-{}.db", stamp(at)));
            match self.db.backup_to(&file) {
                Ok(()) => {
                    prune_backups(&dir, keep);
                    return Ok(file);
                }
                Err(e) if e.kind == "io" && file.exists() && e.message.contains("exists") => {
                    at += 1
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// The key file's text, which is the recovery key, for the caller to show (STORE-KEY-008).
    pub fn recovery_key(&self) -> Result<String, StoreError> {
        Ok(format_key(self.vault().key()?))
    }

    /// Whether `meta.recovery_key_unconfirmed` is set (STORE-KEY-010): a key was created, by a first open, a rotation or a reset
    /// of the credentials, and its caller has not confirmed that it is saved.
    // @spec STORE-KEY-010
    pub fn recovery_key_unconfirmed(&self) -> Result<bool, StoreError> {
        Ok(meta_get(self.db.conn(), "recovery_key_unconfirmed")?.is_some())
    }

    /// Clears `meta.recovery_key_unconfirmed` (STORE-KEY-010).
    // @spec STORE-KEY-010
    pub fn confirm_recovery_key(&mut self) -> Result<(), StoreError> {
        if !self.recovery_key_unconfirmed()? {
            return Ok(());
        }
        self.immediate(|c| {
            c.execute(
                "DELETE FROM meta WHERE key = 'recovery_key_unconfirmed'",
                [],
            )?;
            let r = revision_of(c)?;
            bump(c, r).map(|_| ())
        })
    }

    /// Rotates the master key (STORE-KEY-007): a new key, every row of `secrets` and `keys` re-encrypted under it, and `meta.key_id`
    /// and `meta.recovery_key_unconfirmed` set, in one transaction; then the old key file is kept as `master.key.rotated-<stamp>`
    /// (mode 0600, so backups taken before the rotation stay restorable) and the new key, staged in a temporary file before the
    /// transaction, is renamed over the key file. When the transaction fails the key file is unchanged; when the rename fails after
    /// the commit, the error names the temporary file that holds the new key. The key is written to the key file alone: the caller
    /// reads it with `recovery_key` to show it.
    // @spec STORE-KEY-007
    pub fn rotate_key(&mut self) -> Result<(), StoreError> {
        self.rotate_key_between(|| {})
    }

    /// `rotate_key` with a hook run once the transaction has committed, before the key files are moved: where a failure leaves the
    /// new key in the temporary file alone, so that case can be tested exactly.
    pub fn rotate_key_between(&mut self, committed: impl FnOnce()) -> Result<(), StoreError> {
        let old = *self.vault().key()?;
        let fresh = new_key()?;
        let staged = stage_key_file(&self.key_file, &fresh)?;
        let (store_id, file) = (self.store_id.clone(), self.file.clone());
        let done = self.immediate(|c| {
            let before = Vault {
                key: Some(&old),
                problem: None,
                store_id: &store_id,
                file: &file,
            };
            let mut rows: Vec<(&str, String, Vec<u8>)> = Vec::new();
            for table in ["secrets", "keys"] {
                let col = if table == "secrets" { "path" } else { "name" };
                let mut stmt = c.prepare(&format!(
                    "SELECT {col}, nonce, tag, ciphertext, key_id FROM {table}"
                ))?;
                let found = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, SealedRow::from_offset(r, 1)?))
                })?;
                for row in found {
                    let (name, sealed) = row?;
                    let plain = before.unseal(table, &name, &sealed)?;
                    rows.push((table, name, plain));
                }
            }
            meta_set(c, "key_id", &key_id(&fresh))?;
            meta_set(c, "recovery_key_unconfirmed", "1")?;
            let after = Vault {
                key: Some(&fresh),
                problem: None,
                store_id: &store_id,
                file: &file,
            };
            for (table, name, plain) in &rows {
                after.put(c, table, name, plain)?;
            }
            let r = revision_of(c)?;
            bump(c, r).map(|_| ())
        });
        if let Err(e) = done {
            staged.abort();
            return Err(e);
        }
        self.key = Some(fresh);
        committed();
        let staged_path = staged.path.clone();
        let moved = keep_key_file(&self.key_file, "rotated").and_then(|_| staged.commit());
        if let Err(e) = moved {
            return Err(StoreError::new(
                "key-missing",
                format!(
                    "the settings store {} is now encrypted under a new key, but it could not replace {} ({}): the new key is in {}; move it to {} with mode 0600",
                    self.file.display(),
                    self.key_file.display(),
                    e.message,
                    staged_path.display(),
                    self.key_file.display()
                ),
            ));
        }
        Ok(())
    }

    /// Installs `key` as the key file, the current one kept as `master.key.replaced-<stamp>` (a restore under a kept key).
    pub fn install_key(&mut self, key: &Key) -> Result<(), StoreError> {
        move_key_aside(&self.key_file, "replaced")?;
        if !link_key_file(&self.key_file, key)? {
            return Err(StoreError::new(
                "usage",
                format!(
                    "the master key file {} appeared while it was being replaced",
                    self.key_file.display()
                ),
            ));
        }
        self.key = Some(*key);
        self.key_problem = None;
        Ok(())
    }

    /// Restores the key file from a recovery key (STORE-KEY-008): refused when it is not of the key file's form or its id differs
    /// from `meta.key_id`, then written as a new key file is (a wrong key file is moved aside first).
    // @spec STORE-KEY-008
    pub fn restore_key(&mut self, text: &str) -> Result<(), StoreError> {
        let Some(key) = parse_key(text) else {
            return Err(StoreError::new(
                "usage",
                "that is not a recovery key: it starts with cohost-key-1: followed by 43 characters; nothing was changed",
            ));
        };
        if let Some(recorded) = meta_get(self.db.conn(), "key_id")?
            && recorded != key_id(&key)
        {
            return Err(StoreError::new(
                "key-wrong",
                format!(
                    "that recovery key is the key {}, but the settings store {} was encrypted under the key {recorded}; nothing was changed",
                    key_id(&key),
                    self.file.display()
                ),
            ));
        }
        move_key_aside(&self.key_file, "replaced")?;
        if !link_key_file(&self.key_file, &key)? {
            return Err(StoreError::new(
                "usage",
                format!(
                    "the master key file {} appeared while it was being restored; nothing was changed",
                    self.key_file.display()
                ),
            ));
        }
        self.key = Some(key);
        self.key_problem = None;
        Ok(())
    }

    /// Resets the credentials (STORE-KEY-009): after a backup, one transaction deletes every row of `secrets` and `keys` and
    /// `meta.key_id`; then a new key file is made as a first open makes one (the old one kept as `master.key.discarded-<stamp>`),
    /// with a new session key under it and `meta.recovery_key_unconfirmed` set. Nothing is printed: the caller shows the new key.
    /// The token verifier stays; ears has no listener key until the next bearer check that succeeds or the next token. The typed
    /// confirmation is the caller's to ask for.
    // @spec STORE-KEY-009
    pub fn reset_credentials(&mut self) -> Result<(), StoreError> {
        self.backup(None)?;
        self.immediate(|c| {
            c.execute("DELETE FROM secrets", [])?;
            c.execute("DELETE FROM keys", [])?;
            c.execute("DELETE FROM meta WHERE key = 'key_id'", [])?;
            let r = revision_of(c)?;
            bump(c, r).map(|_| ())
        })?;
        move_key_aside(&self.key_file, "discarded")?;
        let (made, _) = create_key_file(&self.key_file)?;
        self.key = Some(made);
        self.key_problem = None;
        let session = new_key()?;
        let (store_id, file) = (self.store_id.clone(), self.file.clone());
        self.immediate(|c| {
            Vault {
                key: Some(&made),
                problem: None,
                store_id: &store_id,
                file: &file,
            }
            .put(c, "keys", "session", &session)?;
            meta_set(c, "recovery_key_unconfirmed", "1")?;
            let r = revision_of(c)?;
            bump(c, r).map(|_| ())
        })
    }

    /// Replaces every row of every table with a checked backup's (STORE-TASK-005, STORE-DB-011): one `BEGIN IMMEDIATE` transaction
    /// reads the current revision, copies each table by its named columns and sets `meta.revision` to that revision plus one.
    /// Returns the new revision. A program that has the store open sees it at its next read.
    // @spec STORE-DB-011
    pub fn replace_from(&mut self, source: &Path) -> Result<i64, StoreError> {
        if !source.exists() {
            return Err(StoreError::new(
                "usage",
                format!("no backup at {}", source.display()),
            ));
        }
        self.db.attach_read_only(source, "restore_src")?;
        let done = self.immediate(|c| {
            let before = revision_of(c)?;
            for (t, cols) in TABLES {
                let cols = cols.join(", ");
                c.execute(&format!("DELETE FROM main.{t}"), [])?;
                c.execute(
                    &format!("INSERT INTO main.{t} ({cols}) SELECT {cols} FROM restore_src.{t}"),
                    [],
                )?;
            }
            meta_set(c, "revision", &(before + 1).to_string())?;
            Ok(before + 1)
        });
        let _ = self.db.conn().execute("DETACH DATABASE restore_src", []);
        // The rows came from another store, perhaps: what the handle cached of the old one no longer holds.
        self.session = None;
        if let Some(id) = meta_get(self.db.conn(), "store_id")? {
            self.store_id = id;
        }
        done
    }
}

/// Checks a private copy of a backup before it is restored: SQLite's integrity check, the meta rows, exactly this build's schema
/// version, and each table with exactly the columns this build's has. Returns its `meta.key_id`.
fn check_backup(copy: &Path, source: &Path) -> Result<Option<String>, StoreError> {
    let db = Db::open(
        copy,
        DbOptions {
            busy_timeout_ms: 5000,
            read_only: true,
        },
    )
    .map_err(|e| {
        StoreError::new(
            "usage",
            format!(
                "the backup {} cannot be opened: {}; nothing was changed",
                source.display(),
                e.message
            ),
        )
    })?;
    let version = match check_shape(&db, source) {
        Ok(v) => v,
        Err(e) if e.kind == "newer" => {
            return Err(StoreError::new(
                "usage",
                format!(
                    "the backup {} was made by a newer build of cohost ({}); nothing was changed",
                    source.display(),
                    e.message
                ),
            ));
        }
        Err(e) if e.kind == "damaged" => {
            return Err(StoreError::new(
                "usage",
                format!(
                    "{}; nothing was changed",
                    e.message.replace("the settings store", "the backup")
                ),
            ));
        }
        Err(e) => return Err(e),
    };
    if version != SCHEMA_VERSION {
        return Err(StoreError::new(
            "usage",
            format!(
                "the backup {} has schema version {version} and this build restores only version {SCHEMA_VERSION}; nothing was changed",
                source.display()
            ),
        ));
    }
    for (t, cols) in TABLES {
        let mut stmt = db
            .conn()
            .prepare(&format!("SELECT name FROM pragma_table_info('{t}')"))?;
        let have: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        if have != cols {
            return Err(StoreError::new(
                "usage",
                format!(
                    "the backup {} is not a settings store backup: table {t} has the columns {}; nothing was changed",
                    source.display(),
                    have.join(", ")
                ),
            ));
        }
    }
    meta_get(db.conn(), "key_id")
}

/// Removes the directory when dropped.
struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn quiet(opts: &StoreOptions) -> StoreOptions {
    let mut o = StoreOptions::new(&opts.data_dir);
    o.key_file = opts.key_file.clone();
    o.profile = opts.profile;
    o.key_optional = true;
    o.create_key = false;
    o.seed = false;
    o.warn = Some(Box::new(|_| {}));
    o
}

/// Restores a backup into the live store (STORE-TASK-005, -006; STORE-DB-011). The backup is first copied, through SQLite's online
/// backup from a read-only connection, to a private 0600 file in the store directory, and every check runs on that copy: integrity,
/// schema version, columns, and its key id, which must be the current key's or that of a kept key file beside it
/// (`master.key.rotated-…`, `.replaced-…`, `.discarded-…`). A readable live store is then backed up (never pruning the backup being
/// restored), a damaged one moved aside for a new store; the copy's rows replace the live store's in one transaction that sets the
/// revision to the live one plus one; and a kept key the backup needs becomes the key file, the current one kept as `replaced`.
/// Returns the new revision.
// @spec STORE-TASK-005, STORE-TASK-006, STORE-DB-011
pub fn restore_backup(source: &Path, opts: &StoreOptions) -> Result<i64, StoreError> {
    let data = &opts.data_dir;
    if !source.exists() {
        return Err(StoreError::new(
            "usage",
            format!("no backup at {}", source.display()),
        ));
    }
    let key_file = match &opts.key_file {
        Some(k) => k.clone(),
        None => Store::default_key_file()?,
    };
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(store_dir(data))?;
    let mut tag = [0u8; 6];
    getrandom::fill(&mut tag).map_err(|e| StoreError::new("io", format!("no randomness: {e}")))?;
    let tmp = TempDir(store_dir(data).join(format!(
        ".restore-{}-{}",
        std::process::id(),
        hex::encode(tag)
    )));
    fs::DirBuilder::new().mode(0o700).create(&tmp.0)?;
    let copy = tmp.0.join("backup.db");
    {
        let src = Db::open(
            source,
            DbOptions {
                busy_timeout_ms: 5000,
                read_only: true,
            },
        )
        .map_err(|e| {
            StoreError::new(
                "usage",
                format!(
                    "the backup {} cannot be opened: {}; nothing was changed",
                    source.display(),
                    e.message
                ),
            )
        })?;
        src.backup_to(&copy).map_err(|e| {
            StoreError::new(
                "usage",
                format!(
                    "the backup {} cannot be read: {}; nothing was changed",
                    source.display(),
                    e.message
                ),
            )
        })?;
    }
    let recorded = check_backup(&copy, source)?;

    // The key the backup's rows are under: the current key file's, or a kept one beside it.
    let mut install: Option<Key> = None;
    if let Some(recorded) = &recorded {
        if let Some(dir) = key_file.parent() {
            check_private_dir(dir, "master key")?;
        }
        let current = read_key_file(&key_file)?;
        if current.as_ref().map(key_id).as_ref() != Some(recorded) {
            install = kept_key_files(&key_file)
                .iter()
                .filter_map(|f| read_key_file(f).ok().flatten())
                .find(|k| &key_id(k) == recorded);
            if install.is_none() {
                return Err(StoreError::new(
                    "key-wrong",
                    format!(
                        "the backup {} was encrypted under the key {recorded}, but the master key file {} {} and no kept key file beside it holds that key; nothing was changed",
                        source.display(),
                        key_file.display(),
                        current.map_or("is missing".to_string(), |k| format!(
                            "holds the key {}",
                            key_id(&k)
                        ))
                    ),
                ));
            }
        }
    }

    let mut o = quiet(opts);
    o.key_file = Some(key_file);
    let mut live: Option<Store> = None;
    if store_file(data).exists() {
        match Store::open(&o).and_then(|s| s.backup(Some(source)).map(|_| s)) {
            Ok(s) => live = Some(s),
            Err(e) if e.kind == "damaged" => {
                move_damaged_aside(data)?;
            }
            Err(e) => return Err(e),
        }
    }
    let mut live = match live {
        Some(l) => l,
        None => Store::open(&o)?,
    };
    let revision = live.replace_from(&copy)?;
    if let Some(k) = install {
        live.install_key(&k)?;
    }
    Ok(revision)
}

/// What a read-only look at the store finds, whatever else is wrong with it: the token verifier's text, the stored `dashboard` section and
/// the revision.
#[derive(Clone, Debug, PartialEq)]
pub struct StorePeek {
    pub verifier: Option<String>,
    pub dashboard: Option<serde_json::Value>,
    pub revision: Option<i64>,
}

/// Reads the token verifier, the stored `dashboard` section and the revision through a read-only connection, running no check, creating
/// nothing and needing no key: what the dashboard's recovery mode (its gate and its address) and `mise run dashboard:unlock` (its port)
/// read. `None` when the file is missing or cannot be read.
pub fn peek_store(data: &Path) -> Option<StorePeek> {
    let file = store_file(data);
    if !file.exists() {
        return None;
    }
    let db = Db::open(
        &file,
        DbOptions {
            busy_timeout_ms: 250,
            read_only: true,
        },
    )
    .ok()?;
    read_peek(&db)
}

fn read_peek(db: &Db) -> Option<StorePeek> {
    use rusqlite::OptionalExtension;
    let c = db.conn();
    let verifier = meta_get(c, "token_verifier").ok()?;
    let dashboard = c
        .query_row(
            "SELECT doc FROM sections WHERE path = 'dashboard'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()?
        .and_then(|d| serde_json::from_str(&d).ok());
    let revision = meta_get(c, "revision").ok()?.and_then(|v| v.parse().ok());
    Some(StorePeek {
        verifier,
        dashboard,
        revision,
    })
}

/// How `peek_store_without_side_files` read the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekRoute {
    /// An immutable read, which takes no lock and makes no file.
    Immutable,
    /// The ordinary read-only open of `peek_store`.
    Ordinary,
}

/// The file change counter of the database header (bytes 24 to 27 of the main file).
fn change_counter(file: &Path) -> Option<[u8; 4]> {
    use std::io::Read;
    let mut head = [0u8; 28];
    fs::File::open(file).ok()?.read_exact(&mut head).ok()?;
    head[24..28].try_into().ok()
}

/// `peek_store` that, on a cleanly closed store, creates and changes no file, side files included (DSRV-EMB-010): the one read the
/// dashboard's app makes of the stored port before it opens the store itself. An ordinary read-only connection to a WAL database makes
/// a `-wal` and a `-shm` file that it cannot remove, so with no `-wal` file the store is opened `immutable`, which takes no lock; that
/// is safe only while nothing writes, so the read is checked: no `-wal` file may have appeared and the header's file change counter
/// must be what it was before the read. If either check fails, or the immutable read finds nothing, the store is read again with the
/// ordinary read-only open. A `-wal` file that was left behind with no `-shm` file (a crash) is taken as a live one and goes down the
/// ordinary path; that it makes the side files again is accepted. Only this one read uses it: recovery mode's own peeks, which run
/// beside a writer, use `peek_store`.
pub fn peek_store_without_side_files(data: &Path) -> Option<StorePeek> {
    peek_store_without_side_files_traced(data, || {}).0
}

/// `peek_store_without_side_files`, which also says how it read, and runs `between` after the immutable read and before its checks.
#[doc(hidden)]
pub fn peek_store_without_side_files_traced(
    data: &Path,
    between: impl FnOnce(),
) -> (Option<StorePeek>, PeekRoute) {
    let file = store_file(data);
    let mut wal = file.as_os_str().to_owned();
    wal.push("-wal");
    let wal = PathBuf::from(wal);
    if !file.exists() {
        return (None, PeekRoute::Ordinary);
    }
    if !wal.exists()
        && let Some(before) = change_counter(&file)
        && let Ok(db) = Db::open_immutable(&file, 250)
    {
        let read = read_peek(&db);
        drop(db);
        between();
        if read.is_some() && !wal.exists() && change_counter(&file) == Some(before) {
            return (read, PeekRoute::Immutable);
        }
    }
    (peek_store(data), PeekRoute::Ordinary)
}
