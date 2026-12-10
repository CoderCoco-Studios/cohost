//! The Host and Origin guards and the request path, ported from `services/dashboard/test/{host,host-rules,ws-origin}.test.ts`
//! (DSRV-HTTP-003, DASH-HOST-004, -005, -008, -009, DASH-SRV-HTTP-019).
mod common;
use cohost_control::config::is_loopback;
use cohost_dashboard::guards::{
    host_allowed, host_permitted, is_state_changing, lan_allows, origin_allowed, parse_target,
    ws_origin_allowed,
};
use common::*;

fn allowed() -> Vec<String> {
    vec!["streampc".to_string()]
}

// @spec DSRV-HTTP-003, DASH-HOST-004
#[test]
fn the_loopback_host_rule_accepts_what_a_browser_sends_and_the_loopback_hosts_is_loopback_accepts()
{
    for h in LOOPBACK_BROWSER.iter().chain(LOOPBACK_OTHER_ALLOWED) {
        assert!(host_allowed(Some(h)), "{h}");
    }
}

// @spec DSRV-HTTP-003, DASH-HOST-004
#[test]
fn the_loopback_host_rule_refuses_every_other_spelling_an_empty_host_and_no_host() {
    for h in LOOPBACK_OTHER_SPELLINGS.iter().chain(LOOPBACK_REFUSED) {
        assert!(!host_allowed(Some(h)), "{h:?}");
    }
    assert!(!host_allowed(Some("")));
    assert!(!host_allowed(None));
}

// @spec DSRV-HTTP-003, DASH-HOST-004, CTRL-CONFIG-002
#[test]
fn an_accepted_host_is_exactly_what_is_loopback_accepts_in_any_letter_case() {
    for name in [
        "localhost",
        "LocalHost",
        "127.0.0.1",
        "127.9.9.9",
        "127.0.0.256",
        "127.evil.example",
        "0.0.0.0",
        "10.0.0.1",
        "streampc",
    ] {
        for port in ["", ":3000", ":65535", ":65536", ":0"] {
            let text = format!("{name}{port}");
            let in_range = port.is_empty() || port[1..].parse::<u32>().unwrap() <= 65535;
            assert_eq!(
                host_allowed(Some(&text)),
                in_range && is_loopback(&name.to_lowercase()),
                "{text}"
            );
        }
    }
    assert!(host_allowed(Some("[::1]")) && host_allowed(Some("[::1]:3000")));
}

// @spec DSRV-HTTP-003, DASH-HOST-009
#[test]
fn the_lan_host_rule_is_an_ip_literal_localhost_or_a_listed_name_in_any_case_with_a_trailing_dot_and_any_port()
 {
    for (h, ok) in HOSTS {
        assert_eq!(host_permitted(*h, &allowed()), *ok, "{h:?}");
    }
    assert!(
        !host_permitted(Some("streampc"), &[]),
        "an empty list allows no name"
    );
    assert!(host_permitted(Some("192.168.1.5"), &[]));
    assert!(host_permitted(
        Some("Stream.PC."),
        &["stream.pc".to_string()]
    ));
}

// @spec DSRV-HTTP-003, DASH-HOST-005
#[test]
fn the_origin_rule_compares_host_and_port_with_defaults_explicit() {
    let yes = [
        ("http://localhost:3000", "localhost:3000"),
        ("http://127.0.0.1:3000", "127.0.0.1:3000"),
        ("http://example.test", "example.test:80"),
        ("http://example.test:80", "example.test"),
        ("http://1.2.3.4:3001", "1.2.3.4:3001"),
        ("http://LOCALHOST:3000", "localhost:3000"),
        ("http://[::1]:3000", "[::1]:3000"),
        ("http://[0:0:0:0:0:0:0:1]:3000", "[::1]:3000"),
        ("http://streampc.:3001", "STREAMPC.:3001"),
        ("http://127.0.0.1:3000/some/path?x=1", "127.0.0.1:3000"),
        ("HTTP://localhost:3000", "localhost:3000"),
    ];
    for (o, h) in yes {
        assert!(origin_allowed(o, Some(h)), "{o} vs {h}");
    }
    let no = [
        ("https://example.test", "example.test:443"),
        ("https://1.2.3.4:3001", "1.2.3.4:3001"),
        ("null", "localhost:3000"),
        ("", "localhost:3000"),
        ("not a url", "localhost:3000"),
        ("http://evil.example", "localhost:3000"),
        ("http://localhost:3001", "localhost:3000"),
        ("http://localhost", "localhost:3000"),
        (
            "http://localhost:3000, http://evil.example",
            "localhost:3000",
        ),
        ("file://", "localhost:3000"),
        ("http://evil.example:80", "localhost:3000"),
        ("http://localhost.:3000", "localhost:3000"),
        ("http://localhost:99999", "localhost:99999"),
    ];
    for (o, h) in no {
        assert!(!origin_allowed(o, Some(h)), "{o} vs {h}");
    }
    assert!(!origin_allowed("http://localhost:3000", None));
}

// @spec DSRV-HTTP-003, DASH-HOST-005
#[test]
fn the_origin_rule_reads_an_address_as_new_url_does() {
    // WHATWG IPv4 parsing: the same address in another spelling is the same host.
    assert!(origin_allowed("http://0x7f.1:3000", Some("127.0.0.1:3000")));
    assert!(origin_allowed(
        "http://2130706433:3000",
        Some("127.0.0.1:3000")
    ));
    assert!(origin_allowed("http://127.1", Some("127.0.0.1:80")));
    assert!(!origin_allowed(
        "http://127.0.0.2:3000",
        Some("127.0.0.1:3000")
    ));
}

// @spec DSRV-HTTP-003, DASH-HOST-005
#[test]
fn the_origin_rule_reads_a_name_as_the_whatwg_url_parser_does() {
    // Each row is what `new URL` gives in the Node server (its `originAllowed`), checked with `node -e`: names the standard maps
    // to the same host (soft hyphen, percent-encoded or fullwidth letters, ideographic full stops, a trailing dot written as
    // `%2e`, internationalised names against their punycode form) and punycode labels it refuses.
    let rows: &[(&str, &str, bool)] = &[
        ("http://local%C2%ADhost:3000", "localhost:3000", true),
        (
            "http://%EF%BD%8C%EF%BD%8F%EF%BD%83%EF%BD%81%EF%BD%8C%EF%BD%88%EF%BD%8F%EF%BD%93%EF%BD%94:3000",
            "localhost:3000",
            true,
        ),
        (
            "http://127\u{3002}0\u{3002}0\u{3002}1:3000",
            "127.0.0.1:3000",
            true,
        ),
        ("http://localhost:3000", "local\u{ad}host:3000", true),
        (
            "http://\u{ff2c}\u{ff2f}\u{ff23}\u{ff21}\u{ff2c}\u{ff28}\u{ff2f}\u{ff33}\u{ff34}:3000",
            "localhost:3000",
            true,
        ),
        (
            "http://stra\u{df}e.test:3000",
            "xn--strae-oqa.test:3000",
            true,
        ),
        ("http://stra\u{df}e.test:3000", "strasse.test:3000", false),
        ("http://m\u{fc}nchen.test", "xn--mnchen-3ya.test:80", true),
        ("http://xn--mnchen-3ya.test", "m\u{fc}nchen.test", true),
        ("http://a_b.test:3000", "a_b.test:3000", true),
        ("http://localhost%2e:3000", "localhost.:3000", true),
        ("http://127.0.0.1%2e:3000", "127.0.0.1:3000", true),
        ("http://xn--zz:3000", "xn--zz:3000", false),
        ("http://xn--zz:3000", "localhost:3000", false),
        ("http://xn--a.test", "xn--a.test", false),
    ];
    for (o, h, want) in rows {
        assert_eq!(origin_allowed(o, Some(h)), *want, "{o} vs {h}");
    }
}

// @spec DSRV-HTTP-003, DASH-HOST-008
#[test]
fn a_websocket_origin_is_accepted_when_absent_or_equal_to_its_host() {
    assert!(ws_origin_allowed(None, Some("localhost:3000")));
    assert!(ws_origin_allowed(
        Some("http://localhost:3000"),
        Some("localhost:3000")
    ));
    assert!(ws_origin_allowed(
        Some("http://example.test"),
        Some("example.test:80")
    ));
    assert!(!ws_origin_allowed(
        Some("https://example.test:443"),
        Some("example.test")
    ));
    for (o, h) in [
        ("null", Some("localhost:3000")),
        ("", Some("localhost:3000")),
        ("not a url", Some("localhost:3000")),
        ("http://evil.example", Some("localhost:3000")),
        ("http://localhost:3001", Some("localhost:3000")),
        ("http://localhost:3000", None),
        (
            "http://localhost:3000, http://evil.example",
            Some("localhost:3000"),
        ),
    ] {
        assert!(!ws_origin_allowed(Some(o), h), "{o} vs {h:?}");
    }
}

// @spec DASH-HOST-002, DASH-SRV-INJ-007
#[test]
fn the_lan_allow_list_is_exactly_the_sink_page_its_files_audio_and_health() {
    let yes = [
        ("GET", "/"),
        ("GET", "/audio/abc.wav"),
        ("GET", "/assets/index-abc.js"),
        ("HEAD", "/assets/index-abc.css"),
        ("GET", "/favicon.svg"),
        ("HEAD", "/favicon.svg"),
        ("GET", "/avatar"),
        ("HEAD", "/avatar/model"),
        ("POST", "/sink"),
        ("GET", "/health"),
        ("POST", "/health"),
        ("DELETE", "/health"),
    ];
    let no = [
        ("POST", "/"),
        ("HEAD", "/"),
        ("GET", "/sink"),
        ("POST", "/audio/x"),
        ("GET", "/uploads/ab12"),
        ("POST", "/uploads/x"),
        ("GET", "/stack"),
        ("POST", "/stack/launch"),
        ("GET", "/services"),
        ("GET", "/services/control"),
        ("POST", "/services/cortex/restart"),
        ("GET", "/personality"),
        ("PUT", "/personality"),
        ("POST", "/control"),
        ("POST", "/inject/text"),
        ("GET", "/viewers"),
        ("GET", "/ws"),
        ("GET", "/index.html"),
        ("GET", "/healthz"),
        ("POST", "/assets/x.js"),
        ("PUT", "/favicon.svg"),
        ("DELETE", "/assets/x.js"),
        ("GET", "/assets"),
        ("GET", "/assets/"),
        ("GET", "/favicon.ico"),
        ("GET", "/cohost/assets/a.js"),
        ("GET", "/cohost/"),
        ("PUT", "/secrets/discord.token"),
        ("GET", "/options/voices"),
        ("GET", "/egress"),
        ("PUT", "/config/dashboard"),
        ("GET", "/avatar/ws"),
        ("GET", "/avatar/other"),
        ("GET", ""),
    ];
    for (m, p) in yes {
        assert!(lan_allows(m, p), "{m} {p}");
    }
    for (m, p) in no {
        assert!(!lan_allows(m, p), "{m} {p}");
    }
}

// @spec DASH-HOST-005
#[test]
fn every_method_but_get_head_and_options_may_change_state() {
    for m in ["POST", "PUT", "DELETE", "PATCH", "PROPFIND"] {
        assert!(is_state_changing(m), "{m}");
    }
    for m in ["GET", "HEAD", "OPTIONS"] {
        assert!(!is_state_changing(m), "{m}");
    }
}

// @spec DASH-SRV-HTTP-019
#[test]
fn the_path_is_what_the_whatwg_url_standard_gives_for_the_target() {
    let path = |t: &str| parse_target(t).map(|t| t.path);
    assert_eq!(path("/health").as_deref(), Some("/health"));
    assert_eq!(path("/x/../health").as_deref(), Some("/health"));
    assert_eq!(path("/./health").as_deref(), Some("/health"));
    assert_eq!(path("//evil.com/health").as_deref(), Some("/health"));
    assert_eq!(path("/health?x=1#frag").as_deref(), Some("/health"));
    assert_eq!(path("/a/../../b").as_deref(), Some("/b"));
    assert_eq!(path("/a%2Fb").as_deref(), Some("/a%2Fb"));
    assert_eq!(
        path("http://evil.example/health").as_deref(),
        Some("/health")
    );
    assert_eq!(path("/").as_deref(), Some("/"));
    assert_eq!(path("//"), None, "a bare // names a host that is empty");
    assert_eq!(path("///"), None);
    assert!(parse_target("/?sink=1").unwrap().has_sink);
    assert!(parse_target("/?x=1&sink").unwrap().has_sink);
    assert!(parse_target("/?sink=").unwrap().has_sink);
    assert!(parse_target("/?x=1&sink=0").unwrap().has_sink);
    assert!(!parse_target("/").unwrap().has_sink);
    assert!(!parse_target("/?").unwrap().has_sink);
    assert!(!parse_target("/?x=1").unwrap().has_sink);
    assert!(!parse_target("/#settings").unwrap().has_sink);
}
