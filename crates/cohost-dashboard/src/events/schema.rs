//! The zod constructs `packages/bus/src/events.ts` uses, as data, and the one interpreter that reads them. Only the constructs that file
//! uses are here, each with the semantics zod 4 gives it there:
//!
//! - an object reads its members in the schema's order and drops the ones it does not define, or refuses them when strict;
//! - a member that is absent is skipped when optional, takes its default when defaulted and refuses the payload when required;
//!   a member that is present is read by its schema whatever it holds (so `null` is refused by every schema but `unknown`);
//! - a number is finite, and an integer is a safe integer;
//! - a record skips a member named `__proto__` before it reads the member's value, since zod assigns the members and that name sets the
//!   prototype; a plain object does not define the name, so it drops it, and a strict object refuses it;
//! - a union takes the first branch that accepts, a discriminated union the branch its discriminator names.
//!
//! A refusal is the list of issues zod reports, each with its path, in the order zod reports them: every member's issues in the schema's
//! member order, then an unrecognised member of a strict object, then the issues of the object's refinements. zod separates the issues
//! that stop later checks (a wrong type, a value not among the enum's, an unrecognised member, a union that no branch accepts) from the
//! ones of a check on a value of the right type (a bound, a length, a format, an integer outside the safe range): a refinement runs
//! only when no issue of the first kind has been reported by the object it belongs to, and a union with exactly one branch that has
//! none of the first kind reports that branch's issues in place of its own.

use super::envelope::js_number;
use super::json::{Json, Text, number_text};
use serde_json::{Value, json};

/// How an object's member behaves when the payload does not hold it.
pub enum Absent {
    Required,
    Optional,
    Default(Json),
}

pub struct Field {
    pub name: &'static str,
    pub schema: Schema,
    pub absent: Absent,
}

/// A rule over the members an object read (zod's `refine` and `superRefine`): the member each issue it reports is at, in the order
/// zod's refinement reports them; the empty name is the object itself. A rule that passes reports none.
pub type Rule = fn(&[(Text, Json)]) -> Vec<&'static str>;

pub struct ObjectSchema {
    pub fields: Vec<Field>,
    pub strict: bool,
    pub rule: Option<Rule>,
}

pub enum Schema {
    /// `z.string()`.
    Str,
    /// `z.string().min(1)`.
    NonEmptyStr,
    /// `z.uuid({ version: "v4" })`: the 8-4-4-4-12 form, version nibble 4, variant 8, 9, a or b, either case.
    Uuid4,
    /// `z.string().regex(/^[A-Za-z0-9_-]{1,64}$/)`.
    ToolName,
    /// `z.boolean()`.
    Bool,
    /// `z.literal(true)`.
    True,
    /// `z.literal("...")`.
    Lit(&'static str),
    /// `z.enum([...])`.
    Enum(&'static [&'static str]),
    /// `z.number()` with `.int()`, `.min`, `.max` and `.gt` (`.positive()`) as given.
    Num {
        int: bool,
        min: Option<f64>,
        max: Option<f64>,
        gt: Option<f64>,
    },
    /// `z.unknown()`.
    Unknown,
    /// `z.array(item)`, `.nonempty()` when asked.
    Array {
        item: Box<Schema>,
        nonempty: bool,
    },
    /// `z.record(z.string(), value)`.
    Record(Box<Schema>),
    Object(ObjectSchema),
    /// `z.discriminatedUnion(key, options)`: each option is read when the member `key` is the string it is listed under.
    Disc {
        key: &'static str,
        options: Vec<(&'static str, Schema)>,
    },
    /// `z.union(options)`.
    Union(Vec<Schema>),
}

/// One step of the path of an issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathSeg {
    Key(Text),
    Index(usize),
}

/// One issue of a refusal: where in the payload zod reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub path: Vec<PathSeg>,
    /// Whether the issue stops the checks that follow it (see the module's text).
    aborts: bool,
}

impl Issue {
    /// The path as `issue.path.join(".")` writes it.
    pub fn path_text(&self) -> String {
        self.path
            .iter()
            .map(|seg| match seg {
                PathSeg::Index(i) => i.to_string(),
                PathSeg::Key(Text::Utf8(k)) => k.clone(),
                PathSeg::Key(Text::Wide(units)) => String::from_utf16_lossy(units),
            })
            .collect::<Vec<_>>()
            .join(".")
    }
}

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn report(path: &[PathSeg], issues: &mut Vec<Issue>, aborts: bool) {
    issues.push(Issue {
        path: path.to_vec(),
        aborts,
    });
}

impl Schema {
    /// What the schema makes of a value: the value as zod returns it, or every issue zod reports.
    // @spec DSRV-EVT-018, DSRV-EVT-019
    pub fn parse(&self, v: Json) -> Result<Json, Vec<Issue>> {
        let mut issues = Vec::new();
        let out = self.run(v, &mut Vec::new(), &mut issues);
        if issues.is_empty() {
            Ok(out)
        } else {
            Err(issues)
        }
    }

    /// Reads a value, moving what it keeps into the result. The result is the value as far as it was read; it is the result of the
    /// parse only when no issue was added.
    fn run(&self, v: Json, path: &mut Vec<PathSeg>, issues: &mut Vec<Issue>) -> Json {
        match self {
            Schema::Str => match v {
                Json::Str(_) => v,
                _ => refuse(path, issues),
            },
            Schema::NonEmptyStr => match v {
                Json::Str(ref s) => {
                    if s.is_empty() {
                        report(path, issues, false);
                    }
                    v
                }
                _ => refuse_and_measure(v, path, issues),
            },
            Schema::Uuid4 => match v {
                Json::Str(ref s) => {
                    if !s.as_str().is_some_and(is_uuid_v4) {
                        report(path, issues, false);
                    }
                    v
                }
                _ => refuse(path, issues),
            },
            Schema::ToolName => match v {
                Json::Str(ref s) => {
                    if !(s.as_str().is_some_and(is_tool_name) && (1..=64).contains(&s.utf16_len()))
                    {
                        report(path, issues, false);
                    }
                    v
                }
                _ => refuse(path, issues),
            },
            Schema::Bool => match v {
                Json::Bool(_) => v,
                _ => refuse(path, issues),
            },
            Schema::True => match v {
                Json::Bool(true) => v,
                _ => refuse(path, issues),
            },
            Schema::Lit(l) => match v {
                Json::Str(ref s) if s.is(l) => v,
                _ => refuse(path, issues),
            },
            Schema::Enum(values) => match v {
                Json::Str(ref s) if s.as_str().is_some_and(|s| values.contains(&s)) => v,
                _ => refuse(path, issues),
            },
            Schema::Num { int, min, max, gt } => {
                let Json::Num(n) = v else {
                    return refuse(path, issues);
                };
                // A number that is not finite, and an integer schema's non-integer, stop the checks that follow; an integer beyond
                // the safe range does not, so its bound is checked as well.
                if !n.is_finite() || (*int && n.trunc() != n) {
                    return refuse(path, issues);
                }
                if *int && n.abs() > MAX_SAFE_INTEGER {
                    report(path, issues, false);
                }
                if min.is_some_and(|m| n < m) {
                    report(path, issues, false);
                }
                if max.is_some_and(|m| n > m) {
                    report(path, issues, false);
                }
                if gt.is_some_and(|g| n <= g) {
                    report(path, issues, false);
                }
                v
            }
            Schema::Unknown => v,
            Schema::Array { item, nonempty } => {
                let Json::Arr(items) = v else {
                    return refuse_and_measure(v, path, issues);
                };
                if *nonempty && items.is_empty() {
                    report(path, issues, false);
                }
                Json::Arr(
                    items
                        .into_iter()
                        .enumerate()
                        .map(|(i, x)| {
                            path.push(PathSeg::Index(i));
                            let kept = item.run(x, path, issues);
                            path.pop();
                            kept
                        })
                        .collect(),
                )
            }
            Schema::Record(value) => {
                let Json::Obj(members) = v else {
                    return refuse(path, issues);
                };
                Json::Obj(
                    members
                        .into_iter()
                        .filter(|(k, _)| !k.is("__proto__"))
                        .map(|(k, x)| {
                            path.push(PathSeg::Key(k.clone()));
                            let kept = value.run(x, path, issues);
                            path.pop();
                            (k, kept)
                        })
                        .collect(),
                )
            }
            Schema::Object(o) => o.run(v, path, issues),
            Schema::Disc { key, options } => {
                let Json::Obj(_) = v else {
                    return refuse(path, issues);
                };
                let chosen = match v.get(key) {
                    Some(Json::Str(tag)) => options.iter().find(|(name, _)| tag.is(name)),
                    _ => None,
                };
                match chosen {
                    Some((_, schema)) => schema.run(v, path, issues),
                    None => {
                        path.push(PathSeg::Key((*key).into()));
                        let kept = refuse(path, issues);
                        path.pop();
                        kept
                    }
                }
            }
            Schema::Union(options) => {
                let mut input = Some(v);
                let mut failed: Vec<(Json, Vec<Issue>)> = Vec::new();
                for (i, option) in options.iter().enumerate() {
                    let attempt = if i + 1 == options.len() {
                        input.take()
                    } else {
                        input.clone()
                    }
                    .expect("the value is kept until the last option");
                    let mut own = Vec::new();
                    let kept = option.run(attempt, path, &mut own);
                    if own.is_empty() {
                        return kept;
                    }
                    failed.push((kept, own));
                }
                let mut open = failed
                    .into_iter()
                    .filter(|(_, own)| own.iter().all(|i| !i.aborts));
                match (open.next(), open.next()) {
                    (Some((kept, own)), None) => {
                        issues.extend(own);
                        kept
                    }
                    _ => refuse(path, issues),
                }
            }
        }
    }

    /// The schema as data, as `describe` of `golden/events.mts` writes a zod schema: what a test holds the crate's catalog to, so that
    /// it cannot lag the TypeScript schemas it was written from.
    pub fn describe(&self) -> Value {
        match self {
            Schema::Str => json!({"kind": "string"}),
            Schema::NonEmptyStr => json!({"kind": "string", "min": 1}),
            Schema::Uuid4 => json!({"kind": "string", "format": "uuid", "version": "v4"}),
            Schema::ToolName => json!({"kind": "string", "regex": TOOL_NAME_SOURCE}),
            Schema::Bool => json!({"kind": "boolean"}),
            Schema::True => json!({"kind": "literal", "values": [true]}),
            Schema::Lit(l) => json!({"kind": "literal", "values": [l]}),
            Schema::Enum(values) => json!({"kind": "enum", "values": values}),
            Schema::Num { int, min, max, gt } => {
                let mut checks: Vec<Value> = Vec::new();
                if *int {
                    checks.push(json!(["int"]));
                }
                for (name, bound) in [("min", min), ("max", max), ("gt", gt)] {
                    if let Some(b) = bound {
                        checks.push(json!([name, b]));
                    }
                }
                json!({"kind": "number", "checks": checks})
            }
            Schema::Unknown => json!({"kind": "unknown"}),
            Schema::Array { item, nonempty } => {
                let mut o = json!({"kind": "array", "item": item.describe()});
                if *nonempty {
                    o["min"] = json!(1);
                }
                o
            }
            Schema::Record(value) => {
                json!({"kind": "record", "key": {"kind": "string"}, "value": value.describe()})
            }
            Schema::Object(o) => {
                let fields: Vec<Value> = o
                    .fields
                    .iter()
                    .map(|f| {
                        let absent = match &f.absent {
                            Absent::Required => json!("required"),
                            Absent::Optional => json!("optional"),
                            Absent::Default(Json::Bool(b)) => json!({"default": b}),
                            Absent::Default(_) => json!({"default": null}),
                        };
                        json!({"name": f.name, "absent": absent, "schema": f.schema.describe()})
                    })
                    .collect();
                let rules: Vec<Value> = o.rule.iter().map(|_| json!("rule")).collect();
                json!({"kind": "object", "strict": o.strict, "fields": fields, "rules": rules})
            }
            Schema::Disc { key, options } => {
                let options: Vec<Value> = options.iter().map(|(_, s)| s.describe()).collect();
                json!({"kind": "union", "discriminator": key, "options": options})
            }
            Schema::Union(options) => {
                let options: Vec<Value> = options.iter().map(Schema::describe).collect();
                json!({"kind": "union", "options": options})
            }
        }
    }
}

/// The source of the regular expression of `ToolName` in `events.ts`.
const TOOL_NAME_SOURCE: &str = "^[A-Za-z0-9_-]{1,64}$";

/// A value that is not of the type a minimum-length check is on, refused as every wrong type is. zod runs the length checks of a string
/// and of an array on any value that has a `length` (a string, an array, an object with a member of that name) and reads it as
/// JavaScript's `>=` does, so such a value that is too short has a second issue, a check's.
fn refuse_and_measure(v: Json, path: &[PathSeg], issues: &mut Vec<Issue>) -> Json {
    let too_short = match &v {
        Json::Arr(items) => items.is_empty(),
        Json::Str(s) => s.is_empty(),
        Json::Obj(_) => v
            .get("length")
            .is_some_and(|l| to_number(l).partial_cmp(&1.0).is_none_or(|o| o.is_lt())),
        _ => false,
    };
    report(path, issues, true);
    if too_short {
        report(path, issues, false);
    }
    Json::Null
}

/// The number `Number(value)` makes of a value (ECMAScript ToNumber, with an array or an object first made the text JavaScript makes
/// of it).
fn to_number(v: &Json) -> f64 {
    match v {
        Json::Null => 0.0,
        Json::Bool(b) => f64::from(u8::from(*b)),
        Json::Num(n) => *n,
        Json::Str(s) => s.as_str().map_or(f64::NAN, js_number),
        Json::Arr(_) => js_number(&join(v)),
        Json::Obj(_) => f64::NAN,
    }
}

/// The text `String(value)` makes of a value, for an array's elements.
fn join(v: &Json) -> String {
    match v {
        Json::Null => String::new(),
        Json::Bool(b) => b.to_string(),
        Json::Num(n) => number_text(*n).unwrap_or_else(|| {
            if n.is_nan() {
                "NaN".into()
            } else if *n > 0.0 {
                "Infinity".into()
            } else {
                "-Infinity".into()
            }
        }),
        Json::Str(s) => match s {
            Text::Utf8(s) => s.clone(),
            Text::Wide(u) => String::from_utf16_lossy(u),
        },
        Json::Arr(items) => items.iter().map(join).collect::<Vec<_>>().join(","),
        Json::Obj(_) => "[object Object]".into(),
    }
}

/// An issue at the value being read that stops the checks after it; what is returned stands for the value no one reads again.
fn refuse(path: &[PathSeg], issues: &mut Vec<Issue>) -> Json {
    report(path, issues, true);
    Json::Null
}

impl ObjectSchema {
    fn run(&self, v: Json, path: &mut Vec<PathSeg>, issues: &mut Vec<Issue>) -> Json {
        let Json::Obj(mut input) = v else {
            return refuse(path, issues);
        };
        let first = issues.len();
        let mut out = Vec::with_capacity(self.fields.len());
        for f in &self.fields {
            path.push(PathSeg::Key(f.name.into()));
            match input.iter().position(|(k, _)| k.is(f.name)) {
                Some(at) => {
                    let x = std::mem::replace(&mut input[at].1, Json::Null);
                    out.push((f.name.into(), f.schema.run(x, path, issues)));
                }
                None => match &f.absent {
                    Absent::Required => {
                        report(path, issues, true);
                    }
                    Absent::Optional => {}
                    Absent::Default(d) => out.push((f.name.into(), d.clone())),
                },
            }
            path.pop();
        }
        if self.strict
            && input
                .iter()
                .any(|(k, _)| !self.fields.iter().any(|f| k.is(f.name)))
        {
            report(path, issues, true);
        }
        if let Some(rule) = self.rule
            && issues[first..].iter().all(|i| !i.aborts)
        {
            for member in rule(&out) {
                if !member.is_empty() {
                    path.push(PathSeg::Key(member.into()));
                }
                report(path, issues, false);
                if !member.is_empty() {
                    path.pop();
                }
            }
        }
        Json::Obj(out)
    }
}

fn is_uuid_v4(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            14 => *c == b'4',
            19 => matches!(c, b'8' | b'9' | b'a' | b'b' | b'A' | b'B'),
            _ => c.is_ascii_hexdigit(),
        })
}

fn is_tool_name(s: &str) -> bool {
    s.bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
