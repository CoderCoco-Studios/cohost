//! The projection loader in Rust, without Node (CFG-LOAD-*, CFG-SEC-017, CFG-SEC-020, CFG-USR-001, CFG-USR-002).
use cohost_config::projection::{
    LoadOptions, load_config, load_expressions, load_personality, read_projection,
};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;

fn write(dir: &Path, v: Value) {
    fs::write(dir.join("settings.json"), v.to_string()).unwrap();
}

fn projection(unit: &str, sections: Value) -> Value {
    json!({"format": 1, "unit": unit, "revision": 3, "sections": sections, "documents": {"personality": "be kind", "expressions": {"browser": {"gestures": {}}}}})
}

fn opts(dir: &Path) -> LoadOptions {
    LoadOptions {
        dir: Some(dir.to_path_buf()),
        isolation: Some(String::new()),
        ..LoadOptions::default()
    }
}

// @spec CFG-LOAD-007
#[test]
fn a_missing_or_malformed_projection_names_the_file_and_who_writes_it() {
    let dir = tempfile::tempdir().unwrap();
    let err = read_projection(dir.path()).err().unwrap();
    assert_eq!(err.kind, "config");
    assert!(
        err.message.contains("does not exist")
            && err
                .message
                .contains("written by the dashboard, cohostctl or the unit runner"),
        "{}",
        err.message
    );
    assert_eq!(err.problems[0].kind, "syntax");
    for (text, why) in [
        ("{", "is not JSON"),
        (r#"{"format":2}"#, "is not a projection of format 1"),
        (r#"{"format":1,"unit":"x"}"#, "is not a whole projection"),
    ] {
        fs::write(dir.path().join("settings.json"), text).unwrap();
        assert!(
            read_projection(dir.path())
                .err()
                .unwrap()
                .message
                .contains(why),
            "{text}"
        );
    }
}

// @spec CFG-LOAD-009
#[test]
fn a_projection_with_an_unpaired_surrogate_is_refused_as_that_and_not_as_not_json() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    for text in [
        r#"{"format":1,"unit":"chat","revision":1,"sections":{"cohost":{"name":"a\ud83d","streamer":"x"}}}"#,
        r#"{"format":1,"unit":"chat","revision":1,"sections":{},"documents":{"personality":"\udc00"}}"#,
        r#"{"format":1,"unit":"chat","revision":1,"sections":{"tools":{"servers":{"a\ud83d":{}}}}}"#,
    ] {
        fs::write(&file, text).unwrap();
        let errors = [
            read_projection(dir.path()).err().unwrap(),
            load_config(&opts(dir.path())).err().unwrap(),
            load_personality(dir.path()).err().unwrap(),
            load_expressions(dir.path()).err().unwrap(),
        ];
        for err in errors {
            assert_eq!(err.kind, "config");
            assert!(
                err.message.starts_with(&format!(
                    "{} holds a text with an unpaired UTF-16 surrogate, which no write of the settings store produces: ",
                    file.display()
                )) && err
                    .message
                    .contains("written by the dashboard, cohostctl or the unit runner")
                    && !err.message.contains("not JSON"),
                "{}",
                err.message
            );
            assert_eq!(err.problems[0].kind, "syntax");
        }
    }
    // The escape of a whole pair is the character it writes.
    fs::write(
        &file,
        r#"{"format":1,"unit":"chat","revision":1,"sections":{},"documents":{"personality":"😀"}}"#,
    )
    .unwrap();
    assert_eq!(load_personality(dir.path()).unwrap(), "\u{1F600}");
}

// @spec CFG-LOAD-001
#[test]
fn only_the_held_sections_are_loaded_and_a_null_section_takes_its_defaults() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        projection(
            "chat",
            json!({"viewer_text": null, "logging": {"level": "debug"}}),
        ),
    );
    let loaded = load_config(&opts(dir.path())).unwrap();
    assert_eq!(loaded.unit, "chat");
    assert_eq!(loaded.config["viewer_text"]["max_chars"], 500);
    assert_eq!(loaded.config["logging"]["level"], "debug");
    assert!(loaded.config.get("llm").is_none());
    assert_eq!(loaded.held, ["viewer_text", "logging"]);
}

// @spec CFG-LOAD-003
#[test]
fn an_invalid_section_fails_naming_every_bad_path() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        projection(
            "chat",
            json!({"viewer_text": {"max_chars": 3, "max_name_chars": 1}}),
        ),
    );
    let err = load_config(&opts(dir.path())).err().unwrap();
    assert!(err.message.starts_with("Invalid "), "{}", err.message);
    let paths: Vec<&str> = err.problems.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(
        paths,
        ["viewer_text.max_chars", "viewer_text.max_name_chars"]
    );
}

// @spec CFG-LOAD-005
#[test]
fn unknown_keys_are_one_warning_and_the_load_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        projection(
            "chat",
            json!({"viewer_text": {"max_chars": 100, "typo": 1}, "not_a_section": {}}),
        ),
    );
    let loaded = load_config(&opts(dir.path())).unwrap();
    assert_eq!(loaded.warnings.len(), 1);
    assert!(
        loaded.warnings[0].ends_with("ignoring unknown keys: not_a_section, viewer_text.typo"),
        "{}",
        loaded.warnings[0]
    );
}

// @spec CFG-LOAD-001
#[test]
fn a_projection_for_another_unit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), projection("chat", json!({})));
    let mut o = opts(dir.path());
    o.unit = Some("voice".into());
    assert!(
        load_config(&o)
            .err()
            .unwrap()
            .message
            .contains("is the projection of chat, not of voice")
    );
}

// @spec CFG-SEC-017, CFG-SEC-020
#[test]
fn delivered_credentials_are_set_after_validation_and_a_stray_one_is_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        projection("ears", json!({"ears": {}, "logging": {}})),
    );
    let mut o = opts(dir.path());
    let mut creds = Map::new();
    creds.insert("ears.openai.api_key".into(), json!("k"));
    creds.insert("llm.claude.api_key".into(), json!("not held"));
    creds.insert("ears.http.verifier".into(), json!("a".repeat(64)));
    o.credentials = creds;
    let loaded = load_config(&o).unwrap();
    assert_eq!(loaded.config["ears"]["openai"]["api_key"], "k");
    assert_eq!(loaded.config["ears"]["http"]["verifier"], "a".repeat(64));
    assert_eq!(loaded.warnings.len(), 1);
    assert!(
        loaded.warnings[0].contains("ignoring the delivered credential llm.claude.api_key"),
        "{}",
        loaded.warnings[0]
    );
    let mut bad = opts(dir.path());
    bad.credentials
        .insert("ears.http.verifier".into(), json!("nothex"));
    assert!(load_config(&bad).unwrap().warnings[0].contains("not 64 lowercase hex digits"));
}

// @spec CFG-ISO-007
#[test]
fn an_isolation_override_applies_only_to_a_held_section() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        projection("voice", json!({"voice": {"engine": "kokoro"}})),
    );
    let mut o = opts(dir.path());
    o.isolation = Some(r#"{"VOICE_ENGINE":"stub","LLM_PROVIDER":"mock"}"#.into());
    let loaded = load_config(&o).unwrap();
    assert_eq!(loaded.config["voice"]["engine"], "stub");
    assert!(loaded.config.get("llm").is_none());
}

// @spec CFG-LOAD-001
#[test]
fn the_rule_across_two_brain_sections_runs_only_where_both_are_held() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        projection(
            "salience",
            json!({"brain.working_memory_events": 4, "brain.working_memory_own_lines": 9}),
        ),
    );
    let err = load_config(&opts(dir.path())).err().unwrap();
    assert_eq!(err.problems[0].path, "brain.working_memory_own_lines");
    write(
        dir.path(),
        projection("salience", json!({"brain.working_memory_own_lines": 9})),
    );
    assert!(
        load_config(&opts(dir.path())).is_ok(),
        "the events section is not held, so the rule is the store's to check"
    );
}

// @spec CFG-USR-001, CFG-USR-002
#[test]
fn the_documents_are_read_from_the_projection() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), projection("memory", json!({})));
    assert_eq!(load_personality(dir.path()).unwrap(), "be kind");
    assert!(
        load_expressions(dir.path())
            .unwrap()
            .get("browser")
            .is_some()
    );
    let mut p = projection("memory", json!({}));
    p["documents"] = json!({});
    write(dir.path(), p);
    assert!(
        load_personality(dir.path())
            .err()
            .unwrap()
            .message
            .contains("holds no personality document")
    );
    assert_eq!(load_expressions(dir.path()).unwrap(), json!({}));
}
