//! What hyper's parser alone decides, pinned on the full-surface listener, the LAN listener and config recovery mode's listener
//! (DSRV-HTTP-006): the size and the number of a request's header lines, which methods are known, the characters a request target may
//! hold, an HTTP/1.0 request, how a short body is framed, and what a connection that is kept does with a request whose framing is
//! ambiguous. The server follows hyper where the parser alone decides, so each case here
//! states what the server answers or does, where the Node server's parser answers another way (the design's differences table). No case
//! compares the two servers. Every socket is on loopback, and the read of an answer ends at the server closing the connection: a request
//! names `Connection: close` or is HTTP/1.0, or is followed on the same connection by one that does.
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
    raw: String,
}

impl Answer {
    fn status_line(&self) -> &str {
        self.head.lines().next().unwrap_or("")
    }
    /// Each answer on the connection, in order, as its status code and its `connection` header. A body here never holds `HTTP/1.`.
    fn answers(&self) -> Vec<(String, Option<String>)> {
        self.raw
            .split("HTTP/1.")
            .skip(1)
            .map(|r| {
                let mut lines = r.split("\r\n\r\n").next().unwrap_or("").lines();
                let code = lines.next().unwrap_or("").chars().skip(2).take(3).collect();
                let conn = lines.find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("connection")
                        .then(|| v.trim().to_string())
                });
                (code, conn)
            })
            .collect()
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
        raw: text,
    }
}

fn get(target: &str, extra: &str) -> Vec<u8> {
    format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n{extra}Connection: close\r\n\r\n")
        .into_bytes()
}

fn headers(n: usize) -> String {
    (0..n).map(|i| format!("X-H{i}: v\r\n")).collect()
}

/// The longest request line and header block a connection reads: 16 KiB, as Node's `maxHeaderSize` (`listeners::MAX_HEAD`).
const HEAD_LIMIT: usize = 16 * 1024;

/// A `GET /health` whose request line, header lines and closing blank line are `total` bytes together, by the length of one header's value.
fn head_of(total: usize) -> Vec<u8> {
    let bare = get("/health", "X-Big: \r\n").len();
    get(
        "/health",
        &format!("X-Big: {}\r\n", "x".repeat(total - bare)),
    )
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_header_block_is_refused_with_431_past_16_kib_and_past_100_lines_as_hyper_counts_them() {
    let rigs = Rigs::up().await;
    for (which, port) in rigs.ports() {
        // The request line and the header block together: the bound itself is served and one byte more is a bodiless 431 that closes
        // (Node refuses with the same 431 at about 16.4 KiB by the count of the bytes of its lines).
        for total in [HEAD_LIMIT - 1, HEAD_LIMIT] {
            let raw = head_of(total);
            assert_eq!(raw.len(), total);
            let a = send(port, &raw).await;
            assert_eq!(
                (a.status_line(), a.body.as_str()),
                ("HTTP/1.1 200 OK", "ok 0"),
                "{which}: {total} bytes"
            );
        }
        for total in [HEAD_LIMIT + 1, HEAD_LIMIT + 2, 64 * 1024, 1 << 20] {
            let a = send(port, &head_of(total)).await;
            assert_eq!(
                a.status_line(),
                "HTTP/1.1 431 Request Header Fields Too Large",
                "{which}: {total} bytes"
            );
            assert_eq!(a.header("connection").as_deref(), Some("close"), "{which}");
            assert_eq!(a.header("content-length").as_deref(), Some("0"), "{which}");
            assert!(a.body.is_empty(), "{which}");
        }
        // A target of 1 MiB is a header block too large.
        let a = send(port, &get(&format!("/health?{}", "x".repeat(1 << 20)), "")).await;
        assert_eq!(
            a.status_line(),
            "HTTP/1.1 431 Request Header Fields Too Large",
            "{which}"
        );
        // The number of header lines: 100 are served and 101 are a 431 (Node serves 2,000 and more).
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

/// One case of the kept-connection matrix: the raw first request, which keeps the connection alive, and what each listener answers.
struct Framing {
    name: &'static str,
    first: Vec<u8>,
    /// The status code and `connection` header of each answer, in order: the first request's, and the second request's when the server
    /// went on to read it.
    answers: &'static [(&'static str, Option<&'static str>)],
    /// The requests the handler was given, which is the second one too when the connection was kept.
    hits: &'static [&'static str],
}

fn post(framing: &str, body: &str) -> Vec<u8> {
    format!("POST /health HTTP/1.1\r\nHost: 127.0.0.1\r\n{framing}\r\n{body}").into_bytes()
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_request_with_ambiguous_framing_is_refused_or_ends_the_connection_so_that_the_next_request_is_never_read_as_its_body()
 {
    let rigs = Rigs::up().await;
    // Each first request names no `Connection` header and is followed on the same socket by a second one that closes, so that the read
    // ends at the server's close and the answers show whether the second request was read.
    let second = b"GET /health?second HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    let refused: &[(&str, Option<&str>)] = &[("400", Some("close"))];
    let closed: &[(&str, Option<&str>)] = &[("200", Some("close"))];
    let kept: &[(&str, Option<&str>)] = &[("200", None), ("200", Some("close"))];
    let chunked = "3\r\nabc\r\n0\r\n\r\n";
    let cases = [
        // Both framing headers: served as chunked and answered with `connection: close`, so that the next request is never read as the
        // body of this one (RFC 9112 section 6.1); hyper drops the `content-length` before the handler sees the request, so nothing
        // here can refuse it as Node does with 400.
        Framing {
            name: "content-length then transfer-encoding",
            first: post(
                "Content-Length: 3\r\nTransfer-Encoding: chunked\r\n",
                chunked,
            ),
            answers: closed,
            hits: &["POST /health"],
        },
        Framing {
            name: "transfer-encoding then content-length",
            first: post(
                "Transfer-Encoding: chunked\r\nContent-Length: 3\r\n",
                chunked,
            ),
            answers: closed,
            hits: &["POST /health"],
        },
        // Two lengths that differ, or that are one header's list, are refused before the handler, as in Node.
        Framing {
            name: "content-length twice, 3 and 5",
            first: post("Content-Length: 3\r\nContent-Length: 5\r\n", "abcde"),
            answers: refused,
            hits: &[],
        },
        Framing {
            name: "content-length that is a list",
            first: post("Content-Length: 3, 5\r\n", "abcde"),
            answers: refused,
            hits: &[],
        },
        // Two lengths that are equal are one length for hyper (RFC 9110 section 8.6) and are served with the connection kept, where
        // Node answers 400.
        Framing {
            name: "content-length twice, 3 and 3",
            first: post("Content-Length: 3\r\nContent-Length: 3\r\n", "abc"),
            answers: kept,
            hits: &["POST /health", "GET /health?second"],
        },
        // A transfer-encoding whose last coding is not chunked cannot frame the body: refused, as in Node.
        Framing {
            name: "transfer-encoding chunked, identity",
            first: post("Transfer-Encoding: chunked, identity\r\n", chunked),
            answers: refused,
            hits: &[],
        },
        Framing {
            name: "transfer-encoding xchunked",
            first: post("Transfer-Encoding: xchunked\r\n", chunked),
            answers: refused,
            hits: &[],
        },
        Framing {
            name: "transfer-encoding gzip",
            first: post("Transfer-Encoding: gzip\r\n", "abc"),
            answers: refused,
            hits: &[],
        },
        // An HTTP/1.0 request that asks to be kept is kept and answered `connection: keep-alive` (Node closes it and answers
        // `connection: close`), and the HTTP/1.0 request that does not ask is the one the test above ends.
        Framing {
            name: "HTTP/1.0 with connection keep-alive",
            first: b"GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n"
                .to_vec(),
            answers: &[("200", Some("keep-alive")), ("200", Some("close"))],
            hits: &["GET /health", "GET /health?second"],
        },
        // Chunked as the last coding frames the body, and the connection is kept, as in Node.
        Framing {
            name: "transfer-encoding identity, chunked",
            first: post("Transfer-Encoding: identity, chunked\r\n", chunked),
            answers: kept,
            hits: &["POST /health", "GET /health?second"],
        },
        // A line feed alone ends a header line for hyper, where Node answers 400; a folded header line is refused, as in Node.
        Framing {
            name: "bare line feed ending a header line",
            first: b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\nX-A: b\r\n\r\n".to_vec(),
            answers: kept,
            hits: &["GET /health", "GET /health?second"],
        },
        Framing {
            name: "obs-fold header line",
            first: b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nX-F: a\r\n b\r\n\r\n".to_vec(),
            answers: refused,
            hits: &[],
        },
        Framing {
            name: "obs-fold first header line",
            first: b"GET /health HTTP/1.1\r\n Host: 127.0.0.1\r\n\r\n".to_vec(),
            answers: refused,
            hits: &[],
        },
        // An absolute-form target is the handler's target as it is written, and the `Host` header is what the Host rules judge, as in
        // Node; one without a `Host` header is a 400.
        Framing {
            name: "absolute-form target, another Host",
            first: b"GET http://other.example/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec(),
            answers: kept,
            hits: &["GET http://other.example/health", "GET /health?second"],
        },
        Framing {
            name: "absolute-form target, the same Host",
            first: b"GET http://127.0.0.1/health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec(),
            answers: kept,
            hits: &["GET http://127.0.0.1/health", "GET /health?second"],
        },
        Framing {
            name: "absolute-form target, no Host",
            first: b"GET http://other.example/health HTTP/1.1\r\n\r\n".to_vec(),
            answers: refused,
            hits: &[],
        },
    ];
    for (which, port) in rigs.ports() {
        for case in &cases {
            let before = rigs.hits.lock().unwrap().len();
            let mut raw = case.first.clone();
            raw.extend_from_slice(second);
            let a = send(port, &raw).await;
            let got: Vec<(String, Option<String>)> = a.answers();
            let want: Vec<(String, Option<String>)> = case
                .answers
                .iter()
                .map(|(c, h)| (c.to_string(), h.map(str::to_string)))
                .collect();
            assert_eq!(got, want, "{which}: {}", case.name);
            let hits = rigs.hits.lock().unwrap().clone();
            assert_eq!(hits[before..], *case.hits, "{which}: {}", case.name);
        }
    }
    rigs.stop().await;
}
