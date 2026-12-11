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
            ["StackConfig::", "process"].concat(),
        ],
        "reaches the Compose stack",
    );
}

// @spec DESK-LAY-006
#[test]
fn library_code_names_no_arm_and_no_windowing_crate() {
    none_of(
        &[["arm_process_defaults", "_binary_main_only"].concat()],
        "names the arm",
    );
    none_of_in(
        &[["ta", "uri"].concat(), ["webk", "it"].concat()],
        "names a windowing toolkit outside the adapter module",
        |p| !is_adapter(p),
    );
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
