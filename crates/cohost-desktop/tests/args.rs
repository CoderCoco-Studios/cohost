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

// @spec DESK-PROC-001, DASH-SRV-CTRL-012
#[test]
fn the_usage_line_names_the_two_options_and_the_status_is_two() {
    assert_eq!(USAGE, "usage: mise run app [--host <address>] [--advanced]");
    assert!(
        USAGE.contains("--host <address>")
            && USAGE.contains("--advanced")
            && !USAGE.contains("--open")
    );
    assert_eq!(USAGE_STATUS, 2);
}

// @spec DSRV-CUT-008, DESK-PROC-001
#[test]
fn the_app_reads_and_refuses_the_host_argument_as_the_tables_rows_say() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../cohost-dashboard/tests/golden/unlock-link-cases.json");
    let table: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mut held = 0;
    for row in table["args"].as_array().unwrap() {
        // A row with `--advanced` or `--open` beyond a `--host` value is the unlock-link CLI's alone: the table's `server` rows hold only
        // `--host`. The app need not give the table's reason or usage text (DSRV-CUT-008).
        if !row["server"].as_bool().unwrap() {
            continue;
        }
        held += 1;
        let given: Vec<String> = row["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap().to_string())
            .collect();
        match parse_args(&given) {
            Ok(read) => {
                assert!(
                    row["ok"].as_bool().unwrap(),
                    "{given:?} is refused by the table and read by the app"
                );
                assert_eq!(read.host.as_deref(), row["host"].as_str(), "{given:?}");
                assert!(!read.advanced, "{given:?}");
            }
            Err(_) => assert!(
                !row["ok"].as_bool().unwrap(),
                "{given:?} is read by the table and refused by the app"
            ),
        }
    }
    assert!(held >= 20, "the rows the app is held to: {held}");
}

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}
