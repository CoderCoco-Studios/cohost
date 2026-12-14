//! Export, import and seeding (STORE-IO-001 to -006, STORE-DB-009, STORE-DB-011, STORE-TASK-006).
mod common;
use cohost_config::yaml::{dump_yaml, parse_yaml};
use cohost_store::codec::{
    ExportSecrets, ImportParts, MIN_PASSPHRASE_LENGTH, check_export_passphrase, export_store,
    import_plan, import_to_store, open_secrets, plan_change, read_export, read_parts,
};
use cohost_store::store::{Store, WriteOptions, WriteResult, split_settings};
use common::*;
use serde_json::{Value, json};
use std::fs;

const PASS: &str = "correct horse battery";

fn populated(e: &Env) -> Store {
    let mut s = e.open();
    let mut c = change_sections(json!({
        "cohost": {"name": "Coco", "streamer": "Sam", "timezone": "Europe/London"},
        "tools": {"servers": {"search": {"url": "https://search.example/mcp"}}},
    }));
    c.personality = Some(Some("# Ava\nWarm.\n".into()));
    c.expressions = Some(Some(json!({"vmc": {"happy": "Joy"}})));
    c.secrets = Some(
        [
            (
                "llm.openai.api_key".to_string(),
                Some("sk-OPENAI".to_string()),
            ),
            (
                "chat.youtube.api_key".to_string(),
                Some("yt-KEY".to_string()),
            ),
            (
                "tools.servers.search.token".to_string(),
                Some("srv-TOKEN".to_string()),
            ),
        ]
        .into(),
    );
    // The base sections the helper wrote stay: this change names the sections it replaces, so name every one.
    let base = s.sections().unwrap();
    let mut merged = base.clone();
    for (k, v) in c.sections.take().unwrap() {
        merged.insert(k, v);
    }
    c.sections = Some(merged);
    let r = s.write(&c, &WriteOptions::default()).unwrap();
    assert!(matches!(r, WriteResult::Committed { .. }), "{r:?}");
    s.set_token(cohost_store::token::NewToken::Given(
        "token-that-is-long-enough-for-the-store-32",
    ))
    .unwrap();
    s
}

// @spec STORE-IO-001, STORE-IO-002
#[test]
fn an_export_without_credentials_holds_the_settings_and_documents_and_a_comment_never_a_value() {
    let e = env();
    let s = populated(&e);
    let text = export_store(&s, None).unwrap();
    for v in [
        "sk-OPENAI",
        "yt-KEY",
        "srv-TOKEN",
        "token_verifier",
        "scrypt",
    ] {
        assert!(!text.contains(v), "{v}");
    }
    let first = text.lines().next().unwrap();
    assert!(
        first.starts_with("# ")
            && first
                .ends_with("chat.youtube.api_key, llm.openai.api_key, tools.servers.search.token"),
        "{first}"
    );
    let doc = parse_yaml(&text).unwrap();
    assert_eq!(
        doc.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["cohost_export", "settings", "personality", "expressions"]
    );
    assert_eq!(doc["cohost_export"], 1);
    assert_eq!(doc["settings"]["cohost"]["timezone"], "Europe/London");
    assert!(doc["settings"]["brain"].is_object() || doc["settings"].get("brain").is_none());
    assert_eq!(doc["personality"], "# Ava\nWarm.\n");
}

// @spec STORE-IO-008
#[test]
fn an_export_with_credentials_under_a_passphrase_shorter_than_12_characters_is_refused_with_no_text()
 {
    let e = env();
    let s = populated(&e);
    assert_eq!(MIN_PASSPHRASE_LENGTH, 12);
    for short in ["", "short", "elevenchars", "ünïcödé-11é"] {
        assert!(short.chars().count() < 12);
        let refused = export_store(&s, Some(short));
        let err = refused.expect_err("no text is returned");
        assert_eq!(err.kind, "usage");
        assert_eq!(
            err.message,
            "the passphrase must be at least 12 characters long"
        );
        assert!(short.is_empty() || !err.message.contains(short));
        assert_eq!(
            check_export_passphrase(short).err().map(|e| e.message),
            Some(err.message)
        );
    }
    // Twelve characters are enough, and an export without credentials needs no passphrase.
    assert!(check_export_passphrase("twelve chars").is_ok());
    assert!(
        export_store(&s, Some("twelve chars"))
            .unwrap()
            .contains("secrets:")
    );
    assert!(!export_store(&s, None).unwrap().contains("\nsecrets:"));
}

// @spec STORE-IO-002
#[test]
fn an_export_with_a_passphrase_seals_each_value_under_its_path() {
    let e = env();
    let s = populated(&e);
    let text = export_store(&s, Some(PASS)).unwrap();
    for v in ["sk-OPENAI", "yt-KEY", "srv-TOKEN"] {
        assert!(!text.contains(v), "{v}");
    }
    let doc = parse_yaml(&text).unwrap();
    let kdf = &doc["secrets"]["kdf"];
    assert_eq!(
        (
            kdf["alg"].as_str(),
            kdf["N"].as_u64(),
            kdf["r"].as_u64(),
            kdf["p"].as_u64()
        ),
        (Some("scrypt"), Some(131_072), Some(8), Some(1))
    );
    assert_eq!(kdf["maxmem"], 256 * 1024 * 1024);
    let value = doc["secrets"]["values"]["llm.openai.api_key"]
        .as_str()
        .unwrap();
    assert!(value.starts_with("enc1:") && value.contains('.'), "{value}");
    assert!(
        !text.starts_with('#'),
        "an export with credentials has no comment line"
    );
}

// @spec STORE-IO-006
#[test]
fn an_export_imported_into_an_empty_store_gives_equal_settings_documents_and_credentials() {
    let e = env();
    let s = populated(&e);
    let text = export_store(&s, Some(PASS)).unwrap();
    let e2 = env();
    let mut target = Store::open(&e2.opts()).unwrap();
    let (mut plan, issues) = read_export(&text);
    assert!(issues.is_empty(), "{issues:?}");
    let (values, problems) = open_secrets(plan.sealed.as_ref().unwrap(), PASS);
    assert!(problems.is_empty(), "{problems:?}");
    plan.secrets = Some(values);
    let before = target.revision().unwrap();
    let (result, _) = import_plan(&mut target, &plan, false).unwrap();
    assert_eq!(
        result,
        WriteResult::Committed {
            revision: before + 1
        }
    );
    assert_eq!(target.config().unwrap(), s.config().unwrap());
    assert_eq!(target.personality().unwrap(), s.personality().unwrap());
    assert_eq!(
        target.expressions_raw().unwrap(),
        s.expressions_raw().unwrap()
    );
    assert_eq!(target.secret_values().unwrap(), s.secret_values().unwrap());
}

// @spec STORE-IO-002
#[test]
fn a_wrong_passphrase_or_a_changed_value_is_an_issue_naming_the_path_and_the_kdf_is_bounded() {
    let e = env();
    let s = populated(&e);
    let (plan, _) = read_export(&export_store(&s, Some(PASS)).unwrap());
    let sealed = plan.sealed.unwrap();
    let (values, issues) = open_secrets(&sealed, "the wrong passphrase");
    assert!(values.is_empty());
    assert_eq!(issues.len(), 3);
    assert!(
        issues
            .iter()
            .all(|i| i.message.contains("wrong passphrase")),
        "{issues:?}"
    );
    let mut lax = sealed.clone();
    lax.kdf.insert("N".into(), json!(1u64 << 21));
    assert_eq!(open_secrets(&lax, PASS).1[0].path, "secrets.kdf");
    let mut weak = sealed.clone();
    weak.kdf.insert("salt".into(), json!("AAAA"));
    assert_eq!(open_secrets(&weak, PASS).1[0].path, "secrets.kdf");
    let _: &ExportSecrets = &sealed;
}

// @spec STORE-IO-003
#[test]
fn an_import_replaces_everything_the_export_holds_and_removes_what_it_lacks_and_a_dry_run_writes_nothing()
 {
    let e = env();
    let mut s = populated(&e);
    let mut doc = parse_yaml(&export_store(&s, None).unwrap()).unwrap();
    doc.as_object_mut().unwrap().remove("personality");
    let text = dump_yaml(&doc).replace("Europe/London", "Asia/Tokyo");
    let (plan, issues) = read_export(&text);
    assert!(issues.is_empty(), "{issues:?}");
    let rev = s.revision().unwrap();
    let (dry, summary) = import_plan(&mut s, &plan, true).unwrap();
    assert!(matches!(dry, WriteResult::Committed { .. }));
    assert_eq!(summary.changed, ["cohost"]);
    assert_eq!(summary.removed, ["personality"]);
    assert_eq!(s.revision().unwrap(), rev);
    assert_eq!(s.config().unwrap()["cohost"]["timezone"], "Europe/London");
    let (result, _) = import_plan(&mut s, &plan, false).unwrap();
    assert!(matches!(result, WriteResult::Committed { .. }));
    assert_eq!(s.config().unwrap()["cohost"]["timezone"], "Asia/Tokyo");
    assert!(s.personality().unwrap().is_none());
    assert_eq!(
        s.secret_paths().unwrap().len(),
        3,
        "an export without secrets leaves the credentials alone"
    );
    assert!(
        !cohost_store::store::list_backups(&e.data).is_empty(),
        "a backup was taken before the import"
    );
}

// @spec STORE-IO-003
#[test]
fn an_import_with_any_problem_writes_nothing_and_lists_each_by_path() {
    let e = env();
    let mut s = populated(&e);
    let rev = s.revision().unwrap();
    let bad = read_export(
        "cohost_export: 1\nsettings:\n  llm: { temperature: 9 }\n  bogus: {}\nextra: 1\n",
    );
    let mut paths: Vec<String> = bad.1.iter().map(|i| i.path.clone()).collect();
    paths.sort();
    assert_eq!(paths, ["bogus", "extra"]);
    let invalid = read_export("cohost_export: 1\nsettings:\n  cohost: { name: '' }\n");
    let (result, _) = import_plan(&mut s, &invalid.0, false).unwrap();
    assert!(matches!(result, WriteResult::Invalid { .. }));
    assert_eq!(s.revision().unwrap(), rev);
    assert!(
        read_export("a: 1").1[0]
            .message
            .contains("not a cohost export")
    );
    assert!(read_export("a: [").1[0].message.contains("not valid YAML"));
    let sealed_only = read_export("cohost_export: 1\nsecrets:\n  kdf: { alg: scrypt, N: 1024, r: 8, p: 1, salt: AAAAAAAAAAAAAAAAAAAAAA }\n  values: {}\n").0;
    assert_eq!(
        import_plan(&mut s, &sealed_only, false).err().unwrap().kind,
        "usage",
        "sealed credentials must be opened first"
    );
}

// @spec STORE-IO-004
#[test]
fn parts_replace_only_what_is_given_and_a_secrets_part_is_a_nested_mapping() {
    let e = env();
    let mut s = populated(&e);
    let parts = ImportParts { personality: Some("new personality".into()), secrets: Some("llm:\n  openai:\n    api_key: sk-NEW\nbogus:\n  key: x\nchat:\n  youtube:\n    api_key: ''\n".into()), ..ImportParts::default() };
    let (plan, issues) = read_parts(&parts);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(
        plan.notes
            .iter()
            .any(|n| n.starts_with("bogus.key: not a credential path")),
        "{:?}",
        plan.notes
    );
    assert!(plan.sections.is_none() && plan.expressions.is_none());
    let (result, summary) = import_plan(&mut s, &plan, false).unwrap();
    assert!(
        matches!(result, WriteResult::Committed { .. }),
        "{result:?}"
    );
    assert_eq!(summary.secrets_set, ["llm.openai.api_key"]);
    assert_eq!(
        summary.secrets_removed,
        ["chat.youtube.api_key", "tools.servers.search.token"]
    );
    assert_eq!(s.personality().unwrap().as_deref(), Some("new personality"));
    assert_eq!(
        s.secret("llm.openai.api_key").unwrap().as_deref(),
        Some("sk-NEW")
    );
    assert_eq!(
        s.config().unwrap()["cohost"]["timezone"],
        "Europe/London",
        "the settings were not given, so they stay"
    );
    let _ = plan_change(&s, &plan);
}

// @spec STORE-IO-003
#[test]
fn a_credential_inside_the_settings_is_not_imported_as_a_setting() {
    let split = split_settings(
        &json!({"llm": {"model": "m", "claude": {"api_key": "sk-x"}}, "brain": {"salience": {"cooldown_ms": 5}}, "zzz": {"a": 1}, "chat": null}),
    );
    assert_eq!(split.credentials, ["llm.claude.api_key"]);
    assert!(split.sections.contains_key("brain.salience") && split.sections.contains_key("llm"));
    assert!(
        split.sections["llm"].get("claude").is_none(),
        "the credential is removed"
    );
    assert_eq!(split.issues.len(), 1);
    assert_eq!(split.issues[0].path, "zzz");
    assert_eq!(split_settings(&json!("text")).issues[0].path, "");
}

// @spec STORE-TASK-006
#[test]
fn an_import_into_a_damaged_store_moves_it_aside_and_a_dry_run_never_does() {
    let e = env();
    let s = populated(&e);
    let (plan, _) = read_export(&export_store(&s, None).unwrap());
    drop(s);
    fs::write(
        e.data.join("store/cohost.db"),
        b"this is not a database; it is long enough to be a header, though",
    )
    .unwrap();
    assert_eq!(
        import_to_store(&plan, e.opts(), true).err().unwrap().kind,
        "damaged"
    );
    assert!(e.data.join("store/cohost.db").exists());
    let out = import_to_store(&plan, e.opts(), false).unwrap();
    assert!(
        matches!(out.result, WriteResult::Committed { .. }),
        "{:?}",
        out.result
    );
    assert!(out.moved.is_some() && out.damaged.is_some());
    assert!(out.moved.unwrap().to_string_lossy().contains(".damaged-"));
}

fn seed_dir(settings: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("config.example.yaml"), settings).unwrap();
    fs::write(
        d.path().join("personality.example.md"),
        "seeded personality\n",
    )
    .unwrap();
    fs::write(
        d.path().join("expressions.example.yaml"),
        "vmc:\n  happy: Joy\n",
    )
    .unwrap();
    d
}

// @spec STORE-DB-009, STORE-IO-005
#[test]
fn a_new_store_is_seeded_from_the_examples_and_one_that_exists_is_not() {
    let e = env();
    let seeds = seed_dir(
        "cohost: { name: Coco, streamer: Sam }\nllm: { model: m, embed_model: e }\nvision: { obs: {} }\navatar: { vtube_studio: {}, vmc: {} }\n",
    );
    let mut o = e.opts();
    o.seed = true;
    o.seed_dir = Some(seeds.path().to_path_buf());
    let s = Store::open(&o).unwrap();
    assert_eq!(s.config().unwrap()["cohost"]["name"], "Coco");
    assert_eq!(
        s.personality().unwrap().as_deref(),
        Some("seeded personality\n")
    );
    assert!(s.expressions_raw().unwrap().is_some());
    assert_eq!(
        s.revision().unwrap(),
        2,
        "the new key's unconfirmed flag, then the seed"
    );
    drop(s);
    fs::write(
        seeds.path().join("config.example.yaml"),
        "cohost: { name: Other, streamer: Sam }\n",
    )
    .unwrap();
    assert_eq!(
        Store::open(&o).unwrap().config().unwrap()["cohost"]["name"],
        "Coco"
    );
}

// @spec STORE-IO-005
#[test]
fn a_seed_that_does_not_validate_refuses_the_store_and_leaves_no_file() {
    let e = env();
    let seeds = seed_dir("cohost: { name: '' }\n");
    let mut o = e.opts();
    o.seed = true;
    o.seed_dir = Some(seeds.path().to_path_buf());
    let err = Store::open(&o).err().unwrap();
    assert_eq!(err.kind, "invalid");
    assert!(
        err.message.contains("the seed examples do not validate"),
        "{}",
        err.message
    );
    assert!(!e.data.join("store/cohost.db").exists());
    let empty = tempfile::tempdir().unwrap();
    o.seed_dir = Some(empty.path().to_path_buf());
    assert!(Store::open(&o).err().unwrap().message.contains("no seed"));
}

// @spec STORE-IO-005
#[test]
fn a_new_store_whose_opener_names_no_seed_directory_is_refused_before_anything_is_made() {
    let e = env();
    let mut o = e.opts();
    o.seed = true;
    o.seed_dir = None;
    let err = Store::open(&o).err().unwrap();
    assert_eq!(err.kind, "store-seed");
    assert!(err.message.contains("seed directory"), "{}", err.message);
    assert!(!e.data.join("store/cohost.db").exists(), "no store file");
    assert!(!e.key.exists(), "no master key");
    // An existing store needs none.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    o.seed_dir = Some(root.join("config"));
    drop(Store::open(&o).unwrap());
    o.seed_dir = None;
    assert!(Store::open(&o).unwrap().config().unwrap()["cohost"]["name"].is_string());
}

// @spec STORE-IO-005
#[test]
fn the_examples_in_the_repository_validate_as_a_seed() {
    let e = env();
    let mut o = e.opts();
    o.seed = true;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    o.seed_dir = Some(root.join("config"));
    let s = Store::open(&o).unwrap();
    let c: Value = s.config().unwrap();
    assert!(c["cohost"]["name"].is_string());
    assert!(s.personality().unwrap().is_some());
}

// @spec STORE-IO-007
#[test]
fn an_export_or_a_part_whose_text_holds_an_unpaired_surrogate_is_an_issue_of_that_file() {
    const UNPAIRED: &str = "holds an unpaired UTF-16 surrogate, which is not valid text";
    let half = "\u{0}surrogate:d83d";
    let (plan, issues) = read_export(&format!("cohost_export: 1\npersonality: \"p{half}\"\n"));
    let found = |issues: &[cohost_store::error::StoreIssue]| -> Vec<(String, String)> {
        issues
            .iter()
            .map(|i| (i.path.clone(), i.message.clone()))
            .collect()
    };
    assert_eq!(
        found(&issues),
        [("(file)".to_string(), UNPAIRED.to_string())]
    );
    assert!(plan.sections.is_none() && plan.personality.is_none() && plan.expressions.is_none());
    let (plan, issues) = read_parts(&ImportParts {
        settings: Some(format!("cohost:\n  name: \"a{half}\"\n")),
        personality: Some(format!("p{half}")),
        expressions: Some(format!("vmc:\n  happy: \"{half}\"\n")),
        secrets: Some(format!("llm:\n  openai:\n    api_key: k{half}\n")),
    });
    assert_eq!(
        found(&issues),
        ["settings", "personality", "expressions", "secrets"]
            .map(|p| (p.to_string(), UNPAIRED.to_string()))
    );
    assert!(
        plan.sections.is_none()
            && plan.personality.is_none()
            && plan.expressions.is_none()
            && plan.secrets.is_none()
    );
}

// @spec STORE-IO-007
#[test]
fn an_import_of_a_plan_with_an_unpaired_surrogate_writes_nothing_and_takes_no_backup() {
    const UNPAIRED: &str = "holds an unpaired UTF-16 surrogate, which is not valid text";
    let e = env();
    let mut s = populated(&e);
    let revision = s.revision().unwrap();
    let plan = cohost_store::codec::ImportPlan {
        personality: Some(Some("p\u{0}surrogate:dc00".into())),
        ..Default::default()
    };
    for dry_run in [true, false] {
        let (result, _) = import_plan(&mut s, &plan, dry_run).unwrap();
        match result {
            WriteResult::Invalid { issues } => {
                assert_eq!(issues.len(), 1);
                assert_eq!(issues[0].path, "personality");
                assert_eq!(issues[0].message, UNPAIRED);
            }
            other => panic!("expected issues, got {other:?}"),
        }
    }
    assert_eq!(s.revision().unwrap(), revision);
    assert_eq!(s.personality().unwrap().as_deref(), Some("# Ava\nWarm.\n"));
    assert!(cohost_store::store::list_backups(&e.opts().data_dir).is_empty());
}
