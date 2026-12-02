//! The description of one setting or group of settings: a `Node` is data, interpreted by the engine and walked by the
//! generators of the JSON Schema and the TypeScript types.

use fancy_regex::Regex;
use serde_json::Value;

use super::engine::Seg;

/// What happens to the input before the node parses it (zod's `preprocess`).
#[derive(Clone)]
pub enum Pre {
    None,
    /// `""` is the same as absent, so the default applies (`str(def)`, CFG-SCH-024).
    EmptyIsAbsent,
    /// A falsy input (absent, null, `""`, `0`, `false`) is replaced by this value (`v || x`).
    Falsy(Value),
    /// Null or absent is replaced by this value (`v == null ? x : v`).
    Nullish(Value),
    /// A falsy input is absent (`v || undefined`).
    FalsyIsAbsent,
    /// A string that is blank after trimming, or anything that is not a string, is absent (`vision.prompt`).
    BlankOrNonString,
}

pub type Post = fn(Value, &mut Vec<(Vec<Seg>, String)>) -> Value;

#[derive(Clone)]
pub enum StrCheck {
    Min(usize),
    Max(usize),
    Regex(&'static str, &'static str),
    RegexOrEmpty(&'static str, &'static str),
    /// A predicate and the message when it fails.
    Fn(fn(&str) -> bool, &'static str),
    /// A check that names its own problem, and the message the generated schema carries for it.
    Told(fn(&str) -> Option<&'static str>, &'static str),
}

#[derive(Clone, Copy)]
pub enum NumCheck {
    Gte(f64),
    Lte(f64),
    Gt(f64),
    Lt(f64),
}

#[derive(Clone)]
pub enum Kind {
    Str(Vec<StrCheck>),
    Num {
        int: bool,
        checks: Vec<NumCheck>,
    },
    Bool,
    Enum(&'static [&'static str]),
    Array {
        item: Box<Node>,
        min: Option<usize>,
    },
    Record {
        key_regex: &'static str,
        value: Box<Node>,
    },
    Object {
        fields: Vec<(&'static str, Node)>,
        catchall: Option<Box<Node>>,
    },
    /// `tools.owner_sources`: the word `all` or a list of source names (CFG-SCH-082).
    OwnerSources,
}

#[derive(Clone)]
pub struct Node {
    pub kind: Kind,
    pub pre: Pre,
    pub default: Option<Value>,
    pub prefault: bool,
    pub optional: bool,
    pub post: Option<Post>,
    /// A rule over the parsed value, run only when it parsed without a problem (zod's `superRefine`).
    pub rule: Option<Post>,
    /// A short description for the generated documentation: the setting's section it belongs to is its path; unused by validation.
    pub name: Option<&'static str>,
    /// The message for a number given where a string is expected (a Discord id written without quotes, CFG-SCH-040).
    pub num_hint: Option<&'static str>,
}

fn node(kind: Kind) -> Node {
    Node {
        kind,
        pre: Pre::None,
        default: None,
        prefault: false,
        optional: false,
        post: None,
        rule: None,
        name: None,
        num_hint: None,
    }
}

pub fn string() -> Node {
    node(Kind::Str(Vec::new()))
}
/// `str(def)`: a string where `""` means the default.
pub fn str_def(def: &str) -> Node {
    string()
        .pre(Pre::EmptyIsAbsent)
        .default(Value::String(def.into()))
}
pub fn int() -> Node {
    node(Kind::Num {
        int: true,
        checks: Vec::new(),
    })
}
pub fn num() -> Node {
    node(Kind::Num {
        int: false,
        checks: Vec::new(),
    })
}
pub fn boolean() -> Node {
    node(Kind::Bool)
}
pub fn choice(options: &'static [&'static str]) -> Node {
    node(Kind::Enum(options))
}
/// An enum where a falsy input means `def` (`preprocess(v => v || def, z.enum(...))`).
pub fn choice_or(options: &'static [&'static str], def: &str) -> Node {
    choice(options).pre(Pre::Falsy(Value::String(def.into())))
}
pub fn array(item: Node) -> Node {
    node(Kind::Array {
        item: Box::new(item),
        min: None,
    })
}
pub fn record(key_regex: &'static str, value: Node) -> Node {
    node(Kind::Record {
        key_regex,
        value: Box::new(value),
    })
}
pub fn object(fields: Vec<(&'static str, Node)>) -> Node {
    node(Kind::Object {
        fields,
        catchall: None,
    })
}
pub fn owner_sources() -> Node {
    node(Kind::OwnerSources)
}

impl Node {
    pub fn num_hint(mut self, message: &'static str) -> Self {
        self.num_hint = Some(message);
        self
    }
    pub fn pre(mut self, pre: Pre) -> Self {
        self.pre = pre;
        self
    }
    pub fn default(mut self, value: Value) -> Self {
        self.default = Some(value);
        self
    }
    /// An absent object is parsed as `{}`, so its keys take their defaults (zod's `prefault({})`).
    pub fn prefault(mut self) -> Self {
        self.prefault = true;
        self
    }
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
    pub fn post(mut self, post: Post) -> Self {
        self.post = Some(post);
        self
    }
    pub fn rule(mut self, rule: Post) -> Self {
        self.rule = Some(rule);
        self
    }
    pub fn catchall(mut self, node: Node) -> Self {
        if let Kind::Object { catchall, .. } = &mut self.kind {
            *catchall = Some(Box::new(node));
        }
        self
    }
    pub fn min_items(mut self, n: usize) -> Self {
        if let Kind::Array { min, .. } = &mut self.kind {
            *min = Some(n);
        }
        self
    }
    fn num_check(mut self, c: NumCheck) -> Self {
        if let Kind::Num { checks, .. } = &mut self.kind {
            checks.push(c);
        }
        self
    }
    fn str_check(mut self, c: StrCheck) -> Self {
        if let Kind::Str(checks) = &mut self.kind {
            checks.push(c);
        }
        self
    }
    /// A lower bound: at least `n` characters of a string, or a number at least `n`.
    pub fn min(self, n: f64) -> Self {
        if matches!(self.kind, Kind::Str(_)) {
            self.str_check(StrCheck::Min(n as usize))
        } else {
            self.num_check(NumCheck::Gte(n))
        }
    }
    pub fn max(self, n: f64) -> Self {
        if matches!(self.kind, Kind::Str(_)) {
            self.str_check(StrCheck::Max(n as usize))
        } else {
            self.num_check(NumCheck::Lte(n))
        }
    }
    pub fn gt(self, n: f64) -> Self {
        self.num_check(NumCheck::Gt(n))
    }
    pub fn lt(self, n: f64) -> Self {
        self.num_check(NumCheck::Lt(n))
    }
    pub fn positive(self) -> Self {
        self.gt(0.0)
    }
    pub fn nonnegative(self) -> Self {
        self.min(0.0)
    }
    pub fn regex(self, pattern: &'static str, message: &'static str) -> Self {
        self.str_check(StrCheck::Regex(pattern, message))
    }
    /// A pattern that an empty string also satisfies (`v === "" || re.test(v)`).
    pub fn regex_or_empty(self, pattern: &'static str, message: &'static str) -> Self {
        self.str_check(StrCheck::RegexOrEmpty(pattern, message))
    }
    pub fn check(self, f: fn(&str) -> bool, message: &'static str) -> Self {
        self.str_check(StrCheck::Fn(f, message))
    }
    /// A check that returns the problem of a text, `None` for none; `message` is the one the generated schema carries.
    pub fn told(self, f: fn(&str) -> Option<&'static str>, message: &'static str) -> Self {
        self.str_check(StrCheck::Told(f, message))
    }
}

/// A compiled pattern, cached by the pattern text.
pub fn compiled(pattern: &str) -> &'static Regex {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, &'static Regex>>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .expect("pattern cache lock");
    if let Some(re) = cache.get(pattern) {
        return re;
    }
    let re: &'static Regex = Box::leak(Box::new(
        Regex::new(pattern).expect("a schema pattern compiles"),
    ));
    cache.insert(pattern.to_string(), re);
    re
}
