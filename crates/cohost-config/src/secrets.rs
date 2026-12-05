//! The credentials' paths (CFG-SEC-003, CFG-SEC-016): which dotted path is a credential, which is a prefix of one.

use crate::schema::sections::SECRET_PATHS;

/// Whether a dotted path matches a secret path: a `*` segment matches one non-empty key, and the segment counts are equal.
// @spec CFG-SEC-016
pub fn secret_path_matches(path: &str, pattern: &str) -> bool {
    let a: Vec<&str> = path.split('.').collect();
    let b: Vec<&str> = pattern.split('.').collect();
    a.len() == b.len()
        && b.iter().zip(&a).all(|(seg, got)| {
            if *seg == "*" {
                !got.is_empty()
            } else {
                seg == got
            }
        })
}

/// The secret path a dotted path matches, or `None` when it is not a credential.
// @spec CFG-SEC-016
pub fn secret_path_of(path: &str) -> Option<&'static str> {
    SECRET_PATHS
        .iter()
        .copied()
        .find(|p| secret_path_matches(path, p))
}

/// Whether a dotted path is a proper prefix of some secret path, so a mapping may sit there (`llm`, `tools.servers`, ...).
pub fn is_secret_prefix(path: &str) -> bool {
    let a: Vec<&str> = path.split('.').collect();
    SECRET_PATHS.iter().any(|p| {
        let b: Vec<&str> = p.split('.').collect();
        b.len() > a.len()
            && a.iter().zip(&b).all(|(seg, pat)| {
                if *pat == "*" {
                    !seg.is_empty()
                } else {
                    pat == seg
                }
            })
    })
}
