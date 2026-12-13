//! The presentation table, the model list and the outbox in Rust (CFG-PRES-*, CFG-MODEL-001, STORE-OUT-001, STORE-OUT-002).
use cohost_config::models::ollama_models;
use cohost_config::outbox::{
    outbox_path, read_personality_outbox, sha256_hex, write_personality_outbox,
};
use cohost_config::presentation::{presentation, section_paths};
use cohost_config::projection::SECTION_PATHS;
use cohost_config::schema::emit::config_schema_json;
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

// @spec CFG-PRES-008
#[test]
fn the_schema_definition_carries_no_presentation_text() {
    // The JSON Schema generated from the definition alone describes no key and titles nothing but the document.
    // Every schema in the document is visited: the values of a map of names are schemas, a default or an enum is data.
    fn visit(schema: &serde_json::Value, at: &str, seen: &mut usize) {
        if let Some(list) = schema.as_array() {
            for child in list {
                visit(child, at, seen);
            }
        }
        let Some(o) = schema.as_object() else { return };
        *seen += 1;
        assert!(!o.contains_key("description"), "{at} has a description");
        assert!(
            at.is_empty() || !o.contains_key("title"),
            "{at} has a title"
        );
        for (word, child) in o {
            match word.as_str() {
                "default" | "enum" | "const" | "required" => {}
                "properties" | "patternProperties" | "$defs" => {
                    for (name, named) in child.as_object().into_iter().flatten() {
                        visit(named, &format!("{at}/{name}"), seen);
                    }
                }
                _ => visit(child, &format!("{at}/{word}"), seen),
            }
        }
    }
    let doc: serde_json::Value = serde_json::from_str(&config_schema_json()).unwrap();
    assert_eq!(doc["title"], "cohost settings");
    let mut seen = 0;
    visit(&doc, "", &mut seen);
    assert!(seen > 200, "{seen} schemas visited");

    // No source file of the definition holds a help or an about sentence of the table.
    let mut sentences: Vec<&str> = Vec::new();
    for s in presentation()["sections"].as_object().unwrap().values() {
        sentences.push(s["about"].as_str().unwrap());
    }
    for k in presentation()["keys"].as_object().unwrap().values() {
        sentences.push(k["help"].as_str().unwrap());
        for item in k
            .get("items")
            .and_then(|i| i.as_object())
            .into_iter()
            .flatten()
        {
            sentences.push(item.1["help"].as_str().unwrap());
        }
    }
    assert!(sentences.len() > 200, "{}", sentences.len());
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/schema");
    let mut files = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let source = std::fs::read_to_string(&path).unwrap();
        files += 1;
        for sentence in &sentences {
            assert!(
                !source.contains(sentence),
                "{} holds the presentation text {sentence:?}",
                path.display()
            );
        }
    }
    assert!(files >= 6, "{files} files under {}", dir.display());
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

/// The outbox's mode is its own, whatever the umask of the process that writes it. The umask belongs to the whole process, so the
/// write runs in a child: this test started again under `umask 077`, with the directory to write in named in its environment.
// @spec STORE-OUT-001
#[test]
fn the_outbox_is_0644_under_a_private_umask() {
    const DIR: &str = "COHOST_TEST_OUTBOX_DATA";
    if let Some(data) = std::env::var_os(DIR) {
        write_personality_outbox("old text", "new text", std::path::Path::new(&data)).unwrap();
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let status = std::process::Command::new("sh")
        .args([
            "-c",
            "umask 077 && exec \"$0\" --exact the_outbox_is_0644_under_a_private_umask",
        ])
        .arg(std::env::current_exe().unwrap())
        .env(DIR, data.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let file = outbox_path(data.path());
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o644
    );
}

// @spec STORE-OUT-001, STORE-OUT-002
#[test]
fn the_outbox_is_written_0644_through_a_rename_and_read_back_and_a_malformed_one_is_refused() {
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
        0o644
    );
    assert_eq!(
        std::fs::read_dir(data.path().join("memory"))
            .unwrap()
            .count(),
        1,
        "no temporary file is left"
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
