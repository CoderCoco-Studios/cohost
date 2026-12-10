//! The location guard of the start path (DSRV-LOC-001 to -005): a pure function over the locations named, the system temporary
//! directory and the working directory. Every path a test makes is in a fresh temporary directory; nothing outside is written.
use cohost_dashboard::locations::{
    Given, Locations, given_from_env, is_test_run, resolve_locations,
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

type Set = fn(&mut Given, PathBuf);

fn os(s: &str) -> Option<OsString> {
    Some(OsString::from(s))
}

/// Every location named under `base`.
fn under(base: &Path) -> Given {
    Given {
        root: Some(base.join("ws")),
        data_dir: Some(base.join("ws/data")),
        key_file: Some(base.join("ws/keys/master.key")),
        ui_dir: Some(base.join("ws/ui")),
        docs_dir: Some(base.join("ws/docs")),
    }
}

type Drop = fn(&mut Given);

fn names() -> [(&'static str, Drop); 5] {
    [
        ("root", |g| g.root = None),
        ("data directory", |g| g.data_dir = None),
        ("key file", |g| g.key_file = None),
        ("UI directory", |g| g.ui_dir = None),
        ("docs directory", |g| g.docs_dir = None),
    ]
}

// @spec DSRV-LOC-001
#[test]
fn a_test_run_resolves_no_default_every_location_must_be_named() {
    let temp = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    std::fs::write(cwd.path().join("pnpm-workspace.yaml"), "packages: []\n").unwrap();
    let why = resolve_locations(Given::default(), true, temp.path(), cwd.path()).unwrap_err();
    assert!(why.contains("root"), "{why}");
    for (name, drop) in names() {
        let mut g = under(temp.path());
        drop(&mut g);
        let why = resolve_locations(g, true, temp.path(), cwd.path()).unwrap_err();
        assert!(why.contains(name), "{name}: {why}");
        assert!(why.contains("default"), "{why}");
    }
}

// @spec DSRV-LOC-001, DSRV-LOC-005
#[test]
fn a_test_run_with_every_location_under_the_temporary_directory_is_accepted_and_seeds_from_the_root()
 {
    let temp = tempfile::tempdir().unwrap();
    let t = std::fs::canonicalize(temp.path()).unwrap();
    let got = resolve_locations(under(&t), true, &t, Path::new("/")).unwrap();
    assert_eq!(
        got,
        Locations {
            root: t.join("ws"),
            data_dir: t.join("ws/data"),
            key_file: Some(t.join("ws/keys/master.key")),
            ui_dir: t.join("ws/ui"),
            docs_dir: t.join("ws/docs"),
            seed_dir: t.join("ws/config"),
        }
    );
}

// @spec DSRV-LOC-002
#[test]
fn a_test_run_refuses_a_location_outside_the_temporary_directory_whichever_it_is() {
    let temp = tempfile::tempdir().unwrap();
    let t = std::fs::canonicalize(temp.path()).unwrap();
    for (name, set) in [
        ("root", (|g, p| g.root = Some(p)) as Set),
        ("data directory", |g, p| g.data_dir = Some(p)),
        ("key file", |g, p| g.key_file = Some(p)),
        ("UI directory", |g, p| g.ui_dir = Some(p)),
        ("docs directory", |g, p| g.docs_dir = Some(p)),
    ] {
        let mut g = under(&t);
        set(&mut g, PathBuf::from("/usr/share/cohost-not-here"));
        let why = resolve_locations(g, true, &t, Path::new("/")).unwrap_err();
        assert!(
            why.contains(name) && why.contains("temporary directory"),
            "{name}: {why}"
        );
    }
}

// @spec DSRV-LOC-002
#[test]
fn a_test_run_refuses_a_path_that_climbs_out_a_relative_one_and_a_link_that_leaves_the_temporary_directory()
 {
    let temp = tempfile::tempdir().unwrap();
    let t = std::fs::canonicalize(temp.path()).unwrap();
    let mut g = under(&t);
    g.data_dir = Some(t.join("ws/../../usr/data"));
    assert!(
        resolve_locations(g, true, &t, Path::new("/"))
            .unwrap_err()
            .contains("data directory")
    );
    let mut g = under(&t);
    g.key_file = Some(PathBuf::from("keys/master.key"));
    assert!(
        resolve_locations(g, true, &t, Path::new("/"))
            .unwrap_err()
            .contains("key file")
    );
    // A link inside the temporary directory to a place outside it: what lies below the link is outside.
    std::os::unix::fs::symlink("/usr", t.join("out")).unwrap();
    let mut g = under(&t);
    g.root = Some(t.join("out/ws"));
    assert!(
        resolve_locations(g, true, &t, Path::new("/"))
            .unwrap_err()
            .contains("root")
    );
    let mut g = under(&t);
    g.ui_dir = Some(t.join("out"));
    assert!(
        resolve_locations(g, true, &t, Path::new("/"))
            .unwrap_err()
            .contains("UI directory")
    );
}

// @spec DSRV-LOC-002
#[test]
fn a_test_run_refuses_every_location_when_the_temporary_directory_is_the_root_of_the_file_system() {
    let g = Given {
        root: Some(PathBuf::from("/usr/x")),
        data_dir: Some(PathBuf::from("/usr/x/data")),
        key_file: Some(PathBuf::from("/usr/x/key")),
        ui_dir: Some(PathBuf::from("/usr/x/ui")),
        docs_dir: Some(PathBuf::from("/usr/x/docs")),
    };
    let why = resolve_locations(g, true, Path::new("/"), Path::new("/")).unwrap_err();
    assert!(why.contains("root of the file system"), "{why}");
    let gone = Path::new("/nonexistent-cohost-temp");
    let why = resolve_locations(under(Path::new("/tmp")), true, gone, Path::new("/")).unwrap_err();
    assert!(why.contains("temporary directory"), "{why}");
}

// @spec DSRV-LOC-003
#[test]
fn outside_a_test_run_the_defaults_are_the_node_servers_and_a_named_location_stands() {
    let cwd = tempfile::tempdir().unwrap();
    let c = std::fs::canonicalize(cwd.path()).unwrap();
    std::fs::write(c.join("pnpm-workspace.yaml"), "packages: []\n").unwrap();
    std::fs::create_dir_all(c.join("sub/deeper")).unwrap();
    let temp = Path::new("/tmp");
    let got = resolve_locations(Given::default(), false, temp, &c.join("sub/deeper")).unwrap();
    assert_eq!(got.root, c);
    assert_eq!(got.data_dir, c.join("data"));
    assert_eq!(got.key_file, None);
    assert_eq!(got.ui_dir, c.join("services/dashboard/dist-ui"));
    assert_eq!(got.docs_dir, c.join("docs/.vitepress/dist"));
    assert_eq!(got.seed_dir, c.join("config"));
    let given = Given {
        data_dir: Some(PathBuf::from("/var/elsewhere/data")),
        key_file: Some(PathBuf::from("/var/elsewhere/key")),
        ..Given::default()
    };
    let got = resolve_locations(given, false, temp, &c).unwrap();
    assert_eq!(got.data_dir, Path::new("/var/elsewhere/data"));
    assert_eq!(got.key_file, Some(PathBuf::from("/var/elsewhere/key")));
    assert_eq!(got.root, c);
    // With no workspace above, the working directory stands for the root.
    let bare = tempfile::tempdir().unwrap();
    let b = std::fs::canonicalize(bare.path()).unwrap();
    let got = resolve_locations(Given::default(), false, temp, &b).unwrap();
    assert_eq!(got.root, b);
}

// @spec DSRV-LOC-004
#[test]
fn the_binary_names_every_location_below_the_one_test_root_and_only_in_a_test_run() {
    let got = given_from_env(os("1"), os("/tmp/x/ws"));
    assert_eq!(
        got,
        Given {
            root: Some(PathBuf::from("/tmp/x/ws")),
            data_dir: Some(PathBuf::from("/tmp/x/ws/data")),
            key_file: Some(PathBuf::from("/tmp/x/ws/keys/master.key")),
            ui_dir: Some(PathBuf::from("/tmp/x/ws/services/dashboard/dist-ui")),
            docs_dir: Some(PathBuf::from("/tmp/x/ws/docs/.vitepress/dist")),
        }
    );
    for (env, root) in [
        (None, os("/tmp/x")),
        (os(""), os("/tmp/x")),
        (os("1"), None),
        (os("1"), os("")),
    ] {
        assert_eq!(given_from_env(env, root), Given::default());
    }
}

// @spec DSRV-LOC-001
#[test]
fn a_test_run_is_a_test_environment_or_a_rust_test_harness() {
    let binary = Path::new("/repo/target/debug/cohost-dashboard");
    let harness = Path::new("/repo/target/debug/deps/start-0123456789abcdef");
    assert!(is_test_run(os("1"), binary));
    assert!(is_test_run(None, harness));
    assert!(is_test_run(os(""), harness));
    assert!(!is_test_run(None, binary));
    assert!(!is_test_run(os(""), binary));
}
