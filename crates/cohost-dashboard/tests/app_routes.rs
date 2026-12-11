//! What the library offers the app that embeds it, second half: the handler for the paths under `/app/` (DSRV-EMB-003 to -005,
//! DSRV-EMB-011 to -013, DSRV-EMB-019, DSRV-RTE-117, DASH-HOST-RCV-010, DASH-SRV-CTRL-004). The handler here is a fake that records
//! what it was given and answers what a test programmed; no desktop behaviour is built (DESK-PROC-006 to -008, -012, -013, -020 belong
//! to the app). Every location is in a temporary directory, every port is the kernel's, and an order is made by a channel or a notify,
//! never by a sleep.
mod common;
mod recovery_site;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use cohost_dashboard::body::BODY_LIMIT;
use cohost_dashboard::embed::{AppHandler, AppRequest, AppResponse};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners_with_app};
use cohost_dashboard::routes;
use common::*;
use recovery_site::{Cause, Opts, Site};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<AppRequest>>>;

/// What a test steers a fake handler with.
#[derive(Clone, Default)]
struct Steer {
    /// Told when `/app/hold` has been given to the handler.
    arrived: Arc<Notify>,
    /// `/app/hold` answers once this is notified.
    release: Arc<Notify>,
}

/// A handler that records each request and answers by path: `/app/made` with a status, headers and a body that are not UTF-8 text,
/// `/app/hold` when released, anything else 200 `handled`.
fn fake(steer: Steer) -> (AppHandler, Seen) {
    let seen: Seen = Arc::default();
    let log = seen.clone();
    let handler: AppHandler = Arc::new(move |req: AppRequest| {
        let (log, steer) = (log.clone(), steer.clone());
        Box::pin(async move {
            let path = req.path.clone();
            log.lock().unwrap().push(req);
            let mut headers = HeaderMap::new();
            match path.as_str() {
                "/app/made" => {
                    headers.insert("x-made-by", HeaderValue::from_static("the-handler"));
                    headers.append("set-cookie", HeaderValue::from_static("a=1"));
                    headers.append("set-cookie", HeaderValue::from_static("b=2"));
                    headers.insert(
                        "content-type",
                        HeaderValue::from_static("application/x-test"),
                    );
                    AppResponse {
                        status: StatusCode::CREATED,
                        headers,
                        body: vec![0xff, 0x00, b'x', 0xfe],
                    }
                }
                "/app/panic" => panic!("the handler broke on purpose"),
                "/app/badlen" => {
                    for (k, v) in [
                        ("content-length", "3"),
                        ("transfer-encoding", "chunked"),
                        ("connection", "upgrade"),
                        ("keep-alive", "timeout=99"),
                        ("upgrade", "websocket"),
                        ("x-kept", "yes"),
                    ] {
                        headers.insert(k, HeaderValue::from_static(v));
                    }
                    AppResponse {
                        status: StatusCode::OK,
                        headers,
                        body: b"hello world".to_vec(),
                    }
                }
                "/app/switch" => AppResponse {
                    status: StatusCode::SWITCHING_PROTOCOLS,
                    headers,
                    body: Vec::new(),
                },
                "/app/hold" => {
                    steer.arrived.notify_one();
                    steer.release.notified().await;
                    AppResponse {
                        status: StatusCode::OK,
                        headers,
                        body: b"released".to_vec(),
                    }
                }
                _ => AppResponse {
                    status: StatusCode::OK,
                    headers,
                    body: b"handled".to_vec(),
                },
            }
        }) as cohost_dashboard::embed::AppFuture
    });
    (handler, seen)
}

/// The head's lines in order of text: the same answer however the headers came to be ordered.
fn sorted_head(r: &Resp) -> Vec<String> {
    let mut l: Vec<String> = r
        .head
        .lines()
        .filter(|l| !l.to_lowercase().starts_with("date:"))
        .map(str::to_string)
        .collect();
    l.sort();
    l
}

fn count(seen: &Seen) -> usize {
    seen.lock().unwrap().len()
}

struct Up {
    l: Listeners,
    full: u16,
    lan: u16,
    _dir: tempfile::TempDir,
}

/// The real routes over the real gate (a control token is set), on both listeners.
async fn serve(app: Option<AppHandler>) -> Up {
    let dir = tempfile::tempdir().unwrap();
    let l = start_listeners_with_app(
        ListenerOptions {
            router: routes::router(test_app(dir.path())),
            bind: "127.0.0.1".into(),
            port: 0,
            lan_port: 0,
            lan_host: Some("127.0.0.1".into()),
            allowed_hosts: vec![],
            timeouts: Timeouts::default(),
        },
        app,
    )
    .await
    .unwrap();
    Up {
        full: l.full_addr.port(),
        lan: l.lan_addr.port(),
        l,
        _dir: dir,
    }
}

const CROSS_SITE: (&str, &str) = ("Origin", "http://evil.example");

// @spec DSRV-EMB-003, DASH-SRV-CTRL-004
#[tokio::test]
async fn the_handler_is_given_a_request_under_app_with_no_token_and_no_cookie_and_the_gate_still_guards_the_rest()
 {
    let (h, seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let r = raw(
        up.full,
        "POST",
        "/app/raise?x=1&y=%20z",
        &[("X-Cohost-Raise", "n"), ("Content-Type", "text/plain")],
        b"hello",
    )
    .await;
    assert_eq!((r.status, r.text().as_str()), (200, "handled"));
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let q = &seen[0];
    assert_eq!(q.method, "POST");
    assert_eq!(q.path, "/app/raise");
    assert_eq!(q.query, "?x=1&y=%20z");
    assert_eq!(q.body, b"hello");
    assert_eq!(q.headers["x-cohost-raise"], "n");
    // The gate is still there for a route outside `/app/`: the same request with no token is refused.
    let r = raw(up.full, "POST", "/control", &[], b"{}").await;
    assert_eq!(r.status, 401);
    up.l.stop().await;
}

// @spec DSRV-EMB-003
#[tokio::test]
async fn the_status_headers_and_body_the_handler_gives_are_sent_as_given() {
    let (h, _seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let r = raw(up.full, "GET", "/app/made", &[], b"").await;
    assert_eq!(r.status, 201);
    assert_eq!(r.header("x-made-by").as_deref(), Some("the-handler"));
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/x-test")
    );
    assert_eq!(r.all("set-cookie"), vec!["a=1", "b=2"]);
    assert_eq!(r.body, vec![0xff, 0x00, b'x', 0xfe]);
    up.l.stop().await;
}

// @spec DSRV-EMB-003
#[tokio::test]
async fn a_handler_that_is_slow_holds_no_lock_and_other_requests_are_answered_meanwhile() {
    let steer = Steer::default();
    let (h, _seen) = fake(steer.clone());
    let up = serve(Some(h)).await;
    let port = up.full;
    let held = tokio::spawn(async move { raw(port, "GET", "/app/hold", &[], b"").await });
    steer.arrived.notified().await;
    let r = raw(up.full, "GET", "/health", &[], b"").await;
    assert_eq!((r.status, r.text().as_str()), (200, "ok"));
    let second = raw(up.full, "GET", "/app/other", &[], b"").await;
    assert_eq!(second.text(), "handled");
    steer.release.notify_one();
    let r = held.await.unwrap();
    assert_eq!((r.status, r.text().as_str()), (200, "released"));
    up.l.stop().await;
}

// @spec DSRV-EMB-004
#[tokio::test]
async fn with_no_handler_a_request_under_app_is_the_404_of_any_unknown_path() {
    let up = serve(None).await;
    let unknown = raw(up.full, "GET", "/nothing-here", &[], b"").await;
    for (m, p) in [
        ("GET", "/app/identity"),
        ("POST", "/app/raise"),
        ("GET", "/app/"),
        ("PUT", "/app/x/y"),
    ] {
        let r = raw(up.full, m, p, &[], b"").await;
        assert_eq!((r.status, r.text()), (404, "not found".into()), "{m} {p}");
        assert_eq!(sorted_head(&r), sorted_head(&unknown), "{m} {p}");
    }
    up.l.stop().await;
}

// @spec DSRV-EMB-005
#[tokio::test]
async fn the_lan_listener_answers_a_request_under_app_404_with_or_without_a_handler() {
    let (h, seen) = fake(Steer::default());
    let with = serve(Some(h)).await;
    let without = serve(None).await;
    for up in [&with, &without] {
        for (m, p) in [
            ("GET", "/app/identity"),
            ("HEAD", "/app/identity"),
            ("POST", "/app/raise"),
            ("GET", "/app/"),
            ("DELETE", "/app/x"),
        ] {
            let r = raw(up.lan, m, p, &[], b"").await;
            assert_eq!(r.status, 404, "{m} {p}");
            if m != "HEAD" {
                assert_eq!(r.text(), "not found", "{m} {p}");
            }
        }
    }
    assert_eq!(
        count(&seen),
        0,
        "the LAN listener never gives the handler a request"
    );
    // The full surface of the same server does.
    let r = raw(with.full, "GET", "/app/identity", &[], b"").await;
    assert_eq!(r.text(), "handled");
    with.l.stop().await;
    without.l.stop().await;
}

// @spec DSRV-EMB-011
#[tokio::test]
async fn a_request_the_host_rule_refuses_never_reaches_the_handler_and_an_answered_one_does() {
    let (h, seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    for host in [
        "evil.example",
        "evil.example:1",
        "127.1",
        "user@localhost",
        "",
    ] {
        let r = raw(up.full, "GET", "/app/identity", &[("Host", host)], b"").await;
        assert_eq!(
            (r.status, r.text()),
            (403, "forbidden".into()),
            "Host {host:?}"
        );
    }
    assert_eq!(count(&seen), 0, "the handler saw a refused host");
    let r = raw(
        up.full,
        "GET",
        "/app/identity",
        &[("Host", "localhost:3000")],
        b"",
    )
    .await;
    assert_eq!(r.text(), "handled");
    assert_eq!(count(&seen), 1);
    up.l.stop().await;
}

// @spec DSRV-EMB-012
#[tokio::test]
async fn a_cross_site_origin_on_a_request_under_app_reaches_the_handler_and_is_refused_on_any_other_route()
 {
    let (h, seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let other = raw(up.full, "POST", "/control", &[CROSS_SITE], b"{}").await;
    assert_eq!(
        (other.status, other.text()),
        (403, "forbidden".into()),
        "the Origin rule of the listener still binds every other path"
    );
    for m in ["POST", "PUT", "DELETE", "PATCH"] {
        let r = raw(up.full, m, "/app/raise", &[CROSS_SITE], b"").await;
        assert_eq!((r.status, r.text()), (200, "handled".into()), "{m}");
    }
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 4);
    assert!(
        seen.iter()
            .all(|q| q.headers["origin"] == "http://evil.example")
    );
    up.l.stop().await;
}

// @spec DSRV-EMB-019
#[tokio::test]
async fn a_body_over_the_cap_is_refused_413_before_the_handler_and_one_at_the_cap_is_given_whole() {
    let (h, seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let over = vec![b'a'; BODY_LIMIT + 1];
    let r = raw(up.full, "POST", "/app/raise", &[], &over).await;
    assert_eq!((r.status, r.text()), (413, "body too large".into()));
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert_eq!(count(&seen), 0, "the handler saw an oversized body");
    let at = vec![b'a'; BODY_LIMIT];
    let r = raw(up.full, "POST", "/app/raise", &[], &at).await;
    assert_eq!(r.status, 200);
    assert_eq!(seen.lock().unwrap()[0].body.len(), BODY_LIMIT);
    up.l.stop().await;
}

// @spec DSRV-EMB-003, DSRV-EMB-019
#[tokio::test]
async fn the_path_the_handler_is_given_is_the_normalised_one_and_only_a_path_that_begins_app_slash_reaches_it()
 {
    let (h, seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    // (target as sent, the path the handler is given, or none when the request does not reach it)
    let cases: &[(&str, Option<&str>)] = &[
        ("/app/identity", Some("/app/identity")),
        ("/app/", Some("/app/")),
        ("/app//x", Some("/app//x")),
        ("/app/./identity", Some("/app/identity")),
        ("/x/../app/identity", Some("/app/identity")),
        ("/app/a/../identity", Some("/app/identity")),
        ("/app/%2Fx", Some("/app/%2Fx")),
        ("/app/x?y=1", Some("/app/x")),
        ("/app", None),
        ("/app?x=1", None),
        ("/app/../x", None),
        ("/app/%2e%2e/x", None),
        ("/app/a/%2E%2E/../x", None),
        ("/APP/x", None),
        ("/%61pp/x", None),
        ("/ap/app/x", None),
        ("//app/x", None),
        ("/application/x", None),
    ];
    for (target, want) in cases {
        let before = count(&seen);
        let r = raw(up.full, "GET", target, &[], b"").await;
        let after = seen.lock().unwrap();
        match want {
            Some(path) => {
                assert_eq!(after.len(), before + 1, "{target}");
                assert_eq!(after[before].path, *path, "{target}");
                assert_eq!(r.text(), "handled", "{target}");
            }
            None => {
                assert_eq!(after.len(), before, "{target} reached the handler");
                assert_ne!(r.text(), "handled", "{target}");
            }
        }
    }
    up.l.stop().await;
}

// ---------------------------------------------------------------------------------------------------- config recovery mode

async fn recovering(app: Option<AppHandler>, timeouts: Timeouts) -> Site {
    Site::start(
        Cause::Invalid,
        Opts {
            app,
            timeouts,
            ..Opts::default()
        },
    )
    .await
}

// @spec DSRV-EMB-013, DSRV-EMB-003, DSRV-EMB-012, DSRV-RTE-117, DASH-HOST-RCV-010
#[tokio::test]
async fn recovery_mode_gives_the_handler_a_request_under_app_and_answers_every_other_unrouted_path_503()
 {
    let (h, seen) = fake(Steer::default());
    let site = recovering(Some(h), Timeouts::default()).await;
    let r = raw(site.port, "GET", "/app/identity", &[], b"").await;
    assert_eq!((r.status, r.text().as_str()), (200, "handled"));
    let r = raw(site.port, "POST", "/app/raise", &[CROSS_SITE], b"x").await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (200, "handled"),
        "no Origin rule of the server's"
    );
    let r = raw(site.port, "GET", "/app/made", &[], b"").await;
    assert_eq!(
        (r.status, r.header("x-made-by")),
        (201, Some("the-handler".into()))
    );
    assert_eq!(count(&seen), 3);
    for (m, p) in [
        ("GET", "/anything"),
        ("GET", "/app"),
        ("GET", "/app/../x"),
        ("POST", "/anything"),
        ("DELETE", "/apple/x"),
    ] {
        let r = raw(site.port, m, p, &[], b"").await;
        assert_eq!(r.status, 503, "{m} {p}");
        assert!(r.text().contains("config recovery mode"), "{}", r.text());
    }
    // The token that a request carries or lacks changes no answer (DSRV-RTE-117).
    let r = raw(
        site.port,
        "GET",
        "/anything",
        &[("Authorization", &format!("Bearer {TOKEN}"))],
        b"",
    )
    .await;
    assert_eq!(r.status, 503);
    assert_eq!(count(&seen), 3, "no other path reached the handler");
    site.stop().await;
}

// @spec DSRV-EMB-013, DSRV-EMB-004
#[tokio::test]
async fn recovery_mode_with_no_handler_answers_a_request_under_app_404_and_the_rest_still_503() {
    let site = recovering(None, Timeouts::default()).await;
    for (m, p) in [
        ("GET", "/app/identity"),
        ("POST", "/app/raise"),
        ("GET", "/app/"),
    ] {
        let r = raw(site.port, m, p, &[], b"").await;
        assert_eq!((r.status, r.text()), (404, "not found".into()), "{m} {p}");
    }
    assert_eq!(
        raw(site.port, "GET", "/anything", &[], b"").await.status,
        503
    );
    site.stop().await;
}

// @spec DSRV-EMB-013, DSRV-EMB-011
#[tokio::test]
async fn recovery_mode_applies_the_host_rule_before_the_handler() {
    let (h, seen) = fake(Steer::default());
    let site = recovering(Some(h), Timeouts::default()).await;
    for host in ["evil.example", "127.1", ""] {
        let r = raw(site.port, "GET", "/app/identity", &[("Host", host)], b"").await;
        assert_eq!(
            (r.status, r.text()),
            (403, "forbidden".into()),
            "Host {host:?}"
        );
    }
    assert_eq!(count(&seen), 0);
    site.stop().await;
}

// @spec DSRV-EMB-019, DSRV-EMB-013
#[tokio::test]
async fn recovery_mode_refuses_a_body_over_the_cap_before_the_handler() {
    let (h, seen) = fake(Steer::default());
    let site = recovering(Some(h), Timeouts::default()).await;
    let r = raw(
        site.port,
        "POST",
        "/app/raise",
        &[],
        &vec![b'a'; BODY_LIMIT + 1],
    )
    .await;
    assert_eq!((r.status, r.text()), (413, "body too large".into()));
    assert_eq!(count(&seen), 0);
    site.stop().await;
}

// @spec DSRV-EMB-019, DSRV-EMB-013
#[tokio::test]
async fn a_request_under_app_whose_body_does_not_arrive_in_time_is_answered_408_and_never_reaches_the_handler()
 {
    let (h, seen) = fake(Steer::default());
    let timeouts = Timeouts {
        header: Duration::from_millis(2000),
        request: Duration::from_millis(300),
        idle: Duration::from_millis(2000),
        tick: Duration::from_millis(20),
        ..Timeouts::default()
    };
    let site = recovering(Some(h), timeouts).await;
    let mut s = TcpStream::connect(("127.0.0.1", site.port)).await.unwrap();
    s.write_all(
        format!(
            "POST /app/raise HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: 10\r\n\r\nabc",
            site.port
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut got = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut got)).await;
    let r = parse_response(&got);
    assert_eq!(r.status, 408, "{}", String::from_utf8_lossy(&got));
    assert_eq!(
        count(&seen),
        0,
        "the handler saw a request that never arrived whole"
    );
    site.stop().await;
}

const UPGRADE: [(&str, &str); 3] = [
    ("Upgrade", "websocket"),
    ("Connection", "Upgrade"),
    ("Sec-WebSocket-Version", "13"),
];

/// One request written as given on its own connection, read to the end.
async fn send(port: u16, request: &str) -> Resp {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut got = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut got)).await;
    parse_response(&got)
}

// @spec DSRV-EMB-004, DSRV-EMB-012
#[tokio::test]
async fn with_no_handler_the_origin_rule_binds_a_request_under_app_as_any_other_path_on_both_listeners()
 {
    let up = serve(None).await;
    for m in ["POST", "PUT", "DELETE", "PATCH"] {
        let r = raw(up.full, m, "/app/raise", &[CROSS_SITE], b"").await;
        assert_eq!((r.status, r.text()), (403, "forbidden".into()), "{m}");
    }
    let r = raw(up.full, "GET", "/app/raise", &[CROSS_SITE], b"").await;
    assert_eq!(r.status, 404, "a read carries no Origin rule");
    up.l.stop().await;
    let site = recovering(None, Timeouts::default()).await;
    for m in ["POST", "PUT", "DELETE", "PATCH"] {
        let r = raw(site.port, m, "/app/raise", &[CROSS_SITE], b"").await;
        assert_eq!((r.status, r.text()), (403, "forbidden".into()), "{m}");
    }
    let r = raw(site.port, "POST", "/app/raise", &[], b"").await;
    assert_eq!(r.status, 404);
    site.stop().await;
}

// @spec DSRV-EMB-005
#[tokio::test]
async fn the_lan_listener_treats_a_request_under_app_as_any_path_outside_its_allow_list_even_with_a_handler()
 {
    let (h, seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let r = raw(up.lan, "POST", "/app/raise", &[CROSS_SITE], b"").await;
    assert_eq!((r.status, r.text()), (403, "forbidden".into()));
    let other = raw(up.lan, "POST", "/control", &[CROSS_SITE], b"{}").await;
    assert_eq!((other.status, other.text()), (403, "forbidden".into()));
    let same = raw(
        up.lan,
        "POST",
        "/app/raise",
        &[("Origin", &format!("http://127.0.0.1:{}", up.lan))],
        b"",
    )
    .await;
    assert_eq!(same.status, 404);
    assert_eq!(count(&seen), 0);
    up.l.stop().await;
}

// @spec DSRV-EMB-003
#[tokio::test]
async fn a_handler_that_panics_is_answered_as_any_failed_request_and_the_listener_serves_on() {
    let (h, _seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let r = raw(up.full, "GET", "/app/panic", &[], b"").await;
    assert_eq!(r.status, 500);
    assert!(
        r.text().contains("the handler broke on purpose"),
        "{}",
        r.text()
    );
    assert_eq!(
        raw(up.full, "GET", "/app/identity", &[], b"").await.text(),
        "handled"
    );
    up.l.stop().await;
}

// @spec DSRV-EMB-013, DASH-HOST-RCV-010
#[tokio::test]
async fn in_recovery_mode_a_handler_that_panics_is_the_generic_500_and_the_listener_serves_on() {
    let (h, _seen) = fake(Steer::default());
    let site = recovering(Some(h), Timeouts::default()).await;
    let r = raw(site.port, "GET", "/app/panic", &[], b"").await;
    assert_eq!(r.status, 500);
    let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(body["ok"], false);
    assert!(
        !r.text().contains("the handler broke on purpose"),
        "the error is for the log only: {}",
        r.text()
    );
    assert_eq!(
        raw(site.port, "GET", "/app/identity", &[], b"")
            .await
            .text(),
        "handled"
    );
    site.stop().await;
}

// @spec DSRV-EMB-021
#[tokio::test]
async fn the_server_frames_the_answer_so_a_handlers_framing_and_connection_headers_are_dropped() {
    let (h, _seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let r = raw(up.full, "GET", "/app/badlen", &[], b"").await;
    assert_eq!((r.status, r.text().as_str()), (200, "hello world"));
    assert_eq!(r.header("content-length").as_deref(), Some("11"));
    for gone in ["transfer-encoding", "keep-alive", "upgrade"] {
        assert_eq!(r.header(gone), None, "{gone}");
    }
    assert!(
        !r.header("connection")
            .unwrap_or_default()
            .to_lowercase()
            .contains("upgrade"),
        "{:?}",
        r.header("connection")
    );
    assert_eq!(r.header("x-kept").as_deref(), Some("yes"));
    up.l.stop().await;
}

// @spec DSRV-EMB-022
#[tokio::test]
async fn a_handler_that_answers_with_an_informational_status_is_answered_500() {
    let (h, _seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let r = raw(up.full, "GET", "/app/switch", &[], b"").await;
    assert_eq!(r.status, 500);
    assert_eq!(
        raw(up.full, "GET", "/app/identity", &[], b"").await.text(),
        "handled"
    );
    up.l.stop().await;
}

// @spec DSRV-EMB-020, DSRV-EMB-013
#[tokio::test]
async fn an_upgrade_request_under_app_never_reaches_the_handler_in_either_mode() {
    let (h, seen) = fake(Steer::default());
    let up = serve(Some(h.clone())).await;
    let site = recovering(Some(h), Timeouts::default()).await;
    for port in [up.full, up.lan, site.port] {
        let r = raw(port, "GET", "/app/identity", &UPGRADE, b"").await;
        assert_eq!(r.status, 400, "port {port}");
        let r = raw(
            port,
            "GET",
            "/app/identity",
            &[UPGRADE[0], UPGRADE[1], ("Host", "evil.example")],
            b"",
        )
        .await;
        assert_eq!(r.status, 403, "a refused host is a 403 first, port {port}");
        let r = raw(
            port,
            "GET",
            "/app/identity",
            &[UPGRADE[0], UPGRADE[1], CROSS_SITE],
            b"",
        )
        .await;
        assert_eq!(
            r.status, 403,
            "a cross-site Origin is refused as on /ws, port {port}"
        );
    }
    assert_eq!(count(&seen), 0);
    // A request that is not an upgrade request still reaches it.
    assert_eq!(
        raw(site.port, "GET", "/app/identity", &[], b"")
            .await
            .text(),
        "handled"
    );
    up.l.stop().await;
    site.stop().await;
}

// @spec DSRV-EMB-011
#[tokio::test]
async fn a_request_with_no_host_is_refused_and_an_absolute_target_is_judged_by_its_host_header_alone()
 {
    let (h, seen) = fake(Steer::default());
    let up = serve(Some(h)).await;
    let r = send(
        up.full,
        "GET /app/identity HTTP/1.0\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(r.status, 403, "HTTP/1.0 names no host");
    assert_eq!(count(&seen), 0);
    // The rules judge the Host header, as for every path: a loopback Host with an absolute target naming another host is served, and the
    // handler is given the target's path.
    let r = send(
        up.full,
        &format!(
            "GET http://evil.example/app/x HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            up.full
        ),
    )
    .await;
    assert_eq!((r.status, r.text().as_str()), (200, "handled"));
    assert_eq!(seen.lock().unwrap()[0].path, "/app/x");
    up.l.stop().await;
}
