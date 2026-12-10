//! JSON as JavaScript holds and writes it: `JSON.parse` into values and `JSON.stringify` out of them, so a payload that went through
//! zod on the Node side comes out of this crate with the same text. The differences from `serde_json` are the ones that show in the
//! output: an object's keys in JavaScript's order (the integer-like keys first, ascending, then the rest as they came), a later
//! equal key replacing the value of an earlier one in the earlier one's place, a number too large for a double read as infinity,
//! and numbers written by the rules of `Number::toString`. A string keeps a lone surrogate, as a JavaScript string does, as UTF-16
//! code units, and `JSON.stringify` writes it as the escape `\udXXX`.

use std::collections::HashMap;

/// The text of a JavaScript string: a Rust string, or, for the text that holds half of a surrogate pair on its own (which a Rust string
/// cannot), its UTF-16 code units. `Wide` holds only such text: `from_units` gives `Utf8` for every sequence that is well formed, so two
/// equal strings are equal values.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Text {
    Utf8(String),
    Wide(Vec<u16>),
}

impl Text {
    /// The text of these code units.
    pub fn from_units(units: Vec<u16>) -> Text {
        match String::from_utf16(&units) {
            Ok(s) => Text::Utf8(s),
            Err(_) => Text::Wide(units),
        }
    }

    /// The text as a Rust string, or `None` when it holds a lone surrogate.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Text::Utf8(s) => Some(s),
            Text::Wide(_) => None,
        }
    }

    /// Whether the text is this Rust string; text holding a lone surrogate is none.
    pub fn is(&self, other: &str) -> bool {
        self.as_str() == Some(other)
    }

    /// `string.length` in JavaScript: the number of UTF-16 code units.
    pub fn utf16_len(&self) -> usize {
        match self {
            Text::Utf8(s) => s.encode_utf16().count(),
            Text::Wide(u) => u.len(),
        }
    }

    /// The length zod measures a string's maximum by: code points, a surrogate pair counted once and a lone surrogate as itself.
    pub fn code_point_len(&self) -> usize {
        match self {
            Text::Utf8(s) => s.chars().count(),
            Text::Wide(u) => {
                let mut count = u.len();
                let mut i = 0;
                while i + 1 < u.len() {
                    if (u[i] & 0xfc00) == 0xd800 && (u[i + 1] & 0xfc00) == 0xdc00 {
                        count -= 1;
                        i += 1;
                    }
                    i += 1;
                }
                count
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.utf16_len() == 0
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Text {
        Text::Utf8(s.to_owned())
    }
}

impl From<String> for Text {
    fn from(s: String) -> Text {
        Text::Utf8(s)
    }
}

/// A JSON value as JavaScript holds it. `Num` is a double: every number is read as one, as `JSON.parse` does.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(Text),
    Arr(Vec<Json>),
    /// The members in JavaScript's property order, which `parse` establishes; keys are unique.
    Obj(Vec<(Text, Json)>),
}

/// The deepest nesting `parse` reads: an array or object inside this many others. `JSON.parse` has no such limit of its own (Node
/// reads depths in the thousands), so a payload nested deeper is refused where Node would forward it; the limit bounds the recursion
/// of every function that walks a value, on the small stacks of a server's tasks (dashboard-server design, "The bus event schemas").
// @spec DSRV-EVT-014
pub const MAX_DEPTH: usize = 512;

/// From this many members on, an object being read indexes its keys instead of scanning them for a repeated one.
const INDEXED_FROM: usize = 16;

impl Json {
    /// `JSON.parse`. `None` for text it throws on and for text nested deeper than `MAX_DEPTH`.
    pub fn parse(text: &str) -> Option<Json> {
        let mut p = Parser {
            b: text.as_bytes(),
            i: 0,
        };
        p.ws();
        let v = p.value(0)?;
        p.ws();
        (p.i == p.b.len()).then_some(v)
    }

    /// `JSON.stringify`: no whitespace, a number that is not finite written as `null`.
    pub fn stringify(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// The member of an object, if this is one and holds it.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(m) => m.iter().find(|(k, _)| k.is(key)).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(super) fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => out.push_str(&number_text(*n).unwrap_or_else(|| "null".into())),
            Json::Str(s) => write_text(s, out),
            Json::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write(out);
                }
                out.push(']');
            }
            Json::Obj(m) => {
                out.push('{');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_text(k, out);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

/// `JSON.stringify` of a string: text that holds a lone surrogate has it written as the escape `\udXXX`, as the well-formed form of
/// `JSON.stringify` does.
pub(super) fn write_text(t: &Text, out: &mut String) {
    match t {
        Text::Utf8(s) => write_string(s, out),
        Text::Wide(units) => {
            out.push('"');
            for c in char::decode_utf16(units.iter().copied()) {
                match c {
                    Ok(c) => write_char(c, out),
                    Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
                }
            }
            out.push('"');
        }
    }
}

pub(super) fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        write_char(c, out);
    }
    out.push('"');
}

fn write_char(c: char, out: &mut String) {
    match c {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\u{8}' => out.push_str("\\b"),
        '\u{c}' => out.push_str("\\f"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
        c => out.push(c),
    }
}

/// `Number::toString(n)` for a finite number (ECMAScript 6.1.6.1.20); `None` for NaN and the infinities, which `JSON.stringify`
/// writes as `null`.
pub fn number_text(n: f64) -> Option<String> {
    if !n.is_finite() {
        return None;
    }
    if n == 0.0 {
        return Some("0".into());
    }
    // `{:e}` gives the shortest digits that read back as `n`, as `d.ddde<exp>`, but breaks a tie between two such candidates upward where
    // ECMAScript takes the even one; rounding the exact value to that many digits breaks it to even, so that is used when it reads back.
    let shortest = format!("{:e}", n.abs());
    let digits_of = |s: &str| {
        s.split_once('e')
            .map_or(0, |(m, _)| m.chars().filter(|c| *c != '.').count())
    };
    let exact = format!("{:.*e}", digits_of(&shortest) - 1, n.abs());
    let sci = if exact.parse::<f64>() == Ok(n.abs()) {
        exact
    } else {
        shortest
    };
    let (mantissa, exp) = sci.split_once('e')?;
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let k = digits.len() as i32;
    let e: i32 = exp.parse().ok()?;
    let n_pos = e + 1; // the position of the decimal point relative to the digits
    let mut s = String::new();
    if n < 0.0 {
        s.push('-');
    }
    if k <= n_pos && n_pos <= 21 {
        s.push_str(digits);
        s.extend(std::iter::repeat_n('0', (n_pos - k) as usize));
    } else if 0 < n_pos && n_pos <= 21 {
        s.push_str(&digits[..n_pos as usize]);
        s.push('.');
        s.push_str(&digits[n_pos as usize..]);
    } else if -6 < n_pos && n_pos <= 0 {
        s.push_str("0.");
        s.extend(std::iter::repeat_n('0', (-n_pos) as usize));
        s.push_str(digits);
    } else {
        s.push_str(&digits[..1]);
        if k > 1 {
            s.push('.');
            s.push_str(&digits[1..]);
        }
        s.push('e');
        s.push(if n_pos - 1 < 0 { '-' } else { '+' });
        s.push_str(&(n_pos - 1).abs().to_string());
    }
    Some(s)
}

/// Whether a property key is an array index (`ToString(ToUint32(key)) == key` and not 2^32 - 1), which JavaScript orders first.
fn array_index(key: &Text) -> Option<u32> {
    let key = key.as_str()?;
    let b = key.as_bytes();
    if b.is_empty()
        || b.len() > 10
        || !b.iter().all(u8::is_ascii_digit)
        || (b.len() > 1 && b[0] == b'0')
    {
        return None;
    }
    key.parse::<u64>()
        .ok()
        .filter(|n| *n < u64::from(u32::MAX))
        .map(|n| n as u32)
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while matches!(self.b.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, lit: &[u8]) -> Option<()> {
        self.b[self.i..]
            .starts_with(lit)
            .then(|| self.i += lit.len())
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        match self.b.get(self.i)? {
            b'n' => self.eat(b"null").map(|()| Json::Null),
            b't' => self.eat(b"true").map(|()| Json::Bool(true)),
            b'f' => self.eat(b"false").map(|()| Json::Bool(false)),
            b'"' => self.string().map(Json::Str),
            b'[' => {
                if depth >= MAX_DEPTH {
                    return None;
                }
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Some(Json::Arr(items));
                }
                loop {
                    self.ws();
                    items.push(self.value(depth + 1)?);
                    self.ws();
                    match self.b.get(self.i)? {
                        b',' => self.i += 1,
                        b']' => {
                            self.i += 1;
                            return Some(Json::Arr(items));
                        }
                        _ => return None,
                    }
                }
            }
            b'{' => {
                if depth >= MAX_DEPTH {
                    return None;
                }
                self.i += 1;
                let mut members = Members::default();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Some(Json::Obj(Vec::new()));
                }
                loop {
                    self.ws();
                    if self.b.get(self.i) != Some(&b'"') {
                        return None;
                    }
                    let key = self.string()?;
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return None;
                    }
                    self.i += 1;
                    self.ws();
                    let v = self.value(depth + 1)?;
                    members.put(key, v);
                    self.ws();
                    match self.b.get(self.i)? {
                        b',' => self.i += 1,
                        b'}' => {
                            self.i += 1;
                            return Some(Json::Obj(members.finish()));
                        }
                        _ => return None,
                    }
                }
            }
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn number(&mut self) -> Option<Json> {
        let start = self.i;
        if self.b.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        match self.b.get(self.i)? {
            b'0' => self.i += 1,
            b'1'..=b'9' => self.digits(),
            _ => return None,
        }
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            if !self.b.get(self.i)?.is_ascii_digit() {
                return None;
            }
            self.digits();
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !self.b.get(self.i)?.is_ascii_digit() {
                return None;
            }
            self.digits();
        }
        std::str::from_utf8(&self.b[start..self.i])
            .ok()?
            .parse::<f64>()
            .ok()
            .map(Json::Num)
    }

    fn digits(&mut self) {
        while self.b.get(self.i).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = self.b.get(self.i..self.i + 4)?;
        self.i += 4;
        h.iter()
            .try_fold(0u32, |n, c| Some(n * 16 + (*c as char).to_digit(16)?))
    }

    fn string(&mut self) -> Option<Text> {
        self.i += 1; // the opening quote
        let mut out = String::new();
        // Once a lone surrogate has been read, the text is kept as code units; until then it is a Rust string.
        let mut wide: Option<Vec<u16>> = None;
        loop {
            let run = self.i;
            while self
                .b
                .get(self.i)
                .is_some_and(|c| *c != b'"' && *c != b'\\' && *c >= 0x20)
            {
                self.i += 1;
            }
            let chunk = std::str::from_utf8(&self.b[run..self.i]).ok()?;
            match &mut wide {
                Some(units) => units.extend(chunk.encode_utf16()),
                None => out.push_str(chunk),
            }
            match self.b.get(self.i)? {
                b'"' => {
                    self.i += 1;
                    return Some(match wide {
                        Some(units) => Text::from_units(units),
                        None => Text::Utf8(out),
                    });
                }
                b'\\' => {
                    self.i += 1;
                    let c = *self.b.get(self.i)?;
                    self.i += 1;
                    let plain = match c {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let unit = self.hex4()?;
                            let paired = if (0xD800..=0xDBFF).contains(&unit)
                                && self.b[self.i..].starts_with(b"\\u")
                            {
                                let save = self.i;
                                self.i += 2;
                                match self.hex4() {
                                    Some(lo) if (0xDC00..=0xDFFF).contains(&lo) => Some(lo),
                                    _ => {
                                        self.i = save;
                                        None
                                    }
                                }
                            } else {
                                None
                            };
                            match (unit, paired) {
                                (hi, Some(lo)) => {
                                    char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00))?
                                }
                                (0xD800..=0xDFFF, None) => {
                                    wide.get_or_insert_with(|| out.encode_utf16().collect())
                                        .push(unit as u16);
                                    continue;
                                }
                                (n, None) => char::from_u32(n)?,
                            }
                        }
                        _ => return None,
                    };
                    match &mut wide {
                        Some(units) => {
                            let mut buf = [0u16; 2];
                            units.extend_from_slice(plain.encode_utf16(&mut buf));
                        }
                        None => out.push(plain),
                    }
                }
                _ => return None, // a control character in a string
            }
        }
    }
}

/// The members of an object being read: in the order they came, a repeated key replacing the value of the earlier one in its place. From
/// `INDEXED_FROM` members on, the keys are indexed so that a large object does not cost a scan for each key.
#[derive(Default)]
struct Members {
    list: Vec<(Text, Json)>,
    index: Option<HashMap<Text, usize>>,
    /// Whether some key is an array index, which orders the object by key before the rest.
    has_index_key: bool,
}

impl Members {
    fn put(&mut self, key: Text, value: Json) {
        if self.index.is_none() && self.list.len() >= INDEXED_FROM {
            self.index = Some(
                self.list
                    .iter()
                    .enumerate()
                    .map(|(i, (k, _))| (k.clone(), i))
                    .collect(),
            );
        }
        let at = match &self.index {
            Some(index) => index.get(&key).copied(),
            None => self.list.iter().position(|(k, _)| *k == key),
        };
        match at {
            Some(i) => self.list[i].1 = value,
            None => {
                self.has_index_key |= array_index(&key).is_some();
                if let Some(index) = &mut self.index {
                    index.insert(key.clone(), self.list.len());
                }
                self.list.push((key, value));
            }
        }
    }

    /// The members in JavaScript's order: the array-index keys first and ascending, then the rest as they came.
    fn finish(mut self) -> Vec<(Text, Json)> {
        if self.has_index_key {
            // The sort is stable, so the keys that are not indexes keep the order they came in.
            self.list
                .sort_by_cached_key(|(k, _)| array_index(k).map_or((1u8, 0u32), |n| (0, n)));
        }
        self.list
    }
}
