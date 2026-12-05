//! The JSON a failure crosses the napi boundary as (CORE-BND-002).
use cohost_config::error::{ConfigProblem, encode_error};

// @spec CORE-BND-002, CORE-LAY-003
#[test]
fn an_error_encodes_as_json_with_kind_and_message() {
    let json = encode_error("data-dir-required", "COHOST_DATA_DIR is not set", None, &[]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["kind"], "data-dir-required");
    assert_eq!(v["message"], "COHOST_DATA_DIR is not set");
    assert!(
        v.get("problems").is_none(),
        "no problem list when there is none"
    );
    assert!(v.get("code").is_none());
}

// @spec CORE-BND-002, CORE-LAY-003
#[test]
fn a_failed_system_call_carries_its_code() {
    let json = encode_error("io", "no such file", Some("ENOENT"), &[]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["code"], "ENOENT");
}

// @spec CORE-BND-002, CORE-LAY-003
#[test]
fn a_problem_list_is_carried_as_data() {
    let problems = [ConfigProblem {
        file: "settings.json".into(),
        path: "llm.model".into(),
        message: "must not be empty".into(),
        kind: "schema".into(),
    }];
    let json = encode_error("config", "Invalid settings.json", None, &problems);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["problems"][0]["path"], "llm.model");
    assert_eq!(v["problems"][0]["kind"], "schema");
}

// @spec CORE-BND-007
#[test]
fn the_crate_reports_its_version() {
    assert_eq!(cohost_config::VERSION, env!("CARGO_PKG_VERSION"));
}
