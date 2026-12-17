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

fn unpacked(parent: &std::path::Path, hex: char, with_app: bool) -> std::path::PathBuf {
    let dir = parent.join(format!("appimage_extracted_{}", hex.to_string().repeat(32)));
    std::fs::create_dir_all(dir.join("usr/bin")).unwrap();
    if with_app {
        std::fs::write(dir.join("usr/bin/cohost"), "x").unwrap();
    }
    dir
}

// @spec DESK-PROC-025
#[test]
fn the_stale_unpacked_folders_are_the_users_idle_cohost_ones_beside_its_own() {
    use cohost_dashboard::programs::stale_unpacked;
    use std::os::unix::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();
    let own = unpacked(t, 'a', true);
    let stale = unpacked(t, 'b', true);
    let running = unpacked(t, 'c', true);
    let stranger = unpacked(t, 'd', false);
    let misnamed = t.join("appimage_extracted_short");
    std::fs::create_dir_all(misnamed.join("usr/bin")).unwrap();
    std::fs::write(misnamed.join("usr/bin/cohost"), "x").unwrap();
    let upper = t.join(format!("appimage_extracted_{}", "E".repeat(32)));
    std::fs::create_dir_all(upper.join("usr/bin")).unwrap();
    std::fs::write(upper.join("usr/bin/cohost"), "x").unwrap();
    std::os::unix::fs::symlink(
        &stale,
        t.join(format!("appimage_extracted_{}", "f".repeat(32))),
    )
    .unwrap();
    let uid = std::fs::metadata(t).unwrap().uid();
    let exes = vec![running.join("usr/bin/cohost"), "/usr/bin/bash".into()];
    assert_eq!(stale_unpacked(&own, uid, &exes), vec![stale.clone()]);
    // A trailing slash names the same folder; another user's folders are not this user's to remove.
    let slashed = std::path::PathBuf::from(format!("{}/", own.display()));
    assert_eq!(stale_unpacked(&slashed, uid, &exes), vec![stale]);
    assert!(stale_unpacked(&own, uid + 1, &exes).is_empty());
    let _ = stranger;
}

// @spec DESK-PROC-025
#[test]
fn an_appdir_that_is_no_unpacked_folder_names_nothing_stale() {
    use cohost_dashboard::programs::stale_unpacked;
    use std::os::unix::fs::MetadataExt;
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();
    let _other = unpacked(t, 'b', true);
    let mounted = t.join(".mount_cohostAbCdEf");
    std::fs::create_dir_all(&mounted).unwrap();
    let uid = std::fs::metadata(t).unwrap().uid();
    assert!(stale_unpacked(&mounted, uid, &[]).is_empty());
    assert!(stale_unpacked(std::path::Path::new(""), uid, &[]).is_empty());
}

// @spec DESK-PROC-026
#[test]
fn inside_wsl_the_graphics_defaults_are_the_gpu_renderer_and_the_x11_backend_where_unset() {
    use cohost_dashboard::programs::wsl_graphics_defaults as d;
    assert_eq!(
        d(Some("Ubuntu"), None, None),
        [("GALLIUM_DRIVER", "d3d12"), ("GDK_BACKEND", "x11")]
    );
    assert_eq!(
        d(Some("Ubuntu"), Some(""), Some("")),
        [("GALLIUM_DRIVER", "d3d12"), ("GDK_BACKEND", "x11")]
    );
    assert_eq!(
        d(Some("Ubuntu"), Some("llvmpipe"), None),
        [("GDK_BACKEND", "x11")]
    );
    assert_eq!(
        d(Some("Ubuntu"), None, Some("wayland")),
        [("GALLIUM_DRIVER", "d3d12")]
    );
    assert!(d(Some("Ubuntu"), Some("llvmpipe"), Some("wayland")).is_empty());
}

// @spec DESK-PROC-026
#[test]
fn outside_wsl_no_graphics_default_is_set() {
    use cohost_dashboard::programs::wsl_graphics_defaults as d;
    assert!(d(None, None, None).is_empty());
    assert!(d(Some(""), None, None).is_empty());
}
