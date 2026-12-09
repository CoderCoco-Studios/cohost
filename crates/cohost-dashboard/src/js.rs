//! JavaScript's rules where the server needs them: which characters `String.prototype.trim` and `/\s/` treat as whitespace
//! (`char::is_whitespace` differs on both: U+FEFF is whitespace in JavaScript and U+0085 is not), the split of `/\s+/`, and the
//! text `JSON.stringify` writes for a `serde_json` value (DSRV-JS-001, DSRV-JS-002, DSRV-RTE-002).
use serde_json::Value;

/// Whether `c` is in ECMAScript's WhiteSpace or LineTerminator productions.
// @spec DSRV-JS-001, DSRV-JS-002
pub fn is_space(_c: char) -> bool {
    unimplemented!("DSRV-JS-001")
}

/// `text.trim()`.
// @spec DSRV-JS-001
pub fn trim(_text: &str) -> &str {
    unimplemented!("DSRV-JS-001")
}

/// `text.split(/\s+/)`: a leading or trailing run of whitespace leaves an empty first or last member, and the empty text one empty
/// member.
// @spec DSRV-JS-002
pub fn split_whitespace(_text: &str) -> Vec<&str> {
    unimplemented!("DSRV-JS-002")
}

/// `JSON.stringify(value)`: the members in JavaScript's property order and the numbers as `Number::toString` writes them.
// @spec DSRV-RTE-002
pub fn json_text(_value: &Value) -> String {
    unimplemented!("DSRV-RTE-002")
}
