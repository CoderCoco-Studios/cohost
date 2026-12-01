//! Small text helpers that match how the TypeScript this crate replaces treated strings.

/// Whether `c` is whitespace to JavaScript's `trim()`: Unicode's whitespace without U+0085, and U+FEFF.
pub fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}'
}

/// `s` without leading and trailing JavaScript whitespace.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `s` without trailing JavaScript whitespace.
pub fn js_trim_end(s: &str) -> &str {
    s.trim_end_matches(is_js_space)
}

/// `s` cut to its first `n` UTF-16 code units, as JavaScript's `slice(0, n)` cuts a string; a surrogate pair cut in half is replaced.
pub fn slice_utf16(s: &str, n: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// The errno name a failed system call carries (`EACCES`), as Node reports it; the error's own text for one outside the table.
pub fn errno_name(e: &std::io::Error) -> String {
    let name = match e.raw_os_error() {
        Some(1) => "EPERM",
        Some(2) => "ENOENT",
        Some(5) => "EIO",
        Some(13) => "EACCES",
        Some(17) => "EEXIST",
        Some(20) => "ENOTDIR",
        Some(21) => "EISDIR",
        Some(28) => "ENOSPC",
        Some(30) => "EROFS",
        Some(36) => "ENAMETOOLONG",
        Some(40) => "ELOOP",
        _ => return e.to_string(),
    };
    name.to_string()
}
