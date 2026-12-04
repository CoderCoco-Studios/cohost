//! The JSON forms the wrapper and the facade exchange (CORE-BND-001, CORE-BND-002).
use cohost_store::error::{StoreError, StoreIssue};
use cohost_store::json_api::{
    Sink, change_from_json, change_to_json, error_json, error_json_with_out, key_id_of_b64,
    options_from_json, parse, write_options_from_json, write_result_json,
};
use cohost_store::store::{ExpectedRevision, Profile, WriteResult};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

// @spec CORE-BND-002
#[test]
fn an_error_is_json_with_its_kind_message_issues_and_what_the_outlets_were_given() {
    let e = StoreError::invalid(
        "bad",
        vec![StoreIssue {
            path: "a.b".into(),
            message: "no".into(),
        }],
    );
    let v: Value = serde_json::from_str(&error_json(&e)).unwrap();
    assert_eq!(
        (v["kind"].as_str(), v["message"].as_str()),
        (Some("invalid"), Some("bad"))
    );
    assert_eq!(v["issues"][0]["path"], "a.b");
    let sink: Sink = Arc::new(Mutex::new(Vec::new()));
    let o = options_from_json(
        r#"{"dataDir":"/x","isTTY":true,"profile":"dashboard"}"#,
        &sink,
    )
    .unwrap();
    assert_eq!(o.profile, Profile::Dashboard);
    let notice = o.notice.unwrap();
    (notice.write)("the key");
    (notice.warn)("a pointer");
    (o.warn.unwrap())("a loose mode");
    let v: Value =
        serde_json::from_str(&error_json_with_out(&StoreError::new("usage", "x"), &sink)).unwrap();
    let streams: Vec<&str> = v["out"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["stream"].as_str().unwrap())
        .collect();
    assert_eq!(
        streams,
        ["write", "warn", "warning"],
        "a notice given before a failure is not lost"
    );
    assert!(
        options_from_json("{}", &sink)
            .err()
            .unwrap()
            .message
            .contains("dataDir")
    );
}

// @spec CORE-BND-001
#[test]
fn a_change_and_a_write_result_cross_as_json_and_an_absent_part_stays_absent() {
    let text = r#"{"sections":{"logging":{"level":"debug"}},"replaceSections":true,"personality":null,"expressions":{"a":1},"secrets":{"llm.claude.api_key":"k","chat.youtube.api_key":null}}"#;
    let c = change_from_json(text).unwrap();
    assert_eq!(c.personality, Some(None));
    assert!(c.expressions.is_some() && c.replace_sections && !c.replace_secrets);
    assert_eq!(
        serde_json::from_str::<Value>(text).unwrap(),
        change_to_json(&c)
    );
    assert!(change_from_json("{}").unwrap().personality.is_none());
    assert!(change_from_json(r#"{"secrets":{"a":3}}"#).is_err());
    let o =
        write_options_from_json(r#"{"expectedRevision":4,"only":["a"],"dryRun":true}"#).unwrap();
    assert_eq!(
        (o.expected_revision, o.dry_run, o.only),
        (
            Some(ExpectedRevision::Is(4)),
            true,
            Some(vec!["a".to_string()])
        )
    );
    assert_eq!(
        write_result_json(&WriteResult::Conflict { revision: 2 }),
        json!({"ok": false, "conflict": true, "revision": 2})
    );
    assert_eq!(
        write_result_json(&WriteResult::Committed { revision: 2 }),
        json!({"ok": true, "revision": 2})
    );
}

// @spec STORE-KEY-004
#[test]
fn a_key_given_as_base64url_has_its_id_and_anything_else_has_none() {
    use base64::Engine;
    let k = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([7u8; 32]);
    assert_eq!(
        key_id_of_b64(&k),
        Some(cohost_store::keys::key_id(&[7u8; 32]))
    );
    assert_eq!(key_id_of_b64("short"), None);
}

// @spec CORE-BND-001
#[test]
fn the_escape_of_an_unpaired_surrogate_in_a_change_or_a_value_is_read_as_its_marker() {
    let c = change_from_json(
        r#"{"sections":{"cohost":{"name":"a\ud83d"}},"expressions":{"vmc":{"h\udc00":"\ud83d\udc00"}}}"#,
    )
    .unwrap();
    assert_eq!(
        c.sections.unwrap()["cohost"]["name"],
        "a\u{0}surrogate:d83d"
    );
    assert_eq!(
        c.expressions.unwrap().unwrap()["vmc"]["h\u{0}surrogate:dc00"],
        "\u{1f400}"
    );
    assert_eq!(
        parse(r#""\udc00b""#, "the value").unwrap(),
        "\u{0}surrogate:dc00b"
    );
    let e = parse("{", "the value").unwrap_err();
    assert_eq!(e.kind, "usage");
    assert!(
        e.message.starts_with("the value is not JSON: "),
        "{}",
        e.message
    );
}
