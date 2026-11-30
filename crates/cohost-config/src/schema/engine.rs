//! Interprets a `Node` over a JSON value: applies the defaults, checks the bounds and the rules, and returns the normalized
//! value and the problems in the order, with the paths and with the wording of the zod schema this replaces (CORE-SCH-005).

use serde_json::{Map, Value};

use super::node::{Kind, Node, NumCheck, Pre, StrCheck, compiled};

/// One step of a problem's path: an object key or a list index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seg {
    Key(String),
    Idx(usize),
}

impl Seg {
    pub fn to_json(&self) -> Value {
        match self {
            Seg::Key(k) => Value::String(k.clone()),
            Seg::Idx(i) => Value::from(*i),
        }
    }
}

/// One problem: where it is, what kind of fault it is (zod's issue code) and the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub code: &'static str,
    pub path: Vec<Seg>,
    pub message: String,
}

type Rel = Vec<(Vec<Seg>, String)>;

const EARS_SOURCE_TAG_MESSAGE: &str =
    "must be all or a list of source names matching [a-z][a-z0-9-]{0,31}";
const EARS_SOURCE_TAG: &str = r"^[a-z][a-z0-9-]{0,31}$";

/// Parse `input` (absent for `None`) with `node`: the normalized value, absent when the node is optional and was absent, and
/// the problems found.
pub fn parse_node(node: &Node, input: Option<&Value>) -> (Option<Value>, Vec<Issue>) {
    let mut issues = Vec::new();
    let mut path = Vec::new();
    let value = parse(node, input, &mut path, &mut issues);
    (value, issues)
}

fn type_name(v: Option<&Value>) -> &'static str {
    match v {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn js_falsy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => !b,
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::String(s)) => s.is_empty(),
        _ => false,
    }
}

/// A number as JavaScript writes it in a message.
fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn add(issues: &mut Vec<Issue>, code: &'static str, path: &[Seg], message: String) {
    issues.push(Issue {
        code,
        path: path.to_vec(),
        message,
    });
}

fn invalid_type(issues: &mut Vec<Issue>, path: &[Seg], expected: &str, received: &'static str) {
    add(
        issues,
        "invalid_type",
        path,
        format!("Invalid input: expected {expected}, received {received}"),
    );
}

fn enum_message(options: &[&str]) -> String {
    format!(
        "Invalid option: expected one of {}",
        options
            .iter()
            .map(|o| format!("\"{o}\""))
            .collect::<Vec<_>>()
            .join("|")
    )
}

fn parse(
    node: &Node,
    input: Option<&Value>,
    path: &mut Vec<Seg>,
    issues: &mut Vec<Issue>,
) -> Option<Value> {
    let replaced;
    let mut v = input;
    match &node.pre {
        Pre::None => {}
        Pre::EmptyIsAbsent => {
            if matches!(v, Some(Value::String(s)) if s.is_empty()) {
                v = None;
            }
        }
        Pre::Falsy(def) => {
            if js_falsy(v) {
                replaced = def.clone();
                v = Some(&replaced);
            }
        }
        Pre::Nullish(def) => {
            if matches!(v, None | Some(Value::Null)) {
                replaced = def.clone();
                v = Some(&replaced);
            }
        }
        Pre::FalsyIsAbsent => {
            if js_falsy(v) {
                v = None;
            }
        }
        Pre::BlankOrNonString => {
            if !matches!(v, Some(Value::String(s)) if !s.trim().is_empty()) {
                v = None;
            }
        }
    }
    let Some(value) = v else {
        if let Some(d) = &node.default {
            return Some(d.clone());
        }
        if node.prefault {
            return parse_present(node, &Value::Object(Map::new()), path, issues);
        }
        if node.optional {
            return None;
        }
        match &node.kind {
            Kind::Enum(options) => add(issues, "invalid_value", path, enum_message(options)),
            Kind::Str(_) => invalid_type(issues, path, "string", "undefined"),
            Kind::Num { .. } => invalid_type(issues, path, "number", "undefined"),
            Kind::Bool => invalid_type(issues, path, "boolean", "undefined"),
            Kind::Array { .. } => invalid_type(issues, path, "array", "undefined"),
            Kind::Record { .. } => invalid_type(issues, path, "record", "undefined"),
            Kind::Object { .. } => invalid_type(issues, path, "object", "undefined"),
            Kind::OwnerSources => {}
        }
        return None;
    };
    parse_present(node, value, path, issues)
}

fn parse_present(
    node: &Node,
    value: &Value,
    path: &mut Vec<Seg>,
    issues: &mut Vec<Issue>,
) -> Option<Value> {
    let before = issues.len();
    let mut out = match &node.kind {
        Kind::Str(checks) => parse_str(checks, node.num_hint, value, path, issues),
        Kind::Num { int, checks } => parse_num(*int, checks, value, path, issues),
        Kind::Bool => {
            if !value.is_boolean() {
                invalid_type(issues, path, "boolean", type_name(Some(value)));
            }
            value.clone()
        }
        Kind::Enum(options) => {
            if !matches!(value, Value::String(s) if options.contains(&s.as_str())) {
                add(issues, "invalid_value", path, enum_message(options));
            }
            value.clone()
        }
        Kind::Array { item, min } => {
            let Value::Array(items) = value else {
                invalid_type(issues, path, "array", type_name(Some(value)));
                return Some(value.clone());
            };
            let mut out = Vec::with_capacity(items.len());
            for (i, it) in items.iter().enumerate() {
                path.push(Seg::Idx(i));
                out.push(parse(item, Some(it), path, issues).unwrap_or(Value::Null));
                path.pop();
            }
            if let Some(n) = min
                && items.len() < *n
            {
                add(
                    issues,
                    "too_small",
                    path,
                    format!("Too small: expected array to have >={n} items"),
                );
            }
            Value::Array(out)
        }
        Kind::Record {
            key_regex,
            value: item,
        } => {
            let Value::Object(map) = value else {
                invalid_type(issues, path, "record", type_name(Some(value)));
                return Some(value.clone());
            };
            let re = compiled(key_regex);
            let mut out = Map::new();
            for (k, v) in map {
                path.push(Seg::Key(k.clone()));
                if !re.is_match(k).unwrap_or(false) {
                    add(
                        issues,
                        "invalid_key",
                        path,
                        "Invalid key in record".to_string(),
                    );
                } else if let Some(parsed) = parse(item, Some(v), path, issues) {
                    out.insert(k.clone(), parsed);
                }
                path.pop();
            }
            Value::Object(out)
        }
        Kind::Object { fields, catchall } => {
            let Value::Object(map) = value else {
                invalid_type(issues, path, "object", type_name(Some(value)));
                return Some(value.clone());
            };
            let mut out = Map::new();
            for (name, child) in fields {
                path.push(Seg::Key((*name).to_string()));
                if let Some(parsed) = parse(child, map.get(*name), path, issues) {
                    out.insert((*name).to_string(), parsed);
                }
                path.pop();
            }
            if let Some(extra) = catchall {
                for (k, v) in map {
                    if fields.iter().any(|(n, _)| n == k) {
                        continue;
                    }
                    path.push(Seg::Key(k.clone()));
                    if let Some(parsed) = parse(extra, Some(v), path, issues) {
                        out.insert(k.clone(), parsed);
                    }
                    path.pop();
                }
            }
            Value::Object(out)
        }
        Kind::OwnerSources => parse_owner_sources(value, path, issues),
    };
    // A transform runs only when nothing failed; a rule runs unless a problem of the kind that stops zod's checks (a wrong
    // type, a value outside an enum, a key outside a record's pattern) was found below it. A bound or a format that failed
    // does not stop it.
    if issues.len() == before
        && let Some(post) = node.post
    {
        let mut rel = Rel::new();
        out = post(out, &mut rel);
        for (p, message) in rel {
            let mut full = path.clone();
            full.extend(p);
            issues.push(Issue {
                code: "custom",
                path: full,
                message,
            });
        }
    }
    let stopped = issues[before..]
        .iter()
        .any(|i| matches!(i.code, "invalid_type" | "invalid_value" | "invalid_key"));
    if !stopped && let Some(rule) = node.rule {
        let mut rel = Rel::new();
        rule(out.clone(), &mut rel);
        for (p, message) in rel {
            let mut full = path.clone();
            full.extend(p);
            issues.push(Issue {
                code: "custom",
                path: full,
                message,
            });
        }
    }
    Some(out)
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn parse_str(
    checks: &[StrCheck],
    num_hint: Option<&str>,
    value: &Value,
    path: &[Seg],
    issues: &mut Vec<Issue>,
) -> Value {
    let Value::String(s) = value else {
        match (value, num_hint) {
            (Value::Number(_), Some(hint)) => add(issues, "invalid_type", path, hint.to_string()),
            _ => invalid_type(issues, path, "string", type_name(Some(value))),
        }
        // zod runs the length checks on any value that has a length: an array too short for `min` fails them too.
        if let Value::Array(items) = value {
            for check in checks {
                match check {
                    StrCheck::Min(n) if items.len() < *n => add(
                        issues,
                        "too_small",
                        path,
                        format!("Too small: expected array to have >={n} items"),
                    ),
                    StrCheck::Max(n) if items.len() > *n => add(
                        issues,
                        "too_big",
                        path,
                        format!("Too big: expected array to have <={n} items"),
                    ),
                    _ => {}
                }
            }
        }
        return value.clone();
    };
    for check in checks {
        match check {
            StrCheck::Min(n) if utf16_len(s) < *n => add(
                issues,
                "too_small",
                path,
                format!("Too small: expected string to have >={n} characters"),
            ),
            StrCheck::Max(n) if utf16_len(s) > *n => add(
                issues,
                "too_big",
                path,
                format!("Too big: expected string to have <={n} characters"),
            ),
            StrCheck::Regex(pattern, message)
                if !compiled(pattern).is_match(s).unwrap_or(false) =>
            {
                add(issues, "invalid_format", path, (*message).to_string())
            }
            StrCheck::RegexOrEmpty(pattern, message)
                if !s.is_empty() && !compiled(pattern).is_match(s).unwrap_or(false) =>
            {
                add(issues, "custom", path, (*message).to_string())
            }
            StrCheck::Fn(f, message) if !f(s) => {
                add(issues, "custom", path, (*message).to_string())
            }
            _ => {}
        }
    }
    value.clone()
}

fn parse_num(
    int: bool,
    checks: &[NumCheck],
    value: &Value,
    path: &[Seg],
    issues: &mut Vec<Issue>,
) -> Value {
    let Value::Number(n) = value else {
        invalid_type(issues, path, "number", type_name(Some(value)));
        return value.clone();
    };
    let x = n.as_f64().unwrap_or(f64::NAN);
    if int && x.fract() != 0.0 {
        invalid_type(issues, path, "int", "number");
        return value.clone();
    }
    for check in checks {
        match *check {
            NumCheck::Gte(m) if x < m => add(
                issues,
                "too_small",
                path,
                format!("Too small: expected number to be >={}", fmt_num(m)),
            ),
            NumCheck::Gt(m) if x <= m => add(
                issues,
                "too_small",
                path,
                format!("Too small: expected number to be >{}", fmt_num(m)),
            ),
            NumCheck::Lte(m) if x > m => add(
                issues,
                "too_big",
                path,
                format!("Too big: expected number to be <={}", fmt_num(m)),
            ),
            NumCheck::Lt(m) if x >= m => add(
                issues,
                "too_big",
                path,
                format!("Too big: expected number to be <{}", fmt_num(m)),
            ),
            _ => {}
        }
    }
    value.clone()
}

fn parse_owner_sources(value: &Value, path: &[Seg], issues: &mut Vec<Issue>) -> Value {
    if value == "all" {
        return Value::String("all".into());
    }
    let Value::Array(items) = value else {
        add(
            issues,
            "custom",
            path,
            "must be all or a list of source names".into(),
        );
        return value.clone();
    };
    for (i, it) in items.iter().enumerate() {
        let mut p = path.to_vec();
        p.push(Seg::Idx(i));
        match it {
            Value::String(s) if compiled(EARS_SOURCE_TAG).is_match(s).unwrap_or(false) => {}
            Value::String(_) => add(issues, "custom", &p, EARS_SOURCE_TAG_MESSAGE.into()),
            other => add(
                issues,
                "custom",
                &p,
                format!(
                    "Invalid input: expected string, received {}",
                    type_name(Some(other))
                ),
            ),
        }
    }
    value.clone()
}
