//! The control configuration: the infrastructure safety switch, the loopback rules the dashboard's Host check shares, and the bearer check.

use crate::util::js_trim;
use cohost_store::token::BearerResult;

/// The control configuration: the infrastructure safety switch (the program's `--advanced` flag).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlConfig {
    pub advanced: bool,
}

pub const LOOPBACK_BIND: &str = "127.0.0.1";

/// Exactly four dotted parts, `127` then three decimal parts of one to three ASCII digits, each handed to `ok`.
fn loopback_v4(s: &str, ok: impl Fn(u32) -> bool) -> bool {
    let mut parts = s.split('.');
    parts.next() == Some("127")
        && (0..3).all(|_| {
            parts.next().is_some_and(|p| {
                (1..=3).contains(&p.len())
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && ok(p.parse().unwrap_or(u32::MAX))
            })
        })
        && parts.next().is_none()
}

/// True when a socket's remote address is this machine: `::1`, an IPv4 address in 127.0.0.0/8, or either written IPv4-mapped
/// (`::ffff:127.x.y.z`, what a dual-stack listener reports for an IPv4 peer). A LAN address, mapped or not, is not. A NAT or forwarding
/// layer that makes a remote client arrive from loopback makes it look local: this check cannot see that.
// @spec DASH-AV-AVR-031
pub fn is_loopback_peer(addr: Option<&str>) -> bool {
    let Some(addr) = addr else { return false };
    let a = addr.to_lowercase();
    let v4 = a.strip_prefix("::ffff:").unwrap_or(&a);
    v4 == "::1" || loopback_v4(v4, |_| true)
}

/// True for exactly `localhost`, `::1` and an IPv4 address in 127.0.0.0/8 written as four decimal octets of 0 to 255; a name that merely
/// starts with `127.` (`127.example.com`) is not loopback. The dashboard's Host rule shares it.
// @spec CTRL-CONFIG-002
pub fn is_loopback(host: &str) -> bool {
    host == "localhost" || host == "::1" || loopback_v4(host, |o| o <= 255)
}

/// The control configuration from the flags its caller was started with: `advanced` only when the program was given `--advanced`; no
/// environment variable is read. It carries no listen address and no runtime choice: compose is the only runtime.
// @spec CTRL-CONFIG-001, CTRL-CONFIG-002
pub fn load_control_config(advanced: bool) -> ControlConfig {
    ControlConfig { advanced }
}

/// Checks an `Authorization` header: accepted only in the form `Bearer <token>` with a non-empty token that `verify` (the settings store's
/// verifier) accepts. A missing header, another scheme, an empty bearer or a token holding a line break is `Bad` without a check; `Busy`
/// passes through from a verifier with too many checks waiting.
// @spec CTRL-CONFIG-003
pub fn bearer_ok(header: Option<&str>, verify: impl FnOnce(&str) -> BearerResult) -> BearerResult {
    let token = header.and_then(|h| h.strip_prefix("Bearer "));
    match token {
        // JavaScript's `.` does not match a line terminator.
        Some(t) if !js_trim(t).is_empty() && !t.contains(['\n', '\r', '\u{2028}', '\u{2029}']) => {
            verify(t)
        }
        _ => BearerResult::Bad,
    }
}
