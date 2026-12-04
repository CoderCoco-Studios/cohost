//! The directories the loader and the services resolve (CFG-DIR-001, CFG-DIR-002, CFG-DIR-006 to CFG-DIR-010).
use cohost_config::paths::{config_dir_arg, config_dir_in, data_dir_in, find_workspace_root};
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

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|a| (*a).to_string()).collect()
}

// @spec CFG-DIR-001, CFG-DIR-002
#[test]
fn config_dir_is_the_argument_else_config_under_the_root() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    assert_eq!(
        config_dir_in(None, false, None, root.path()),
        root.path().join("config")
    );
    assert_eq!(
        config_dir_in(Some("/etc/cohost"), false, None, root.path()),
        Path::new("/etc/cohost")
    );
}

// @spec CFG-DIR-008
#[test]
fn config_dir_env_names_the_directory_in_the_test_environment_only_and_the_argument_wins() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    let fallback = root.path().join("config");
    assert_eq!(
        config_dir_in(None, false, Some("/owner/config"), root.path()),
        fallback,
        "outside the test environment CONFIG_DIR has no effect"
    );
    assert_eq!(
        config_dir_in(None, true, Some("/tmp/t"), root.path()),
        Path::new("/tmp/t")
    );
    assert_eq!(
        config_dir_in(Some("/from/argument"), true, Some("/tmp/t"), root.path()),
        Path::new("/from/argument"),
        "the argument wins over CONFIG_DIR"
    );
    assert_eq!(
        config_dir_in(None, true, None, root.path()),
        fallback,
        "the test environment keeps the default"
    );
    assert_eq!(
        config_dir_in(None, true, Some(""), root.path()),
        fallback,
        "an empty name is no name"
    );
}

// @spec CFG-DIR-010
#[test]
fn the_argument_is_found_anywhere_among_the_arguments_in_either_form() {
    assert_eq!(config_dir_arg(&args(&[])).unwrap(), None);
    assert_eq!(
        config_dir_arg(&args(&["chat", "--advanced"])).unwrap(),
        None
    );
    assert_eq!(
        config_dir_arg(&args(&["--config-dir", "/a"])).unwrap(),
        Some("/a".to_string())
    );
    assert_eq!(
        config_dir_arg(&args(&["chat", "--config-dir", "rel/dir", "--other", "x"])).unwrap(),
        Some("rel/dir".to_string())
    );
    assert_eq!(
        config_dir_arg(&args(&["--other", "--config-dir=/a=b"])).unwrap(),
        Some("/a=b".to_string())
    );
    // A longer name is another argument, and the value of the argument is never read as an argument itself.
    assert_eq!(
        config_dir_arg(&args(&["--config-directory", "/a", "--config-dirs=/b"])).unwrap(),
        None
    );
    assert_eq!(
        config_dir_arg(&args(&["--config-dir", "./--config-dir=x"])).unwrap(),
        Some("./--config-dir=x".to_string())
    );
}

// @spec CFG-DIR-009
#[test]
fn an_argument_with_no_value_an_empty_value_or_given_twice_is_an_error() {
    let fault = |list: &[&str]| {
        let err = config_dir_arg(&args(list)).unwrap_err();
        assert_eq!(err.kind, "config-dir-argument");
        assert!(!err.message.contains('\n'), "{}", err.message);
        assert!(err.message.starts_with("--config-dir "), "{}", err.message);
        err.message
    };
    assert!(fault(&["--config-dir"]).contains("has no value"));
    assert!(fault(&["chat", "--config-dir"]).contains("has no value"));
    assert!(fault(&["--config-dir", "--advanced"]).contains("has no value"));
    assert!(fault(&["--config-dir", "-x"]).contains("has no value"));
    assert!(fault(&["--config-dir", ""]).contains("has an empty value"));
    assert!(fault(&["--config-dir="]).contains("has an empty value"));
    assert!(fault(&["--config-dir", "/a", "--config-dir", "/b"]).contains("more than once"));
    assert!(fault(&["--config-dir", "/a", "--config-dir=/a"]).contains("more than once"));
    assert!(fault(&["--config-dir=/a", "--config-dir"]).contains("has no value"));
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
        config_dir_in(Some("../x"), false, None, &cwd),
        root.path().join("services/x")
    );
    assert_eq!(
        config_dir_in(Some("/etc/./cohost/../other/"), false, None, &cwd),
        Path::new("/etc/other")
    );
    assert_eq!(
        config_dir_in(Some("/../.."), false, None, &cwd),
        Path::new("/")
    );
    assert_eq!(
        config_dir_in(None, false, None, &cwd.join("..")),
        root.path().join("config")
    );
    assert_eq!(
        config_dir_in(None, true, Some("rel/./t"), &cwd),
        cwd.join("rel/t"),
        "CONFIG_DIR is resolved as the argument is"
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
