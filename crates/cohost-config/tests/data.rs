//! The presentation table, the model list and the outbox in Rust (CFG-PRES-*, CFG-MODEL-001, STORE-OUT-001, STORE-OUT-002).
use cohost_config::models::ollama_models;
use cohost_config::outbox::{
    outbox_path, read_personality_outbox, sha256_hex, write_personality_outbox,
};
use cohost_config::presentation::{presentation, section_paths};
use cohost_config::projection::SECTION_PATHS;
use cohost_config::schema::sections::section_node;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;

// @spec CFG-PRES-001
#[test]
fn the_declared_sections_are_the_projection_loaders_and_each_is_a_section_of_the_schema() {
    assert_eq!(section_paths(), SECTION_PATHS);
    for s in SECTION_PATHS {
        assert!(section_node(s).is_some(), "{s}");
        assert!(
            presentation()["sections"].get(*s).is_some(),
            "{s} has a presentation entry"
        );
    }
    assert_eq!(
        presentation()["sections"].as_object().unwrap().len(),
        SECTION_PATHS.len()
    );
    assert_eq!(
        presentation()["groups"],
        json!(["Identity", "Brain", "Senses", "Voice and body", "System"])
    );
}

// @spec CFG-PRES-002
#[test]
fn every_section_has_a_one_line_title_group_and_about() {
    for (name, s) in presentation()["sections"].as_object().unwrap() {
        for field in ["title", "group", "about"] {
            let text = s[field].as_str().unwrap_or("");
            assert!(
                !text.trim().is_empty() && !text.contains('\n'),
                "{name}.{field}"
            );
        }
        assert!(
            presentation()["groups"]
                .as_array()
                .unwrap()
                .contains(&s["group"]),
            "{name}'s group"
        );
    }
}

// @spec CFG-PRES-003
#[test]
fn every_key_has_one_line_help_and_names_a_declared_section() {
    for (path, k) in presentation()["keys"].as_object().unwrap() {
        let help = k["help"].as_str().unwrap_or("");
        assert!(!help.trim().is_empty() && !help.contains('\n'), "{path}");
        assert!(
            SECTION_PATHS
                .iter()
                .any(|s| path == s || path.starts_with(&format!("{s}."))),
            "{path} is under no declared section"
        );
    }
}

// @spec CFG-MODEL-001
#[test]
fn the_models_ollama_must_pull_are_the_required_and_the_hooks_optional_ones() {
    let config = json!({
        "llm": {"provider": "ollama", "model": "qwen", "embed_model": "nomic"},
        "vision": {"provider": "ollama", "model": ""},
        "brain": {
            "memory": {"embedder": "ollama", "notes": {"capture": {"kind": "llm", "llm": {"model": "small"}}, "consolidator": {"kind": "rules", "llm": {}}}},
            "salience": {"module": {"kind": "llm", "llm": {"provider": "openai", "model": "gpt"}}},
            "affect": {"module": {"kind": "llm", "llm": {}}},
            "cortex": {"critic": {"kind": "llm", "llm": {"model": "qwen"}}}
        }
    });
    assert_eq!(
        ollama_models(&config),
        json!({"required": ["qwen", "nomic"], "optional": ["small"]})
    );
}

// @spec STORE-OUT-001, STORE-OUT-002
#[test]
fn the_outbox_is_written_private_and_read_back_and_a_malformed_one_is_refused() {
    let data = tempfile::tempdir().unwrap();
    assert_eq!(
        sha256_hex("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        read_personality_outbox(&outbox_path(data.path())).unwrap(),
        None
    );
    let file = write_personality_outbox("old text", "new text", data.path()).unwrap();
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(data.path().join("memory"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        read_personality_outbox(&file).unwrap(),
        Some(json!({"base": sha256_hex("old text"), "text": "new text"}))
    );
    std::fs::write(&file, r#"{"base":"nothex","text":"x"}"#).unwrap();
    assert!(
        read_personality_outbox(&file)
            .unwrap_err()
            .message
            .contains("is not a personality outbox")
    );
}

// @spec STORE-OUT-003
#[test]
fn an_outbox_text_with_an_unpaired_surrogate_is_refused_and_nothing_is_written() {
    const REFUSED: &str = "the personality outbox was not written: personality: holds an unpaired UTF-16 surrogate, which is not valid text";
    // The marker the crate's reader of boundary JSON writes for the escape of an unpaired surrogate.
    let half = "likes \u{0}surrogate:d83d frogs";
    let data = tempfile::tempdir().unwrap();
    let file = outbox_path(data.path());
    for (read, text) in [("old text", half), (half, "new text")] {
        let e = write_personality_outbox(read, text, data.path()).unwrap_err();
        assert_eq!(e.message, REFUSED);
        assert!(!file.exists());
    }
    // An outbox that is already there stays as it is.
    write_personality_outbox("old text", "new text", data.path()).unwrap();
    let before = std::fs::read(&file).unwrap();
    assert!(write_personality_outbox("old text", half, data.path()).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), before);
    // A pair is a character.
    write_personality_outbox("old text", "glad \u{1F600}", data.path()).unwrap();
    assert_eq!(
        read_personality_outbox(&file).unwrap().unwrap()["text"],
        "glad \u{1F600}"
    );
}
