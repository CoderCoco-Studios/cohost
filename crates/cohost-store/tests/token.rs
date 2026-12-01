//! The control token, the bearer check, the session and listener keys and the units' state keys (STORE-TOK-001 to -004, STORE-STATE-001).
mod common;
use cohost_store::token::{
    BearerChecker, BearerResult, MIN_TOKEN_LENGTH, ears_listener_key, generate_token,
    make_verifier, make_verifier_with_salt, parse_verifier,
};
use common::*;
use serde_json::Value;
use std::sync::Arc;

const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEF";

// @spec STORE-TOK-001
#[test]
fn a_generated_token_is_43_characters_of_base64url() {
    let t = generate_token().unwrap();
    assert_eq!(t.len(), 43);
    assert!(
        t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    assert_ne!(t, generate_token().unwrap());
    assert_eq!(MIN_TOKEN_LENGTH, 32);
}

// @spec STORE-TOK-002
#[test]
fn the_verifier_is_scrypt_with_the_stated_parameters_and_matches_node_for_the_same_salt() {
    // Recorded from node:crypto: scryptSync(TOKEN, "0123456789abcdef", 32, {N: 32768, r: 8, p: 1, maxmem: 64 MiB}).
    let v = make_verifier_with_salt(TOKEN, b"0123456789abcdef").unwrap();
    assert_eq!(v.hash, "GYovQhiHvQRABg3edclt90f0suBP261bpJKXsWQ2XdA");
    assert_eq!(v.salt, "MDEyMzQ1Njc4OWFiY2RlZg");
    let json: Value = serde_json::from_str(&v.to_json()).unwrap();
    assert_eq!(json["alg"], "scrypt");
    assert_eq!(
        (json["N"].as_u64(), json["r"].as_u64(), json["p"].as_u64()),
        (Some(32768), Some(8), Some(1))
    );
    assert_eq!(json["maxmem"], 67_108_864);
    let fresh = make_verifier(TOKEN).unwrap();
    assert_ne!(fresh.salt, v.salt, "a new random salt each time");
    assert_eq!(parse_verifier(Some(&fresh.to_json())), Some(fresh));
    assert!(parse_verifier(Some("not json")).is_none());
    assert!(
        parse_verifier(Some(
            r#"{"alg":"md5","salt":"a","hash":"b","N":1,"r":1,"p":1}"#
        ))
        .is_none()
    );
    assert!(parse_verifier(None).is_none());
}

// @spec STORE-TOK-002
#[test]
fn the_ears_listener_key_is_the_hmac_of_the_trimmed_token_and_matches_node() {
    assert_eq!(
        ears_listener_key(TOKEN),
        "157bf096828deb3317a7c22a72e6fecb3d584b4e7c3fdb96aa7146d30c42b802"
    );
    assert_eq!(
        ears_listener_key(&format!("  {TOKEN}\n")),
        ears_listener_key(TOKEN)
    );
}

// @spec STORE-TOK-002
#[test]
fn setting_the_token_writes_the_verifier_the_session_key_and_the_listener_key_in_one_revision() {
    let e = env();
    let mut s = e.open();
    assert!(!s.has_verifier().unwrap());
    let err = s.set_token("too short").err().unwrap();
    assert_eq!(err.kind, "usage");
    assert!(err.message.contains("at least 32"), "{}", err.message);
    assert!(
        !err.message.contains("too short"),
        "the token is never named"
    );
    assert_eq!(s.revision().unwrap(), 0);
    let revision = s.set_token(&format!("  {TOKEN}  ")).unwrap();
    assert_eq!(revision, 1);
    assert!(s.has_verifier().unwrap());
    assert_eq!(s.session_key().unwrap().map(|k| k.len()), Some(32));
    assert_eq!(
        s.ears_listener_key().unwrap().as_deref(),
        Some(ears_listener_key(TOKEN).as_str())
    );
    // The token itself is stored nowhere.
    let dump = std::fs::read(e.data.join("store/cohost.db")).unwrap();
    assert!(!String::from_utf8_lossy(&dump).contains(TOKEN));
}

// @spec STORE-TOK-003
#[test]
fn a_bearer_value_is_checked_against_the_verifier_and_a_verified_one_is_remembered() {
    let e = env();
    let mut s = e.open();
    s.set_token(TOKEN).unwrap();
    let checker = BearerChecker::new();
    let text = s.verifier_text().unwrap();
    assert_eq!(
        checker.check(text.as_deref(), "wrong wrong wrong wrong wrong wrong wrong"),
        BearerResult::Bad
    );
    assert_eq!(checker.check(text.as_deref(), ""), BearerResult::Bad);
    assert_eq!(
        checker.check(None, TOKEN),
        BearerResult::Bad,
        "no verifier, nothing verifies"
    );
    assert_eq!(
        checker.computed(),
        1,
        "an empty value and a missing verifier run no scrypt"
    );
    assert_eq!(checker.check(text.as_deref(), TOKEN), BearerResult::Ok);
    assert_eq!(checker.computed(), 2);
    assert_eq!(checker.check(text.as_deref(), TOKEN), BearerResult::Ok);
    assert_eq!(checker.computed(), 2, "a remembered value skips scrypt");
    // A new verifier forgets what the old one verified.
    s.set_token("another token that is long enough to be accepted")
        .unwrap();
    let newer = s.verifier_text().unwrap();
    assert_eq!(checker.check(newer.as_deref(), TOKEN), BearerResult::Bad);
}

// @spec STORE-TOK-003
#[test]
fn one_check_runs_at_a_time_four_wait_and_a_fifth_waiter_is_busy() {
    let e = env();
    let mut s = e.open();
    s.set_token(TOKEN).unwrap();
    let text = s.verifier_text().unwrap();
    let checker = Arc::new(BearerChecker::new());
    let handles: Vec<_> = (0..9)
        .map(|i| {
            let (c, t) = (checker.clone(), text.clone());
            std::thread::spawn(move || {
                c.check(
                    t.as_deref(),
                    &format!("wrong value number {i} that is long enough"),
                )
            })
        })
        .collect();
    let results: Vec<BearerResult> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let busy = results.iter().filter(|r| **r == BearerResult::Busy).count();
    assert!(busy >= 1, "{results:?}");
    assert!(results.iter().all(|r| *r != BearerResult::Ok));
    assert!(
        checker.computed() <= 5,
        "at most one running and four waiting were computed: {}",
        checker.computed()
    );
}

// @spec STORE-TOK-003
#[test]
fn a_verified_bearer_restores_a_missing_listener_key() {
    let e = env();
    let mut s = e.open();
    s.set_token(TOKEN).unwrap();
    s.reset_credentials(&e.opts().notice.unwrap()).unwrap();
    assert!(s.ears_listener_key().unwrap().is_none());
    let checker = BearerChecker::new();
    assert_eq!(
        s.check_bearer(&checker, "not the token not the token not the token")
            .unwrap(),
        BearerResult::Bad
    );
    assert!(s.ears_listener_key().unwrap().is_none());
    assert_eq!(s.check_bearer(&checker, TOKEN).unwrap(), BearerResult::Ok);
    assert_eq!(
        s.ears_listener_key().unwrap().as_deref(),
        Some(ears_listener_key(TOKEN).as_str())
    );
}

// @spec STORE-TOK-004
#[test]
fn the_session_key_is_read_again_when_the_revision_changed() {
    let e = env();
    let mut s = e.open();
    s.set_token(TOKEN).unwrap();
    let first = s.session_key().unwrap().unwrap();
    assert_eq!(s.session_key().unwrap().unwrap(), first);
    s.set_token("another token that is long enough to be accepted")
        .unwrap();
    assert_ne!(
        s.session_key().unwrap().unwrap(),
        first,
        "a token set while the dashboard runs ends every session"
    );
}

// @spec STORE-STATE-001
#[test]
fn a_unit_state_key_is_created_once_and_kept() {
    let e = env();
    let mut s = e.open();
    let a = s.state_key("chat").unwrap();
    assert_eq!(s.state_key("chat").unwrap(), a);
    assert_ne!(s.state_key("avatar").unwrap(), a);
    drop(s);
    assert_eq!(e.open().state_key("chat").unwrap(), a);
}
