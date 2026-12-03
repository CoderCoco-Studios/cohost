//! The settings editor's engine in Rust, without Node (MOD-CFG-*, CFG-PRES-*); the TypeScript editor tests run the same
//! behavior through the addon.
use cohost_config::editor::{
    apply_section, can_set_key, input_value, path_segments, read_section, reset_path_of,
    section_json_schema, section_key_paths, section_presentation, section_secrets,
};
use cohost_config::yaml::dump_yaml;
use serde_json::{Map, Value, json};

fn none() -> Map<String, Value> {
    Map::new()
}

// @spec MOD-CFG-004, MOD-CFG-005
#[test]
fn a_key_is_literal_when_stored_and_default_when_not_and_the_effective_value_is_given() {
    let tree = json!({
        "cohost": {"name": "Coco", "streamer": "Chris"}, "llm": {"model": "m", "embed_model": "e"},
        "vision": {"obs": {"host": "h", "port": 1, "source": "s", "width": 1}}, "chat": {}, "brain": {},
        "voice": {}, "avatar": {"vtube_studio": {"host": "h", "port": 1, "plugin_name": "p", "plugin_developer": "d"}, "vmc": {"host": "h", "port": 1}},
        "ears": {}, "dashboard": {}, "viewer_text": {"max_chars": 100}
    });
    let r = read_section(&tree, "viewer_text", &[], &none()).unwrap();
    assert_eq!(
        r["keys"]["max_chars"],
        json!({"source": "literal", "editable": true, "value": 100, "raw": "100"})
    );
    assert_eq!(r["keys"]["max_name_chars"]["source"], "default");
    assert_eq!(r["keys"]["max_name_chars"]["value"], 40);
    assert!(r["keys"]["max_name_chars"].get("raw").is_none());
}

// @spec MOD-CFG-002, MOD-CFG-006
#[test]
fn a_secret_reports_only_whether_a_credential_is_set() {
    let r = read_section(
        &json!({}),
        "llm",
        &["llm.claude.api_key".to_string()],
        &none(),
    )
    .unwrap();
    assert_eq!(
        r["keys"]["claude.api_key"],
        json!({"editable": false, "secret": true, "set": true})
    );
    assert_eq!(r["keys"]["openai.api_key"]["set"], false);
    assert!(
        section_secrets("llm")
            .unwrap()
            .contains(&"bedrock.secret_access_key".to_string())
    );
}

// @spec CFG-SEC-016
#[test]
fn a_mcp_servers_token_is_one_secret_key_per_stored_entry() {
    let tree = json!({"tools": {"servers": {"a": {"url": "http://x"}, "b": {"url": "http://y"}}}});
    let r = read_section(
        &tree,
        "tools",
        &["tools.servers.a.token".to_string()],
        &none(),
    )
    .unwrap();
    assert_eq!(r["keys"]["servers.a.token"]["set"], true);
    assert_eq!(r["keys"]["servers.b.token"]["set"], false);
    assert!(
        r["keys"].get("servers.*.token").is_none(),
        "never an aggregate"
    );
}

// @spec MOD-CFG-018
#[test]
fn a_key_an_isolation_override_selects_names_the_override_and_the_units_running_with_it() {
    let running = json!({"LLM_PROVIDER": ["cortex"]})
        .as_object()
        .unwrap()
        .clone();
    let r = read_section(&json!({}), "llm", &[], &running).unwrap();
    assert_eq!(
        r["keys"]["provider"]["isolation"],
        json!({"name": "LLM_PROVIDER", "overriddenBy": ["cortex"]})
    );
}

// @spec MOD-CFG-006
#[test]
fn stored_keys_the_schema_does_not_know_are_listed() {
    let tree = json!({"viewer_text": {"max_chars": 100, "typo": 1}});
    assert_eq!(
        read_section(&tree, "viewer_text", &[], &none()).unwrap()["unknown"],
        json!(["viewer_text.typo"])
    );
}

// @spec MOD-CFG-009, MOD-CFG-010
#[test]
fn an_edit_sets_a_key_and_a_removal_drops_it_and_the_mappings_it_leaves_empty() {
    let tree = json!({"viewer_text": {"max_chars": 100}});
    let values = json!({"max_name_chars": 20}).as_object().unwrap().clone();
    let r = apply_section(&tree, "viewer_text", &values, &[], &[], &none()).unwrap();
    assert_eq!(r["doc"], json!({"max_chars": 100, "max_name_chars": 20}));
    let r = apply_section(
        &tree,
        "viewer_text",
        &none(),
        &["viewer_text.max_chars".to_string()],
        &[],
        &none(),
    )
    .unwrap();
    assert_eq!(r["doc"], Value::Null);
}

// @spec MOD-CFG-009
#[test]
fn a_removal_at_a_list_index_no_list_has_removes_nothing() {
    let tree = json!({"dashboard": {"allowed_hosts": ["a", "b"]}});
    for index in [
        "2",
        "99999999999999999999",
        "340282366920938463463374607431768211456",
    ] {
        let r = apply_section(
            &tree,
            "dashboard",
            &none(),
            &[format!("dashboard.allowed_hosts[{index}]")],
            &[],
            &none(),
        )
        .unwrap();
        assert_eq!(r["ok"], true, "{index}");
        assert_eq!(r["doc"], json!({"allowed_hosts": ["a", "b"]}), "{index}");
    }
}

// @spec MOD-CFG-009
#[test]
fn a_removal_path_with_an_empty_name_names_the_key_without_it() {
    let tree = json!({"dashboard": {"port": 9000, "allowed_hosts": ["a"]}});
    let r = apply_section(
        &tree,
        "dashboard",
        &none(),
        &["dashboard..port".to_string()],
        &[],
        &none(),
    )
    .unwrap();
    assert_eq!(r["ok"], true);
    assert_eq!(r["doc"], json!({"allowed_hosts": ["a"]}));
}

// @spec MOD-CFG-011
#[test]
fn a_secret_a_missing_value_and_a_foreign_path_are_refused() {
    let values = json!({"claude.api_key": "k", "nope": 1, "provider": null})
        .as_object()
        .unwrap()
        .clone();
    let r = apply_section(
        &json!({}),
        "llm",
        &values,
        &["cohost.name".to_string(), "llm.claude.api_key".to_string()],
        &[],
        &none(),
    )
    .unwrap();
    assert_eq!(r["ok"], false);
    let messages: Vec<&str> = r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["message"].as_str().unwrap())
        .collect();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("a secret; credentials are written through the secret route"))
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("not a key of section llm"))
    );
    assert!(messages.iter().any(|m| m.contains("a value is required")));
    assert!(
        messages
            .iter()
            .any(|m| m.contains("not a path under section llm"))
    );
}

// @spec MOD-CFG-015
#[test]
fn the_dashboard_section_warns_that_the_page_address_moves_with_a_port() {
    let values = json!({"port": 4000}).as_object().unwrap().clone();
    let r = apply_section(&json!({}), "dashboard", &values, &[], &[], &none()).unwrap();
    let warnings: Vec<&str> = r["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings[1].ends_with("changes to port 4000 once it is restarted"),
        "{warnings:?}"
    );
}

// @spec MOD-CFG-018
#[test]
fn an_edited_key_a_running_unit_overrides_warns_naming_the_units() {
    let running = json!({"LLM_PROVIDER": ["cortex", "memory"]})
        .as_object()
        .unwrap()
        .clone();
    let values = json!({"provider": "openai"}).as_object().unwrap().clone();
    let r = apply_section(&json!({}), "llm", &values, &[], &[], &running).unwrap();
    assert_eq!(
        r["warnings"][0],
        "llm.provider: cortex, memory are running isolated with LLM_PROVIDER, so the new value applies only after they are started again without isolation"
    );
}

// @spec CFG-PRES-001, CFG-PRES-004
#[test]
fn a_section_lists_its_keys_and_an_unknown_section_is_an_error() {
    assert!(
        section_key_paths("viewer_text")
            .unwrap()
            .contains(&"viewer_text.max_chars".to_string())
    );
    assert_eq!(
        section_key_paths("brain.working_memory_events").unwrap(),
        ["brain.working_memory_events"]
    );
    assert_eq!(
        section_key_paths("nope").unwrap_err().message,
        "no such config section: nope"
    );
}

// @spec MOD-CFG-001, CFG-PRES-010
#[test]
fn the_json_schema_carries_bounds_defaults_help_and_the_secret_marks() {
    let s = section_json_schema("llm").unwrap();
    assert_eq!(s["properties"]["num_ctx"]["type"], "integer");
    assert_eq!(s["properties"]["num_ctx"]["exclusiveMinimum"], 0);
    assert_eq!(s["properties"]["num_ctx"]["default"], 8192);
    assert_eq!(s["properties"]["temperature"]["maximum"], 2);
    assert_eq!(
        s["properties"]["claude"]["properties"]["api_key"]["x-secret"],
        true
    );
    assert!(s["properties"]["model"].get("default").is_none());
    assert!(s["required"].as_array().unwrap().contains(&json!("model")));
    assert!(s["properties"]["provider"]["description"].is_string());
    let tools = section_json_schema("tools").unwrap();
    assert!(
        tools["properties"]["servers"].get("type").is_none()
            && tools["properties"]["servers"]["properties"]["*"].is_object()
    );
}

// @spec MOD-CFG-019, MOD-CFG-020, MOD-CFG-021, MOD-CFG-022
#[test]
fn the_presentation_of_a_section_is_its_own_entry_and_its_keys_by_relative_name() {
    let p = section_presentation("viewer_text").unwrap();
    assert!(p["title"].is_string() && p["group"].is_string() && p["about"].is_string());
    assert!(p["keys"]["max_chars"]["help"].is_string());
}

#[test]
fn a_path_with_list_indexes_splits_into_names_and_numbers_and_a_list_is_reset_whole() {
    assert_eq!(
        path_segments("a.b[0].c"),
        [json!("a"), json!("b"), json!(0), json!("c")]
    );
    assert_eq!(path_segments("x[1][2]"), [json!("x"), json!(1), json!(2)]);
    assert_eq!(path_segments("a..b"), [json!("a"), json!("b")]);
    assert_eq!(path_segments(""), Vec::<Value>::new());
    assert_eq!(path_segments(".a."), [json!("a")]);
    assert_eq!(path_segments("[3]"), [json!(3)]);
    assert_eq!(path_segments("a[x]"), [json!("a[x]")]);
    // An index wider than 64 bits is one no list has, never the first entry.
    let wide = path_segments("a[99999999999999999999]");
    assert_eq!(wide[0], json!("a"));
    assert!(wide[1].as_u64().is_some_and(|i| i > u64::from(u32::MAX)));
    assert_eq!(
        reset_path_of("brain.salience.reflexes[1].match"),
        "brain.salience.reflexes"
    );
}

#[test]
fn a_key_can_be_set_alone_unless_it_is_a_section_a_credential_or_inside_a_list_entry() {
    assert!(can_set_key("viewer_text.max_chars"));
    assert!(can_set_key("brain.salience.barge_in_sources[0]"));
    assert!(!can_set_key("viewer_text"));
    assert!(!can_set_key("llm.claude.api_key"));
    assert!(!can_set_key("brain.salience.reflexes[0]"));
    assert!(!can_set_key("brain.salience.reflexes[0].match"));
    assert!(!can_set_key("nope.nothing"));
}

#[test]
fn typed_text_is_read_as_yaml_when_that_fits_the_key_and_as_text_otherwise() {
    assert_eq!(input_value("viewer_text.max_chars", "300"), json!(300));
    assert_eq!(input_value("llm.model", "qwen2.5:7b"), json!("qwen2.5:7b"));
    assert_eq!(input_value("llm.model", "null"), json!("null"));
    assert_eq!(
        input_value("brain.salience.barge_in_sources", "[a, b]"),
        json!(["a", "b"])
    );
    assert_eq!(input_value("llm.num_ctx", "lots"), json!("lots"));
}

#[test]
fn yaml_text_is_block_style_with_sequences_indented_under_their_key() {
    assert_eq!(
        dump_yaml(&json!({"a": {"b": [1, {"c": 2}]}, "d": "x"})),
        "a:\n  b:\n    - 1\n    - c: 2\nd: x\n"
    );
    assert_eq!(dump_yaml(&json!("true")), "\"true\"\n");
}
