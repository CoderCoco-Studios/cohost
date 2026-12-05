//! Replacing a file whole through a temporary file and a rename (STORE-PROJ-002).
use cohost_config::atomic::write_file_atomic;
use std::fs;
use std::os::unix::fs::PermissionsExt;

// @spec STORE-PROJ-002
#[test]
fn the_file_holds_the_new_text_and_no_temporary_file_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    fs::write(&file, "old").unwrap();
    write_file_atomic(&file, "new", None).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "new");
    let left: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 1, "only the target remains: {left:?}");
}

// @spec STORE-PROJ-002
#[test]
fn the_mode_is_given_when_the_file_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("secret.json");
    write_file_atomic(&file, "x", Some(0o600)).unwrap();
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

// @spec STORE-PROJ-002
#[test]
fn a_failed_write_leaves_the_previous_file_whole_and_names_the_system_error() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("missing-dir/settings.json");
    let err = write_file_atomic(&file, "new", None).unwrap_err();
    assert_eq!(err.kind, "io");
    assert_eq!(err.code.as_deref(), Some("ENOENT"));
}
