//! The app's start arguments (DESK-PROC-001).
use cohost_desktop::args::{USAGE, USAGE_STATUS, parse_args};

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_string()).collect()
}

// @spec DESK-PROC-001
#[test]
fn no_argument_is_the_default_and_each_option_is_read_in_any_order() {
    let none = parse_args(&args(&[])).unwrap();
    assert_eq!((none.host, none.advanced), (None, false));
    let both = parse_args(&args(&["--advanced", "--host", "0.0.0.0"])).unwrap();
    assert_eq!(
        (both.host.as_deref(), both.advanced),
        (Some("0.0.0.0"), true)
    );
    let other_order = parse_args(&args(&["--host", "streampc.local", "--advanced"])).unwrap();
    assert_eq!(other_order.host.as_deref(), Some("streampc.local"));
}

// @spec DESK-PROC-001
#[test]
fn a_host_is_an_ipv4_address_an_ipv6_literal_without_a_zone_or_a_host_name() {
    for ok in [
        "127.0.0.1",
        "::1",
        "::",
        "fe80::1",
        "a.b",
        "streampc",
        "a-b.c-d.example.com",
        "x",
    ] {
        assert!(parse_args(&args(&["--host", ok])).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "999.1.1.1",
        "1.2.3",
        "fe80::1%eth0",
        "[::1]",
        "-a",
        "a-",
        "a..b",
        ".a",
        "a.",
        "a b",
        "--advanced",
        "http://x",
        &"a".repeat(64),
        &["a"; 130].join("."),
    ] {
        assert!(parse_args(&args(&["--host", bad])).is_err(), "{bad:?}");
    }
}

// @spec DESK-PROC-001
#[test]
fn an_unknown_argument_a_missing_value_or_a_repeat_is_an_error() {
    for bad in [
        &["--open"][..],
        &["--help"],
        &["--host"],
        &["--host="],
        &["--host=1.2.3.4"],
        &["--advanced", "--advanced"],
        &["--host", "a", "--host", "a"],
        &["x"],
        &["--host", "a", "extra"],
    ] {
        let err = parse_args(&args(bad)).unwrap_err();
        assert!(!err.reason.is_empty(), "{bad:?}");
    }
}

// @spec DESK-PROC-001
#[test]
fn the_usage_line_names_the_two_options_and_the_status_is_two() {
    assert!(
        USAGE.contains("--host <address>")
            && USAGE.contains("--advanced")
            && !USAGE.contains("--open")
    );
    assert_eq!(USAGE_STATUS, 2);
}
