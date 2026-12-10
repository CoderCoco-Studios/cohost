//! The repository-level rules that keep a test off the developer's own Docker, settings store and master key (DSRV-LOC-007,
//! DSRV-LOC-010): read from the crate's own sources, so a line added later that breaks one fails here.
use std::path::{Path, PathBuf};

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_under(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

fn sources(sub: &str) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    files_under(&Path::new(env!("CARGO_MANIFEST_DIR")).join(sub), &mut found);
    found.sort();
    found
        .into_iter()
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            (p, text)
        })
        .collect()
}

/// The needles are built from parts so that this file never contains them.
fn needle_executor() -> String {
    ["Process", "Exec"].concat()
}

fn needle_arm() -> String {
    ["arm_process_defaults", "_binary_main_only"].concat()
}

fn needle_process_stack() -> String {
    ["StackConfig::", "process"].concat()
}

// @spec DSRV-LOC-010
#[test]
fn no_test_names_the_real_process_executor() {
    let needle = needle_executor();
    for (p, text) in sources("tests") {
        assert!(
            !text.contains(&needle),
            "{} names the real executor; a test uses a scripted one",
            p.display()
        );
    }
}

/// The path of `p` relative to the crate's directory, with `/` between its parts.
fn relative(p: &Path) -> String {
    p.strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .unwrap()
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

// @spec DSRV-LOC-007, DSRV-LOC-010
#[test]
fn only_the_binarys_main_and_the_locations_module_name_the_function_that_arms_the_process() {
    let needle = needle_arm();
    // Every other place the crate builds a program or a test from: none exists, so nothing there can name the function.
    for dir in ["examples", "benches"] {
        assert!(
            !Path::new(env!("CARGO_MANIFEST_DIR")).join(dir).exists(),
            "the crate has a `{dir}` directory, which this rule does not scan: scan it and allow nothing there"
        );
    }
    assert!(
        !Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("build.rs")
            .exists(),
        "the crate has a build script, which this rule does not scan"
    );
    for sub in ["src", "tests"] {
        for (p, text) in sources(sub) {
            let rel = relative(&p);
            let allowed = matches!(rel.as_str(), "src/main.rs" | "src/locations.rs");
            assert!(
                allowed || !text.contains(&needle),
                "{rel} names the function that arms the process; only src/main.rs may call it and src/locations.rs define it"
            );
        }
    }
    let src = sources("src");
    let definition = format!("fn {needle}");
    let defined: Vec<String> = src
        .iter()
        .filter(|(_, text)| text.contains(&definition))
        .map(|(p, _)| relative(p))
        .collect();
    assert_eq!(
        defined,
        ["src/locations.rs"],
        "exactly one definition of the arming function, in src/locations.rs"
    );
    assert_eq!(
        src.iter()
            .map(|(_, text)| text.matches(&definition).count())
            .sum::<usize>(),
        1
    );
    let main = src
        .iter()
        .find(|(p, _)| relative(p) == "src/main.rs")
        .unwrap();
    assert_eq!(
        main.1.matches(&needle).count(),
        1,
        "main calls it exactly once"
    );
}

// @spec DSRV-LOC-007
#[test]
fn the_crate_has_no_doctests_because_a_doctest_binary_is_a_test_process_in_a_layout_no_path_rule_recognises()
 {
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let lib = manifest
        .split("\n[")
        .find(|section| section.starts_with("lib]"))
        .expect("a [lib] section");
    let lib = lib.split("\n[").next().unwrap();
    assert!(
        lib.lines()
            .any(|l| l.trim().replace(' ', "") == "doctest=false"),
        "[lib] must set `doctest = false`: {lib}"
    );
}

/// The name of the function whose body holds byte `at` of `text`.
fn enclosing_fn(text: &str, at: usize) -> Option<String> {
    let before = &text[..at];
    let start = before.rfind("fn ")?;
    let rest = &before[start + 3..];
    Some(
        rest.chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect(),
    )
}

// @spec DSRV-LOC-010
#[test]
fn the_stack_the_binary_names_appears_in_tests_only_inside_the_tests_of_its_refusal() {
    let needle = needle_process_stack();
    let named = [
        "the_stack_the_binary_names_is_refused_in_a_process_that_is_not_armed_and_the_start_ends_with_nothing_bound",
        "recovery_mode_builds_its_stop_from_the_named_stack_whose_refusals_apply_and_with_none_the_stop_fails",
        "a_start_that_fails_after_the_store_opened_is_logged_through_the_server_log_and_ends_with_status_1",
    ];
    for (p, text) in sources("tests") {
        for (at, _) in text.match_indices(&needle) {
            let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
            if text[line_start..at].trim_start().starts_with("//") {
                continue;
            }
            let f = enclosing_fn(&text, at).unwrap_or_default();
            assert!(
                named.contains(&f.as_str()),
                "{} names the real stack in `{f}`, which is not one of the tests of its refusal",
                p.display()
            );
        }
    }
}

/// Every read of the process environment in `src`, as `(file, what is asked)`: the literal name, the identifier a closure is given the
/// name through, or `*` for the whole environment.
fn environment_reads() -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (p, text) in sources("src") {
        let file = relative(&p);
        for call in ["env::var_os(", "env::vars_os(", "env::var(", "env::vars("] {
            for (at, _) in text.match_indices(call) {
                let rest = &text[at + call.len()..];
                let arg = rest[..rest.find(')').unwrap()].trim();
                let what = if arg.is_empty() {
                    "*".to_string()
                } else {
                    arg.trim_matches('"').to_string()
                };
                found.push((file.clone(), what));
            }
        }
    }
    found.sort();
    found
}

// @spec DASH-SRV-HTTP-009, DASH-HOST-001
#[test]
fn the_crate_reads_no_environment_variable_but_those_of_the_allow_list_and_never_a_port() {
    // Every read of the process environment in `src` and why it is made. The ports come from the settings store alone: no `PORT`,
    // `DASHBOARD_PORT` or `DASHBOARD_LAN_PORT` is read, and neither is `DASHBOARD_HOST` (the bind address is the `--host` flag).
    let allowed: [(&str, &str, &str); 20] = [
        ("src/bus.rs", "REDIS_URL", "the bus's address"),
        (
            "src/heartbeat.rs",
            "HOSTNAME",
            "the host name a heartbeat reports",
        ),
        (
            "src/locations.rs",
            "HOME",
            "the home directory, the default location of the key file",
        ),
        (
            "src/logging/mod.rs",
            "NO_COLOR",
            "whether the terminal log is coloured",
        ),
        (
            "src/main.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run (the locations it may use)",
        ),
        (
            "src/main.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run (the bus it names)",
        ),
        (
            "src/main.rs",
            "COHOST_TEST_ROOT",
            "the workspace root a test run is told",
        ),
        (
            "src/main.rs",
            "REDIS_URL",
            "the bus's address, given to the start",
        ),
        (
            "src/opener.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run (no opener is started)",
        ),
        (
            "src/opener.rs",
            "PATH",
            "where the browser opener programs are looked for",
        ),
        (
            "src/opener.rs",
            "PATH",
            "where the browser opener programs are looked for",
        ),
        (
            "src/server.rs",
            "*",
            "the environment the control plane's stack is given, and the CONTROL_TOKEN refusal reads",
        ),
        (
            "src/server.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run",
        ),
        (
            "src/stack.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run",
        ),
        (
            "src/start.rs",
            "*",
            "the environment the CONTROL_TOKEN refusal reads",
        ),
        (
            "src/start.rs",
            "*",
            "the environment the recovery mode's stack is given",
        ),
        (
            "src/start.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run",
        ),
        (
            "src/urls.rs",
            "name",
            "a service URL variable the caller names (VOICE_URL, TTS_URL, OLLAMA_URL and their port forms), for the service URLs",
        ),
        ("src/urls.rs", "name", "the same, for the voice URL"),
        (
            "src/urls.rs",
            "name",
            "the same, for the warning about an unusable one",
        ),
    ];
    let mut expected: Vec<(String, String)> = allowed
        .iter()
        .map(|(f, n, _)| (f.to_string(), n.to_string()))
        .collect();
    expected.sort();
    assert_eq!(
        environment_reads(),
        expected,
        "a read of the environment was added or removed: add it to the allow-list with its purpose, or remove it"
    );
    for (_, name, _) in allowed {
        assert!(
            ![
                "PORT",
                "DASHBOARD_PORT",
                "DASHBOARD_LAN_PORT",
                "DASHBOARD_HOST"
            ]
            .contains(&name),
            "{name} is not read"
        );
    }
    for (p, text) in sources("src") {
        for banned in [
            "\"DASHBOARD_PORT\"",
            "\"DASHBOARD_LAN_PORT\"",
            "\"DASHBOARD_HOST\"",
            "\"PORT\"",
        ] {
            assert!(!text.contains(banned), "{} names {banned}", p.display());
        }
    }
}
