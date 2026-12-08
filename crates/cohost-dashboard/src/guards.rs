//! The Host and Origin guards, written on the header's own text with no URL parser between the header and the Host rules
//! (DSRV-HTTP-003), and the request path as the WHATWG URL standard gives it (DASH-SRV-HTTP-019).
use axum::http::HeaderMap;
use axum::http::header::{HOST, ORIGIN};
use cohost_control::config::is_loopback;
use std::net::Ipv6Addr;
use std::str::FromStr;
use url::Url;

fn is_ipv6(s: &str) -> bool {
    Ipv6Addr::from_str(s).is_ok()
}

/// A Host header: a name or a bracketed IPv6 literal, then an optional port of 1 to 5 decimal digits. The name keeps its
/// brackets; the port is `None` when the header has none.
fn host_header(host: &str) -> Option<(&str, Option<u32>)> {
    let (name, rest) = if host.starts_with('[') {
        let end = host.find(']')?;
        let inner = &host[1..end];
        if inner.is_empty()
            || !inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
        {
            return None;
        }
        host.split_at(end + 1)
    } else {
        let end = host
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-'))
            .unwrap_or(host.len());
        if end == 0 {
            return None;
        }
        host.split_at(end)
    };
    if rest.is_empty() {
        return Some((name, None));
    }
    let digits = rest.strip_prefix(':')?;
    if digits.is_empty() || digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((name, digits.parse().ok()))
}

/// True when the Host header's own text names a loopback host: stops a DNS-rebinding page from reaching a loopback-bound
/// dashboard. The header is a host and an optional port (0 to 65535); the host is judged as written, letters in any case, by
/// `is_loopback` (CTRL-CONFIG-002): `localhost`, four decimal octets in 127.0.0.0/8, or `[::1]`. No URL parser reads it, so a
/// spelling a parser would rewrite to one of those (`127.1`, `0x7f.1`, `2130706433`, `0177.0.0.1`, `127.0.0.1.`,
/// `[0:0:0:0:0:0:0:1]`, `user@localhost`) is refused like a foreign name.
// @spec DASH-HOST-004, DSRV-HTTP-003
pub fn host_allowed(host: Option<&str>) -> bool {
    let Some((name, port)) = host.and_then(host_header) else {
        return false;
    };
    if port.is_some_and(|p| p > 65535) {
        return false;
    }
    match name.strip_prefix('[') {
        None => is_loopback(&name.to_lowercase()),
        Some(inner) => {
            let literal = &inner[..inner.len() - 1];
            is_ipv6(literal) && is_loopback(literal)
        }
    }
}

/// Dotted-quad IPv4 as a browser sends a typed address: four decimal octets 0 to 255, no leading zeros.
fn ipv4_literal(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 3
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
                && p.parse::<u32>().is_ok_and(|n| n <= 255)
        })
}

/// A host name as compared: lower-cased, one trailing dot removed.
fn name_key(n: &str) -> String {
    let l = n.to_lowercase();
    l.strip_suffix('.').map(str::to_string).unwrap_or(l)
}

/// The Host rule of every listener other machines can reach (the LAN listener, and the full surface when it is not bound to
/// loopback): the Host header's name must be an IPv4 or bracketed IPv6 address literal, `localhost`, or a name in `allowed`
/// (`dashboard.allowed_hosts`); names are compared case-insensitively with a trailing dot removed, and the port is not checked.
// @spec DASH-HOST-009, DSRV-HTTP-003
pub fn host_permitted(host: Option<&str>, allowed: &[String]) -> bool {
    let Some((name, _)) = host.and_then(host_header) else {
        return false;
    };
    if let Some(inner) = name.strip_prefix('[') {
        return is_ipv6(&inner[..inner.len() - 1]);
    }
    if ipv4_literal(name) {
        return true;
    }
    let key = name_key(name);
    key == "localhost" || allowed.iter().any(|a| name_key(a) == key)
}

#[derive(Debug, PartialEq, Eq)]
enum HostKind {
    Domain(String),
    V4(u32),
    V6(Ipv6Addr),
}

/// One part of an IPv4 address in the URL standard's forms: `0x` hexadecimal, a leading `0` octal, otherwise decimal.
fn ipv4_number(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    let (digits, radix) =
        if let Some(h) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            (h, 16)
        } else if part.len() > 1 && part.starts_with('0') {
            (&part[1..], 8)
        } else {
            (part, 10)
        };
    if digits.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(digits, radix).ok()
}

fn ends_in_number(parts: &[&str]) -> bool {
    let Some(last) = parts.last() else {
        return false;
    };
    !last.is_empty()
        && (last.bytes().all(|b| b.is_ascii_digit())
            || last
                .strip_prefix("0x")
                .or_else(|| last.strip_prefix("0X"))
                .is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit())))
}

fn parse_ipv4(parts: &[&str]) -> Option<u32> {
    if parts.len() > 4 {
        return None;
    }
    let nums: Option<Vec<u64>> = parts.iter().map(|p| ipv4_number(p)).collect();
    let nums = nums?;
    let (last, head) = nums.split_last()?;
    if head.iter().any(|n| *n > 255) || *last >= 256u64.pow(5 - nums.len() as u32) {
        return None;
    }
    let mut ip = *last;
    for (i, n) in head.iter().enumerate() {
        ip += n * 256u64.pow(3 - i as u32);
    }
    u32::try_from(ip).ok()
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (
                (b[i + 1] as char).to_digit(16),
                (b[i + 2] as char).to_digit(16),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The host and port of the authority `new URL("http://<authority>")` would read, or `None` where it throws.
fn parse_authority(authority: &str) -> Option<(HostKind, u16)> {
    let authority = authority
        .rfind('@')
        .map_or(authority, |i| &authority[i + 1..]);
    let (host, port_text) = if let Some(inner) = authority.strip_prefix('[') {
        let end = inner.find(']')?;
        let rest = &inner[end + 1..];
        let v6 = Ipv6Addr::from_str(&inner[..end]).ok()?;
        let port = match rest.strip_prefix(':') {
            Some(p) => Some(p),
            None if rest.is_empty() => None,
            None => return None,
        };
        (HostKind::V6(v6), port)
    } else {
        let (h, p) = match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        let decoded = percent_decode(h)?.to_lowercase();
        let forbidden = |c: char| c <= ' ' || c == '\u{7f}' || "#%/:<>?@[\\]^|".contains(c);
        if decoded.is_empty() || decoded.chars().any(forbidden) {
            return None;
        }
        let mut parts: Vec<&str> = decoded.split('.').collect();
        if parts.len() > 1 && parts.last() == Some(&"") {
            parts.pop();
        }
        let kind = if ends_in_number(&parts) {
            HostKind::V4(parse_ipv4(&parts)?)
        } else {
            HostKind::Domain(decoded.clone())
        };
        (kind, p)
    };
    let port = match port_text {
        None | Some("") => 80,
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            u16::try_from(p.parse::<u64>().ok()?).ok()?
        }
    };
    Some((host, port))
}

/// What `new URL(input)` reads of an `http:` URL (the dashboard serves plain HTTP): its host and its port with the default made
/// explicit. `None` where the URL does not parse or its scheme is not `http`.
fn parse_http_url(input: &str) -> Option<(HostKind, u16)> {
    let cleaned: String = input
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let (scheme, rest) = cleaned.split_once(':')?;
    let mut sc = scheme.chars();
    if !sc.next()?.is_ascii_alphabetic()
        || !sc.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return None;
    }
    if !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let rest = rest.trim_start_matches(['/', '\\']);
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    parse_authority(&rest[..end])
}

/// True when an Origin is `http:` (the dashboard serves plain HTTP) and its host and port (default ports made explicit) equal the
/// Host header's, read as `new URL` reads them.
// @spec DASH-HOST-005, DSRV-HTTP-003
pub fn origin_allowed(origin: &str, host: Option<&str>) -> bool {
    let Some(host) = host.filter(|h| !h.is_empty()) else {
        return false;
    };
    match (
        parse_http_url(origin),
        parse_http_url(&format!("http://{host}")),
    ) {
        (Some(o), Some(h)) => o == h,
        _ => false,
    }
}

/// True when a `/ws` upgrade may proceed on its Origin: none (a non-browser client) is accepted, any other must satisfy the
/// rule of `origin_allowed`.
// @spec DASH-HOST-008
pub fn ws_origin_allowed(origin: Option<&str>, host: Option<&str>) -> bool {
    origin.is_none_or(|o| origin_allowed(o, host))
}

/// What the LAN listener serves: the sink page with its bundle, its audio and the health check.
// @spec DASH-HOST-002, DASH-AV-MDL-008
pub fn lan_allows(method: &str, pathname: &str) -> bool {
    if pathname == "/health" {
        return true;
    }
    if method == "GET" && (pathname == "/" || pathname.starts_with("/audio/")) {
        return true;
    }
    if method == "GET" || method == "HEAD" {
        return pathname == "/favicon.svg"
            || pathname == "/avatar"
            || pathname == "/avatar/model"
            || (pathname.starts_with("/assets/") && pathname.len() > "/assets/".len());
    }
    method == "POST" && pathname == "/sink"
}

/// Every method other than GET, HEAD and OPTIONS (PATCH and any unknown method included) may change state.
pub fn is_state_changing(method: &str) -> bool {
    !matches!(method, "GET" | "HEAD" | "OPTIONS")
}

/// The request target as the routes see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The path, as the URL standard gives it.
    pub path: String,
    /// Whether the query holds a `sink` parameter.
    pub has_sink: bool,
}

/// The target resolved against `http://x` as `new URL(target, "http://x")` does; `None` where that throws.
// @spec DASH-SRV-HTTP-019
pub fn parse_target(target: &str) -> Option<Target> {
    let base = Url::parse("http://x").ok()?;
    let url = Url::options().base_url(Some(&base)).parse(target).ok()?;
    Some(Target {
        path: url.path().to_string(),
        has_sink: url.query_pairs().any(|(k, _)| k == "sink"),
    })
}

/// Header bytes as the text Node reads them as: each byte a character of its own.
fn latin1(v: &axum::http::HeaderValue) -> String {
    v.as_bytes().iter().map(|b| *b as char).collect()
}

/// The `Host` header's own text: the first of several, as the HTTP parser keeps it.
pub fn host_text(headers: &HeaderMap) -> Option<String> {
    headers.get(HOST).map(latin1)
}

/// The `Origin` header's text: several headers are joined with `, `.
pub fn origin_text(headers: &HeaderMap) -> Option<String> {
    let all: Vec<String> = headers.get_all(ORIGIN).iter().map(latin1).collect();
    (!all.is_empty()).then(|| all.join(", "))
}
