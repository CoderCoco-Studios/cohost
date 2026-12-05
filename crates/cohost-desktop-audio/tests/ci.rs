//! CI builds the helper with no system package and compiles its Windows back end (through mise.toml's test:rust task).
use std::path::Path;

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The workflow's lines with YAML comments and blank lines removed.
fn workflow_lines() -> Vec<String> {
    read("../../.github/workflows/test.yml")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

// @spec EARS-SRC-023
#[test]
fn the_linux_runner_installs_no_system_package() {
    for line in workflow_lines() {
        for banned in ["apt-get", "apt ", "libpulse", "pkg-config"] {
            assert!(
                !line.contains(banned),
                "test.yml installs a system package: {line}"
            );
        }
    }
}

// @spec EARS-SRC-023
#[test]
fn the_linux_back_end_is_the_pure_rust_pulseaudio_client_with_no_system_binding() {
    let manifest = read("Cargo.toml");
    assert!(
        manifest.lines().any(|l| l.starts_with("pulseaudio = ")),
        "Cargo.toml does not depend on the pulseaudio crate"
    );
    // No crate in this crate's dependency closure links a system audio library or asks pkg-config for one. The closure, not the
    // whole lock: other crates of the workspace (the store's bundled SQLite) list pkg-config as a build dependency of their own.
    let lock = read("../../Cargo.lock");
    let closure = lock_closure(&lock, "cohost-desktop-audio");
    for banned in ["libpulse", "pkg-config", "alsa-sys", "pipewire-sys"] {
        assert!(
            !closure.iter().any(|n| n.starts_with(banned)),
            "the dependency closure of cohost-desktop-audio holds {banned}"
        );
    }
}

/// The names of every package `root` depends on, directly or not, read from the text of a `Cargo.lock`.
fn lock_closure(lock: &str, root: &str) -> std::collections::BTreeSet<String> {
    let mut deps: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for block in lock.split("[[package]]") {
        let mut name = None;
        let mut list = Vec::new();
        let mut in_deps = false;
        for line in block.lines() {
            let line = line.trim();
            if let Some(n) = line.strip_prefix("name = ") {
                name = Some(n.trim_matches('"').to_string());
            } else if line.starts_with("dependencies = [") {
                in_deps = true;
            } else if in_deps && line == "]" {
                in_deps = false;
            } else if in_deps {
                // `"name"` or `"name 1.2.3"` or `"name 1.2.3 (source)"`
                list.push(
                    line.trim_matches(|c| c == '"' || c == ',')
                        .split(' ')
                        .next()
                        .unwrap_or("")
                        .to_string(),
                );
            }
        }
        if let Some(n) = name {
            deps.entry(n).or_default().extend(list);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut todo = vec![root.to_string()];
    while let Some(n) = todo.pop() {
        for d in deps.get(&n).into_iter().flatten() {
            if seen.insert(d.clone()) {
                todo.push(d.clone());
            }
        }
    }
    seen
}

// @spec EARS-SRC-023
#[test]
fn the_windows_back_end_is_compiled_with_cargo_check() {
    // mise.toml's test:rust task runs the check; test.yml runs it through `mise run test`, which depends on test:rust.
    let mise = read("../../mise.toml");
    let task = mise
        .split("\n[")
        .find(|t| t.starts_with("tasks.\"test:rust\"]"))
        .expect("mise.toml has no test:rust task");
    assert!(
        task.contains("cargo check --target x86_64-pc-windows-msvc -p cohost-desktop-audio"),
        "test:rust has no Windows cargo check of cohost-desktop-audio"
    );
    let test = mise
        .split("\n[")
        .find(|t| t.starts_with("tasks.test]"))
        .expect("mise.toml has no test task");
    assert!(
        test.contains("\"test:rust\""),
        "the test task does not depend on test:rust"
    );
    assert!(
        workflow_lines().iter().any(|l| l == "- run: mise run test"),
        "test.yml does not run mise run test"
    );
}

// @spec EARS-SRC-023
#[test]
fn the_pinned_toolchain_installs_the_windows_target() {
    let toolchain = read("../../rust-toolchain.toml");
    let line = toolchain
        .lines()
        .find(|l| l.trim_start().starts_with("targets"))
        .expect("no targets key");
    assert!(line.contains("x86_64-pc-windows-msvc"), "{line}");
}
