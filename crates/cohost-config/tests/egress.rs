//! Where private data leaves to, in Rust (CFG-EGR-*); the TypeScript egress tests run the same behavior through the addon.
use cohost_config::egress::{
    ServiceUrls, egress_destinations, host_of, is_lan_entry, off_lan_host,
};
use serde_json::json;

fn urls() -> ServiceUrls {
    ServiceUrls {
        tts: "http://127.0.0.1:8880".into(),
        stt: "http://127.0.0.1:8000".into(),
        ollama: "http://127.0.0.1:11434".into(),
    }
}
fn lan(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|s| (*s).to_string()).collect()
}

// @spec CFG-EGR-008, CFG-EGR-009
#[test]
fn private_addresses_and_local_names_are_on_the_lan_and_public_ones_are_not() {
    for on in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.5",
        "169.254.1.1",
        "::1",
        "fd00::1",
        "fe80::1",
        "localhost",
        "host.docker.internal",
        "nas.local",
        "printer",
        "::ffff:192.168.1.5",
    ] {
        assert!(!off_lan_host(on, &[]), "{on} is on the LAN");
    }
    for off in [
        "8.8.8.8",
        "172.32.0.1",
        "1.1.1.1",
        "api.example.com",
        "2001:db8::1",
        "::ffff:8.8.8.8",
    ] {
        assert!(off_lan_host(off, &[]), "{off} is off the LAN");
    }
}

// @spec CFG-EGR-010, CFG-EGR-011, CFG-EGR-012
#[test]
fn network_lan_entries_win_a_name_a_dot_suffix_an_address_and_a_range() {
    assert!(!off_lan_host("api.example.com", &lan(&["api.example.com"])));
    assert!(!off_lan_host("a.b.ts.net", &lan(&[".ts.net"])));
    assert!(
        off_lan_host("8.8.8.8", &lan(&[".ts.net"])),
        "a dot suffix matches names, never an address"
    );
    assert!(!off_lan_host("8.8.8.8", &lan(&["8.8.8.0/24"])));
    assert!(!off_lan_host("8.8.8.8", &lan(&["8.8.8.8"])));
    assert!(!off_lan_host("2001:db8::5", &lan(&["2001:db8::/32"])));
    assert!(
        !off_lan_host("NAS.example.com.", &lan(&["nas.example.com"])),
        "case and one trailing dot do not matter"
    );
}

#[test]
fn a_host_is_taken_from_a_url_without_its_port_or_brackets() {
    assert_eq!(host_of("http://[::1]:8080/x").as_deref(), Some("::1"));
    assert_eq!(
        host_of("https://api.example.com:443/v1").as_deref(),
        Some("api.example.com")
    );
    assert_eq!(
        host_of("localhost:1234/v1"),
        None,
        "a scheme with no host names none"
    );
    assert_eq!(host_of("not a url"), None);
}

// @spec CFG-SCH-071
#[test]
fn a_lan_entry_is_a_name_an_address_a_dot_suffix_or_a_range() {
    for ok in [
        "nas.local",
        "10.0.0.1",
        "::1",
        ".ts.net",
        "192.168.0.0/16",
        "fe80::/10",
        "host_name",
    ] {
        assert!(is_lan_entry(ok), "{ok}");
    }
    for bad in [
        "",
        ".",
        "/",
        "1.2.3.4/33",
        "::/129",
        "a b",
        "fe80::1%eth0",
        "1.2.3.4/",
    ] {
        assert!(!is_lan_entry(bad), "{bad:?}");
    }
}

// @spec CFG-EGR-001, CFG-EGR-002, CFG-EGR-003, CFG-EGR-013, CFG-EGR-015
#[test]
fn each_engine_gives_its_destination_and_a_stub_or_a_mock_gives_none() {
    let config = json!({"voice": {"engine": "openai", "openai": {"base_url": "https://api.openai.com/v1"}}, "llm": {"provider": "anthropic"}, "vision": {"provider": "stub"}});
    let got = egress_destinations(&config, &urls());
    assert_eq!(got.len(), 2);
    assert_eq!(
        got[0],
        json!({"service": "voice", "data": "text", "engine": "openai", "host": "api.openai.com", "offLan": true})
    );
    assert_eq!(
        got[1],
        json!({"service": "cortex", "data": "text", "engine": "anthropic", "hosted": "anthropic", "offLan": true})
    );
    assert!(
        egress_destinations(
            &json!({"llm": {"provider": "mock"}, "voice": {"engine": "stub"}}),
            &urls()
        )
        .is_empty()
    );
}

// @spec CFG-EGR-004, CFG-EGR-005
#[test]
fn a_sections_destinations_are_left_out_when_the_configuration_does_not_hold_it() {
    let got = egress_destinations(&json!({"voice": {"engine": "kokoro"}}), &urls());
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["service"], "voice");
    assert!(egress_destinations(&json!({}), &urls()).is_empty());
}

// @spec CFG-EGR-014, CFG-EGR-016
#[test]
fn each_mcp_server_is_a_destination_in_live_mode_and_none_in_mock_mode() {
    let tools = |mode: &str| json!({"tools": {"mode": mode, "servers": {"a": {"url": "http://nas.local/mcp", "external": false}, "b": {"url": "http://10.0.0.1/mcp", "external": true}}}});
    let got = egress_destinations(&tools("live"), &urls());
    assert_eq!(got.len(), 2);
    assert_eq!(
        (got[0]["engine"].clone(), got[0]["offLan"].clone()),
        (json!("mcp:a"), json!(false))
    );
    assert_eq!(
        got[1]["offLan"], true,
        "external forces the server off the LAN"
    );
    assert!(egress_destinations(&tools("mock"), &urls()).is_empty());
}
