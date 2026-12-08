//! The zod constructs `packages/bus/src/events.ts` uses, as data, and the one interpreter that reads them. Only the constructs that file
//! uses are here, each with the semantics zod 4 gives it there:
//!
//! - an object reads its members in the schema's order and drops the ones it does not define, or refuses them when strict;
//! - a member that is absent is skipped when optional, takes its default when defaulted and refuses the payload when required;
//!   a member that is present is read by its schema whatever it holds (so `null` is refused by every schema but `unknown`);
//! - a number is finite, and an integer is a safe integer;
//! - a record drops a member named `__proto__`, since zod assigns the members and that name sets the prototype;
//! - a union takes the first branch that accepts, a discriminated union the branch its discriminator names.

use super::json::Json;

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

/// A rule over the members an object read (zod's `refine` and `superRefine`); true when the object passes.
pub type Rule = fn(&[(String, Json)]) -> bool;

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

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

impl Schema {
    /// What the schema makes of a value: the value as zod returns it, or `None` for a refusal.
    pub fn parse(&self, v: &Json) -> Option<Json> {
        match self {
            Schema::Str => matches!(v, Json::Str(_)).then(|| v.clone()),
            Schema::NonEmptyStr => matches!(v, Json::Str(s) if !s.is_empty()).then(|| v.clone()),
            Schema::Uuid4 => matches!(v, Json::Str(s) if is_uuid_v4(s)).then(|| v.clone()),
            Schema::ToolName => matches!(v, Json::Str(s) if is_tool_name(s)).then(|| v.clone()),
            Schema::Bool => matches!(v, Json::Bool(_)).then(|| v.clone()),
            Schema::True => matches!(v, Json::Bool(true)).then(|| v.clone()),
            Schema::Lit(l) => matches!(v, Json::Str(s) if s == l).then(|| v.clone()),
            Schema::Enum(values) => {
                matches!(v, Json::Str(s) if values.contains(&s.as_str())).then(|| v.clone())
            }
            Schema::Num { int, min, max, gt } => {
                let Json::Num(n) = v else { return None };
                let n = *n;
                let ok = n.is_finite()
                    && (!int || (n.trunc() == n && n.abs() <= MAX_SAFE_INTEGER))
                    && min.is_none_or(|m| n >= m)
                    && max.is_none_or(|m| n <= m)
                    && gt.is_none_or(|g| n > g);
                ok.then(|| v.clone())
            }
            Schema::Unknown => Some(v.clone()),
            Schema::Array { item, nonempty } => {
                let Json::Arr(items) = v else { return None };
                if *nonempty && items.is_empty() {
                    return None;
                }
                items
                    .iter()
                    .map(|x| item.parse(x))
                    .collect::<Option<Vec<_>>>()
                    .map(Json::Arr)
            }
            Schema::Record(value) => {
                let Json::Obj(members) = v else { return None };
                // zod builds the record by assignment, so a member named `__proto__` sets the result's prototype and is not a member of it.
                members
                    .iter()
                    .map(|(k, x)| Some((k, value.parse(x)?)))
                    .collect::<Option<Vec<_>>>()
                    .map(|kept| {
                        Json::Obj(
                            kept.into_iter()
                                .filter(|(k, _)| *k != "__proto__")
                                .map(|(k, x)| (k.clone(), x))
                                .collect(),
                        )
                    })
            }
            Schema::Object(o) => o.parse(v),
            Schema::Disc { key, options } => {
                let Some(Json::Str(tag)) = v.get(key) else {
                    return None;
                };
                options
                    .iter()
                    .find(|(name, _)| name == tag)
                    .and_then(|(_, s)| s.parse(v))
            }
            Schema::Union(options) => options.iter().find_map(|s| s.parse(v)),
        }
    }
}

impl ObjectSchema {
    fn parse(&self, v: &Json) -> Option<Json> {
        let Json::Obj(input) = v else { return None };
        if self.strict
            && input
                .iter()
                .any(|(k, _)| !self.fields.iter().any(|f| f.name == k))
        {
            return None;
        }
        let mut out = Vec::with_capacity(self.fields.len());
        for f in &self.fields {
            match input.iter().find(|(k, _)| k == f.name) {
                Some((_, x)) => out.push((f.name.to_owned(), f.schema.parse(x)?)),
                None => match &f.absent {
                    Absent::Required => return None,
                    Absent::Optional => {}
                    Absent::Default(d) => out.push((f.name.to_owned(), d.clone())),
                },
            }
        }
        if self.rule.is_some_and(|rule| !rule(&out)) {
            return None;
        }
        Some(Json::Obj(out))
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
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
