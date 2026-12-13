//! The built helper's usage errors: exit status 2 with a message, before it captures or posts.
use std::io::Write;
use std::process::{Command, Stdio};

/// Runs the helper with `stdin` piped in (closed at once when empty) and the given environment.
fn run_with(args: &[&str], stdin: &[u8], env: &[(&str, &str)]) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cohost-desktop-audio"))
        .args(args)
        .env_remove("REDIS_URL")
        .env_remove("CONTROL_TOKEN")
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the helper runs");
    // The helper may exit without reading: a closed pipe is then not a failure of the test.
    let _ = child.stdin.take().expect("a pipe").write_all(stdin);
    let out = child.wait_with_output().expect("the helper exits");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn run(args: &[&str]) -> (i32, String) {
    run_with(args, b"", &[])
}

// @spec EARS-SRC-015
#[test]
fn an_unknown_flag_exits_2_with_a_message() {
    let (code, err) = run(&["--nope"]);
    assert_eq!(code, 2);
    assert!(err.contains("unknown option --nope"), "{err}");
}

// @spec EARS-SRC-015
#[test]
fn an_invalid_url_exits_2_naming_the_flag() {
    let (code, err) = run(&["--url", "ftp://127.0.0.1/audio"]);
    assert_eq!(code, 2);
    assert!(err.contains("--url"), "{err}");
}

// @spec EARS-SRC-021
#[test]
fn without_key_stdin_the_helper_exits_2_naming_the_task_and_the_pipe_whatever_the_environment() {
    for env in [
        &[][..],
        &[(
            "CONTROL_TOKEN",
            "f00dfeedf00dfeedf00dfeedf00dfeedf00dfeedf00dfeed",
        )][..],
    ] {
        let (code, err) = run_with(&[], b"", env);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.contains(
                "the cohost app starts the helper, from its Services screen, and hands it the key"
            ),
            "{err}"
        );
        assert!(!err.contains("mise run"), "{err}");
        assert_eq!(err.trim_end().lines().count(), 1, "one line: {err}");
    }
}

// @spec EARS-SRC-021
#[test]
fn the_token_flag_is_gone() {
    let (code, err) = run(&[
        "--token",
        "f00dfeedf00dfeedf00dfeedf00dfeedf00dfeedf00dfeed",
    ]);
    assert_eq!(code, 2);
    assert!(err.contains("unknown option --token"), "{err}");
}

// @spec EARS-SRC-021
#[test]
fn an_empty_standard_input_exits_2_before_capture_saying_no_key_was_written() {
    for input in [&b""[..], &b"\n"[..]] {
        let (code, err) = run_with(&["--key-stdin"], input, &[]);
        assert_eq!(code, 2, "{err}");
        assert!(err.contains("no key was written to it"), "{err}");
        assert!(
            err.contains("the control token") && err.contains("is set in the cohost app"),
            "{err}"
        );
        assert!(!err.contains("mise run"), "{err}");
        assert_eq!(err.trim_end().lines().count(), 1, "one line: {err}");
    }
}

// @spec EARS-SRC-021
#[test]
fn a_standard_input_that_is_not_a_key_exits_2_without_repeating_it() {
    let (code, err) = run_with(&["--key-stdin"], b"s3cret-control-token-not-a-key\n", &[]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("64 lowercase hex"), "{err}");
    assert!(!err.contains("s3cret"), "{err}");
}
