//! The request limits of the LAN listener and of config recovery mode's listener, at their real bounds (DSRV-HTTP-004): a header block
//! has 60 s and a whole request, body included, has 300 s.
//!
//! Every test runs on the paused tokio clock and moves it with explicit advances: the listener's timers read the tokio clock, so a
//! limit is crossed by one tick of the clock and no test waits in real time. The routers are plain (no blocking call, no store), so
//! the paused runtime is never idle while a request is still on its way to its answer, and the clock never moves on its own.
//! Every socket is on loopback and no path or store is touched.
mod common;
use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use cohost_dashboard::listeners::{
    ListenerOptions, Listeners, RecoveryListener, RecoveryListenerOptions, Timeouts,
    start_listeners, start_recovery_listener,
};
use common::{Resp, parse_response};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const HEADER_LIMIT: Duration = Duration::from_secs(60);
const REQUEST_LIMIT: Duration = Duration::from_secs(300);
const TICK: Duration = Duration::from_secs(1);

/// The listeners that hold the limits.
#[derive(Clone, Copy, Debug)]
enum Which {
    Lan,
    Recovery,
}

enum Up {
    Lan(Listeners),
    Recovery(RecoveryListener),
}

impl Up {
    async fn stop(self) {
        match self {
            Up::Lan(l) => l.stop().await,
            Up::Recovery(l) => l.stop().await,
        }
    }
}

/// The listener with the default timers, which are the real bounds.
async fn boot(which: Which, router: Router) -> (Up, SocketAddr) {
    assert_eq!(Timeouts::default().header, HEADER_LIMIT);
    assert_eq!(Timeouts::default().request, REQUEST_LIMIT);
    assert_eq!(Timeouts::default().tick, TICK);
    match which {
        Which::Lan => {
            let l = start_listeners(ListenerOptions {
                router,
                bind: "127.0.0.1".into(),
                port: 0,
                lan_port: 0,
                lan_host: Some("127.0.0.1".into()),
                allowed_hosts: vec![],
                timeouts: Timeouts::default(),
            })
            .await
            .unwrap();
            let addr = l.lan_addr;
            (Up::Lan(l), addr)
        }
        Which::Recovery => {
            let l = start_recovery_listener(RecoveryListenerOptions {
                router,
                bind: "127.0.0.1".into(),
                port: 0,
                allowed_hosts: vec![],
                timeouts: Timeouts::default(),
            })
            .await
            .unwrap();
            let addr = l.addr;
            (Up::Recovery(l), addr)
        }
    }
}

type Hits = Arc<Mutex<Vec<String>>>;

/// A router that reads each whole body before it answers.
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

/// Lets the listener accept the connection and read what was written, with no other time passing: the clock moves by 1 ms, which is
/// less than a tick, and only after every task that has work (the loopback delivers a write at once) has run.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

/// Whether the server has neither answered nor closed.
fn silent(s: &TcpStream) -> bool {
    let mut b = [0u8; 16];
    matches!(s.try_read(&mut b), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
}

/// The answer, read to the end of the connection. It is already written when the clock has reached the limit, so a second of the
/// paused clock is more than it needs; a missing answer fails here instead of hanging.
async fn answer(s: &mut TcpStream) -> Resp {
    let mut buf = Vec::new();
    tokio::time::timeout(Duration::from_secs(1), s.read_to_end(&mut buf))
        .await
        .expect("an answer, and the connection closed")
        .unwrap();
    parse_response(&buf)
}

const OPEN_HEAD: &[u8] = b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n";
const CLOSE_HEAD_END: &[u8] = b"Connection: close\r\n\r\n";

// @spec DSRV-HTTP-004
#[tokio::test(start_paused = true)]
async fn a_header_block_that_is_whole_one_tick_before_60_s_is_served_and_one_that_is_not_whole_at_60_s_is_answered_408_and_closed()
 {
    for which in [Which::Lan, Which::Recovery] {
        let (router, hits) = reading();
        let (up, addr) = boot(which, router).await;

        // One tick early: the block is whole 59 s after the connection, and is served.
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(OPEN_HEAD).await.unwrap();
        settle().await;
        tokio::time::advance(HEADER_LIMIT - TICK).await;
        assert!(
            silent(&s),
            "{which:?}: nothing is answered before the limit"
        );
        s.write_all(CLOSE_HEAD_END).await.unwrap();
        let r = answer(&mut s).await;
        assert_eq!(r.status, 200, "{which:?}: {r:?}");
        assert_eq!(hits.lock().unwrap().len(), 1, "{which:?}");

        // One tick late: 60 s after the connection the block is still not whole.
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(OPEN_HEAD).await.unwrap();
        settle().await;
        tokio::time::advance(HEADER_LIMIT - TICK).await;
        assert!(silent(&s), "{which:?}: 59 s is inside the limit");
        tokio::time::advance(TICK).await;
        let r = answer(&mut s).await;
        assert_eq!(r.status, 408, "{which:?}: {r:?}");
        assert_eq!(r.header("connection").as_deref(), Some("close"));
        assert_eq!(hits.lock().unwrap().len(), 1, "{which:?}: never routed");
        up.stop().await;
    }
}

const POST_HEAD: &[u8] =
    b"POST /sink HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 100\r\nConnection: close\r\n\r\nabc";

// @spec DSRV-HTTP-004
#[tokio::test(start_paused = true)]
async fn a_request_whose_body_is_whole_one_tick_before_300_s_is_served_and_one_that_is_not_whole_at_300_s_is_answered_408_and_closed()
 {
    for which in [Which::Lan, Which::Recovery] {
        let (router, hits) = reading();
        let (up, addr) = boot(which, router).await;

        // The header block is whole at once, so only the request limit applies, whatever the header limit is.
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(POST_HEAD).await.unwrap();
        settle().await;
        tokio::time::advance(REQUEST_LIMIT - TICK).await;
        assert!(
            silent(&s),
            "{which:?}: nothing is answered before the limit"
        );
        s.write_all(&[b'x'; 97]).await.unwrap();
        let r = answer(&mut s).await;
        assert_eq!(r.status, 200, "{which:?}: {r:?}");
        assert_eq!(*hits.lock().unwrap(), vec!["POST /sink 100".to_string()]);

        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(POST_HEAD).await.unwrap();
        settle().await;
        tokio::time::advance(REQUEST_LIMIT - TICK).await;
        assert!(silent(&s), "{which:?}: 299 s is inside the limit");
        tokio::time::advance(TICK).await;
        let r = answer(&mut s).await;
        assert_eq!(r.status, 408, "{which:?}: {r:?}");
        assert_eq!(r.header("connection").as_deref(), Some("close"));
        assert_eq!(hits.lock().unwrap().len(), 1, "{which:?}: never whole");
        up.stop().await;
    }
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

/// A router whose one answer begins at once with `part1` and goes on when the test sends on the returned sender.
fn streaming() -> (Router, tokio::sync::mpsc::Sender<axum::body::Bytes>) {
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    let rx = Arc::new(Mutex::new(Some(rx)));
    let router = Router::new().fallback(move |_req: Request| {
        let rx = rx.clone();
        async move {
            let rx = rx.lock().unwrap().take().expect("one request");
            axum::response::Response::new(axum::body::Body::new(Fed(rx)))
        }
    });
    (router, tx)
}

// @spec DSRV-HTTP-004
#[tokio::test(start_paused = true)]
async fn a_response_that_has_started_is_closed_without_a_408_at_300_s_when_the_request_is_not_whole_and_is_never_cut_when_it_is()
 {
    for which in [Which::Lan, Which::Recovery] {
        // The request never arrives whole (3 of 100 body bytes) but the handler has answered and begun its body.
        let (router, tx) = streaming();
        let (up, addr) = boot(which, router).await;
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(POST_HEAD).await.unwrap();
        tx.send("part1".into()).await.unwrap();
        settle().await;
        tokio::time::advance(REQUEST_LIMIT - TICK).await;
        tx.send("part2".into()).await.unwrap();
        settle().await;
        tokio::time::advance(TICK).await;
        let mut buf = Vec::new();
        tokio::time::timeout(Duration::from_secs(1), s.read_to_end(&mut buf))
            .await
            .expect("closed at the request limit")
            .unwrap();
        drop(tx);
        let text = String::from_utf8_lossy(&buf).to_string();
        assert!(text.starts_with("HTTP/1.1 200"), "{which:?}: {text:?}");
        assert!(text.contains("part1"), "{which:?}: {text:?}");
        assert!(text.contains("part2"), "sent inside the limit: {text:?}");
        assert!(
            !text.contains("408"),
            "{which:?}: no 408 inside a started response: {text:?}"
        );
        assert!(
            !text.ends_with("0\r\n\r\n"),
            "{which:?}: cut, not ended: {text:?}"
        );
        up.stop().await;

        // The request is whole: the long response runs past 300 s and ends as the handler ends it.
        let (router, tx) = streaming();
        let (up, addr) = boot(which, router).await;
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        tx.send("part1".into()).await.unwrap();
        settle().await;
        tokio::time::advance(REQUEST_LIMIT + HEADER_LIMIT + TICK).await;
        tx.send("part2".into()).await.unwrap();
        drop(tx);
        let mut buf = Vec::new();
        tokio::time::timeout(Duration::from_secs(1), s.read_to_end(&mut buf))
            .await
            .expect("the response ended")
            .unwrap();
        let text = String::from_utf8_lossy(&buf).to_string();
        assert!(
            text.contains("part1") && text.contains("part2"),
            "{which:?}: {text:?}"
        );
        assert!(
            text.ends_with("0\r\n\r\n"),
            "{which:?}: ended whole: {text:?}"
        );
        up.stop().await;
    }
}

// @spec DSRV-HTTP-004, DSRV-WS-007
#[tokio::test(start_paused = true)]
async fn an_upgraded_connection_on_the_lan_listener_is_cut_by_no_limit_however_long_it_stays() {
    let held = Arc::new(tokio::sync::Notify::new());
    let h = held.clone();
    let router = Router::new().fallback(move |mut req: Request| {
        let h = h.clone();
        async move {
            let on = hyper::upgrade::on(&mut req);
            tokio::spawn(async move {
                let _upgraded = on.await;
                h.notified().await;
            });
            axum::response::Response::builder()
                .status(StatusCode::SWITCHING_PROTOCOLS)
                .header("connection", "Upgrade")
                .header("upgrade", "websocket")
                .body(axum::body::Body::empty())
                .unwrap()
        }
    });
    let (up, addr) = boot(Which::Lan, router).await;
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        b"GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
    )
    .await
    .unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let n = tokio::time::timeout(Duration::from_secs(1), s.read(&mut byte))
            .await
            .expect("the 101")
            .unwrap();
        assert_eq!(n, 1, "closed before the 101");
        head.push(byte[0]);
    }
    assert_eq!(parse_response(&head).status, 101);
    // Past the header limit, the request limit and the idle time: still open, nothing said to it.
    tokio::time::advance(REQUEST_LIMIT + HEADER_LIMIT).await;
    settle().await;
    assert!(
        silent(&s),
        "an upgraded connection is neither closed nor answered"
    );
    s.write_all(b"ping").await.unwrap();
    held.notify_one();
    up.stop().await;
}

// @spec DSRV-HTTP-004
#[tokio::test(start_paused = true)]
async fn the_request_limit_runs_from_each_request_of_a_kept_alive_connection_not_from_the_connection()
 {
    for which in [Which::Lan, Which::Recovery] {
        let (router, hits) = reading();
        let (up, addr) = boot(which, router).await;
        let mut s = TcpStream::connect(addr).await.unwrap();
        // 62 requests, 5 s apart (inside the 6 s idle time): the connection lives for 310 s, past the request limit, and every
        // request of it is whole at once.
        for n in 1..=62 {
            s.write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .await
                .unwrap();
            let mut got = Vec::new();
            while !got.ends_with(b"ok") {
                let mut chunk = [0u8; 256];
                let k = tokio::time::timeout(Duration::from_secs(1), s.read(&mut chunk))
                    .await
                    .unwrap_or_else(|_| panic!("{which:?}: request {n}: an answer, got {got:?}"))
                    .unwrap();
                assert!(k > 0, "{which:?}: request {n}: closed");
                got.extend_from_slice(&chunk[..k]);
            }
            assert_eq!(parse_response(&got).status, 200, "{which:?}: request {n}");
            settle().await;
            tokio::time::advance(Duration::from_secs(5)).await;
        }
        assert_eq!(hits.lock().unwrap().len(), 62);
        up.stop().await;
    }
}
