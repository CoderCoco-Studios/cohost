//! The functions the facade and the dashboard server call that no other test of the crate names (native-core CORE-LAY-003,
//! CORE-PAR-002): each behavior a wrapper exposes is a public function here, with a test.
mod common;
use cohost_store::error::{StoreError, StoreIssue};
use cohost_store::json_api::{Sink, error_json_with_out, issues_json, with_out};
use cohost_store::keys::key_file_path;
use cohost_store::paths::store_file;
use cohost_store::projection::project_stack;
use cohost_store::recovery::{
    daily_backup, list_backups, move_damaged_aside, peek_store, peek_store_without_side_files,
};
use cohost_store::store::{assemble_settings, default_key_file, section_of};
use cohost_store::token::{NewToken, ears_listener_key};
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEF";

// @spec CORE-LAY-003, CORE-BND-002
#[test]
fn a_failure_crosses_as_json_with_its_issues_and_the_warnings_the_call_gave() {
    let issues = vec![StoreIssue {
        path: "logging.level".into(),
        message: "no such level".into(),
    }];
    assert_eq!(
        issues_json(&issues),
        json!([{"path": "logging.level", "message": "no such level"}])
    );
    assert_eq!(issues_json(&[]), json!([]));
    let sink: Sink = Arc::new(Mutex::new(vec![
        json!({"stream": "warning", "text": "the key file was made"}),
    ]));
    let text = error_json_with_out(
        &StoreError::new("busy", "the settings store is busy"),
        &sink,
    );
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"kind": "busy", "message": "the settings store is busy", "out": [{"stream": "warning", "text": "the key file was made"}]})
    );
    assert!(sink.lock().unwrap().is_empty(), "the warnings are taken");
    // A result crosses with the warnings of its call the same way.
    sink.lock()
        .unwrap()
        .push(json!({"stream": "warning", "text": "w"}));
    assert_eq!(
        serde_json::from_str::<Value>(&with_out(json!(3), &sink)).unwrap(),
        json!({"value": 3, "out": [{"stream": "warning", "text": "w"}]})
    );
    assert!(sink.lock().unwrap().is_empty());
}

// @spec CORE-LAY-003, CORE-PAR-002
#[test]
fn a_path_names_its_section_and_section_documents_assemble_into_the_nested_tree() {
    assert_eq!(section_of("logging.level"), Some("logging"));
    assert_eq!(section_of("logging"), Some("logging"));
    assert_eq!(
        section_of("brain.salience.cooldown_ms"),
        Some("brain.salience")
    );
    assert_eq!(section_of("loggingx.level"), None);
    assert_eq!(section_of("nothing"), None);
    let sections =
        json!({"logging": {"level": "debug"}, "brain.salience": {"cooldown_ms": 5}, "llm": null});
    assert_eq!(
        Value::Object(assemble_settings(sections.as_object().unwrap())),
        json!({"logging": {"level": "debug"}, "brain": {"salience": {"cooldown_ms": 5}}})
    );
    let e = env();
    let mut s = e.open();
    let change = change_sections(json!({"brain.salience": {"cooldown_ms": 5}}));
    s.write(&change, &cohost_store::store::WriteOptions::default())
        .unwrap();
    let tree = Value::Object(s.settings_tree().unwrap());
    assert_eq!(tree["brain"]["salience"], json!({"cooldown_ms": 5}));
    assert_eq!(tree["cohost"]["name"], "Coco");
    assert_eq!(
        tree,
        Value::Object(assemble_settings(&s.sections().unwrap()))
    );
}

// @spec CORE-LAY-003, CORE-PAR-002
#[test]
fn the_days_first_backup_is_taken_once() {
    let e = env();
    let s = e.open();
    let now = 1_800_000_000;
    let made = daily_backup(&s, now).unwrap().expect("the day's first");
    assert!(made.exists());
    assert_eq!(list_backups(&e.data).len(), 1);
    // The backup is named for the moment it was taken, so a second call that day finds it only when asked about that day.
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert_eq!(daily_backup(&s, today).unwrap(), None);
    assert_eq!(list_backups(&e.data).len(), 1);
}

// @spec CORE-LAY-003
#[test]
fn projecting_the_stack_writes_the_projections_and_returns_the_stack_read() {
    let e = env();
    let mut s = e.open();
    let root = e.data.join("projections");
    let read = project_stack(&mut s, &root).unwrap();
    assert_eq!(read.config["cohost"]["name"], "Coco");
    assert_eq!(read.credentials, s.stack_read().unwrap().credentials);
    fn files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut written = Vec::new();
    files(&root, &mut written);
    assert!(
        written.iter().any(|f| f.ends_with("settings.json")),
        "{written:?}"
    );
}

// @spec CORE-LAY-003
#[test]
fn a_damaged_store_is_moved_aside_with_its_side_files() {
    let e = env();
    drop(e.open());
    let file = store_file(&e.data);
    std::fs::write(format!("{}-wal", file.display()), b"wal").unwrap();
    let moved = move_damaged_aside(&e.data).unwrap();
    assert!(!file.exists());
    assert!(moved.exists());
    assert!(
        moved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("cohost.db.damaged-")
    );
    let stamp = moved.to_string_lossy()[file.to_string_lossy().len()..].to_string();
    assert!(Path::new(&format!("{}-wal{stamp}", file.display())).exists());
}

// @spec CORE-LAY-003, CORE-PAR-002
#[test]
fn a_verified_bearer_value_gives_a_store_without_a_listener_key_its_key() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    let key = ears_listener_key(TOKEN);
    assert_eq!(s.ears_listener_key().unwrap(), Some(key.clone()));
    s.reset_credentials().unwrap();
    assert_eq!(s.ears_listener_key().unwrap(), None);
    s.adopt_listener_key(TOKEN).unwrap();
    assert_eq!(s.ears_listener_key().unwrap(), Some(key.clone()));
    // A store that holds a key keeps it.
    s.adopt_listener_key("another-value-of-at-least-32-characters")
        .unwrap();
    assert_eq!(s.ears_listener_key().unwrap(), Some(key));
}

// @spec CORE-PAR-002
#[test]
fn a_closed_store_is_peeked_without_making_side_files() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    let (verifier, revision) = (s.verifier_text().unwrap(), s.revision().unwrap());
    drop(s);
    let file = store_file(&e.data);
    let side = |suffix: &str| Path::new(&format!("{}{suffix}", file.display())).exists();
    assert!(!side("-wal") && !side("-shm"));
    let peek = peek_store_without_side_files(&e.data).expect("the store is readable");
    assert_eq!(peek.verifier, verifier);
    assert_eq!(peek.revision, Some(revision));
    assert!(!side("-wal") && !side("-shm"), "the peek made a side file");
    let plain = peek_store(&e.data).unwrap();
    assert_eq!(
        (plain.verifier, plain.revision),
        (peek.verifier, peek.revision)
    );
    assert!(peek_store_without_side_files(&e.data.join("missing")).is_none());
}

// @spec CORE-PAR-002
#[test]
fn the_default_key_file_is_the_path_rule_over_the_process_environment() {
    let test_env = std::env::var_os("COHOST_TEST_ENV").is_some_and(|v| !v.is_empty());
    let named = std::env::var("COHOST_KEY_FILE").ok();
    match std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        Some(home) => assert_eq!(
            default_key_file().unwrap(),
            key_file_path(test_env, named.as_deref(), Path::new(&home)).unwrap()
        ),
        None => assert_eq!(default_key_file().unwrap_err().kind, "usage"),
    }
}
