//! The settings pipeline over a value tree: the isolation overrides, the placeholder check, null dropping, the unknown-key
//! report and the pipeline on a YAML text (CFG-LOAD-001, CFG-ISO-006, CFG-ISO-007, CFG-ENV-011, CFG-SEC-002).

use serde_json::{Map, Value, json};

use crate::error::CoreError;
use crate::schema::engine::Seg;
use crate::schema::engine::parse_node;
use crate::schema::node::{Kind, Node, compiled};
use crate::schema::sections::{SECRET_PATHS, config_schema};
use crate::secrets::secret_path_of;
use crate::yaml::parse_yaml;

/// The one environment variable that can change a setting: set by the control plane for an isolated start of one unit.
pub const ISOLATION_ENV: &str = "COHOST_ISOLATION";

/// The fourteen override names `COHOST_ISOLATION` may carry, each with the key path it overrides (CFG-ISO-006).
pub const ISOLATION_OVERRIDES: [(&str, &str); 14] = [
    ("LLM_PROVIDER", "llm.provider"),
    ("MEMORY_STORE", "brain.memory.store"),
    ("MEMORY_EMBEDDER", "brain.memory.embedder"),
    ("VOICE_ENGINE", "voice.engine"),
    ("CHAT_SOURCES", "chat.sources"),
    ("VISION_ENABLED", "vision.enabled"),
    ("VISION_PROVIDER", "vision.provider"),
    ("EARS_SOURCES", "ears.sources"),
    ("EARS_STT_ENGINE", "ears.stt_engine"),
    ("CONNECTIONS_DISCORD_ENABLED", "connections.discord.enabled"),
    ("MOUTH_DISCORD_ENABLED", "mouth.outputs.discord.enabled"),
    ("MOUTH_DRYRUN_ENABLED", "mouth.outputs.dryrun.enabled"),
    ("AVATAR_DRIVER", "avatar.driver"),
    ("TOOLS_MODE", "tools.mode"),
];

/// Override values parsed as a YAML flow value (the boolean keys and the lists); every other value stays a string (CFG-ISO-007).
const YAML_VALUED: [&str; 6] = [
    "VISION_ENABLED",
    "CONNECTIONS_DISCORD_ENABLED",
    "MOUTH_DISCORD_ENABLED",
    "MOUTH_DRYRUN_ENABLED",
    "CHAT_SOURCES",
    "EARS_SOURCES",
];

/// A set of overrides: override name and the string value to apply, in the order written.
pub type Overrides = Vec<(String, String)>;

fn isolation_error(message: String) -> CoreError {
    CoreError::new("isolation", message)
}

/// The path an override name carries, or `None` for a name that is not one.
pub fn override_path(name: &str) -> Option<&'static str> {
    ISOLATION_OVERRIDES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, p)| *p)
}

/// Parse a `COHOST_ISOLATION` value: nothing for an unset or empty one, else a JSON object from override name to string. Anything
/// else, or a name the table does not hold, fails with an error naming `COHOST_ISOLATION`.
// @spec CFG-ISO-007, CFG-ISO-010
pub fn decode_isolation(value: Option<&str>) -> Result<Overrides, CoreError> {
    let Some(text) = value.filter(|v| !v.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    let parsed: Value = serde_json::from_str(text)
        .map_err(|_| isolation_error(format!("{ISOLATION_ENV} is not valid JSON: it must be a JSON object from override name to string")))?;
    let Value::Object(map) = parsed else {
        return Err(isolation_error(format!(
            "{ISOLATION_ENV} must be a JSON object from override name to string"
        )));
    };
    let unknown: Vec<&str> = map
        .keys()
        .map(String::as_str)
        .filter(|k| override_path(k).is_none())
        .collect();
    if !unknown.is_empty() {
        let names: Vec<&str> = ISOLATION_OVERRIDES.iter().map(|(n, _)| *n).collect();
        return Err(isolation_error(format!(
            "{ISOLATION_ENV} names unknown override{}: {} (the names are {})",
            if unknown.len() > 1 { "s" } else { "" },
            unknown.join(", "),
            names.join(", ")
        )));
    }
    let not_string: Vec<&str> = map
        .iter()
        .filter(|(_, v)| !v.is_string())
        .map(|(k, _)| k.as_str())
        .collect();
    if !not_string.is_empty() {
        return Err(isolation_error(format!(
            "{ISOLATION_ENV}: the value of {} must be a string",
            not_string.join(", ")
        )));
    }
    Ok(map
        .into_iter()
        .map(|(k, v)| (k, v.as_str().unwrap_or("").to_string()))
        .collect())
}

/// The value for `COHOST_ISOLATION` that carries `overrides`: a JSON object, and the empty string for none.
// @spec CFG-ISO-007
pub fn encode_isolation(overrides: &Overrides) -> Result<String, CoreError> {
    let unknown: Vec<&str> = overrides
        .iter()
        .map(|(k, _)| k.as_str())
        .filter(|k| override_path(k).is_none())
        .collect();
    if !unknown.is_empty() {
        return Err(CoreError::new(
            "isolation",
            format!("not an isolation override: {}", unknown.join(", ")),
        ));
    }
    if overrides.is_empty() {
        return Ok(String::new());
    }
    let map: Map<String, Value> = overrides
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    Ok(Value::Object(map).to_string())
}

/// The overrides a value carries as (name, key it overrides) in the order written; an empty or malformed value reports none.
// @spec CFG-ISO-007
pub fn isolation_overridden_keys(value: Option<&str>) -> Vec<(String, String)> {
    decode_isolation(value).map_or_else(
        |_| Vec::new(),
        |o| {
            o.into_iter()
                .filter_map(|(n, _)| override_path(&n).map(|p| (n.clone(), p.to_string())))
                .collect()
        },
    )
}

/// Set `value` at the dotted `path` of `root`, creating the maps on the way; a null value removes the key.
pub fn set_path(root: &mut Map<String, Value>, path: &str, value: Option<Value>) {
    let segs: Vec<&str> = path.split('.').collect();
    let mut cur = root;
    for seg in &segs[..segs.len() - 1] {
        if !cur.get(*seg).is_some_and(Value::is_object) {
            cur.insert((*seg).to_string(), Value::Object(Map::new()));
        }
        let Some(Value::Object(next)) = cur.get_mut(*seg) else {
            return;
        };
        cur = next;
    }
    let last = segs[segs.len() - 1];
    match value {
        None | Some(Value::Null) => {
            cur.shift_remove(last);
        }
        Some(v) => {
            cur.insert(last.to_string(), v);
        }
    }
}

/// The value at the dotted `path` of `root`, or `None` when a segment is not a map or is missing.
pub fn get_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(root, |o, k| o.as_object().and_then(|m| m.get(k)))
}

fn get_path_mut<'a>(root: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.')
        .try_fold(root, |o, k| o.as_object_mut().and_then(|m| m.get_mut(k)))
}

/// The key lists of the places a secret pattern names in `node`: a `*` segment expands to each key the map holds there, and a
/// wildcard-free segment names one key only when the map holds it (CFG-SEC-016).
pub fn concrete_keys(node: &Value, segs: &[&str], prefix: &[String]) -> Vec<Vec<String>> {
    let Some((head, rest)) = segs.split_first() else {
        return vec![prefix.to_vec()];
    };
    let Value::Object(map) = node else {
        return Vec::new();
    };
    let keys: Vec<&String> = if *head == "*" {
        map.keys().collect()
    } else {
        map.get_key_value(*head)
            .map(|(k, _)| k)
            .into_iter()
            .collect()
    };
    keys.into_iter()
        .flat_map(|k| {
            let mut next = prefix.to_vec();
            next.push(k.clone());
            concrete_keys(&map[k], rest, &next)
        })
        .collect()
}

/// Set each override at its key path; a value that parses to nothing removes the key so the schema default applies.
pub fn apply_isolation(tree: &mut Map<String, Value>, overrides: &Overrides) {
    for (name, text) in overrides {
        let Some(path) = override_path(name) else {
            continue;
        };
        let value = if YAML_VALUED.contains(&name.as_str()) {
            parse_yaml(text).unwrap_or_else(|_| Value::String(text.clone()))
        } else {
            Value::String(text.clone())
        };
        set_path(tree, path, Some(value));
    }
}

/// One problem of the pipeline: the key's dotted path (an array entry as `path[index]`) and the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathIssue {
    pub path: String,
    pub message: String,
}

const PLACEHOLDER: &str = r"\$\{([A-Z0-9_]+)(?::-([^}]*))?\}";

/// One issue per `${NAME}` or `${NAME:-default}` placeholder in a string value: no placeholder is ever substituted, so every
/// settings write refuses one (CFG-ENV-011).
// @spec CFG-ENV-011
pub fn placeholder_issues(raw: &Value, path: &str) -> Vec<PathIssue> {
    match raw {
        Value::String(s) => compiled(PLACEHOLDER)
            .captures_iter(s)
            .filter_map(Result::ok)
            .map(|c| PathIssue {
                path: path.to_string(),
                message: format!(
                    "uses the placeholder ${{{}}}; {} (${{...}} is not supported in the settings and no environment variable is substituted; there is no escape, so to keep this text literal write the name in lower-case or reword it)",
                    &c[1],
                    if SECRET_PATHS.contains(&path) { "set the credential through its masked field on the Settings screen or with mise run config:secret" } else { "write the value as a literal" }
                ),
            })
            .collect(),
        Value::Array(items) => items.iter().enumerate().flat_map(|(i, v)| placeholder_issues(v, &format!("{path}[{i}]"))).collect(),
        Value::Object(map) => map.iter().flat_map(|(k, v)| placeholder_issues(v, &if path.is_empty() { k.clone() } else { format!("{path}.{k}") })).collect(),
        _ => Vec::new(),
    }
}

/// Drop the keys written with no value (`port:` is null) at any depth, so the schema default applies (CFG-LOAD-002).
// @spec CFG-LOAD-002
pub fn coerce_empty_numbers(raw: &Value) -> Value {
    match raw {
        Value::Array(items) => Value::Array(items.iter().map(coerce_empty_numbers).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), coerce_empty_numbers(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Keys present in `raw` that the schema node does not define (typos, retired settings), array entries as `path[index].key`.
/// A key is judged by the schema and not by a parsed tree, which cannot show a key whose value parsed to nothing.
pub fn unknown_keys_in(raw: &Value, node: &Node, path: &str) -> Vec<String> {
    match (&node.kind, raw) {
        (Kind::Array { item, .. }, Value::Array(items)) => items
            .iter()
            .enumerate()
            .flat_map(|(i, v)| unknown_keys_in(v, item, &format!("{path}[{i}]")))
            .collect(),
        (Kind::Object { fields, catchall }, Value::Object(map)) => {
            let mut out = Vec::new();
            for (k, v) in map {
                let here = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                match fields.iter().find(|(name, _)| name == k) {
                    Some((_, child)) => out.extend(unknown_keys_in(v, child, &here)),
                    None if catchall.is_some() => {}
                    None => out.push(here),
                }
            }
            out
        }
        (Kind::Record { value, .. }, Value::Object(map)) => map
            .iter()
            .flat_map(|(k, v)| {
                unknown_keys_in(
                    v,
                    value,
                    &if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    },
                )
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// A schema problem's path as the pipeline writes it: the segments joined by dots.
pub fn join_path(path: &[Seg]) -> String {
    path.iter()
        .map(|s| match s {
            Seg::Key(k) => k.clone(),
            Seg::Idx(i) => i.to_string(),
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// The pipeline on a YAML settings text: YAML parse, the placeholder check, null dropping, the discarding of any value the text
/// holds at a secret path, schema validation, then the merge of `secrets` and the isolation `overrides`. Returns the result as
/// JSON: `{ok: true, config, raw, ignoredSecrets, unmergedSecrets}` or `{ok: false, kind, issues, raw, ignoredSecrets, unmergedSecrets}`.
// @spec CFG-LOAD-001, CFG-LOAD-007, CFG-ENV-011, CFG-SEC-002, CFG-SEC-004, CFG-SEC-011, CFG-SEC-016, CFG-SEC-017, CFG-ISO-007
pub fn parse_config_text(text: &str, secrets: &Map<String, Value>, overrides: &Overrides) -> Value {
    let fail = |kind: &str, issues: Vec<PathIssue>, raw: Value, ignored: Vec<String>| json!({"ok": false, "kind": kind, "issues": issues.iter().map(|i| json!({"path": i.path, "message": i.message})).collect::<Vec<_>>(), "raw": raw, "ignoredSecrets": ignored, "unmergedSecrets": []});
    let parsed = match parse_yaml(text) {
        Ok(v) => v,
        Err(e) => {
            return fail(
                "syntax",
                vec![PathIssue {
                    path: String::new(),
                    message: e.message(),
                }],
                Value::Null,
                Vec::new(),
            );
        }
    };
    let placeholders = placeholder_issues(&parsed, "");
    if !placeholders.is_empty() {
        return fail("placeholder", placeholders, Value::Null, Vec::new());
    }
    let mut raw = coerce_empty_numbers(&parsed);
    let mut ignored = Vec::new();
    if raw.is_object() {
        for p in SECRET_PATHS {
            let segs: Vec<&str> = p.split('.').collect();
            for keys in concrete_keys(&raw, &segs, &[]) {
                let path = keys.join(".");
                if get_path(&raw, &path).is_some_and(|v| v != "") {
                    ignored.push(path.clone());
                }
                let parent = keys[..keys.len() - 1].join(".");
                if let Some(Value::Object(m)) = get_path_mut(&mut raw, &parent) {
                    m.shift_remove(&keys[keys.len() - 1]);
                }
            }
        }
    }
    let mut tree = raw.clone();
    if let Value::Object(map) = &mut tree {
        apply_isolation(map, overrides);
    }
    let (value, issues) = parse_node(config_schema(), Some(&tree));
    if !issues.is_empty() {
        return fail(
            "schema",
            issues
                .iter()
                .map(|i| PathIssue {
                    path: join_path(&i.path),
                    message: i.message.clone(),
                })
                .collect(),
            raw,
            ignored,
        );
    }
    let mut config = value.unwrap_or(Value::Null);
    let mut unmerged = Vec::new();
    for (p, v) in secrets {
        let Some(pattern) = secret_path_of(p) else {
            continue;
        };
        let Some(text) = v.as_str().filter(|t| !t.is_empty()) else {
            continue;
        };
        if pattern.contains('*') {
            let parent = p
                .split('.')
                .take(p.split('.').count() - 1)
                .collect::<Vec<_>>()
                .join(".");
            if !get_path(&config, &parent).is_some_and(Value::is_object) {
                unmerged.push(p.clone());
                continue;
            }
        }
        if let Value::Object(map) = &mut config {
            set_path(map, p, Some(Value::String(text.to_string())));
        }
    }
    json!({"ok": true, "config": config, "raw": raw, "ignoredSecrets": ignored, "unmergedSecrets": unmerged})
}
