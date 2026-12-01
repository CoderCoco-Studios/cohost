//! What the control plane records and refuses around a start (settings-store STORE-DLV-003, STORE-TOK-005): the deliveries file and the
//! control-token refusal.

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// A delivery the control plane recorded: the unit, the container and the `StartedAt` it was delivered at (no credential).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryRecord {
    pub unit: String,
    pub container: String,
    pub started_at: String,
}

/// `data/control/deliveries.json` under the workspace root.
pub fn deliveries_file(root: &Path) -> PathBuf {
    root.join("data").join("control").join("deliveries.json")
}

/// The recorded deliveries by Compose service name; an absent or unreadable file records none, and a record of the wrong shape is
/// skipped.
// @spec STORE-DLV-003
pub fn read_deliveries(root: &Path) -> BTreeMap<String, DeliveryRecord> {
    let Ok(text) = std::fs::read_to_string(deliveries_file(root)) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(service, v)| {
            let field = |k: &str| v[k].as_str().map(String::from);
            Some((
                service,
                DeliveryRecord {
                    unit: field("unit")?,
                    container: field("container")?,
                    started_at: field("startedAt")?,
                },
            ))
        })
        .collect()
}

/// Rewrites the whole record with mode 0600 through a temporary file and a rename: the dashboard and `cohostctl deliver` both write it.
// @spec STORE-DLV-003
pub fn write_deliveries(
    root: &Path,
    records: &BTreeMap<String, DeliveryRecord>,
) -> std::io::Result<()> {
    let file = deliveries_file(root);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(file.parent().expect("the file has a directory"))?;
    let obj: Map<String, Value> = records
        .iter()
        .map(|(k, r)| (k.clone(), serde_json::json!({"unit": r.unit, "container": r.container, "startedAt": r.started_at})))
        .collect();
    let mut text =
        serde_json::to_string_pretty(&Value::Object(obj)).expect("a map of strings serialises");
    text.push('\n');
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos()) as u64)
        ^ (COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) << 32);
    let tmp = file.with_file_name(format!(
        "deliveries.json.{}.{nonce:x}.tmp",
        std::process::id()
    ));
    let written = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &file)
    })();
    let _ = std::fs::remove_file(&tmp);
    written
}

/// Why `CONTROL_TOKEN` stops the control plane (settings-store STORE-TOK-005): its own process environment defines it with a value that
/// is not empty after trimming. Names the environment, never the value. No file is read.
// @spec STORE-TOK-005
pub fn control_token_refusal(env: &BTreeMap<String, String>) -> Option<String> {
    let set = env
        .get("CONTROL_TOKEN")
        .is_some_and(|v| !crate::util::js_trim(v).is_empty());
    set.then(|| "CONTROL_TOKEN is set in the environment: the control token belongs in your password manager and is set with mise run config:token -- --stdin; the settings store keeps only its verifier".to_string())
}
