//! The crate's reader of JSON text it was handed (native-core design, Reading rules of the config crate, Texts). A Rust string
//! cannot hold an unpaired UTF-16 surrogate, which JSON text writes as an escape (`"\ud83d"`) and `serde_json` refuses; this
//! reader reads that escape as a marker in the text that holds it, so the value reaches the schema, which refuses it at its key
//! (CFG-SCH-120, CFG-SCH-121).

use std::borrow::Cow;

use serde_json::Value;

use crate::error::CoreError;

/// What a marker starts with: a NUL character and `surrogate:`. The code unit's four lower-case hexadecimal digits follow.
const MARK: &str = "\u{0}surrogate:";
/// The marker's start as JSON text writes it.
const MARK_JSON: &str = "\\u0000surrogate:";

/// Whether `text` holds the marker of an unpaired surrogate.
pub fn holds_unpaired_surrogate(text: &str) -> bool {
    text.match_indices(MARK).any(|(at, _)| {
        text.get(at + MARK.len()..at + MARK.len() + 4)
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .is_some_and(|unit| (0xD800..=0xDFFF).contains(&unit))
    })
}

/// The code unit of the `\uXXXX` escape at `at`, if one is written there.
fn escape_at(bytes: &[u8], at: usize) -> Option<u32> {
    let escape = bytes.get(at..at + 6)?;
    if &escape[..2] != b"\\u" || !escape[2..].iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    u32::from_str_radix(std::str::from_utf8(&escape[2..]).ok()?, 16).ok()
}

/// `text` with the escape of each unpaired surrogate inside a JSON string written as its marker; borrowed when it holds none.
/// The escapes of a pair, an escaped backslash and everything outside a string are left as they are.
fn mark_unpaired(text: &str) -> Cow<'_, str> {
    if !text.contains("\\ud") && !text.contains("\\uD") {
        return Cow::Borrowed(text);
    }
    let bytes = text.as_bytes();
    let mut out = String::new();
    let (mut i, mut kept, mut in_string) = (0, 0, false);
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                in_string = !in_string;
                i += 1;
            }
            b'\\' if in_string => match escape_at(bytes, i) {
                Some(0xD800..=0xDBFF)
                    if matches!(escape_at(bytes, i + 6), Some(0xDC00..=0xDFFF)) =>
                {
                    i += 12;
                }
                Some(unit @ 0xD800..=0xDFFF) => {
                    out.push_str(&text[kept..i]);
                    out.push_str(&format!("{MARK_JSON}{unit:04x}"));
                    i += 6;
                    kept = i;
                }
                // Any other escape: the character after the backslash is part of it (`\\`, `\"`).
                _ => i += 2,
            },
            _ => i += 1,
        }
    }
    if kept == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[kept..]);
    Cow::Owned(out)
}

/// Whether `text` is JSON but for the escape of an unpaired surrogate, which `serde_json` refuses.
pub fn is_json_with_unpaired_surrogate(text: &str) -> bool {
    match mark_unpaired(text) {
        Cow::Owned(marked) => serde_json::from_str::<Value>(&marked).is_ok(),
        Cow::Borrowed(_) => false,
    }
}

/// The value of JSON text: the escape of an unpaired surrogate as its marker in the text or the key that holds it, anything
/// else as `serde_json` reads it. Text that is not JSON fails with an `invalid-json` error.
// @spec CORE-BND-001
pub fn parse(text: &str) -> Result<Value, CoreError> {
    serde_json::from_str(&mark_unpaired(text))
        .map_err(|e| CoreError::new("invalid-json", format!("not JSON: {e}")))
}
