//! The location guard of the start path (DSRV-LOC-001 to -005): a pure function over the locations named, the system temporary
//! directory and the working directory. Every path a test makes is in a fresh temporary directory; nothing outside is written.
use cohost_dashboard::locations::{
    Given, Layout, Locations, Surroundings, UNREACHABLE_BUS, armed, canonical_temp, given_from_env,
    installed_layout, is_test_run, main_checkout_of, read_only_default, refuse_real_default,
    resolve_locations, test_run_of, test_run_redis_url, unnamed_bus, unnamed_location,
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

// @spec DSRV-LOC-019
#[test]
fn a_test_run_resolves_no_default_every_location_must_be_named() {
    let temp = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    std::fs::write(cwd.path().join("pnpm-workspace.yaml"), "packages: []\n").unwrap();
    let why = resolve_locations(
        Given::default(),
        true,
        temp.path(),
        &Surroundings::default(),
    )
    .unwrap_err();
    assert!(why.contains("root"), "{why}");
    for (name, drop) in names() {
        let mut g = under(temp.path());
        drop(&mut g);
        let why = resolve_locations(g, true, temp.path(), &Surroundings::default()).unwrap_err();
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
    let got = resolve_locations(under(&t), true, &t, &Surroundings::default()).unwrap();
    assert_eq!(
        got,
        Locations {
            layout: Layout::Checkout { root: t.join("ws") },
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
        let why = resolve_locations(g, true, &t, &Surroundings::default()).unwrap_err();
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
        resolve_locations(g, true, &t, &Surroundings::default())
            .unwrap_err()
            .contains("data directory")
    );
    let mut g = under(&t);
    g.key_file = Some(PathBuf::from("keys/master.key"));
    assert!(
        resolve_locations(g, true, &t, &Surroundings::default())
            .unwrap_err()
            .contains("key file")
    );
    // A link inside the temporary directory to a place outside it: what lies below the link is outside.
    std::os::unix::fs::symlink("/usr", t.join("out")).unwrap();
    let mut g = under(&t);
    g.root = Some(t.join("out/ws"));
    assert!(
        resolve_locations(g, true, &t, &Surroundings::default())
            .unwrap_err()
            .contains("root")
    );
    let mut g = under(&t);
    g.ui_dir = Some(t.join("out"));
    assert!(
        resolve_locations(g, true, &t, &Surroundings::default())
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
    let why = resolve_locations(g, true, Path::new("/"), &Surroundings::default()).unwrap_err();
    assert!(why.contains("root of the file system"), "{why}");
    let gone = Path::new("/nonexistent-cohost-temp");
    let why = resolve_locations(
        under(Path::new("/tmp")),
        true,
        gone,
        &Surroundings::default(),
    )
    .unwrap_err();
    assert!(why.contains("temporary directory"), "{why}");
}

/// An installed app in a fresh temporary directory: `usr/bin/cohost` and the resources folder `usr/lib/cohost`.
fn installed_app() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let usr = std::fs::canonicalize(dir.path()).unwrap().join("usr");
    std::fs::create_dir_all(usr.join("bin")).unwrap();
    std::fs::create_dir_all(usr.join("lib/cohost")).unwrap();
    let exe = usr.join("bin/cohost");
    std::fs::write(&exe, "").unwrap();
    (dir, exe, usr.join("lib/cohost"))
}

// @spec DSRV-LOC-003, DSRV-LOC-024, DSRV-RTE-030
#[test]
fn outside_a_test_run_the_named_checkout_gives_the_checkout_layout_and_a_named_location_stands() {
    let c = PathBuf::from("/src/cohost");
    let temp = Path::new("/tmp");
    let owner = Surroundings {
        home_env: Some("/home/owner".into()),
        ..Surroundings::default()
    };
    let checkout = Given {
        root: Some(c.clone()),
        ..Given::default()
    };
    let got = resolve_locations(checkout.clone(), false, temp, &owner).unwrap();
    assert_eq!(got.layout, Layout::Checkout { root: c.clone() });
    assert_eq!(
        got.layout.compose_files(),
        cohost_control::compose::ComposeFiles {
            compose_dir: c.clone(),
            docker_dir: c.join("docker"),
            checkout: Some(c.clone()),
        },
        "the checkout root holds the Compose files and docker/ the container files"
    );
    assert_eq!(
        got.data_dir,
        Path::new("/home/owner/.local/share/cohost"),
        "the per-user data folder, never one under the checkout"
    );
    // XDG_DATA_HOME names the folder; with no HOME, the user database's home stands.
    let xdg = Surroundings {
        xdg_data_home: Some("/xdg".into()),
        ..owner.clone()
    };
    let at = |around: &Surroundings| {
        resolve_locations(checkout.clone(), false, temp, around).map(|l| l.data_dir)
    };
    assert_eq!(at(&xdg).unwrap(), Path::new("/xdg/cohost"));
    let db = Surroundings {
        home: Some("/from/passwd".into()),
        ..Surroundings::default()
    };
    assert_eq!(
        at(&db).unwrap(),
        Path::new("/from/passwd/.local/share/cohost")
    );
    assert!(at(&Surroundings::default()).unwrap_err().contains("HOME"));
    assert_eq!(got.key_file, None);
    assert_eq!(got.ui_dir, c.join("services/dashboard/dist-ui"));
    assert_eq!(got.docs_dir, c.join("docs/.vitepress/dist"));
    assert_eq!(got.seed_dir, c.join("config"));
    assert_eq!(got.layout.compose_dir(), c);
    assert_eq!(got.layout.docker_dir(), c.join("docker"));
    assert_eq!(
        got.layout.helper(),
        c.join("target/release/cohost-desktop-audio")
    );
    let given = Given {
        root: Some(c.clone()),
        data_dir: Some(PathBuf::from("/var/elsewhere/data")),
        key_file: Some(PathBuf::from("/var/elsewhere/key")),
        ui_dir: Some(PathBuf::from("/var/elsewhere/ui")),
        docs_dir: Some(PathBuf::from("/var/elsewhere/docs")),
    };
    let got = resolve_locations(given, false, temp, &Surroundings::default()).unwrap();
    assert_eq!(
        got.data_dir,
        Path::new("/var/elsewhere/data"),
        "a named one stands, with no home"
    );
    assert_eq!(got.key_file, Some(PathBuf::from("/var/elsewhere/key")));
    assert_eq!(got.ui_dir, Path::new("/var/elsewhere/ui"));
    assert_eq!(got.docs_dir, Path::new("/var/elsewhere/docs"));
}

// @spec DSRV-LOC-023, DSRV-LOC-024
#[test]
fn outside_a_test_run_with_no_checkout_the_installed_layout_is_found_from_the_executable() {
    let (_dir, exe, resources) = installed_app();
    let bin = exe.parent().unwrap().to_path_buf();
    let around = Surroundings {
        home_env: Some("/home/owner".into()),
        exe: Some(exe.clone()),
        ..Surroundings::default()
    };
    let got = resolve_locations(Given::default(), false, Path::new("/tmp"), &around).unwrap();
    assert_eq!(
        got.layout,
        Layout::Installed {
            resources: resources.clone(),
            bin_dir: bin.clone()
        }
    );
    assert_eq!(got.ui_dir, resources.join("ui"));
    assert_eq!(got.docs_dir, resources.join("docs"));
    assert_eq!(got.seed_dir, resources.join("seed"));
    assert_eq!(got.layout.compose_dir(), resources.join("compose"));
    assert_eq!(got.layout.docker_dir(), resources.join("docker"));
    assert_eq!(got.layout.helper(), bin.join("cohost-desktop-audio"));
    assert_eq!(got.layout.checkout(), None);
    assert_eq!(
        got.layout.compose_files(),
        cohost_control::compose::ComposeFiles::installed(&resources),
        "the stack is handed the resources' Compose and container files"
    );
    assert_eq!(got.data_dir, Path::new("/home/owner/.local/share/cohost"));
    // Symbolic links to the executable are followed to where it lies.
    let link_dir = tempfile::tempdir().unwrap();
    let link = link_dir.path().join("cohost");
    std::os::unix::fs::symlink(&exe, &link).unwrap();
    assert_eq!(installed_layout(&link).unwrap(), got.layout);
}

// @spec DSRV-LOC-023
#[test]
fn an_executable_with_no_resources_folder_beside_it_is_refused_naming_the_folder() {
    let (dir, exe, resources) = installed_app();
    std::fs::remove_dir(&resources).unwrap();
    std::fs::write(&resources, "not a folder").unwrap();
    let around = Surroundings {
        home_env: Some("/home/owner".into()),
        exe: Some(exe),
        ..Surroundings::default()
    };
    let why = resolve_locations(Given::default(), false, Path::new("/tmp"), &around).unwrap_err();
    assert!(
        why.contains(&resources.display().to_string()) && why.contains("install it again"),
        "{why}"
    );
    drop(dir);
    let why = resolve_locations(
        Given::default(),
        false,
        Path::new("/tmp"),
        &Surroundings {
            home_env: Some("/home/owner".into()),
            ..Surroundings::default()
        },
    )
    .unwrap_err();
    assert!(why.contains("resources folder"), "{why}");
}

// @spec DSRV-LOC-025
#[test]
fn every_location_is_the_same_whatever_the_working_directory() {
    let (_dir, exe, _) = installed_app();
    let around = Surroundings {
        home_env: Some("/home/owner".into()),
        exe: Some(exe),
        ..Surroundings::default()
    };
    // The working directory is no input of the resolution (its signature takes none), and no source of the start path reads it.
    let got = resolve_locations(Given::default(), false, Path::new("/tmp"), &around).unwrap();
    assert!(matches!(got.layout, Layout::Installed { .. }));
    let mut dirs = vec![PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                assert!(
                    !text.contains("current_dir()"),
                    "{} reads the working directory",
                    path.display()
                );
            }
        }
    }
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
        Err("checkout root")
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
        ..Surroundings::default()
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
        let why = resolve_locations(g, true, &temp, &around).unwrap_err();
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

fn canon(t: &tempfile::TempDir) -> PathBuf {
    std::fs::canonicalize(t.path()).unwrap()
}

// @spec DSRV-LOC-008
#[test]
fn a_temporary_directory_under_the_home_directory_is_refused_wherever_it_lies_there() {
    let base = tempfile::tempdir().unwrap();
    let b = canon(&base);
    let home = b.join("home/user");
    std::fs::create_dir_all(home.join(".config/cohost/data")).unwrap();
    let around = Surroundings {
        home: Some(home.clone()),
        ..Surroundings::default()
    };
    for temp in [
        home.join(".config"),
        home.join(".config/cohost"),
        home.join(".config/cohost/data"),
    ] {
        let why = canonical_temp(&temp, &around).expect_err(&temp.display().to_string());
        assert!(why.contains("home directory"), "{why}");
    }
    // A link into the home directory resolves there.
    std::fs::create_dir_all(b.join("tmp")).unwrap();
    std::os::unix::fs::symlink(home.join(".config"), b.join("tmp/cfg")).unwrap();
    assert!(canonical_temp(&b.join("tmp/cfg"), &around).is_err());
    // A directory elsewhere is accepted.
    assert_eq!(canonical_temp(&b.join("tmp"), &around), Ok(b.join("tmp")));
}

// @spec DSRV-LOC-016
#[test]
fn a_temporary_directory_that_is_or_holds_or_lies_in_the_key_file_directory_or_the_main_checkout_is_refused()
 {
    let base = tempfile::tempdir().unwrap();
    let b = canon(&base);
    let (keys, main) = (b.join("keys/cohost"), b.join("main"));
    std::fs::create_dir_all(keys.join("sub")).unwrap();
    std::fs::create_dir_all(main.join("data")).unwrap();
    std::fs::create_dir_all(b.join("tmp")).unwrap();
    let around = Surroundings {
        key_dir: Some(keys.clone()),
        main_checkout: Some(main.clone()),
        ..Surroundings::default()
    };
    for (what, temp) in [
        ("the key file directory", keys.clone()),
        ("below the key file directory", keys.join("sub")),
        ("above the key file directory", b.join("keys")),
        ("the main checkout", main.clone()),
        ("the main checkout's data directory", main.join("data")),
        ("above the main checkout", b.clone()),
    ] {
        let why = canonical_temp(&temp, &around).expect_err(what);
        assert!(why.contains("temporary directory"), "{what}: {why}");
    }
    assert_eq!(canonical_temp(&b.join("tmp"), &around), Ok(b.join("tmp")));
}

// @spec DSRV-LOC-017
#[test]
fn a_location_that_is_or_holds_or_lies_under_a_real_default_is_refused() {
    let base = tempfile::tempdir().unwrap();
    let b = canon(&base);
    let (keys, main, checkout) = (
        b.join("keys/cohost"),
        b.join("main"),
        b.join("main/.claude/wt"),
    );
    for d in [&keys, &main, &checkout, &b.join("apart")] {
        std::fs::create_dir_all(d).unwrap();
    }
    let around = Surroundings {
        key_dir: Some(keys.clone()),
        main_checkout: Some(main.clone()),
        checkout: Some(checkout.clone()),
        ..Surroundings::default()
    };
    for (what, p) in [
        ("the key file directory", keys.clone()),
        ("a key file in it", keys.join("master.key")),
        ("the main checkout", main.clone()),
        ("its data directory", main.join("data/store")),
        ("the checkout", checkout.clone()),
        ("above the key file directory", b.join("keys")),
        ("above everything", b.clone()),
    ] {
        assert!(refuse_real_default(&p, &around).is_err(), "{what}");
    }
    assert_eq!(refuse_real_default(&b.join("apart/ws"), &around), Ok(()));
    assert_eq!(
        refuse_real_default(&b.join("main-other"), &around),
        Ok(()),
        "a sibling whose name starts the same is apart"
    );
    assert_eq!(refuse_real_default(&b, &Surroundings::default()), Ok(()));
}

// @spec DSRV-LOC-016
#[test]
fn the_main_checkout_of_a_worktree_is_found_by_reading_files() {
    let base = tempfile::tempdir().unwrap();
    let b = canon(&base);
    let main = b.join("main");
    let git = main.join(".git");
    let wt_git = git.join("worktrees/w");
    let wt = main.join(".claude/worktrees/w");
    std::fs::create_dir_all(&wt_git).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(wt_git.join("commondir"), "../..\n").unwrap();
    std::fs::write(wt.join(".git"), format!("gitdir: {}\n", wt_git.display())).unwrap();
    assert_eq!(main_checkout_of(&wt), Some(main.clone()));
    assert_eq!(
        main_checkout_of(&main),
        Some(main.clone()),
        "a main checkout is its own"
    );
    // A relative gitdir is read from the checkout.
    let rel = b.join("rel");
    std::fs::create_dir_all(&rel).unwrap();
    std::fs::write(rel.join(".git"), "gitdir: ../main/.git/worktrees/w\n").unwrap();
    assert_eq!(main_checkout_of(&rel), Some(main.clone()));
    // Anything that cannot be resolved is none.
    let bare = b.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    assert_eq!(main_checkout_of(&bare), None, "no .git");
    std::fs::write(bare.join(".git"), "not a pointer\n").unwrap();
    assert_eq!(main_checkout_of(&bare), None, "no gitdir line");
    std::fs::write(bare.join(".git"), "gitdir: /nonexistent/git/dir\n").unwrap();
    assert_eq!(main_checkout_of(&bare), None, "no commondir");
    std::fs::remove_file(wt_git.join("commondir")).unwrap();
    assert_eq!(main_checkout_of(&wt), None, "a worktree without commondir");
}

// @spec DSRV-LOC-018
#[test]
fn a_dangling_link_at_or_above_a_location_is_refused_not_skipped() {
    let base = tempfile::tempdir().unwrap();
    let b = canon(&base);
    let temp = b.join("tmp");
    std::fs::create_dir_all(&temp).unwrap();
    // The link points outside the temporary directory at something that does not exist yet.
    std::os::unix::fs::symlink(b.join("elsewhere/new"), temp.join("dangling")).unwrap();
    assert!(!b.join("elsewhere").exists());
    let around = Surroundings::default();
    for (what, set) in [
        ("at the data directory", temp.join("dangling")),
        ("above the data directory", temp.join("dangling/data")),
        ("far above the data directory", temp.join("dangling/a/b/c")),
    ] {
        let mut g = under(&temp);
        g.data_dir = Some(set);
        let why = resolve_locations(g, true, &temp, &around).expect_err(what);
        assert!(why.contains("data directory"), "{what}: {why}");
    }
    // A link to a place inside the temporary directory that does not exist yet is refused as well: it cannot be resolved.
    std::os::unix::fs::symlink(temp.join("later"), temp.join("inside")).unwrap();
    let mut g = under(&temp);
    g.key_file = Some(temp.join("inside/master.key"));
    assert!(resolve_locations(g, true, &temp, &around).is_err());
}

// @spec DSRV-LOC-017
#[test]
fn a_location_resolved_into_a_real_default_is_refused_by_the_guard_itself() {
    let base = tempfile::tempdir().unwrap();
    let b = canon(&base);
    let temp = b.join("tmp");
    std::fs::create_dir_all(&temp).unwrap();
    let main = temp.join("real-main");
    std::fs::create_dir_all(main.join("data")).unwrap();
    // The checkout is known to the guard, not to the temporary directory's own check, which sees the checkout the same way: both refuse.
    let around = Surroundings {
        main_checkout: Some(main.clone()),
        ..Surroundings::default()
    };
    let mut g = under(&temp);
    g.data_dir = Some(main.join("data"));
    assert!(resolve_locations(g, true, &temp, &around).is_err());
}

// @spec DSRV-LOC-014
#[test]
fn a_test_run_that_names_no_bus_and_no_redis_url_is_refused_and_one_that_names_either_is_not() {
    assert_eq!(unnamed_bus(true, false, false), Err("bus"));
    assert_eq!(unnamed_bus(true, true, false), Ok(()));
    assert_eq!(unnamed_bus(true, false, true), Ok(()));
    assert_eq!(
        unnamed_bus(false, false, false),
        Ok(()),
        "outside a test run the server's defaults stand"
    );
}

// @spec DSRV-LOC-015
#[test]
fn the_binary_in_a_test_run_names_the_redis_url_it_was_passed_or_an_address_that_refuses() {
    assert_eq!(test_run_redis_url(None, os("redis://10.0.0.9:6379")), None);
    assert_eq!(
        test_run_redis_url(os(""), os("redis://10.0.0.9:6379")),
        None
    );
    assert_eq!(
        test_run_redis_url(os("1"), os("redis://127.0.0.1:6379/5")),
        Some("redis://127.0.0.1:6379/5".to_string())
    );
    for none in [None, os("")] {
        assert_eq!(
            test_run_redis_url(os("1"), none),
            Some(UNREACHABLE_BUS.to_string())
        );
    }
    assert!(!UNREACHABLE_BUS.contains("6379"));
}

// @spec DESK-PROC-022, DESK-PROC-023
#[test]
fn app_root_names_the_checkout_root_outside_a_test_run_and_is_refused_when_it_is_no_directory() {
    use cohost_dashboard::locations::given_with_app_root;
    let dir = std::env::temp_dir().join(format!("cohost-app-root-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Named, existing, outside a test run: the root stands and nothing else is named, so every location derives from it.
    let got = given_with_app_root(Given::default(), None, Some(dir.clone().into())).unwrap();
    assert_eq!(
        got.root.as_deref(),
        Some(std::fs::canonicalize(&dir).unwrap().as_path())
    );
    // A relative value is read once, into its canonical form, so nothing resolved later depends on the working directory.
    let relative = given_with_app_root(Given::default(), None, os(".")).unwrap();
    assert_eq!(
        relative.root,
        Some(std::fs::canonicalize(".").unwrap()),
        "absolute"
    );
    assert!(
        got.data_dir.is_none()
            && got.key_file.is_none()
            && got.ui_dir.is_none()
            && got.docs_dir.is_none()
    );
    let t = std::env::temp_dir();
    let located = resolve_locations(got, false, &t, &Surroundings::of_process()).unwrap();
    let dir = std::fs::canonicalize(&dir).unwrap();
    assert_eq!(located.seed_dir, dir.join("config"));
    let around = Surroundings::of_process();
    let home =
        cohost_config::paths::home_dir_of(around.home_env.as_deref(), || around.home.clone());
    assert_eq!(
        located.data_dir,
        cohost_config::paths::data_dir_in(
            false,
            None,
            around.xdg_data_home.as_deref(),
            home.as_deref(),
            Path::new("/")
        )
        .unwrap(),
        "the per-user data folder, never one under the checkout"
    );
    assert_eq!(located.ui_dir, dir.join("services/dashboard/dist-ui"));
    assert_eq!(located.docs_dir, dir.join("docs/.vitepress/dist"));
    // Unset or empty: ignored.
    for v in [None, os("")] {
        assert_eq!(
            given_with_app_root(Given::default(), None, v).unwrap(),
            Given::default()
        );
    }
    // A test run ignores it, even a bad one.
    assert_eq!(
        given_with_app_root(Given::default(), os("1"), os("/no/such/cohost-dir")).unwrap(),
        Given::default()
    );
    // Not an existing directory (missing, or a file): refused, naming the variable and the value.
    let file = dir.join("a-file");
    std::fs::write(&file, "x").unwrap();
    for bad in [PathBuf::from("/no/such/cohost-dir"), file] {
        let e = given_with_app_root(Given::default(), None, Some(bad.clone().into())).unwrap_err();
        assert!(
            e.contains("COHOST_APP_ROOT") && e.contains(&bad.display().to_string()),
            "{e}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// @spec DESK-PROC-024
#[test]
fn with_no_app_root_the_app_names_no_checkout_and_the_start_uses_the_installed_layout() {
    use cohost_dashboard::locations::given_with_app_root;
    let (_dir, exe, resources) = installed_app();
    let around = Surroundings {
        home_env: Some("/home/owner".into()),
        exe: Some(exe),
        ..Surroundings::default()
    };
    for unset in [None, os("")] {
        let given = given_with_app_root(Given::default(), None, unset).unwrap();
        assert_eq!(given.root, None);
        let got = resolve_locations(given, false, Path::new("/tmp"), &around).unwrap();
        assert!(
            matches!(&got.layout, Layout::Installed { resources: r, .. } if *r == resources),
            "{:?}",
            got.layout
        );
    }
}
