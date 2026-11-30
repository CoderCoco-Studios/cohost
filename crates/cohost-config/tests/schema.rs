//! The settings schema's behavior in Rust, without Node (CORE-SCH-001, CORE-SCH-005, CORE-PAR-002); the comparison with the
//! zod schema it replaces runs in `packages/config/test/native-schema.test.ts`.
use cohost_config::schema::{parse_expression_map_json, parse_section, parse_section_json};
use serde_json::{Value, json};

fn parse(section: &str, input: Value) -> (bool, Value, Vec<String>) {
    let r = parse_section(section, Some(&input)).unwrap();
    (
        r.issues.is_empty(),
        r.value.unwrap_or(Value::Null),
        r.issues
            .iter()
            .map(|i| format!("{:?}: {}", i.path, i.message))
            .collect(),
    )
}

// @spec CFG-SCH-024
#[test]
fn an_empty_string_means_the_default() {
    let (ok, v, _) = parse(
        "cohost",
        json!({"name": "Coco", "streamer": "Chris", "timezone": ""}),
    );
    assert!(ok);
    assert_eq!(v["timezone"], "UTC");
}

// @spec CFG-SCH-002
#[test]
fn a_missing_section_with_a_prefault_takes_every_default() {
    let r = parse_section("viewer_text", None).unwrap();
    assert!(r.issues.is_empty());
    let v = r.value.unwrap();
    assert_eq!(v["max_chars"], 500);
    assert_eq!(v["max_name_chars"], 40);
}

#[test]
fn a_required_section_that_is_missing_is_a_problem() {
    let r = parse_section("cohost", None).unwrap();
    assert_eq!(
        r.issues[0].message,
        "Invalid input: expected object, received undefined"
    );
}

// @spec CFG-SCH-026
#[test]
fn the_two_dashboard_ports_must_differ() {
    let (ok, _, issues) = parse("dashboard", json!({"port": 4000, "lan_port": 4000}));
    assert!(!ok);
    assert!(
        issues[0].contains("must differ from dashboard.port"),
        "{issues:?}"
    );
}

// @spec CFG-SCH-045
#[test]
fn the_window_must_keep_room_for_events_other_than_the_co_hosts_own_lines() {
    let (ok, _, issues) = parse(
        "brain",
        json!({"working_memory_events": 5, "working_memory_own_lines": 5}),
    );
    assert!(!ok);
    assert!(
        issues[0].starts_with(
            "[Key(\"working_memory_own_lines\")]: must be less than brain.working_memory_events (5)"
        ),
        "{issues:?}"
    );
}

// @spec CFG-SCH-056, CFG-SCH-057
#[test]
fn a_blank_voice_resolves_to_the_engines_own() {
    let (_, v, _) = parse("voice", json!({"engine": "pocket", "voice": ""}));
    assert_eq!(v["voice"], "alba");
    let (_, v, _) = parse("voice", json!({"engine": "kokoro", "voice": ""}));
    assert_eq!(v["voice"], "af_heart");
}

// @spec CFG-SCH-048
#[test]
fn chat_sources_default_to_twitch_and_repeat_names_are_read_once() {
    let (_, v, _) = parse("chat", json!({"sources": null}));
    assert_eq!(v["sources"], json!(["twitch"]));
    let (_, v, _) = parse("chat", json!({"sources": ["fake", "twitch", "fake"]}));
    assert_eq!(v["sources"], json!(["fake", "twitch"]));
}

// @spec CFG-SCH-071
#[test]
fn a_lan_entry_that_is_a_zone_scoped_address_is_a_problem_and_not_a_crash() {
    let (ok, _, issues) = parse("network", json!({"lan": ["fe80::1%eth0"]}));
    assert!(!ok);
    assert!(
        issues[0].contains("must be a host name, an IP address"),
        "{issues:?}"
    );
}

#[test]
fn an_unknown_section_is_an_error_of_its_own_kind() {
    let err = parse_section("nope", None).err().unwrap();
    assert_eq!(err.kind, "unknown-section");
}

#[test]
fn the_json_result_has_ok_value_and_issues_with_paths_as_arrays() {
    let text = parse_section_json("viewer_text", r#"{"max_chars": 3}"#).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["issues"][0]["path"], json!(["max_chars"]));
    assert_eq!(v["issues"][0]["code"], "too_small");
}

#[test]
fn text_that_is_not_json_is_an_invalid_json_error() {
    assert_eq!(
        parse_section_json("cohost", "{").err().unwrap().kind,
        "invalid-json"
    );
    assert_eq!(
        parse_expression_map_json("{").err().unwrap().kind,
        "invalid-json"
    );
}

#[test]
fn the_emotion_map_limits_a_browser_expression() {
    let long = "y".repeat(65);
    let text = parse_expression_map_json(&json!({"browser": {"happy": long}}).to_string()).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["issues"][0]["message"], "must be at most 64 characters");
}
