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

/// Every Rust source file under `crates/` of the repository, as `(path relative to crates/, text)`: the library sources, the tests, the
/// build scripts, the examples, the benches and every binary of every crate.
fn crates_sources() -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    files_under(&crates, &mut found);
    found.sort();
    found
        .into_iter()
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let rel = p
                .strip_prefix(&crates)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            (rel, text)
        })
        .collect()
}

/// The text of the body of `fn main` in `text`: from its opening brace to the brace that closes it, or `None` when it has none.
fn main_body(text: &str) -> Option<&str> {
    let at = text.find("fn main(")?;
    let open = at + text[at..].find('{')?;
    let mut depth = 0usize;
    for (i, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[open..open + i + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

// @spec DSRV-LOC-007, DSRV-LOC-010, DSRV-LOC-021
#[test]
fn the_function_that_arms_the_process_is_named_in_exactly_two_places_its_definition_and_one_call_in_main_of_the_apps_binary()
 {
    let needle = needle_arm();
    let sources = crates_sources();
    // Every place a program or a test of any crate is built from is among the files read.
    assert!(
        sources.len() > 100,
        "the scan reads every Rust file under crates/: {}",
        sources.len()
    );
    let named: Vec<(&str, usize)> = sources
        .iter()
        .map(|(rel, text)| (rel.as_str(), text.matches(&needle).count()))
        .filter(|(_, n)| *n > 0)
        .collect();
    assert_eq!(
        named,
        [
            ("cohost-dashboard/src/locations.rs", 1),
            ("cohost-desktop/src/main.rs", 1)
        ],
        "the name appears in exactly two places: its definition in the dashboard crate's locations.rs and one call in main of the desktop crate's main.rs"
    );
    let text_of = |rel: &str| &sources.iter().find(|(r, _)| r == rel).unwrap().1;
    assert!(
        text_of("cohost-dashboard/src/locations.rs").contains(&format!("pub fn {needle}")),
        "the one mention in locations.rs is the definition"
    );
    let main = text_of("cohost-desktop/src/main.rs");
    let body = main_body(main).expect("main.rs has a `fn main`");
    assert_eq!(
        body.matches(&needle).count(),
        1,
        "the one mention in main.rs is a call inside `fn main`"
    );
    assert!(
        body.contains(&format!("{needle}()")),
        "the mention is a call"
    );
    // The arm is the first act after the arguments are collected: before the arguments are parsed (`run`), before a location is read and
    // before the runtime or the real dependencies are built (DSRV-LOC-007).
    let at = |what: &str| {
        body.find(what)
            .unwrap_or_else(|| panic!("main does not hold `{what}`"))
    };
    let arm = at(&needle);
    assert!(
        at("process_args()") < arm,
        "the arguments are collected first"
    );
    for later in ["runtime::Builder", "run(", "given_from_process_env", "Deps"] {
        assert!(arm < at(later), "the arm comes before `{later}`");
    }
}

// @spec DSRV-ORD-001
#[test]
fn no_program_but_the_apps_binary_calls_the_libraries_entry_point_and_the_binary_does_so_through_run()
 {
    let entry = ["start_", "dashboard("].concat();
    let library_entry = ["cohost_dashboard::", "start("].concat();
    let mut callers = Vec::new();
    for (rel, text) in crates_sources() {
        // A test harness (any file of a `tests` directory) may start a server; the dashboard crate's own sources define it.
        let in_tests = rel.split('/').any(|part| part == "tests");
        if in_tests || rel.starts_with("cohost-dashboard/") {
            continue;
        }
        if text.contains(&entry) || text.contains(&library_entry) {
            callers.push(rel);
        }
    }
    assert_eq!(
        callers,
        ["cohost-desktop/src/run.rs"],
        "the one caller outside a test harness is the app's `run`"
    );
    let main = crates_sources()
        .into_iter()
        .find(|(rel, _)| rel == "cohost-desktop/src/main.rs")
        .unwrap()
        .1;
    assert!(
        main.contains("run(\n") || main.contains("run(&args"),
        "the app's main starts the server through run"
    );
}

// @spec DSRV-LOC-021
#[test]
fn the_scan_of_the_arming_functions_name_finds_a_call_only_inside_main() {
    let needle = needle_arm();
    let inside = format!(
        "fn helper() {{}}\nfn main() {{ if x {{ y(); }}\n    {needle}();\n}}\nfn after() {{ {needle}(); }}"
    );
    let body = main_body(&inside).unwrap();
    assert_eq!(body.matches(&needle).count(), 1);
    assert!(!body.contains("after"));
    assert!(main_body("fn other() {}").is_none());
}

// @spec DSRV-LOC-011
#[test]
fn the_shared_fixtures_and_the_location_tests_assert_that_their_process_is_not_armed() {
    let armed = ["locations::", "armed()"].concat();
    for file in ["tests/common/mod.rs", "tests/locations.rs"] {
        let text =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        assert!(
            text.contains(&format!("!cohost_dashboard::{armed}")) || text.contains("!armed()"),
            "{file} holds no assertion that its process is not armed"
        );
    }
    // Every test binary that includes the shared fixtures therefore has the canary.
    let mut including = 0;
    for (p, text) in sources("tests") {
        if p.parent() == Some(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests"))
            && text.contains("mod common;")
        {
            including += 1;
        }
    }
    assert!(including > 10, "{including}");
}

// @spec DSRV-LAY-001
#[test]
fn the_crate_is_a_library_that_defines_no_binary_and_the_workspace_has_one_program_that_starts_the_server()
 {
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let lines: Vec<String> = manifest
        .lines()
        .map(|l| l.trim().replace(' ', ""))
        .collect();
    assert!(
        !lines.iter().any(|l| l == "[[bin]]"),
        "the crate defines no binary"
    );
    assert!(
        lines.contains(&"autobins=false".to_string()),
        "no file is discovered as a binary"
    );
    for gone in ["src/main.rs", "src/bin", "examples", "benches", "build.rs"] {
        assert!(
            !Path::new(env!("CARGO_MANIFEST_DIR")).join(gone).exists(),
            "{gone}"
        );
    }
    // Each dependency of the crate on a workspace crate, counting development and build dependencies.
    let mut workspace: Vec<&str> = manifest
        .lines()
        .filter(|l| l.contains("path = \"../"))
        .filter_map(|l| l.split('=').next())
        .map(str::trim)
        .collect();
    workspace.sort_unstable();
    assert_eq!(
        workspace,
        [
            "cohost-bus",
            "cohost-config",
            "cohost-control",
            "cohost-store"
        ]
    );
    for gone in ["napi", "tauri", "wry", "tao"] {
        assert!(
            !manifest.lines().any(|l| l.trim_start().starts_with(gone)),
            "{gone} is not a dependency of the crate"
        );
    }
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
    // `DASHBOARD_PORT` or `DASHBOARD_LAN_PORT` is read, and neither is `DASHBOARD_HOST` (the bind address is the app's `--host` argument).
    let allowed: [(&str, &str, &str); 26] = [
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
            "src/locations.rs",
            "HOME",
            "the home directory, the per-user data folder's default (config CFG-DIR-007)",
        ),
        (
            "src/locations.rs",
            "XDG_DATA_HOME",
            "the per-user data folder (config CFG-DIR-007)",
        ),
        (
            "src/locations.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run (the locations the app's main names)",
        ),
        (
            "src/locations.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run (the bus the app's main names)",
        ),
        (
            "src/locations.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run (the app's main, before it names the checkout root)",
        ),
        (
            "src/locations.rs",
            "COHOST_APP_ROOT",
            "the checkout root the app is told outside a test run (DESK-PROC-022)",
        ),
        (
            "src/locations.rs",
            "COHOST_TEST_ROOT",
            "the checkout root a test run is told",
        ),
        (
            "src/locations.rs",
            "REDIS_URL",
            "the bus's address, given to the start in a test run",
        ),
        (
            "src/locations.rs",
            "COHOST_TEST_ENV",
            "whether this is a test run, for the desktop audio helper's program",
        ),
        (
            "src/locations.rs",
            "COHOST_TEST_ROOT",
            "the checkout root a test run is told, under which its desktop audio helper's program is",
        ),
        (
            "src/helpers.rs",
            "COHOST_TEST_ENV",
            "whether the real runner of host helpers is built for a test run",
        ),
        (
            "src/programs.rs",
            "*",
            "the process environment the host environment is made from, for the stack and the browser opener (DSRV-PROC-016)",
        ),
        (
            "src/programs.rs",
            "APPDIR",
            "the folder an AppImage unpacked itself to, beside which earlier builds' folders are removed (DESK-PROC-025)",
        ),
        (
            "src/programs.rs",
            "PATH",
            "where the browser opener programs are looked for",
        ),
        (
            "src/logging/mod.rs",
            "NO_COLOR",
            "whether the terminal log is coloured",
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
            "COHOST_TEST_ENV",
            "whether this is a test run",
        ),
        (
            "src/programs.rs",
            "name",
            "WSL_DISTRO_NAME, GALLIUM_DRIVER and GDK_BACKEND, for the graphics defaults inside WSL (DESK-PROC-026)",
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

/// The repository's root, two levels above the crate.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The text of the `[<table>]` table of `mise.toml`, up to the next table.
fn mise_table(table: &str) -> String {
    let text = std::fs::read_to_string(repo_root().join("mise.toml")).unwrap();
    let header = format!("[{table}]");
    let start = text
        .lines()
        .position(|l| l.trim_end() == header)
        .unwrap_or_else(|| panic!("mise.toml has no {header} table"));
    text.lines()
        .skip(start + 1)
        .take_while(|l| !l.starts_with('['))
        .collect::<Vec<_>>()
        .join("\n")
}

// @spec DSRV-CUT-001
#[test]
fn the_dashboard_package_holds_no_server_source_and_no_task_asks_a_running_server_for_a_link() {
    let src = repo_root().join("services/dashboard/src");
    let found: Vec<String> = std::fs::read_dir(&src)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert!(found.is_empty(), "services/dashboard/src holds {found:?}");
    let mise = std::fs::read_to_string(repo_root().join("mise.toml")).unwrap();
    assert!(
        !mise.contains("dashboard:unlock"),
        "mise.toml defines no dashboard:unlock task"
    );
}

// @spec DSRV-CUT-001, DSRV-CUT-002
#[test]
fn mise_run_app_is_the_one_task_that_starts_the_server_and_no_dashboard_task_remains() {
    let mise = std::fs::read_to_string(repo_root().join("mise.toml")).unwrap();
    assert!(
        !mise.lines().any(|l| l.trim_end() == "[tasks.dashboard]"),
        "the dashboard task is removed: the app is started with `mise run app`"
    );
    let task = mise_table("tasks.app");
    assert!(
        task.contains("exec build/app/cohost.AppImage"),
        "starts the app's AppImage: {task}"
    );
    assert!(
        task.contains("\"mise run build:ui\""),
        "the page is built first: {task}"
    );
    for entry in task
        .lines()
        .filter(|l| l.trim_start().starts_with(['"', '\'']))
    {
        for gone in ["node ", "tsc ", "tsx "] {
            assert!(
                !entry.contains(gone),
                "an entry of the task runs `{gone}`: {entry}"
            );
        }
    }
}

// @spec DSRV-CUT-001
#[test]
fn the_dashboard_package_keeps_none_of_the_servers_dependencies() {
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(repo_root().join("services/dashboard/package.json")).unwrap(),
    )
    .unwrap();
    for gone in [
        "ws",
        "@xterm/headless",
        "@xterm/addon-serialize",
        "@cohost/control",
    ] {
        assert!(
            manifest["dependencies"].get(gone).is_none(),
            "{gone} is not a runtime dependency of the dashboard package"
        );
    }
    assert!(
        manifest["devDependencies"].get("@cohost/control").is_none(),
        "the package's tests read the generated manifest, not @cohost/control"
    );
    assert!(manifest.get("main").is_none(), "no entry point is named");
}

// @spec DSRV-CUT-002
#[test]
fn no_task_selects_a_node_dashboard_and_the_conformance_suite_takes_no_server_kind() {
    let mise = std::fs::read_to_string(repo_root().join("mise.toml")).unwrap();
    for gone in [
        "services/dashboard/dist/index.js",
        "--only <kind>",
        "usage_only",
    ] {
        assert!(!mise.contains(gone), "mise.toml still names {gone}");
    }
    let daemon =
        std::fs::read_to_string(repo_root().join("services/dashboard/test/conformance/daemon.ts"))
            .unwrap();
    assert!(
        !daemon.contains("NODE_ENTRY") && !daemon.contains("COHOST_CONFORMANCE_ONLY"),
        "the daemon starts the binary alone"
    );
}

/// The needles of the rule below are built from parts so that this file never contains them.
fn body_reading_needles() -> Vec<String> {
    [
        ["Body", "Ext"].concat(),
        [".fra", "me()"].concat(),
        ["into_data_", "stream"].concat(),
        ["body::to_", "bytes"].concat(),
    ]
    .into()
}

// @spec DASH-SRV-HTTP-015
#[test]
fn a_route_reads_a_request_body_only_through_the_body_module_or_the_uploads_own_frame_loop() {
    // The modules that take frames from a body: `body` (the one reader with the per-route caps, and `read_text`), `model_routes` (the
    // upload, whose answer can precede its body, so it reads frames with the idle limit, DSRV-HTTP-001), `upstream` (the body of the
    // voice server's *response*, not a request's) and `recovery` (which wraps a *response* body to hold guards until it is sent).
    let allowed = [
        "src/body.rs",
        "src/model_routes.rs",
        "src/upstream.rs",
        "src/recovery.rs",
    ];
    let needles = body_reading_needles();
    let mut seen = 0;
    for (p, text) in sources("src") {
        let rel = relative(&p);
        let named = needles.iter().filter(|n| text.contains(n.as_str())).count();
        if allowed.contains(&rel.as_str()) {
            seen += usize::from(named > 0);
            continue;
        }
        assert_eq!(
            named, 0,
            "{rel} reads or wraps a body itself: a route takes its request body from `body::read_body` or `body::read_text`"
        );
    }
    assert_eq!(
        seen,
        allowed.len(),
        "each module the rule allows still reads a body: drop the one that no longer does from the list"
    );
}
