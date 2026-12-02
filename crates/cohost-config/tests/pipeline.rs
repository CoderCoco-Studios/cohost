//! The settings pipeline in Rust, without Node (CFG-ISO-*, CFG-ENV-011, CFG-LOAD-002, CFG-SEC-*); the comparison with the YAML
//! package runs in `packages/config/test/native-yaml.test.ts`.
use cohost_config::pipeline::{
    coerce_empty_numbers, concrete_keys, decode_isolation, encode_isolation,
    isolation_overridden_keys, parse_config_text, placeholder_issues, unknown_keys_in,
};
use cohost_config::schema::sections::section_node;
use cohost_config::secrets::{is_secret_prefix, secret_path_matches, secret_path_of};
use serde_json::{Map, Value, json};

// @spec CFG-ISO-007
#[test]
fn an_isolation_value_decodes_to_overrides_in_order_and_an_empty_one_to_none() {
    assert!(decode_isolation(None).unwrap().is_empty());
    assert!(decode_isolation(Some("  ")).unwrap().is_empty());
    let got = decode_isolation(Some(r#"{"VOICE_ENGINE":"stub","LLM_PROVIDER":"mock"}"#)).unwrap();
    assert_eq!(
        got,
        vec![
            ("VOICE_ENGINE".to_string(), "stub".to_string()),
            ("LLM_PROVIDER".to_string(), "mock".to_string())
        ]
    );
    assert_eq!(
        encode_isolation(&got).unwrap(),
        r#"{"VOICE_ENGINE":"stub","LLM_PROVIDER":"mock"}"#
    );
    assert_eq!(encode_isolation(&Vec::new()).unwrap(), "");
}

// @spec CFG-ISO-010
#[test]
fn a_bad_isolation_value_is_refused_naming_the_variable() {
    for bad in ["{", "[1]", r#"{"NOPE":"x"}"#, r#"{"LLM_PROVIDER":1}"#] {
        let err = decode_isolation(Some(bad)).unwrap_err();
        assert!(
            err.message.contains("COHOST_ISOLATION"),
            "{bad}: {}",
            err.message
        );
        assert_eq!(err.kind, "isolation");
    }
    assert!(
        decode_isolation(Some(r#"{"A":"x","B":"y"}"#))
            .unwrap_err()
            .message
            .contains("unknown overrides: A, B")
    );
    assert!(isolation_overridden_keys(Some("{")).is_empty());
    assert_eq!(
        isolation_overridden_keys(Some(r#"{"TOOLS_MODE":"mock"}"#)),
        vec![("TOOLS_MODE".to_string(), "tools.mode".to_string())]
    );
}

// @spec CFG-ENV-011
#[test]
fn a_placeholder_is_one_issue_at_its_path_and_never_substituted() {
    let raw = json!({"llm": {"model": "${MODEL}"}, "chat": {"ignore_users": ["ok", "${X:-y}"]}, "voice": {"openai": {"api_key": "${KEY}"}}});
    let issues = placeholder_issues(&raw, "");
    let paths: Vec<&str> = issues.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(
        paths,
        ["llm.model", "chat.ignore_users[1]", "voice.openai.api_key"]
    );
    assert!(issues[0].message.contains("write the value as a literal"));
    assert!(issues[2].message.contains("masked field"));
}

// @spec CFG-LOAD-002
#[test]
fn keys_written_with_no_value_are_dropped_at_any_depth() {
    assert_eq!(
        coerce_empty_numbers(
            &json!({"a": null, "b": {"c": null, "d": 1}, "e": [null, {"f": null}]})
        ),
        json!({"b": {"d": 1}, "e": [null, {}]})
    );
}

// @spec CFG-SEC-016
#[test]
fn a_secret_path_matches_a_wildcard_for_one_non_empty_key() {
    assert!(secret_path_matches(
        "tools.servers.a.token",
        "tools.servers.*.token"
    ));
    assert!(!secret_path_matches(
        "tools.servers..token",
        "tools.servers.*.token"
    ));
    assert!(!secret_path_matches(
        "tools.servers.a.b.token",
        "tools.servers.*.token"
    ));
    assert_eq!(
        secret_path_of("llm.claude.api_key"),
        Some("llm.claude.api_key")
    );
    assert_eq!(secret_path_of("llm.model"), None);
    assert!(is_secret_prefix("tools.servers"));
    assert!(!is_secret_prefix("llm.claude.api_key"));
    let keys = concrete_keys(
        &json!({"tools": {"servers": {"a": {}, "b": {}}}}),
        &["tools", "servers", "*", "token"],
        &[],
    );
    assert!(
        keys.is_empty(),
        "a wildcard-free segment names a key only where the map holds it"
    );
}

// @spec CFG-LOAD-005, CFG-LOAD-006
#[test]
fn unknown_keys_are_found_against_the_schema_including_inside_array_entries() {
    let node = section_node("brain.salience").unwrap();
    let raw = json!({"typo_key": 1, "reflexes": [{"match": "x", "say": ["a"]}, {"match": "y", "say": ["b"], "emtion": "sad"}], "module": {"llm": {"provider": "", "model": ""}}});
    assert_eq!(
        unknown_keys_in(&raw, node, "brain.salience"),
        [
            "brain.salience.typo_key",
            "brain.salience.reflexes[1].emtion"
        ]
    );
}

// @spec CFG-SEC-002, CFG-SEC-004, CFG-SEC-017
#[test]
fn a_credential_in_the_text_is_ignored_and_one_delivered_is_merged_after_validation() {
    let text = "cohost: {name: Coco, streamer: Chris}\nllm: {model: m, embed_model: e, claude: {api_key: from-the-text}}\nvision: {obs: {host: h, port: 1, source: s, width: 1}}\nchat: {}\nbrain: {}\nvoice: {}\navatar: {vtube_studio: {host: h, port: 1, plugin_name: p, plugin_developer: d}, vmc: {host: h, port: 1}}\nears: {}\ndashboard: {}\n";
    let mut secrets = Map::new();
    secrets.insert("llm.claude.api_key".into(), json!("delivered"));
    secrets.insert("tools.servers.nope.token".into(), json!("x"));
    secrets.insert("llm.model".into(), json!("not a secret"));
    let r = parse_config_text(text, &secrets, &Vec::new());
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["config"]["llm"]["claude"]["api_key"], "delivered");
    assert_eq!(r["ignoredSecrets"], json!(["llm.claude.api_key"]));
    assert_eq!(r["unmergedSecrets"], json!(["tools.servers.nope.token"]));
}

// @spec CFG-LOAD-007
#[test]
fn a_placeholder_or_bad_yaml_fails_before_the_schema_runs() {
    let r = parse_config_text("a: ${X}\n", &Map::new(), &Vec::new());
    assert_eq!(
        (r["ok"].clone(), r["kind"].clone()),
        (Value::Bool(false), json!("placeholder"))
    );
    let r = parse_config_text("a: [x\n", &Map::new(), &Vec::new());
    assert_eq!(r["kind"], "syntax");
}

// @spec CORE-SCH-005, CORE-BND-001
#[test]
fn a_yaml_number_that_is_not_finite_fails_validation_and_is_not_dropped_as_a_null() {
    let example = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/config.example.yaml"
    ))
    .unwrap();
    for (word, name) in [
        (".inf", "Infinity"),
        ("-.inf", "-Infinity"),
        (".nan", "NaN"),
    ] {
        let text = example.replacen("  temperature: ", &format!("  temperature: {word} # "), 1);
        assert_ne!(text, example);
        let r = parse_config_text(&text, &Map::new(), &Vec::new());
        assert_eq!(r["ok"], false, "{word}");
        assert_eq!(r["kind"], "schema");
        assert_eq!(
            r["issues"],
            json!([{"path": "llm.temperature", "message": format!("Invalid input: expected number, received {name}")}])
        );
        assert_eq!(
            coerce_empty_numbers(&r["raw"])["llm"]["temperature"],
            format!("\u{0}number:{name}")
        );
    }
}
