//! Reading YAML text into a JSON value (the settings pipeline's first step, CFG-LOAD-001).

use std::collections::HashSet;
use std::fmt;

use serde::de::{
    DeserializeSeed, EnumAccess, Error as _, MapAccess, SeqAccess, VariantAccess, Visitor,
};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::schema::engine::number_value;

/// Where a YAML text fails to parse: the line and column, 1-based. The reason is left out on purpose: a parser's message can
/// quote the source line, which may hold a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YamlError {
    pub line: usize,
    pub column: usize,
}

impl YamlError {
    /// The message the pipeline reports (`not valid YAML at line 3, column 5`).
    pub fn message(&self) -> String {
        if self.line == 0 {
            "not valid YAML".to_string()
        } else {
            format!(
                "not valid YAML at line {}, column {}",
                self.line, self.column
            )
        }
    }
}

/// Parse YAML text. An empty text, or one of only comments, is `null`.
pub fn parse_yaml(text: &str) -> Result<Value, YamlError> {
    if text
        .lines()
        .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
    {
        return Ok(Value::Null);
    }
    let mut text = std::borrow::Cow::Borrowed(text);
    let mut joined: Vec<(usize, usize)> = Vec::new();
    loop {
        let error = match serde_yaml_ng::from_str::<Read>(&text) {
            Ok(Read(value)) => return Ok(value),
            Err(error) => error,
        };
        let (line, column) = error.location().map_or((0, 0), |l| (l.line(), l.column()));
        // The scanner refuses the escape of half a surrogate pair. Where the other half follows, the two are one character:
        // the scalar is rewritten with it and the text read again.
        if error.to_string().contains(BAD_ESCAPE)
            && let Some(rewritten) = join_surrogate_pairs(&text, line, column, &mut joined)
        {
            text = std::borrow::Cow::Owned(rewritten);
            continue;
        }
        // A joined pair is two columns shorter than the two escapes it was written as.
        let shift = joined
            .iter()
            .filter(|(l, c)| *l == line && *c <= column)
            .count()
            * (PAIR_WIDTH - JOINED_WIDTH);
        return Err(YamlError {
            line,
            column: column + shift,
        });
    }
}

/// The scanner's words for an escape that names no character, which the escape of half a surrogate pair is.
const BAD_ESCAPE: &str = "found invalid Unicode character escape code";
/// The columns of a surrogate pair written as two escapes (`\uD83D\uDE00`) and as one (`\U0001F600`).
const PAIR_WIDTH: usize = 12;
const JOINED_WIDTH: usize = 10;

/// Whether `c` ends a line for the YAML scanner, whose columns the reported position counts.
fn is_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// The byte offset of a 1-based line and column of `text`, as the YAML scanner counts them.
fn offset_of(text: &str, line: usize, column: usize) -> Option<usize> {
    let (mut at_line, mut at_column) = (1, 1);
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if (at_line, at_column) == (line, column) {
            return Some(i);
        }
        if is_break(c) {
            if c == '\r' && chars.peek().is_some_and(|(_, n)| *n == '\n') {
                chars.next();
            }
            (at_line, at_column) = (at_line + 1, 1);
        } else {
            at_column += 1;
        }
    }
    None
}

/// The value of the four hexadecimal digits of a `\u` escape that starts at byte `at` (the backslash), when `in_range`
/// holds for it.
fn surrogate_at(text: &str, at: usize, in_range: fn(u32) -> bool) -> Option<u32> {
    let escape = text.get(at..at + 6)?;
    let digits = escape.strip_prefix("\\u")?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16)
        .ok()
        .filter(|v| in_range(*v))
}

/// `text` with each escaped surrogate pair (`\uD83D\uDE00`) of one double-quoted scalar written as the escape of its
/// character (`\U0001F600`): the scalar in which the scanner refused the escape whose digits are at `line` and `column`,
/// from that escape to the scalar's end. `None` when no pair starts there. Each rewrite is added to `joined` by its line
/// and the column its escape ends at.
fn join_surrogate_pairs(
    text: &str,
    line: usize,
    column: usize,
    joined: &mut Vec<(usize, usize)>,
) -> Option<String> {
    let high = |v: u32| (0xD800..0xDC00).contains(&v);
    let low = |v: u32| (0xDC00..0xE000).contains(&v);
    let start = offset_of(text, line, column)?.checked_sub(2)?;
    surrogate_at(text, start, high)?;
    surrogate_at(text, start + 6, low)?;

    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..start]);
    let (mut at_line, mut at_column) = (line, column - 2);
    let (mut i, mut escaped) = (start, false);
    while let Some(c) = text[i..].chars().next() {
        if !escaped {
            if c == '"' {
                break;
            }
            if let (Some(h), Some(l)) =
                (surrogate_at(text, i, high), surrogate_at(text, i + 6, low))
            {
                let scalar = 0x10000 + ((h - 0xD800) << 10) + (l - 0xDC00);
                out.push_str(&format!("\\U{scalar:08X}"));
                at_column += JOINED_WIDTH;
                joined.push((at_line, at_column));
                i += PAIR_WIDTH;
                continue;
            }
        }
        // A backslash escapes the character after it, which may be a quote or a second backslash.
        escaped = !escaped && c == '\\';
        let width = if c == '\r' && text[i + 1..].starts_with('\n') {
            2
        } else {
            c.len_utf8()
        };
        if is_break(c) {
            (at_line, at_column) = (at_line + 1, 1);
        } else {
            at_column += 1;
        }
        out.push_str(&text[i..i + width]);
        i += width;
    }
    out.push_str(&text[i..]);
    Some(out)
}

/// A YAML value read as JSON. A whole number wider than 64 bits is the nearest double, as a number with a fraction is; a
/// number that is not finite (`.inf`, `.nan`) is its marker text, so it stays a number the schema refuses and is never an
/// absent value (CORE-BND-001); a tag is dropped and its value kept; a scalar key is written as its text, and a key that
/// is a list or a map has no JSON form.
// @spec CORE-BND-001
struct Read(Value);

impl<'de> Deserialize<'de> for Read {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ReadVisitor).map(Read)
    }
}

struct ReadVisitor;

impl<'de> Visitor<'de> for ReadVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any YAML value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_i128<E>(self, v: i128) -> Result<Value, E> {
        Ok(number_value(v as f64))
    }
    fn visit_u128<E>(self, v: u128) -> Result<Value, E> {
        Ok(number_value(v as f64))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(number_value(v))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_string()))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(ReadVisitor)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Read(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        // A key written twice is refused. Two keys are the same key when they are the same value of the same kind: the
        // number 1 and the text "1" are two keys that share a name, and the later one is kept.
        let mut seen = HashSet::new();
        let mut out = serde_json::Map::new();
        while let Some(key) = map.next_key_seed(KeyVisitor)? {
            if !seen.insert((key.kind, key.same)) {
                return Err(A::Error::custom("a key written twice"));
            }
            let Read(value) = map.next_value()?;
            out.insert(key.text, value);
        }
        Ok(Value::Object(out))
    }
    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<Value, A::Error> {
        let (_tag, contents) = data.variant::<String>()?;
        contents.newtype_variant::<Read>().map(|Read(v)| v)
    }
}

/// The kind of scalar a key is, which with its value tells two keys apart.
#[derive(PartialEq, Eq, Hash)]
enum KeyKind {
    Null,
    Bool,
    Number,
    Text,
}

/// A mapping key: its kind, the text it is written as in JSON, and the text that is the same for two keys of that kind
/// exactly when they hold the same value.
struct Key {
    kind: KeyKind,
    text: String,
    same: String,
}

impl Key {
    fn new(kind: KeyKind, text: String) -> Self {
        Key {
            kind,
            same: text.clone(),
            text,
        }
    }
    /// A key that is a number with a fraction or an exponent, or a whole number wider than 64 bits. Zero and negative zero
    /// are one value with two texts.
    fn float(v: f64) -> Self {
        let text = |v: f64| serde_yaml_ng::Number::from(v).to_string();
        Key {
            kind: KeyKind::Number,
            text: text(v),
            same: text(v + 0.0),
        }
    }
}

struct KeyVisitor;

impl<'de> DeserializeSeed<'de> for KeyVisitor {
    type Value = Key;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Key, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl Visitor<'_> for KeyVisitor {
    type Value = Key;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a scalar key")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Key, E> {
        Ok(Key::new(KeyKind::Bool, v.to_string()))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Key, E> {
        Ok(Key::new(KeyKind::Number, v.to_string()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Key, E> {
        Ok(Key::new(KeyKind::Number, v.to_string()))
    }
    fn visit_i128<E>(self, v: i128) -> Result<Key, E> {
        Ok(Key::float(v as f64))
    }
    fn visit_u128<E>(self, v: u128) -> Result<Key, E> {
        Ok(Key::float(v as f64))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Key, E> {
        Ok(Key::float(v))
    }
    fn visit_str<E>(self, v: &str) -> Result<Key, E> {
        Ok(Key::new(KeyKind::Text, v.to_string()))
    }
    fn visit_unit<E>(self) -> Result<Key, E> {
        Ok(Key::new(KeyKind::Null, "null".to_string()))
    }
}

fn is_number_like(s: &str) -> bool {
    let t = s.strip_prefix(['+', '-']).unwrap_or(s);
    if matches!(t, ".inf" | ".Inf" | ".INF" | ".nan" | ".NaN" | ".NAN") {
        return true;
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(digits) = t.strip_prefix(prefix) {
            return !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
        }
    }
    let (mantissa, exp) = match t.find(['e', 'E']) {
        Some(i) => (&t[..i], Some(&t[i + 1..])),
        None => (t, None),
    };
    if let Some(e) = exp {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        if e.is_empty() || !e.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    let (int, frac) = mantissa
        .split_once('.')
        .map_or((mantissa, None), |(a, b)| (a, Some(b)));
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    match frac {
        None => !int.is_empty() && digits(int),
        Some(f) => digits(int) && digits(f) && !(int.is_empty() && f.is_empty()),
    }
}

/// Whether a string must be quoted to read back as the same string.
fn needs_quotes(s: &str) -> bool {
    if s.is_empty()
        || s.starts_with(char::is_whitespace)
        || s.ends_with(char::is_whitespace)
        || s.chars()
            .any(|c| (c.is_control() && c != '\t') || c == '\u{2028}' || c == '\u{2029}')
    {
        return true;
    }
    if matches!(
        s,
        "null"
            | "Null"
            | "NULL"
            | "~"
            | "true"
            | "True"
            | "TRUE"
            | "false"
            | "False"
            | "FALSE"
            | "-"
            | "?"
            | ":"
    ) || is_number_like(s)
    {
        return true;
    }
    if s.starts_with([
        '[', ']', '{', '}', ',', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`',
    ]) || s.starts_with("- ")
        || s.starts_with("? ")
        || s.starts_with(": ")
        || s.starts_with("-\t")
        || s.starts_with("?\t")
        || s.starts_with(":\t")
        || s.starts_with('\u{feff}')
        || is_document_marker(s)
    {
        return true;
    }
    s.contains(": ")
        || s.contains(":\t")
        || s.contains(" #")
        || s.contains("\t#")
        || s.ends_with(':')
}

/// Whether a line starts with `---` or `...` alone or before a space or a tab, which at the start of a line ends or begins a
/// document.
fn is_document_marker(line: &str) -> bool {
    ["---", "..."].iter().any(|marker| {
        line.strip_prefix(marker)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    })
}

fn quote(s: &str) -> String {
    if s.contains('"') && !s.contains('\'') && !s.chars().any(char::is_control) {
        return format!("'{s}'");
    }
    let mut out = serde_json::to_string(s).expect("a string encodes");
    // JSON leaves the next line, line separator and paragraph separator as they are; inside a YAML double-quoted scalar each is a line break.
    if out.contains(['\u{85}', '\u{2028}', '\u{2029}']) {
        out = out
            .replace('\u{85}', "\\N")
            .replace('\u{2028}', "\\L")
            .replace('\u{2029}', "\\P");
    }
    out
}

fn scalar(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            let text = n.to_string();
            // JavaScript writes a large or small exponent as `1e+21`.
            if let Some((m, e)) = text.split_once(['e', 'E']) {
                format!(
                    "{m}e{}{}",
                    if e.starts_with('-') { "" } else { "+" },
                    e.trim_start_matches('+')
                )
            } else {
                text
            }
        }
        Value::String(s) => {
            if needs_quotes(s) {
                quote(s)
            } else {
                s.clone()
            }
        }
        _ => unreachable!("a collection is not a scalar"),
    }
}

/// Whether a string is written as a scalar (plain or quoted) and not as a literal block: one with no line break, or one a block cannot
/// carry back exactly (a control character other than the line feed, a carriage return, a first line that starts with a space or tab, or
/// nothing but blank lines).
fn is_scalar_text(s: &str) -> bool {
    if !s.contains('\n') {
        return true;
    }
    let first = s.lines().find(|l| !l.is_empty());
    s.chars()
        .any(|c| (c.is_control() && c != '\n') || c == '\u{2028}' || c == '\u{2029}')
        || first.is_none_or(|l| l.starts_with([' ', '\t']))
}

fn dump_into(v: &Value, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    match v {
        Value::Object(map) if map.is_empty() => out.push_str("{}\n"),
        Value::Array(items) if items.is_empty() => out.push_str("[]\n"),
        Value::Object(map) => {
            let inline_first = !out.ends_with('\n');
            for (i, (k, val)) in map.iter().enumerate() {
                if i > 0 || !inline_first {
                    out.push_str(&pad);
                }
                out.push_str(&if needs_quotes(k) { quote(k) } else { k.clone() });
                out.push(':');
                dump_value_after_key(val, indent, out);
            }
        }
        Value::Array(items) => {
            let inline_first = !out.ends_with('\n');
            for (i, val) in items.iter().enumerate() {
                if i > 0 || !inline_first {
                    out.push_str(&pad);
                }
                out.push_str("- ");
                match val {
                    Value::Object(m) if !m.is_empty() => dump_into(val, indent + 2, out),
                    Value::Array(a) if !a.is_empty() => dump_into(val, indent + 2, out),
                    Value::String(s) if !is_scalar_text(s) => block_scalar(s, indent + 2, out),
                    other => {
                        out.push_str(&if other.is_object() {
                            "{}".into()
                        } else if other.is_array() {
                            "[]".into()
                        } else {
                            scalar(other)
                        });
                        out.push('\n');
                    }
                }
            }
        }
        other => {
            out.push_str(&scalar(other));
            out.push('\n');
        }
    }
}

/// A multi-line string as a literal block scalar whose chomping indicator keeps the text's trailing newlines: `|-` for none, `|` for
/// one, `|+` for more, so it reads back as the same string. Blank lines carry no padding.
fn block_scalar(s: &str, indent: usize, out: &mut String) {
    let body = s.trim_end_matches('\n');
    let trailing = s.len() - body.len();
    out.push_str(match trailing {
        0 => "|-\n",
        1 => "|\n",
        _ => "|+\n",
    });
    for line in body.split('\n') {
        if !line.is_empty() {
            out.push_str(&" ".repeat(indent));
            out.push_str(line);
        }
        out.push('\n');
    }
    for _ in 1..trailing {
        out.push('\n');
    }
}

fn dump_value_after_key(val: &Value, indent: usize, out: &mut String) {
    match val {
        Value::Object(m) if !m.is_empty() => {
            out.push('\n');
            dump_into(val, indent + 2, out);
        }
        Value::Array(a) if !a.is_empty() => {
            out.push('\n');
            dump_into(val, indent + 2, out);
        }
        Value::Object(_) => out.push_str(" {}\n"),
        Value::Array(_) => out.push_str(" []\n"),
        Value::String(s) if !is_scalar_text(s) => {
            out.push(' ');
            block_scalar(s, indent + 2, out);
        }
        other => {
            out.push(' ');
            out.push_str(&scalar(other));
            out.push('\n');
        }
    }
}

/// A JSON value as YAML text in the style of the `yaml` package (block collections, sequences indented under their key, plain
/// scalars where they read back as the same string, one trailing newline), never folded. `parse_yaml` reads the text back as
/// the same value; a multi-line string at the document root is a block indented by two spaces, since the reader takes a line
/// that starts in the first column as a new value, a comment or a document marker.
pub fn dump_yaml(v: &Value) -> String {
    let mut out = String::new();
    match v {
        Value::String(s) if !is_scalar_text(s) => block_scalar(s, 2, &mut out),
        _ => dump_into(v, 0, &mut out),
    }
    out
}
