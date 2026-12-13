//! Config recovery mode's handler over a settings store that cannot be used. Ported from `services/dashboard/test/recovery.test.ts`
//! (DASH-HOST-RCV-003 to -028) with the rules of the crate (DSRV-RCV-001 to -009). Every test builds its store, key file, backups
//! directory, lifecycle lock directory and UI directory in a fresh temporary directory and hands the handler those paths: no code under
//! test resolves a default location, the stack is a scripted `StopAll` and every secret is the plainly fake `test-value-1`.
mod common;
mod recovery_site;
use cohost_dashboard::recovery::{
    DISCARD_CONFIRMATION, KEY_ELSEWHERE_DETAIL, RecoveryAddress, UNGATED_DETAIL, recovery_address,
};
use cohost_store::store::{StoreChange, StorePeek};
use common::*;
use recovery_site::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;
use tracing::instrument::WithSubscriber;

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

fn paths_of(v: &Value) -> Vec<String> {
    v["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| s(p, "path"))
        .collect()
}

fn revision(site: &Site) -> i64 {
    cohost_store::store::peek_store(&site.paths.data)
        .unwrap()
        .revision
        .unwrap()
}

/// Waits for the leave hook to have been called, bounded.
async fn left(site: &Site) {
    tokio::time::timeout(Duration::from_secs(20), site.valid.wait())
        .await
        .expect("recovery mode was left");
}

// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-012
#[tokio::test]
async fn get_recovery_with_invalid_settings_lists_every_failing_key_the_actions_and_the_backups_and_writes_nothing()
 {
    let site = Site::start_with(Cause::Invalid, Opts::default(), |s| {
        s.backup(None).unwrap();
    })
    .await;
    let before = site.db();
    let r = site.get("/recovery").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    let st = json_of(&r);
    assert_eq!(st["active"], true);
    assert_eq!(st["cause"], "invalid-settings");
    assert_eq!(s(&st, "etag"), revision(&site).to_string());
    assert_eq!(st["gated"], true);
    let backups = cohost_store::store::list_backups(&site.paths.data);
    assert_eq!(backups.len(), 1);
    assert_eq!(
        st["backups"],
        json!([{"name": backups[0].name, "time": backups[0].time}])
    );
    let mut got = paths_of(&st);
    got.sort();
    assert_eq!(got, ["llm.retired_key", "llm.temperature"]);
    let by = |p: &str| {
        st["problems"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["path"] == p)
            .unwrap()
            .clone()
    };
    assert_eq!(
        by("llm.temperature")["actions"],
        json!({"set": true, "reset": true})
    );
    assert_eq!(by("llm.temperature")["section"]["path"], "llm");
    assert!(by("llm.temperature")["section"]["title"].is_string());
    assert_eq!(
        by("llm.retired_key")["actions"],
        json!({"set": false, "reset": true}),
        "a key the schema does not define is only reset"
    );
    for p in st["problems"].as_array().unwrap() {
        assert_eq!(p["sensitive"], false);
    }
    // The members of a problem, in the order the Node handler writes them.
    let first = by("llm.temperature");
    let keys: Vec<&String> = first.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["path", "message", "sensitive", "section", "actions"]);
    let top: Vec<&String> = st.as_object().unwrap().keys().collect();
    assert_eq!(
        top,
        ["active", "cause", "etag", "problems", "backups", "gated"]
    );
    assert_eq!(site.db(), before, "a read writes nothing");
    assert_eq!(site.valid.count(), 0);
    site.stop().await;
}

// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-028
#[tokio::test]
async fn a_readable_store_that_holds_no_verifier_is_not_gated_and_every_write_but_the_owners_is_409_naming_the_apps_window()
 {
    let site = Site::start(
        Cause::Invalid,
        Opts {
            token: false,
            ..Opts::default()
        },
    )
    .await;
    let st = site.state().await;
    assert_eq!(st["cause"], "invalid-settings");
    assert_eq!(st["gated"], false, "no verifier to check a bearer against");
    let before = site.db();
    let r = site.post("reset-all", &json!({"etag": st["etag"]})).await;
    assert_eq!(r.status, 409);
    assert_eq!(json_of(&r), json!({"ok": false, "detail": UNGATED_DETAIL}));
    assert_eq!(site.db(), before);
    // The owner session needs no token: it repairs the store, which then holds no token and is set up.
    let r = site
        .post_as_owner("reset-all", &json!({"etag": st["etag"]}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json_of(&r)["valid"], true);
    site.stop().await;
}

// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-028
#[tokio::test]
async fn each_other_cause_is_one_problem_with_no_path_and_no_action() {
    let damaged = Site::start(Cause::Damaged, Opts::default()).await;
    let st = damaged.state().await;
    assert_eq!(st["cause"], "damaged-store");
    assert!(
        st.get("etag").is_none(),
        "no etag while the store cannot be read"
    );
    assert_eq!(st["gated"], false, "the verifier cannot be read");
    assert_eq!(st["problems"].as_array().unwrap().len(), 1);
    let mut p = st["problems"][0].clone();
    p["message"] = json!("");
    assert_eq!(
        p,
        json!({"path": "", "message": "", "sensitive": false, "actions": {"set": false, "reset": false}})
    );
    damaged.stop().await;

    let newer = Site::start(Cause::Newer, Opts::default()).await;
    let st = newer.state().await;
    assert_eq!(st["cause"], "newer-store");
    assert_eq!(st["gated"], true);
    assert_eq!(st["problems"].as_array().unwrap().len(), 1);
    assert!(s(&st["problems"][0], "message").contains("git pull"));
    assert_eq!(
        st["problems"][0]["actions"],
        json!({"set": false, "reset": false})
    );
    newer.stop().await;

    let key = Site::start(Cause::MissingKey, Opts::default()).await;
    let st = key.state().await;
    assert_eq!(st["cause"], "missing-key");
    assert_eq!(st["gated"], true);
    assert!(st["etag"].is_string());
    assert_eq!(st["problems"].as_array().unwrap().len(), 1);
    assert_eq!(st["problems"][0]["path"], "");
    key.stop().await;
}

// @spec DASH-HOST-RCV-005, DASH-HOST-RCV-009, DASH-HOST-RCV-012, DASH-HOST-RCV-015, DSRV-RCV-009
#[tokio::test]
async fn set_writes_the_one_key_reads_typed_text_as_yaml_and_answers_the_fresh_problem_list() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let st = site.state().await;
    let etag: i64 = s(&st, "etag").parse().unwrap();
    let before = site.db();
    let stale = site
        .post(
            "set",
            &json!({"etag": (etag + 7).to_string(), "path": "llm.temperature", "value": "1"}),
        )
        .await;
    assert_eq!(stale.status, 409);
    assert_eq!(json_of(&stale), json!({"ok": false, "etag": st["etag"]}));
    let refused = site
        .post(
            "set",
            &json!({"etag": st["etag"], "path": "llm.temperature", "value": FAKE}),
        )
        .await;
    assert_eq!(refused.status, 400, "the key's schema refuses it");
    assert!(
        json_of(&refused)["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["path"] == "llm.temperature")
    );
    let too_big = site
        .post(
            "set",
            &json!({"etag": st["etag"], "path": "llm.temperature", "value": "50"}),
        )
        .await;
    assert_eq!(too_big.status, 400);
    assert_eq!(site.db(), before, "a refusal writes nothing");
    let ok = site
        .post(
            "set",
            &json!({"etag": st["etag"], "path": "llm.temperature", "value": "0.5"}),
        )
        .await;
    assert_eq!(ok.status, 200);
    let j = json_of(&ok);
    assert_eq!(j["ok"], true);
    assert_eq!(s(&j, "etag"), (etag + 1).to_string());
    assert_eq!(paths_of(&j), ["llm.retired_key"]);
    assert_eq!(j["valid"], false);
    assert!(j.get("moved").is_none());
    let order: Vec<&String> = j.as_object().unwrap().keys().collect();
    assert_eq!(order, ["ok", "etag", "problems", "valid"]);
    assert_eq!(
        site.section("llm")["temperature"],
        json!(0.5),
        "the YAML text became a number"
    );
    let infos = site.infos();
    assert!(
        infos.contains(&"config recovery: set llm.temperature".to_string()),
        "{infos:?}"
    );
    assert!(
        infos.contains(&"config recovery: 1 problem remains".to_string()),
        "{infos:?}"
    );
    assert!(!site.log.text().contains("0.5"), "no value in the log");
    site.assert_absent(&[FAKE], &[&refused]);
    assert_eq!(site.state().await["problems"].as_array().unwrap().len(), 1);
    assert_eq!(site.valid.count(), 0);
    site.stop().await;
}

// @spec DASH-HOST-RCV-005, DSRV-RCV-009
#[tokio::test]
async fn a_string_value_that_is_set_is_in_no_answer_and_no_log_line() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let st = site.state().await;
    let r = site
        .post(
            "set",
            &json!({"etag": st["etag"], "path": "llm.model", "value": FAKE}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        site.section("llm")["model"],
        json!(FAKE),
        "the value was stored"
    );
    site.assert_absent(&[FAKE], &[&r]);
    assert!(
        site.infos()
            .contains(&"config recovery: set llm.model".to_string())
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-006, DASH-HOST-RCV-009, DASH-HOST-RCV-011, DASH-HOST-RCV-015, DSRV-RCV-002
#[tokio::test]
async fn reset_removes_the_key_a_path_that_is_no_problem_is_400_and_the_last_fix_answers_valid_and_leaves()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let st = site.state().await;
    let before = site.db();
    assert_eq!(
        site.post("reset", &json!({"etag": st["etag"], "path": "llm.model"}))
            .await
            .status,
        400,
        "no problem at this path"
    );
    assert_eq!(site.db(), before);
    let first = site
        .post(
            "reset",
            &json!({"etag": st["etag"], "path": "llm.retired_key"}),
        )
        .await;
    assert_eq!(first.status, 200);
    assert_eq!(json_of(&first)["valid"], false);
    let st = site.state().await;
    let last = site
        .post(
            "reset",
            &json!({"etag": st["etag"], "path": "llm.temperature"}),
        )
        .await;
    assert_eq!(last.status, 200);
    let j = json_of(&last);
    assert_eq!(j["valid"], true);
    assert_eq!(j["problems"], json!([]));
    left(&site).await;
    assert_eq!(
        site.valid.count(),
        1,
        "recovery mode is left once the answer is sent"
    );
    let llm = site.section("llm");
    assert!(llm.get("retired_key").is_none());
    assert!(llm.get("temperature").is_none());
    let infos = site.infos();
    assert!(infos.contains(&"config recovery: reset llm.retired_key".to_string()));
    assert!(
        infos.contains(
            &"config recovery: the settings store can be used; leaving config recovery mode"
                .to_string()
        )
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-007, DASH-HOST-RCV-009, DASH-HOST-RCV-015
#[tokio::test]
async fn reset_all_removes_every_failing_key_in_one_store_write_and_answers_valid() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let st = site.state().await;
    let r = site.post("reset-all", &json!({"etag": st["etag"]})).await;
    assert_eq!(r.status, 200);
    let j = json_of(&r);
    assert_eq!(j["valid"], true);
    assert_eq!(
        s(&j, "etag"),
        (s(&st, "etag").parse::<i64>().unwrap() + 1).to_string(),
        "one write"
    );
    assert!(
        site.infos()
            .contains(&"config recovery: reset all (2 keys)".to_string())
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-003, DSRV-HTTP-009
#[tokio::test]
async fn every_recovery_write_passes_the_gate_401_with_no_token_writing_nothing() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let st = site.state().await;
    let before = site.db();
    let bodies = [
        (
            "set",
            json!({"etag": st["etag"], "path": "llm.temperature", "value": "1"}),
        ),
        (
            "reset",
            json!({"etag": st["etag"], "path": "llm.temperature"}),
        ),
        ("reset-all", json!({"etag": st["etag"]})),
    ];
    for (op, body) in &bodies {
        let refused = site.post_with(op, body.to_string().as_bytes(), &[]).await;
        assert_eq!(refused.status, 401, "{op}");
        assert_eq!(
            refused.header("www-authenticate").as_deref(),
            Some("Bearer")
        );
        assert_eq!(json_of(&refused)["ok"], false);
        assert_eq!(
            refused.header("content-type").as_deref(),
            Some("application/json")
        );
        let wrong = site
            .post_with(
                op,
                body.to_string().as_bytes(),
                &[("authorization", "Bearer wrong")],
            )
            .await;
        assert_eq!(wrong.status, 401, "{op}");
    }
    assert_eq!(site.db(), before);
    assert_eq!(
        site.post("reset-all", &json!({"etag": st["etag"]}))
            .await
            .status,
        200
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-003, DASH-HOST-RCV-004
#[tokio::test]
async fn an_entry_of_a_sensitive_list_is_marked_sensitive_like_the_list_and_setting_it_is_gated() {
    let site = Site::start_with(Cause::Invalid, Opts::default(), |s| {
        s.set_key(
            "dashboard.allowed_hosts",
            &json!(["streampc"]),
            &Default::default(),
        )
        .unwrap();
    })
    .await;
    let data = site.paths.data.clone();
    let mut dash = site.section("dashboard");
    dash["allowed_hosts"] = json!([5]);
    raw_section(&data, "dashboard", &dash);
    let st = site.state().await;
    let entry = st["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["path"] == "dashboard.allowed_hosts[0]")
        .unwrap_or_else(|| panic!("{st}"))
        .clone();
    assert_eq!(entry["sensitive"], true);
    assert_eq!(entry["actions"], json!({"set": true, "reset": true}));
    let body =
        json!({"etag": st["etag"], "path": "dashboard.allowed_hosts[0]", "value": "streampc"});
    assert_eq!(
        site.post_with("set", body.to_string().as_bytes(), &[])
            .await
            .status,
        401
    );
    let ok = site.post("set", &body).await;
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(
        site.section("dashboard")["allowed_hosts"],
        json!(["streampc"])
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-005
#[tokio::test]
async fn paths_that_name_an_objects_own_properties_are_refused_never_a_500() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let st = site.state().await;
    let before = site.db();
    for path in ["__proto__", "constructor", "llm.toString", "llm.__proto__"] {
        let set = site
            .post(
                "set",
                &json!({"etag": st["etag"], "path": path, "value": "x"}),
            )
            .await;
        assert!(
            set.status == 400 || set.status == 409,
            "{path}: {}",
            set.status
        );
        let reset = site
            .post("reset", &json!({"etag": st["etag"], "path": path}))
            .await;
        assert_eq!(reset.status, 400, "{path}");
    }
    assert_eq!(site.db(), before);
    site.stop().await;
}

// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-012
#[tokio::test]
async fn a_write_that_does_not_apply_to_the_cause_is_409_and_a_body_that_is_no_json_object_is_400()
{
    let site = Site::start(Cause::MissingKey, Opts::default()).await;
    let before = site.db();
    let st = site.state().await;
    let r = site
        .post(
            "set",
            &json!({"etag": st["etag"], "path": "llm.temperature", "value": "1"}),
        )
        .await;
    assert_eq!(r.status, 409);
    assert!(s(&json_of(&r), "detail").contains("missing key"));
    let a = auth();
    let bad = site
        .post_with("key", b"[1]", &[(a[0].0, a[0].1.as_str())])
        .await;
    assert_eq!(bad.status, 400);
    assert_eq!(
        json_of(&bad),
        json!({"ok": false, "issues": [{"path": "", "message": "the body is not a JSON object"}]})
    );
    assert_eq!(site.db(), before);
    site.stop().await;
}

// @spec DASH-HOST-RCV-024, DASH-HOST-RCV-009
#[tokio::test]
async fn restore_replaces_the_store_with_a_listed_backup_a_name_not_listed_is_404_and_a_bad_backup_400()
 {
    let site = Site::start_with(Cause::Invalid, Opts::default(), |s| {
        s.backup(None).unwrap();
    })
    .await;
    let before = site.db();
    assert_eq!(
        site.post("restore", &json!({"backup": "cohost-20000101T000000Z.db"}))
            .await
            .status,
        404
    );
    assert_eq!(
        site.post("restore", &json!({"backup": "../cohost.db"}))
            .await
            .status,
        404
    );
    assert_eq!(
        site.post("restore", &json!({"backup": 5})).await.status,
        404
    );
    // A file named like a backup that is none.
    let dir = cohost_store::paths::backup_dir(&site.paths.data);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("cohost-19990101T000000Z.db"),
        "not a database ".repeat(100),
    )
    .unwrap();
    let bogus = site
        .post("restore", &json!({"backup": "cohost-19990101T000000Z.db"}))
        .await;
    assert_eq!(bogus.status, 400);
    assert_eq!(json_of(&bogus)["ok"], false);
    assert!(json_of(&bogus)["detail"].is_string());
    assert_eq!(site.db(), before, "a refused restore writes nothing");
    let st = site.state().await;
    let good = st["backups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] != "cohost-19990101T000000Z.db")
        .unwrap()
        .clone();
    let r = site.post("restore", &json!({"backup": good["name"]})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json_of(&r)["valid"], true);
    assert!(
        site.infos()
            .contains(&format!("config recovery: restored {}", s(&good, "name")))
    );
    site.stop().await;
}

/// An export of a store of its own that holds a timezone and, sealed under `FAKE_PASSPHRASE`, one credential.
fn an_export(with_credential: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_as(dir.path(), None, true, cohost_store::store::Profile::Other);
    let mut s = store.lock().unwrap();
    let r = s
        .set_key("cohost.timezone", &json!("Asia/Tokyo"), &Default::default())
        .unwrap();
    assert!(
        matches!(r, cohost_store::store::WriteResult::Committed { .. }),
        "{r:?}"
    );
    if with_credential {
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
    }
    cohost_store::codec::export_store(&s, with_credential.then_some(FAKE_PASSPHRASE)).unwrap()
}

// @spec DASH-HOST-RCV-025, DASH-HOST-RCV-009
#[tokio::test]
async fn import_replaces_the_stored_settings_and_answers_valid_text_that_does_not_parse_is_400() {
    let text = an_export(false);
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let before = site.db();
    let bad = site
        .post("import", &json!({"text": "not: an: export"}))
        .await;
    assert_eq!(bad.status, 400);
    assert!(json_of(&bad)["issues"].is_array());
    assert_eq!(site.post("import", &json!({"text": 5})).await.status, 400);
    assert_eq!(
        site.post("import", &json!({"text": "x", "passphrase": 5}))
            .await
            .status,
        400
    );
    assert_eq!(site.db(), before);
    let r = site.post("import", &json!({"text": text})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json_of(&r)["valid"], true);
    assert_eq!(site.section("cohost")["timezone"], json!("Asia/Tokyo"));
    assert!(
        site.infos()
            .contains(&"config recovery: imported".to_string())
    );
    assert!(
        !site.log.text().contains("Asia/Tokyo"),
        "no text of the import in the log"
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-025, DSRV-RCV-009
#[tokio::test]
async fn an_import_that_holds_credentials_needs_its_passphrase_and_no_credential_or_passphrase_is_in_an_answer_or_the_log()
 {
    let text = an_export(true);
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let before = site.db();
    let none = site.post("import", &json!({"text": text})).await;
    assert_eq!(none.status, 400);
    assert_eq!(
        json_of(&none)["issues"],
        json!([{"path": "secrets", "message": "the export holds credentials: give its passphrase"}])
    );
    let empty = site
        .post("import", &json!({"text": text, "passphrase": ""}))
        .await;
    assert_eq!(empty.status, 400);
    let wrong = site
        .post(
            "import",
            &json!({"text": text, "passphrase": "test-wrong-passphrase"}),
        )
        .await;
    assert_eq!(wrong.status, 400);
    assert_eq!(site.db(), before, "a refused import writes nothing");
    site.assert_absent(
        &[FAKE, FAKE_PASSPHRASE, "test-wrong-passphrase"],
        &[&none, &empty, &wrong],
    );
    let ok = site
        .post(
            "import",
            &json!({"text": text, "passphrase": FAKE_PASSPHRASE}),
        )
        .await;
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(json_of(&ok)["valid"], true);
    assert_eq!(
        site.open().secret("llm.openai.api_key").unwrap().as_deref(),
        Some(FAKE)
    );
    site.assert_absent(&[FAKE, FAKE_PASSPHRASE, "test-wrong-passphrase"], &[&ok]);
    site.stop().await;
}

// @spec DASH-HOST-RCV-026, DASH-HOST-RCV-009, DSRV-RCV-009
#[tokio::test]
async fn key_restores_the_key_file_from_a_loopback_peer_a_key_of_another_store_is_400_and_nothing_logs_the_key()
 {
    let mut recovery_key = String::new();
    let site = Site::start_with(Cause::MissingKey, Opts::default(), |s| {
        recovery_key = s.recovery_key().unwrap();
    })
    .await;
    let before = site.db();
    let other = cohost_store::keys::format_key(&cohost_store::keys::new_key().unwrap());
    let wrong = site.post("key", &json!({"recoveryKey": other})).await;
    assert_eq!(wrong.status, 400);
    assert!(s(&json_of(&wrong), "detail").contains("key"));
    assert!(!site.paths.key.exists(), "no key file written");
    assert_eq!(site.db(), before);
    let ok = site
        .post("key", &json!({"recoveryKey": recovery_key}))
        .await;
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(json_of(&ok)["valid"], true);
    let part = recovery_key.split(':').nth(1).unwrap().to_string();
    let other_part = other.split(':').nth(1).unwrap().to_string();
    site.assert_absent(&[&part, &other_part], &[&ok, &wrong]);
    assert!(site.paths.key.exists());
    assert!(
        site.infos()
            .contains(&"config recovery: key restored".to_string())
    );
    let not_a_key = site.post("key", &json!({"recoveryKey": 5})).await;
    assert_eq!(not_a_key.status, 409, "the store is usable now");
    site.stop().await;
}

// @spec DASH-HOST-RCV-026
#[tokio::test]
async fn key_with_the_wrong_shape_of_body_is_400_naming_the_member() {
    let site = Site::start(Cause::MissingKey, Opts::default()).await;
    let r = site.post("key", &json!({"recoveryKey": 5})).await;
    assert_eq!(r.status, 400);
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "issues": [{"path": "recoveryKey", "message": "the body must be { recoveryKey: string }"}]})
    );
    let r = site.post("key", &json!({"recoveryKey": "not a key"})).await;
    assert_eq!(r.status, 400);
    assert!(!site.paths.key.exists());
    site.stop().await;
}

// @spec DASH-HOST-RCV-026
#[tokio::test]
async fn key_from_a_peer_that_is_not_local_is_403_whatever_the_host_header_says_writing_nothing() {
    let mut recovery_key = String::new();
    let site = Site::start_with(
        Cause::MissingKey,
        Opts {
            peer: Some("192.168.1.5"),
            ..Opts::default()
        },
        |s| {
            recovery_key = s.recovery_key().unwrap();
        },
    )
    .await;
    let a = auth();
    let r = site
        .post_with(
            "key",
            json!({"recoveryKey": recovery_key}).to_string().as_bytes(),
            &[(a[0].0, a[0].1.as_str()), ("host", "127.0.0.1")],
        )
        .await;
    assert_eq!(r.status, 403);
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "detail": KEY_ELSEWHERE_DETAIL})
    );
    assert!(
        KEY_ELSEWHERE_DETAIL.contains("cohost app's window")
            && KEY_ELSEWHERE_DETAIL.contains("in a browser on that machine")
            && !KEY_ELSEWHERE_DETAIL.contains("mise"),
        "the refusal names the window and a browser on the machine, and no command"
    );
    assert!(!site.paths.key.exists());
    site.assert_absent(&[recovery_key.split(':').nth(1).unwrap()], &[&r]);
    site.stop().await;
}

// @spec DASH-HOST-RCV-026, DASH-SHELL-OWN-003
#[tokio::test]
async fn key_is_accepted_from_the_machine_itself_reaching_its_own_lan_address() {
    let mut recovery_key = String::new();
    // The socket's remote address equals its local one: a browser on the machine itself, opened on the machine's LAN address.
    let site = Site::start_with(
        Cause::MissingKey,
        Opts {
            peer: Some(recovery_site::LAN_ADDRESS),
            ..Opts::default()
        },
        |s| {
            recovery_key = s.recovery_key().unwrap();
        },
    )
    .await;
    let r = site
        .post("key", &json!({"recoveryKey": recovery_key}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(site.paths.key.exists());
    site.assert_absent(&[recovery_key.split(':').nth(1).unwrap()], &[&r]);
    site.stop().await;
}

// @spec DASH-HOST-RCV-027, DASH-HOST-RCV-009, DSRV-RCV-009
#[tokio::test]
async fn discard_credentials_needs_the_typed_confirmation_then_makes_a_new_key_printed_nowhere_and_flagged_unconfirmed()
 {
    let site = Site::start_with(Cause::MissingKey, Opts::default(), |s| {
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
    })
    .await;
    let before = site.db();
    for body in [
        json!({}),
        json!({"confirm": "delete"}),
        json!({"confirm": "DELETE CREDENTIALS"}),
    ] {
        let r = site.post("discard-credentials", &body).await;
        assert_eq!(r.status, 400, "{body}");
        assert_eq!(
            json_of(&r),
            json!({"ok": false, "detail": format!("type \"{DISCARD_CONFIRMATION}\" to confirm")})
        );
    }
    assert_eq!(site.db(), before);
    let r = site
        .post(
            "discard-credentials",
            &json!({"confirm": DISCARD_CONFIRMATION}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json_of(&r)["valid"], true);
    assert!(
        !r.text().contains("cohost-key-1:"),
        "the new key is never sent to the page"
    );
    assert!(!site.log.text().contains("cohost-key-1:"));
    assert!(
        site.infos()
            .contains(&"config recovery: credentials discarded".to_string())
    );
    site.assert_absent(&[FAKE], &[&r]);
    let store = site.open();
    assert!(store.secret_paths().unwrap().is_empty());
    assert!(
        store.recovery_key_unconfirmed().unwrap(),
        "the banner flag is set"
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-028, DASH-SHELL-UNL-001, DSRV-RCV-005
#[tokio::test]
async fn with_a_newer_store_or_a_missing_key_no_session_counts_and_none_is_made_a_bearer_still_passes()
 {
    for cause in [Cause::Newer, Cause::MissingKey] {
        let site = Site::start(cause, Opts::default()).await;
        let key = [7u8; 32];
        let cookie = format!(
            "cohost_session={}",
            cohost_dashboard::access::new_session(&key).unwrap()
        );
        let control = json_of(
            &raw(
                site.port,
                "GET",
                "/services/control",
                &[("cookie", &cookie)],
                b"",
            )
            .await,
        );
        assert_eq!(control["unlocked"], false, "{cause:?}");
        let a = auth();
        let link = raw(
            site.port,
            "POST",
            "/unlock/link",
            &[(a[0].0, a[0].1.as_str())],
            b"",
        )
        .await;
        assert_eq!(link.status, 200, "{cause:?}: the bearer passes");
        let url = s(&json_of(&link), "url");
        let path = url
            .split_once(&format!("127.0.0.1:{}", site.port))
            .map_or(url.clone(), |(_, p)| p.to_string());
        let opened = raw(site.port, "GET", &path, &[], b"").await;
        assert_eq!(opened.status, 400, "{cause:?}: no session is made");
        assert!(opened.header("set-cookie").is_none());
        let origin = format!("http://127.0.0.1:{}", site.port);
        let r = raw(
            site.port,
            "POST",
            "/recovery/set",
            &[("cookie", &cookie), ("origin", &origin)],
            b"{}",
        )
        .await;
        assert_eq!(r.status, 401, "{cause:?}: a cookie is no pass");
        site.stop().await;
    }
}

// @spec DASH-HOST-RCV-028, DASH-SHELL-UNL-005, DSRV-RCV-005
#[tokio::test]
async fn with_invalid_settings_the_session_key_is_read_and_a_link_unlocks_a_browser_whose_cookie_then_passes_the_gate_of_a_read()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let a = auth();
    let link = raw(
        site.port,
        "POST",
        "/unlock/link",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(link.status, 200);
    let url = s(&json_of(&link), "url");
    let path = url
        .split_once(&format!("127.0.0.1:{}", site.port))
        .map_or(url.clone(), |(_, p)| p.to_string());
    let opened = raw(site.port, "GET", &path, &[], b"").await;
    assert_eq!(opened.status, 303);
    let cookie = opened.header("set-cookie").unwrap();
    let pair = cookie.split(';').next().unwrap().to_string();
    let control = json_of(
        &raw(
            site.port,
            "GET",
            "/services/control",
            &[("cookie", &pair)],
            b"",
        )
        .await,
    );
    assert_eq!(control["unlocked"], true);
    let origin = format!("http://127.0.0.1:{}", site.port);
    let put = raw(
        site.port,
        "PUT",
        "/secrets/llm.openai.api_key",
        &[("cookie", &pair), ("origin", &origin)],
        b"",
    )
    .await;
    assert_eq!(
        put.status, 404,
        "the cookie passes the gate; every secret is unknown here"
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-028, DSRV-RCV-005
#[tokio::test]
async fn while_the_verifier_cannot_be_read_every_write_and_the_stop_are_409_naming_the_apps_window_whatever_the_bearer()
 {
    let site = Site::start(Cause::Damaged, Opts::default()).await;
    let a = auth();
    let origin = format!("http://127.0.0.1:{}", site.port);
    for op in [
        "set",
        "reset",
        "reset-all",
        "restore",
        "import",
        "key",
        "discard-credentials",
    ] {
        for headers in [
            vec![(a[0].0, a[0].1.as_str())],
            vec![],
            vec![("cookie", "cohost_owner=forged.value"), ("origin", &origin)],
        ] {
            let r = site.post_with(op, b"{}", &headers).await;
            assert_eq!(r.status, 409, "{op}");
            assert_eq!(
                json_of(&r),
                json!({"ok": false, "detail": UNGATED_DETAIL}),
                "{op}"
            );
            assert_eq!(r.header("www-authenticate"), None);
        }
    }
    for headers in [vec![(a[0].0, a[0].1.as_str())], vec![]] {
        let r = raw(site.port, "POST", "/stack/stop", &headers, b"").await;
        assert_eq!(r.status, 409);
        assert_eq!(json_of(&r), json!({"ok": false, "detail": UNGATED_DETAIL}));
    }
    assert_eq!(site.stack.calls(), 0, "nothing was stopped");
    assert!(
        UNGATED_DETAIL.contains("too damaged to check a token")
            && UNGATED_DETAIL.contains("cohost app's window")
            && UNGATED_DETAIL.contains("on the machine cohost runs on")
            && !UNGATED_DETAIL.contains("mise"),
        "the sentence names the app's window and no command"
    );
    assert_eq!(site.valid.count(), 0);
    site.stop().await;
}

// @spec DASH-HOST-RCV-028, DASH-SHELL-OWN-004, DSRV-RCV-005
#[tokio::test]
async fn while_the_verifier_cannot_be_read_the_owner_session_alone_stops_the_stack_and_restores_a_backup()
 {
    let mut backup = String::new();
    let site = Site::start_with(Cause::Damaged, Opts::default(), |s| {
        backup = s
            .backup(None)
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
    })
    .await;
    assert_eq!(site.state().await["gated"], false);
    let (cookie, origin) = site.owner();
    let stop = raw(
        site.port,
        "POST",
        "/stack/stop",
        &[("cookie", &cookie), ("origin", &origin)],
        b"",
    )
    .await;
    assert_eq!(stop.status, 200, "{}", stop.text());
    assert_eq!(site.stack.calls(), 1);
    // The owner cookie from a request that names no origin of its own does not count, here as anywhere.
    let r = site
        .post_with("restore", b"{}", &[("cookie", &cookie)])
        .await;
    assert_eq!(r.status, 409);
    let r = site
        .post_as_owner("restore", &json!({"backup": backup}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json_of(&r)["valid"], true);
    site.stop().await;
}

// @spec DASH-HOST-RCV-010, DASH-HOST-RCV-022, DSRV-RCV-004
#[tokio::test]
async fn stack_posts_other_than_stop_and_every_lifecycle_post_are_refused_other_routes_503_health_and_the_ui_served()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let a = auth();
    for path in [
        "/stack/launch",
        "/stack/rebuild",
        "/stack/restart",
        "/services/voice/start",
        "/services/voice/stop",
        "/services/voice/restart",
    ] {
        let r = raw(site.port, "POST", path, &[(a[0].0, a[0].1.as_str())], b"").await;
        assert_eq!(r.status, 409, "{path}");
        let detail = s(&json_of(&r), "detail");
        assert!(
            detail.starts_with("the settings store cannot be used (2 problems; first: ")
                && detail.contains("recovery screen"),
            "{detail}"
        );
    }
    assert_eq!(site.get("/health").await.status, 200);
    assert_eq!(site.get("/health").await.text(), "ok");
    assert_eq!(
        json_of(&site.get("/services/control").await),
        json!({"runtime": "compose", "advanced": false, "unlocked": false, "owner": false})
    );
    for path in ["/stack/launch", "/services/voice/start"] {
        assert_eq!(
            raw(site.port, "POST", path, &[], b"").await.status,
            409,
            "{path}: 409 whatever the bearer"
        );
    }
    let other = site.get("/stack").await;
    assert_eq!(other.status, 503);
    assert_eq!(
        json_of(&other),
        json!({"ok": false, "detail": "the dashboard is in config recovery mode: fix the settings store on its recovery screen first"})
    );
    assert_eq!(
        other.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(
        site.get("/").await.status,
        503,
        "the UI route answers (its not-built page here)"
    );
    for path in ["/recovery/raw", "/recovery/fallback"] {
        assert_eq!(
            raw(site.port, "POST", path, &[(a[0].0, a[0].1.as_str())], b"{}")
                .await
                .status,
            503,
            "{path} is no route"
        );
    }
    assert_eq!(
        raw(site.port, "GET", "/recovery/set", &[], b"")
            .await
            .status,
        503,
        "a GET of a write is no route"
    );
    assert_eq!(site.stack.calls(), 0, "no refused request ran a stack");
    site.stop().await;
}

// @spec DSRV-RTE-117
#[tokio::test]
async fn a_request_that_matches_no_recovery_route_is_answered_the_same_with_the_control_token_and_without()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let a = auth();
    for method in ["GET", "HEAD", "DELETE", "PATCH", "OPTIONS"] {
        for path in ["/stack", "/nope", "/config/llm", "/recovery/x/y"] {
            let bare = raw(site.port, method, path, &[], b"").await;
            let with = raw(site.port, method, path, &[(a[0].0, a[0].1.as_str())], b"").await;
            assert_eq!(bare.status, 503, "{method} {path}");
            assert_eq!(
                (with.status, with.text(), with.header("content-type")),
                (bare.status, bare.text(), bare.header("content-type")),
                "{method} {path}"
            );
        }
    }
    site.stop().await;
}

// @spec DSRV-RCV-004
#[tokio::test]
async fn the_ui_page_names_the_co_host_cohost() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    std::fs::create_dir_all(&site.ui_dir).unwrap();
    std::fs::write(
        site.ui_dir.join("index.html"),
        "<title>__COHOST_NAME__</title>",
    )
    .unwrap();
    let r = site.get("/").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.text(), "<title>cohost</title>");
    site.stop().await;
}

// @spec DASH-HOST-RCV-022
#[tokio::test]
async fn put_secrets_is_the_token_check_401_without_the_gate_else_404_unknown_secret_writing_nothing()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let before = site.db();
    let a = auth();
    let none = raw(
        site.port,
        "PUT",
        "/secrets/llm.openai.api_key",
        &[],
        format!("{{\"value\":\"{FAKE}\"}}").as_bytes(),
    )
    .await;
    assert_eq!(none.status, 401);
    assert_eq!(none.header("www-authenticate").as_deref(), Some("Bearer"));
    assert_eq!(
        json_of(&none),
        json!({"ok": false, "detail": "unauthorized"})
    );
    let ok = raw(
        site.port,
        "PUT",
        "/secrets/llm.openai.api_key",
        &[(a[0].0, a[0].1.as_str())],
        format!("{{\"value\":\"{FAKE}\"}}").as_bytes(),
    )
    .await;
    assert_eq!(ok.status, 404);
    assert_eq!(
        json_of(&ok),
        json!({"ok": false, "detail": "unknown secret"})
    );
    assert_eq!(site.db(), before);
    site.assert_absent(&[FAKE], &[&none, &ok]);
    site.stop().await;
}

// @spec DASH-HOST-RCV-011, DSRV-RCV-002
#[tokio::test]
async fn get_recovery_on_a_store_fixed_outside_the_page_answers_inactive_and_leaves_recovery_mode()
{
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let mut llm = site.section("llm");
    llm.as_object_mut().unwrap().remove("temperature");
    llm.as_object_mut().unwrap().remove("retired_key");
    raw_section(&site.paths.data, "llm", &llm);
    assert_eq!(
        json_of(&site.get("/recovery").await),
        json!({"active": false})
    );
    left(&site).await;
    assert_eq!(site.valid.count(), 1);
    // Another answer that finds the store usable does not leave a second time.
    assert_eq!(
        json_of(&site.get("/recovery").await),
        json!({"active": false})
    );
    assert_eq!(site.valid.count(), 1);
    site.stop().await;
}

// @spec DASH-HOST-RCV-002
#[test]
fn the_recovery_port_and_allowed_hosts_come_from_the_stored_dashboard_section_when_it_validates_else_the_defaults()
 {
    let peek = |dashboard: Option<Value>| StorePeek {
        verifier: None,
        dashboard,
        revision: Some(1),
    };
    let base = json!({"port": 3400, "lan_port": 3001, "allowed_hosts": ["cohost.lan"]});
    assert_eq!(
        recovery_address(Some(&peek(Some(base.clone())))),
        RecoveryAddress {
            port: 3400,
            allowed_hosts: vec!["cohost.lan".into()],
            from_store: true
        }
    );
    let same = json!({"port": 3001, "lan_port": 3001, "allowed_hosts": ["cohost.lan"]});
    assert_eq!(
        recovery_address(Some(&peek(Some(same)))).port,
        3000,
        "port equal to lan_port fails the section"
    );
    assert!(!recovery_address(Some(&peek(Some(json!({"port": "x"}))))).from_store);
    assert_eq!(
        recovery_address(Some(&peek(None))),
        RecoveryAddress {
            port: 3000,
            allowed_hosts: vec![],
            from_store: false
        }
    );
    assert_eq!(
        recovery_address(None).port,
        3000,
        "a store that cannot be read"
    );
}

// @spec DASH-HOST-RCV-011, DSRV-RCV-002
#[tokio::test]
async fn recovery_mode_is_left_once_when_the_answer_that_found_the_store_usable_is_sent_or_its_client_is_gone()
 {
    use tower::ServiceExt;
    let paths = broken(Cause::Invalid, true, |_| {});
    let stored: String = rusqlite::Connection::open(cohost_store::paths::store_file(&paths.data))
        .unwrap()
        .query_row("SELECT doc FROM sections WHERE path = 'llm'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let mut llm: Value = serde_json::from_str(&stored).unwrap();
    llm.as_object_mut().unwrap().remove("temperature");
    llm.as_object_mut().unwrap().remove("retired_key");
    raw_section(&paths.data, "llm", &llm);
    let valid = cohost_dashboard::recovery::Valid::new();
    let (deps, _, _) = deps_over(&paths, &Opts::default(), &valid);
    let rec = cohost_dashboard::recovery::Recovery::new(deps);
    // The router is driven directly, so the answer is held by the test: the response exists, its body is not yet sent.
    let req = axum::http::Request::builder()
        .uri("/recovery")
        .header("host", "127.0.0.1")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = rec.router().oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(valid.count(), 0, "the answer is not sent yet");
    assert!(
        tokio::time::timeout(Duration::from_millis(100), valid.wait())
            .await
            .is_err()
    );
    drop(res); // the client has gone
    tokio::time::timeout(Duration::from_secs(20), valid.wait())
        .await
        .unwrap();
    assert_eq!(valid.count(), 1);
}

// @spec DASH-HOST-RCV-009, DASH-HOST-RCV-011
#[tokio::test]
async fn the_valid_answer_says_moved_with_the_port_only_when_dashboard_port_is_not_the_bound_recovery_port()
 {
    let same = Site::start(
        Cause::Invalid,
        Opts {
            bound_port: Some(3000),
            ..Opts::default()
        },
    )
    .await;
    let st = same.state().await;
    let body = json_of(&same.post("reset-all", &json!({"etag": st["etag"]})).await);
    assert_eq!(body["valid"], true);
    assert!(body.get("moved").is_none() && body.get("port").is_none());
    same.stop().await;
    let moved = Site::start_with(
        Cause::Invalid,
        Opts {
            bound_port: Some(3000),
            ..Opts::default()
        },
        |s| {
            let r = s
                .set_key("dashboard.port", &json!(3100), &Default::default())
                .unwrap();
            assert!(matches!(
                r,
                cohost_store::store::WriteResult::Committed { .. }
            ));
        },
    )
    .await;
    let st = moved.state().await;
    let r = moved.post("reset-all", &json!({"etag": st["etag"]})).await;
    let body = json_of(&r);
    assert_eq!(body["valid"], true);
    assert_eq!(body["moved"], true);
    assert_eq!(body["port"], 3100);
    let order: Vec<&String> = body.as_object().unwrap().keys().collect();
    assert_eq!(order, ["ok", "etag", "problems", "valid", "moved", "port"]);
    moved.stop().await;
    // `GET /recovery` says the same of a usable store.
    let usable = Site::start_with(
        Cause::Invalid,
        Opts {
            bound_port: Some(3000),
            ..Opts::default()
        },
        |s| {
            s.set_key("dashboard.port", &json!(3100), &Default::default())
                .unwrap();
        },
    )
    .await;
    let mut llm = usable.section("llm");
    llm.as_object_mut().unwrap().remove("temperature");
    llm.as_object_mut().unwrap().remove("retired_key");
    raw_section(&usable.paths.data, "llm", &llm);
    assert_eq!(
        json_of(&usable.get("/recovery").await),
        json!({"active": false, "moved": true, "port": 3100})
    );
    usable.stop().await;
}

// @spec DASH-HOST-RCV-019, DASH-HOST-RCV-011, DSRV-RCV-002
#[tokio::test]
async fn a_stop_running_when_the_store_becomes_usable_is_answered_before_recovery_mode_is_left() {
    let (stack, release) = Scripted::held();
    let site = Site::start(
        Cause::Invalid,
        Opts {
            stack: stack.clone(),
            ..Opts::default()
        },
    )
    .await;
    let a = auth();
    let port = site.port;
    let stopping = tokio::spawn(async move {
        raw(
            port,
            "POST",
            "/stack/stop",
            &[(a[0].0, a[0].1.as_str())],
            b"",
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(20), stack.entered.notified())
        .await
        .expect("the stop reached the stack");
    let st = site.state().await;
    assert_eq!(
        site.post("reset-all", &json!({"etag": st["etag"]}))
            .await
            .status,
        200
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(200), site.valid.wait())
            .await
            .is_err(),
        "recovery mode is not left while docker compose stop runs"
    );
    assert_eq!(site.valid.count(), 0);
    release.send(()).unwrap();
    let res = tokio::time::timeout(Duration::from_secs(20), stopping)
        .await
        .expect("the stop was answered")
        .unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(json_of(&res), json!({"ok": true, "action": "stop"}));
    left(&site).await;
    assert_eq!(site.valid.count(), 1, "then it is left");
    let order: Vec<String> = site
        .infos()
        .into_iter()
        .filter(|l| {
            l.contains("config recovery: stop") || l.contains("leaving config recovery mode")
        })
        .collect();
    assert_eq!(
        order,
        [
            "config recovery: stop",
            "config recovery: the settings store can be used; leaving config recovery mode"
        ]
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-019, DASH-HOST-RCV-010, DSRV-RCV-001
#[tokio::test]
async fn stop_runs_the_stack_with_no_usable_store_behind_the_gate_and_the_lifecycle_lock() {
    // A damaged store's verifier cannot be read, so no bearer passes: the Stop is the owner session's.
    let damaged = Site::start(Cause::Damaged, Opts::default()).await;
    let a = auth();
    assert_eq!(
        raw(
            damaged.port,
            "POST",
            "/stack/stop",
            &[(a[0].0, a[0].1.as_str())],
            b""
        )
        .await
        .status,
        409
    );
    assert_eq!(damaged.stack.calls(), 0);
    damaged.stop().await;

    let on = Site::start(Cause::Invalid, Opts::default()).await;
    let no = raw(on.port, "POST", "/stack/stop", &[], b"").await;
    assert_eq!(no.status, 401);
    assert_eq!(no.header("www-authenticate").as_deref(), Some("Bearer"));
    assert_eq!(json_of(&no), json!({"ok": false, "detail": "unauthorized"}));
    assert_eq!(on.stack.calls(), 0);
    let res = raw(
        on.port,
        "POST",
        "/stack/stop",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(res.status, 200);
    assert_eq!(json_of(&res), json!({"ok": true, "action": "stop"}));
    assert_eq!(on.stack.calls(), 1);
    assert!(
        !on.lock_dir.join("control.lock").exists(),
        "the lock is released"
    );
    assert!(on.infos().contains(&"config recovery: stop".to_string()));
    // Another process holds the lock.
    let other = cohost_control::lock::LifecycleLock::new(cohost_control::lock::LockOptions {
        by: "cohostctl".into(),
        dir: Some(on.lock_dir.clone()),
        pid: None,
        alive: None,
        now: None,
    });
    let held = other.try_acquire("launch").unwrap();
    assert!(matches!(held, cohost_control::lock::Acquire::Acquired(_)));
    let busy = raw(
        on.port,
        "POST",
        "/stack/stop",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(busy.status, 409);
    let detail = s(&json_of(&busy), "detail");
    assert!(
        detail.starts_with("busy: launch held by cohostctl"),
        "{detail}"
    );
    assert_eq!(on.stack.calls(), 1, "nothing runs while the lock is held");
    if let cohost_control::lock::Acquire::Acquired(g) = held {
        g.release();
    }
    on.stop().await;

    let failing = Site::start(
        Cause::Invalid,
        Opts {
            stack: Scripted::failing("Cannot connect to the Docker daemon"),
            ..Opts::default()
        },
    )
    .await;
    let res = raw(
        failing.port,
        "POST",
        "/stack/stop",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(res.status, 502);
    assert_eq!(
        json_of(&res),
        json!({"ok": false, "detail": "Cannot connect to the Docker daemon"})
    );
    assert!(
        !failing.lock_dir.join("control.lock").exists(),
        "the lock is released after a failure"
    );
    assert!(
        failing.log.entries().iter().any(|e| e["level"] == 50
            && e["msg"]
                .as_str()
                .is_some_and(|m| m.contains("Cannot connect to the Docker daemon"))),
        "{}",
        failing.log.text()
    );
    failing.stop().await;

    let bare = Site::start(
        Cause::Invalid,
        Opts {
            stack: Scripted::failing_without_detail(),
            ..Opts::default()
        },
    )
    .await;
    let res = raw(
        bare.port,
        "POST",
        "/stack/stop",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(res.status, 502);
    assert_eq!(
        json_of(&res),
        json!({"ok": false, "detail": "docker compose stop failed"})
    );
    bare.stop().await;
}

// @spec DSRV-RCV-008, DSRV-RCV-006
#[tokio::test]
async fn a_lifecycle_lock_that_cannot_be_taken_runs_nothing_and_answers_the_generic_500_logging_the_lock_error()
 {
    let paths = broken(Cause::Invalid, true, |_| {});
    // The lock's directory is below a regular file, so its `mkdir` fails.
    let file = paths.dir.path().join("a-file");
    std::fs::write(&file, "x").unwrap();
    let (dispatch, log) = logged_at(paths.dir.path(), Some("trace"));
    let valid = cohost_dashboard::recovery::Valid::new();
    let stack = Scripted::ok();
    let opts = Opts {
        stack: stack.clone(),
        ..Opts::default()
    };
    let (mut deps, _, _) = deps_over(&paths, &opts, &valid);
    let lock_dir = file.join("lock");
    deps.lock = std::sync::Arc::new(cohost_control::lock::LifecycleLock::new(
        cohost_control::lock::LockOptions {
            by: "dashboard".into(),
            dir: Some(lock_dir.clone()),
            pid: None,
            alive: None,
            now: None,
        },
    ));
    let rec = cohost_dashboard::recovery::Recovery::new(deps);
    let l = cohost_dashboard::listeners::start_recovery_listener(
        cohost_dashboard::listeners::RecoveryListenerOptions {
            router: rec.router(),
            bind: "127.0.0.1".into(),
            port: 0,
            allowed_hosts: vec![],
            timeouts: Default::default(),
        },
    )
    .with_subscriber(dispatch)
    .await
    .unwrap();
    let a = auth();
    let r = raw(
        l.addr.port(),
        "POST",
        "/stack/stop",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(r.status, 500);
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "detail": "the request failed; the dashboard's log has the details"})
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(stack.calls(), 0);
    let failed: Vec<_> = log
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "config recovery: request failed")
        .collect();
    assert_eq!(failed.len(), 1, "{}", log.text());
    assert_eq!(failed[0]["level"], 50);
    assert_eq!(failed[0]["path"], "/stack/stop");
    assert_eq!(
        failed[0]["err"],
        format!(
            "Error: ENOTDIR: not a directory, mkdir '{}'",
            lock_dir.display()
        )
    );
    l.stop().await;
}

// @spec DSRV-RCV-006, DSRV-RCV-009
#[tokio::test]
async fn a_stack_that_panics_is_a_failed_request_the_lock_is_released_and_the_path_alone_is_logged()
{
    let site = Site::start(
        Cause::Invalid,
        Opts {
            stack: Scripted::panicking("the stack broke"),
            ..Opts::default()
        },
    )
    .await;
    let a = auth();
    let r = raw(
        site.port,
        "POST",
        "/stack/stop?n=test-value-1",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(r.status, 500);
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "detail": "the request failed; the dashboard's log has the details"})
    );
    assert!(
        !site.lock_dir.join("control.lock").exists(),
        "the lock is released however the stack ends"
    );
    let failed: Vec<_> = site
        .log
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "config recovery: request failed")
        .collect();
    assert_eq!(failed.len(), 1, "{}", site.log.text());
    assert_eq!(failed[0]["path"], "/stack/stop");
    assert_eq!(failed[0]["err"], "Error: the stack broke");
    site.assert_absent(&[FAKE], &[&r]);
    // The server went on serving.
    assert_eq!(site.get("/health").await.status, 200);
    site.stop().await;
}

// @spec DSRV-RCV-006
#[tokio::test]
async fn a_target_that_does_not_parse_is_the_generic_500_logged_with_the_path_marked_unparsable() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let r = site.get("//").await;
    assert_eq!(r.status, 500);
    assert_eq!(
        json_of(&r),
        json!({"ok": false, "detail": "the request failed; the dashboard's log has the details"})
    );
    assert!(
        site.log
            .entries()
            .iter()
            .any(|e| e["msg"] == "config recovery: request failed"
                && e["err"] == "TypeError: Invalid URL")
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-012
#[tokio::test]
async fn entering_recovery_mode_and_reading_its_routes_write_nothing_to_the_store_or_the_key_file()
{
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let before = site.db();
    site.state().await;
    site.get("/services/control").await;
    let a = auth();
    raw(
        site.port,
        "PUT",
        "/secrets/llm.openai.api_key",
        &[(a[0].0, a[0].1.as_str())],
        format!("{{\"value\":\"{FAKE}\"}}").as_bytes(),
    )
    .await;
    assert_eq!(site.db(), before);
    site.stop().await;
}

// @spec DASH-SRV-HTTP-015, DASH-HOST-RCV-025, DASH-HOST-RCV-012
#[tokio::test]
async fn a_recovery_body_is_capped_an_import_over_1_mib_and_any_other_write_over_64_kib_are_413_writing_nothing()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let before = site.db();
    let st = site.state().await;
    let over = site
        .post("import", &json!({"text": "x".repeat(1024 * 1024 + 10)}))
        .await;
    assert_eq!(over.status, 413);
    assert_eq!(over.text(), "body too large");
    assert_eq!(over.header("connection").as_deref(), Some("close"));
    assert_eq!(
        site.post(
            "set",
            &json!({"etag": st["etag"], "path": "llm.temperature", "value": "x".repeat(65 * 1024)})
        )
        .await
        .status,
        413
    );
    // The import's limit is on the body: one exactly at it is read and judged (its text is not an export: 400), one byte over is 413.
    let a = auth();
    let framed = |len: usize| {
        let (prefix, suffix) = (br#"{"text":""#.as_slice(), br#""}"#.as_slice());
        let mut body = prefix.to_vec();
        body.extend(std::iter::repeat_n(b'#', len - prefix.len() - suffix.len()));
        body.extend_from_slice(suffix);
        body
    };
    let at = framed(1024 * 1024);
    assert_eq!(at.len(), 1024 * 1024);
    let fits = site
        .post_with("import", &at, &[(a[0].0, a[0].1.as_str())])
        .await;
    assert_eq!(
        fits.status,
        400,
        "an import at 1 MiB is read and judged: {}",
        fits.text()
    );
    assert!(json_of(&fits)["issues"].is_array());
    let one_over = framed(1024 * 1024 + 1);
    let r = site
        .post_with("import", &one_over, &[(a[0].0, a[0].1.as_str())])
        .await;
    assert_eq!(r.status, 413);
    assert_eq!(site.db(), before);
    site.stop().await;
}

// @spec DASH-SRV-HTTP-018
#[tokio::test]
async fn a_recovery_write_whose_body_is_not_valid_utf8_is_400_with_one_issue_and_writes_nothing() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let before = site.db();
    let mut body = br#"{"text":"cohost_export: 1\npersonality: caf"#.to_vec();
    body.push(0xe9);
    body.extend_from_slice(br#""}"#);
    let a = auth();
    for op in [
        "import",
        "set",
        "reset",
        "reset-all",
        "restore",
        "key",
        "discard-credentials",
    ] {
        let r = site
            .post_with(op, &body, &[(a[0].0, a[0].1.as_str())])
            .await;
        assert_eq!(r.status, 400, "{op}");
        assert_eq!(
            json_of(&r),
            json!({"ok": false, "issues": [{"path": "", "message": "the body is not valid UTF-8"}]}),
            "{op}"
        );
    }
    assert_eq!(site.db(), before);
    assert!(
        site.logged().iter().all(|(l, _)| *l != 50),
        "{}",
        site.log.text()
    );
    site.stop().await;
}

// @spec DSRV-LAY-005, DSRV-RCV-005
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_wrong_bearers_at_once_in_recovery_mode_are_answered_401_or_429_while_a_cookie_request_and_a_read_are_answered_before_the_checks_end()
 {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let a = auth();
    let link = raw(
        site.port,
        "POST",
        "/unlock/link",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    let url = s(&json_of(&link), "url");
    let path = url
        .split_once(&format!("127.0.0.1:{}", site.port))
        .map_or(url.clone(), |(_, p)| p.to_string());
    let opened = raw(site.port, "GET", &path, &[], b"").await;
    let cookie = opened
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let origin = format!("http://127.0.0.1:{}", site.port);
    let done = Arc::new(AtomicUsize::new(0));
    let mut storm = tokio::task::JoinSet::new();
    for i in 0..10 {
        let (port, done) = (site.port, done.clone());
        storm.spawn(async move {
            let bearer = format!("Bearer wrong-bearer-{i}");
            let r = raw(
                port,
                "POST",
                "/unlock/link",
                &[("authorization", &bearer)],
                b"",
            )
            .await;
            done.fetch_add(1, Ordering::SeqCst);
            r
        });
    }
    // While the checks run: the gate lets a cookie through and a read of the store's state is answered.
    let by_cookie = raw(
        site.port,
        "POST",
        "/unlock/link",
        &[("cookie", &cookie), ("origin", &origin)],
        b"",
    )
    .await;
    assert_eq!(by_cookie.status, 200);
    assert_eq!(site.state().await["active"], true);
    let finished = done.load(Ordering::SeqCst);
    assert!(
        finished < 10,
        "answered while checks were still waiting or computing ({finished} of 10 done)"
    );
    let mut statuses = Vec::new();
    while let Some(r) = storm.join_next().await {
        let r = r.unwrap();
        match r.status {
            401 => assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer")),
            429 => assert_eq!(r.header("retry-after").as_deref(), Some("1")),
            other => panic!("a wrong bearer was answered {other}"),
        }
        statuses.push(r.status);
    }
    assert!(statuses.contains(&401), "some checks ran: {statuses:?}");
    assert!(
        statuses.contains(&429),
        "one computing and four waiting, the rest refused: {statuses:?}"
    );
    let ok = raw(
        site.port,
        "POST",
        "/unlock/link",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(ok.status, 200);
    site.stop().await;
}

// @spec DSRV-RCV-007, DSRV-RCV-002
#[tokio::test]
async fn a_write_whose_client_closes_the_connection_after_sending_it_is_carried_out_and_logged_to_its_end()
 {
    use tokio::io::AsyncWriteExt;
    let arrived = std::sync::Arc::new(tokio::sync::Notify::new());
    let site = Site::start(
        Cause::Invalid,
        Opts {
            arrived: Some(arrived.clone()),
            ..Opts::default()
        },
    )
    .await;
    let etag = site.state().await["etag"].clone();
    // The read above arrived too; its signal is consumed so the one awaited below is the write's.
    arrived.notified().await;
    let body = json!({"etag": etag}).to_string();
    let a = auth();
    let request = format!(
        "POST /recovery/reset-all HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\n{}: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        site.port,
        a[0].0,
        a[0].1,
        body.len()
    );
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", site.port))
        .await
        .unwrap();
    socket.write_all(request.as_bytes()).await.unwrap();
    // The client goes, without reading the answer, as soon as the handler has started.
    arrived.notified().await;
    drop(socket);
    // The handler's own signal, not a pause: the store was fixed, so recovery mode is left.
    left(&site).await;
    let llm = site.section("llm");
    assert!(llm.get("temperature").is_none() && llm.get("retired_key").is_none());
    let infos = site.infos();
    assert!(
        infos.contains(&"config recovery: reset all (2 keys)".to_string()),
        "{infos:?}"
    );
    assert_eq!(site.valid.count(), 1);
    site.stop().await;
}

// @spec DASH-SHELL-OWN-004, DASH-SHELL-OWN-006, DASH-HOST-RCV-028
#[tokio::test]
async fn an_owner_request_passes_the_gate_in_every_cause_those_that_accept_no_session_cookie_included()
 {
    for cause in [
        Cause::Invalid,
        Cause::Newer,
        Cause::MissingKey,
        Cause::Damaged,
    ] {
        let site = Site::start(cause, Opts::default()).await;
        // An owner session under the key the fixture's handler was built with, sent from this machine.
        let owner = format!(
            "cohost_owner={}",
            cohost_dashboard::access::new_owner_session(&common::owner_key()).unwrap()
        );
        let origin = format!("http://127.0.0.1:{}", site.port);
        let control = json_of(
            &raw(
                site.port,
                "GET",
                "/services/control",
                &[("cookie", &owner)],
                b"",
            )
            .await,
        );
        assert_eq!(
            control,
            json!({"runtime": "compose", "advanced": false, "unlocked": false, "owner": true}),
            "{cause:?}"
        );
        // The Access dialog's check is a gated route that writes nothing: 404 behind the gate, 401 in front of it.
        let passed = raw(
            site.port,
            "PUT",
            "/secrets/access-check",
            &[("cookie", &owner), ("origin", &origin)],
            b"{\"value\":null}",
        )
        .await;
        assert_eq!(passed.status, 404, "{cause:?}: {}", passed.text());
        for headers in [
            vec![("origin", origin.as_str())],
            vec![("cookie", owner.as_str())],
            vec![
                ("cookie", "cohost_owner=forged.value"),
                ("origin", origin.as_str()),
            ],
            vec![
                ("cookie", owner.as_str()),
                ("origin", origin.as_str()),
                ("authorization", "Bearer typo"),
            ],
        ] {
            let refused = raw(
                site.port,
                "PUT",
                "/secrets/access-check",
                &headers,
                b"{\"value\":null}",
            )
            .await;
            assert_eq!(refused.status, 401, "{cause:?} {headers:?}");
            assert_eq!(
                refused.header("www-authenticate").as_deref(),
                Some("Bearer")
            );
        }
        // The forget route expires the owner cookie in recovery mode as in normal mode.
        let forget = raw(
            site.port,
            "POST",
            "/unlock/forget",
            &[("origin", &origin)],
            b"",
        )
        .await;
        assert_eq!(forget.status, 204);
        assert_eq!(
            forget.all("set-cookie"),
            vec![
                "cohost_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0".to_string(),
                "cohost_owner=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0".to_string(),
            ],
            "{cause:?}"
        );
        site.stop().await;
    }
}
