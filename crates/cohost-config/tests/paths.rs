//! The directories the loader and the services resolve (CFG-DIR-001, CFG-DIR-002, CFG-DIR-006, CFG-DIR-007).
use cohost_config::paths::{config_dir_in, data_dir_in, find_workspace_root};
use std::fs;
use std::path::Path;

fn workspace(dir: &Path) {
    fs::write(dir.join("pnpm-workspace.yaml"), "packages: []\n").unwrap();
}

// @spec CFG-DIR-001
#[test]
fn the_workspace_root_is_the_nearest_directory_holding_pnpm_workspace_yaml() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    let deep = root.path().join("services/cortex");
    fs::create_dir_all(&deep).unwrap();
    assert_eq!(find_workspace_root(&deep), Some(root.path().to_path_buf()));
}

// @spec CFG-DIR-001
#[test]
fn no_workspace_root_is_none() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(find_workspace_root(dir.path()), None);
}

// @spec CFG-DIR-001, CFG-DIR-002
#[test]
fn config_dir_is_config_under_the_root_unless_config_dir_is_set() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    assert_eq!(config_dir_in(None, root.path()), root.path().join("config"));
    assert_eq!(
        config_dir_in(Some("/etc/cohost"), root.path()),
        Path::new("/etc/cohost")
    );
}

// @spec CFG-DIR-006
#[test]
fn data_dir_is_data_under_the_root_outside_the_test_environment() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    assert_eq!(
        data_dir_in(false, Some("/ignored"), root.path()).unwrap(),
        root.path().join("data")
    );
}

// @spec CFG-DIR-006, CFG-DIR-007
#[test]
fn the_test_environment_names_its_own_data_dir_and_has_no_default() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    assert_eq!(
        data_dir_in(true, Some("/tmp/t"), root.path()).unwrap(),
        Path::new("/tmp/t")
    );
    let err = data_dir_in(true, None, root.path()).unwrap_err();
    assert!(
        err.message.contains("COHOST_DATA_DIR is not:"),
        "{}",
        err.message
    );
    assert_eq!(err.kind, "data-dir-required");
    assert!(
        data_dir_in(true, Some(""), root.path()).is_err(),
        "an empty name is no name"
    );
}

// @spec CFG-DIR-001
#[test]
fn the_walk_starts_from_the_directory_a_path_with_dot_segments_names() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    fs::create_dir_all(root.path().join("packages")).unwrap();
    assert_eq!(
        find_workspace_root(&root.path().join("packages/..")),
        Some(root.path().to_path_buf())
    );
    assert_eq!(
        find_workspace_root(&root.path().join("packages/./.")),
        Some(root.path().to_path_buf())
    );
    // `sub/nested/..` names `sub`, so a workspace file in `nested` is not above the start.
    let nested = root.path().join("sub/nested");
    fs::create_dir_all(&nested).unwrap();
    workspace(&nested);
    assert_eq!(
        find_workspace_root(&nested.join("..")),
        Some(root.path().to_path_buf())
    );
}

// @spec CFG-DIR-001, CFG-DIR-002, CFG-DIR-006
#[test]
fn a_directory_named_with_dot_segments_or_relative_to_the_working_directory_is_resolved() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    let cwd = root.path().join("services/cortex");
    fs::create_dir_all(&cwd).unwrap();
    assert_eq!(
        config_dir_in(Some("../x"), &cwd),
        root.path().join("services/x")
    );
    assert_eq!(
        config_dir_in(Some("/etc/./cohost/../other/"), &cwd),
        Path::new("/etc/other")
    );
    assert_eq!(config_dir_in(Some("/../.."), &cwd), Path::new("/"));
    assert_eq!(
        config_dir_in(None, &cwd.join("..")),
        root.path().join("config")
    );
    assert_eq!(
        data_dir_in(true, Some("a/../t"), &cwd).unwrap(),
        cwd.join("t")
    );
    assert_eq!(
        data_dir_in(false, None, &cwd.join("../cortex")).unwrap(),
        root.path().join("data")
    );
}
