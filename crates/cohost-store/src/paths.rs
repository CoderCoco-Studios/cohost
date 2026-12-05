//! Where the store's files are (STORE-DB-002, STORE-DB-008).

use std::path::{Path, PathBuf};

/// The store's directory, `<data>/store`.
pub fn store_dir(data: &Path) -> PathBuf {
    data.join("store")
}

/// The database file, `<data>/store/cohost.db`.
pub fn store_file(data: &Path) -> PathBuf {
    store_dir(data).join("cohost.db")
}

/// Where backups go, `<data>/store/backups`.
pub fn backup_dir(data: &Path) -> PathBuf {
    store_dir(data).join("backups")
}

/// A UTC time as `yyyymmddThhmmssZ`, the suffix of backups and of a damaged store moved aside; `unix_secs` counts from 1970-01-01.
pub fn stamp(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// A UTC time as an ISO 8601 string with milliseconds (`2026-12-01T03:48:09.813Z`), the form of every `updated_at`.
pub fn iso(unix_ms: i64) -> String {
    let s = stamp(unix_ms.div_euclid(1000));
    format!(
        "{}-{}-{}T{}:{}:{}.{:03}Z",
        &s[0..4],
        &s[4..6],
        &s[6..8],
        &s[9..11],
        &s[11..13],
        &s[13..15],
        unix_ms.rem_euclid(1000)
    )
}
