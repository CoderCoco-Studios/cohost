//! The directories the loader and the services resolve (CFG-DIR-001, CFG-DIR-002, CFG-DIR-006 to CFG-DIR-010).
use cohost_config::paths::{
    config_dir_arg, config_dir_in, data_dir_in, find_workspace_root, home_dir_of,
};
use std::fs;
use std::path::Path;
use std::path::PathBuf;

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
fn config_dir_is_the_argument_else_config_under_the_working_directory() {
    let root = tempfile::tempdir().unwrap();
    workspace(root.path());
    let below = root.path().join("services/cortex");
    fs::create_dir_all(&below).unwrap();
    assert_eq!(
        config_dir_in(None, false, None, &below),
        below.join("config"),
        "no workspace file above the working directory is looked for"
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

fn home() -> PathBuf {
    PathBuf::from("/home/owner")
}

// @spec CFG-DIR-006, CFG-DIR-007
#[test]
fn data_dir_is_the_per_user_folder_outside_the_test_environment() {
    let cwd = tempfile::tempdir().unwrap();
    workspace(cwd.path());
    assert_eq!(
        data_dir_in(false, Some("/ignored"), None, Some(&home()), cwd.path()).unwrap(),
        Path::new("/home/owner/.local/share/cohost"),
        "COHOST_DATA_DIR has no effect and no workspace is looked for"
    );
    assert_eq!(
        data_dir_in(false, None, Some("/var/lib"), Some(&home()), cwd.path()).unwrap(),
        Path::new("/var/lib/cohost"),
        "an absolute XDG_DATA_HOME wins"
    );
    for ignored in ["", "relative/share"] {
        assert_eq!(
            data_dir_in(false, None, Some(ignored), Some(&home()), cwd.path()).unwrap(),
            Path::new("/home/owner/.local/share/cohost"),
            "XDG_DATA_HOME {ignored:?} is ignored"
        );
    }
    let err = data_dir_in(false, None, None, None, cwd.path()).unwrap_err();
    assert_eq!(err.kind, "data-dir-home");
    assert!(err.message.contains(" HOME "), "{}", err.message);
    let err = data_dir_in(false, None, None, Some(Path::new("rel")), cwd.path()).unwrap_err();
    assert_eq!(err.kind, "data-dir-home", "a relative home is no home");
    assert_eq!(
        data_dir_in(false, None, Some("/x"), None, cwd.path()).unwrap(),
        Path::new("/x/cohost"),
        "no home is needed when XDG_DATA_HOME names the folder"
    );
}

// @spec CFG-DIR-007
#[test]
fn the_home_directory_is_an_absolute_home_else_the_user_database() {
    let db = Some(PathBuf::from("/from/passwd"));
    assert_eq!(
        home_dir_of(Some("/h"), || panic!(
            "the user database is not read when HOME decides"
        )),
        Some(PathBuf::from("/h"))
    );
    assert_eq!(home_dir_of(Some(""), || db.clone()), db);
    assert_eq!(home_dir_of(Some("rel"), || db.clone()), db);
    assert_eq!(home_dir_of(None, || db.clone()), db);
    assert_eq!(home_dir_of(None, || None), None);
}

// @spec CFG-DIR-007
#[cfg(unix)]
#[test]
fn the_user_database_home_is_the_passwd_entry_of_the_running_user() {
    let uid = std::process::Command::new("id").arg("-u").output().unwrap();
    let uid = String::from_utf8(uid.stdout).unwrap();
    let entry = std::process::Command::new("getent")
        .args(["passwd", uid.trim()])
        .output()
        .unwrap();
    let entry = String::from_utf8(entry.stdout).unwrap();
    let expected = entry.trim().split(':').nth(5).unwrap();
    let got = cohost_config::paths::user_database_home().expect("the running user has an entry");
    assert!(got.is_absolute());
    assert_eq!(got, Path::new(expected));
}

// @spec CFG-DIR-006, CFG-DIR-007
#[test]
fn the_test_environment_names_its_own_data_dir_and_has_no_default() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        data_dir_in(true, Some("/tmp/t"), None, Some(&home()), root.path()).unwrap(),
        Path::new("/tmp/t")
    );
    let err = data_dir_in(true, None, None, Some(&home()), root.path()).unwrap_err();
    assert!(
        err.message.contains("COHOST_DATA_DIR is not:")
            && err.message.contains("/home/owner/.local/share/cohost"),
        "{}",
        err.message
    );
    assert_eq!(err.kind, "data-dir-required");
    assert!(
        data_dir_in(true, Some(""), None, Some(&home()), root.path()).is_err(),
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
        root.path().join("services/config")
    );
    assert_eq!(
        config_dir_in(None, true, Some("rel/./t"), &cwd),
        cwd.join("rel/t"),
        "CONFIG_DIR is resolved as the argument is"
    );
    assert_eq!(
        data_dir_in(true, Some("a/../t"), None, None, &cwd).unwrap(),
        cwd.join("t")
    );
    assert_eq!(
        data_dir_in(false, None, Some("/a/./b/../c"), None, &cwd).unwrap(),
        Path::new("/a/c/cohost")
    );
}
