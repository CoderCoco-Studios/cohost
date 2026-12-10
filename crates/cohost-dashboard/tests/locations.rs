//! The location guard of the start path (DSRV-LOC-001 to -005): a pure function over the locations named, the system temporary
//! directory and the working directory. Every path a test makes is in a fresh temporary directory; nothing outside is written.
use cohost_dashboard::locations::{
    Given, Locations, Surroundings, armed, canonical_temp, given_from_env, is_test_run,
    read_only_default, resolve_locations, test_run_of, unnamed_location,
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
    let why = resolve_locations(
        Given::default(),
        true,
        temp.path(),
        cwd.path(),
        &Surroundings::default(),
    )
    .unwrap_err();
    assert!(why.contains("root"), "{why}");
    for (name, drop) in names() {
        let mut g = under(temp.path());
        drop(&mut g);
        let why = resolve_locations(g, true, temp.path(), cwd.path(), &Surroundings::default())
            .unwrap_err();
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
    let got = resolve_locations(
        under(&t),
        true,
        &t,
        Path::new("/"),
        &Surroundings::default(),
    )
    .unwrap();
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
        let why =
            resolve_locations(g, true, &t, Path::new("/"), &Surroundings::default()).unwrap_err();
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
        resolve_locations(g, true, &t, Path::new("/"), &Surroundings::default())
            .unwrap_err()
            .contains("data directory")
    );
    let mut g = under(&t);
    g.key_file = Some(PathBuf::from("keys/master.key"));
    assert!(
        resolve_locations(g, true, &t, Path::new("/"), &Surroundings::default())
            .unwrap_err()
            .contains("key file")
    );
    // A link inside the temporary directory to a place outside it: what lies below the link is outside.
    std::os::unix::fs::symlink("/usr", t.join("out")).unwrap();
    let mut g = under(&t);
    g.root = Some(t.join("out/ws"));
    assert!(
        resolve_locations(g, true, &t, Path::new("/"), &Surroundings::default())
            .unwrap_err()
            .contains("root")
    );
    let mut g = under(&t);
    g.ui_dir = Some(t.join("out"));
    assert!(
        resolve_locations(g, true, &t, Path::new("/"), &Surroundings::default())
            .unwrap_err()
            .contains("UI directory")
    );
}

// @spec DSRV-LOC-002, DSRV-LOC-008
#[test]
fn a_test_run_refuses_every_location_when_the_temporary_directory_is_the_root_of_the_file_system() {
    let g = Given {
        root: Some(PathBuf::from("/usr/x")),
        data_dir: Some(PathBuf::from("/usr/x/data")),
        key_file: Some(PathBuf::from("/usr/x/key")),
        ui_dir: Some(PathBuf::from("/usr/x/ui")),
        docs_dir: Some(PathBuf::from("/usr/x/docs")),
    };
    let why = resolve_locations(
        g,
        true,
        Path::new("/"),
        Path::new("/"),
        &Surroundings::default(),
    )
    .unwrap_err();
    assert!(why.contains("root of the file system"), "{why}");
    let gone = Path::new("/nonexistent-cohost-temp");
    let why = resolve_locations(
        under(Path::new("/tmp")),
        true,
        gone,
        Path::new("/"),
        &Surroundings::default(),
    )
    .unwrap_err();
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
    let got = resolve_locations(
        Given::default(),
        false,
        temp,
        &c.join("sub/deeper"),
        &Surroundings::default(),
    )
    .unwrap();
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
    let got = resolve_locations(given, false, temp, &c, &Surroundings::default()).unwrap();
    assert_eq!(got.data_dir, Path::new("/var/elsewhere/data"));
    assert_eq!(got.key_file, Some(PathBuf::from("/var/elsewhere/key")));
    assert_eq!(got.root, c);
    // With no workspace above, the working directory stands for the root.
    let bare = tempfile::tempdir().unwrap();
    let b = std::fs::canonicalize(bare.path()).unwrap();
    let got =
        resolve_locations(Given::default(), false, temp, &b, &Surroundings::default()).unwrap();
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

// @spec DSRV-LOC-011
#[test]
fn no_test_process_is_armed() {
    assert!(
        !armed(),
        "a test process was armed: the start path would resolve the developer's own locations"
    );
}

// @spec DSRV-LOC-007
#[test]
fn a_process_that_is_not_armed_is_a_test_run_whatever_the_environment_and_the_program_say() {
    let binary = Path::new("/repo/target/debug/cohost-dashboard");
    assert!(test_run_of(false, None, binary));
    assert!(test_run_of(false, os(""), binary));
    assert!(test_run_of(false, os("1"), binary));
    // An armed process is a test run only by its environment or by the harness check.
    assert!(!test_run_of(true, None, binary));
    assert!(!test_run_of(true, os(""), binary));
    assert!(test_run_of(true, os("1"), binary));
    assert!(test_run_of(
        true,
        None,
        Path::new("/repo/target/debug/deps/start-0123456789abcdef")
    ));
}

// @spec DSRV-LOC-006
#[test]
fn a_test_run_refuses_a_root_a_data_directory_or_a_key_file_that_is_not_named_and_names_it() {
    let (r, d, k) = (Path::new("/a"), Path::new("/a/d"), Path::new("/a/k"));
    assert_eq!(unnamed_location(true, Some(r), Some(d), Some(k)), Ok(()));
    assert_eq!(
        unnamed_location(true, None, Some(d), Some(k)),
        Err("workspace root")
    );
    assert_eq!(
        unnamed_location(true, Some(r), None, Some(k)),
        Err("data directory")
    );
    assert_eq!(
        unnamed_location(true, Some(r), Some(d), None),
        Err("key file")
    );
    // Outside a test run the defaults are the Node server's.
    assert_eq!(unnamed_location(false, None, None, None), Ok(()));
}

// @spec DSRV-LOC-008
#[test]
fn a_temporary_directory_that_is_too_broad_is_refused_whatever_lies_under_it() {
    let base = tempfile::tempdir().unwrap();
    let b = std::fs::canonicalize(base.path()).unwrap();
    let home = b.join("home/user");
    let checkout = b.join("src/cohost");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&checkout).unwrap();
    let around = Surroundings {
        home: Some(home.clone()),
        checkout: Some(checkout.clone()),
    };
    // Narrow and apart: accepted.
    let ok = b.join("tmp");
    std::fs::create_dir_all(&ok).unwrap();
    assert_eq!(canonical_temp(&ok, &around), Ok(ok.clone()));
    // The root, the home directory, an ancestor of the home directory, an ancestor of the checkout, the checkout itself.
    for (what, temp) in [
        ("the root", PathBuf::from("/")),
        ("the home directory", home.clone()),
        ("an ancestor of the home directory", b.join("home")),
        ("the ancestor of both", b.clone()),
        ("an ancestor of the checkout", b.join("src")),
        ("the checkout", checkout.clone()),
    ] {
        let why = canonical_temp(&temp, &around).expect_err(what);
        assert!(why.contains("temporary directory"), "{what}: {why}");
    }
    // A directory inside the checkout is no temporary directory either.
    std::fs::create_dir_all(checkout.join("data")).unwrap();
    assert!(canonical_temp(&checkout.join("data"), &around).is_err());
    // The same through the location guard: every location is under the broad directory, and the start is refused.
    for temp in [home.clone(), b.join("home"), b.clone(), checkout.clone()] {
        let mut g = under(&temp);
        g.root = Some(temp.join("ws"));
        let why = resolve_locations(g, true, &temp, Path::new("/"), &around).unwrap_err();
        assert!(why.contains("temporary directory"), "{why}");
    }
    // A link to the home directory is followed.
    std::os::unix::fs::symlink(&home, ok.join("home-link")).unwrap();
    assert!(canonical_temp(&ok.join("home-link"), &around).is_err());
}

// @spec DSRV-LOC-009
#[test]
fn a_test_run_takes_a_default_ui_or_docs_directory_only_inside_the_checkout() {
    let checkout = Path::new("/work/cohost");
    let inside = Path::new("/work/cohost/services/dashboard/dist-ui");
    let outside = Path::new("/home/someone/dist-ui");
    let got = |named: Option<&str>, run: bool, default: &Path, c: Option<&Path>| {
        read_only_default(named.map(PathBuf::from), run, "UI directory", default, c)
    };
    assert_eq!(
        got(None, true, inside, Some(checkout)),
        Ok(inside.to_path_buf())
    );
    let why = got(None, true, outside, Some(checkout)).unwrap_err();
    assert!(
        why.contains("UI directory") && why.contains("checkout"),
        "{why}"
    );
    assert!(
        got(None, true, inside, None).is_err(),
        "no checkout is known"
    );
    // A named directory stands (the location guard judges it), and outside a test run the default does.
    assert_eq!(
        got(Some("/x/ui"), true, outside, Some(checkout)),
        Ok(PathBuf::from("/x/ui"))
    );
    assert_eq!(
        got(None, false, outside, Some(checkout)),
        Ok(outside.to_path_buf())
    );
}
