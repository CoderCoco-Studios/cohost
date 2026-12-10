//! The two listeners over real sockets: the Host and Origin guards, the LAN allow-list, refused upgrades, the request path,
//! the request timers and the handle's lifecycle. Ported from `services/dashboard/test/{host,host-rules,host-docs,ws-origin}.test.ts`
//! (DASH-HOST-001 to -011, DASH-SRV-DOCS-012, DASH-SRV-HTTP-019 to -021, DSRV-HTTP-002, -004 (the header limit), -005, -007,
//! DSRV-WS-003).
mod common;
use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use common::*;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Hits = Arc<Mutex<Vec<String>>>;

fn recording() -> (Router, Hits) {
    let hits: Hits = Arc::default();
    let h = hits.clone();
    let router = Router::new().fallback(move |req: Request| {
        let h = h.clone();
        async move {
            h.lock()
                .unwrap()
                .push(format!("{} {}", req.method(), req.uri()));
            (StatusCode::OK, "ok")
        }
    });
    (router, hits)
}

fn hits_len(h: &Hits) -> usize {
    h.lock().unwrap().len()
}

async fn boot_with(bind: &str, allowed: &[&str], router: Router, timeouts: Timeouts) -> Listeners {
    start_listeners(ListenerOptions {
        router,
        bind: bind.into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: allowed.iter().map(|s| s.to_string()).collect(),
        timeouts,
    })
    .await
    .unwrap()
}

async fn boot(bind: &str, allowed: &[&str]) -> (Listeners, Hits) {
    let (router, hits) = recording();
    (
        boot_with(bind, allowed, router, Timeouts::default()).await,
        hits,
    )
}

#[derive(Debug, PartialEq, Eq)]
struct Reply {
    status: u16,
    head: String,
    body: String,
}

impl Reply {
    fn parse(raw: &[u8]) -> Reply {
        let text = String::from_utf8_lossy(raw).to_string();
        let split = text.find("\r\n\r\n").map_or(text.len(), |i| i + 4);
        let head = text[..split].to_string();
        let status = head
            .strip_prefix("HTTP/1.")
            .and_then(|r| r.get(2..5))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        Reply {
            status,
            head,
            body: text[split..].to_string(),
        }
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

/// Writes `text` and reads until the server closes the connection.
async fn send(port: u16, text: &str) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(text.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut buf)).await;
    Reply::parse(&buf)
}

/// Writes an upgrade request and reads its response; an accepted upgrade keeps its connection open, so this does not wait for EOF.
async fn up(port: u16, text: &str) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(text.as_bytes()).await.unwrap();
    read_one(&mut s).await
}

fn request(method: &str, path: &str, hosts: &[&str], extra: &[(&str, &str)]) -> String {
    let version = if hosts.is_empty() { "1.0" } else { "1.1" };
    let mut t = format!("{method} {path} HTTP/{version}\r\n");
    for h in hosts {
        t += &format!("Host: {h}\r\n");
    }
    for (k, v) in extra {
        t += &format!("{k}: {v}\r\n");
    }
    t + "Content-Length: 0\r\nConnection: close\r\n\r\n"
}

async fn get(port: u16, path: &str, hosts: &[&str]) -> Reply {
    send(port, &request("GET", path, hosts, &[])).await
}

fn upgrade_text(path: &str, hosts: &[&str], origin: Option<&str>) -> String {
    let version = if hosts.is_empty() { "1.0" } else { "1.1" };
    let mut t = format!("GET {path} HTTP/{version}\r\n");
    for h in hosts {
        t += &format!("Host: {h}\r\n");
    }
    if let Some(o) = origin {
        t += &format!("Origin: {o}\r\n");
    }
    t + "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
}

/// What a refused upgrade is answered with: no body and a closed connection.
fn is_bodiless(r: &Reply, status: u16) -> bool {
    r.status == status
        && r.header("content-length").as_deref() == Some("0")
        && r.header("connection").as_deref() == Some("close")
        && r.body.is_empty()
}

// @spec DASH-HOST-001, DSRV-LAY-004
#[tokio::test]
async fn both_listeners_share_one_handler_and_are_separate_listeners() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let (full, lan) = (l.full_addr.port(), l.lan_addr.port());
    assert_ne!(full, lan);
    assert_eq!(get(full, "/stack", &["127.0.0.1"]).await.body, "ok");
    assert_eq!(get(lan, "/?sink=1", &["127.0.0.1"]).await.body, "ok");
    assert_eq!(get(lan, "/stack", &["127.0.0.1"]).await.status, 404);
    assert_eq!(*hits.lock().unwrap(), ["GET /stack", "GET /?sink=1"]);
    l.stop().await;
}

// @spec DASH-HOST-002
#[tokio::test]
async fn the_lan_listener_runs_the_allowed_requests_and_answers_every_other_404_not_found() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.lan_addr.port();
    assert_eq!(get(port, "/?sink=1", &["127.0.0.1"]).await.status, 200);
    assert_eq!(get(port, "/audio/a.wav", &["127.0.0.1"]).await.status, 200);
    for (m, p) in [
        ("POST", "/stack/launch"),
        ("GET", "/stack"),
        ("PUT", "/personality"),
        ("POST", "/inject/text"),
        ("POST", "/services/cortex/stop"),
    ] {
        let r = send(port, &request(m, p, &["127.0.0.1"], &[])).await;
        assert_eq!((r.status, r.body.as_str()), (404, "not found"), "{m} {p}");
    }
    assert_eq!(*hits.lock().unwrap(), ["GET /?sink=1", "GET /audio/a.wav"]);
    l.stop().await;
}

// @spec DASH-HOST-002
#[tokio::test]
async fn get_slash_on_the_lan_listener_without_the_sink_parameter_is_redirected_and_runs_nothing() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.lan_addr.port();
    for path in ["/", "/?", "/?x=1", "/#settings"] {
        let r = get(port, path, &["127.0.0.1"]).await;
        assert_eq!(r.status, 302, "{path}");
        assert_eq!(r.header("location").as_deref(), Some("/?sink=1"), "{path}");
        assert_eq!(
            r.header("cache-control").as_deref(),
            Some("no-store"),
            "{path}"
        );
    }
    assert_eq!(hits_len(&hits), 0, "the redirect runs nothing");
    for path in ["/?sink=1", "/?sink", "/?sink=", "/?x=1&sink=0"] {
        assert_eq!(get(port, path, &["127.0.0.1"]).await.status, 200, "{path}");
    }
    let post = send(port, &request("POST", "/", &["127.0.0.1"], &[])).await;
    assert_eq!(post.status, 404, "POST / is still 404");
    let head = send(port, &request("HEAD", "/", &["127.0.0.1"], &[])).await;
    assert_eq!(head.status, 404, "HEAD / is still 404");
    l.stop().await;
}

// @spec DASH-SRV-DOCS-012, DASH-HOST-002
#[tokio::test]
async fn a_docs_path_on_the_lan_listener_is_a_404_not_found_for_every_method_and_nothing_runs() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.lan_addr.port();
    for m in ["GET", "HEAD", "POST", "PUT", "DELETE", "OPTIONS"] {
        for p in [
            "/cohost",
            "/cohost/",
            "/cohost/guide/operate/health",
            "/cohost/assets/a.js",
            "/cohost/%00",
        ] {
            let r = send(port, &request(m, p, &["127.0.0.1"], &[])).await;
            assert_eq!(r.status, 404, "{m} {p}");
            if m != "HEAD" {
                assert_eq!(r.body, "not found", "{m} {p}");
            }
        }
    }
    assert_eq!(hits_len(&hits), 0);
    l.stop().await;
}

// @spec DASH-HOST-009
#[tokio::test]
async fn the_lan_listener_and_a_full_surface_beyond_loopback_answer_403_forbidden_to_a_host_that_is_not_allowed()
 {
    for surface in ["LAN listener", "full surface"] {
        let (l, hits) = boot(
            if surface == "LAN listener" {
                "127.0.0.1"
            } else {
                "0.0.0.0"
            },
            &["streampc"],
        )
        .await;
        let port = if surface == "LAN listener" {
            l.lan_addr.port()
        } else {
            l.full_addr.port()
        };
        for (host, ok) in HOSTS {
            let hosts: Vec<&str> = host.iter().copied().collect();
            let before = hits_len(&hits);
            let r = get(port, "/health", &hosts).await;
            assert_eq!(r.status, if *ok { 200 } else { 403 }, "{surface} {host:?}");
            if !ok {
                assert_eq!(r.body, "forbidden", "{surface} {host:?}");
            }
            assert_eq!(
                hits_len(&hits) - before,
                usize::from(*ok),
                "{surface} {host:?}"
            );
        }
        l.stop().await;
    }
}

// @spec DASH-HOST-009
#[tokio::test]
async fn with_no_allowed_names_a_name_host_is_refused_and_an_address_host_is_served() {
    let (l, _) = boot("127.0.0.1", &[]).await;
    assert_eq!(
        get(l.lan_addr.port(), "/health", &["streampc:3001"])
            .await
            .status,
        403
    );
    assert_eq!(
        get(l.lan_addr.port(), "/health", &["192.168.1.5:3001"])
            .await
            .status,
        200
    );
    l.stop().await;
}

// @spec DASH-HOST-008, DASH-HOST-009, DSRV-WS-003
#[tokio::test]
async fn an_upgrade_is_held_to_the_same_host_rule_with_or_without_an_origin_and_a_refusal_has_no_body()
 {
    for surface in ["LAN listener", "full surface"] {
        let (l, hits) = boot(
            if surface == "LAN listener" {
                "127.0.0.1"
            } else {
                "0.0.0.0"
            },
            &["streampc"],
        )
        .await;
        let port = if surface == "LAN listener" {
            l.lan_addr.port()
        } else {
            l.full_addr.port()
        };
        for (host, ok) in HOSTS {
            if *host != Some("") {
                let hosts: Vec<&str> = host.iter().copied().collect();
                let r = up(port, &upgrade_text("/ws", &hosts, None)).await;
                assert_eq!(
                    is_bodiless(&r, 403),
                    !ok,
                    "{surface} no Origin, Host {host:?}: {r:?}"
                );
            }
            if let Some(h) = host.filter(|h| !h.is_empty()) {
                let own = format!("http://{h}");
                let r = up(port, &upgrade_text("/ws", &[h], Some(&own))).await;
                assert_eq!(
                    is_bodiless(&r, 403),
                    !ok,
                    "{surface} own Origin, Host {h:?}"
                );
            }
        }
        for origin in ["null", "http://evil.example", "not a url"] {
            let r = up(
                port,
                &upgrade_text("/ws", &["192.168.1.5:3001"], Some(origin)),
            )
            .await;
            assert!(is_bodiless(&r, 403), "{surface} Origin {origin}: {r:?}");
        }
        l.stop().await;
        let _ = hits;
    }
}

// @spec DASH-HOST-008, DSRV-WS-003
#[tokio::test]
async fn an_upgrade_with_a_foreign_origin_is_403_on_both_listeners_and_one_with_its_own_origin_is_not()
 {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    for port in [l.full_addr.port(), l.lan_addr.port()] {
        for origin in [
            "http://evil.example".to_string(),
            "null".to_string(),
            "not a url".to_string(),
            format!("http://127.0.0.1:{}", port + 1),
            "file://".to_string(),
            "http://evil.example:80".to_string(),
        ] {
            let r = up(
                port,
                &upgrade_text("/ws", &[&format!("127.0.0.1:{port}")], Some(&origin)),
            )
            .await;
            assert!(is_bodiless(&r, 403), "{port} {origin}: {r:?}");
        }
        let own = format!("http://127.0.0.1:{port}");
        let r = up(
            port,
            &upgrade_text("/ws", &[&format!("127.0.0.1:{port}")], Some(&own)),
        )
        .await;
        assert_ne!(r.status, 403, "{port}: own Origin");
    }
    assert!(
        hits_len(&hits) >= 2,
        "a refused upgrade never reached the handler, an accepted one did"
    );
    l.stop().await;
}

// @spec DASH-HOST-008, DASH-HOST-009, DSRV-WS-003
#[tokio::test]
async fn a_browser_upgrade_on_the_lan_listener_needs_an_ip_literal_or_loopback_host() {
    let (l, _) = boot("127.0.0.1", &[]).await;
    let port = l.lan_addr.port();
    for host in [
        format!("192.168.1.5:{port}"),
        "10.0.0.2".to_string(),
        format!("[fe80::1]:{port}"),
        format!("localhost:{port}"),
    ] {
        let r = up(
            port,
            &upgrade_text("/ws", &[&host], Some(&format!("http://{host}"))),
        )
        .await;
        assert_ne!(r.status, 403, "{host}");
    }
    for host in [
        format!("my-pc.lan:{port}"),
        format!("rebind.evil.example:{port}"),
        "streampc".to_string(),
        format!("localhost.evil.example:{port}"),
    ] {
        let r = up(
            port,
            &upgrade_text("/ws", &[&host], Some(&format!("http://{host}"))),
        )
        .await;
        assert!(
            is_bodiless(&r, 403),
            "a DNS name {host} with a matching Origin is refused"
        );
    }
    let r = up(
        port,
        &upgrade_text("/ws", &["192.168.1.5"], Some("http://evil.example")),
    )
    .await;
    assert!(
        is_bodiless(&r, 403),
        "an IP-literal Host still needs a matching Origin"
    );
    l.stop().await;
}

// @spec DSRV-WS-003, DASH-HOST-001
#[tokio::test]
async fn an_upgrade_to_a_path_other_than_ws_is_a_400_with_no_body_after_the_guards() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    for port in [l.full_addr.port(), l.lan_addr.port()] {
        let host = format!("127.0.0.1:{port}");
        let r = up(port, &upgrade_text("/other", &[&host], None)).await;
        assert!(is_bodiless(&r, 400), "{r:?}");
        let r = up(
            port,
            &upgrade_text("/other", &[&host], Some("http://evil.example")),
        )
        .await;
        assert!(is_bodiless(&r, 403), "the guard comes first: {r:?}");
        let r = up(port, &upgrade_text("//", &[&host], None)).await;
        assert!(
            is_bodiless(&r, 400),
            "an unparsable target is no /ws: {r:?}"
        );
    }
    assert_eq!(hits_len(&hits), 0);
    l.stop().await;
}

// @spec DSRV-WS-003
#[tokio::test]
async fn a_request_is_an_upgrade_request_when_it_names_upgrade_in_connection_and_carries_an_upgrade_header()
 {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.full_addr.port();
    let host = format!("127.0.0.1:{port}");
    // No `Connection: upgrade`: an ordinary request, however it is spelled.
    let r = send(
        port,
        &request("GET", "/other", &[&host], &[("Upgrade", "websocket")]),
    )
    .await;
    assert_eq!(r.status, 200);
    let r = send(
        port,
        &request(
            "GET",
            "/other",
            &[&host],
            &[
                ("Upgrade", "websocket"),
                ("Connection", "keep-alive, Upgrade"),
            ],
        )
        .replace("Connection: close\r\n", ""),
    )
    .await;
    assert!(is_bodiless(&r, 400), "{r:?}");
    assert_eq!(hits_len(&hits), 1);
    l.stop().await;
}

// @spec DASH-HOST-004, DSRV-HTTP-003
#[tokio::test]
async fn a_loopback_bound_full_surface_serves_the_spellings_a_browser_sends_and_upgrades_complete()
{
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.full_addr.port();
    for h in LOOPBACK_BROWSER.iter().chain(LOOPBACK_OTHER_ALLOWED) {
        let before = hits_len(&hits);
        assert_eq!(get(port, "/personality", &[h]).await.status, 200, "{h}");
        assert_eq!(hits_len(&hits) - before, 1, "{h}: served");
        let r = up(port, &upgrade_text("/ws", &[h], None)).await;
        assert_ne!(r.status, 403, "upgrade, Host {h}");
    }
    // The HTTP parser removes the white space around a header value before the check sees it.
    assert_eq!(
        get(port, "/health", &["  localhost:3000  "]).await.status,
        200
    );
    l.stop().await;
}

// @spec DASH-HOST-004, DSRV-HTTP-003
#[tokio::test]
async fn a_loopback_bound_full_surface_answers_every_other_spelling_403_forbidden_and_runs_nothing()
{
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.full_addr.port();
    let foreign = get(port, "/personality", &["rebind.evil.example:3000"]).await;
    assert_eq!((foreign.status, foreign.body.as_str()), (403, "forbidden"));
    for h in LOOPBACK_OTHER_SPELLINGS
        .iter()
        .chain(LOOPBACK_REFUSED)
        .chain(&[""])
    {
        for path in ["/health", "/personality"] {
            let r = get(port, path, &[h]).await;
            assert_eq!(
                (r.status, r.body.as_str()),
                (403, "forbidden"),
                "GET {path} Host {h:?}"
            );
        }
        let r = up(port, &upgrade_text("/ws", &[h], None)).await;
        assert!(is_bodiless(&r, 403), "upgrade, Host {h:?}: {r:?}");
    }
    let r = get(port, "/personality", &[]).await;
    assert_eq!(r.status, 403, "HTTP/1.0 with no Host");
    assert!(is_bodiless(
        &up(port, &upgrade_text("/ws", &[], None)).await,
        403
    ));
    assert_eq!(hits_len(&hits), 0, "no refused request reached a route");
    l.stop().await;
}

// @spec DASH-HOST-004
#[tokio::test]
async fn of_several_host_headers_the_first_is_judged() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.full_addr.port();
    assert_eq!(
        get(port, "/health", &["evil.example", "localhost:3000"])
            .await
            .status,
        403
    );
    assert_eq!(
        get(port, "/health", &["127.1", "127.0.0.1"]).await.status,
        403
    );
    assert_eq!(hits_len(&hits), 0);
    assert_eq!(
        get(port, "/health", &["localhost:3000", "evil.example"])
            .await
            .status,
        200
    );
    let r = up(
        port,
        &upgrade_text("/ws", &["evil.example", "localhost:3000"], None),
    )
    .await;
    assert!(is_bodiless(&r, 403));
    l.stop().await;
}

// @spec DASH-HOST-004, DASH-HOST-009
#[tokio::test]
async fn a_loopback_bound_full_surface_keeps_its_own_rule_whatever_allowed_hosts_holds() {
    let (l, _) = boot("127.0.0.1", &["streampc"]).await;
    for (host, ok) in [
        ("localhost:3000", true),
        ("127.0.0.1:3000", true),
        ("[::1]:3000", true),
        ("192.168.1.5:3000", false),
        ("streampc:3000", false),
        ("evil.example", false),
    ] {
        let r = get(l.full_addr.port(), "/health", &[host]).await;
        assert_eq!(r.status, if ok { 200 } else { 403 }, "{host}");
    }
    l.stop().await;
}

// @spec DASH-HOST-005
#[tokio::test]
async fn a_state_changing_request_with_a_foreign_origin_is_403_and_runs_nothing() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.full_addr.port();
    let host = format!("127.0.0.1:{port}");
    for m in ["POST", "PUT", "DELETE", "PATCH", "PROPFIND"] {
        for origin in ["http://evil.example", "null"] {
            let r = send(
                port,
                &request(m, "/control", &[&host], &[("Origin", origin)]),
            )
            .await;
            assert_eq!(
                (r.status, r.body.as_str()),
                (403, "forbidden"),
                "{m} {origin}"
            );
        }
    }
    assert_eq!(hits_len(&hits), 0);
    assert_eq!(
        send(port, &request("POST", "/control", &[&host], &[]))
            .await
            .status,
        200
    );
    let own = format!("http://{host}");
    assert_eq!(
        send(
            port,
            &request("POST", "/control", &[&host], &[("Origin", &own)])
        )
        .await
        .status,
        200
    );
    let r = send(
        port,
        &request(
            "GET",
            "/personality",
            &[&host],
            &[("Origin", "http://evil.example")],
        ),
    )
    .await;
    assert_eq!(r.status, 200, "GET is not held to the Origin rule");
    l.stop().await;
}

// @spec DASH-HOST-005
#[tokio::test]
async fn the_origin_rule_applies_on_a_non_loopback_full_surface_too() {
    let (l, _) = boot("0.0.0.0", &["my-pc.lan"]).await;
    let port = l.full_addr.port();
    let evil = [("Origin", "http://evil.example")];
    assert_eq!(
        send(
            port,
            &request("POST", "/control", &["my-pc.lan:3000"], &evil)
        )
        .await
        .status,
        403
    );
    let own = [("Origin", "http://my-pc.lan:3000")];
    assert_eq!(
        send(
            port,
            &request("POST", "/control", &["my-pc.lan:3000"], &own)
        )
        .await
        .status,
        200
    );
    l.stop().await;
}

// @spec DASH-HOST-STACK-002
#[tokio::test]
async fn the_host_and_origin_403_comes_before_the_handler() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let port = l.full_addr.port();
    let evil = [("Origin", "http://evil.example")];
    for p in ["/stack/launch", "/services/cortex/stop", "/control"] {
        assert_eq!(
            send(port, &request("POST", p, &["rebind.example"], &evil))
                .await
                .status,
            403,
            "{p}"
        );
    }
    assert_eq!(hits_len(&hits), 0);
    l.stop().await;
}

// @spec DASH-HOST-010
#[tokio::test]
async fn post_sink_on_the_lan_listener_holds_an_origin_to_its_host() {
    let (l, hits) = boot("127.0.0.1", &["streampc"]).await;
    let port = l.lan_addr.port();
    let h = "192.168.1.5:3001";
    let table: [(&str, Option<&str>, Option<&str>, u16); 12] = [
        ("no Origin", Some(h), None, 200),
        (
            "same origin by IP",
            Some(h),
            Some("http://192.168.1.5:3001"),
            200,
        ),
        (
            "upper-case name with a trailing dot",
            Some("STREAMPC.:3001"),
            Some("http://streampc.:3001"),
            200,
        ),
        (
            "same origin by allowed name",
            Some("streampc:3001"),
            Some("http://streampc:3001"),
            200,
        ),
        (
            "cross-site Origin",
            Some(h),
            Some("http://evil.example"),
            403,
        ),
        (
            "the host with another port",
            Some(h),
            Some("http://192.168.1.5:3002"),
            403,
        ),
        ("Origin: null", Some(h), Some("null"), 403),
        ("unparsable Origin", Some(h), Some("not a url"), 403),
        (
            "https naming the same host and port",
            Some(h),
            Some("https://192.168.1.5:3001"),
            403,
        ),
        (
            "same origin but a Host that is refused",
            Some("evil.example:3001"),
            Some("http://evil.example:3001"),
            403,
        ),
        (
            "no Origin but a Host that is refused",
            Some("evil.example:3001"),
            None,
            403,
        ),
        ("no Host", None, None, 403),
    ];
    for (name, host, origin, expected) in table {
        let before = hits_len(&hits);
        let hosts: Vec<&str> = host.iter().copied().collect();
        let mut extra = vec![("Content-Type", "text/plain")];
        if let Some(o) = origin {
            extra.push(("Origin", o));
        }
        let r = send(port, &request("POST", "/sink", &hosts, &extra)).await;
        assert_eq!(r.status, expected, "{name}");
        assert_eq!(
            hits_len(&hits) - before,
            usize::from(expected == 200),
            "{name}"
        );
    }
    l.stop().await;
}

// @spec DASH-HOST-010
#[tokio::test]
async fn post_sink_on_a_full_surface_beyond_loopback_follows_the_same_origin_rule() {
    let (l, _) = boot("0.0.0.0", &[]).await;
    let port = l.full_addr.port();
    let h = "192.168.1.5:3000";
    for (origin, status) in [
        (Some("http://evil.example"), 403),
        (Some("null"), 403),
        (Some("https://192.168.1.5:3000"), 403),
        (Some("http://192.168.1.5:3000"), 200),
        (None, 200),
    ] {
        let extra: Vec<(&str, &str)> = origin.map(|o| ("Origin", o)).into_iter().collect();
        assert_eq!(
            send(port, &request("POST", "/sink", &[h], &extra))
                .await
                .status,
            status,
            "{origin:?}"
        );
    }
    l.stop().await;
}

// @spec DASH-SRV-HTTP-019, DASH-SRV-HTTP-020, DASH-SRV-HTTP-021, DASH-HOST-002
#[tokio::test]
async fn a_request_is_routed_by_the_path_the_url_standard_gives_for_its_target() {
    let (l, hits) = boot("127.0.0.1", &[]).await;
    let lan = l.lan_addr.port();
    // The LAN allow-list sees `/health` whichever way the target spells it.
    for target in [
        "/x/../health",
        "//evil.com/health",
        "/./health",
        "/health?a=1",
        "http://x/health",
    ] {
        let r = get(lan, target, &["127.0.0.1"]).await;
        assert_eq!(r.status, 200, "{target}");
    }
    assert_eq!(get(lan, "/x/health", &["127.0.0.1"]).await.status, 404);
    assert_eq!(hits_len(&hits), 5);
    // A target that does not parse is a 500 on the full surface with the default routes, and a 404 on the LAN listener.
    let dir = tempfile::tempdir().unwrap();
    let l2 = start_listeners(ListenerOptions {
        router: routes::router(test_app(dir.path())),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await
    .unwrap();
    let r = get(l2.full_addr.port(), "//", &["127.0.0.1"]).await;
    assert_eq!((r.status, r.body.as_str()), (500, "TypeError: Invalid URL"));
    let r = get(l2.lan_addr.port(), "//", &["127.0.0.1"]).await;
    assert_eq!((r.status, r.body.as_str()), (404, "not found"));
    let r = get(l2.full_addr.port(), "/x/../anything", &["127.0.0.1"]).await;
    assert_eq!((r.status, r.body.as_str()), (404, "not found"));
    // The Host rule comes first, so a refused Host is a 403 whatever the target.
    assert_eq!(
        get(l2.full_addr.port(), "//", &["evil.example"])
            .await
            .status,
        403
    );
    l.stop().await;
    l2.stop().await;
}

fn short() -> Timeouts {
    Timeouts {
        header: Duration::from_millis(300),
        request: Duration::from_millis(1000),
        idle: Duration::from_millis(300),
        tick: Duration::from_millis(20),
        ..Timeouts::default()
    }
}

// @spec DSRV-HTTP-008
#[test]
fn the_default_discard_after_an_answer_that_closes_is_5_seconds_or_1_mib() {
    let t = Timeouts::default();
    assert_eq!(t.linger, Duration::from_secs(5));
    assert_eq!(t.linger_bytes, 1024 * 1024);
}

// @spec DSRV-HTTP-005
#[test]
fn the_default_timers_are_the_node_defaults() {
    let t = Timeouts::default();
    assert_eq!(t.header, Duration::from_secs(60));
    assert_eq!(t.request, Duration::from_secs(300));
    // Node's keep-alive timeout (5 s, the value it advertises) and its 1 s buffer.
    assert_eq!(t.idle, Duration::from_secs(6));
    assert!(
        t.tick <= Duration::from_secs(30),
        "an overdue request is ended no later than 30 s after its limit"
    );
}

// @spec DSRV-HTTP-002
#[tokio::test]
async fn the_full_surface_sets_no_limit_on_how_long_a_header_block_takes() {
    let (router, _) = recording();
    let l = boot_with("127.0.0.1", &[], router, short()).await;
    let mut s = TcpStream::connect(l.full_addr).await.unwrap();
    s.write_all(b"GET /x HTTP/1.1\r\nHost: 127.0.0.1\r\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await; // four times the header limit, past the request limit
    s.write_all(b"Connection: close\r\n\r\n").await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    assert_eq!(Reply::parse(&buf).status, 200);
    l.stop().await;
}

// @spec DSRV-HTTP-004
#[tokio::test]
async fn the_lan_listener_answers_408_and_closes_when_a_header_block_has_not_arrived_in_time() {
    let (router, hits) = recording();
    let l = boot_with("127.0.0.1", &[], router, short()).await;
    let mut s = TcpStream::connect(l.lan_addr).await.unwrap();
    let started = Instant::now();
    s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n")
        .await
        .unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let waited = started.elapsed();
    let r = Reply::parse(&buf);
    assert_eq!(r.status, 408, "{r:?}");
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert!(
        waited >= Duration::from_millis(300),
        "no earlier than the limit: {waited:?}"
    );
    assert!(waited < Duration::from_secs(5), "soon after it: {waited:?}");
    assert_eq!(hits_len(&hits), 0);
    // A header block that arrives whole in time is answered.
    let mut s = TcpStream::connect(l.lan_addr).await.unwrap();
    s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    s.write_all(b"Connection: close\r\n\r\n").await.unwrap();
    buf.clear();
    s.read_to_end(&mut buf).await.unwrap();
    assert_eq!(Reply::parse(&buf).status, 200);
    l.stop().await;
}

/// A router that reads each whole body before it answers, and sleeps first on `/health?slow`.
fn reading() -> (Router, Hits) {
    let hits: Hits = Arc::default();
    let h = hits.clone();
    let router = Router::new().fallback(move |req: Request| {
        let h = h.clone();
        async move {
            let slow = req.uri().query() == Some("slow");
            let line = format!("{} {}", req.method(), req.uri());
            let n = axum::body::to_bytes(req.into_body(), usize::MAX)
                .await
                .map_or(0, |b| b.len());
            if slow {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
            h.lock().unwrap().push(format!("{line} {n}"));
            (StatusCode::OK, "ok")
        }
    });
    (router, hits)
}

// @spec DSRV-HTTP-004
#[tokio::test]
async fn the_lan_listener_answers_408_and_closes_when_a_request_has_not_arrived_whole_in_time_body_included()
 {
    let (router, hits) = reading();
    let l = boot_with("127.0.0.1", &[], router, short()).await;
    let mut s = TcpStream::connect(l.lan_addr).await.unwrap();
    let started = Instant::now();
    s.write_all(b"POST /sink HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 100\r\n\r\nabc")
        .await
        .unwrap();
    // A byte every 100 ms: the header block is whole, the body never is.
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        match tokio::time::timeout(Duration::from_millis(100), s.read(&mut chunk)).await {
            Ok(Ok(0) | Err(_)) => break,
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => {
                let _ = s.write_all(b"x").await;
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "never answered"
        );
    }
    let waited = started.elapsed();
    let r = Reply::parse(&buf);
    assert_eq!(r.status, 408, "{r:?}");
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert!(
        waited >= Duration::from_millis(1000),
        "no earlier than the limit: {waited:?}"
    );
    assert!(waited < Duration::from_secs(5), "soon after it: {waited:?}");
    assert_eq!(hits_len(&hits), 0, "the request was never whole");
    l.stop().await;
}

/// A response body fed from a channel, so a test chooses when each chunk is sent.
struct Fed(tokio::sync::mpsc::Receiver<axum::body::Bytes>);

impl hyper::body::Body for Fed {
    type Data = axum::body::Bytes;
    type Error = std::convert::Infallible;
    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        self.0
            .poll_recv(cx)
            .map(|c| c.map(|b| Ok(hyper::body::Frame::data(b))))
    }
}

// @spec DSRV-HTTP-004
#[tokio::test]
async fn the_request_limit_closes_without_a_408_once_the_response_has_started() {
    let router = Router::new().fallback(|_req: Request| async move {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            let _ = tx.send("part1".into()).await;
            tokio::time::sleep(Duration::from_secs(3)).await;
            let _ = tx.send("part2".into()).await;
        });
        axum::response::Response::new(axum::body::Body::new(Fed(rx)))
    });
    let l = boot_with("127.0.0.1", &[], router, short()).await;
    let mut s = TcpStream::connect(l.lan_addr).await.unwrap();
    let started = Instant::now();
    // The request never arrives whole (3 of 100 body bytes), but the handler has answered and begun its body.
    s.write_all(b"POST /sink HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 100\r\n\r\nabc")
        .await
        .unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut buf)).await;
    let text = String::from_utf8_lossy(&buf).to_string();
    assert!(text.starts_with("HTTP/1.1 200"), "{text:?}");
    assert!(
        text.contains("part1"),
        "the started body was sent: {text:?}"
    );
    assert!(
        !text.contains("408"),
        "no 408 inside a started response: {text:?}"
    );
    assert!(!text.contains("part2"), "closed at the limit: {text:?}");
    assert!(
        started.elapsed() >= Duration::from_millis(1000)
            && started.elapsed() < Duration::from_secs(3),
        "closed at the request limit: {:?}",
        started.elapsed()
    );
    l.stop().await;
}

// @spec DSRV-HTTP-004
#[tokio::test]
async fn on_the_lan_listener_a_body_slower_than_the_header_limit_is_served_while_the_whole_request_is_inside_its_limit()
 {
    let (router, hits) = reading();
    let l = boot_with("127.0.0.1", &[], router, short()).await;
    let mut s = TcpStream::connect(l.lan_addr).await.unwrap();
    s.write_all(b"POST /sink HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 10\r\nConnection: close\r\n\r\nabc")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await; // longer than the 300 ms header limit, shorter than the 1000 ms request limit
    s.write_all(b"defghij").await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    assert_eq!(Reply::parse(&buf).status, 200);
    assert_eq!(*hits.lock().unwrap(), vec!["POST /sink 10".to_string()]);
    l.stop().await;
}

// @spec DSRV-HTTP-004
#[tokio::test]
async fn the_request_limit_ends_when_the_request_has_arrived_so_a_slow_handler_is_not_cut_off() {
    let (router, _) = reading();
    let l = boot_with("127.0.0.1", &[], router, short()).await;
    let r = get(l.lan_addr.port(), "/health?slow", &["127.0.0.1"]).await;
    assert_eq!(
        r.status, 200,
        "the handler took 1.5 s, past the 1 s request limit: {r:?}"
    );
    l.stop().await;
}

// @spec DSRV-HTTP-004
#[tokio::test]
async fn the_request_limit_runs_from_each_request_of_a_kept_alive_connection_not_from_the_connection()
 {
    let (router, _) = reading();
    let timeouts = Timeouts {
        header: Duration::from_secs(30),
        request: Duration::from_millis(1000),
        idle: Duration::from_secs(5),
        tick: Duration::from_millis(20),
        ..Timeouts::default()
    };
    let l = boot_with("127.0.0.1", &[], router, timeouts).await;
    let mut s = TcpStream::connect(l.lan_addr).await.unwrap();
    let started = Instant::now();
    for _ in 0..4 {
        s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(read_one(&mut s).await.status, 200);
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    assert!(
        started.elapsed() > Duration::from_millis(1500),
        "longer than the request limit in all"
    );
    l.stop().await;
}

// @spec DSRV-HTTP-002
#[tokio::test]
async fn the_full_surface_sets_no_limit_on_how_long_a_request_body_takes() {
    let (router, hits) = reading();
    let l = boot_with("127.0.0.1", &[], router, short()).await;
    let mut s = TcpStream::connect(l.full_addr).await.unwrap();
    s.write_all(b"POST /x HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 10\r\nConnection: close\r\n\r\nabc")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1300)).await; // past the 1000 ms request limit, which binds the LAN listener alone
    s.write_all(b"defghij").await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    assert_eq!(Reply::parse(&buf).status, 200);
    assert_eq!(*hits.lock().unwrap(), vec!["POST /x 10".to_string()]);
    l.stop().await;
}

/// Reads one response, using its content-length, and leaves the connection open.
async fn read_one(s: &mut TcpStream) -> Reply {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut chunk))
            .await
            .unwrap()
            .unwrap();
        assert!(n > 0, "closed before a whole response");
        buf.extend_from_slice(&chunk[..n]);
        let r = Reply::parse(&buf);
        let len: usize = r
            .header("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if r.head.ends_with("\r\n\r\n") && r.body.len() >= len {
            return r;
        }
    }
}

// @spec DSRV-HTTP-005
#[tokio::test]
async fn a_connection_kept_alive_that_carries_no_byte_for_the_idle_time_is_closed_on_every_listener()
 {
    let (router, _) = recording();
    let l = boot_with("127.0.0.1", &[], router, short()).await;
    for addr in [l.full_addr, l.lan_addr] {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(read_one(&mut s).await.status, 200);
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(
            read_one(&mut s).await.status,
            200,
            "a further request inside the window is served"
        );
        let answered = Instant::now();
        let mut rest = Vec::new();
        s.read_to_end(&mut rest).await.unwrap();
        let idle = answered.elapsed();
        assert!(rest.is_empty());
        assert!(
            idle >= Duration::from_millis(250),
            "not before the idle time: {idle:?}"
        );
        assert!(idle < Duration::from_secs(5), "soon after it: {idle:?}");
    }
    l.stop().await;
}

/// The timers of the keep-alive tests: a header limit far beyond the idle one, so only the idle rule can act.
fn idle_only() -> Timeouts {
    Timeouts {
        header: Duration::from_secs(30),
        request: Duration::from_secs(60),
        idle: Duration::from_millis(300),
        tick: Duration::from_millis(20),
        ..Timeouts::default()
    }
}

// @spec DSRV-HTTP-005
#[tokio::test]
async fn a_kept_alive_connection_that_stops_in_the_middle_of_a_request_is_closed_silently_on_every_listener()
 {
    let (router, hits) = recording();
    let l = boot_with("127.0.0.1", &[], router, idle_only()).await;
    for addr in [l.full_addr, l.lan_addr] {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(read_one(&mut s).await.status, 200);
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.write_all(b"GE").await.unwrap();
        let last_byte = Instant::now();
        let mut rest = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut rest))
            .await
            .expect("the connection is closed")
            .unwrap();
        let idle = last_byte.elapsed();
        assert!(rest.is_empty(), "closed without a word: {rest:?}");
        assert!(
            idle >= Duration::from_millis(250),
            "not before the idle time from the last byte: {idle:?}"
        );
    }
    assert_eq!(hits_len(&hits), 2);
    l.stop().await;
}

// @spec DSRV-HTTP-005
#[tokio::test]
async fn the_idle_time_runs_from_the_last_byte_until_the_header_block_is_whole() {
    let (router, _) = recording();
    let l = boot_with("127.0.0.1", &[], router, idle_only()).await;
    for addr in [l.full_addr, l.lan_addr] {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(read_one(&mut s).await.status, 200);
        // A byte every 200 ms keeps the connection open for twice the idle time while the next header block is not whole.
        for chunk in ["GET /hea", "lth HTT", "P/1.1\r\n", "Host: 127.0.0.1\r\n"] {
            tokio::time::sleep(Duration::from_millis(200)).await;
            s.write_all(chunk.as_bytes()).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        s.write_all(b"\r\n").await.unwrap();
        assert_eq!(read_one(&mut s).await.status, 200, "{addr}");
    }
    l.stop().await;
}

// @spec DSRV-HTTP-007
#[tokio::test]
async fn a_response_to_a_request_that_keeps_the_connection_alive_advertises_the_keep_alive_timeout()
{
    let (router, _) = recording();
    let l = boot_with("127.0.0.1", &[], router, Timeouts::default()).await;
    for addr in [l.full_addr, l.lan_addr] {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        let r = read_one(&mut s).await;
        assert_eq!(r.status, 200);
        assert_eq!(
            r.header("keep-alive").as_deref(),
            Some("timeout=5"),
            "{r:?}"
        );
        // The same on a redirect and on a refusal, and on a HEAD.
        s.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .unwrap();
        let r = read_one(&mut s).await;
        assert_eq!(
            r.header("keep-alive").as_deref(),
            Some("timeout=5"),
            "{r:?}"
        );
        s.write_all(b"GET /health HTTP/1.1\r\nHost: evil.example\r\n\r\n")
            .await
            .unwrap();
        let r = read_one(&mut s).await;
        assert_eq!(r.status, 403);
        assert_eq!(
            r.header("keep-alive").as_deref(),
            Some("timeout=5"),
            "{r:?}"
        );
        // An HTTP/1.0 request that asks to keep the connection alive gets it, framed by a content-length.
        s.write_all(b"GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n")
            .await
            .unwrap();
        let r = read_one(&mut s).await;
        assert_eq!(r.status, 200);
        assert_eq!(
            r.header("keep-alive").as_deref(),
            Some("timeout=5"),
            "{r:?}"
        );
        // Not where the connection closes after the answer: a request that says `close`, HTTP/1.0 without keep-alive.
        for text in [
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: TE, Close\r\n\r\n",
            "GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n",
        ] {
            let r = send(addr.port(), text).await;
            assert_eq!(r.status, 200, "{text}");
            assert_eq!(r.header("keep-alive"), None, "{text}: {r:?}");
        }
    }
    // A refusal that closes the connection says so itself and advertises no keep-alive.
    let r = up(
        l.full_addr.port(),
        &upgrade_text("/ws", &["evil.example"], None),
    )
    .await;
    assert_eq!(r.status, 403);
    assert_eq!(r.header("keep-alive"), None);
    l.stop().await;
}

// @spec DASH-HOST-011
#[tokio::test]
async fn an_http_1_1_request_without_a_host_header_is_a_400_that_closes_on_every_listener() {
    let (router, hits) = recording();
    let l = boot_with("127.0.0.1", &[], router, Timeouts::default()).await;
    let beyond = boot_with("0.0.0.0", &[], recording().0, Timeouts::default()).await;
    for port in [
        l.full_addr.port(),
        l.lan_addr.port(),
        beyond.full_addr.port(),
    ] {
        for text in [
            "GET /health HTTP/1.1\r\n\r\n",
            "POST /sink HTTP/1.1\r\nContent-Length: 0\r\nOrigin: http://evil.example\r\n\r\n",
            "GET /x HTTP/1.1\r\nConnection: close\r\n\r\n",
        ] {
            let r = send(port, text).await;
            assert_eq!(r.status, 400, "{text}: {r:?}");
            assert_eq!(r.header("connection").as_deref(), Some("close"), "{r:?}");
            assert!(r.body.is_empty(), "{r:?}");
        }
        // An HTTP/1.0 request without a Host is held to the Host rule.
        let r = send(port, "GET /health HTTP/1.0\r\n\r\n").await;
        assert_eq!(r.status, 403, "{r:?}");
        assert_eq!(r.body, "forbidden");
        // An empty Host is a Host and is judged by the rule.
        let r = send(
            port,
            "GET /health HTTP/1.1\r\nHost:\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(r.status, 403, "{r:?}");
    }
    // An upgrade request without a Host is an upgrade, refused by the Host rule.
    let r = up(
        l.full_addr.port(),
        "GET /ws HTTP/1.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
    )
    .await;
    assert!(is_bodiless(&r, 403), "{r:?}");
    assert_eq!(hits_len(&hits), 0);
    l.stop().await;
    beyond.stop().await;
}

// @spec DASH-HOST-003, DASH-SRV-HTTP-009
#[tokio::test]
async fn a_port_that_is_taken_is_an_error_naming_the_address_and_port() {
    let blocker = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let taken = blocker.local_addr().unwrap().port();
    let dir = tempfile::tempdir().unwrap();
    let opts = |port, lan_port| ListenerOptions {
        router: routes::router(test_app(dir.path())),
        bind: "127.0.0.1".into(),
        port,
        lan_port,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    };
    let e = start_listeners(opts(taken, 0))
        .await
        .err()
        .expect("the full surface cannot bind");
    assert_eq!(e.label, "full surface");
    assert_eq!(e.address, format!("127.0.0.1:{taken}"));
    assert!(e.to_string().contains(&format!("127.0.0.1:{taken}")), "{e}");
    let e = start_listeners(opts(0, taken))
        .await
        .err()
        .expect("the LAN listener cannot bind");
    assert_eq!(e.label, "LAN");
    assert_eq!(e.address, format!("127.0.0.1:{taken}"));
    // The full surface listener that was bound is released when the LAN listener fails.
    let again = start_listeners(opts(0, 0)).await.unwrap();
    again.stop().await;
}

// @spec DSRV-LAY-002, DASH-HOST-006, DASH-SRV-HTTP-010
#[tokio::test]
async fn the_handle_reports_the_bound_addresses_and_stop_closes_listeners_and_connections() {
    let (l, _) = boot("127.0.0.1", &[]).await;
    assert!(l.full_addr.ip().is_loopback() && l.full_addr.port() != 0);
    assert!(l.lan_addr.port() != 0);
    let mut s = TcpStream::connect(l.full_addr).await.unwrap();
    s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .await
        .unwrap();
    assert_eq!(read_one(&mut s).await.status, 200);
    let (full, lan) = (l.full_addr, l.lan_addr);
    l.stop().await;
    let mut rest = Vec::new();
    let closed = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut rest)).await;
    assert!(closed.is_ok(), "an open connection was closed");
    assert!(TcpStream::connect(full).await.is_err());
    assert!(TcpStream::connect(lan).await.is_err());
}

// @spec DSRV-LAY-002
#[tokio::test]
async fn the_lan_page_count_follows_the_sockets_open_through_the_lan_listener() {
    let (l, _) = boot("127.0.0.1", &[]).await;
    assert_eq!(l.lan_pages.count(), 0);
    let a = l.lan_pages.enter();
    let b = l.lan_pages.enter();
    assert_eq!(l.lan_pages.count(), 2);
    drop(a);
    assert_eq!(l.lan_pages.count(), 1);
    drop(b);
    assert_eq!(l.lan_pages.count(), 0);
    l.stop().await;
}
