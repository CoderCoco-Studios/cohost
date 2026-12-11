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
