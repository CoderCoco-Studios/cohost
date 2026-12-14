//! The store's schema migrations (STORE-DB-007): a backup first, then every step and the new `meta.schema_version` in one
//! transaction; a failed step leaves the database as it was and refuses the store as damaged.
use cohost_store::error::StoreError;
use cohost_store::store::{MIGRATIONS, Migration, SCHEMA_VERSION};
use rusqlite::Connection;
use std::fs;

mod common;
use common::*;

fn schema_version(c: &Connection) -> String {
    c.query_row(
        "SELECT value FROM meta WHERE key = 'schema_version'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

fn has_table(c: &Connection, name: &str) -> bool {
    c.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?",
        [name],
        |r| r.get::<_, i64>(0),
    )
    .unwrap()
        == 1
}

fn backups(e: &Env) -> Vec<std::path::PathBuf> {
    match fs::read_dir(e.data.join("store/backups")) {
        Ok(d) => d.map(|f| f.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

fn add_one(c: &Connection) -> Result<(), StoreError> {
    c.execute_batch("CREATE TABLE step_one (x INTEGER)")
        .map_err(|e| StoreError::new("sqlite", e.to_string()))
}

fn add_two(c: &Connection) -> Result<(), StoreError> {
    c.execute_batch("CREATE TABLE step_two (y INTEGER)")
        .map_err(|e| StoreError::new("sqlite", e.to_string()))
}

fn fail(c: &Connection) -> Result<(), StoreError> {
    c.execute_batch("SELECT * FROM no_such_table")
        .map_err(|e| StoreError::new("sqlite", e.to_string()))
}

// @spec STORE-DB-007
#[test]
fn a_migration_takes_a_backup_then_runs_every_step_and_sets_the_schema_version() {
    let e = env();
    let mut s = e.open();
    assert!(backups(&e).is_empty());
    let steps: [Migration; 2] = [add_one, add_two];
    s.migrate(1, &steps).unwrap();

    let c = raw(&e);
    assert!(has_table(&c, "step_one") && has_table(&c, "step_two"));
    assert_eq!(schema_version(&c), "3");
    let taken = backups(&e);
    assert_eq!(taken.len(), 1, "one backup before the migration");
    let b = Connection::open(&taken[0]).unwrap();
    assert_eq!(
        schema_version(&b),
        "1",
        "the backup is the store before the migration"
    );
    assert!(!has_table(&b, "step_one"));
}

// @spec STORE-DB-007
#[test]
fn a_failed_step_rolls_every_step_back_and_refuses_the_store_as_damaged() {
    let e = env();
    let mut s = e.open();
    let steps: [Migration; 2] = [add_one, fail];
    let err = s.migrate(1, &steps).unwrap_err();
    assert_eq!(err.kind, "damaged");
    assert!(
        err.message.contains("from schema version 2 to 3"),
        "names the step that failed: {}",
        err.message
    );

    let c = raw(&e);
    assert!(!has_table(&c, "step_one"), "the first step is rolled back");
    assert_eq!(schema_version(&c), "1");
    assert_eq!(backups(&e).len(), 1, "the backup was taken first");
}

// @spec STORE-DB-007
#[test]
fn no_steps_is_no_backup_and_no_change() {
    let e = env();
    let mut s = e.open();
    s.migrate(SCHEMA_VERSION, &[]).unwrap();
    assert!(backups(&e).is_empty());
    assert_eq!(schema_version(&raw(&e)), SCHEMA_VERSION.to_string());
}

// @spec STORE-DB-007
#[test]
fn the_build_has_one_migration_for_each_version_before_its_own() {
    assert_eq!(MIGRATIONS.len() as i64, SCHEMA_VERSION - 1);
}
