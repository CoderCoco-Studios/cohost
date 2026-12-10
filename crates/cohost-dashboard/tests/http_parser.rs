//! What hyper's parser alone decides, pinned on the full-surface listener, the LAN listener and config recovery mode's listener
//! (DSRV-HTTP-006): the size and the number of a request's header lines, which methods are known, the characters a request target may
//! hold, an HTTP/1.0 request, and how a short body is framed. The server follows hyper where the parser alone decides, so each case here
//! states what the server answers or does, where the Node server's parser answers another way (the design's differences table). No case
//! compares the two servers. Every socket is on loopback, every request names `Connection: close` or is HTTP/1.0, and the read of an
//! answer ends at the server closing the connection.
mod common;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::Response;
use cohost_dashboard::listeners::{
    ListenerOptions, Listeners, RecoveryListener, RecoveryListenerOptions, Timeouts,
    start_listeners, start_recovery_listener,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

type Hits = Arc<Mutex<Vec<String>>>;

/// A handler that answers `ok <n>` with `n` the number of body bytes it read, or the two bytes `ab` as a stream with no known size when
/// the query is `stream`, and records the method and the target of each request it is given.
fn router(hits: Hits) -> Router {
    Router::new().fallback(move |req: Request| {
        let hits = hits.clone();
        async move {
            hits.lock()
                .unwrap()
                .push(format!("{} {}", req.method(), req.uri()));
            let body = if req.uri().query() == Some("stream") {
                let one = futures_util::stream::iter([Ok::<_, std::io::Error>(
                    Bytes::from_static(b"ab"),
                )]);
                Body::from_stream(one)
            } else {
                let n = axum::body::to_bytes(req.into_body(), usize::MAX)
                    .await
                    .map_or(0, |b| b.len());
                Body::from(format!("ok {n}"))
            };
            let mut r = Response::new(body);
            *r.status_mut() = StatusCode::OK;
            r
        }
    })
}

struct Rigs {
    lan: Listeners,
    recovery: RecoveryListener,
    hits: Hits,
}

impl Rigs {
    async fn up() -> Rigs {
        let hits: Hits = Arc::default();
        let lan = start_listeners(ListenerOptions {
            router: router(hits.clone()),
            bind: "127.0.0.1".into(),
            port: 0,
            lan_port: 0,
            lan_host: Some("127.0.0.1".into()),
            allowed_hosts: vec![],
            timeouts: Timeouts::default(),
        })
        .await
        .unwrap();
        let recovery = start_recovery_listener(RecoveryListenerOptions {
            router: router(hits.clone()),
            bind: "127.0.0.1".into(),
            port: 0,
            allowed_hosts: vec![],
            timeouts: Timeouts::default(),
        })
        .await
        .unwrap();
        Rigs {
            lan,
            recovery,
            hits,
        }
    }

    /// The three listeners' names and ports.
    fn ports(&self) -> [(&'static str, u16); 3] {
        [
            ("full", self.lan.full_addr.port()),
            ("lan", self.lan.lan_addr.port()),
            ("recovery", self.recovery.addr.port()),
        ]
    }

    async fn stop(self) {
        self.lan.stop().await;
        self.recovery.stop().await;
    }
}

struct Answer {
    head: String,
    body: String,
}

impl Answer {
    fn status_line(&self) -> &str {
        self.head.lines().next().unwrap_or("")
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

/// Writes `bytes` and reads until the server closes the connection; nothing is answered when the server closes without a byte.
async fn send(port: u16, bytes: &[u8]) -> Answer {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let _ = s.write_all(bytes).await;
    let mut buf = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut buf)).await;
    assert!(read.is_ok(), "the server kept the connection open");
    let text = String::from_utf8_lossy(&buf).into_owned();
    let split = text.find("\r\n\r\n").map_or(text.len(), |i| i + 4);
    Answer {
        head: text[..split].to_string(),
        body: text[split..].to_string(),
    }
}

fn get(target: &str, extra: &str) -> Vec<u8> {
    format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n{extra}Connection: close\r\n\r\n")
        .into_bytes()
}

fn headers(n: usize) -> String {
    (0..n).map(|i| format!("X-H{i}: v\r\n")).collect()
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_header_block_is_refused_with_431_at_hyper_limits_which_are_not_nodes() {
    let rigs = Rigs::up().await;
    for (which, port) in rigs.ports() {
        // The header block's size: a 64 KiB value is served (Node's parser stops at 16 KiB), a 1 MiB one is a bodiless 431 that closes.
        let a = send(
            port,
            &get("/health", &format!("X-Big: {}\r\n", "x".repeat(64 * 1024))),
        )
        .await;
        assert_eq!(
            (a.status_line(), a.body.as_str()),
            ("HTTP/1.1 200 OK", "ok 0"),
            "{which}"
        );
        let a = send(
            port,
            &get("/health", &format!("X-Big: {}\r\n", "x".repeat(1 << 20))),
        )
        .await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.1 431 Request Header Fields Too Large",
            "{which}"
        );
        assert_eq!(a.header("connection").as_deref(), Some("close"), "{which}");
        assert_eq!(a.header("content-length").as_deref(), Some("0"), "{which}");
        assert!(a.body.is_empty(), "{which}");
        // A target of 1 MiB is a header block too large.
        let a = send(port, &get(&format!("/health?{}", "x".repeat(1 << 20)), "")).await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.1 431 Request Header Fields Too Large",
            "{which}"
        );
        // The number of header lines: 100 are served and 101 are a 431 (Node serves 2000 and more).
        let a = send(port, &get("/health", &headers(98))).await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.1 200 OK",
            "{which}: Host, 98 and Connection are 100 lines"
        );
        let a = send(port, &get("/health", &headers(99))).await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.1 431 Request Header Fields Too Large",
            "{which}: 101 lines"
        );
        assert_eq!(a.header("connection").as_deref(), Some("close"), "{which}");
    }
    rigs.stop().await;
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_method_that_is_not_one_of_the_known_is_given_to_the_handler_where_node_answers_400() {
    let rigs = Rigs::up().await;
    for (which, port) in rigs.ports() {
        for method in ["FOO", "get", "M-SEARCH-X"] {
            let before = rigs.hits.lock().unwrap().len();
            let text = format!(
                "{method} /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
            );
            let a = send(port, text.as_bytes()).await;
            assert_eq!(a.status_line(), "HTTP/1.1 200 OK", "{which} {method}");
            let hits = rigs.hits.lock().unwrap().clone();
            assert_eq!(
                hits[before..],
                [format!("{method} /health")],
                "{which} {method}"
            );
        }
        // A method with a character that is not a token's is not one.
        let a = send(
            port,
            b"G ET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(a.status_line(), "HTTP/1.1 400 Bad Request", "{which}");
    }
    rigs.stop().await;
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_target_is_refused_400_for_a_space_a_control_byte_a_byte_over_127_and_a_few_printable_characters()
 {
    let rigs = Rigs::up().await;
    // What hyper's parser accepts and refuses of a target's characters; Node's refuses the space, the controls and the high bytes too, and
    // serves the three printable characters hyper refuses.
    let refused: [&[u8]; 8] = [
        b"/a b", b"/a\x01b", b"/a\x7fb", b"/a\xffb", b"/a\tb", b"/a<b>", b"/a`b", b"/a\x00b",
    ];
    let served: [&[u8]; 6] = [b"|", b"{b}", b"\\", b"#", b"^", b"%zz"];
    for (which, port) in rigs.ports() {
        for target in refused {
            let mut text = b"GET ".to_vec();
            text.extend_from_slice(target);
            text.extend_from_slice(b" HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            let before = rigs.hits.lock().unwrap().len();
            let a = send(port, &text).await;
            assert_eq!(
                a.status_line(),
                "HTTP/1.1 400 Bad Request",
                "{which} {target:?}"
            );
            assert_eq!(
                a.header("connection").as_deref(),
                Some("close"),
                "{which} {target:?}"
            );
            assert_eq!(
                rigs.hits.lock().unwrap().len(),
                before,
                "{which} {target:?}: the handler was not run"
            );
        }
        for target in served {
            // The allow-list of the LAN listener holds `/health` and not its sub-paths, so the character is in the query.
            let mut text = b"GET /health?a".to_vec();
            text.extend_from_slice(target);
            text.extend_from_slice(b"b HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            let a = send(port, &text).await;
            assert_eq!(a.status_line(), "HTTP/1.1 200 OK", "{which} {target:?}");
        }
    }
    rigs.stop().await;
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn an_http_1_0_request_is_answered_http_1_0_with_no_connection_header_and_the_connection_closed()
 {
    let rigs = Rigs::up().await;
    for (which, port) in rigs.ports() {
        let a = send(port, b"GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.0 200 OK",
            "{which}: Node's status line says HTTP/1.1"
        );
        assert_eq!(a.body, "ok 0", "{which}");
        assert_eq!(a.header("content-length").as_deref(), Some("4"), "{which}");
        assert!(
            a.header("connection").is_none() && a.header("keep-alive").is_none(),
            "{which}"
        );
        // A body of no known size cannot be chunked for HTTP/1.0: it has neither framing header and ends at the close.
        let a = send(
            port,
            b"GET /health?stream HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .await;
        assert_eq!(a.status_line(), "HTTP/1.0 200 OK", "{which}");
        assert_eq!(a.body, "ab", "{which}");
        assert!(
            a.header("content-length").is_none() && a.header("transfer-encoding").is_none(),
            "{which}"
        );
    }
    rigs.stop().await;
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_short_response_body_has_content_length_when_its_size_is_known_and_is_chunked_when_it_is_not()
 {
    let rigs = Rigs::up().await;
    for (which, port) in rigs.ports() {
        let a = send(port, &get("/health", "")).await;
        assert_eq!(a.header("content-length").as_deref(), Some("4"), "{which}");
        assert!(a.header("transfer-encoding").is_none(), "{which}");
        assert_eq!(a.body, "ok 0", "{which}");
        let a = send(port, &get("/health?stream", "")).await;
        assert_eq!(
            a.header("transfer-encoding").as_deref(),
            Some("chunked"),
            "{which}"
        );
        assert!(a.header("content-length").is_none(), "{which}");
        assert_eq!(a.body, "2\r\nab\r\n0\r\n\r\n", "{which}");
    }
    rigs.stop().await;
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_short_request_body_is_framed_by_content_length_or_chunked_with_chunked_winning_and_a_bad_length_is_400()
 {
    let rigs = Rigs::up().await;
    let post = |framing: &str, body: &str| {
        format!(
            "POST /health HTTP/1.1\r\nHost: 127.0.0.1\r\n{framing}Connection: close\r\n\r\n{body}"
        )
        .into_bytes()
    };
    for (which, port) in rigs.ports() {
        let a = send(port, &post("Content-Length: 3\r\n", "abc")).await;
        assert_eq!(a.body, "ok 3", "{which}: content-length");
        let a = send(
            port,
            &post("Transfer-Encoding: chunked\r\n", "3\r\nabc\r\n0\r\n\r\n"),
        )
        .await;
        assert_eq!(a.body, "ok 3", "{which}: chunked");
        // Both headers: the chunked framing is the body's (Node answers 400).
        let a = send(
            port,
            &post(
                "Content-Length: 3\r\nTransfer-Encoding: chunked\r\n",
                "3\r\nabc\r\n0\r\n\r\n",
            ),
        )
        .await;
        assert_eq!(
            (a.status_line(), a.body.as_str()),
            ("HTTP/1.1 200 OK", "ok 3"),
            "{which}: both"
        );
        let a = send(port, &post("Content-Length: abc\r\n", "")).await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.1 400 Bad Request",
            "{which}: a length that is no number"
        );
        // A space before a header's colon is refused, and a bare line feed ends a line (Node answers 400 to it).
        let a = send(
            port,
            b"GET /health HTTP/1.1\r\nHost : 127.0.0.1\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.1 400 Bad Request",
            "{which}: a space before the colon"
        );
        let a = send(
            port,
            b"GET /health HTTP/1.1\nHost: 127.0.0.1\nConnection: close\n\n",
        )
        .await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.1 200 OK",
            "{which}: bare line feeds"
        );
    }
    rigs.stop().await;
}
