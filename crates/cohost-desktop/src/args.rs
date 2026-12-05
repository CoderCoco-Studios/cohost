//! The app's start arguments (DESK-PROC-001): `--host <address>` and `--advanced`, each at most once, in any order.

use std::net::{Ipv4Addr, Ipv6Addr};

/// The usage line written to standard error on a bad argument.
pub const USAGE: &str = "usage: mise run app [--host <address>] [--advanced]";
/// The exit status of a bad argument, before the settings store is opened or a listener is bound.
pub const USAGE_STATUS: i32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    /// `--host <address>`: the full-surface address; `None` is `127.0.0.1`.
    pub host: Option<String>,
    /// `--advanced`: Redis and Postgres can be restarted and stopped from the dashboard.
    pub advanced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgError {
    pub reason: String,
}

fn err<T>(reason: impl Into<String>) -> Result<T, ArgError> {
    Err(ArgError {
        reason: reason.into(),
    })
}

/// One RFC 1123 label: 1 to 63 letters, digits and hyphens, neither led nor ended by a hyphen.
fn label(l: &str) -> bool {
    let b = l.as_bytes();
    (1..=63).contains(&b.len())
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
}

/// A host name of RFC 1123 labels joined by dots, not made of digits and dots alone (only an IPv4 address may be).
fn host_name(v: &str) -> bool {
    v.len() <= 253 && !v.bytes().all(|c| c.is_ascii_digit() || c == b'.') && v.split('.').all(label)
}

/// An IPv4 address of four decimal octets, an IPv6 address literal without brackets and without a zone ID, or a host name
/// (the forms of the dashboard's `--host`, DASH-SRV-CTRL-012).
pub fn valid_host(v: &str) -> bool {
    v.parse::<Ipv4Addr>().is_ok()
        || (v.parse::<Ipv6Addr>().is_ok() && !v.contains('%'))
        || host_name(v)
}

/// Read the arguments after the program name.
// @spec DESK-PROC-001
pub fn parse_args(args: &[String]) -> Result<Args, ArgError> {
    let (mut host, mut advanced, mut seen_host) = (None, false, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--host" => {
                if seen_host {
                    return err("--host is given more than once");
                }
                seen_host = true;
                let Some(v) = args.get(i + 1) else {
                    return err("--host needs an address");
                };
                if !valid_host(v) {
                    return err(format!(
                        "--host {v:?} is not an IPv4 address, an IPv6 address or a host name"
                    ));
                }
                host = Some(v.clone());
                i += 1;
            }
            "--advanced" => {
                if advanced {
                    return err("--advanced is given more than once");
                }
                advanced = true;
            }
            other => return err(format!("unknown argument {other:?}")),
        }
        i += 1;
    }
    Ok(Args { host, advanced })
}
