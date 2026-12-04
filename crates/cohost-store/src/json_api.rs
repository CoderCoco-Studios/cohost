//! The JSON forms the napi wrapper and the facade exchange (CORE-BND-001, CORE-BND-002): options, changes and results as JSON text, and the
//! recovery-key notice and warnings collected into a list the facade writes out, so no callback crosses the boundary.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

use crate::error::StoreError;
use crate::keys::Notice;
use crate::store::{
    ExpectedRevision, Profile, StoreChange, StoreOptions, WriteOptions, WriteResult,
};

/// What a call wrote to the notice and warning outlets, in order: `{stream: "write" | "warn" | "warning", text}`.
pub type Sink = Arc<Mutex<Vec<Value>>>;

fn usage(message: impl Into<String>) -> StoreError {
    StoreError::new("usage", message)
}

/// The value of JSON text the facade wrote, read as the config crate reads boundary JSON: the escape of an unpaired UTF-16 surrogate as its
/// marker in the text or the key that holds it (native-core design, Reading rules of the config crate, Texts), so a write that carries one
/// reaches the schema, which refuses it at its key (config CFG-SCH-120, CFG-SCH-121), and is not refused whole as text that is not JSON.
// @spec CORE-BND-001
pub fn parse(text: &str, what: &str) -> Result<Value, StoreError> {
    cohost_config::json_text::parse(text).map_err(|e| usage(format!("{what} is {}", e.message)))
}

/// The error as the JSON the wrapper throws: `{kind, message, issues?}`.
pub fn error_json(e: &StoreError) -> String {
    let mut v = json!({"kind": e.kind, "message": e.message});
    if !e.issues.is_empty() {
        v["issues"] = json!(
            e.issues
                .iter()
                .map(|i| json!({"path": i.path, "message": i.message}))
                .collect::<Vec<_>>()
        );
    }
    v.to_string()
}

/// `StoreOptions` from JSON: `dataDir` (required), `keyFile`, `profile`, `keyOptional`, `createKey`, `seed`, `seedDir`, `isTTY`. The notice and
/// the warnings go to `sink`.
pub fn options_from_json(text: &str, sink: &Sink) -> Result<StoreOptions, StoreError> {
    let v = parse(text, "the store options")?;
    let data = v
        .get("dataDir")
        .and_then(Value::as_str)
        .ok_or_else(|| usage("the store options need dataDir"))?;
    let mut o = StoreOptions::new(std::path::Path::new(data));
    o.key_file = v.get("keyFile").and_then(Value::as_str).map(PathBuf::from);
    o.profile = if v.get("profile").and_then(Value::as_str) == Some("dashboard") {
        Profile::Dashboard
    } else {
        Profile::Other
    };
    o.key_optional = v
        .get("keyOptional")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    o.create_key = v.get("createKey").and_then(Value::as_bool).unwrap_or(true);
    o.seed = v.get("seed").and_then(Value::as_bool).unwrap_or(true);
    o.seed_dir = v.get("seedDir").and_then(Value::as_str).map(PathBuf::from);
    let push = |stream: &'static str, sink: &Sink| {
        let sink = sink.clone();
        move |t: &str| {
            sink.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(json!({"stream": stream, "text": t}))
        }
    };
    o.warn = Some(Box::new(push("warning", sink)));
    o.notice = Some(Notice {
        is_tty: v.get("isTTY").and_then(Value::as_bool).unwrap_or(false),
        write: Box::new(push("write", sink)),
        warn: Box::new(push("warn", sink)),
    });
    Ok(o)
}

/// `{value, out}`: a result with what the call wrote to the outlets.
pub fn with_out(value: Value, sink: &Sink) -> String {
    let out = std::mem::take(
        &mut *sink
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    json!({"value": value, "out": out}).to_string()
}

/// A `StoreChange` from JSON: `sections`, `replaceSections`, `personality` (text or null), `expressions` (a value or null), `secrets` (text or
/// null by path), `replaceSecrets`. A key that is absent is a part the change leaves alone.
pub fn change_from_json(text: &str) -> Result<StoreChange, StoreError> {
    let v = parse(text, "the change")?;
    let mut c = StoreChange::default();
    if let Some(s) = v.get("sections") {
        c.sections = Some(
            s.as_object()
                .ok_or_else(|| usage("the change's sections must be a mapping"))?
                .clone(),
        );
    }
    c.replace_sections = v
        .get("replaceSections")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match v.get("personality") {
        None => {}
        Some(Value::Null) => c.personality = Some(None),
        Some(Value::String(s)) => c.personality = Some(Some(s.clone())),
        Some(_) => return Err(usage("the change's personality must be text or null")),
    }
    match v.get("expressions") {
        None => {}
        Some(Value::Null) => c.expressions = Some(None),
        Some(e) => c.expressions = Some(Some(e.clone())),
    }
    if let Some(s) = v.get("secrets") {
        let map = s
            .as_object()
            .ok_or_else(|| usage("the change's secrets must be a mapping"))?;
        let mut out = BTreeMap::new();
        for (k, val) in map {
            let item = match val {
                Value::Null => None,
                Value::String(t) => Some(t.clone()),
                _ => return Err(usage("a credential in the change must be text or null")),
            };
            out.insert(k.clone(), item);
        }
        c.secrets = Some(out);
    }
    c.replace_secrets = v
        .get("replaceSecrets")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(c)
}

/// A `StoreChange` as JSON, the form `change_from_json` reads.
pub fn change_to_json(c: &StoreChange) -> Value {
    let mut m = Map::new();
    if let Some(s) = &c.sections {
        m.insert("sections".into(), Value::Object(s.clone()));
    }
    if c.replace_sections {
        m.insert("replaceSections".into(), json!(true));
    }
    if let Some(p) = &c.personality {
        m.insert(
            "personality".into(),
            p.clone().map_or(Value::Null, Value::String),
        );
    }
    if let Some(e) = &c.expressions {
        m.insert("expressions".into(), e.clone().unwrap_or(Value::Null));
    }
    if let Some(s) = &c.secrets {
        m.insert("secrets".into(), json!(s));
    }
    if c.replace_secrets {
        m.insert("replaceSecrets".into(), json!(true));
    }
    Value::Object(m)
}

/// `WriteOptions` from JSON: `expectedRevision`, `only`, `dryRun`. An `expectedRevision` that is present is always compared
/// (STORE-SET-003): a value that is no 64-bit integer (a fraction, a larger number, `null`, text such as the marker of a number that
/// is not finite) equals no revision.
// @spec STORE-SET-003
pub fn write_options_from_json(text: &str) -> Result<WriteOptions, StoreError> {
    let v = parse(text, "the write options")?;
    Ok(WriteOptions {
        expected_revision: v.get("expectedRevision").map(|r| {
            r.as_i64()
                .map_or(ExpectedRevision::NoRevision, ExpectedRevision::Is)
        }),
        only: v.get("only").and_then(Value::as_array).map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect()
        }),
        dry_run: v.get("dryRun").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// A write's result as JSON: `{ok: true, revision}`, `{ok: false, conflict: true, revision}` or `{ok: false, issues}`.
pub fn write_result_json(r: &WriteResult) -> Value {
    match r {
        WriteResult::Committed { revision } => json!({"ok": true, "revision": revision}),
        WriteResult::Conflict { revision } => {
            json!({"ok": false, "conflict": true, "revision": revision})
        }
        WriteResult::Invalid { issues } => {
            json!({"ok": false, "issues": issues.iter().map(|i| json!({"path": i.path, "message": i.message})).collect::<Vec<_>>()})
        }
    }
}

/// The issues of a problem list as JSON.
pub fn issues_json(issues: &[crate::error::StoreIssue]) -> Value {
    json!(
        issues
            .iter()
            .map(|i| json!({"path": i.path, "message": i.message}))
            .collect::<Vec<_>>()
    )
}

/// A notice that collects what it is given into `sink`, whether or not standard output is a terminal.
pub fn notice(is_tty: bool, sink: &Sink) -> Notice {
    let make = |stream: &'static str| {
        let sink = sink.clone();
        Box::new(move |t: &str| {
            sink.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(json!({"stream": stream, "text": t}))
        }) as Box<dyn Fn(&str)>
    };
    Notice {
        is_tty,
        write: make("write"),
        warn: make("warn"),
    }
}

/// Base64url without padding, the form a key crosses the boundary in.
pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The id of a key given as base64url, or `None` when it is not a 32-byte key.
pub fn key_id_of_b64(key: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(key)
        .ok()?;
    let key = <[u8; 32]>::try_from(bytes.as_slice()).ok()?;
    Some(crate::keys::key_id(&key))
}

/// The error as JSON with what the call wrote to the outlets before it failed, so a notice already given (a new recovery key) is never lost.
pub fn error_json_with_out(e: &StoreError, sink: &Sink) -> String {
    let mut v: Value = serde_json::from_str(&error_json(e)).unwrap_or(Value::Null);
    let out = std::mem::take(
        &mut *sink
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    v["out"] = json!(out);
    v.to_string()
}
