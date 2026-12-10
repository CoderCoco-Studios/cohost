//! Config recovery mode's handler, the cases a review of slice 7a found: what a value that holds a lone surrogate does, which failures
//! of the store are a 400 and which a 500, when recovery mode is left after a failed answer, and which etag text counts. Ported from the
//! behavior of `services/dashboard/src/recovery.ts` (DASH-HOST-RCV-004 to -028) with the rules of the crate (DSRV-RCV-001 to -009).
//!
//! Every store, key file, backup, lock directory and workspace root is in a fresh temporary directory and handed to the handler; a test
//! that breaks the store breaks that copy only. Every secret is the plainly fake `test-value-1`.
mod common;
mod recovery_site;
use axum::body::Body;
use axum::http::Request;
use cohost_config::schema::engine::UNPAIRED_SURROGATE;
use cohost_dashboard::recovery::Recovery;
use cohost_store::paths::store_file;
use cohost_store::store::{StoreChange, peek_store};
use common::*;
use recovery_site::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use tracing::instrument::WithSubscriber;

/// `POST /recovery/<op>` with the control token and `body` as the bytes of the request, which may spell a lone surrogate.
async fn post_text(site: &Site, op: &str, body: &str) -> Resp {
    let a = auth();
    site.post_with(op, body.as_bytes(), &[(a[0].0, a[0].1.as_str())])
        .await
}

fn etag_of(state: &Value) -> String {
    state["etag"].as_str().unwrap().to_string()
}

fn backups_of(state: &Value) -> Value {
    state["backups"].clone()
}

// @spec DASH-HOST-RCV-005, DSRV-RCV-009
#[tokio::test]
async fn a_lone_surrogate_in_a_value_that_is_set_is_refused_by_the_store_as_the_settings_routes_refuse_it_and_nothing_is_stored()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let etag = etag_of(&site.state().await);
    let before = site.db();

    let lone = post_text(
        &site,
        "set",
        &format!(r#"{{"etag":"{etag}","path":"llm.model","value":"\ud800"}}"#),
    )
    .await;
    assert_eq!(lone.status, 400, "{lone:?}");
    assert_eq!(
        json_of(&lone),
        json!({"ok": false, "issues": [{"path": "llm.model", "message": UNPAIRED_SURROGATE}]})
    );
    assert!(
        !lone.text().contains('\u{fffd}'),
        "never U+FFFD in an answer: {lone:?}"
    );
    assert_eq!(site.db(), before, "U+FFFD is not stored in its place");

    // Inside a structure, the same text reaches the store the same way.
    let inside = post_text(
        &site,
        "set",
        &format!(r#"{{"etag":"{etag}","path":"llm.model","value":["\ud800"]}}"#),
    )
    .await;
    assert_eq!(inside.status, 400, "{inside:?}");
    assert_eq!(site.db(), before);

    // A name that holds one is no key, and the refusal says the name as it was sent.
    let named = post_text(
        &site,
        "set",
        &format!(r#"{{"etag":"{etag}","path":"llm.\ud800","value":"x"}}"#),
    )
    .await;
    assert_eq!(named.status, 400, "{named:?}");
    assert!(
        named.text().contains(r"llm.\ud800"),
        "the code unit, as JSON.stringify writes it: {named:?}"
    );
    assert!(!named.text().contains('\u{fffd}'), "{named:?}");
    assert_eq!(site.db(), before);

    // Echoed, compared and refused alike for the other members: an etag that holds one is no etag.
    let stale = post_text(
        &site,
        "set",
        r#"{"etag":"\ud800","path":"llm.model","value":"x"}"#,
    )
    .await;
    assert_eq!(stale.status, 409, "{stale:?}");
    assert_eq!(json_of(&stale), json!({"ok": false, "etag": etag}));
    assert_eq!(site.db(), before);

    // A pair is a character, which is stored as it is.
    let pair = post_text(
        &site,
        "set",
        &format!(r#"{{"etag":"{etag}","path":"llm.model","value":"😀"}}"#),
    )
    .await;
    assert_eq!(pair.status, 200, "{pair:?}");
    assert_eq!(site.section("llm")["model"], json!("\u{1F600}"));
    site.stop().await;
}

// @spec DASH-HOST-RCV-025, DSRV-RCV-009
#[tokio::test]
async fn an_import_text_that_holds_a_lone_surrogate_is_an_issue_of_the_file_writing_nothing_and_taking_no_backup()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let state = site.state().await;
    let before = site.db();
    let r = post_text(&site, "import", r#"{"text":"cohost_export: 1\n# \ud800"}"#).await;
    assert_eq!(r.status, 400, "{r:?}");
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "issues": [{"path": "(file)", "message": UNPAIRED_SURROGATE}]})
    );
    assert_eq!(site.db(), before);
    assert_eq!(
        backups_of(&site.state().await),
        backups_of(&state),
        "no backup"
    );
    site.stop().await;
}

/// An export of a store with one credential, sealed with `passphrase`.
fn sealed_export(passphrase: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_as(dir.path(), None, true, cohost_store::store::Profile::Other);
    let mut s = store.lock().unwrap();
    let mut secrets = BTreeMap::new();
    secrets.insert("llm.openai.api_key".to_string(), Some(FAKE.to_string()));
    s.write(
        &StoreChange {
            secrets: Some(secrets),
            ..Default::default()
        },
        &Default::default(),
    )
    .unwrap();
    cohost_store::codec::export_store(&s, Some(passphrase)).unwrap()
}

// @spec DASH-HOST-RCV-025, DSRV-RCV-009
#[tokio::test]
async fn a_passphrase_that_holds_a_lone_surrogate_is_the_passphrase_node_encodes_with_u_fffd_for_it()
 {
    // Node's UTF-8 encoding of a lone surrogate is the bytes of U+FFFD, so what opens in Node opens here, and only that.
    let text = sealed_export("test-passphrase-\u{fffd}");
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let before = site.db();
    let body = |p: &str| {
        format!(
            r#"{{"text":{},"passphrase":"{p}"}}"#,
            serde_json::to_string(&text).unwrap()
        )
    };
    let wrong = post_text(&site, "import", &body(r"test-passphrase-\ud800x")).await;
    assert_eq!(wrong.status, 400, "{wrong:?}");
    assert_eq!(site.db(), before);
    let ok = post_text(&site, "import", &body(r"test-passphrase-\ud800")).await;
    assert_eq!(ok.status, 200, "{ok:?}");
    assert_eq!(
        site.open().secret("llm.openai.api_key").unwrap().as_deref(),
        Some(FAKE)
    );
    site.assert_absent(&[FAKE, "test-passphrase-"], &[&wrong, &ok]);
    site.stop().await;
}

/// Breaks the store files under `data` the moment the handler is about to open the store for `op`, after the request's own check has
/// found the store usable: the open then fails with the store's own error.
fn damage_at(site: &Site, op: &'static str) {
    let data = site.paths.data.clone();
    site.rec.inject_fault(Arc::new(move |at| {
        if at == op {
            std::fs::write(store_file(&data), "broken ".repeat(1000)).unwrap();
        }
    }));
}

// @spec DASH-HOST-RCV-026, DSRV-RCV-006
#[tokio::test]
async fn a_store_that_cannot_be_opened_for_the_key_is_400_with_the_stores_message_as_it_is_for_a_key_it_refuses()
 {
    let mut recovery_key = String::new();
    let site = Site::start_with(Cause::MissingKey, Opts::default(), |s| {
        recovery_key = s.recovery_key().unwrap();
    })
    .await;
    damage_at(&site, "key");
    let r = site
        .post("key", &json!({"recoveryKey": recovery_key}))
        .await;
    assert_eq!(r.status, 400, "{r:?}");
    let j = json_of(&r);
    assert_eq!(j["ok"], false);
    let detail = j["detail"].as_str().unwrap_or_default();
    assert!(
        detail.starts_with("the settings store ") && detail.contains("damaged"),
        "{r:?}"
    );
    assert!(
        site.logged().iter().all(|(l, _)| *l < 50),
        "a refusal is no failed request: {:?}",
        site.logged()
    );
    let part = recovery_key.split(':').nth(1).unwrap().to_string();
    site.assert_absent(&[&part], &[&r]);
    site.stop().await;
}

/// The generic 500 and the logged `StoreError`, for a route whose open or call is no `try` in Node.
fn assert_failed_request(site: &Site, r: &Resp) {
    assert_eq!(r.status, 500, "{r:?}");
    assert_eq!(
        json_of(r),
        json!({"ok": false, "detail": "the request failed; the dashboard's log has the details"})
    );
    let errs: Vec<String> = site
        .log
        .entries()
        .iter()
        .filter(|e| e["level"] == 50)
        .map(|e| e["err"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].starts_with("StoreError: "), "{errs:?}");
    assert!(!r.text().contains("StoreError"), "{r:?}");
}

// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-024, DASH-HOST-RCV-027, DSRV-RCV-006
#[tokio::test]
async fn a_store_that_cannot_be_opened_for_set_reset_reset_all_or_discard_is_the_generic_500_as_in_node()
 {
    for op in ["set", "reset", "reset-all"] {
        let site = Site::start(Cause::Invalid, Opts::default()).await;
        let etag = etag_of(&site.state().await);
        damage_at(&site, op);
        let body = match op {
            "set" => json!({"etag": etag, "path": "llm.temperature", "value": "0.5"}),
            "reset" => json!({"etag": etag, "path": "llm.temperature"}),
            _ => json!({"etag": etag}),
        };
        let r = site.post(op, &body).await;
        assert_failed_request(&site, &r);
        assert_eq!(site.valid.count(), 0);
        site.stop().await;
    }
    let site = Site::start(Cause::MissingKey, Opts::default()).await;
    damage_at(&site, "discard");
    let r = site
        .post(
            "discard-credentials",
            &json!({"confirm": DISCARD_CONFIRMATION}),
        )
        .await;
    assert_failed_request(&site, &r);
    site.stop().await;
}

use cohost_dashboard::recovery::DISCARD_CONFIRMATION;

// @spec DSRV-RCV-002
#[tokio::test]
async fn recovery_mode_is_left_only_after_the_answer_is_sent_when_the_answer_is_the_500_of_a_failed_read_too()
 {
    let paths = broken(Cause::Invalid, true, |_| {});
    let first = peek_store(&paths.data).unwrap().revision.unwrap();
    let notices = Default::default();
    let valid = cohost_dashboard::recovery::Valid::new();
    let (deps, _, _) = deps_over(&paths, &Opts::default(), &notices, &valid);
    let rec: Arc<Recovery> = Recovery::new(deps);
    // The read of the revision that follows the write fails: the store is usable, and the answer cannot say so.
    let data = paths.data.clone();
    rec.inject_fault(Arc::new(move |at| {
        if at == "peek" && peek_store(&data).unwrap().revision.unwrap() != first {
            panic!("a read that fails");
        }
    }));
    let (dispatch, log) = logged_at(paths.dir.path(), Some("trace"));
    let a = auth();
    let req = Request::post("/recovery/reset-all")
        .header("content-type", "application/json")
        .header(a[0].0, a[0].1.as_str())
        .body(Body::from(json!({"etag": first.to_string()}).to_string()))
        .unwrap();
    let resp = rec
        .router()
        .oneshot(req)
        .with_subscriber(dispatch)
        .await
        .unwrap();
    assert_eq!(resp.status(), 500, "{resp:?}");
    // The answer exists but has not been sent: however long the runtime runs, recovery mode is not left.
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(valid.count(), 0, "left before the 500 was sent");
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"ok": false, "detail": "the request failed; the dashboard's log has the details"})
    );
    tokio::time::timeout(Duration::from_secs(20), valid.wait())
        .await
        .expect("recovery mode is left once the body has ended");
    assert_eq!(valid.count(), 1);
    assert!(
        log.entries().iter().any(|e| e["level"] == 50),
        "{}",
        log.text()
    );
}

// @spec DSRV-RTE-033, DASH-HOST-RCV-004
#[tokio::test]
async fn an_etag_is_the_revision_as_digits_alone_a_signed_or_padded_one_is_stale() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let state = site.state().await;
    let etag = etag_of(&state);
    let before = site.db();
    for text in [
        format!("+{etag}"),
        format!("0{etag}"),
        format!("{etag} "),
        format!("-{etag}"),
    ] {
        let r = site
            .post(
                "set",
                &json!({"etag": text, "path": "llm.model", "value": "x"}),
            )
            .await;
        assert_eq!(r.status, 409, "{text:?}: {r:?}");
        assert_eq!(json_of(&r), json!({"ok": false, "etag": etag}), "{text:?}");
    }
    assert_eq!(site.db(), before);
    site.stop().await;
}
