//! The generated manifest file (CTRL-MANIFEST-007): what the `generate` program writes is the crate's own values, the same bytes on
//! every run.
use cohost_control::docker::DOCKER_PROGRAMS;
use cohost_control::manifest::{
    app_service_ids, service_manifest, unit_descriptors, write_control_manifest,
};
use cohost_control::stack::ONE_SHOTS;
use serde_json::{Map, Value, json};
use std::path::Path;

const FILE: &str = "control.manifest.json";

/// Writes the file into `dir` as the `generate` program does (its `main` is this one call) and returns the bytes written. The
/// program itself is not run here: three crates of the workspace have a `generate` program, and Cargo keeps one file of that name.
fn generate(dir: &Path) -> Vec<u8> {
    let path = write_control_manifest(dir).expect("write the file");
    assert_eq!(path, dir.join(FILE));
    std::fs::read(path).expect("the file was written")
}

/// Every unit of the manifest with every field, as the file names them.
fn units() -> Value {
    service_manifest()
        .iter()
        .map(|s| {
            let mut u = Map::new();
            u.insert("id".into(), json!(s.id));
            u.insert("composeName".into(), json!(s.compose_name));
            if let Some(f) = s.pnpm_filter {
                u.insert("pnpmFilter".into(), json!(f));
            }
            u.insert("groups".into(), json!(s.groups));
            u.insert("defaultMode".into(), json!(s.default_mode.as_str()));
            u.insert("infra".into(), json!(s.infra));
            u.insert("requires".into(), json!(s.requires));
            u.insert(
                "isolatedEnv".into(),
                Value::Object(
                    s.isolated_env
                        .iter()
                        .map(|(k, v)| (k.to_string(), json!(v)))
                        .collect(),
                ),
            );
            u.insert("config".into(), json!(s.config));
            u.insert("secrets".into(), json!(s.secrets));
            u.insert("documents".into(), json!(s.documents));
            u.insert("stateKey".into(), json!(s.state_key));
            u.insert("uses".into(), json!(s.uses));
            u.insert("pause".into(), json!(s.pause));
            u.insert(
                "test".into(),
                json!({"inputs": s.test.inputs, "observe": s.test.observe}),
            );
            Value::Object(u)
        })
        .collect()
}

// @spec CTRL-MANIFEST-007
#[test]
fn generate_writes_the_manifest_the_descriptors_and_the_lists_as_the_crate_holds_them() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = generate(dir.path());
    let doc: Value = serde_json::from_slice(&bytes).expect("the file is JSON");
    let keys: Vec<&str> = doc
        .as_object()
        .expect("one JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "units",
            "descriptors",
            "appServiceIds",
            "oneShots",
            "dockerPrograms"
        ]
    );
    assert_eq!(doc["units"], units());
    assert_eq!(doc["descriptors"], unit_descriptors());
    assert_eq!(doc["appServiceIds"], json!(app_service_ids()));
    assert_eq!(doc["oneShots"], json!(ONE_SHOTS));
    assert_eq!(doc["dockerPrograms"], json!(DOCKER_PROGRAMS));
    assert_eq!(doc["dockerPrograms"], json!(["docker", "docker.exe"]));

    // The names a reader uses, on one application unit and one Compose-only unit, in the file's order.
    assert_eq!(
        doc["units"][0],
        json!({
            "id": "chat", "composeName": "chat", "pnpmFilter": "@cohost/chat", "groups": ["chat"], "defaultMode": "fresh",
            "infra": false, "requires": [], "isolatedEnv": {"CHAT_SOURCES": "[fake]"},
            "config": service_manifest()[0].config, "secrets": service_manifest()[0].secrets,
            "documents": service_manifest()[0].documents, "stateKey": service_manifest()[0].state_key,
            "uses": [], "pause": false, "test": {"inputs": ["text"], "observe": ["chat.message", "inject.result"]},
        })
    );
    let redis = doc["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["id"] == "redis")
        .expect("redis is a unit");
    assert!(
        redis.get("pnpmFilter").is_none(),
        "a Compose-only unit has no pnpm filter"
    );
    assert_eq!(redis["infra"], true);
    assert_eq!(
        doc["units"].as_array().unwrap().len(),
        service_manifest().len()
    );
}

// @spec CTRL-MANIFEST-007
#[test]
fn two_runs_write_the_same_bytes_and_a_run_overwrites_the_file() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let first = generate(a.path());
    assert_eq!(
        first,
        generate(b.path()),
        "the same bytes in another directory"
    );
    std::fs::write(a.path().join(FILE), "stale").unwrap();
    assert_eq!(
        generate(a.path()),
        first,
        "a run replaces what the file held"
    );
    assert_eq!(first.last(), Some(&b'\n'));
    // A directory that does not exist yet is created.
    let nested = a.path().join("build").join("native");
    assert_eq!(generate(&nested), first);
}
