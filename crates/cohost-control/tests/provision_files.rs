//! The files around a start: `logs` and `control/deliveries.json` in the data folder, and the control-token refusal.
//! Ported from `logs-dir.test.ts` and the file cases of `provision.test.ts`.
use cohost_control::deliveries::{
    DeliveryRecord, control_token_refusal, deliveries_file, read_deliveries, write_deliveries,
};
use cohost_control::logs_dir::ensure_mounted_dirs;
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

// @spec CTRL-RUNTIME-016
#[test]
fn every_folder_compose_would_create_is_created_in_the_data_folder() {
    let root = tempfile::tempdir().unwrap();
    let warnings = Mutex::new(Vec::<String>::new());
    ensure_mounted_dirs(root.path(), &|m| {
        warnings.lock().unwrap().push(m.to_string())
    });
    for d in ["logs", "chat", "avatar", "mouth/outputs"] {
        assert!(root.path().join(d).is_dir(), "{d}");
    }
    ensure_mounted_dirs(root.path(), &|m| {
        warnings.lock().unwrap().push(m.to_string())
    });
    assert!(
        warnings.lock().unwrap().is_empty(),
        "an existing directory is no warning"
    );
}

// @spec CTRL-RUNTIME-016
#[test]
fn a_data_logs_that_cannot_be_created_is_a_warning() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("logs"),
        "a file where the directory belongs",
    )
    .unwrap();
    let warnings = Mutex::new(Vec::<String>::new());
    ensure_mounted_dirs(root.path(), &|m| {
        warnings.lock().unwrap().push(m.to_string())
    });
    // The one that cannot be made is one warning; the others are made all the same.
    for d in ["chat", "avatar", "mouth/outputs"] {
        assert!(root.path().join(d).is_dir(), "{d}");
    }
    let w = warnings.lock().unwrap();
    assert_eq!(w.len(), 1);
    assert!(
        w[0].contains("/logs")
            && w[0].contains("EEXIST")
            && w[0].ends_with("Compose may create it as root"),
        "{}",
        w[0]
    );
}

// @spec STORE-TOK-005
#[test]
fn a_control_token_in_the_environment_is_refused_naming_the_environment_and_never_the_value() {
    let env = |v: &str| BTreeMap::from([("CONTROL_TOKEN".to_string(), v.to_string())]);
    let e = control_token_refusal(&env(" tok-hunter2 ")).unwrap();
    assert!(e.contains("CONTROL_TOKEN is set in the environment"));
    assert!(e.contains("password manager"));
    assert!(e.contains("is set in the app"));
    assert!(!e.contains("mise run"), "no command: {e}");
    assert!(!e.contains("hunter2"));
    assert_eq!(
        control_token_refusal(&env("  ")),
        None,
        "a value empty after trimming is no token"
    );
    assert_eq!(control_token_refusal(&BTreeMap::new()), None);
}

fn record(unit: &str, container: &str, started: &str) -> DeliveryRecord {
    DeliveryRecord {
        unit: unit.into(),
        container: container.into(),
        started_at: started.into(),
    }
}

// @spec STORE-DLV-003
#[test]
fn deliveries_are_recorded_with_mode_0600_and_no_credential() {
    let root = tempfile::tempdir().unwrap();
    assert!(read_deliveries(root.path()).is_empty());
    let mut r = BTreeMap::new();
    r.insert("cortex".to_string(), record("cortex", "a10000000000", "t2"));
    r.insert(
        "tts-pocket".to_string(),
        record("tts-pocket", "e10000000000", "t2"),
    );
    write_deliveries(root.path(), &r).unwrap();
    assert_eq!(read_deliveries(root.path()), r);
    let file = deliveries_file(root.path());
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(root.path().join("control"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.ends_with("}\n"), "pretty JSON and a final newline");
    assert!(text.contains("\"startedAt\": \"t2\""), "{text}");
    let leftovers: Vec<_> = std::fs::read_dir(root.path().join("control"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(leftovers, ["deliveries.json"], "no temporary file is left");
}

// @spec STORE-DLV-003
#[test]
fn an_absent_or_unreadable_deliveries_file_records_none() {
    let root = tempfile::tempdir().unwrap();
    let file = deliveries_file(root.path());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    for junk in ["not json", "[]", "null", "3", ""] {
        std::fs::write(&file, junk).unwrap();
        assert!(read_deliveries(root.path()).is_empty(), "{junk:?}");
    }
}

// @spec STORE-DLV-003
#[test]
fn a_record_with_the_wrong_shape_is_skipped_and_the_rest_kept() {
    let root = tempfile::tempdir().unwrap();
    let file = deliveries_file(root.path());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"{"voice": {"unit": "voice", "container": "b3", "startedAt": "t4"}, "bad": 3, "worse": {"unit": 1}}"#).unwrap();
    let r = read_deliveries(root.path());
    assert_eq!(r.keys().collect::<Vec<_>>(), ["voice"]);
    assert_eq!(r["voice"], record("voice", "b3", "t4"));
}
