//! The two values the caller of the library gives the start, the full-surface address and the advanced setting (DSRV-LAY-002), and the
//! rule for a host address (DASH-SRV-CTRL-012). The library reads no argument and no environment variable for either; the app's own parser
//! (DESK-PROC-001) reads them from its arguments.
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

/// What the caller passes the start: the full-surface address and advanced control.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DashboardFlags {
    /// The full-surface address (DASH-SRV-CTRL-003); absent means `127.0.0.1`.
    pub host: Option<String>,
    /// Redis and Postgres can be restarted and stopped from the dashboard (DASH-SRV-CTRL-008).
    pub advanced: bool,
}

/// One RFC 1123 label: 1 to 63 letters, digits and hyphens, neither led nor ended by a hyphen.
fn label(l: &str) -> bool {
    let b = l.as_bytes();
    (1..=63).contains(&b.len())
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
}

/// A host name of RFC 1123 labels joined by dots (no empty label), not all digits and dots, which only an IPv4 address may be.
fn host_name(v: &str) -> bool {
    v.len() <= 253 && !v.bytes().all(|c| c.is_ascii_digit() || c == b'.') && v.split('.').all(label)
}

/// An IPv4 address of four decimal octets, an IPv6 address literal without brackets and without a zone ID, or a host name.
pub fn valid_host(v: &str) -> bool {
    Ipv4Addr::from_str(v).is_ok()
        || (!v.contains('%') && Ipv6Addr::from_str(v).is_ok())
        || host_name(v)
}
