//! Flag, environment and listener-key parsing for the helper's command line.
use cohost_desktop_audio::cli::{KeyInput, Options, UsageError};
use cohost_desktop_audio::post::DEFAULT_URL;

/// A listener key as the settings store prints one: 64 lowercase hex characters.
const KEY: &str = "67ed33ea3112c4bf1508bfca5a994b3c32d7de97ebf774f9cd18fc085f7517fb";
/// No environment: the tests that pass it fail only for the problem under test.
const WITH: &[(&str, &str)] = &[];

/// Parses `args` plus `--key-stdin`, standard input holding `KEY` and a newline.
fn try_parse(args: &[&str], env: &[(&str, &str)]) -> Result<Options, UsageError> {
    let mut a = args.to_vec();
    a.push("--key-stdin");
    Options::parse(&a, env, || KeyInput::Piped(format!("{KEY}\n").into_bytes()))
}

fn parse(args: &[&str], env: &[(&str, &str)]) -> Options {
    try_parse(args, env).unwrap()
}

/// Parses `--key-stdin` with `input` on standard input.
fn with_input(input: KeyInput) -> Result<Options, UsageError> {
    Options::parse(&["--key-stdin"], &[], || input)
}

// @spec EARS-SRC-015
#[test]
fn the_defaults_are_ears_loopback_the_local_redis_and_the_cohost_prefix() {
    let o = parse(&[], &[]);
    assert_eq!(o.url, DEFAULT_URL);
    assert_eq!(o.redis_url, "redis://127.0.0.1:6379");
    assert_eq!(o.prefix, "cohost");
}

// @spec EARS-SRC-015
#[test]
fn url_redis_url_and_prefix_flags_override_the_defaults() {
    let o = parse(
        &[
            "--url",
            "http://h:1/audio?source=desktop",
            "--allow-remote",
            "--redis-url",
            "redis://r:2",
            "--prefix",
            "t1",
        ],
        &[],
    );
    assert_eq!(
        (o.url.as_str(), o.redis_url.as_str(), o.prefix.as_str()),
        ("http://h:1/audio?source=desktop", "redis://r:2", "t1")
    );
}

// @spec EARS-SRC-015
#[test]
fn redis_url_comes_from_the_environment_and_the_flag_wins() {
    assert_eq!(
        parse(&[], &[("REDIS_URL", "redis://env:3")]).redis_url,
        "redis://env:3"
    );
    assert_eq!(
        parse(
            &["--redis-url", "redis://flag:4"],
            &[("REDIS_URL", "redis://env:3")]
        )
        .redis_url,
        "redis://flag:4"
    );
}

// @spec EARS-SRC-017
#[test]
fn the_clip_flags_default_to_700_15000_and_500_and_can_be_set() {
    let d = parse(&[], &[]).clip;
    assert_eq!(
        (d.silence_ms, d.max_clip_ms, d.silence_level),
        (700, 15_000, 500)
    );
    let o = parse(
        &[
            "--silence-ms",
            "400",
            "--max-clip-ms",
            "9000",
            "--silence-level",
            "900",
        ],
        &[],
    )
    .clip;
    assert_eq!(
        (o.silence_ms, o.max_clip_ms, o.silence_level),
        (400, 9_000, 900)
    );
}

// @spec EARS-SRC-021
#[test]
fn the_key_is_read_from_standard_input_with_key_stdin_trimmed_of_whitespace_and_a_byte_order_mark()
{
    assert_eq!(parse(&[], &[]).key, KEY);
    for input in [
        KEY.to_string(),
        format!("{KEY}\n"),
        format!("{KEY}\r\n"),
        format!("  \t{KEY} \r\n\n"),
        format!("\u{feff}{KEY}\r\n"),
    ] {
        assert_eq!(
            with_input(KeyInput::Piped(input.clone().into_bytes()))
                .unwrap()
                .key,
            KEY,
            "{input:?}"
        );
    }
}

// @spec EARS-SRC-021
#[test]
fn without_key_stdin_parsing_fails_saying_the_app_starts_the_helper_and_reads_nothing() {
    for env in [
        &[][..],
        &[("CONTROL_TOKEN", "f00dfeedf00dfeedf00dfeedf00dfeedf00dfeed")][..],
    ] {
        let err = Options::parse(&[], env, || panic!("standard input is not read"))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(
                "the cohost app starts the helper, from its Services screen, and hands it the key"
            ),
            "{err}"
        );
        assert!(!err.contains("mise run"), "{err}");
        assert!(!err.contains('\n'), "one line: {err}");
        assert!(!err.contains("CONTROL_TOKEN"), "{err}");
    }
}

// @spec EARS-SRC-021
#[test]
fn the_helper_has_no_token_flag_and_takes_no_credential_from_the_environment() {
    let err = try_parse(&["--token", "x"], &[]).unwrap_err().to_string();
    assert!(err.contains("unknown option --token"), "{err}");
    let o = parse(
        &[],
        &[("CONTROL_TOKEN", "f00dfeedf00dfeedf00dfeedf00dfeedf00dfeed")],
    );
    assert_eq!(o.key, KEY, "the environment changes nothing");
}

// @spec EARS-SRC-021
#[test]
fn a_terminal_as_standard_input_is_a_usage_error_with_the_same_remedy() {
    let err = with_input(KeyInput::Terminal).unwrap_err().to_string();
    assert!(err.contains("terminal"), "{err}");
    assert!(
        err.contains(
            "the cohost app starts the helper, from its Services screen, and hands it the key"
        ),
        "{err}"
    );
    assert!(!err.contains("mise run"), "{err}");
    assert!(!err.contains('\n'), "one line: {err}");
}

// @spec EARS-SRC-021
#[test]
fn an_empty_or_blank_standard_input_is_a_usage_error_saying_no_key_was_written() {
    for input in ["", "\n", " \r\n\t", "\u{feff}\n"] {
        let err = with_input(KeyInput::Piped(input.as_bytes().to_vec()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("no key was written to it"), "{input:?}: {err}");
        assert!(
            err.contains("the control token") && err.contains("is set in the cohost app"),
            "{err}"
        );
        assert!(!err.contains("mise run"), "{err}");
        assert!(!err.contains('\n'), "one line: {err}");
    }
}

// @spec EARS-SRC-021
#[test]
fn input_that_is_not_64_lowercase_hex_characters_is_refused_without_repeating_it() {
    let upper = KEY.to_uppercase();
    let short = &KEY[..63];
    let long = format!("{KEY}0");
    let two_lines = format!("[install] Done in 65ms\n{KEY}\n");
    let header = format!("{KEY}\r\nX-Evil: 1");
    let token = "f00dfeedf00dfeedf00dfeedf00dfeedf00dfeedf00dfeed";
    let huge = format!("{}{KEY}", " ".repeat(5000));
    for input in [
        upper.as_str(),
        short,
        long.as_str(),
        two_lines.as_str(),
        header.as_str(),
        token,
        "s3cret-not-a-key",
        huge.as_str(),
    ] {
        let err = with_input(KeyInput::Piped(input.as_bytes().to_vec()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("64 lowercase hex"), "{err}");
        assert!(!err.contains('\n'), "one line: {err}");
        for part in [input.trim(), "s3cret", "X-Evil", "install"] {
            assert!(!err.contains(part), "the input is not repeated: {err}");
        }
    }
    let err = with_input(KeyInput::Piped(vec![0xff, 0xfe, 0x00]))
        .unwrap_err()
        .to_string();
    assert!(err.contains("64 lowercase hex"), "{err}");
}

// @spec EARS-SRC-021
#[test]
fn a_standard_input_that_cannot_be_read_is_a_usage_error_with_the_cause() {
    let err = with_input(KeyInput::Unreadable("broken pipe".into()))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("standard input") && err.contains("broken pipe"),
        "{err}"
    );
}

// @spec EARS-SRC-015
#[test]
fn a_flag_problem_is_reported_before_standard_input_is_read() {
    for args in [
        &["--nope", "--key-stdin"][..],
        &["--key-stdin", "--url", "ftp://h/x"][..],
    ] {
        assert!(Options::parse(args, &[], || panic!("standard input is not read")).is_err());
    }
}

// @spec EARS-SRC-018
#[test]
fn device_is_optional() {
    assert_eq!(parse(&[], &[]).device, None);
    assert_eq!(
        parse(&["--device", "x.monitor"], &[]).device.as_deref(),
        Some("x.monitor")
    );
}

// @spec EARS-SRC-015
#[test]
fn an_unknown_flag_is_an_error() {
    assert!(try_parse(&["--nope"], WITH).is_err());
}

// @spec EARS-SRC-017
#[test]
fn a_zero_clip_length_is_rejected() {
    assert!(try_parse(&["--silence-ms", "0"], WITH).is_err());
    assert!(try_parse(&["--max-clip-ms", "0"], WITH).is_err());
}

// @spec EARS-SRC-017
#[test]
fn clip_lengths_and_the_silence_level_have_upper_bounds() {
    assert!(try_parse(&["--silence-ms", "10000"], WITH).is_ok());
    assert!(try_parse(&["--silence-ms", "10001"], WITH).is_err());
    assert!(try_parse(&["--max-clip-ms", "60000"], WITH).is_ok());
    assert!(try_parse(&["--max-clip-ms", "60001"], WITH).is_err());
    assert!(try_parse(&["--silence-level", "32767"], WITH).is_ok());
    assert!(try_parse(&["--silence-level", "32768"], WITH).is_err());
}

// @spec EARS-SRC-015
#[test]
fn an_empty_prefix_is_rejected() {
    assert!(try_parse(&["--prefix", ""], WITH).is_err());
}

// @spec EARS-SRC-015
#[test]
fn a_url_must_be_http_with_a_host_and_a_valid_port() {
    for bad in [
        "ftp://h/x",
        "https://h/x",
        "http:///x",
        "http://h:0/x",
        "http://h:99999/x",
        "http://h:abc/x",
        "http://u@h/x",
        "http://[::1/x",
    ] {
        assert!(try_parse(&["--url", bad], WITH).is_err(), "{bad} accepted");
    }
    assert!(try_parse(&["--url", "http://[::1]:8765/audio?source=desktop"], WITH).is_ok());
}

// @spec EARS-SRC-015
#[test]
fn a_non_loopback_url_is_a_usage_error_unless_allow_remote_is_given_which_warns() {
    let remote = ["--url", "http://192.168.1.5:8765/audio"];
    let err = try_parse(&remote, WITH).unwrap_err().to_string();
    assert!(err.contains("--allow-remote"), "{err}");
    let allowed = try_parse(&[&remote[..], &["--allow-remote"]].concat(), WITH).unwrap();
    assert_eq!(allowed.warnings.len(), 1);
    assert!(
        allowed.warnings[0].contains("unencrypted"),
        "{:?}",
        allowed.warnings
    );
    for local in [
        "http://localhost:8765/audio",
        "http://127.0.0.2:8765/audio",
        "http://[::1]:8765/audio",
    ] {
        let o = try_parse(&["--url", local], WITH).unwrap();
        assert!(o.warnings.is_empty(), "{local}");
    }
    assert!(try_parse(&[], WITH).unwrap().warnings.is_empty());
}
