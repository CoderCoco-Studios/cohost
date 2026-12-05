//! Interprets a `Node` over a JSON value: applies the defaults, checks the bounds and the rules, and returns the normalized
//! value and the problems in the order, with the paths and with the wording of the zod schema this replaces (CORE-SCH-005).

use serde_json::{Map, Value};

use super::node::{Kind, Node, NumCheck, Pre, StrCheck, compiled};
use crate::json_text::holds_unpaired_surrogate;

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
/// The largest whole number a double holds exactly, JavaScript's `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Parse `input` (absent for `None`) with `node`: the normalized value, absent when the node is optional and was absent, and
/// the problems found.
pub fn parse_node(node: &Node, input: Option<&Value>) -> (Option<Value>, Vec<Issue>) {
    let mut issues = Vec::new();
    let mut path = Vec::new();
    let value = parse(node, input, &mut path, &mut issues);
    (value, issues)
}

/// The marker texts of the numbers JSON text cannot write, each with the name JavaScript gives the number. A value tree holds
/// such a number as its marker, and so does the JSON that crosses the napi boundary (CORE-BND-001).
const NON_FINITE: [(&str, &str); 3] = [
    ("\u{0}number:Infinity", "Infinity"),
    ("\u{0}number:-Infinity", "-Infinity"),
    ("\u{0}number:NaN", "NaN"),
];

/// The value that holds `x` in a tree: the JSON number, or the marker of a number that is not finite.
pub fn number_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or_else(
        || {
            let i = if x.is_nan() { 2 } else { usize::from(x < 0.0) };
            Value::String(NON_FINITE[i].0.to_string())
        },
        Value::Number,
    )
}

/// The name of the number that is not finite which `v` holds (`Infinity`, `-Infinity`, `NaN`), or `None` for any other value.
pub fn non_finite_name(v: &Value) -> Option<&'static str> {
    let Value::String(s) = v else { return None };
    NON_FINITE.iter().find(|(m, _)| m == s).map(|(_, n)| *n)
}

fn type_name(v: Option<&Value>) -> &'static str {
    if let Some(name) = v.and_then(non_finite_name) {
        return name;
    }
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
        Some(Value::String(s)) => s.is_empty() || v.and_then(non_finite_name) == Some("NaN"),
        _ => false,
    }
}

/// A number as JavaScript writes it in a message (`Number.prototype.toString`): the shortest digits that read back as the
/// number, in plain form from 1e-6 up to 1e21 and in exponent form (`1e+21`, `1.5e-7`) outside.
pub fn fmt_num(n: f64) -> String {
    if n == 0.0 {
        return "0".to_string();
    }
    if !n.is_finite() {
        return type_name(Some(&number_value(n))).to_string();
    }
    // Rust's exponent form holds the same shortest digits: `1.5e-7` is the digits 15 with the point after the first.
    let text = format!("{:e}", n.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let point = exponent.parse::<i32>().unwrap_or(0) + 1;
    let count = digits.len() as i32;
    let body = if (1..=21).contains(&point) {
        if count <= point {
            format!("{digits}{}", "0".repeat((point - count) as usize))
        } else {
            format!(
                "{}.{}",
                &digits[..point as usize],
                &digits[point as usize..]
            )
        }
    } else if (-5..=0).contains(&point) {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let sign = if point > 0 { '+' } else { '-' };
        let rest = if count > 1 {
            format!(".{}", &digits[1..])
        } else {
            String::new()
        };
        format!("{}{rest}e{sign}{}", &digits[..1], (point - 1).abs())
    };
    if n < 0.0 { format!("-{body}") } else { body }
}

/// The problem of a text that holds an unpaired UTF-16 surrogate (CFG-SCH-120).
pub const UNPAIRED_SURROGATE: &str = "holds an unpaired UTF-16 surrogate, which is not valid text";

/// Whether a problem stops the rules of the objects around it, as it stops zod's checks: a wrong type, a value outside an
/// enum, a key outside a record's pattern, and a text that is not valid text.
fn stops(issue: &Issue) -> bool {
    matches!(issue.code, "invalid_type" | "invalid_value" | "invalid_key")
        || issue.message == UNPAIRED_SURROGATE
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
            if !matches!(v, Some(Value::String(s)) if !s.trim().is_empty())
                || v.and_then(non_finite_name).is_some()
            {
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
                // @spec CFG-SCH-121
                if holds_unpaired_surrogate(k) || !re.is_match(k).unwrap_or(false) {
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
    // A transform runs only when nothing failed; a rule runs unless a problem of the kind that stops zod's checks (`stops`)
    // was found below it. A bound or a format that failed does not stop it.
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
    let stopped = issues[before..].iter().any(stops);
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
    let number = value.is_number() || non_finite_name(value).is_some();
    let (Value::String(s), false) = (value, number) else {
        match num_hint {
            Some(hint) if number => add(issues, "invalid_type", path, hint.to_string()),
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
    // @spec CFG-SCH-120
    if holds_unpaired_surrogate(s) {
        add(issues, "custom", path, UNPAIRED_SURROGATE.to_string());
        return value.clone();
    }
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
            StrCheck::Told(f, _) => {
                if let Some(problem) = f(s) {
                    add(issues, "custom", path, problem.to_string());
                }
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
    // A whole number is held exactly only within this range, and a value outside it is reported before the key's own bounds.
    if int && x > MAX_SAFE_INTEGER {
        add(
            issues,
            "too_big",
            path,
            format!(
                "Too big: expected int to be <={}",
                fmt_num(MAX_SAFE_INTEGER)
            ),
        );
    }
    if int && x < -MAX_SAFE_INTEGER {
        add(
            issues,
            "too_small",
            path,
            format!(
                "Too small: expected int to be >={}",
                fmt_num(-MAX_SAFE_INTEGER)
            ),
        );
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
            Value::String(_) if non_finite_name(it).is_none() => {
                add(issues, "custom", &p, EARS_SOURCE_TAG_MESSAGE.into())
            }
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
