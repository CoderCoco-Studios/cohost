//! One `network.lan` entry's form (CFG-SCH-071): a host name, a single address, a dot suffix such as `.ts.net`, or a CIDR range.

use std::net::{Ipv4Addr, Ipv6Addr};

use super::node::compiled;

const HOST_NAME: &str = r"^[A-Za-z0-9_](?:[A-Za-z0-9_.-]*[A-Za-z0-9_])?\.?$";

fn is_host_name(s: &str) -> bool {
    compiled(HOST_NAME).is_match(s).unwrap_or(false)
}

fn ip_family(text: &str) -> Option<u8> {
    if text.parse::<Ipv4Addr>().is_ok() {
        Some(4)
    } else if text.parse::<Ipv6Addr>().is_ok() {
        Some(6)
    } else {
        None
    }
}

fn is_range(entry: &str) -> bool {
    let Some((network, prefix)) = entry.split_once('/') else {
        return false;
    };
    let Some(family) = ip_family(network) else {
        return false;
    };
    if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    prefix
        .parse::<u32>()
        .is_ok_and(|p| p <= if family == 4 { 32 } else { 128 })
}

// @spec CFG-SCH-071
pub fn is_lan_entry(entry: &str) -> bool {
    if let Some(rest) = entry.strip_prefix('.') {
        return is_host_name(rest);
    }
    if entry.contains('/') {
        return is_range(entry);
    }
    ip_family(entry).is_some() || is_host_name(entry)
}
