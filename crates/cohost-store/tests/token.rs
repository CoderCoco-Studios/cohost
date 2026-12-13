//! The control token, the bearer check, the session and listener keys and the units' state keys (STORE-TOK-001 to -004, STORE-STATE-001).
mod common;
use cohost_store::token::{
    BearerChecker, BearerResult, MIN_TOKEN_LENGTH, NewToken, ears_listener_key, generate_token,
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
    let err = s.set_token(NewToken::Given("too short")).err().unwrap();
    assert_eq!(err.kind, "usage");
    assert!(err.message.contains("at least 32"), "{}", err.message);
    assert!(
        !err.message.contains("too short"),
        "the token is never named"
    );
    assert_eq!(s.revision().unwrap(), 0);
    assert_eq!(
        s.set_token(NewToken::Given(&format!("  {TOKEN}  ")))
            .unwrap(),
        None
    );
    assert_eq!(s.revision().unwrap(), 1, "one transaction, one revision");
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

/// Every row and file a token write must leave alone, as raw bytes: the `secrets` rows, the `keys.state:<unit>` rows, the sections,
/// the documents and the key file.
fn untouched_by_a_token(e: &Env) -> Vec<Vec<u8>> {
    let c = raw(e);
    let mut found = vec![std::fs::read(&e.key).unwrap()];
    for sql in [
        "SELECT path || '|' || hex(nonce) || hex(tag) || hex(ciphertext) || key_id || updated_at FROM secrets ORDER BY path",
        "SELECT name || '|' || hex(nonce) || hex(tag) || hex(ciphertext) || key_id || updated_at FROM keys WHERE name LIKE 'state:%' ORDER BY name",
        "SELECT path || '|' || doc || updated_at FROM sections ORDER BY path",
        "SELECT name || '|' || body || updated_at FROM documents ORDER BY name",
        "SELECT key || '|' || value FROM meta WHERE key NOT IN ('token_verifier', 'revision') ORDER BY key",
    ] {
        let mut stmt = c.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
        found.extend(rows.map(|r| r.unwrap().into_bytes()));
    }
    found
}

// @spec STORE-TOK-001
#[test]
fn a_generated_token_is_returned_once_by_the_write_that_set_it_and_a_given_one_to_nobody() {
    let e = env();
    let mut s = e.open();
    let made = s.set_token(NewToken::Generated).unwrap().unwrap();
    assert_eq!(made.len(), 43, "32 random bytes in base64url");
    assert!(
        made.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    let checker = BearerChecker::new();
    assert_eq!(s.check_bearer(&checker, &made).unwrap(), BearerResult::Ok);
    assert_eq!(
        s.ears_listener_key().unwrap().as_deref(),
        Some(ears_listener_key(&made).as_str())
    );
    let again = s.set_token(NewToken::Generated).unwrap().unwrap();
    assert_ne!(again, made, "a new token each time");
    assert_eq!(s.check_bearer(&checker, &made).unwrap(), BearerResult::Bad);
    // A caller's own token is set, trimmed, and returned to nobody.
    assert_eq!(
        s.set_token(NewToken::Given(&format!(" {TOKEN}\n")))
            .unwrap(),
        None
    );
    assert_eq!(s.check_bearer(&checker, TOKEN).unwrap(), BearerResult::Ok);
    // One shorter than 32 characters after trimming is refused, never named, and nothing changes.
    let before = (s.revision().unwrap(), s.verifier_text().unwrap());
    let short = format!("   {}   ", "s".repeat(31));
    let err = s.set_token(NewToken::Given(&short)).err().unwrap();
    assert_eq!(err.kind, "usage");
    assert!(!err.message.contains("sss"), "{}", err.message);
    assert!(!format!("{:?}", NewToken::Given(TOKEN)).contains(TOKEN));
    assert_eq!((s.revision().unwrap(), s.verifier_text().unwrap()), before);
    assert_eq!(s.check_bearer(&checker, TOKEN).unwrap(), BearerResult::Ok);
    // Neither token is stored anywhere.
    drop(s);
    let dump = String::from_utf8_lossy(&std::fs::read(e.data.join("store/cohost.db")).unwrap())
        .into_owned();
    for t in [made.as_str(), again.as_str(), TOKEN] {
        assert!(!dump.contains(t));
    }
}

// @spec STORE-TOK-008
#[test]
fn a_new_token_replaces_the_verifier_the_session_key_and_the_listener_key_and_nothing_else() {
    let e = env();
    let mut s = e.open();
    let mut c = change_sections(serde_json::json!({"logging": {"level": "debug"}}));
    c.personality = Some(Some("# Coco\n".into()));
    c.secrets = Some(
        [
            ("llm.claude.api_key".to_string(), Some("sk-1".to_string())),
            ("chat.youtube.api_key".to_string(), Some("yt-1".to_string())),
        ]
        .into(),
    );
    assert!(matches!(
        s.write(&c, &cohost_store::store::WriteOptions::default())
            .unwrap(),
        cohost_store::store::WriteResult::Committed { .. }
    ));
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    let state = (
        s.state_key("memory").unwrap(),
        s.state_key("cortex").unwrap(),
    );
    let (verifier, session, listener) = (
        s.verifier_text().unwrap(),
        s.session_key().unwrap().unwrap(),
        s.ears_listener_key().unwrap().unwrap(),
    );
    let (kept, revision) = (untouched_by_a_token(&e), s.revision().unwrap());
    assert!(kept.len() >= 11, "{}", kept.len());

    const NEXT: &str = "another control token, long enough to be accepted";
    s.set_token(NewToken::Given(NEXT)).unwrap();
    assert_eq!(s.revision().unwrap(), revision + 1, "one transaction");
    assert_ne!(s.verifier_text().unwrap(), verifier);
    assert_ne!(s.session_key().unwrap().unwrap(), session);
    assert_ne!(s.ears_listener_key().unwrap().unwrap(), listener);
    assert_eq!(
        s.ears_listener_key().unwrap().unwrap(),
        ears_listener_key(NEXT)
    );
    let checker = BearerChecker::new();
    assert_eq!(s.check_bearer(&checker, TOKEN).unwrap(), BearerResult::Bad);
    assert_eq!(s.check_bearer(&checker, NEXT).unwrap(), BearerResult::Ok);
    // Every credential, state key, setting and document and the master key are as they were, byte for byte.
    assert_eq!(untouched_by_a_token(&e), kept);
    assert_eq!(
        (
            s.state_key("memory").unwrap(),
            s.state_key("cortex").unwrap()
        ),
        state
    );
    assert_eq!(
        s.secret("llm.claude.api_key").unwrap().as_deref(),
        Some("sk-1")
    );
    // The same holds for a generated token.
    s.set_token(NewToken::Generated).unwrap().unwrap();
    assert_eq!(untouched_by_a_token(&e), kept);
    let names: Vec<String> = raw(&e)
        .prepare("SELECT name FROM keys ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        names,
        ["ears-listener", "session", "state:cortex", "state:memory"]
    );
}

// @spec STORE-TOK-007
#[test]
fn the_listener_key_is_read_without_changing_or_logging_anything_and_none_is_reported_as_none() {
    let e = env();
    let mut s = e.open();
    assert_eq!(
        s.ears_listener_key().unwrap(),
        None,
        "no token was ever set"
    );
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    drop(s);
    // The read changes no row and no file: the store's files are the same bytes, and the revision stands.
    let mut o = e.opts();
    let warned = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let w = warned.clone();
    o.warn = Some(Box::new(move |m| w.borrow_mut().push(m.to_string())));
    let mut s = cohost_store::store::Store::open(&o).unwrap();
    warned.borrow_mut().clear();
    let files = |e: &Env| {
        let dir = e.data.join("store");
        let mut found: Vec<(String, Vec<u8>)> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|f| f.unwrap())
            .filter(|f| {
                f.file_type().unwrap().is_file()
                    && !f.file_name().to_string_lossy().ends_with("-shm")
            })
            .map(|f| {
                (
                    f.file_name().to_string_lossy().into_owned(),
                    std::fs::read(f.path()).unwrap(),
                )
            })
            .collect();
        found.sort();
        found
    };
    let (before, revision) = (files(&e), s.revision().unwrap());
    for _ in 0..3 {
        assert_eq!(
            s.ears_listener_key().unwrap().as_deref(),
            Some(ears_listener_key(TOKEN).as_str())
        );
    }
    assert_eq!((files(&e), s.revision().unwrap()), (before, revision));
    assert!(warned.borrow().is_empty(), "{:?}", warned.borrow());
    // After the credentials are reset none is stored, until a bearer check that succeeds.
    s.reset_credentials().unwrap();
    let revision = s.revision().unwrap();
    assert_eq!(s.ears_listener_key().unwrap(), None);
    assert_eq!(s.revision().unwrap(), revision);
}

// @spec STORE-TOK-003
#[test]
fn a_bearer_value_is_checked_against_the_verifier_and_a_verified_one_is_remembered() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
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
    s.set_token(NewToken::Given(
        "another token that is long enough to be accepted",
    ))
    .unwrap();
    let newer = s.verifier_text().unwrap();
    assert_eq!(checker.check(newer.as_deref(), TOKEN), BearerResult::Bad);
}

// @spec STORE-TOK-003
#[test]
fn one_check_runs_at_a_time_four_wait_and_a_fifth_waiter_is_busy() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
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

/// Submits a check and returns where its answer arrives, with the thread that gave it.
fn submitted(
    checker: &Arc<BearerChecker>,
    verifier: &Option<String>,
    value: &str,
) -> std::sync::mpsc::Receiver<(
    Result<BearerResult, cohost_store::error::StoreError>,
    std::thread::ThreadId,
)> {
    let (tx, rx) = std::sync::mpsc::channel();
    checker.submit(verifier.clone(), value.to_string(), move |r| {
        let _ = tx.send((r, std::thread::current().id()));
    });
    rx
}

// @spec STORE-TOK-006, STORE-TOK-003
#[test]
fn submitted_checks_run_in_order_on_one_thread_of_the_checker_and_a_sixth_is_busy_at_once() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    let text = s.verifier_text().unwrap();
    let checker = Arc::new(BearerChecker::new());
    let order = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (tx, rx) = std::sync::mpsc::channel();
    for i in 0..5 {
        let (order, tx) = (order.clone(), tx.clone());
        checker.submit(
            text.clone(),
            format!("wrong value number {i} that is long enough"),
            move |r| {
                order.lock().unwrap().push(i);
                let _ = tx.send((r, std::thread::current().id()));
            },
        );
    }
    // The sixth finds one running and four waiting: it is answered before `submit` returns, on the caller's thread.
    let sixth = submitted(&checker, &text, "wrong value number 5 that is long enough");
    let (r, thread) = sixth.try_recv().expect("answered at once");
    assert_eq!(r.unwrap(), BearerResult::Busy);
    assert_eq!(thread, std::thread::current().id());
    let answers: Vec<_> = (0..5).map(|_| rx.recv().unwrap()).collect();
    assert!(
        answers
            .iter()
            .all(|(r, _)| *r.as_ref().unwrap() == BearerResult::Bad)
    );
    assert!(
        answers
            .iter()
            .all(|(_, t)| *t == answers[0].1 && *t != std::thread::current().id()),
        "one thread, and not the caller's"
    );
    assert_eq!(*order.lock().unwrap(), vec![0, 1, 2, 3, 4]);
    assert_eq!(checker.computed(), 5);
    // The line drains, and a value that needs no computation is answered on the caller's thread.
    let (r, _) = submitted(&checker, &text, TOKEN).recv().unwrap();
    assert_eq!(r.unwrap(), BearerResult::Ok);
    let (r, thread) = submitted(&checker, &text, TOKEN).try_recv().unwrap();
    assert_eq!(r.unwrap(), BearerResult::Ok);
    assert_eq!(thread, std::thread::current().id());
    let (r, thread) = submitted(&checker, &None, TOKEN).try_recv().unwrap();
    assert_eq!(r.unwrap(), BearerResult::Bad);
    assert_eq!(thread, std::thread::current().id());
    assert_eq!(checker.computed(), 6);
}

// @spec STORE-TOK-006
#[test]
fn the_checkers_thread_ends_when_no_check_is_left_and_starts_again_for_the_next() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    let text = s.verifier_text().unwrap();
    let checker = Arc::new(BearerChecker::new());
    assert!(!checker.working(), "no thread before the first check");
    let first = submitted(&checker, &text, "a wrong value that is long enough, one");
    assert!(checker.working());
    let (_, a) = first.recv().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while checker.working() {
        assert!(
            std::time::Instant::now() < deadline,
            "the thread ends with its last check"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let (r, b) = submitted(&checker, &text, "a wrong value that is long enough, two")
        .recv()
        .unwrap();
    assert_eq!(r.unwrap(), BearerResult::Bad);
    assert_ne!(b, std::thread::current().id());
    let _ = a;
}

// @spec STORE-TOK-006
#[test]
fn a_panic_while_a_check_is_answered_leaves_the_next_check_answered() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    let text = s.verifier_text().unwrap();
    let checker = Arc::new(BearerChecker::new());
    checker.submit(
        text.clone(),
        "a wrong value that is long enough, one".to_string(),
        |_| panic!("the answer's receiver failed"),
    );
    let (r, _) = submitted(&checker, &text, "a wrong value that is long enough, two")
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the second check is answered");
    assert_eq!(r.unwrap(), BearerResult::Bad);
}

// @spec STORE-TOK-006
#[test]
fn a_stopped_checker_answers_its_waiting_checks_and_every_later_one_closed() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    let text = s.verifier_text().unwrap();
    let checker = Arc::new(BearerChecker::new());
    let pending: Vec<_> = (0..5)
        .map(|i| {
            submitted(
                &checker,
                &text,
                &format!("wrong value number {i} that is long enough"),
            )
        })
        .collect();
    checker.stop();
    assert!(!checker.working(), "stop returns when the thread has ended");
    let answers: Vec<_> = pending.iter().map(|rx| rx.try_recv().unwrap().0).collect();
    assert!(
        answers.iter().all(|r| match r {
            Ok(r) => *r == BearerResult::Bad,
            Err(e) => e.kind == "closed",
        }),
        "{answers:?}"
    );
    assert!(
        answers[4].as_ref().is_err_and(|e| e.kind == "closed"),
        "a check still waiting was not computed"
    );
    assert!(checker.computed() <= 1, "{}", checker.computed());
    let (r, _) = submitted(&checker, &text, "a wrong value that is long enough, six")
        .try_recv()
        .unwrap();
    assert_eq!(r.unwrap_err().kind, "closed");
    checker.stop();
}

// @spec STORE-TOK-003
#[test]
fn a_verified_bearer_restores_a_missing_listener_key() {
    let e = env();
    let mut s = e.open();
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    s.reset_credentials().unwrap();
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
    s.set_token(NewToken::Given(TOKEN)).unwrap();
    let first = s.session_key().unwrap().unwrap();
    assert_eq!(s.session_key().unwrap().unwrap(), first);
    s.set_token(NewToken::Given(
        "another token that is long enough to be accepted",
    ))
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
