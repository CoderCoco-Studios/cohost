//! The one module of the store that opens a database (STORE-DB-001): open, `exec`, the transaction helpers and the online backup. A
//! change of SQLite library changes this file only.

use std::fs::{self, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::StoreError;
use crate::paths::{store_dir, store_file};

/// The connection settings of one opening program (STORE-DB-003).
#[derive(Clone, Copy)]
pub struct DbOptions {
    /// How long a statement waits for another writer's lock before it fails as busy: 5000 ms in the control plane, the unit runner
    /// and the tasks, 250 ms in the dashboard.
    pub busy_timeout_ms: u64,
    /// Open the file read-only (a backup being checked); it is never created.
    pub read_only: bool,
}

pub struct Db {
    pub file: PathBuf,
    conn: Connection,
}

/// SQLite's primary result code for a lock held by another connection.
const SQLITE_BUSY: i32 = 5;

/// Whether the failure is SQLite's `SQLITE_BUSY` (or one of its kinds): another connection holds the lock past the busy timeout.
pub fn is_busy(e: &StoreError) -> bool {
    e.sqlite_code.is_some_and(|c| (c & 0xff) == SQLITE_BUSY)
}

fn damaged(file: &Path, why: &str) -> StoreError {
    StoreError::new(
        "damaged",
        format!("the settings store {} is damaged: {why}", file.display()),
    )
}

/// A failure of SQLite that means the file is not a sound database (not a database, corrupt) becomes a damaged store; any other stays itself.
fn classify(file: &Path, e: rusqlite::Error) -> StoreError {
    let primary = match &e {
        rusqlite::Error::SqliteFailure(f, _) => Some(f.extended_code & 0xff),
        _ => None,
    };
    match primary {
        Some(11 | 26) => damaged(file, &e.to_string()),
        _ => e.into(),
    }
}

/// The `file:` URI that names `file` read-only to SQLite: the absolute path with every byte outside the unreserved set and `/`
/// percent-encoded, so a space, `?`, `#` or `%` in a name stays part of the path, and `mode=ro`.
fn read_only_uri(file: &Path) -> Result<String, StoreError> {
    uri_with(file, "mode=ro")
}

fn uri_with(file: &Path, query: &str) -> Result<String, StoreError> {
    use std::os::unix::ffi::OsStrExt;
    let absolute = std::path::absolute(file)?;
    let mut uri = String::from("file:");
    for &b in absolute.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri.push('?');
    uri.push_str(query);
    Ok(uri)
}

impl Db {
    /// Opens the database at `file`. A read-only open never creates the file. Pragmas of STORE-DB-003 are set on a writable open.
    // @spec STORE-DB-001, STORE-DB-003
    pub fn open(file: &Path, opts: DbOptions) -> Result<Db, StoreError> {
        // URI names are on so a backup can be attached read-only by its `file:` name (`read_only_uri`).
        let flags = OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI
            | if opts.read_only {
                OpenFlags::SQLITE_OPEN_READ_ONLY
            } else {
                OpenFlags::SQLITE_OPEN_READ_WRITE
            };
        let conn = Connection::open_with_flags(file, flags).map_err(|e| classify(file, e))?;
        // Defensive mode and trusted_schema off: a database file is data, and nothing in its schema (a view, a trigger, a function call in a
        // default) may act with this connection's rights, which matters when a backup from elsewhere is attached.
        conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
            .map_err(|e| classify(file, e))?;
        conn.set_db_config(
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA,
            false,
        )
        .map_err(|e| classify(file, e))?;
        conn.busy_timeout(Duration::from_millis(opts.busy_timeout_ms))
            .map_err(|e| classify(file, e))?;
        if !opts.read_only {
            conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;").map_err(|e| classify(file, e))?;
        } else {
            conn.execute_batch("PRAGMA foreign_keys = ON;")
                .map_err(|e| classify(file, e))?;
        }
        Ok(Db {
            file: file.to_path_buf(),
            conn,
        })
    }

    /// Opens the database at `file` read-only and `immutable`: SQLite takes no lock and makes no file, not even a `-wal` or a `-shm`
    /// file. It is only sound while nothing writes the database, so a caller checks that after its read
    /// (`recovery::peek_store_without_side_files`). The file must exist.
    pub fn open_immutable(file: &Path, busy_timeout_ms: u64) -> Result<Db, StoreError> {
        if !file.exists() {
            return Err(StoreError::new(
                "io",
                format!("the settings store {} does not exist", file.display()),
            ));
        }
        let uri = uri_with(file, "mode=ro&immutable=1")?;
        let mut db = Db::open(
            Path::new(&uri),
            DbOptions {
                busy_timeout_ms,
                read_only: true,
            },
        )?;
        db.file = file.to_path_buf();
        Ok(db)
    }

    /// Opens `<data>/store/cohost.db`, creating the store directory with mode 0700 and the database with mode 0600 when missing
    /// (STORE-DB-002); SQLite gives the `-wal` and `-shm` files the database's mode.
    // @spec STORE-DB-002
    pub fn open_in(data: &Path, opts: DbOptions) -> Result<Db, StoreError> {
        let dir = store_dir(data);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        let file = store_file(data);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)
        {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        Db::open(&file, opts)
    }

    /// The connection, for the statements a caller prepares itself.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn exec(&self, sql: &str) -> Result<(), StoreError> {
        self.conn
            .execute_batch(sql)
            .map_err(|e| classify(&self.file, e))
    }

    /// The value of a PRAGMA, as text.
    pub fn pragma(&self, name: &str) -> Result<String, StoreError> {
        let v: rusqlite::types::Value = self
            .conn
            .query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
            .map_err(|e| classify(&self.file, e))?;
        Ok(match v {
            rusqlite::types::Value::Integer(i) => i.to_string(),
            rusqlite::types::Value::Text(t) => t,
            other => format!("{other:?}"),
        })
    }

    /// The first column of the first row.
    pub fn read_one<T: rusqlite::types::FromSql>(&self, sql: &str) -> Result<T, StoreError> {
        self.conn
            .query_row(sql, [], |r| r.get(0))
            .map_err(|e| classify(&self.file, e))
    }

    /// `PRAGMA integrity_check` must answer `ok`; a damaged store names the file and the first problem (STORE-DB-004).
    // @spec STORE-DB-004
    pub fn check_integrity(&self) -> Result<(), StoreError> {
        self.check_integrity_as(&self.file)
    }

    /// `check_integrity`, with the failure naming `named`: the file the owner gave, when this connection reads a private copy of it
    /// (STORE-TASK-005).
    pub fn check_integrity_as(&self, named: &Path) -> Result<(), StoreError> {
        let first: String = self
            .conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(|e| classify(named, e))?;
        if first == "ok" {
            Ok(())
        } else {
            Err(damaged(named, &first))
        }
    }

    /// Attaches the database at `file` as `name`, read-only: the file is never created or written, whatever this connection may do
    /// to its own (STORE-TASK-005).
    // @spec STORE-TASK-005
    pub fn attach_read_only(&self, file: &Path, name: &str) -> Result<(), StoreError> {
        self.conn
            .execute(
                &format!("ATTACH DATABASE ? AS {name}"),
                [read_only_uri(file)?],
            )
            .map_err(|e| classify(file, e))?;
        Ok(())
    }

    fn txn<T>(
        &mut self,
        begin: &str,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.conn
            .execute_batch(begin)
            .map_err(|e| classify(&self.file, e))?;
        match f(&self.conn) {
            Ok(v) => {
                if let Err(e) = self.conn.execute_batch("COMMIT") {
                    if !self.conn.is_autocommit() {
                        let _ = self.conn.execute_batch("ROLLBACK");
                    }
                    return Err(classify(&self.file, e));
                }
                Ok(v)
            }
            Err(e) => {
                if !self.conn.is_autocommit() {
                    let _ = self.conn.execute_batch("ROLLBACK");
                }
                Err(e)
            }
        }
    }

    /// Runs `f` inside `BEGIN IMMEDIATE` and commits, or rolls back when it fails (STORE-SET-002).
    // @spec STORE-DB-006
    pub fn immediate<T>(
        &mut self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.txn("BEGIN IMMEDIATE", f)
    }

    /// Runs `f` inside a read transaction, so every read sees one snapshot.
    pub fn read<T>(
        &mut self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.txn("BEGIN", f)
    }

    /// Copies the whole database to `dest` with SQLite's online backup API: the directory is created with mode 0700 and the file
    /// with mode 0600 (STORE-DB-008).
    // @spec STORE-DB-008
    pub fn backup_to(&self, dest: &Path) -> Result<(), StoreError> {
        if let Some(parent) = dest.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        // The file is created here and never reused, so a backup is never written into a file that was there (or a link to one).
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dest)?;
        let copied = (|| {
            let mut target = Connection::open(dest).map_err(|e| classify(dest, e))?;
            let backup = rusqlite::backup::Backup::new(&self.conn, &mut target)
                .map_err(|e| classify(&self.file, e))?;
            backup
                .run_to_completion(64, Duration::from_millis(0), None)
                .map_err(|e| classify(&self.file, e))
        })();
        if copied.is_err() {
            // A half-written backup would count as the day's backup.
            let _ = fs::remove_file(dest);
        }
        copied
    }
}
