//! The settings editor's engine: reads a section of the stored settings as a list of keys with their source, and applies edited
//! values to the section's stored document (module-contract MOD-CFG-*). The settings store validates and writes the result
//! (settings-store STORE-SET-002). The schema is the form: every key and bound here comes from the schema's own description.

use serde_json::{Map, Value, json};

use crate::pipeline::{ISOLATION_OVERRIDES, coerce_empty_numbers, get_path};
use crate::presentation::presentation;
use crate::schema::engine::parse_node;
use crate::schema::node::{Kind, Node, NumCheck, StrCheck};
use crate::schema::sections::{SECRET_PATHS, config_schema, section_node};
use crate::secrets::{is_secret_prefix, secret_path_matches, secret_path_of};
use crate::yaml::{dump_yaml, parse_yaml};

fn num(n: f64) -> Value {
    if n.fract() == 0.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

/// The help of the key at `path` (dotted from the config root) or of a property of an array-of-objects key's items, which the
/// walk reaches as `<array key>.<property>` (CFG-PRES-008, CFG-PRES-009).
fn help_at(path: &[String]) -> Option<String> {
    let keys = &presentation()["keys"];
    if let Some(h) = keys
        .get(path.join("."))
        .and_then(|k| k.get("help"))
        .and_then(Value::as_str)
    {
        return Some(h.to_string());
    }
    let (last, rest) = path.split_last()?;
    keys.get(rest.join("."))
        .and_then(|k| k.get("items"))
        .and_then(|i| i.get(last))
        .and_then(|i| i.get("help"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Whether the node is a parse of nothing that succeeds: a key a section may leave out.
fn absent_ok(node: &Node) -> bool {
    parse_node(node, None).1.is_empty()
}

fn json_schema_of(node: &Node, path: &[String], element: bool) -> Value {
    let mut out = Map::new();
    match &node.kind {
        Kind::Object { fields, .. } => {
            let mut props = Map::new();
            let mut required = Vec::new();
            for (k, v) in fields {
                let mut p = path.to_vec();
                p.push((*k).to_string());
                props.insert((*k).to_string(), json_schema_of(v, &p, false));
                if !absent_ok(v) {
                    required.push(json!(k));
                }
            }
            out.insert("type".into(), json!("object"));
            out.insert("properties".into(), Value::Object(props));
            if !required.is_empty() {
                out.insert("required".into(), Value::Array(required));
            }
        }
        Kind::Str(checks) => {
            out.insert("type".into(), json!("string"));
            for c in checks {
                match c {
                    StrCheck::Min(n) => {
                        out.insert("minLength".into(), json!(n));
                    }
                    StrCheck::Max(n) => {
                        out.insert("maxLength".into(), json!(n));
                    }
                    _ => {}
                }
            }
        }
        Kind::Num { int, checks } => {
            out.insert(
                "type".into(),
                json!(if *int { "integer" } else { "number" }),
            );
            for c in checks {
                let (key, v) = match *c {
                    NumCheck::Gte(n) => ("minimum", n),
                    NumCheck::Gt(n) => ("exclusiveMinimum", n),
                    NumCheck::Lte(n) => ("maximum", n),
                    NumCheck::Lt(n) => ("exclusiveMaximum", n),
                };
                out.insert(key.into(), num(v));
            }
        }
        Kind::Bool => {
            out.insert("type".into(), json!("boolean"));
        }
        Kind::Enum(options) => {
            out.insert("type".into(), json!("string"));
            out.insert("enum".into(), json!(options));
        }
        Kind::Array { item, min } => {
            out.insert("type".into(), json!("array"));
            out.insert("items".into(), json_schema_of(item, path, true));
            if let Some(n) = min.filter(|n| *n > 0) {
                out.insert("minItems".into(), json!(n));
            }
        }
        Kind::Record { value, .. } => {
            let mut p = path.to_vec();
            p.push("*".into());
            out.insert(
                "properties".into(),
                json!({"*": json_schema_of(value, &p, false)}),
            );
        }
        Kind::OwnerSources => {}
    }
    let (value, found) = parse_node(node, None);
    if let (true, Some(d)) = (found.is_empty(), value)
        && !d.is_object()
    {
        out.insert("default".into(), d);
    }
    if !matches!(node.kind, Kind::Object { .. })
        && !element
        && let Some(h) = help_at(path)
    {
        out.insert("description".into(), json!(h));
    }
    let dotted = path.join(".");
    if !element && secret_path_of(&dotted).is_some() {
        out.insert("x-secret".into(), json!(true));
    }
    if !element
        && presentation()["keys"]
            .get(&dotted)
            .and_then(|k| k.get("sensitive"))
            .is_some_and(|s| !s.is_null())
    {
        out.insert("x-sensitive".into(), json!(true));
    }
    Value::Object(out)
}

fn no_section(section: &str) -> crate::error::CoreError {
    crate::error::CoreError::new("plain", format!("no such config section: {section}"))
}

/// JSON Schema for the section at `section`, generated from its schema; secret keys carry `"x-secret": true`, sensitive keys
/// `"x-sensitive": true`, and each key's `description` is its presentation help.
// @spec MOD-CFG-001, MOD-CFG-002, CFG-PRES-008, CFG-PRES-009, CFG-PRES-010
pub fn section_json_schema(section: &str) -> Result<Value, crate::error::CoreError> {
    let node = section_node(section).ok_or_else(|| no_section(section))?;
    let path: Vec<String> = section.split('.').map(str::to_string).collect();
    Ok(json_schema_of(node, &path, false))
}

struct Leaf {
    key: String,
    path: Vec<String>,
    secret: bool,
}

fn leaf_at<'a>(root: &'a Node, keys: &[&str]) -> Option<&'a Node> {
    let mut cur = root;
    for key in keys {
        let Kind::Object { fields, .. } = &cur.kind else {
            return None;
        };
        cur = &fields.iter().find(|(n, _)| n == key)?.1;
    }
    Some(cur)
}

/// The keys of a section: every scalar or array under it, named by its dotted path relative to the section.
fn leaves_of(section: &str) -> Result<Vec<Leaf>, crate::error::CoreError> {
    let segs: Vec<String> = section.split('.').map(str::to_string).collect();
    let root = section_node(section).ok_or_else(|| no_section(section))?;
    let mut out = Vec::new();
    walk(root, &mut Vec::new(), &segs, &mut out);
    Ok(out)
}

fn walk(node: &'static Node, rel: &mut Vec<String>, segs: &[String], out: &mut Vec<Leaf>) {
    if let Kind::Object { fields, .. } = &node.kind {
        for (k, v) in fields {
            rel.push((*k).to_string());
            walk(v, rel, segs, out);
            rel.pop();
        }
        return;
    }
    let mut path = segs.to_vec();
    path.extend(rel.iter().cloned());
    let key = if rel.is_empty() {
        segs[segs.len() - 1].clone()
    } else {
        rel.join(".")
    };
    let secret = secret_path_of(&path.join(".")).is_some();
    out.push(Leaf {
        key,
        path: path.clone(),
        secret,
    });
    // the credentials of a map's entries (CFG-SEC-016): `servers.*.token` is a leaf beside the map itself
    if let Kind::Record { value, .. } = &node.kind {
        let dotted = path.join(".");
        for p in SECRET_PATHS {
            if !p.starts_with(&format!("{dotted}.*.")) {
                continue;
            }
            let parts: Vec<&str> = p.split('.').collect();
            let rest = &parts[path.len() + 1..];
            if leaf_at(value, rest).is_some() {
                let mut key_parts = rel.clone();
                key_parts.push("*".into());
                key_parts.extend(rest.iter().map(|s| (*s).to_string()));
                out.push(Leaf {
                    key: key_parts.join("."),
                    path: parts.iter().map(|s| (*s).to_string()).collect(),
                    secret: true,
                });
            }
        }
    }
}

/// The keys of a section as dotted paths from the config root.
// @spec CFG-PRES-001, CFG-PRES-004
pub fn section_key_paths(section: &str) -> Result<Vec<String>, crate::error::CoreError> {
    Ok(leaves_of(section)?
        .into_iter()
        .map(|l| l.path.join("."))
        .collect())
}

/// The presentation table joined for one section: its own entry and `keys`, a map from each key's relative name to its entry.
// @spec MOD-CFG-019, MOD-CFG-020, MOD-CFG-021, MOD-CFG-022, CFG-PRES-010
pub fn section_presentation(section: &str) -> Result<Value, crate::error::CoreError> {
    let leaves = leaves_of(section)?;
    let table = presentation();
    let mut head = table["sections"]
        .get(section)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut keys = Map::new();
    for l in &leaves {
        if let Some(k) = table["keys"].get(l.path.join(".")) {
            keys.insert(l.key.clone(), k.clone());
        }
    }
    head.insert("keys".into(), Value::Object(keys));
    Ok(Value::Object(head))
}

/// The secret keys of a section, relative to the section like the keys of `read_section`.
// @spec MOD-CFG-002
pub fn section_secrets(section: &str) -> Result<Vec<String>, crate::error::CoreError> {
    Ok(leaves_of(section)?
        .into_iter()
        .filter(|l| l.secret)
        .map(|l| l.key)
        .collect())
}

fn unknown_by_schema(raw: &Value, node: &Node, path: &str) -> Vec<String> {
    match (&node.kind, raw) {
        (Kind::Object { fields, .. }, Value::Object(map)) => map
            .iter()
            .flat_map(|(k, v)| {
                let here = format!("{path}.{k}");
                match fields.iter().find(|(n, _)| n == k) {
                    Some((_, child)) => unknown_by_schema(v, child, &here),
                    None => vec![here],
                }
            })
            .collect(),
        (Kind::Array { item, .. }, Value::Array(items)) => items
            .iter()
            .enumerate()
            .flat_map(|(i, v)| unknown_by_schema(v, item, &format!("{path}[{i}]")))
            .collect(),
        _ => Vec::new(),
    }
}

fn override_name_of(path: &str) -> Option<&'static str> {
    ISOLATION_OVERRIDES
        .iter()
        .find(|(_, p)| *p == path)
        .map(|(n, _)| *n)
}

/// One YAML scalar or collection as text, never folded and never multi-line for a scalar.
fn dump(value: &Value) -> String {
    if let Value::String(s) = value
        && s.contains(['\r', '\n'])
    {
        return serde_json::to_string(s).expect("a string encodes");
    }
    dump_yaml(value).trim_end_matches('\n').to_string()
}

/// The effective configuration of a stored tree: the schema's parse when the tree validates, else the stored tree itself.
fn effective_of(tree: &Value) -> Value {
    let mut t = coerce_empty_numbers(tree);
    if let (Value::Object(map), Kind::Object { fields, .. }) = (&mut t, &config_schema().kind) {
        for (name, _) in fields {
            if map.get(*name).is_none_or(Value::is_null) {
                map.insert((*name).to_string(), Value::Object(Map::new()));
            }
        }
    }
    let (value, issues) = parse_node(config_schema(), Some(&t));
    if issues.is_empty() {
        value.unwrap_or(t)
    } else {
        t
    }
}

fn path_of<'a>(root: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter()
        .try_fold(root, |o, k| o.as_object().and_then(|m| m.get(k)))
}

/// Reads one section of the stored settings `tree` (the settings store's sections nested as the schema nests them, sparse): each
/// key's source and effective value, the stored keys the schema does not know, and for each secret only whether `secrets_set`
/// names it. `running` says which units run with each isolation override.
// @spec MOD-CFG-004, MOD-CFG-005, MOD-CFG-006, MOD-CFG-018
pub fn read_section(
    tree: &Value,
    section: &str,
    secrets_set: &[String],
    running: &Map<String, Value>,
) -> Result<Value, crate::error::CoreError> {
    let effective = effective_of(tree);
    let mut keys = Map::new();
    for leaf in leaves_of(section)? {
        let dotted = leaf.path.join(".");
        if leaf.secret {
            match leaf.path.iter().position(|s| s == "*") {
                None => {
                    keys.insert(leaf.key.clone(), json!({"editable": false, "secret": true, "set": secrets_set.iter().any(|p| secret_path_matches(p, &dotted))}));
                }
                Some(star) => {
                    let head = &leaf.path[..star];
                    let tail = &leaf.path[star + 1..];
                    let rel = &leaf.key[..leaf.key.find('*').unwrap_or(0)];
                    if let Some(Value::Object(entries)) = path_of(tree, head) {
                        for name in entries.keys() {
                            let mut full: Vec<String> = head.to_vec();
                            full.push(name.clone());
                            full.extend(tail.iter().cloned());
                            let mut rel_key = vec![name.clone()];
                            rel_key.extend(tail.iter().cloned());
                            keys.insert(format!("{rel}{}", rel_key.join(".")), json!({"editable": false, "secret": true, "set": secrets_set.contains(&full.join("."))}));
                        }
                    }
                }
            }
            continue;
        }
        let stored = path_of(tree, &leaf.path).filter(|v| !v.is_null());
        let mut info = Map::new();
        info.insert(
            "source".into(),
            json!(if stored.is_some() {
                "literal"
            } else {
                "default"
            }),
        );
        info.insert("editable".into(), json!(true));
        if let Some(v) = path_of(&effective, &leaf.path) {
            info.insert("value".into(), v.clone());
        }
        if let Some(s) = stored {
            info.insert("raw".into(), json!(dump(s)));
        }
        if let Some(name) = override_name_of(&dotted) {
            let by = running.get(name).cloned().unwrap_or_else(|| json!([]));
            info.insert(
                "isolation".into(),
                json!({"name": name, "overriddenBy": by}),
            );
        }
        keys.insert(leaf.key.clone(), Value::Object(info));
    }
    let raw = get_path(tree, section);
    let unknown = match (raw, section_node(section)) {
        (Some(r), Some(node)) => unknown_by_schema(r, node, section),
        _ => Vec::new(),
    };
    Ok(json!({"keys": keys, "unknown": unknown}))
}

/// A dotted path with `[i]` list indexes as segments of their own: `a.b[0].c` is `["a", "b", 0, "c"]`. An empty name is no
/// segment (`a..b` is `["a", "b"]`), and an index wider than 64 bits is the widest one, which no list has.
pub fn path_segments(path: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for part in path.split('.') {
        let Some(open) = part.find('[') else {
            if !part.is_empty() {
                out.push(json!(part));
            }
            continue;
        };
        let (name, rest) = part.split_at(open);
        let mut indexes = Vec::new();
        let mut ok = true;
        let mut cur = rest;
        while let Some(stripped) = cur.strip_prefix('[') {
            match stripped.split_once(']') {
                Some((n, tail)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
                    indexes.push(n.parse::<u64>().unwrap_or(u64::MAX));
                    cur = tail;
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || !cur.is_empty() {
            out.push(json!(part));
            continue;
        }
        if !name.is_empty() {
            out.push(json!(name));
        }
        out.extend(indexes.into_iter().map(|i| json!(i)));
    }
    out
}

/// The key a problem at `path` is reset through: the path before its first list index (a list is reset whole).
pub fn reset_path_of(path: &str) -> &str {
    path.split('[').next().unwrap_or(path)
}

fn set_at(root: &mut Map<String, Value>, segs: &[String], value: Value) {
    let mut cur = root;
    for s in &segs[..segs.len() - 1] {
        if !cur.get(s).is_some_and(Value::is_object) {
            cur.insert(s.clone(), Value::Object(Map::new()));
        }
        let Some(Value::Object(next)) = cur.get_mut(s) else {
            return;
        };
        cur = next;
    }
    cur.insert(segs[segs.len() - 1].clone(), value);
}

/// Removes the key or list entry at `segs`, and every mapping the removal leaves empty.
fn remove_at(node: &mut Value, segs: &[Value]) {
    let Some((head, rest)) = segs.split_first() else {
        return;
    };
    match (node, head) {
        (Value::Array(items), Value::Number(n)) => {
            let Some(i) = n.as_u64().map(|i| i as usize) else {
                return;
            };
            if rest.is_empty() {
                if i < items.len() {
                    items.remove(i);
                }
            } else if let Some(child) = items.get_mut(i) {
                remove_at(child, rest);
            }
        }
        (Value::Object(map), Value::String(key)) => {
            if rest.is_empty() {
                map.shift_remove(key);
                return;
            }
            if let Some(child) = map.get_mut(key) {
                remove_at(child, rest);
                if child.as_object().is_some_and(Map::is_empty) {
                    map.shift_remove(key);
                }
            }
        }
        _ => {}
    }
}

/// Applies `values` (key of the section, relative as `read_section` names it, to its new value) and `remove` (dotted paths from the
/// config root under the section, a key the schema does not define included) to the section's stored document in `tree`. Returns
/// `{ok: true, doc, warnings}` or `{ok: false, issues}`. The whole configuration is validated by the settings store's write.
// @spec MOD-CFG-009, MOD-CFG-010, MOD-CFG-011, MOD-CFG-015
pub fn apply_section(
    tree: &Value,
    section: &str,
    values: &Map<String, Value>,
    remove: &[String],
    secrets_set: &[String],
    running: &Map<String, Value>,
) -> Result<Value, crate::error::CoreError> {
    let info = read_section(tree, section, secrets_set, running)?;
    let info = info["keys"].as_object().cloned().unwrap_or_default();
    let leaves = leaves_of(section)?;
    let by_key = |k: &str| leaves.iter().find(|l| l.key == k);
    let mut issues: Vec<Value> = Vec::new();
    for (key, value) in values {
        match info.get(key) {
            None => issues.push(json!({"path": key, "message": format!("not a key of section {section}")})),
            Some(k) if k["editable"] != json!(true) => issues.push(json!({"path": key, "message": "a secret; credentials are written through the secret route, not here"})),
            Some(_) if value.is_null() => issues.push(json!({"path": key, "message": "a value is required"})),
            _ => {}
        }
    }
    for path in remove {
        if path != section && !path.starts_with(&format!("{section}.")) {
            issues.push(
                json!({"path": path, "message": format!("not a path under section {section}")}),
            );
        } else if secret_path_of(reset_path_of(path)).is_some() {
            issues.push(json!({"path": path, "message": "a secret; credentials are cleared through the secret route, not here"}));
        }
    }
    if !issues.is_empty() {
        return Ok(json!({"ok": false, "issues": issues}));
    }

    let segs: Vec<String> = section.split('.').map(str::to_string).collect();
    let mut doc: Option<Value> = path_of(tree, &segs).cloned();
    for path in remove {
        if path == section {
            doc = None;
            continue;
        }
        if let Some(d) = doc.as_mut() {
            remove_at(d, &path_segments(&path[section.len() + 1..]));
        }
    }
    let mut edited: Vec<&Leaf> = Vec::new();
    for (key, value) in values {
        let Some(leaf) = by_key(key) else { continue };
        let rel = &leaf.path[segs.len()..];
        if rel.is_empty() {
            doc = Some(value.clone());
        } else {
            if !doc.as_ref().is_some_and(Value::is_object) {
                doc = Some(Value::Object(Map::new()));
            }
            if let Some(Value::Object(m)) = doc.as_mut() {
                set_at(m, rel, value.clone());
            }
        }
        edited.push(leaf);
    }

    let mut warnings: Vec<String> = Vec::new();
    for leaf in &edited {
        let Some(iso) = info.get(&leaf.key).and_then(|k| k.get("isolation")) else {
            continue;
        };
        let by: Vec<&str> = iso["overriddenBy"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if !by.is_empty() {
            warnings.push(format!(
                "{}: {} {} running isolated with {}, so the new value applies only after {} started again without isolation",
                leaf.path.join("."),
                by.join(", "),
                if by.len() == 1 { "is" } else { "are" },
                iso["name"].as_str().unwrap_or(""),
                if by.len() == 1 {
                    "it is"
                } else {
                    "they are"
                },
            ));
        }
    }
    if section == "logging" && !edited.is_empty() {
        warnings.push("logging: the dashboard reads these keys when it starts, so it picks the change up at its next start".to_string());
    }
    if section == "dashboard" && !edited.is_empty() {
        warnings.push("dashboard: the dashboard reads these keys when it starts, so the change applies at its next start".to_string());
        let ports: Vec<&&Leaf> = edited
            .iter()
            .filter(|l| l.key == "port" || l.key == "lan_port")
            .collect();
        if !ports.is_empty() {
            let describe = |l: &&&Leaf| {
                let v = values
                    .get(&l.key)
                    .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                    .unwrap_or_default();
                format!("{} {v}", if l.key == "port" { "port" } else { "LAN port" })
            };
            warnings.push(format!(
                "dashboard: the dashboard's page address changes to {} once it is restarted",
                ports.iter().map(describe).collect::<Vec<_>>().join(" and ")
            ));
        }
    }
    let doc = match doc {
        None => Value::Null,
        Some(Value::Object(m)) if m.is_empty() => Value::Null,
        Some(d) => d,
    };
    Ok(json!({"ok": true, "doc": doc, "warnings": warnings}))
}

/// The node a value set at `path` must satisfy (a key's own, or a list's element for `key[i]`), or why nothing can be set there on
/// its own.
pub fn settable_node(path: &str) -> Result<&'static Node, String> {
    let (key, entry) = match path.rfind('[') {
        Some(open)
            if path.ends_with(']')
                && path[open + 1..path.len() - 1]
                    .bytes()
                    .all(|b| b.is_ascii_digit())
                && open + 1 < path.len() - 1 =>
        {
            (&path[..open], true)
        }
        _ => (path, false),
    };
    if key.contains('[') {
        return Err("an entry inside a list entry cannot be set on its own: reset the list, or edit it on the Settings screen".into());
    }
    if secret_path_of(key).is_some() || is_secret_prefix(key) {
        return Err("a credential: set it through its masked field on the Settings screen".into());
    }
    let node = if key.is_empty() {
        None
    } else {
        section_node(key)
    };
    let Some(node) = node else {
        return Err("not a setting of this build".into());
    };
    if entry {
        let Kind::Array { item, .. } = &node.kind else {
            return Err("not a list".into());
        };
        if matches!(
            item.kind,
            Kind::Object { .. } | Kind::Array { .. } | Kind::Record { .. }
        ) {
            return Err("a list entry that is not a single value cannot be set on its own: reset the list, or edit it on the Settings screen".into());
        }
        return Ok(item);
    }
    if matches!(node.kind, Kind::Object { .. }) {
        return Err("a section, not a key: set its keys one at a time".into());
    }
    Ok(node)
}

/// True when a value its schema accepts can be set at `path` on its own.
pub fn can_set_key(path: &str) -> bool {
    settable_node(path).is_ok()
}

/// What an operator typed for the key at `path`, as the value to set: the text read as YAML when that satisfies the key's schema
/// (`3000` a number, `[a, b]` a list), else the text itself.
pub fn input_value(path: &str, input: &str) -> Value {
    let schema = settable_node(path).ok();
    let Ok(parsed) = parse_yaml(input) else {
        return Value::String(input.to_string());
    };
    let ok = |node: &Node, v: &Value| parse_node(node, Some(v)).1.is_empty();
    if let Some(node) = schema {
        if ok(node, &parsed) {
            return parsed;
        }
        if ok(node, &Value::String(input.to_string())) {
            return Value::String(input.to_string());
        }
    }
    if parsed.is_null() {
        Value::String(input.to_string())
    } else {
        parsed
    }
}
