//! The table of cases that holds the unlock-link CLI and this crate to one set of rules (dashboard-server DSRV-CUT-003, DSRV-CUT-005; the app's argument parser is held to the same rows in `crates/cohost-desktop/tests/args.rs`, DSRV-CUT-008):
//! `golden/unlock-link-cases.json` is what `services/dashboard/src/args.ts`, `access.ts` and `recovery.ts` answer for each row, recorded by
//! `services/dashboard/test/unlock-link-cases.test.ts`, which also runs the CLI's own copies (`unlock-link.ts`) over the same rows. The crate's
//! `--host` forms, its address for a wildcard or IPv6 host and its stored port are held to each row here, so the CLI and the
//! server it calls cannot drift once the TypeScript originals are gone.
use cohost_dashboard::access::unlock_base;
use cohost_dashboard::args::valid_host;
use cohost_dashboard::recovery::recovery_address;
use cohost_store::store::StorePeek;
use serde_json::Value;
use std::path::PathBuf;

fn table() -> Value {
    let file =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/unlock-link-cases.json");
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn rows(t: &Value, name: &str) -> Vec<Value> {
    let rows = t[name].as_array().unwrap().clone();
    assert!(!rows.is_empty(), "the table has no {name}");
    rows
}

// @spec DSRV-CUT-005, DASH-SRV-CTRL-012
#[test]
fn the_host_forms_are_the_tables() {
    let t = table();
    for row in rows(&t, "hosts") {
        let host = row["host"].as_str().unwrap();
        assert_eq!(
            valid_host(host),
            row["valid"].as_bool().unwrap(),
            "valid_host({host:?})"
        );
    }
}

// @spec DSRV-CUT-005, DASH-SHELL-UNL-007
#[test]
fn the_address_called_for_a_wildcard_or_ipv6_host_is_the_tables() {
    let t = table();
    for row in rows(&t, "bases") {
        let (bind, port) = (row["bind"].as_str().unwrap(), row["port"].as_u64().unwrap());
        assert_eq!(
            unlock_base(bind, port as u16),
            row["base"].as_str().unwrap(),
            "unlock_base({bind:?}, {port})"
        );
    }
}

// @spec DSRV-CUT-005, DASH-HOST-RCV-002
#[test]
fn the_stored_port_and_its_default_are_the_tables() {
    let t = table();
    for row in rows(&t, "ports") {
        let name = row["name"].as_str().unwrap();
        let peek = match row["peek"].as_str().unwrap() {
            "unreadable" => None,
            "none" => Some(StorePeek {
                verifier: None,
                dashboard: None,
                revision: None,
            }),
            _ => Some(StorePeek {
                verifier: None,
                dashboard: Some(row["dashboard"].clone()),
                revision: None,
            }),
        };
        assert_eq!(
            u64::from(recovery_address(peek.as_ref()).port),
            row["port"].as_u64().unwrap(),
            "{name}"
        );
    }
}
