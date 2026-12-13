//! Projections (STORE-PROJ-001 to -007), the credentials message (STORE-DLV-002, -006) and the reflection outbox (STORE-OUT-002).
mod common;
use cohost_config::outbox::{outbox_path, sha256_hex, write_personality_outbox};
use cohost_store::delivery::{MAX_MESSAGE_BYTES, credentials_message, message_text, pocket_token};
use cohost_store::outbox::{OutboxResult, apply_personality_outbox};
use cohost_store::projection::{
    expressions_units, personality_units, projected_units, projection_dir, projection_of,
    write_projections,
};
use cohost_store::store::{StoreChange, WriteOptions, WriteResult};
use common::*;
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn secret(path: &str, value: &str) -> StoreChange {
    StoreChange {
        secrets: Some([(path.to_string(), Some(value.to_string()))].into()),
        ..StoreChange::default()
    }
}

fn mode(p: &std::path::Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

// @spec STORE-PROJ-001
#[test]
fn a_projection_holds_the_declared_sections_and_documents_and_never_a_credential() {
    let e = env();
    let mut s = e.open();
    s.write(
        &StoreChange {
            personality: Some(Some("Be kind.".into())),
            ..StoreChange::default()
        },
        &WriteOptions::default(),
    )
    .unwrap();
    s.write(
        &secret("chat.youtube.api_key", "yt-hidden"),
        &WriteOptions::default(),
    )
    .unwrap();
    s.set_token(cohost_store::token::NewToken::Given(
        "a control token that is long enough to be accepted",
    ))
    .unwrap();
    let units = projected_units();
    let chat = units.iter().find(|u| u.id == "chat").unwrap();
    let p = projection_of(&mut s, chat).unwrap();
    assert_eq!(p["format"], 1);
    assert_eq!(p["unit"], "chat");
    let sections = p["sections"].as_object().unwrap();
    assert_eq!(sections.keys().cloned().collect::<Vec<_>>(), chat.config);
    assert!(sections["cohost"].is_object());
    assert!(
        sections["chat"].is_null(),
        "a declared section the store does not hold is null"
    );
    assert!(
        p["documents"].as_object().unwrap().is_empty(),
        "chat declares no document"
    );
    let text = p.to_string();
    assert!(!text.contains("yt-hidden") && !text.contains("verifier"));
    let personality = units
        .iter()
        .find(|u| u.documents.iter().any(|d| d == "personality"))
        .unwrap();
    assert_eq!(
        projection_of(&mut s, personality).unwrap()["documents"]["personality"],
        "Be kind."
    );
}

// @spec STORE-PROJ-005
#[test]
fn the_models_projection_is_listed_with_the_units_that_declare_something() {
    let ids: Vec<String> = projected_units().into_iter().map(|u| u.id).collect();
    assert_eq!(ids.last().map(String::as_str), Some("models"));
    assert!(
        !ids.contains(&"redis".to_string()),
        "a unit that declares nothing gets no projection"
    );
    assert_eq!(
        projected_units().last().unwrap().config,
        cohost_config::models::OLLAMA_MODEL_SECTIONS.map(String::from)
    );
}

// @spec STORE-PROJ-006, STORE-PROJ-007
#[test]
fn the_units_that_declare_a_document_are_listed_for_the_rewrite_after_a_save() {
    assert!(!personality_units().is_empty());
    assert!(
        personality_units()
            .iter()
            .all(|u| u.documents.iter().any(|d| d == "personality"))
    );
    assert!(!expressions_units().is_empty());
}

// @spec STORE-PROJ-002, STORE-PROJ-003
#[test]
fn projections_are_written_privately_from_one_revision_and_stale_directories_are_removed() {
    let e = env();
    let mut s = e.open();
    let root = e.data.parent().unwrap().join("workspace");
    fs::create_dir_all(root.join("data/projections/old-unit")).unwrap();
    write_projections(&mut s, &root, None).unwrap();
    let base = root.join("data/projections");
    assert!(
        !base.join("old-unit").exists(),
        "a directory that names no unit is removed"
    );
    fs::remove_dir_all(root.join("data")).unwrap();
    write_projections(&mut s, &root, None).unwrap();
    assert_eq!(
        mode(&base),
        0o700,
        "a directory the store creates is private"
    );
    assert!(
        !base.join("old-unit").exists(),
        "a directory that names no unit is removed"
    );
    for u in projected_units() {
        let dir = projection_dir(&root, &u.compose_name);
        assert_eq!(mode(&dir), 0o700, "{}", u.id);
        let file = dir.join("settings.json");
        assert_eq!(mode(&file), 0o600);
        let v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(v["revision"], s.revision().unwrap());
    }
    // `only` leaves other directories alone.
    fs::create_dir_all(base.join("keep-me")).unwrap();
    let chat: Vec<_> = projected_units()
        .into_iter()
        .filter(|u| u.id == "chat")
        .collect();
    write_projections(&mut s, &root, Some(&chat)).unwrap();
    assert!(base.join("keep-me").exists());
}

// @spec STORE-PROJ-002
#[test]
fn a_unit_name_that_could_leave_the_projections_directory_and_a_symbolic_link_are_refused() {
    let e = env();
    let mut s = e.open();
    let root = e.data.parent().unwrap().join("workspace");
    let mut bad = projected_units().remove(0);
    bad.compose_name = "../escape".into();
    let err = write_projections(&mut s, &root, Some(&[bad]))
        .err()
        .unwrap();
    assert!(err.message.contains("not a unit name"), "{}", err.message);
    assert!(!root.join("data").exists(), "nothing was written");
    fs::create_dir_all(root.join("data")).unwrap();
    std::os::unix::fs::symlink(e.data.parent().unwrap(), root.join("data/projections")).unwrap();
    let err = write_projections(&mut s, &root, None).err().unwrap();
    assert!(err.message.contains("symbolic link"), "{}", err.message);
}

// @spec STORE-DLV-002, STORE-STATE-001
#[test]
fn a_units_message_holds_the_credentials_it_declares_and_the_ears_verifier_and_a_state_key() {
    let e = env();
    let mut s = e.open();
    s.write(
        &secret("chat.youtube.api_key", "yt-key"),
        &WriteOptions::default(),
    )
    .unwrap();
    s.write(
        &secret("llm.claude.api_key", "claude-key"),
        &WriteOptions::default(),
    )
    .unwrap();
    s.set_token(cohost_store::token::NewToken::Given(
        "a control token that is long enough to be accepted",
    ))
    .unwrap();
    let m = credentials_message(&mut s, "chat").unwrap().unwrap();
    assert_eq!(
        (m.unit.as_str(), m.revision),
        ("chat", s.revision().unwrap())
    );
    assert_eq!(
        m.credentials
            .get("chat.youtube.api_key")
            .map(String::as_str),
        Some("yt-key")
    );
    assert!(
        !m.credentials.contains_key("llm.claude.api_key"),
        "chat does not declare it"
    );
    assert!(m.state_key.is_some(), "chat sets stateKey");
    let ears = credentials_message(&mut s, "ears").unwrap().unwrap();
    assert_eq!(
        ears.credentials
            .get("ears.http.verifier")
            .map(String::as_str)
            .map(str::len),
        Some(64)
    );
    assert!(ears.state_key.is_none());
    assert!(
        credentials_message(&mut s, "redis").unwrap().is_none(),
        "no secret path and no state key: no message"
    );
    assert!(
        credentials_message(&mut s, "no-such-unit")
            .unwrap()
            .is_none()
    );
    let text = message_text(&m).unwrap();
    assert!(serde_json::from_str::<serde_json::Value>(&text).unwrap()["format"] == 1);
}

// @spec STORE-DLV-002
#[test]
fn a_tools_message_expands_the_wildcard_to_the_stored_servers_only() {
    let e = env();
    let mut s = e.open();
    let mut c = change_sections(
        json!({"tools": {"servers": {"search": {"url": "https://search.example/mcp"}}}}),
    );
    c.secrets = Some(
        [(
            "tools.servers.search.token".to_string(),
            Some("tok".to_string()),
        )]
        .into(),
    );
    assert!(matches!(
        s.write(&c, &WriteOptions::default()).unwrap(),
        WriteResult::Committed { .. }
    ));
    let m = credentials_message(&mut s, "tools").unwrap().unwrap();
    assert_eq!(
        m.credentials
            .get("tools.servers.search.token")
            .map(String::as_str),
        Some("tok")
    );
    // A token row whose server is gone is left out even if a row survived.
    raw(&e)
        .execute("UPDATE sections SET doc = '{}' WHERE path = 'tools'", [])
        .unwrap();
    let m = credentials_message(&mut s, "tools").unwrap().unwrap();
    assert!(!m.credentials.contains_key("tools.servers.search.token"));
}

// @spec STORE-DLV-002
#[test]
fn a_message_larger_than_64_kib_is_refused_naming_the_unit_not_a_value() {
    let e = env();
    let mut s = e.open();
    let mut m = credentials_message(&mut s, "chat").unwrap().unwrap();
    m.credentials
        .insert("x".into(), "v".repeat(MAX_MESSAGE_BYTES));
    let err = message_text(&m).err().unwrap();
    assert!(
        err.message.contains("chat") && !err.message.contains("vvvv"),
        "{}",
        err.message
    );
}

// @spec STORE-DLV-006
#[test]
fn the_pocket_token_is_the_stored_credential_or_empty() {
    let e = env();
    let mut s = e.open();
    assert_eq!(pocket_token(&s).unwrap(), "");
    s.write(
        &secret("voice.pocket.hf_token", "hf-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    assert_eq!(pocket_token(&s).unwrap(), "hf-1");
}

fn outbox_for(e: &Env, read: &str, text: &str) -> std::path::PathBuf {
    write_personality_outbox(read, text, &e.data).unwrap()
}

// @spec STORE-OUT-002
#[test]
fn an_outbox_whose_base_matches_is_applied_and_deleted() {
    let e = env();
    let mut s = e.open();
    s.write(
        &StoreChange {
            personality: Some(Some("old".into())),
            ..StoreChange::default()
        },
        &WriteOptions::default(),
    )
    .unwrap();
    assert_eq!(
        apply_personality_outbox(&mut s, &e.data).unwrap(),
        OutboxResult::None
    );
    let file = outbox_for(&e, "old", "new text");
    let r = apply_personality_outbox(&mut s, &e.data).unwrap();
    assert!(matches!(r, OutboxResult::Applied { .. }), "{r:?}");
    assert_eq!(s.personality().unwrap().as_deref(), Some("new text"));
    assert!(!file.exists());
}

// @spec STORE-OUT-002
#[test]
fn an_outbox_whose_base_differs_is_kept_and_reported_as_a_conflict() {
    let e = env();
    let mut s = e.open();
    s.write(
        &StoreChange {
            personality: Some(Some("changed since".into())),
            ..StoreChange::default()
        },
        &WriteOptions::default(),
    )
    .unwrap();
    let file = outbox_for(&e, "what the pass read", "new text");
    let r = apply_personality_outbox(&mut s, &e.data).unwrap();
    assert!(
        matches!(&r, OutboxResult::Kept { reason, .. } if reason == "conflict"),
        "{r:?}"
    );
    assert!(file.exists(), "the outbox is put back");
    assert_eq!(s.personality().unwrap().as_deref(), Some("changed since"));
    assert_eq!(sha256_hex("what the pass read").len(), 64);
}

// @spec STORE-OUT-002
#[test]
fn an_outbox_that_is_not_base_and_text_is_kept_as_invalid() {
    let e = env();
    let mut s = e.open();
    let file = outbox_path(&e.data);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{\"base\": 3}").unwrap();
    let r = apply_personality_outbox(&mut s, &e.data).unwrap();
    assert!(
        matches!(&r, OutboxResult::Kept { reason, .. } if reason == "invalid"),
        "{r:?}"
    );
    assert!(file.exists());
}

// @spec STORE-OUT-002
#[test]
fn a_text_the_store_refuses_is_kept_as_invalid() {
    let e = env();
    let mut s = e.open();
    let file = outbox_for(&e, "", &"x".repeat(64 * 1024 + 1));
    let r = apply_personality_outbox(&mut s, &e.data).unwrap();
    assert!(
        matches!(&r, OutboxResult::Kept { reason, .. } if reason == "invalid"),
        "{r:?}"
    );
    assert!(file.exists());
}

// @spec STORE-OUT-002
#[test]
fn a_store_write_between_the_revision_read_and_the_apply_is_a_conflict_and_the_outbox_is_kept() {
    use cohost_store::outbox::apply_personality_outbox_between;
    let e = env();
    let mut s = e.open();
    s.write(
        &StoreChange {
            personality: Some(Some("old".into())),
            ..StoreChange::default()
        },
        &WriteOptions::default(),
    )
    .unwrap();
    let file = outbox_for(&e, "old", "new text");
    let r = apply_personality_outbox_between(&mut s, &e.data, |store| {
        store
            .set_key("logging.level", &json!("debug"), &WriteOptions::default())
            .unwrap();
    })
    .unwrap();
    assert!(
        matches!(&r, OutboxResult::Kept { reason, message } if reason == "conflict" && message.contains("settings store changed")),
        "{r:?}"
    );
    assert_eq!(
        s.personality().unwrap().as_deref(),
        Some("old"),
        "nothing written"
    );
    assert!(file.exists(), "the outbox is kept for the next try");
    let names: Vec<_> = fs::read_dir(file.parent().unwrap())
        .unwrap()
        .map(|f| f.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 1, "no claimed file left behind: {names:?}");
    assert!(
        matches!(
            apply_personality_outbox(&mut s, &e.data).unwrap(),
            OutboxResult::Applied { .. }
        ),
        "the next try applies it"
    );
}

// @spec STORE-OUT-002
#[test]
fn an_outbox_a_later_pass_writes_while_one_is_being_applied_survives_the_apply() {
    use cohost_store::outbox::apply_personality_outbox_between;
    let e = env();
    let mut s = e.open();
    s.write(
        &StoreChange {
            personality: Some(Some("base".into())),
            ..StoreChange::default()
        },
        &WriteOptions::default(),
    )
    .unwrap();
    outbox_for(&e, "base", "base\n## Learned\n- first\n");
    let data = e.data.clone();
    let r = apply_personality_outbox_between(&mut s, &e.data, |_| {
        outbox_for_data(&data, "base", "base\n## Learned\n- second\n");
    })
    .unwrap();
    assert!(matches!(r, OutboxResult::Applied { .. }), "{r:?}");
    assert_eq!(
        s.personality().unwrap().as_deref(),
        Some("base\n## Learned\n- first\n")
    );
    let newer = fs::read_to_string(outbox_path(&e.data)).unwrap();
    assert!(
        newer.contains("second"),
        "the newer outbox is still there: {newer}"
    );
}

fn outbox_for_data(data: &std::path::Path, read: &str, text: &str) {
    write_personality_outbox(read, text, data).unwrap();
}
