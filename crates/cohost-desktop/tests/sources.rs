//! What the library's sources may not contain (DESK-PROC-002, DESK-HEAD-002, DESK-LAY-006, and the safety design of the arm): read from the crate's
//! own sources so that a line added later that breaks one fails here. The needles are built from parts so that this file never contains them.
use std::path::{Path, PathBuf};

fn sources() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let t = std::fs::read_to_string(&p).unwrap();
            (p, t)
        })
        .collect()
}

/// The one module that may name the windowing toolkit: the adapter behind the cargo feature, `src/tauri_window.rs` (or a directory of that
/// name). Every other module of the library reaches the window through the trait alone (DESK-LAY-004, DESK-LAY-006).
fn is_adapter(p: &Path) -> bool {
    let name = ["tauri", "_window"].concat();
    let file = format!("{name}.rs");
    p.components().any(|c| {
        let part = c.as_os_str().to_string_lossy();
        part == name.as_str() || part == file.as_str()
    })
}

/// Whether `text` holds `number` as a whole number: a run of digits that is exactly it, so `30000` and `43000` do not name it.
fn names_number(text: &str, number: &str) -> bool {
    text.split(|c: char| !c.is_ascii_digit())
        .any(|run| run == number)
}

/// Whether the arguments of a call (the text from its opening parenthesis) name a literal port other than 0: the last tuple element, or
/// the digits after the last colon of a string literal.
fn fixed_port(call: &str) -> bool {
    let literal = |digits: &str| {
        let n: String = digits.chars().take_while(char::is_ascii_digit).collect();
        !n.is_empty() && n.chars().any(|c| c != '0')
    };
    let last = call.rsplit(',').next().unwrap_or("").trim();
    if literal(last) {
        return true;
    }
    call.rsplit_once(':')
        .is_some_and(|(before, after)| before.contains('"') && literal(after))
}

/// Whether `p` is the binary target's one source file, `src/main.rs` of this crate.
fn is_binary_main(p: &Path) -> bool {
    p == Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("main.rs")
}

fn none_of(needles: &[String], what: &str) {
    none_of_in(needles, what, |_| true);
}

fn none_of_in(needles: &[String], what: &str, scanned: impl Fn(&Path) -> bool) {
    for (p, text) in sources().into_iter().filter(|(p, _)| scanned(p)) {
        for n in needles {
            assert!(!text.contains(n.as_str()), "{} {what}: {n}", p.display());
        }
    }
}

// @spec DESK-HEAD-002, DESK-LAY-004
#[test]
fn library_code_reads_no_environment_variable() {
    none_of(
        &[
            ["std::", "env"].concat(),
            ["env::", "var"].concat(),
            ["DIS", "PLAY"].concat(),
            ["WAYLAND", "_DISPLAY"].concat(),
            ["option_", "env!"].concat(),
        ],
        "reads the environment",
    );
}

// @spec DESK-PROC-002
#[test]
fn library_code_starts_no_process() {
    none_of(
        &[
            ["std::", "process::Command"].concat(),
            ["tokio::", "process"].concat(),
            ["Command::", "new"].concat(),
            ["node", "js"].concat(),
        ],
        "starts a process",
    );
}

// @spec DESK-PROC-005
#[test]
fn library_code_names_no_compose_command() {
    none_of(
        &[
            ["docker", " compose"].concat(),
            ["docker-", "compose"].concat(),
            ["Process", "Exec"].concat(),
        ],
        "reaches the Compose stack",
    );
    // The real stack is named in one place: `main` of the binary target, which hands the library the factory the dashboard crate builds it
    // with (the old standalone binary's `main` did the same). Every library module is held to the same rule as before.
    none_of_in(
        &[["StackConfig::", "process"].concat()],
        "names the real stack outside the binary's main",
        |p| !is_binary_main(p),
    );
}

// @spec DESK-LAY-006
#[test]
fn library_code_names_no_arm_and_no_windowing_crate() {
    // The one call is in `fn main` of the binary target, `src/main.rs` (DSRV-LOC-021); no library module names the arm.
    none_of_in(
        &[["arm_process_defaults", "_binary_main_only"].concat()],
        "names the arm",
        |p| !is_binary_main(p),
    );
    // The adapter module is the one place that names the toolkit. `lib.rs` must declare that module and re-export its one entry point, so
    // those two lines, exactly, are the only other text that may hold the module's name (the toolkit's own crate names stay out of it).
    let declaration = |p: &Path, line: &str| {
        p.ends_with("src/lib.rs")
            && [
                format!("pub mod {};", ["tauri", "_window"].concat()),
                format!(
                    "pub use {}::run_with_window_layer;",
                    ["tauri", "_window"].concat()
                ),
            ]
            .contains(&line.trim().to_string())
    };
    for (p, text) in sources().into_iter().filter(|(p, _)| !is_adapter(p)) {
        let text: String = text
            .lines()
            .filter(|l| !declaration(&p, l))
            .collect::<Vec<_>>()
            .join("\n");
        for needle in [["ta", "uri"].concat(), ["webk", "it"].concat()] {
            assert!(
                !text.contains(&needle),
                "{} names a windowing toolkit outside the adapter module: {needle}",
                p.display()
            );
        }
    }
}

/// Every test file of this crate.
fn test_files() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests"),
        &mut files,
    );
    files
        .into_iter()
        .map(|p| {
            let t = std::fs::read_to_string(&p).unwrap();
            (p, t)
        })
        .collect()
}

// @spec DESK-PROC-019
#[test]
fn no_test_names_a_default_port_or_connects_to_a_fixed_port() {
    let default_port = ["30", "00"].concat();
    let default_fn = ["schema_default", "_port"].concat();
    let calls = [
        ["TcpStream::", "connect("].concat(),
        ["TcpListener::", "bind("].concat(),
    ];
    for (p, text) in test_files() {
        assert!(
            !names_number(&text, &default_port),
            "{} names the default port; a test names a port nothing holds",
            p.display()
        );
        let run_test = p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("run_"));
        assert!(
            !(run_test && text.contains(&default_fn)),
            "{} reads the schema's default port; a run test passes `Deps::default_port` a free port",
            p.display()
        );
        for call in &calls {
            for (at, _) in text.match_indices(call.as_str()) {
                let args: String = text[at + call.len() - 1..]
                    .chars()
                    .take_while(|c| *c != ')' && *c != ';')
                    .collect();
                assert!(
                    !fixed_port(&args),
                    "{} uses a fixed port: {call}{args}",
                    p.display()
                );
            }
        }
    }
}

// @spec DESK-LAY-006
#[test]
fn only_a_module_file_or_a_directory_of_exactly_the_adapters_name_is_the_adapter() {
    let name = ["tauri", "_window"].concat();
    for yes in [
        format!("src/{name}.rs"),
        format!("src/{name}/mod.rs"),
        format!("src/{name}/deep/x.rs"),
    ] {
        assert!(is_adapter(Path::new(&yes)), "{yes}");
    }
    for no in [
        format!("src/{name}_helpers/x.rs"),
        format!("src/{name}s.rs"),
        format!("src/{name}_extra.rs"),
        format!("src/not_{name}.rs"),
        "src/run.rs".to_string(),
    ] {
        assert!(!is_adapter(Path::new(&no)), "{no}");
    }
}

// @spec DESK-PROC-019
#[test]
fn the_port_scan_matches_the_default_port_as_a_whole_number_only() {
    let port = ["30", "00"].concat();
    assert!(names_number(&format!("let p = {port};"), &port));
    assert!(names_number(&format!("(\"127.0.0.1\", {port})"), &port));
    assert!(names_number(&format!("\"127.0.0.1:{port}\""), &port));
    assert!(!names_number(&format!("{port}0"), &port));
    assert!(!names_number(&format!("4{port}"), &port));
    assert!(!names_number(&format!("0x1{port}f"), &port));
    assert!(!names_number("43000 and 30001", &port));
}

// @spec DESK-PROC-019
#[test]
fn a_call_with_a_literal_port_that_is_not_zero_is_a_fixed_port() {
    assert!(fixed_port("(\"127.0.0.1\", 4100"));
    assert!(fixed_port("((Ipv4Addr::LOCALHOST, 8080"));
    assert!(fixed_port("(\"127.0.0.1:4100\""));
    assert!(!fixed_port("((Ipv4Addr::LOCALHOST, 0"));
    assert!(!fixed_port("(\"127.0.0.1:0\""));
    assert!(!fixed_port("((\"127.0.0.1\", port"));
    assert!(!fixed_port("(\"127.0.0.1\", rig.port"));
}

/// The text of the `[[bin]]` tables and the `[package]` keys of `Cargo.toml`, as lines.
fn manifest_lines() -> Vec<String> {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
        .unwrap()
        .lines()
        .map(|l| l.trim().replace(' ', ""))
        .collect()
}

// @spec DSRV-LOC-022, DESK-LAY-001
#[test]
fn the_binary_target_is_one_file_main_rs_named_cohost_and_nothing_else_builds_a_program() {
    let lines = manifest_lines();
    assert_eq!(
        lines.iter().filter(|l| *l == "[[bin]]").count(),
        1,
        "exactly one binary target"
    );
    assert!(lines.contains(&"name=\"cohost\"".to_string()));
    assert!(lines.contains(&"path=\"src/main.rs\"".to_string()));
    assert!(
        lines.contains(&"autobins=false".to_string()),
        "`autobins = false`: a file under src/bin is never a second program"
    );
    for dir in ["src/bin", "examples", "benches"] {
        assert!(
            !Path::new(env!("CARGO_MANIFEST_DIR")).join(dir).exists(),
            "{dir} would build another program or test"
        );
    }
    assert!(
        !Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("build.rs")
            .exists(),
        "a build script is a program no rule here scans"
    );
}

// @spec DSRV-LOC-022
#[test]
fn the_binary_target_holds_no_test_and_no_module_so_no_test_can_call_main() {
    let main = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"))
        .expect("src/main.rs");
    for needle in [
        ["#[", "test]"].concat(),
        ["cfg(", "test)"].concat(),
        ["#[tokio::", "test"].concat(),
        ["mod ", ""].concat(),
        ["#[", "path"].concat(),
        ["include", "!"].concat(),
    ] {
        assert!(
            !main.contains(&needle),
            "src/main.rs holds `{needle}`: the binary target has no test and no module"
        );
    }
    // No attribute at all: nothing in the file can turn it into a test, a module path or a conditionally compiled item.
    assert!(
        !main.contains(&["#", "["].concat()) && !main.contains(&["#", "!["].concat()),
        "src/main.rs holds an attribute"
    );
    // The other files of src are the library's: lib.rs names them, main.rs names none.
    assert!(
        main.contains("cohost_desktop::"),
        "main.rs reaches the app through the library"
    );
}

// @spec DSRV-LOC-007, DSRV-LOC-010, DSRV-LOC-021
#[test]
fn the_binary_main_calls_the_arm_once_and_no_other_source_of_this_crate_names_it() {
    let needle = ["arm_process_defaults", "_binary_main_only"].concat();
    let main = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"))
        .expect("src/main.rs");
    assert_eq!(main.matches(&needle).count(), 1, "one call, in main");
    assert_eq!(
        main.matches(&["StackConfig::", "process"].concat()).count(),
        1,
        "main names the real stack once"
    );
    let at = main.find(&needle).unwrap();
    let before = &main[..at];
    assert!(
        before.rfind("fn main(").is_some(),
        "the call is after `fn main`"
    );
    for (p, text) in test_files() {
        assert!(
            !text.contains(&needle),
            "{} names the arm: no test of this crate calls it",
            p.display()
        );
    }
}

// @spec DSRV-LOC-011
#[test]
fn every_test_binary_of_this_crate_asserts_that_its_process_is_not_armed() {
    let armed = ["locations::", "armed()"].concat();
    let mut seen = 0;
    for (p, text) in test_files() {
        // A test binary is a file directly under tests/; the files of its subdirectories are modules of one.
        if p.parent() != Some(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")) {
            continue;
        }
        seen += 1;
        assert!(
            text.contains(&armed) || text.contains("mod common;"),
            "{} asserts nothing about the arm: add a test that its process is not armed, or include the shared fixtures, which hold one",
            p.display()
        );
    }
    assert!(seen > 10, "the test binaries were found: {seen}");
    let common =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/mod.rs"))
            .unwrap();
    assert!(
        common.contains(&format!("assert!(!cohost_dashboard::{armed})")),
        "the shared fixtures hold the canary"
    );
}

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}

// @spec DSRV-LOC-022
#[test]
fn the_manifest_names_exactly_the_expected_tables() {
    let headers: Vec<String> = manifest_lines()
        .into_iter()
        .filter(|l| l.starts_with('['))
        .collect();
    assert_eq!(
        headers,
        [
            "[package]",
            "[[bin]]",
            "[lib]",
            "[dependencies]",
            "[dev-dependencies]",
            "[features]"
        ],
        "no [[test]], [[example]], [[bench]] or second [[bin]]"
    );
}

/// Every `.rs` file under `crates/` of the repository.
fn crates_files() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
        &mut files,
    );
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let t = std::fs::read_to_string(&p).unwrap();
            (p, t)
        })
        .collect()
}

// @spec DSRV-LOC-010
#[test]
fn the_binary_is_started_only_through_one_helper_of_the_desktop_tests_that_builds_a_test_environment()
 {
    // The app's own executable (the audio helper's has another name and is not armed by anything).
    let needle = ["CARGO_BIN_EXE_", "cohost\""].concat();
    let mut found = Vec::new();
    for (p, text) in crates_files() {
        for (at, _) in text.match_indices(&needle) {
            found.push((
                p.clone(),
                text[..at].rfind("\nfn ").map(|i| i + 1),
                text.clone(),
                at,
            ));
        }
    }
    assert_eq!(
        found.len(),
        1,
        "named in exactly one place: {}",
        found.len()
    );
    let (p, start, text, at) = &found[0];
    assert!(
        p.ends_with("cohost-desktop/tests/binary.rs"),
        "{}",
        p.display()
    );
    let body = &text[start.expect("inside a function")..];
    let end = body[1..].find("\n}\n").map_or(body.len(), |i| i + 1);
    let body = &body[..end];
    assert!(
        body.contains(&["CARGO_BIN_EXE_", "cohost\""].concat()),
        "{at}"
    );
    assert!(
        body.contains("env_clear()"),
        "the helper clears the environment"
    );
    assert!(
        body.contains(&[".env(\"COHOST_", "TEST_ENV\""].concat()),
        "the helper sets the test environment"
    );
}
