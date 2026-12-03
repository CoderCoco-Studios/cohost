//! The database module (STORE-DB-001 to STORE-DB-004, STORE-DB-006's transaction rule, STORE-DB-008's backup).
use cohost_store::db::{Db, DbOptions, is_busy};
use cohost_store::paths::{backup_dir, stamp, store_dir, store_file};
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn opts(ms: u64) -> DbOptions {
    DbOptions {
        busy_timeout_ms: ms,
        read_only: false,
    }
}

// @spec STORE-DB-002
#[test]
fn the_store_lives_under_the_data_directory_with_private_modes() {
    let data = tempfile::tempdir().unwrap();
    assert_eq!(store_file(data.path()), data.path().join("store/cohost.db"));
    assert_eq!(backup_dir(data.path()), data.path().join("store/backups"));
    let db = Db::open_in(data.path(), opts(250)).unwrap();
    db.exec("CREATE TABLE t (a TEXT) STRICT; INSERT INTO t VALUES ('x');")
        .unwrap();
    let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&store_dir(data.path())), 0o700);
    assert_eq!(mode(&store_file(data.path())), 0o600);
    for suffix in ["-wal", "-shm"] {
        let p = format!("{}{suffix}", store_file(data.path()).display());
        if std::path::Path::new(&p).exists() {
            assert_eq!(mode(std::path::Path::new(&p)), 0o600, "{p}");
        }
    }
}

// @spec STORE-DB-003
#[test]
fn the_connection_runs_in_wal_mode_with_foreign_keys_secure_delete_and_the_busy_timeout() {
    let data = tempfile::tempdir().unwrap();
    let db = Db::open_in(data.path(), opts(250)).unwrap();
    assert_eq!(db.pragma("journal_mode").unwrap(), "wal");
    assert_eq!(db.pragma("synchronous").unwrap(), "1", "NORMAL");
    assert_eq!(db.pragma("foreign_keys").unwrap(), "1");
    assert_eq!(db.pragma("secure_delete").unwrap(), "1");
    assert_eq!(db.pragma("busy_timeout").unwrap(), "250");
    assert_eq!(db.pragma("trusted_schema").unwrap(), "0");
}

// @spec STORE-DB-004
#[test]
fn a_sound_database_passes_the_integrity_check_and_a_damaged_one_names_the_file() {
    let data = tempfile::tempdir().unwrap();
    {
        let db = Db::open_in(data.path(), opts(250)).unwrap();
        db.exec("CREATE TABLE t (a TEXT) STRICT;").unwrap();
        db.check_integrity().unwrap();
    }
    let file = store_file(data.path());
    let mut bytes = fs::read(&file).unwrap();
    for b in bytes.iter_mut().skip(100).take(2000) {
        *b = 0xA5;
    }
    fs::write(&file, bytes).unwrap();
    let _ = fs::remove_file(format!("{}-wal", file.display()));
    let _ = fs::remove_file(format!("{}-shm", file.display()));
    let err = match Db::open_in(data.path(), opts(250)) {
        Ok(db) => db.check_integrity().unwrap_err(),
        Err(e) => e,
    };
    assert_eq!(err.kind, "damaged");
    assert!(
        err.message.contains(file.to_str().unwrap()),
        "{}",
        err.message
    );
}

// @spec STORE-DB-006
#[test]
fn an_immediate_transaction_commits_when_it_succeeds_and_rolls_back_when_it_fails() {
    let data = tempfile::tempdir().unwrap();
    let mut db = Db::open_in(data.path(), opts(250)).unwrap();
    db.exec("CREATE TABLE t (a TEXT) STRICT;").unwrap();
    db.immediate(|c| Ok(c.execute("INSERT INTO t VALUES ('kept')", [])?))
        .unwrap();
    let failed: Result<(), _> = db.immediate(|c| {
        c.execute("INSERT INTO t VALUES ('lost')", [])?;
        Err(cohost_store::error::StoreError::new("usage", "stop"))
    });
    assert!(failed.is_err());
    let rows: Vec<String> = db
        .read(|c| {
            Ok(c.prepare("SELECT a FROM t ORDER BY rowid")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?)
        })
        .unwrap();
    assert_eq!(rows, ["kept"]);
}

// @spec STORE-DB-003
#[test]
fn a_second_writer_waits_the_busy_timeout_and_then_fails_as_busy() {
    let data = tempfile::tempdir().unwrap();
    let mut holder = Db::open_in(data.path(), opts(250)).unwrap();
    holder.exec("CREATE TABLE t (a TEXT) STRICT;").unwrap();
    let mut other = Db::open_in(data.path(), opts(60)).unwrap();
    holder
        .immediate(|_| {
            let started = std::time::Instant::now();
            let err = other.immediate(|_| Ok(())).unwrap_err();
            assert!(is_busy(&err), "{err:?}");
            assert!(
                started.elapsed() >= std::time::Duration::from_millis(50),
                "it waited for the lock"
            );
            Ok(())
        })
        .unwrap();
}

// @spec STORE-DB-008
#[test]
fn a_backup_is_a_whole_private_copy_and_the_stamp_is_a_utc_timestamp() {
    let data = tempfile::tempdir().unwrap();
    let db = Db::open_in(data.path(), opts(250)).unwrap();
    db.exec("CREATE TABLE t (a TEXT) STRICT; INSERT INTO t VALUES ('x');")
        .unwrap();
    let dest = backup_dir(data.path()).join("copy.db");
    db.backup_to(&dest).unwrap();
    assert_eq!(
        fs::metadata(&dest).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(dest.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let copy = Db::open(
        &dest,
        DbOptions {
            busy_timeout_ms: 250,
            read_only: true,
        },
    )
    .unwrap();
    copy.check_integrity().unwrap();
    let n: i64 = copy.read_one("SELECT count(*) FROM t").unwrap();
    assert_eq!(n, 1);
    let s = stamp(1_764_547_200); // 2025-12-01T00:00:00Z
    assert_eq!(s, "20251201T000000Z");
}

// @spec STORE-DB-001
#[test]
fn a_read_only_open_of_a_missing_file_fails_and_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("none.db");
    assert!(
        Db::open(
            &file,
            DbOptions {
                busy_timeout_ms: 50,
                read_only: true
            }
        )
        .is_err()
    );
    assert!(!file.exists());
}

// @spec STORE-TASK-005
#[test]
fn an_attached_file_is_read_only_whatever_its_name_holds_and_a_missing_one_is_not_created() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open_in(dir.path(), opts(100)).unwrap();
    let odd = dir.path().join("a b?mode=rwc#x%41");
    fs::create_dir_all(&odd).unwrap();
    let file = odd.join("c d?e#f%20g.db");
    {
        let c = rusqlite::Connection::open(&file).unwrap();
        c.execute_batch("CREATE TABLE t (x); INSERT INTO t VALUES (7);")
            .unwrap();
    }
    db.attach_read_only(&file, "src").unwrap();
    let x: i64 = db.read_one("SELECT x FROM src.t").unwrap();
    assert_eq!(x, 7);
    assert!(db.conn().is_readonly("src").unwrap());
    assert!(db.conn().execute("DELETE FROM src.t", []).is_err());
    db.exec("DETACH DATABASE src").unwrap();

    let missing = odd.join("missing.db");
    assert!(db.attach_read_only(&missing, "src").is_err());
    assert!(!missing.exists());
}
