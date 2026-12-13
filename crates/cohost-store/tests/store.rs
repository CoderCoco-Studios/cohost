//! The store's settings writes, reads and checks (STORE-DB-005, -006, -010; STORE-SET-001 to -008; STORE-RCV-001, -002;
//! STORE-KEY-002 to -006): the contract the TypeScript store gave, now through the Rust crate.
use cohost_store::error::StoreIssue;
use cohost_store::store::{
    ExpectedRevision, Profile, Store, StoreChange, WriteOptions, WriteResult, check_store,
};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;

mod common;
use common::*;

fn issues(r: &WriteResult) -> Vec<StoreIssue> {
    match r {
        WriteResult::Invalid { issues } => issues.clone(),
        other => panic!("expected issues, got {other:?}"),
    }
}

fn paths(r: &WriteResult) -> Vec<String> {
    let mut p: Vec<String> = issues(r).into_iter().map(|i| i.path).collect();
    p.sort();
    p
}

// @spec STORE-DB-005, STORE-DB-006
#[test]
fn a_new_store_has_the_five_tables_and_a_revision_that_every_write_increments() {
    let e = env();
    let mut s = e.open();
    assert_eq!(s.revision().unwrap(), 0);
    for t in ["meta", "sections", "documents", "secrets", "keys"] {
        let n: i64 = raw(&e)
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = ?",
                [t],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "{t}");
    }
    assert!(s.store_id().unwrap().len() == 32);
    let r = s
        .write(
            &change_sections(json!({"logging": {"level": "debug"}})),
            &WriteOptions::default(),
        )
        .unwrap();
    assert_eq!(r, WriteResult::Committed { revision: 1 });
    let r = s
        .write(
            &StoreChange {
                personality: Some(Some("hi".into())),
                ..StoreChange::default()
            },
            &WriteOptions::default(),
        )
        .unwrap();
    assert_eq!(r, WriteResult::Committed { revision: 2 });
    assert_eq!(s.revision().unwrap(), 2);
}

// @spec STORE-DB-005, STORE-DB-010
#[test]
fn the_configuration_is_every_section_assembled_with_defaults_for_the_keys_a_row_does_not_hold() {
    let e = env();
    let mut s = e.open();
    s.write(
        &change_sections(
            json!({"logging": {"level": "debug"}, "brain.salience": {"cooldown_ms": 1234}}),
        ),
        &WriteOptions::default(),
    )
    .unwrap();
    assert_eq!(s.sections().unwrap().len(), BASE_ROWS + 2);
    let c = s.config().unwrap();
    assert_eq!(c["logging"]["level"], "debug");
    assert_eq!(c["brain"]["salience"]["cooldown_ms"], 1234);
    assert!(
        c["llm"].is_object(),
        "a section with no row still has its defaults"
    );
    // null values are dropped, so the default applies.
    s.write(
        &change_sections(json!({"logging": {"level": null}})),
        &WriteOptions::default(),
    )
    .unwrap();
    assert!(
        s.sections().unwrap().get("logging").is_none(),
        "an empty section is no row"
    );
}

// @spec STORE-SET-002
#[test]
fn a_write_that_fails_the_schema_applies_nothing_and_names_the_paths() {
    let e = env();
    let mut s = e.open();
    let r = s
        .write(
            &change_sections(
                json!({"logging": {"level": "loud"}, "bogus": {"x": 1}, "llm": {"model": "m", "embed_model": "e", "nope": 1}}),
            ),
            &WriteOptions::default(),
        )
        .unwrap();
    let p = paths(&r);
    assert!(p.contains(&"logging.level".to_string()), "{p:?}");
    assert!(p.contains(&"bogus".to_string()), "{p:?}");
    assert!(
        p.contains(&"llm.nope".to_string()),
        "unknown keys are refused: {p:?}"
    );
    assert_eq!(s.revision().unwrap(), 0);
    assert_eq!(s.sections().unwrap().len(), BASE_ROWS);
}

// @spec STORE-SET-003
#[test]
fn a_different_expected_revision_applies_nothing_and_returns_the_current_one() {
    let e = env();
    let mut s = e.open();
    s.write(
        &change_sections(json!({"logging": {"level": "debug"}})),
        &WriteOptions::default(),
    )
    .unwrap();
    let r = s
        .write(
            &change_sections(json!({"logging": {"level": "info"}})),
            &WriteOptions {
                expected_revision: Some(ExpectedRevision::Is(0)),
                ..WriteOptions::default()
            },
        )
        .unwrap();
    assert_eq!(r, WriteResult::Conflict { revision: 1 });
    assert_eq!(s.config().unwrap()["logging"]["level"], "debug");
    let r = s
        .write(
            &change_sections(json!({"logging": {"level": "info"}})),
            &WriteOptions {
                expected_revision: Some(ExpectedRevision::Is(1)),
                ..WriteOptions::default()
            },
        )
        .unwrap();
    assert_eq!(r, WriteResult::Committed { revision: 2 });
}

// @spec STORE-SET-002
#[test]
fn a_dry_run_validates_as_a_write_does_and_changes_nothing() {
    let e = env();
    let mut s = e.open();
    let ok = s
        .write(
            &change_sections(json!({"logging": {"level": "debug"}})),
            &WriteOptions {
                dry_run: true,
                ..WriteOptions::default()
            },
        )
        .unwrap();
    assert_eq!(ok, WriteResult::Committed { revision: 0 });
    assert_eq!(s.sections().unwrap().len(), BASE_ROWS);
    let bad = s
        .write(
            &change_sections(json!({"logging": {"level": "loud"}})),
            &WriteOptions {
                dry_run: true,
                ..WriteOptions::default()
            },
        )
        .unwrap();
    assert_eq!(paths(&bad), ["logging.level"]);
}

// @spec STORE-SET-005, STORE-SET-007
#[test]
fn credentials_are_trimmed_and_refused_when_empty_with_a_control_character_or_off_the_secret_paths()
{
    let e = env();
    let mut s = e.open();
    let secrets = |v: Value| StoreChange {
        secrets: v.as_object().map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string)))
                .collect()
        }),
        ..StoreChange::default()
    };
    let bad = s.write(&secrets(json!({"llm.claude.api_key": "   ", "chat.youtube.api_key": "a\u{7}b", "llm.model": "x", "tools.servers.nope.token": "SECRET-VALUE"})), &WriteOptions::default()).unwrap();
    assert_eq!(
        paths(&bad),
        [
            "chat.youtube.api_key",
            "llm.claude.api_key",
            "llm.model",
            "tools.servers.nope.token"
        ]
    );
    for i in issues(&bad) {
        assert!(!i.message.contains("SECRET-VALUE"), "{}", i.message);
    }
    assert_eq!(s.revision().unwrap(), 0);
    let ok = s
        .write(
            &secrets(json!({"llm.claude.api_key": "  sk-123  "})),
            &WriteOptions::default(),
        )
        .unwrap();
    assert_eq!(ok, WriteResult::Committed { revision: 1 });
    assert_eq!(
        s.secret("llm.claude.api_key").unwrap().as_deref(),
        Some("sk-123")
    );
    assert_eq!(s.secret_paths().unwrap(), ["llm.claude.api_key"]);
    // The value is encrypted at rest.
    let raw = fs::read(e.data.join("store/cohost.db")).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("sk-123"));
    // null clears.
    let cleared = StoreChange {
        secrets: Some([("llm.claude.api_key".to_string(), None)].into()),
        ..StoreChange::default()
    };
    s.write(&cleared, &WriteOptions::default()).unwrap();
    assert!(s.secret_paths().unwrap().is_empty());
}

// @spec STORE-SET-005, STORE-SET-006
#[test]
fn a_server_token_needs_its_server_and_leaves_with_it() {
    let e = env();
    let mut s = e.open();
    let tools = json!({"tools": {"servers": {"search": {"url": "https://search.example/mcp"}}}});
    let mut c = change_sections(tools);
    c.secrets = Some(
        [(
            "tools.servers.search.token".to_string(),
            Some("tok".to_string()),
        )]
        .into(),
    );
    assert_eq!(
        s.write(&c, &WriteOptions::default()).unwrap(),
        WriteResult::Committed { revision: 1 }
    );
    assert_eq!(
        s.secret("tools.servers.search.token").unwrap().as_deref(),
        Some("tok")
    );
    s.write(
        &change_sections(json!({"tools": {"servers": {}}})),
        &WriteOptions::default(),
    )
    .unwrap();
    assert!(
        s.secret("tools.servers.search.token").unwrap().is_none(),
        "the token left with its server"
    );
}

// @spec STORE-SET-002
#[test]
fn a_credential_in_a_section_document_is_refused_by_path_and_a_placeholder_is_never_substituted() {
    let e = env();
    let mut s = e.open();
    let r = s.write(&change_sections(json!({"llm": {"model": "m", "embed_model": "e", "claude": {"api_key": "sk-in-a-setting"}}})), &WriteOptions::default()).unwrap();
    assert_eq!(paths(&r), ["llm.claude.api_key"]);
    assert!(!issues(&r)[0].message.contains("sk-in-a-setting"));
    let r = s
        .write(
            &change_sections(json!({"logging": {"level": "${LEVEL}"}})),
            &WriteOptions::default(),
        )
        .unwrap();
    assert!(
        issues(&r)
            .iter()
            .any(|i| i.path == "logging.level" && i.message.contains("placeholder")),
        "{r:?}"
    );
}

// @spec STORE-RCV-002
#[test]
fn while_the_stored_settings_fail_the_schema_a_write_validates_only_the_keys_it_names() {
    let e = env();
    let mut s = e.open();
    // Plant two failing keys the way an older build could have left them.
    plant(&e, "logging", &json!({"level": "loud"}));
    plant(&e, "network", &json!({"bogus": 1}));
    assert_eq!(s.issues().unwrap().len(), 2);
    let r = s
        .write(
            &change_sections(json!({"logging": {"level": "debug"}})),
            &WriteOptions::default(),
        )
        .unwrap();
    assert!(
        matches!(r, WriteResult::Invalid { .. }),
        "a whole-configuration write still fails"
    );
    let r = s
        .write(
            &change_sections(json!({"logging": {"level": "debug"}})),
            &WriteOptions {
                only: Some(vec!["logging.level".into()]),
                ..WriteOptions::default()
            },
        )
        .unwrap();
    assert_eq!(r, WriteResult::Committed { revision: 1 });
    assert_eq!(s.issues().unwrap().len(), 1);
}

// @spec STORE-SET-001, STORE-RCV-002
#[test]
fn set_key_and_reset_key_go_through_the_one_write() {
    let e = env();
    let mut s = e.open();
    assert_eq!(
        s.set_key("logging.level", &json!("debug"), &WriteOptions::default())
            .unwrap(),
        WriteResult::Committed { revision: 1 }
    );
    assert_eq!(s.config().unwrap()["logging"]["level"], "debug");
    let r = s
        .set_key("llm.claude.api_key", &json!("x"), &WriteOptions::default())
        .unwrap();
    assert!(issues(&r)[0].message.contains("credential"));
    let r = s
        .set_key("nowhere.at.all", &json!(1), &WriteOptions::default())
        .unwrap();
    assert_eq!(paths(&r), ["nowhere.at.all"]);
    assert_eq!(
        s.reset_key("logging.level", &WriteOptions::default())
            .unwrap(),
        WriteResult::Committed { revision: 2 }
    );
    assert_eq!(s.sections().unwrap().len(), BASE_ROWS);
    s.set_key("logging.level", &json!("debug"), &WriteOptions::default())
        .unwrap();
    s.set_key(
        "brain.salience.cooldown_ms",
        &json!(1234),
        &WriteOptions::default(),
    )
    .unwrap();
    assert_eq!(s.sections().unwrap().len(), BASE_ROWS + 2);
    assert!(matches!(
        s.reset_keys(
            &["logging.level".into(), "brain.salience.cooldown_ms".into()],
            &WriteOptions::default()
        )
        .unwrap(),
        WriteResult::Committed { .. }
    ));
    assert_eq!(s.sections().unwrap().len(), BASE_ROWS);
}

// @spec STORE-SET-002
#[test]
fn the_personality_and_the_emotion_map_are_validated_and_removable() {
    let e = env();
    let mut s = e.open();
    let big = "x".repeat(64 * 1024 + 1);
    let r = s
        .write(
            &StoreChange {
                personality: Some(Some(big)),
                ..StoreChange::default()
            },
            &WriteOptions::default(),
        )
        .unwrap();
    assert_eq!(paths(&r), ["personality"]);
    s.write(
        &StoreChange {
            personality: Some(Some("Be kind.".into())),
            ..StoreChange::default()
        },
        &WriteOptions::default(),
    )
    .unwrap();
    assert_eq!(s.personality().unwrap().as_deref(), Some("Be kind."));
    let r = s
        .write(
            &StoreChange {
                expressions: Some(Some(json!("nonsense"))),
                ..StoreChange::default()
            },
            &WriteOptions::default(),
        )
        .unwrap();
    assert!(
        issues(&r).iter().all(|i| i.path.starts_with("expressions")),
        "{r:?}"
    );
    s.write(
        &StoreChange {
            personality: Some(None),
            ..StoreChange::default()
        },
        &WriteOptions::default(),
    )
    .unwrap();
    assert!(s.personality().unwrap().is_none());
}

// @spec STORE-DB-005
#[test]
fn replace_sections_and_replace_secrets_remove_what_the_change_does_not_name() {
    let e = env();
    let mut s = e.open();
    s.write(
        &change_sections(json!({"logging": {"level": "debug"}})),
        &WriteOptions::default(),
    )
    .unwrap();
    let mut c = change_sections(json!({
        "cohost": {"name": "Coco", "streamer": "Sam"}, "llm": {"model": "m", "embed_model": "e"},
        "vision": {"obs": {}}, "avatar": {"vtube_studio": {}, "vmc": {}},
    }));
    c.replace_sections = true;
    s.write(&c, &WriteOptions::default()).unwrap();
    assert!(
        s.sections().unwrap().get("logging").is_none(),
        "a section the replacing change does not name is removed"
    );
    assert_eq!(s.sections().unwrap().len(), BASE_ROWS);
}

// @spec STORE-SET-008
#[test]
fn the_stack_read_gives_the_configuration_and_the_secret_paths_never_a_value() {
    let e = env();
    let mut s = e.open();
    let mut c = change_sections(json!({"logging": {"level": "debug"}}));
    c.secrets = Some(
        [(
            "llm.claude.api_key".to_string(),
            Some("sk-hidden".to_string()),
        )]
        .into(),
    );
    s.write(&c, &WriteOptions::default()).unwrap();
    let r = s.stack_read().unwrap();
    assert_eq!(r.config["logging"]["level"], "debug");
    assert_eq!(r.credentials, ["llm.claude.api_key"]);
    assert!(!json!(r.config).to_string().contains("sk-hidden"));
}

// @spec STORE-KEY-002, STORE-KEY-010
#[test]
fn a_new_store_creates_the_master_key_0600_and_flags_it_unconfirmed() {
    let e = env();
    let s = e.open();
    assert_eq!(
        fs::metadata(&e.key).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let made = read_key_file(&e.key).unwrap().unwrap();
    assert_eq!(parse_key(&s.recovery_key().unwrap()), Some(made));
    assert!(
        s.recovery_key_unconfirmed().unwrap(),
        "the flag is set whatever started the program"
    );
    assert_eq!(
        fs::read_dir(e.key.parent().unwrap()).unwrap().count(),
        1,
        "the temporary file is removed"
    );
    drop(s);
    // A second open finds the key: it makes none and the flag stands until the caller confirms.
    let mut s = e.open();
    assert_eq!(read_key_file(&e.key).unwrap(), Some(made));
    s.confirm_recovery_key().unwrap();
    drop(s);
    assert!(!e.open().recovery_key_unconfirmed().unwrap());
}

/// The store writes a key it makes to the key file alone (STORE-KEY-002, -007, -009): a child process, this test started again
/// with both standard streams captured, creates a store and its key, rotates the key and resets the credentials, and neither
/// stream holds a key.
// @spec STORE-KEY-002, STORE-KEY-007, STORE-KEY-009
#[test]
fn creating_rotating_and_resetting_write_no_key_to_a_standard_stream() {
    const DIR: &str = "COHOST_TEST_KEY_STREAMS_DIR";
    if let Some(dir) = std::env::var_os(DIR) {
        let dir = std::path::PathBuf::from(dir);
        let mut o = cohost_store::store::StoreOptions::new(&dir.join("data"));
        o.key_file = Some(dir.join("keys").join("master.key"));
        o.seed = false;
        let mut s = Store::open(&o).unwrap();
        s.rotate_key().unwrap();
        s.reset_credentials().unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "creating_rotating_and_resetting_write_no_key_to_a_standard_stream",
            "--nocapture",
        ])
        .env(DIR, dir.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let key_dir = dir.path().join("keys");
    let mut keys = 0;
    for f in fs::read_dir(&key_dir).unwrap() {
        let text = fs::read_to_string(f.unwrap().path()).unwrap();
        let body = text
            .trim()
            .strip_prefix("cohost-key-1:")
            .unwrap()
            .to_string();
        keys += 1;
        for stream in [&out.stdout, &out.stderr] {
            assert!(!String::from_utf8_lossy(stream).contains(&body));
        }
    }
    assert_eq!(keys, 3, "the first key, the rotated one and the reset's");
    for stream in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("cohost-key-1:"));
    }
}

// @spec STORE-KEY-003
#[test]
fn a_missing_key_with_credentials_is_refused_naming_the_files_the_count_the_kept_keys_and_the_recovery_screen()
 {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    drop(s);
    let key_text = fs::read_to_string(&e.key).unwrap();
    fs::remove_file(&e.key).unwrap();
    let refused = |e: &Env| {
        let err = Store::open(&e.opts()).err().unwrap();
        assert_eq!(err.kind, "key-missing");
        assert!(!e.key.exists(), "no key is created");
        err.message
    };
    let m = refused(&e);
    for part in [
        e.key.display().to_string(),
        e.data.join("store/cohost.db").display().to_string(),
        "1 stored credential ".to_string(),
        "No kept key file (master.key.rotated-…, .replaced-…, .discarded-…) is beside it".to_string(),
        "The app's recovery screen restores the key from the recovery key, which is a key file's text, or resets the credentials".to_string(),
    ] {
        assert!(m.contains(&part), "{part}: {m}");
    }
    assert!(
        !m.contains("mise") && !m.contains("config:"),
        "no command: {m}"
    );
    // A kept key file beside the key file is listed by its path.
    let kept = e.key.with_file_name("master.key.rotated-20250101T000000Z");
    fs::write(&kept, "x").unwrap();
    let m = refused(&e);
    assert!(m.contains(&kept.display().to_string()), "{m}");
    assert!(!m.contains("No kept key file"), "{m}");
    // A restore creates no key either: the backup's key is neither the key file's nor a kept one's.
    let backup = e.data.join("elsewhere.db");
    fs::copy(e.data.join("store/cohost.db"), &backup).unwrap();
    assert!(restore_backup(&backup, &e.opts()).is_err());
    assert!(!e.key.exists(), "a restore creates no key");
    // With the key the backup was made under kept beside it, the restore installs that key and makes none.
    fs::write(&kept, &key_text).unwrap();
    fs::set_permissions(&kept, fs::Permissions::from_mode(0o600)).unwrap();
    restore_backup(&backup, &e.opts()).unwrap();
    assert_eq!(fs::read_to_string(&e.key).unwrap(), key_text);
}

// @spec STORE-KEY-004
#[test]
fn a_missing_key_with_credentials_is_refused_and_never_replaced() {
    let e = env();
    let mut s = e.open();
    let c = StoreChange {
        secrets: Some([("llm.claude.api_key".to_string(), Some("sk".to_string()))].into()),
        ..StoreChange::default()
    };
    s.write(&c, &WriteOptions::default()).unwrap();
    drop(s);
    fs::remove_file(&e.key).unwrap();
    let err = Store::open(&e.opts()).err().unwrap();
    assert_eq!(err.kind, "key-missing");
    assert!(!e.key.exists(), "no new key was made");
    assert!(
        err.message.contains("1 stored credential"),
        "{}",
        err.message
    );
}

// @spec STORE-KEY-004
#[test]
fn a_wrong_key_is_refused_by_its_id() {
    let e = env();
    let mut s = e.open();
    let c = StoreChange {
        secrets: Some([("llm.claude.api_key".to_string(), Some("sk".to_string()))].into()),
        ..StoreChange::default()
    };
    s.write(&c, &WriteOptions::default()).unwrap();
    drop(s);
    fs::remove_file(&e.key).unwrap();
    let (k, _) = cohost_store::keys::create_key_file(&e.key).unwrap();
    let err = Store::open(&e.opts()).err().unwrap();
    assert_eq!(err.kind, "key-wrong", "{k:?}");
    // Opened with the key optional, the store reports the problem on use.
    let mut o = e.opts();
    o.key_optional = true;
    let s = Store::open(&o).unwrap();
    assert_eq!(s.key_problem().unwrap().kind, "key-wrong");
    assert_eq!(
        s.secret("llm.claude.api_key").err().unwrap().kind,
        "key-wrong"
    );
}

// @spec STORE-KEY-006
#[test]
fn a_row_that_does_not_decrypt_is_damage_and_a_row_moved_to_another_path_does_not_open() {
    let e = env();
    let mut s = e.open();
    let c = StoreChange {
        secrets: Some([("llm.claude.api_key".to_string(), Some("sk".to_string()))].into()),
        ..StoreChange::default()
    };
    s.write(&c, &WriteOptions::default()).unwrap();
    s.verify_rows().unwrap();
    raw(&e)
        .execute("UPDATE secrets SET path = 'llm.openai.api_key'", [])
        .unwrap();
    assert_eq!(s.verify_rows().err().unwrap().kind, "damaged");
}

// @spec STORE-DB-004
#[test]
fn a_file_that_is_not_a_database_and_a_store_missing_a_table_are_damaged_and_a_newer_store_is_refused()
 {
    let e = env();
    drop(e.open());
    let file = e.data.join("store/cohost.db");
    {
        let c = rusqlite::Connection::open(&file).unwrap();
        c.execute_batch("DROP TABLE documents").unwrap();
    }
    let err = Store::open(&e.opts()).err().unwrap();
    assert_eq!(err.kind, "damaged");
    assert!(err.message.contains("documents"), "{}", err.message);

    let e2 = env();
    drop(e2.open());
    {
        let c = rusqlite::Connection::open(e2.data.join("store/cohost.db")).unwrap();
        c.execute_batch("UPDATE meta SET value = '99' WHERE key = 'schema_version'")
            .unwrap();
    }
    let err = Store::open(&e2.opts()).err().unwrap();
    assert_eq!(err.kind, "newer");
    assert!(err.message.contains("update cohost"));

    let e3 = env();
    fs::create_dir_all(e3.data.join("store")).unwrap();
    fs::write(
        e3.data.join("store/cohost.db"),
        b"this is not a database at all, just text, long enough to be a header",
    )
    .unwrap();
    assert_eq!(Store::open(&e3.opts()).err().unwrap().kind, "damaged");
}

// @spec STORE-RCV-001
#[test]
fn check_store_reports_one_cause_in_order_and_nothing_for_a_store_that_does_not_exist() {
    let e = env();
    assert!(
        check_store(&e.opts()).unwrap().is_empty(),
        "a store that does not exist has no problem"
    );
    let mut s = e.open();
    let c = StoreChange {
        secrets: Some([("llm.claude.api_key".to_string(), Some("sk".to_string()))].into()),
        ..StoreChange::default()
    };
    s.write(&c, &WriteOptions::default()).unwrap();
    assert!(check_store(&e.opts()).unwrap().is_empty());
    // invalid settings
    plant(&e, "logging", &json!({"level": "loud"}));
    let p = check_store(&e.opts()).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(
        (p[0].cause.as_str(), p[0].path.as_deref()),
        ("settings", Some("logging.level"))
    );
    // a missing key outranks them
    drop(s);
    fs::remove_file(&e.key).unwrap();
    let p = check_store(&e.opts()).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].cause, "key");
    // damaged outranks the key
    {
        let c = rusqlite::Connection::open(e.data.join("store/cohost.db")).unwrap();
        c.execute_batch("DROP TABLE keys").unwrap();
    }
    assert_eq!(check_store(&e.opts()).unwrap()[0].cause, "damaged");
}

// @spec STORE-DB-003
#[test]
fn the_dashboard_profile_waits_250_ms_and_every_other_5000_ms() {
    let e = env();
    let mut o = e.opts();
    o.profile = Profile::Dashboard;
    assert_eq!(Store::open(&o).unwrap().busy_timeout_ms(), 250);
    assert_eq!(e.open().busy_timeout_ms(), 5000);
}

// @spec STORE-SET-004
#[test]
fn a_write_blocked_by_another_writer_fails_naming_the_store_and_applies_nothing() {
    let e = env();
    let mut o = e.opts();
    o.profile = Profile::Dashboard;
    let mut s = Store::open(&o).unwrap();
    let revision = s.revision().unwrap();
    let other = rusqlite::Connection::open(e.data.join("store/cohost.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let err = s
        .write(
            &change_sections(json!({"logging": {"level": "debug"}})),
            &WriteOptions::default(),
        )
        .err()
        .unwrap();
    assert_eq!(err.kind, "busy");
    assert!(
        err.message.contains("another program is writing"),
        "{}",
        err.message
    );
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(s.revision().unwrap(), revision);
}

// ---------------------------------------------------------------------------------------------- recovery and backups

use cohost_store::keys::{format_key, key_id, parse_key, read_key_file};
use cohost_store::store::{list_backups, restore_backup};

fn with_secret(path: &str, value: &str) -> StoreChange {
    StoreChange {
        secrets: Some([(path.to_string(), Some(value.to_string()))].into()),
        ..StoreChange::default()
    }
}

fn kept(e: &Env, label: &str) -> Vec<std::path::PathBuf> {
    let name = format!("master.key.{label}-");
    fs::read_dir(e.key.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|f| f.file_name().to_string_lossy().starts_with(&name))
        .map(|f| f.path())
        .collect()
}

// @spec STORE-DB-008
#[test]
fn a_backup_is_a_private_file_named_for_its_time_and_only_the_ten_newest_are_kept() {
    let e = env();
    let s = e.open();
    let dir = e.data.join("store/backups");
    fs::create_dir_all(&dir).unwrap();
    for month in 1..=12 {
        fs::write(
            dir.join(format!("cohost-2020{month:02}01T000000Z.db")),
            b"x",
        )
        .unwrap();
    }
    let file = s.backup(None).unwrap();
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let names: Vec<String> = list_backups(&e.data).into_iter().map(|b| b.name).collect();
    assert_eq!(names.len(), 10, "{names:?}");
    assert_eq!(
        names[0],
        file.file_name().unwrap().to_string_lossy(),
        "newest first"
    );
    // The copy is a working store.
    let c = rusqlite::Connection::open(&file).unwrap();
    let n: i64 = c
        .query_row("SELECT count(*) FROM sections", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n as usize, BASE_ROWS);
}

// @spec STORE-DB-008
#[test]
fn two_backups_in_one_second_do_not_overwrite_each_other() {
    let e = env();
    let s = e.open();
    let a = s.backup(None).unwrap();
    let b = s.backup(None).unwrap();
    assert_ne!(a, b);
    assert!(a.exists() && b.exists());
}

// @spec STORE-KEY-007
#[test]
fn rotating_the_master_key_reencrypts_every_row_and_keeps_the_old_key_file() {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    let before = read_key_file(&e.key).unwrap().unwrap();
    s.confirm_recovery_key().unwrap();
    let revision = s.revision().unwrap();
    s.rotate_key().unwrap();
    let after = read_key_file(&e.key).unwrap().unwrap();
    assert_ne!(before, after);
    assert_eq!(parse_key(&s.recovery_key().unwrap()), Some(after));
    assert!(
        s.recovery_key_unconfirmed().unwrap(),
        "the new key is unconfirmed, in the rotation's own transaction"
    );
    assert_eq!(s.revision().unwrap(), revision + 1);
    assert_eq!(
        s.secret("llm.claude.api_key").unwrap().as_deref(),
        Some("sk-1")
    );
    let old = kept(&e, "rotated");
    assert_eq!(old.len(), 1);
    assert_eq!(
        fs::metadata(&old[0]).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(read_key_file(&old[0]).unwrap(), Some(before));
    drop(s);
    assert_eq!(
        e.open().secret("llm.claude.api_key").unwrap().as_deref(),
        Some("sk-1")
    );
}

// @spec STORE-KEY-008
#[test]
fn a_recovery_key_restores_a_missing_key_file_and_a_wrong_or_malformed_one_is_refused() {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    let recovery = s.recovery_key().unwrap();
    drop(s);
    fs::remove_file(&e.key).unwrap();
    let mut o = e.opts();
    o.key_optional = true;
    let mut s = Store::open(&o).unwrap();
    assert_eq!(s.restore_key("not a key").err().unwrap().kind, "usage");
    let other = format_key(&[7u8; 32]);
    assert_eq!(s.restore_key(&other).err().unwrap().kind, "key-wrong");
    s.restore_key(&recovery).unwrap();
    assert!(s.key_problem().is_none());
    assert_eq!(
        s.secret("llm.claude.api_key").unwrap().as_deref(),
        Some("sk-1")
    );
    assert_eq!(
        fs::metadata(&e.key).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

// @spec STORE-KEY-009
#[test]
fn discarding_the_credentials_backs_up_deletes_every_secret_and_key_and_makes_a_new_key() {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    s.set_token(cohost_store::token::NewToken::Given(
        "a control token that is long enough to be accepted",
    ))
    .unwrap();
    s.state_key("memory").unwrap();
    s.confirm_recovery_key().unwrap();
    let verifier = s.verifier_text().unwrap();
    let session = s.session_key().unwrap().unwrap();
    let old = read_key_file(&e.key).unwrap().unwrap();
    s.reset_credentials().unwrap();
    assert!(s.secret_paths().unwrap().is_empty());
    let names: Vec<String> = raw(&e)
        .prepare("SELECT name FROM keys")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        names,
        ["session"],
        "every generated key went, and a new session key was made"
    );
    assert_ne!(s.session_key().unwrap().unwrap(), session);
    assert!(
        s.ears_listener_key().unwrap().is_none(),
        "ears has no listener key"
    );
    assert_eq!(s.verifier_text().unwrap(), verifier, "the verifier stays");
    assert!(
        s.recovery_key_unconfirmed().unwrap(),
        "the new key is unconfirmed"
    );
    let new = read_key_file(&e.key).unwrap().unwrap();
    assert_ne!(old, new);
    assert_eq!(kept(&e, "discarded").len(), 1);
    assert_eq!(list_backups(&e.data).len(), 1, "a backup was taken first");
    // The store opens under the new key, and the settings stayed.
    drop(s);
    let s = e.open();
    assert_eq!(s.config().unwrap()["cohost"]["name"], "Coco");
    assert_eq!(key_id(&new).len(), 16);
}

// @spec STORE-KEY-010
#[test]
fn the_unconfirmed_flag_is_reported_until_the_caller_confirms_and_each_new_key_sets_it_again() {
    let e = env();
    let s = e.open();
    assert!(s.recovery_key_unconfirmed().unwrap(), "a first key");
    drop(s);
    let mut s = e.open();
    assert!(
        s.recovery_key_unconfirmed().unwrap(),
        "reported at every open"
    );
    let revision = s.revision().unwrap();
    s.confirm_recovery_key().unwrap();
    assert!(!s.recovery_key_unconfirmed().unwrap());
    assert_eq!(
        s.revision().unwrap(),
        revision + 1,
        "a program that has the store open sees the change"
    );
    s.confirm_recovery_key().unwrap();
    assert_eq!(
        s.revision().unwrap(),
        revision + 1,
        "confirming a confirmed key changes nothing"
    );
    s.rotate_key().unwrap();
    assert!(s.recovery_key_unconfirmed().unwrap(), "a rotated key");
    s.confirm_recovery_key().unwrap();
    s.reset_credentials().unwrap();
    assert!(s.recovery_key_unconfirmed().unwrap(), "a reset's key");
    s.confirm_recovery_key().unwrap();
    drop(s);
    assert!(!e.open().recovery_key_unconfirmed().unwrap());
}

// @spec STORE-KEY-007
#[test]
fn a_rotation_whose_transaction_fails_leaves_the_key_file_and_no_temporary_file() {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    s.confirm_recovery_key().unwrap();
    let before = fs::read(&e.key).unwrap();
    // A row no key opens makes the re-encryption fail inside the transaction.
    raw(&e)
        .execute("UPDATE secrets SET ciphertext = x'00'", [])
        .unwrap();
    assert!(s.rotate_key().is_err());
    assert_eq!(
        fs::read(&e.key).unwrap(),
        before,
        "the key file is unchanged"
    );
    assert_eq!(
        fs::read_dir(e.key.parent().unwrap()).unwrap().count(),
        1,
        "the temporary file is removed and no key file was kept"
    );
    assert!(
        !s.recovery_key_unconfirmed().unwrap(),
        "the flag rolled back with the rest"
    );
}

// @spec STORE-KEY-007
#[test]
fn a_rotation_that_cannot_move_the_key_files_after_its_commit_names_the_file_that_holds_the_new_key()
 {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    // The key file goes once the transaction has committed, so it cannot be kept as `rotated` and the new key is not moved.
    let key = e.key.clone();
    let err = s
        .rotate_key_between(|| fs::remove_file(&key).unwrap())
        .unwrap_err();
    assert_eq!(err.kind, "key-missing");
    let left: Vec<_> = fs::read_dir(e.key.parent().unwrap())
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(
        err.message.contains(&left[0].display().to_string()),
        "{}",
        err.message
    );
    let new = read_key_file(&left[0]).unwrap().unwrap();
    assert!(
        !err.message.contains(&format_key(&new)[13..]),
        "never the key"
    );
    let recorded: String = raw(&e)
        .query_row("SELECT value FROM meta WHERE key = 'key_id'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        recorded,
        key_id(&new),
        "the store is under the key that file holds"
    );
    // Moved to the key file's name, as the message says, it opens the store.
    drop(s);
    fs::rename(&left[0], &e.key).unwrap();
    assert_eq!(
        e.open().secret("llm.claude.api_key").unwrap().as_deref(),
        Some("sk-1")
    );
}

// @spec STORE-DB-012
#[test]
fn the_backups_are_listed_newest_first_from_the_directory_alone_whether_or_not_the_store_can_be_used()
 {
    let e = env();
    assert!(list_backups(&e.data).is_empty(), "no directory, no backup");
    let dir = e.data.join("store/backups");
    fs::create_dir_all(&dir).unwrap();
    for name in [
        "cohost-20250102T030405Z.db",
        "cohost-20260708T091011Z.db",
        "cohost-20240101T000000Z.db",
        // Not a backup's name: none of these is listed.
        "cohost-20250102T030405Z.db-journal",
        "cohost-2025010T030405Z.db",
        "cohost-20250102t030405z.db",
        "other-20250102T030405Z.db",
        "cohost.db",
        "notes.txt",
    ] {
        fs::write(dir.join(name), b"not a database").unwrap();
    }
    fs::create_dir(dir.join("cohost-20270101T000000Z.db")).unwrap();
    let listed = list_backups(&e.data);
    let expected = [
        ("cohost-20260708T091011Z.db", "2026-07-08T09:10:11Z"),
        ("cohost-20250102T030405Z.db", "2025-01-02T03:04:05Z"),
        ("cohost-20240101T000000Z.db", "2024-01-01T00:00:00Z"),
    ];
    assert_eq!(
        listed
            .iter()
            .map(|b| (b.name.as_str(), b.time.as_str()))
            .collect::<Vec<_>>(),
        expected
    );
    // Neither the database nor the key file exists, and listing made neither: it read the directory alone.
    assert!(!e.data.join("store/cohost.db").exists());
    assert!(!e.key.exists());
    // The same list beside a store that cannot be used: a damaged database, no key file.
    fs::write(e.data.join("store/cohost.db"), b"this is not a database").unwrap();
    let before = tree(&e.data);
    assert_eq!(list_backups(&e.data), listed);
    assert_eq!(tree(&e.data), before, "listing changes no file");
    assert!(!e.key.exists());
}

// @spec STORE-TASK-005, STORE-DB-011
#[test]
fn a_restore_replaces_every_table_and_sets_the_revision_to_the_live_one_plus_one() {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    let backup = s.backup(None).unwrap();
    s.write(
        &change_sections(json!({"logging": {"level": "debug"}})),
        &WriteOptions::default(),
    )
    .unwrap();
    s.write(
        &with_secret("llm.claude.api_key", "sk-2"),
        &WriteOptions::default(),
    )
    .unwrap();
    let live = s.revision().unwrap();
    drop(s);
    let revision = restore_backup(&backup, &e.opts()).unwrap();
    assert_eq!(revision, live + 1);
    let s = e.open();
    assert_eq!(s.revision().unwrap(), live + 1);
    assert!(s.sections().unwrap().get("logging").is_none());
    assert_eq!(
        s.secret("llm.claude.api_key").unwrap().as_deref(),
        Some("sk-1")
    );
    assert!(
        list_backups(&e.data).len() >= 2,
        "the live store was backed up first"
    );
}

// @spec STORE-TASK-005
#[test]
fn a_backup_made_under_a_rotated_key_installs_the_kept_key_file() {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    let backup = s.backup(None).unwrap();
    s.rotate_key().unwrap();
    drop(s);
    restore_backup(&backup, &e.opts()).unwrap();
    let s = e.open();
    assert_eq!(
        s.secret("llm.claude.api_key").unwrap().as_deref(),
        Some("sk-1")
    );
    assert_eq!(
        kept(&e, "replaced").len(),
        1,
        "the key file in place was kept"
    );
}

// @spec STORE-TASK-005
#[test]
fn a_backup_no_kept_key_matches_is_refused_before_anything_changes() {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    let backup = s.backup(None).unwrap();
    drop(s);
    fs::remove_file(&e.key).unwrap();
    cohost_store::keys::create_key_file(&e.key).unwrap();
    let err = restore_backup(&backup, &e.opts()).err().unwrap();
    assert_eq!(err.kind, "key-wrong");
    assert!(
        err.message.contains("nothing was changed"),
        "{}",
        err.message
    );
}

// @spec STORE-TASK-005
#[test]
fn a_file_that_is_not_a_backup_is_refused() {
    let e = env();
    drop(e.open());
    let junk = e.data.join("junk.db");
    fs::write(
        &junk,
        b"nothing like a database, but long enough to be read as a header",
    )
    .unwrap();
    let err = restore_backup(&junk, &e.opts()).err().unwrap();
    assert_eq!(err.kind, "usage");
    let missing = e.data.join("missing.db");
    assert_eq!(
        restore_backup(&missing, &e.opts()).err().unwrap().kind,
        "usage"
    );
}

// @spec STORE-TASK-006
#[test]
fn a_damaged_live_store_is_moved_aside_and_the_backup_becomes_the_store() {
    let e = env();
    let s = e.open();
    let backup = s.backup(None).unwrap();
    drop(s);
    fs::write(
        e.data.join("store/cohost.db"),
        b"damaged damaged damaged damaged damaged damaged damaged",
    )
    .unwrap();
    restore_backup(&backup, &e.opts()).unwrap();
    let s = e.open();
    assert_eq!(s.config().unwrap()["cohost"]["name"], "Coco");
    let aside: Vec<_> = fs::read_dir(e.data.join("store"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|f| f.file_name().to_string_lossy().contains(".damaged-"))
        .collect();
    assert_eq!(aside.len(), 1);
}

// ---------------------------------------------------------------------------------------------- review regressions

// @spec STORE-TOK-003
#[test]
fn a_verifier_asking_for_more_than_64_mib_is_refused_without_computing() {
    use cohost_store::token::{BearerChecker, BearerResult};
    let hostile = r#"{"alg":"scrypt","N":1099511627776,"r":8,"p":1,"maxmem":67108864,"salt":"MDEyMzQ1Njc4OWFiY2RlZg","hash":"AAAA"}"#;
    let checker = BearerChecker::new();
    assert_eq!(
        checker.check(Some(hostile), "a value that is long enough to be a token"),
        BearerResult::Bad
    );
    assert_eq!(checker.computed(), 0);
}

// @spec STORE-SET-007
#[test]
fn a_change_and_a_message_print_credential_paths_and_never_values() {
    let c = with_secret("llm.claude.api_key", "sk-VERY-SECRET");
    let shown = format!("{c:?}");
    assert!(
        shown.contains("llm.claude.api_key") && !shown.contains("sk-VERY-SECRET"),
        "{shown}"
    );
}

// @spec STORE-DB-011
#[test]
fn after_a_restore_from_another_store_the_handle_uses_the_restored_store_id() {
    let a = env();
    let mut sa = a.open();
    sa.write(
        &with_secret("llm.claude.api_key", "sk-1"),
        &WriteOptions::default(),
    )
    .unwrap();
    let backup = sa.backup(None).unwrap();
    let b = env();
    let mut sb = b.open();
    let key_b = fs::read(&b.key).unwrap();
    // The other store's key file, so its rows open.
    fs::write(&b.key, fs::read(&a.key).unwrap()).unwrap();
    sb.replace_from(&backup).unwrap();
    assert_eq!(sb.store_id().unwrap(), sa.store_id().unwrap());
    drop(key_b);
}

// @spec STORE-RCV-001
#[test]
fn check_store_creates_no_key_and_changes_nothing() {
    let e = env();
    drop(e.open());
    fs::remove_file(&e.key).unwrap();
    let before = raw(&e)
        .query_row("SELECT value FROM meta WHERE key = 'revision'", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap();
    assert!(
        check_store(&e.opts()).unwrap().is_empty(),
        "a store with no credential opens under a new key, so the missing key file stops nothing"
    );
    assert!(!e.key.exists(), "a diagnostic never makes a key");
    let after = raw(&e)
        .query_row("SELECT value FROM meta WHERE key = 'revision'", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap();
    assert_eq!(before, after);
}

// @spec STORE-KEY-004
#[test]
fn a_store_whose_last_credential_was_cleared_opens_under_a_new_key() {
    let e = env();
    let mut s = e.open();
    s.write(
        &with_secret("llm.claude.api_key", "sk"),
        &WriteOptions::default(),
    )
    .unwrap();
    let clear = StoreChange {
        secrets: Some([("llm.claude.api_key".to_string(), None)].into()),
        ..StoreChange::default()
    };
    s.write(&clear, &WriteOptions::default()).unwrap();
    drop(s);
    fs::remove_file(&e.key).unwrap();
    let s = e.open();
    assert!(s.key_problem().is_none());
    assert!(e.key.exists());
}

// @spec STORE-DB-008
#[test]
fn a_failed_backup_leaves_no_file_that_counts_as_the_days_backup() {
    let e = env();
    let s = e.open();
    let dir = e.data.join("store/backups");
    fs::create_dir_all(&dir).unwrap();
    let first = s.backup(None).unwrap();
    // A name already taken is never written into: the next free second is used.
    let second = s.backup(None).unwrap();
    assert_ne!(first, second);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
}

// @spec STORE-SET-003
#[test]
fn an_expected_revision_the_store_cannot_hold_is_a_conflict_and_an_absent_one_is_unconditional() {
    use cohost_store::json_api::write_options_from_json;
    let e = env();
    let mut s = e.open();
    let change = change_sections(json!({"logging": {"level": "debug"}}));
    for given in [
        "1e20", "1.5", "null", "-1", "\"0\"", "\"NaN\"", "true", "[0]",
    ] {
        let opts = write_options_from_json(&format!(r#"{{"expectedRevision":{given}}}"#)).unwrap();
        assert_eq!(
            s.write(&change, &opts).unwrap(),
            WriteResult::Conflict { revision: 0 },
            "expectedRevision {given}"
        );
    }
    assert_eq!(s.config().unwrap()["logging"]["level"], "info");
    let exact = write_options_from_json(r#"{"expectedRevision":0}"#).unwrap();
    assert_eq!(
        s.write(&change, &exact).unwrap(),
        WriteResult::Committed { revision: 1 }
    );
    let absent = write_options_from_json("{}").unwrap();
    assert_eq!(
        s.write(&change, &absent).unwrap(),
        WriteResult::Committed { revision: 2 }
    );
}

// @spec STORE-DB-004, STORE-RCV-001
#[test]
fn a_store_file_sqlite_cannot_open_is_a_damaged_store_naming_the_file() {
    let e = env();
    let file = e.data.join("store/cohost.db");
    fs::create_dir_all(&file).unwrap();
    let err = Store::open(&e.opts()).err().unwrap();
    assert_eq!(err.kind, "damaged", "{}", err.message);
    assert!(
        err.message.contains(&file.display().to_string()),
        "{}",
        err.message
    );
    let p = check_store(&e.opts()).unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].cause, "damaged");
    assert!(
        p[0].message.contains(&file.display().to_string()),
        "{}",
        p[0].message
    );
    // A restore moves it aside like any damaged store (STORE-TASK-006).
    let other = env();
    let backup = other.open().backup(None).unwrap();
    fs::copy(&other.key, &e.key).unwrap();
    restore_backup(&backup, &e.opts()).unwrap();
    assert!(file.is_file());
}

// @spec STORE-DB-004
#[test]
fn a_store_another_program_holds_locked_is_busy_at_open_and_not_damaged() {
    let e = env();
    drop(e.open());
    let holder = raw(&e);
    holder
        .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
        .unwrap();
    let mut o = e.opts();
    o.profile = Profile::Dashboard;
    let err = Store::open(&o).err().unwrap();
    assert_ne!(err.kind, "damaged", "{}", err.message);
    assert!(
        check_store(&o).is_err(),
        "busy is not a problem of the store"
    );
}

// @spec STORE-TASK-005
#[test]
fn a_refused_backup_is_named_by_the_file_the_owner_gave() {
    let e = env();
    let backup = e.open().backup(None).unwrap();
    let given = e.data.join("given.db");
    fs::copy(&backup, &given).unwrap();
    rusqlite::Connection::open(&given)
        .unwrap()
        .execute_batch("DELETE FROM meta WHERE key = 'store_id'")
        .unwrap();
    let err = restore_backup(&given, &e.opts()).err().unwrap();
    assert_eq!(err.kind, "usage");
    assert!(
        err.message.contains(&given.display().to_string()) && !err.message.contains(".restore-"),
        "{}",
        err.message
    );
    assert!(err.message.contains("meta.store_id is missing"));

    // A copy whose pages fail the integrity check is named the same way.
    let torn = e.data.join("torn.db");
    fs::copy(&backup, &torn).unwrap();
    {
        let c = rusqlite::Connection::open(&torn).unwrap();
        c.execute_batch("PRAGMA writable_schema = ON; UPDATE sqlite_master SET rootpage = 999 WHERE name = 'sections'; PRAGMA writable_schema = OFF;")
            .unwrap();
    }
    let err = restore_backup(&torn, &e.opts()).err().unwrap();
    assert_eq!(err.kind, "usage");
    assert!(
        err.message.contains(&torn.display().to_string()) && !err.message.contains(".restore-"),
        "{}",
        err.message
    );
}

fn seed_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config")
}

// @spec STORE-DB-009
#[test]
fn a_first_open_that_fails_on_the_key_leaves_no_store_so_the_next_open_seeds_it() {
    let e = env();
    let key_dir = e.key.parent().unwrap().to_path_buf();
    fs::set_permissions(&key_dir, fs::Permissions::from_mode(0o770)).unwrap();
    let opts = || {
        let mut o = e.opts();
        o.seed = true;
        o.seed_dir = Some(seed_dir());
        o
    };
    let err = Store::open(&opts()).err().unwrap();
    assert_eq!(err.kind, "key-mode", "{}", err.message);
    let file = e.data.join("store/cohost.db");
    for f in [
        file.clone(),
        file.with_extension("db-wal"),
        file.with_extension("db-shm"),
    ] {
        assert!(!f.exists(), "{} was left behind", f.display());
    }
    fs::set_permissions(&key_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let s = Store::open(&opts()).unwrap();
    assert!(
        s.sections().unwrap().contains_key("cohost"),
        "the store is seeded"
    );
    assert!(check_store(&opts()).unwrap().is_empty());
}

// @spec STORE-DB-009
#[test]
fn a_failed_open_of_a_store_that_already_existed_removes_nothing() {
    let e = env();
    drop(e.open());
    let key_dir = e.key.parent().unwrap().to_path_buf();
    fs::set_permissions(&key_dir, fs::Permissions::from_mode(0o770)).unwrap();
    assert_eq!(Store::open(&e.opts()).err().unwrap().kind, "key-mode");
    assert!(e.data.join("store/cohost.db").is_file());
}

// @spec STORE-TASK-005
#[test]
fn a_backup_whose_path_holds_spaces_and_uri_characters_is_restored_and_left_as_it_was() {
    let a = env();
    let mut sa = a.open();
    sa.write(
        &change_sections(json!({"logging": {"level": "debug"}})),
        &WriteOptions::default(),
    )
    .unwrap();
    let backup = sa.backup(None).unwrap();
    let odd = a.data.join("my backups?#100%");
    fs::create_dir_all(&odd).unwrap();
    let given = odd.join("a b?c#d%20e.db");
    fs::copy(&backup, &given).unwrap();
    let before = fs::read(&given).unwrap();
    let b = env();
    let mut sb = b.open();
    sb.replace_from(&given).unwrap();
    assert_eq!(sb.config().unwrap()["logging"]["level"], "debug");
    assert_eq!(fs::read(&given).unwrap(), before);
}

// A text with an unpaired UTF-16 surrogate reaches the crate as the config crate's marker (native-core design, Texts).
const UNPAIRED: &str = "holds an unpaired UTF-16 surrogate, which is not valid text";

// @spec STORE-SET-009
#[test]
fn a_personality_or_a_credential_with_an_unpaired_surrogate_is_refused_at_its_path() {
    let e = env();
    let mut s = e.open();
    let kept = StoreChange {
        personality: Some(Some("Be kind.".into())),
        secrets: Some(
            [(
                "llm.openai.api_key".to_string(),
                Some("sk-kept".to_string()),
            )]
            .into(),
        ),
        ..StoreChange::default()
    };
    s.write(&kept, &WriteOptions::default()).unwrap();
    let revision = s.revision().unwrap();
    for half in ["\u{0}surrogate:d83d", "a\u{0}surrogate:dc00b"] {
        let r = s
            .write(
                &StoreChange {
                    personality: Some(Some(format!("# Ava\n{half}\n"))),
                    secrets: Some(
                        [("llm.openai.api_key".to_string(), Some(format!("sk-{half}")))].into(),
                    ),
                    ..StoreChange::default()
                },
                &WriteOptions::default(),
            )
            .unwrap();
        let found: Vec<(String, String)> = issues(&r)
            .into_iter()
            .map(|i| (i.path, i.message))
            .collect();
        assert_eq!(
            found,
            [
                ("personality".to_string(), UNPAIRED.to_string()),
                ("llm.openai.api_key".to_string(), UNPAIRED.to_string())
            ]
        );
    }
    assert_eq!(s.personality().unwrap().as_deref(), Some("Be kind."));
    assert_eq!(
        s.secret("llm.openai.api_key").unwrap().as_deref(),
        Some("sk-kept")
    );
    assert_eq!(s.revision().unwrap(), revision);
}

/// Every file and directory under `dir`, with its size and modification time.
fn tree(dir: &std::path::Path) -> Vec<(String, u64, std::time::SystemTime)> {
    fn walk(
        base: &std::path::Path,
        dir: &std::path::Path,
        out: &mut Vec<(String, u64, std::time::SystemTime)>,
    ) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let m = e.metadata().unwrap();
            out.push((
                e.path().strip_prefix(base).unwrap().display().to_string(),
                m.len(),
                m.modified().unwrap(),
            ));
            if m.is_dir() {
                walk(base, &e.path(), out);
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

use cohost_store::recovery::{PeekRoute, peek_store_without_side_files_traced};

// @spec STORE-RCV-001
#[test]
fn a_quiet_peek_at_a_cleanly_closed_store_creates_and_changes_no_file_not_even_a_side_file() {
    let env = env();
    drop(env.open());
    let before = tree(&env.data);
    assert!(
        !before
            .iter()
            .any(|(n, ..)| n.ends_with("-wal") || n.ends_with("-shm")),
        "{before:?}"
    );
    let (peek, route) = peek_store_without_side_files_traced(&env.data, || {});
    assert!(peek.expect("the store is read").revision.is_some());
    assert_eq!(route, PeekRoute::Immutable);
    assert_eq!(tree(&env.data), before);
}

// @spec STORE-RCV-001
#[test]
fn a_quiet_peek_at_a_store_another_connection_holds_open_reads_through_the_ordinary_open_and_adds_no_file()
 {
    let env = env();
    let held = env.open();
    let before = tree(&env.data);
    assert!(
        before.iter().any(|(n, ..)| n.ends_with("-wal")),
        "{before:?}"
    );
    let (peek, route) = peek_store_without_side_files_traced(&env.data, || {});
    assert!(peek.expect("the store is read").revision.is_some());
    assert_eq!(route, PeekRoute::Ordinary);
    let kept = |t: Vec<(String, u64, std::time::SystemTime)>| {
        t.into_iter()
            .filter(|(n, ..)| !n.ends_with("-shm"))
            .collect::<Vec<_>>()
    };
    let after = tree(&env.data);
    assert_eq!(
        after
            .iter()
            .map(|(n, l, _)| (n.clone(), *l))
            .collect::<Vec<_>>(),
        before
            .iter()
            .map(|(n, l, _)| (n.clone(), *l))
            .collect::<Vec<_>>()
    );
    assert_eq!(kept(after), kept(before));
    drop(held);
}

// @spec STORE-RCV-001
#[test]
fn a_quiet_peek_falls_back_to_the_ordinary_open_when_the_change_counter_moved_or_a_wal_file_appeared_during_the_read()
 {
    // The file change counter (bytes 24 to 27 of the header) differs after the read.
    let env = env();
    drop(env.open());
    let file = cohost_store::paths::store_file(&env.data);
    let (peek, route) = peek_store_without_side_files_traced(&env.data, || {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = fs::OpenOptions::new().write(true).open(&file).unwrap();
        f.seek(SeekFrom::Start(24)).unwrap();
        f.write_all(&[0xde, 0xad, 0xbe, 0xef]).unwrap();
    });
    assert_eq!(route, PeekRoute::Ordinary);
    assert!(peek.expect("read again").revision.is_some());
    // A `-wal` file appeared.
    let env = env_closed();
    let file = cohost_store::paths::store_file(&env.data);
    let (peek, route) = peek_store_without_side_files_traced(&env.data, || {
        fs::write(format!("{}-wal", file.display()), b"").unwrap();
    });
    assert_eq!(route, PeekRoute::Ordinary);
    assert!(peek.expect("read again").revision.is_some());
}

// @spec STORE-RCV-001
#[test]
fn a_quiet_peek_at_a_missing_or_damaged_store_reads_nothing() {
    let env = env();
    assert!(
        peek_store_without_side_files_traced(&env.data, || {})
            .0
            .is_none()
    );
    drop(env.open());
    let file = cohost_store::paths::store_file(&env.data);
    fs::write(&file, "broken ".repeat(1000)).unwrap();
    assert!(
        peek_store_without_side_files_traced(&env.data, || {})
            .0
            .is_none()
    );
}

fn env_closed() -> Env {
    let env = env();
    drop(env.open());
    env
}
