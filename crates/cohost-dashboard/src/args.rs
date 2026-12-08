//! The dashboard's start options, read from its command-line arguments alone: no environment variable chooses an address or
//! switches advanced control on (DASH-SRV-CTRL-012).
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

pub const DASHBOARD_USAGE: &str =
    "usage: mise run dashboard [--host <address>] [--advanced] [--open]";

/// What `mise run dashboard` passes on: the full-surface address, advanced control and the browser opener.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DashboardFlags {
    /// `--host <address>`: the full-surface address (DASH-SRV-CTRL-003); absent means `127.0.0.1`.
    pub host: Option<String>,
    /// `--advanced`: Redis and Postgres can be restarted and stopped from the dashboard (DASH-SRV-CTRL-008).
    pub advanced: bool,
    /// `--open`: the start unlock link goes to the browser opener (DASH-SHELL-UNL-014).
    pub open: bool,
}

/// An argument the dashboard does not take, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgsRefused {
    pub why: String,
}

impl ArgsRefused {
    pub fn usage(&self) -> &'static str {
        DASHBOARD_USAGE
    }

    /// The two lines the binary writes to standard error: `dashboard: <reason>` and the usage line (DASH-SRV-CTRL-012).
    pub fn stderr_text(&self) -> String {
        format!("dashboard: {}\n{DASHBOARD_USAGE}\n", self.why)
    }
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

fn json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
}

/// Reads `args` (the arguments after the program): each `--host` takes the next argument as its value, every other option is a
/// switch; each is given at most once, in any order.
// @spec DASH-SRV-CTRL-012, DSRV-LAY-003
pub fn parse_dashboard_args(args: &[String]) -> Result<DashboardFlags, ArgsRefused> {
    let fail = |why: String| Err(ArgsRefused { why });
    let mut flags = DashboardFlags::default();
    let mut seen: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !["--host", "--advanced", "--open"].contains(&a) {
            return fail(format!("unknown argument {}", json_string(a)));
        }
        if seen.contains(&a) {
            return fail(format!("{a} is given more than once"));
        }
        seen.push(a);
        match a {
            "--host" => {
                let Some(v) = args.get(i + 1) else {
                    return fail("--host needs an address".to_string());
                };
                if !valid_host(v) {
                    return fail(format!(
                        "--host {} is not an IPv4 address, an IPv6 address or a host name",
                        json_string(v)
                    ));
                }
                flags.host = Some(v.clone());
                i += 1;
            }
            "--advanced" => flags.advanced = true,
            _ => flags.open = true,
        }
        i += 1;
    }
    Ok(flags)
}
