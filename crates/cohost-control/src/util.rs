//! Small text helpers that match how the TypeScript this crate replaces treated strings.

/// Whether `c` is whitespace to JavaScript's `trim()`: Unicode's whitespace without U+0085, and U+FEFF.
fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}'
}

/// `s` without leading and trailing JavaScript whitespace.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `s` cut to its first `n` UTF-16 code units, as JavaScript's `slice(0, n)` cuts a string; a surrogate pair cut in half is replaced.
pub fn slice_utf16(s: &str, n: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}
