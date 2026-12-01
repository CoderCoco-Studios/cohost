//! Which Docker executable every command runs (CTRL-STACK-012). Ported from the executable cases of `compose-builder.test.ts`.
use cohost_control::compose::DockerSetting;
use cohost_control::docker::{DOCKER_NOT_FOUND, DockerBin, resolve_docker_bin};
use std::collections::BTreeMap;

fn on(names: &'static [&'static str]) -> impl Fn(&str, &BTreeMap<String, String>) -> bool {
    move |n, _| names.contains(&n)
}

// @spec CTRL-STACK-012
#[test]
fn a_named_executable_is_used_when_it_is_on_the_path() {
    let env = BTreeMap::new();
    assert_eq!(
        resolve_docker_bin(
            DockerSetting::DockerExe,
            &env,
            on(&["docker", "docker.exe"])
        ),
        DockerBin::Found("docker.exe".into())
    );
    assert_eq!(
        resolve_docker_bin(DockerSetting::Docker, &env, on(&["docker"])),
        DockerBin::Found("docker".into())
    );
}

// @spec CTRL-STACK-012
#[test]
fn a_named_executable_that_is_missing_names_itself_and_the_setting() {
    let env = BTreeMap::new();
    let DockerBin::Missing(d) = resolve_docker_bin(DockerSetting::DockerExe, &env, on(&["docker"]))
    else {
        panic!()
    };
    assert_eq!(
        d,
        "Docker not found: docker.exe is not on PATH (the setting stack.docker_bin is docker.exe)"
    );
}

// @spec CTRL-STACK-012
#[test]
fn auto_is_docker_on_the_path_else_docker_exe() {
    let env = BTreeMap::new();
    assert_eq!(
        resolve_docker_bin(DockerSetting::Auto, &env, on(&["docker", "docker.exe"])),
        DockerBin::Found("docker".into())
    );
    assert_eq!(
        resolve_docker_bin(DockerSetting::Auto, &env, on(&["docker.exe"])),
        DockerBin::Found("docker.exe".into())
    );
    assert_eq!(
        resolve_docker_bin(DockerSetting::Auto, &env, on(&[])),
        DockerBin::Missing(DOCKER_NOT_FOUND.into())
    );
    assert!(
        DOCKER_NOT_FOUND.contains("stack.docker_bin") && DOCKER_NOT_FOUND.contains("docker.exe")
    );
}

// @spec CTRL-STACK-012
#[test]
fn the_default_path_lookup_finds_an_executable_file_in_a_path_directory() {
    use cohost_control::docker::on_path_default;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("docker");
    std::fs::write(&exe, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path().join("docker.exe"), "x").unwrap();
    std::fs::set_permissions(
        dir.path().join("docker.exe"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    std::fs::create_dir(dir.path().join("subdir")).unwrap();
    let mut env = BTreeMap::new();
    env.insert(
        "PATH".to_string(),
        format!("/nonexistent::{}", dir.path().display()),
    );
    assert!(on_path_default("docker", &env));
    assert!(!on_path_default("docker.exe", &env), "not executable");
    assert!(!on_path_default("subdir", &env), "a directory");
    assert!(!on_path_default("docker", &BTreeMap::new()), "no PATH");
    let nobody = dir.path().join("nobody-runs-this");
    std::fs::write(&nobody, "x").unwrap();
    std::fs::set_permissions(&nobody, std::fs::Permissions::from_mode(0o001)).unwrap();
    env.insert("PATH".to_string(), dir.path().display().to_string());
    // Where the test runs as root, any file with an execute bit is executable; elsewhere only the owner's bit counts.
    let root = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&nobody).unwrap()) == 0;
    assert_eq!(
        on_path_default("nobody-runs-this", &env),
        root,
        "an execute bit that is not the caller's does not count"
    );
}
