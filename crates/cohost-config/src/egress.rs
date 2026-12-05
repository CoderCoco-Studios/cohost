//! Where private data leaves to (CFG-EGR-001 to CFG-EGR-016): each destination the configured engines send text, audio or frames
//! to, and whether it lies off the LAN. A host is judged by its form and the `network.lan` entries, and never resolved.

use std::net::{Ipv4Addr, Ipv6Addr};

use serde_json::{Map, Value, json};

use crate::schema::node::compiled;

const HOST_NAME: &str = r"^[A-Za-z0-9_](?:[A-Za-z0-9_.-]*[A-Za-z0-9_])?\.?$";

/// A parsed IP address: its family (4 or 6) and its value.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Ip {
    family: u8,
    value: u128,
}

fn parse_ip(text: &str) -> Option<Ip> {
    if let Ok(a) = text.parse::<Ipv4Addr>() {
        return Some(Ip {
            family: 4,
            value: u128::from(u32::from(a)),
        });
    }
    text.parse::<Ipv6Addr>().ok().map(|a| Ip {
        family: 6,
        value: u128::from(a),
    })
}

/// The IPv4 address an IPv4-mapped IPv6 address (`::ffff:a.b.c.d`) carries, or the address itself.
fn unmap(ip: Ip) -> Ip {
    if ip.family == 6 && ip.value >> 32 == 0xffff {
        Ip {
            family: 4,
            value: ip.value & 0xffff_ffff,
        }
    } else {
        ip
    }
}

fn inside(ip: Ip, network: Ip, prefix: u32) -> bool {
    if ip.family != network.family {
        return false;
    }
    let bits: u32 = if network.family == 4 { 32 } else { 128 };
    let shift = bits - prefix;
    if shift >= 128 {
        true
    } else {
        ip.value >> shift == network.value >> shift
    }
}

fn parse_range(entry: &str) -> Option<(Ip, u32)> {
    let (net, text) = entry.split_once('/')?;
    let network = parse_ip(net)?;
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let prefix: u32 = text.parse().ok()?;
    (prefix <= if network.family == 4 { 32 } else { 128 }).then_some((network, prefix))
}

fn address_of(host: &str) -> Option<Ip> {
    let h = host.strip_prefix('[').unwrap_or(host);
    parse_ip(h.strip_suffix(']').unwrap_or(h))
}

fn no_trailing_dot(s: &str) -> &str {
    s.strip_suffix('.').unwrap_or(s)
}

/// The host of a URL without its port and with the brackets of an IPv6 literal removed; `None` when the value does not parse or
/// names no host.
pub fn host_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let host = host.strip_prefix('[').unwrap_or(host);
    let host = host.strip_suffix(']').unwrap_or(host);
    (!host.is_empty()).then(|| host.to_string())
}

/// Whether a host lies off the LAN (CFG-EGR-008 to CFG-EGR-012). `network.lan` entries win; otherwise the host is judged by its
/// form alone.
// @spec CFG-EGR-008, CFG-EGR-009, CFG-EGR-010, CFG-EGR-011, CFG-EGR-012
pub fn off_lan_host(host: &str, lan: &[String]) -> bool {
    let lower = no_trailing_dot(&host.to_lowercase()).to_string();
    let judged = address_of(host).map(unmap);
    for entry in lan {
        let e = no_trailing_dot(&entry.to_lowercase()).to_string();
        if e.starts_with('.') {
            if judged.is_none() && lower.ends_with(&e) {
                return false;
            }
            continue;
        }
        if let Some((network, prefix)) = parse_range(entry) {
            if judged.is_some_and(|j| inside(j, network, prefix)) {
                return false;
            }
            continue;
        }
        if judged.is_none() && lower == e {
            return false;
        }
        if let (Some(entry_ip), Some(j)) = (parse_ip(entry), judged)
            && entry_ip.family == j.family
            && entry_ip.value == j.value
        {
            return false;
        }
    }
    if let Some(j) = judged {
        if j.family == 4 {
            let a = j.value >> 24;
            let b = (j.value >> 16) & 0xff;
            return !(a == 127
                || a == 10
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 169 && b == 254));
        }
        if j.value == 1 {
            return false;
        }
        let top7 = j.value >> 121;
        let top10 = j.value >> 118;
        return !(top7 == 0x7e || top10 == 0x3fa);
    }
    if lower == "localhost" || lower == "host.docker.internal" || lower.ends_with(".local") {
        return false;
    }
    lower.contains('.')
}

/// One `network.lan` entry's form (CFG-SCH-071).
// @spec CFG-SCH-071
pub fn is_lan_entry(entry: &str) -> bool {
    if let Some(rest) = entry.strip_prefix('.') {
        return compiled(HOST_NAME).is_match(rest).unwrap_or(false);
    }
    if entry.contains('/') {
        return parse_range(entry).is_some();
    }
    parse_ip(entry).is_some() || compiled(HOST_NAME).is_match(entry).unwrap_or(false)
}

/// The addresses the services reach by default (the `urls` of the TypeScript package, read from the process's environment there).
pub struct ServiceUrls {
    pub tts: String,
    pub stt: String,
    pub ollama: String,
}

fn entry(
    service: &str,
    data: &str,
    engine: &str,
    host: Option<&str>,
    hosted: Option<&str>,
    off_lan: bool,
) -> Value {
    let mut m = Map::new();
    m.insert("service".into(), json!(service));
    m.insert("data".into(), json!(data));
    m.insert("engine".into(), json!(engine));
    if let Some(h) = host {
        m.insert("host".into(), json!(h));
    }
    if let Some(h) = hosted {
        m.insert("hosted".into(), json!(h));
    }
    m.insert("offLan".into(), json!(off_lan));
    Value::Object(m)
}

/// One destination reached at `url`: a blank value gives none, and one with no usable host keeps the raw value as its host and is off the LAN.
fn add(
    out: &mut Vec<Value>,
    lan: &[String],
    service: &str,
    data: &str,
    engine: &str,
    url: Option<&str>,
) {
    let Some(url) = url.filter(|u| !u.is_empty()) else {
        return;
    };
    match host_of(url) {
        Some(h) => out.push(entry(
            service,
            data,
            engine,
            Some(&h),
            None,
            off_lan_host(&h, lan),
        )),
        None => out.push(entry(service, data, engine, Some(url), None, true)),
    }
}

fn get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |o, k| o.get(*k))
}

fn text<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    get(v, path).and_then(Value::as_str)
}

/// Every destination the configured engines send private data to (CFG-EGR-001 to CFG-EGR-016). A section the configuration does
/// not hold (a key missing from `config`) leaves its destinations out.
// @spec CFG-EGR-001, CFG-EGR-002, CFG-EGR-003, CFG-EGR-004, CFG-EGR-005, CFG-EGR-006, CFG-EGR-007, CFG-EGR-013, CFG-EGR-014, CFG-EGR-015, CFG-EGR-016
pub fn egress_destinations(config: &Value, urls: &ServiceUrls) -> Vec<Value> {
    let lan: Vec<String> = get(config, &["network", "lan"])
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();

    if let Some(engine) = text(config, &["voice", "engine"]) {
        match engine {
            "kokoro" => add(&mut out, &lan, "voice", "text", "kokoro", Some(&urls.tts)),
            "openai" => add(
                &mut out,
                &lan,
                "voice",
                "text",
                "openai",
                text(config, &["voice", "openai", "base_url"]),
            ),
            "pocket" => add(
                &mut out,
                &lan,
                "voice",
                "text",
                "pocket",
                text(config, &["voice", "pocket", "url"]),
            ),
            _ => {}
        }
    }

    if let Some(ears) = config.get("ears") {
        let stt_url = |engine: &str| -> Option<String> {
            match engine {
                "speaches" => Some(urls.stt.clone()),
                "openai" => text(ears, &["openai", "base_url"]).map(str::to_string),
                "nemotron" => text(ears, &["nemotron", "url"]).map(str::to_string),
                "kyutai" => text(ears, &["kyutai", "url"]).map(str::to_string),
                _ => None,
            }
        };
        let engine = text(ears, &["stt_engine"]).unwrap_or("");
        add(
            &mut out,
            &lan,
            "ears",
            "audio",
            engine,
            stt_url(engine).as_deref(),
        );
        let fallback = text(ears, &["stt_fallback_engine"]).unwrap_or("");
        if (engine == "nemotron" || engine == "kyutai") && fallback != "none" {
            add(
                &mut out,
                &lan,
                "ears",
                "audio",
                fallback,
                stt_url(fallback).as_deref(),
            );
        }
    }

    let openai_llm = text(config, &["llm", "openai", "base_url"]).map(str::to_string);
    let has_llm = config.get("llm").is_some();
    match text(config, &["vision", "provider"]) {
        Some("ollama") => add(
            &mut out,
            &lan,
            "eyes",
            "frames",
            "ollama",
            Some(&urls.ollama),
        ),
        Some("openai") if has_llm => add(
            &mut out,
            &lan,
            "eyes",
            "frames",
            "openai",
            openai_llm.as_deref(),
        ),
        Some(p @ ("anthropic" | "bedrock")) => {
            out.push(entry("eyes", "frames", p, None, Some(p), true))
        }
        _ => {}
    }
    match text(config, &["llm", "provider"]).filter(|_| has_llm) {
        Some("ollama") => add(
            &mut out,
            &lan,
            "cortex",
            "text",
            "ollama",
            Some(&urls.ollama),
        ),
        Some("openai") => add(
            &mut out,
            &lan,
            "cortex",
            "text",
            "openai",
            openai_llm.as_deref(),
        ),
        Some(p @ ("anthropic" | "bedrock")) => {
            out.push(entry("cortex", "text", p, None, Some(p), true))
        }
        _ => {}
    }

    if text(config, &["tools", "mode"]) == Some("live")
        && let Some(Value::Object(servers)) = get(config, &["tools", "servers"])
    {
        for (name, server) in servers {
            let url = text(server, &["url"]).unwrap_or("");
            let host = host_of(url);
            let external = server.get("external") == Some(&json!(true));
            let off = external || host.as_deref().is_none_or(|h| off_lan_host(h, &lan));
            out.push(entry(
                "tools",
                "text",
                &format!("mcp:{name}"),
                host.as_deref(),
                None,
                off,
            ));
        }
    }
    out
}
