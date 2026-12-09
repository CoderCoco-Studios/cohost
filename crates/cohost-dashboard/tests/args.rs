//! The dashboard's arguments (DASH-SRV-CTRL-012, DSRV-LAY-003), ported from `services/dashboard/test/args.test.ts`.
use cohost_dashboard::args::{DASHBOARD_USAGE, DashboardFlags, parse_dashboard_args};
use std::process::Command;

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

fn flags(a: &[&str]) -> DashboardFlags {
    parse_dashboard_args(&args(a)).unwrap_or_else(|e| panic!("{a:?}: {}", e.why))
}

fn host(h: &str) -> bool {
    parse_dashboard_args(&args(&["--host", h])).is_ok()
}

// @spec DASH-SRV-CTRL-012, DSRV-LAY-003
#[test]
fn takes_host_advanced_and_open_each_at_most_once_in_any_order() {
    assert_eq!(flags(&[]), DashboardFlags::default());
    assert!(flags(&["--open"]).open);
    let all = flags(&["--advanced", "--host", "0.0.0.0", "--open"]);
    assert_eq!(
        all,
        DashboardFlags {
            host: Some("0.0.0.0".into()),
            advanced: true,
            open: true
        }
    );
    assert_eq!(
        flags(&["--host", "192.168.1.5"]).host.as_deref(),
        Some("192.168.1.5")
    );
    for h in [
        "::",
        "::1",
        "fe80::1",
        "2001:db8::42",
        "cohost-pc",
        "pc.lan",
        "localhost",
        "127.0.0.1",
    ] {
        assert_eq!(flags(&["--host", h]).host.as_deref(), Some(h), "{h}");
    }
}

// @spec DASH-SRV-CTRL-012, DSRV-LAY-003
#[test]
fn refuses_what_is_not_an_address_or_a_host_name() {
    let label63 = "a".repeat(63);
    let bad = [
        "fe80::1%eth0",
        "fe80::1%25eth0",
        "-pc",
        "pc-",
        "a..b",
        ".pc",
        "pc.",
        "a.-b",
        &format!("{label63}b"),
        "999.1.1.1",
        "1.2.3",
        "12345",
        "256.0.0.1",
    ];
    for h in bad {
        assert!(!host(h), "{h}");
    }
    let good = [
        "a-b",
        "x1",
        "1pc",
        &label63,
        &format!("{label63}.lan"),
        "0.0.0.0",
        "10.0.0.1",
    ];
    for h in good {
        assert!(host(h), "{h}");
    }
}

// @spec DASH-SRV-CTRL-012, DSRV-LAY-003
#[test]
fn refuses_an_unknown_argument_a_bad_host_and_an_option_given_twice() {
    let cases: [&[&str]; 12] = [
        &["--bogus"],
        &["open"],
        &["--host"],
        &["--host", ""],
        &["--host", "[::1]"],
        &["--host", "a b"],
        &["--host", "x_y"],
        &["--host=0.0.0.0"],
        &["--open", "--open"],
        &["--advanced", "--advanced"],
        &["--host", "a", "--host", "b"],
        &["--host", "--open"],
    ];
    for a in cases {
        let r = parse_dashboard_args(&args(a)).expect_err(&format!("{a:?}"));
        for option in ["--host <address>", "--advanced", "--open"] {
            assert!(r.usage().contains(option), "{a:?}: {option}");
        }
    }
}

// @spec DASH-SRV-CTRL-012, DSRV-LAY-003
#[test]
fn the_reasons_read_as_the_node_entry_wrote_them() {
    let why = |a: &[&str]| parse_dashboard_args(&args(a)).unwrap_err().why;
    assert_eq!(why(&["--bogus"]), r#"unknown argument "--bogus""#);
    assert_eq!(why(&["--open", "--open"]), "--open is given more than once");
    assert_eq!(why(&["--host"]), "--host needs an address");
    assert_eq!(
        why(&["--host", "a b"]),
        r#"--host "a b" is not an IPv4 address, an IPv6 address or a host name"#
    );
    assert_eq!(
        DASHBOARD_USAGE,
        "usage: mise run dashboard [--host <address>] [--advanced] [--open]"
    );
    let r = parse_dashboard_args(&args(&["--bogus"])).unwrap_err();
    assert_eq!(
        r.stderr_text(),
        format!("dashboard: unknown argument \"--bogus\"\n{DASHBOARD_USAGE}\n")
    );
}

// @spec DASH-SRV-CTRL-012, DSRV-LAY-003
#[test]
fn the_binary_given_a_bad_argument_writes_two_lines_and_exits_2_before_it_opens_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    for a in [
        &["--bogus"][..],
        &["--host"],
        &["--host", "not a host"],
        &["--open", "--open"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_cohost-dashboard"))
            .args(a)
            .env_clear()
            .env("COHOST_TEST_ENV", "1")
            .env("COHOST_DATA_DIR", &data)
            .env("COHOST_KEY_FILE", dir.path().join("master.key"))
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{a:?}: {stderr}");
        let lines: Vec<&str> = stderr.lines().collect();
        assert_eq!(lines.len(), 2, "{a:?}: {stderr}");
        assert!(lines[0].starts_with("dashboard: "), "{stderr}");
        assert_eq!(lines[1], DASHBOARD_USAGE);
        assert!(out.stdout.is_empty());
        assert!(!data.exists(), "the settings store was not opened");
    }
}
