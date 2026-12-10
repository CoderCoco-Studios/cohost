//! Config recovery mode's listener over real sockets. Ported from `services/dashboard/test/recovery-listener.test.ts` (DASH-HOST-RCV-001
//! to -003) with the rules of the crate (DSRV-RCV-003, DSRV-HTTP-004). Every store and path is in a fresh temporary directory.
mod common;
mod recovery_site;
use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use cohost_dashboard::listeners::{RecoveryListenerOptions, Timeouts, start_recovery_listener};
use common::*;
use recovery_site::*;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

async fn with_hosts(port: u16, path: &str, hosts: &[&str]) -> (u16, String) {
    let mut t = format!(
        "GET {path} HTTP/{}\r\n",
        if hosts.is_empty() { "1.0" } else { "1.1" }
    );
    for h in hosts {
        t += &format!("Host: {h}\r\n");
    }
    t += "Connection: close\r\n\r\n";
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(t.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut buf)).await;
    let r = parse_response(&buf);
    (r.status, r.text())
}

// @spec DASH-HOST-RCV-001, DASH-HOST-RCV-002, DASH-HOST-RCV-003, DASH-HOST-004, DSRV-RCV-003
#[tokio::test]
async fn the_recovery_listener_applies_the_host_and_origin_rules_a_foreign_origin_on_a_write_is_403_and_writes_nothing()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let port = site.port;
    assert_eq!(
        with_hosts(port, "/recovery", &[&format!("127.0.0.1:{port}")])
            .await
            .0,
        200
    );
    let foreign = with_hosts(port, "/recovery", &["evil.example"]).await;
    assert_eq!(foreign, (403, "forbidden".to_string()));
    for h in LOOPBACK_BROWSER.iter().chain(LOOPBACK_OTHER_ALLOWED) {
        assert_eq!(with_hosts(port, "/recovery", &[h]).await.0, 200, "{h}");
    }
    for h in LOOPBACK_OTHER_SPELLINGS
        .iter()
        .chain(LOOPBACK_REFUSED)
        .chain(&[""])
    {
        assert_eq!(with_hosts(port, "/recovery", &[h]).await, foreign, "{h:?}");
    }
    assert_eq!(with_hosts(port, "/recovery", &[]).await, foreign, "no Host");
    let before = site.db();
    let etag = site.state().await["etag"].clone();
    let a = auth();
    let r = raw(
        port,
        "POST",
        "/recovery/reset-all",
        &[
            ("host", &format!("127.0.0.1:{port}")),
            ("origin", "http://evil.example"),
            ("content-type", "application/json"),
            (a[0].0, a[0].1.as_str()),
        ],
        json!({"etag": etag}).to_string().as_bytes(),
    )
    .await;
    assert_eq!(r.status, 403);
    assert_eq!(site.db(), before, "a refused write writes nothing");
    assert_eq!(site.valid.count(), 0);
    site.stop().await;
}

// @spec DSRV-RCV-003
#[tokio::test]
async fn a_listener_bound_off_loopback_takes_the_allowed_host_names_and_serves_an_upgrade_request_as_an_ordinary_one()
 {
    let site = Site::start(
        Cause::Invalid,
        Opts {
            allowed_hosts: vec!["cohost.lan".into()],
            ..Opts::default()
        },
    )
    .await;
    // The test listener is on loopback, so the loopback rule applies: the allowed name is no loopback name.
    assert_eq!(
        with_hosts(site.port, "/health", &["cohost.lan"]).await.0,
        403
    );
    let r = raw(
        site.port,
        "GET",
        "/health",
        &[
            ("connection", "Upgrade"),
            ("upgrade", "websocket"),
            ("sec-websocket-version", "13"),
            ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ],
        b"",
    )
    .await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (200, "ok"),
        "an upgrade request is an ordinary request here"
    );
    site.stop().await;
}

// @spec DASH-HOST-RCV-002
#[tokio::test]
async fn a_port_that_is_taken_is_an_error_naming_the_address_and_port() {
    let busy = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = busy.local_addr().unwrap().port();
    let r = start_recovery_listener(RecoveryListenerOptions {
        router: Router::new(),
        bind: "127.0.0.1".into(),
        port,
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await;
    let e = r.err().expect("the port is taken");
    assert!(
        e.to_string().starts_with(&format!(
            "dashboard cannot listen on 127.0.0.1:{port} (config recovery): "
        )),
        "{e}"
    );
}

type Hits = Arc<Mutex<Vec<String>>>;

fn reading() -> (Router, Hits) {
    let hits: Hits = Arc::default();
    let h = hits.clone();
    let router = Router::new().fallback(move |req: Request| {
        let h = h.clone();
        async move {
            let line = format!("{} {}", req.method(), req.uri());
            let n = axum::body::to_bytes(req.into_body(), usize::MAX)
                .await
                .map_or(0, |b| b.len());
            h.lock().unwrap().push(format!("{line} {n}"));
            (StatusCode::OK, "ok")
        }
    });
    (router, hits)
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

async fn boot(router: Router) -> cohost_dashboard::listeners::RecoveryListener {
    start_recovery_listener(RecoveryListenerOptions {
        router,
        bind: "127.0.0.1".into(),
        port: 0,
        allowed_hosts: vec![],
        timeouts: short(),
    })
    .await
    .unwrap()
}

// @spec DSRV-HTTP-004
#[tokio::test]
async fn the_recovery_listener_answers_408_and_closes_when_a_header_block_has_not_arrived_in_time()
{
    let (router, hits) = reading();
    let l = boot(router).await;
    let mut s = TcpStream::connect(l.addr).await.unwrap();
    let started = Instant::now();
    s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n")
        .await
        .unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut buf)).await;
    let waited = started.elapsed();
    let r = parse_response(&buf);
    assert_eq!(r.status, 408, "{r:?}");
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert!(
        waited >= Duration::from_millis(300),
        "no earlier than the limit: {waited:?}"
    );
    assert!(waited < Duration::from_secs(5), "soon after it: {waited:?}");
    assert!(hits.lock().unwrap().is_empty());
    l.stop().await;
}

// @spec DSRV-HTTP-004
#[tokio::test]
async fn the_recovery_listener_answers_408_when_a_request_has_not_arrived_whole_in_time_body_included()
 {
    let (router, hits) = reading();
    let l = boot(router).await;
    let mut s = TcpStream::connect(l.addr).await.unwrap();
    let started = Instant::now();
    s.write_all(b"POST /sink HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 100\r\n\r\nabc")
        .await
        .unwrap();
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
    let r = parse_response(&buf);
    assert_eq!(r.status, 408, "{r:?}");
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert!(
        waited >= Duration::from_millis(1000),
        "no earlier than the limit: {waited:?}"
    );
    assert!(waited < Duration::from_secs(5), "soon after it: {waited:?}");
    assert!(
        hits.lock().unwrap().is_empty(),
        "the request was never whole"
    );
    l.stop().await;
}

// @spec DSRV-HTTP-004, DSRV-HTTP-005
#[tokio::test]
async fn a_whole_request_is_answered_and_a_kept_alive_connection_that_idles_is_closed_without_an_answer()
 {
    let (router, _) = reading();
    let l = boot(router).await;
    let mut s = TcpStream::connect(l.addr).await.unwrap();
    s.write_all(b"GET /x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .await
        .unwrap();
    let r = read_response(&mut s).await;
    assert_eq!(r.status, 200);
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut rest)).await;
    assert!(rest.is_empty(), "closed without a word: {rest:?}");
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
async fn the_recovery_listeners_request_limit_closes_without_a_408_once_the_response_has_started() {
    let router = Router::new().fallback(|_req: Request| async move {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            let _ = tx.send("part1".into()).await;
            tokio::time::sleep(Duration::from_secs(3)).await;
            let _ = tx.send("part2".into()).await;
        });
        axum::response::Response::new(axum::body::Body::new(Fed(rx)))
    });
    let l = boot(router).await;
    let mut s = TcpStream::connect(l.addr).await.unwrap();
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
