//! JavaScript's rules where the server needs them: which characters `String.prototype.trim` and `/\s/` treat as whitespace
//! (`char::is_whitespace` differs on both: U+FEFF is whitespace in JavaScript and U+0085 is not), the split of `/\s+/`, and the
//! text `JSON.stringify` writes for a `serde_json` value (DSRV-JS-001, DSRV-JS-002, DSRV-RTE-002).
use crate::events::Json;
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

/// `JSON.stringify(value)`: the members in JavaScript's property order and the numbers as `Number::toString` writes them.
// @spec DSRV-RTE-002
pub fn json_text(value: &Value) -> String {
    // Read back as JavaScript reads JSON, which sets the members in its order and the numbers as doubles, and written as it writes it.
    Json::parse(&value.to_string()).map_or_else(|| value.to_string(), |j| j.stringify())
}
