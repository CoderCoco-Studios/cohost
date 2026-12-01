//! The config gate (CTRL-GATE-001) and the control configuration helpers (CTRL-CONFIG-001 to 003).

use cohost_control::config::{
    ControlConfig, bearer_ok, is_loopback, is_loopback_peer, load_control_config,
};
use cohost_control::gate::{check_refusal, config_refusal};
use cohost_store::store::{StoreOptions, StoreProblem};
use cohost_store::token::BearerResult;

fn problem(cause: &str, path: Option<&str>, message: &str) -> StoreProblem {
    StoreProblem {
        cause: cause.into(),
        message: message.into(),
        path: path.map(String::from),
    }
}

// @spec CTRL-GATE-001
#[test]
fn a_usable_store_has_no_refusal_and_a_broken_one_names_the_count_the_first_problem_and_the_recovery_screen()
 {
    assert_eq!(config_refusal(&[]), None);
    let two = [
        problem("settings", Some("llm.model"), "bad"),
        problem("settings", Some("cohost.name"), "bad"),
    ];
    assert_eq!(
        config_refusal(&two).unwrap(),
        "the settings store cannot be used (2 problems; first: llm.model): fix it on the dashboard's recovery screen (mise run dashboard) or with mise run config:check, then try again"
    );
    let key = [problem("key", None, "the master key file is missing")];
    assert!(
        config_refusal(&key)
            .unwrap()
            .starts_with("the settings store cannot be used (1 problem; first: key)")
    );
    // An empty path or cause falls through to the next, then to the message, as the TypeScript's `||` chain did.
    let empty = [problem("", Some(""), "the message")];
    assert!(
        config_refusal(&empty)
            .unwrap()
            .contains("first: the message)")
    );
}

// @spec CTRL-GATE-001
#[test]
fn the_default_check_reads_the_store_fresh() {
    let dir = tempfile::tempdir().unwrap();
    // No store file yet: nothing to refuse.
    assert_eq!(check_refusal(&StoreOptions::new(dir.path())).unwrap(), None);
    let damaged = tempfile::tempdir().unwrap();
    std::fs::create_dir(damaged.path().join("store")).unwrap();
    std::fs::write(
        damaged.path().join("store").join("cohost.db"),
        "not a database at all, just text that is long enough to be read as a header",
    )
    .unwrap();
    let text = check_refusal(&StoreOptions::new(damaged.path()))
        .unwrap()
        .unwrap();
    assert!(text.contains("first: damaged)"), "{text}");
}

// @spec CTRL-CONFIG-001
#[test]
fn advanced_is_set_only_by_the_flag() {
    assert_eq!(
        load_control_config(false),
        ControlConfig { advanced: false }
    );
    assert_eq!(load_control_config(true), ControlConfig { advanced: true });
}

// @spec CTRL-CONFIG-002
#[test]
fn only_localhost_and_the_loopback_ranges_are_loopback() {
    for yes in [
        "localhost",
        "::1",
        "127.0.0.1",
        "127.255.255.255",
        "127.1.2.3",
    ] {
        assert!(is_loopback(yes), "{yes}");
    }
    for no in [
        "127.example.com",
        "127.0.0.256",
        "127.0.0",
        "127.0.0.1.1",
        "10.0.0.1",
        "",
        "LOCALHOST",
        "127.0.0.0001",
        "127.0.0.1\n",
        "::ffff:127.0.0.1",
    ] {
        assert!(!is_loopback(no), "{no:?}");
    }
}

// @spec DASH-AV-AVR-031
#[test]
fn a_peer_is_local_for_loopback_and_mapped_loopback_only() {
    for yes in [
        "::1",
        "127.0.0.1",
        "::ffff:127.0.0.1",
        "::FFFF:127.9.9.9",
        "127.300.1.1",
    ] {
        assert!(is_loopback_peer(Some(yes)), "{yes}");
    }
    for no in [
        "192.168.1.5",
        "::ffff:192.168.1.5",
        "127.0.0",
        "127.0.0.1\n",
        "",
    ] {
        assert!(!is_loopback_peer(Some(no)), "{no:?}");
    }
    assert!(!is_loopback_peer(None));
}

// @spec CTRL-CONFIG-003
#[test]
fn a_bearer_is_checked_only_in_the_bearer_form_with_a_non_empty_token() {
    let verify = |t: &str| {
        if t == "secret" {
            BearerResult::Ok
        } else {
            BearerResult::Busy
        }
    };
    assert_eq!(bearer_ok(Some("Bearer secret"), verify), BearerResult::Ok);
    assert_eq!(
        bearer_ok(Some("Bearer other"), verify),
        BearerResult::Busy,
        "busy passes through"
    );
    for bad in [
        None,
        Some(""),
        Some("Basic secret"),
        Some("Bearer "),
        Some("Bearer    "),
        Some("bearer secret"),
        Some("Bearer a\nb"),
    ] {
        let mut called = false;
        let r = bearer_ok(bad, |_| {
            called = true;
            BearerResult::Ok
        });
        assert_eq!(r, BearerResult::Bad, "{bad:?}");
        assert!(!called, "no check for {bad:?}");
    }
    // The token is passed on as written, spaces included.
    let mut seen = String::new();
    bearer_ok(Some("Bearer  a b "), |t| {
        seen = t.to_string();
        BearerResult::Ok
    });
    assert_eq!(seen, " a b ");
}
