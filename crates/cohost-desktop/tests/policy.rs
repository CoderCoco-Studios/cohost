//! What the webview may do (DESK-WV-001, DESK-WV-003 to DESK-WV-006).
use cohost_desktop::policy::{Navigation, Policy};

fn policy() -> Policy {
    Policy::new("http://127.0.0.1:3000/").unwrap()
}

// @spec DESK-WV-001
#[test]
fn an_address_on_the_servers_origin_stays_in_the_window() {
    let p = policy();
    for url in [
        "http://127.0.0.1:3000/",
        "http://127.0.0.1:3000/settings#x",
        "http://127.0.0.1:3000/unlock?n=abc",
        "http://127.0.0.1:3000",
    ] {
        assert_eq!(p.decide(url), Navigation::Stay, "{url}");
    }
}

// @spec DESK-WV-001
#[test]
fn another_origin_goes_to_the_browser_and_the_window_stays_put() {
    let p = policy();
    for url in [
        "https://example.com/x",
        "http://localhost:3000/",
        "http://127.0.0.1:3001/",
        "https://127.0.0.1:3000/",
        "http://127.0.0.1.evil.com:3000/",
        "http://user@127.0.0.1:3000@evil.com/",
    ] {
        assert!(
            matches!(p.decide(url), Navigation::Browser(_)),
            "{url}: {:?}",
            p.decide(url)
        );
    }
    assert_eq!(
        p.decide("https://example.com/x"),
        Navigation::Browser("https://example.com/x".into())
    );
}

// @spec DESK-WV-004
#[test]
fn an_address_that_is_not_http_or_https_is_dropped() {
    let p = policy();
    for url in [
        "file:///etc/passwd",
        "mailto:a@b.c",
        "javascript:alert(1)",
        "data:text/html,x",
        "tauri://localhost/",
        "ftp://x/y",
        "blob:http://127.0.0.1:3000/uuid",
        "about:blank",
        "not a url",
        "",
    ] {
        assert_eq!(p.decide(url), Navigation::Drop, "{url:?}");
    }
}

// @spec DESK-WV-006
#[test]
fn a_new_window_request_is_a_navigation_of_the_one_window() {
    let p = policy();
    assert_eq!(
        p.new_window(" http://127.0.0.1:3000/avatar "),
        p.decide("http://127.0.0.1:3000/avatar")
    );
    assert_eq!(
        p.new_window("https://example.com/"),
        Navigation::Browser("https://example.com/".into())
    );
    assert_eq!(p.new_window("javascript:1"), Navigation::Drop);
}

// @spec DESK-WV-003
#[test]
fn the_content_security_policy_allows_the_origin_alone_a_websocket_to_it_and_data_and_blob_for_media()
 {
    let csp = policy().content_security_policy();
    for needle in [
        "default-src 'none'",
        "script-src http://127.0.0.1:3000",
        "style-src http://127.0.0.1:3000",
        "frame-src http://127.0.0.1:3000",
        "connect-src http://127.0.0.1:3000 ws://127.0.0.1:3000",
        "img-src http://127.0.0.1:3000 data: blob:",
        "media-src http://127.0.0.1:3000 data: blob:",
    ] {
        assert!(csp.contains(needle), "{needle} in {csp}");
    }
    assert!(
        !csp.contains("'unsafe") && !csp.contains('*') && !csp.contains("https:"),
        "{csp}"
    );
    let v6 = Policy::new("http://[::1]:3000/")
        .unwrap()
        .content_security_policy();
    assert!(v6.contains("ws://[::1]:3000"), "{v6}");
}

#[test]
fn a_window_address_that_is_not_an_http_origin_is_refused() {
    assert!(Policy::new("not a url").is_err());
    assert!(Policy::new("file:///x").is_err());
}
