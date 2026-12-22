//! The browser opener's start (`programs::spawn_with_address`): an unarmed process, which every test process is, starts no program.
use cohost_dashboard::programs::spawn_with_address;
use std::os::unix::fs::PermissionsExt;

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}

// @spec DSRV-LOC-001, DSRV-LOC-007
#[test]
fn an_unarmed_process_starts_no_program_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("started");
    let script = dir.path().join("opener");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho \"$1\" > '{}'\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let refused = spawn_with_address(script.to_str().unwrap(), "http://example.org/")
        .expect_err("an unarmed process starts nothing");
    assert!(refused.to_string().contains("not armed"), "{refused}");
    // A started script would write the marker within milliseconds; nothing was started, so the file is absent, and the refusal returned
    // before any process existed, so there is nothing to wait for.
    assert!(!marker.exists(), "the program ran");
}

fn env_of(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

// @spec DSRV-PROC-016
#[test]
fn the_host_environment_drops_what_an_appimage_launcher_points_into_the_bundle() {
    let app = "/tmp/appimage_extracted_0123";
    let given = env_of(&[
        ("APPDIR", app),
        ("APPIMAGE", "/home/me/cohost.AppImage"),
        (
            "LD_LIBRARY_PATH",
            "/tmp/appimage_extracted_0123/usr/lib/:/tmp/appimage_extracted_0123/usr/lib/x86_64-linux-gnu/:/opt/cuda/lib64",
        ),
        (
            "PATH",
            "/tmp/appimage_extracted_0123/usr/bin/:/tmp/appimage_extracted_0123/usr/sbin/:/usr/local/bin:/usr/bin",
        ),
        ("PYTHONHOME", "/tmp/appimage_extracted_0123/usr/"),
        ("PERLLIB", "/tmp/appimage_extracted_0123/usr/share/perl5/:"),
        (
            "XDG_DATA_DIRS",
            "/tmp/appimage_extracted_0123/usr/share/:/usr/local/share:/usr/share",
        ),
        (
            "GDK_PIXBUF_MODULE_FILE",
            "/tmp/appimage_extracted_0123/usr/lib/loaders.cache",
        ),
        ("GTK_THEME", "Adwaita:light"),
        ("DOCKER_HOST", "unix:///run/user/1000/docker.sock"),
        ("HTTPS_PROXY", "http://proxy.example:3128"),
        (
            "NEAR",
            "/tmp/appimage_extracted_01234/lib:/tmp/appimage_extracted_0123",
        ),
        ("HOME", "/home/me"),
    ]);
    let host = cohost_dashboard::programs::host_env(given);
    assert_eq!(
        host,
        env_of(&[
            ("APPIMAGE", "/home/me/cohost.AppImage"),
            ("LD_LIBRARY_PATH", "/opt/cuda/lib64"),
            ("PATH", "/usr/local/bin:/usr/bin"),
            ("XDG_DATA_DIRS", "/usr/local/share:/usr/share"),
            ("DOCKER_HOST", "unix:///run/user/1000/docker.sock"),
            ("HTTPS_PROXY", "http://proxy.example:3128"),
            // A folder whose name only begins like the bundle's is not under it.
            ("NEAR", "/tmp/appimage_extracted_01234/lib"),
            ("HOME", "/home/me"),
        ])
    );
}

// @spec DSRV-PROC-016
#[test]
fn a_trailing_slash_on_appdir_names_the_same_bundle() {
    let host = cohost_dashboard::programs::host_env(env_of(&[
        ("APPDIR", "/opt/app/"),
        ("PATH", "/opt/app/usr/bin:/opt/app:/usr/bin"),
    ]));
    assert_eq!(host, env_of(&[("PATH", "/usr/bin")]));
}

// @spec DSRV-PROC-016
#[test]
fn without_appdir_the_host_environment_is_the_process_environment() {
    let unset = env_of(&[
        ("PATH", "/usr/bin::/bin"),
        ("GTK_THEME", "Adwaita:dark"),
        ("LD_LIBRARY_PATH", ""),
    ]);
    assert_eq!(cohost_dashboard::programs::host_env(unset.clone()), unset);
    let mut empty = unset.clone();
    empty.insert("APPDIR".into(), String::new());
    assert_eq!(cohost_dashboard::programs::host_env(empty.clone()), empty);
}
