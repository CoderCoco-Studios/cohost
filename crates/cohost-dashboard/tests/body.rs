//! The body reader, the strict UTF-8 decoding and the one error rule. Ported from `services/dashboard/test/body.test.ts` and the 413,
//! 500 and not-UTF-8 cases of `routes.test.ts` (DASH-SRV-HTTP-004, -011, -015, -018, DSRV-LAY-004).
mod common;
use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_LENGTH};
use cohost_dashboard::body::{BODY_LIMIT, Read, body_text, read_body, read_text};
use cohost_dashboard::guards::parse_target;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes::{Fail, finish};
use common::*;
use hyper::body::{Bytes, Frame};
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::instrument::WithSubscriber;

/// A request body that arrives in the given chunks, counting how many were taken from it.
struct Chunks(VecDeque<Vec<u8>>, Arc<AtomicUsize>);

impl hyper::body::Body for Chunks {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let next = self.0.pop_front();
        if next.is_some() {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
        Poll::Ready(next.map(|c| Ok(Frame::data(Bytes::from(c)))))
    }
}

fn body(chunks: &[&[u8]]) -> Body {
    counted(chunks).0
}

/// A body and the count of chunks taken from it.
fn counted(chunks: &[&[u8]]) -> (Body, Arc<AtomicUsize>) {
    let taken = Arc::new(AtomicUsize::new(0));
    let b = Body::new(Chunks(
        chunks.iter().map(|c| c.to_vec()).collect(),
        taken.clone(),
    ));
    (b, taken)
}

fn declared(n: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(CONTENT_LENGTH, HeaderValue::from_str(n).unwrap());
    h
}

// @spec DASH-SRV-HTTP-015, DSRV-HTTP-008
#[tokio::test]
async fn read_body_stops_at_the_chunk_that_passes_the_cap_and_takes_nothing_after_it() {
    let none = HeaderMap::new();
    let (b, taken) = counted(&[b"abc", b"de", b"fg", b"hi"]);
    assert_eq!(
        read_body(&none, b, 4).await,
        Ok(Read {
            data: vec![],
            too_large: true
        })
    );
    assert_eq!(taken.load(Ordering::SeqCst), 2, "the rest is not read");
    let (b, taken) = counted(&[b"x", b"y"]);
    assert_eq!(
        read_body(&declared("99"), b, 4).await,
        Ok(Read {
            data: vec![],
            too_large: true
        })
    );
    assert_eq!(
        taken.load(Ordering::SeqCst),
        0,
        "a declared length over the cap reads nothing"
    );
}

// @spec DASH-SRV-HTTP-015
#[tokio::test]
async fn read_body_returns_the_bytes_up_to_the_cap_and_flags_a_larger_body() {
    let none = HeaderMap::new();
    assert_eq!(
        read_body(&none, body(&[b"ab", b"cd"]), 4).await,
        Ok(Read {
            data: b"abcd".to_vec(),
            too_large: false
        })
    );
    assert_eq!(
        read_body(&none, body(&[b"abc", b"de"]), 4).await,
        Ok(Read {
            data: vec![],
            too_large: true
        })
    );
    assert_eq!(
        read_body(&declared("99"), body(&[b"x"]), 4).await,
        Ok(Read {
            data: vec![],
            too_large: true
        }),
        "a declared length over the cap"
    );
    assert_eq!(
        read_body(&none, body(&[]), 4).await,
        Ok(Read {
            data: vec![],
            too_large: false
        })
    );
    assert_eq!(
        read_body(&declared("4"), body(&[b"abcd"]), 4).await,
        Ok(Read {
            data: b"abcd".to_vec(),
            too_large: false
        }),
        "exactly the cap"
    );
}

// @spec DASH-SRV-HTTP-015
#[tokio::test]
async fn read_text_gives_the_body_as_text_up_to_64_kib_and_refuses_one_past_it() {
    let none = HeaderMap::new();
    assert_eq!(BODY_LIMIT, 64 * 1024);
    assert_eq!(
        read_text(&none, body(&["héllo".as_bytes()])).await,
        Ok("héllo".to_string())
    );
    let big = vec![b'x'; 64 * 1024 + 1];
    assert_eq!(read_text(&none, body(&[&big])).await, Err(Fail::TooLarge));
    assert_eq!(
        read_text(&none, body(&[&big[..64 * 1024]]))
            .await
            .unwrap()
            .len(),
        64 * 1024
    );
}

// @spec DASH-SRV-HTTP-018
#[tokio::test]
async fn a_body_is_decoded_as_utf8_strictly_and_a_byte_order_mark_stays() {
    let none = HeaderMap::new();
    // A lone continuation byte, a lead byte at the end, an overlong form, a surrogate written as three bytes.
    for bad in [&[0x80u8][..], &[0xc3], &[0xc0, 0xaf], &[0xed, 0xa0, 0xbd]] {
        let mut bytes = b"# Coco ".to_vec();
        bytes.extend_from_slice(bad);
        assert_eq!(
            read_text(&none, body(&[&bytes])).await,
            Err(Fail::NotUtf8),
            "{bad:x?}"
        );
        assert_eq!(body_text(bad), Err(Fail::NotUtf8), "{bad:x?}");
    }
    let mut with_bom = vec![0xef, 0xbb, 0xbf];
    with_bom.extend_from_slice("héllo 😀".as_bytes());
    assert_eq!(
        read_text(&none, body(&[&with_bom])).await,
        Ok("\u{feff}héllo 😀".to_string())
    );
    assert_eq!(
        body_text("\u{fffd}".as_bytes()),
        Ok("\u{fffd}".to_string()),
        "a replacement character that was sent is text"
    );
    // A character split across two chunks is one character.
    let e = "é".as_bytes();
    assert_eq!(
        read_text(&none, body(&[&e[..1], &e[1..]])).await,
        Ok("é".to_string())
    );
}

// @spec DASH-SRV-HTTP-018
#[test]
fn no_module_that_reads_a_request_body_decodes_it_leniently() {
    for f in ["body.rs", "access.rs", "routes.rs"] {
        let src =
            std::fs::read_to_string(format!("{}/src/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(
            !src.contains("from_utf8_lossy"),
            "{f} decodes bytes with a lenient decoder"
        );
    }
}

// ------------------------------------------------------------------------------------------------------------- the wire

/// A server whose one route reads a text body up to the cap, answers its length, and fails as asked: `/boom` with an error text,
/// everything through the one error rule.
async fn serve(dir: &std::path::Path) -> (Listeners, std::sync::Arc<Capture>) {
    serve_with(dir, Timeouts::default()).await
}

/// `serve` with the listener's limits given.
async fn serve_with(
    dir: &std::path::Path,
    timeouts: Timeouts,
) -> (Listeners, std::sync::Arc<Capture>) {
    let (dispatch, out) = logged(dir);
    let router = Router::new().fallback(|req: Request| async move {
        let path = parse_target(&req.uri().to_string())
            .map(|t| t.path)
            .unwrap_or_default();
        let (parts, b) = req.into_parts();
        let result = if path == "/boom" {
            Err(Fail::Error("boom: the handler failed".into()))
        } else {
            read_text(&parts.headers, b).await.map(|t| {
                axum::response::IntoResponse::into_response((StatusCode::OK, t.len().to_string()))
            })
        };
        finish(&path, result)
    });
    let l = start_listeners(ListenerOptions {
        router,
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts,
    })
    .with_subscriber(dispatch)
    .await
    .unwrap();
    (l, out)
}

// @spec DASH-SRV-HTTP-011, DASH-SRV-HTTP-015, DSRV-LAY-004
#[tokio::test]
async fn a_body_over_64_kib_is_a_413_on_either_listener_and_one_exactly_at_the_cap_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let (l, _) = serve(dir.path()).await;
    for port in [l.full_addr.port(), l.lan_addr.port()] {
        let big = vec![b'x'; 64 * 1024 + 1];
        let r = raw(port, "POST", "/sink", &[], &big).await;
        assert_eq!(r.status, 413);
        assert_eq!(r.text(), "body too large");
        assert_eq!(r.header("content-type"), None);
        let ok = raw(port, "POST", "/sink", &[], &big[..64 * 1024]).await;
        assert_eq!((ok.status, ok.text().as_str()), (200, "65536"));
    }
    l.stop().await;
}

// @spec DSRV-HTTP-008
#[tokio::test]
async fn a_chunked_body_over_the_cap_is_answered_413_with_connection_close_and_the_connection_closes()
 {
    let dir = tempfile::tempdir().unwrap();
    let (l, _) = serve_with(dir.path(), lingering(300, 1024 * 1024)).await;
    let mut s = TcpStream::connect(l.full_addr).await.unwrap();
    let host = format!("127.0.0.1:{}", l.full_addr.port());
    let mut req =
        format!("POST /control HTTP/1.1\r\nHost: {host}\r\nTransfer-Encoding: chunked\r\n\r\n")
            .into_bytes();
    for _ in 0..3 {
        req.extend_from_slice(format!("{:x}\r\n", 30_000).as_bytes());
        req.extend_from_slice(&vec![b'y'; 30_000]);
        req.extend_from_slice(b"\r\n");
    }
    req.extend_from_slice(b"0\r\n\r\n");
    req.extend_from_slice(
        format!("POST /control HTTP/1.1\r\nHost: {host}\r\nContent-Length: 2\r\n\r\nhi").as_bytes(),
    );
    s.write_all(&req).await.unwrap();
    let first = read_response(&mut s).await;
    assert_eq!(
        (first.status, first.text().as_str()),
        (413, "body too large")
    );
    assert_eq!(first.header("connection").as_deref(), Some("close"));
    let mut rest = Vec::new();
    let end = tokio::time::timeout(std::time::Duration::from_secs(5), s.read_to_end(&mut rest))
        .await
        .expect("the connection is closed");
    assert!(end.is_ok(), "the connection ends cleanly after the answer");
    assert!(
        rest.is_empty(),
        "no second answer: the request behind the body is never read"
    );
    l.stop().await;
}

// @spec DSRV-HTTP-008
#[tokio::test]
async fn a_413_reaches_a_sender_that_is_still_sending_and_the_connection_closes_before_it_is_done()
{
    let dir = tempfile::tempdir().unwrap();
    let (l, _) = serve_with(dir.path(), lingering(300, 1024 * 1024)).await;
    let mut s = TcpStream::connect(l.full_addr).await.unwrap();
    let host = format!("127.0.0.1:{}", l.full_addr.port());
    // A body that declares 10 MiB and sends 100 KiB of it.
    let head = format!(
        "POST /control HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n",
        10 * 1024 * 1024
    );
    s.write_all(head.as_bytes()).await.unwrap();
    // The listener discards up to its bound and then drops the connection, so a sender may see its own write refused.
    let _ = s.write_all(&vec![b'z'; 100 * 1024]).await;
    let r = read_response(&mut s).await;
    assert_eq!((r.status, r.text().as_str()), (413, "body too large"));
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    let mut rest = Vec::new();
    let end = tokio::time::timeout(std::time::Duration::from_secs(5), s.read_to_end(&mut rest))
        .await
        .expect("the server closed the connection while the body was unfinished");
    assert!(
        end.is_ok() || rest.is_empty(),
        "the connection ends with nothing after the answer"
    );
    assert!(rest.is_empty());
    l.stop().await;
}

/// Listener limits whose linger is `ms` milliseconds or `bytes`.
fn lingering(ms: u64, bytes: usize) -> Timeouts {
    Timeouts {
        linger: std::time::Duration::from_millis(ms),
        linger_bytes: bytes,
        ..Timeouts::default()
    }
}

// @spec DSRV-HTTP-008
#[tokio::test]
async fn a_413_is_read_by_a_sender_that_keeps_writing_for_longer_than_a_fixed_200_ms_and_reads_only_afterwards()
 {
    let dir = tempfile::tempdir().unwrap();
    let (l, _) = serve_with(dir.path(), lingering(1500, 256 * 1024)).await;
    let mut s = TcpStream::connect(l.full_addr).await.unwrap();
    let host = format!("127.0.0.1:{}", l.full_addr.port());
    let head = format!(
        "POST /control HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n",
        10 * 1024 * 1024
    );
    s.write_all(head.as_bytes()).await.unwrap();
    // 1 KiB every 10 ms for 500 ms, past the old 200 ms and inside the 1.5 s and 256 KiB of the bound; the answer is read after.
    for _ in 0..50 {
        s.write_all(&[b'z'; 1024])
            .await
            .expect("the listener is still discarding");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let r = read_response(&mut s).await;
    assert_eq!((r.status, r.text().as_str()), (413, "body too large"));
    l.stop().await;
}

// @spec DSRV-HTTP-008
#[tokio::test]
async fn a_sender_that_never_stops_is_dropped_once_the_discard_has_taken_its_bytes_or_its_time() {
    for limits in [lingering(60_000, 64 * 1024), lingering(300, usize::MAX)] {
        let dir = tempfile::tempdir().unwrap();
        let (l, _) = serve_with(dir.path(), limits).await;
        let mut s = TcpStream::connect(l.full_addr).await.unwrap();
        let host = format!("127.0.0.1:{}", l.full_addr.port());
        let head = format!(
            "POST /control HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n",
            1024 * 1024 * 1024
        );
        s.write_all(head.as_bytes()).await.unwrap();
        let started = std::time::Instant::now();
        let dropped = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if s.write_all(&[b'z'; 1024]).await.is_err() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        })
        .await;
        assert!(dropped.is_ok(), "the listener dropped the connection");
        assert!(started.elapsed() < std::time::Duration::from_secs(8));
        l.stop().await;
    }
}

// @spec DASH-SRV-HTTP-018
#[tokio::test]
async fn a_body_that_is_not_valid_utf8_is_a_400_with_one_issue_and_a_bom_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (l, _) = serve(dir.path()).await;
    for port in [l.full_addr.port(), l.lan_addr.port()] {
        let mut bad = b"# Caf".to_vec();
        bad.push(0xe9);
        bad.extend_from_slice(b"\n");
        let r = raw(port, "POST", "/sink", &[], &bad).await;
        assert_eq!(r.status, 400);
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
        assert_eq!(
            r.text(),
            r#"{"ok":false,"issues":[{"path":"","message":"the body is not valid UTF-8"}]}"#
        );
        let mut bom = vec![0xef, 0xbb, 0xbf];
        bom.extend_from_slice("# Café\n".as_bytes());
        let ok = raw(port, "POST", "/sink", &[], &bom).await;
        assert_eq!(
            (ok.status, ok.text().as_str()),
            (200, "11"),
            "the BOM's three bytes count"
        );
    }
    l.stop().await;
}

// @spec DASH-SRV-HTTP-004, DASH-SHELL-UNL-002
#[tokio::test]
async fn a_failed_handler_is_a_500_with_the_error_text_logged_by_path_alone_and_the_server_keeps_serving()
 {
    let dir = tempfile::tempdir().unwrap();
    let (l, out) = serve(dir.path()).await;
    let port = l.full_addr.port();
    let r = get(port, "/boom?n=SECRET-NONCE-1234567890").await;
    assert_eq!(r.status, 500);
    assert_eq!(r.text(), "boom: the handler failed");
    assert_eq!(r.header("content-type"), None);
    let again = raw(port, "POST", "/x", &[], b"abc").await;
    assert_eq!(
        (again.status, again.text().as_str()),
        (200, "3"),
        "still serving"
    );
    let log = out.text();
    assert!(
        !log.contains("SECRET-NONCE"),
        "the query string is never logged: {log}"
    );
    let failed: Vec<_> = out
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "request failed")
        .collect();
    assert_eq!(failed.len(), 1, "{log}");
    assert_eq!(failed[0]["path"], "/boom");
    assert_eq!(failed[0]["level"], 50, "error");
    assert!(
        failed[0]["err"]
            .to_string()
            .contains("boom: the handler failed"),
        "{}",
        failed[0]
    );
    l.stop().await;
}
