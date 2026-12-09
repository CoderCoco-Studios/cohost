//! JavaScript's rules where the server needs them: which characters `String.prototype.trim` and `/\s/` treat as whitespace
//! (`char::is_whitespace` differs on both: U+FEFF is whitespace in JavaScript and U+0085 is not), the split of `/\s+/`, and the
//! text `JSON.stringify` writes for a `serde_json` value (DSRV-JS-001, DSRV-JS-002, DSRV-RTE-002).
use crate::events::{Json, MAX_DEPTH, Text};
use serde_json::Value;

/// Whether `c` is in ECMAScript's WhiteSpace or LineTerminator productions.
// @spec DSRV-JS-001, DSRV-JS-002
pub fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `text.trim()`.
// @spec DSRV-JS-001
pub fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `text.split(/\s+/)`: a leading or trailing run of whitespace leaves an empty first or last member, and the empty text one empty
/// member.
// @spec DSRV-JS-002
pub fn split_whitespace(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !is_space(c) {
            continue;
        }
        out.push(&text[start..i]);
        let mut end = i + c.len_utf8();
        while let Some(&(j, d)) = chars.peek() {
            if !is_space(d) {
                break;
            }
            end = j + d.len_utf8();
            chars.next();
        }
        start = end;
    }
    out.push(&text[start..]);
    out
}

fn unit_is_space(u: u16) -> bool {
    char::from_u32(u32::from(u)).is_some_and(is_space)
}

/// The UTF-16 code units of a JavaScript string.
fn units(text: &Text) -> Vec<u16> {
    match text {
        Text::Utf8(s) => s.encode_utf16().collect(),
        Text::Wide(u) => u.clone(),
    }
}

/// `text.trim() === ""`: the string has no code unit outside the whitespace; a lone surrogate is not whitespace.
// @spec DSRV-JS-001
pub fn is_blank(text: &Text) -> bool {
    units(text).into_iter().all(unit_is_space)
}

/// `text.replace(/\s+/g, " ").trim()`: each run of whitespace one space, and no space at either end, over the code units, so a lone
/// surrogate stays.
// @spec DSRV-JS-001, DSRV-JS-002
pub fn collapse_whitespace(text: &Text) -> Text {
    let mut out: Vec<u16> = Vec::new();
    let mut in_run = false;
    for u in units(text) {
        if unit_is_space(u) {
            in_run = true;
            continue;
        }
        if in_run && !out.is_empty() {
            out.push(u16::from(b' '));
        }
        in_run = false;
        out.push(u);
    }
    Text::from_units(out)
}

/// A value that `json_text` cannot write.
#[derive(Debug, PartialEq, Eq)]
pub struct JsonTextError;

impl std::fmt::Display for JsonTextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the value is nested more than {} levels deep", MAX_DEPTH)
    }
}

impl std::error::Error for JsonTextError {}

/// `JSON.stringify(value)`: the members in JavaScript's property order and the numbers as `Number::toString` writes them.
///
/// The value is read back through the crate's JavaScript JSON reader, which sets the members in JavaScript's order and reads every
/// number as a double. That reader refuses only text nested deeper than [`MAX_DEPTH`] levels (`serde_json` writes valid JSON,
/// so no other text fails), so an `Err` means exactly that; a route turns it into its 500 answer. The values the routes build are
/// shallow, so it does not happen on a read route.
// @spec DSRV-RTE-002
pub fn json_text(value: &Value) -> Result<String, JsonTextError> {
    Json::parse(&value.to_string())
        .map(|j| j.stringify())
        .ok_or(JsonTextError)
}

/// `decodeURIComponent`: every `%XX` is a byte, and the bytes must be UTF-8. `None` where JavaScript throws.
pub fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3)?;
            let byte = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(byte);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}
