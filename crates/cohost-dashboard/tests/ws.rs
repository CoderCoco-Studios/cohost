//! `/ws` over real sockets on both listeners, with an in-memory bus: the upgrade and its refusals, what a client is sent on connect,
//! the LAN page count, the queue cap, ignored client messages, a stopped server and the dashboard's own heartbeat. Ported from
//! `services/dashboard/test/{ws-origin,service,host}.test.ts` (DSRV-WS-003 to -008, DSRV-LAY-002, DASH-HOST-001, -002, -008,
//! DASH-SRV-FEED-001, DASH-SET-FEED-011, DASH-SRV-HTTP-012, DASH-SRV-HEALTH-001, DSRV-HB-001 to -003).
mod common;
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::bus::BusPort;
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::listeners::Timeouts;
use cohost_dashboard::{Handle, Log, Options, StartError, start};
use cohost_store::store::{Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use common::fake_bus::FakeBus;
use common::{Capture, parse_response};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

struct World {
    _base: tempfile::TempDir,
    data: std::path::PathBuf,
    key: std::path::PathBuf,
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn world(dashboard: Value) -> World {
    let base = tempfile::tempdir().unwrap();
    let data = base.path().join("data");
    let keys = base.path().join("key");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::set_permissions(&keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let key = keys.join("master.key");
    let mut o = StoreOptions::new(&data);
    o.key_file = Some(key.clone());
    o.warn = Some(Box::new(|_| {}));
    o.seed = false;
    let mut s = Store::open(&o).unwrap();
    let sections = json!({
        "cohost": {"name": "Coco", "streamer": "Sam"},
        "llm": {"model": "m", "embed_model": "e"},
        "vision": {"obs": {}},
        "avatar": {"vtube_studio": {}, "vmc": {}},
        "dashboard": dashboard,
        "logging": {"terminal": "json", "file": {"enabled": false}},
    });
    let change = StoreChange {
        sections: sections.as_object().cloned(),
        ..StoreChange::default()
    };
    assert!(matches!(
        s.write(&change, &WriteOptions::default()).unwrap(),
        WriteResult::Committed { .. }
    ));
    s.set_token(cohost_store::token::NewToken::Given(
        "test-control-token-0123456789abcdef-0123",
    ))
    .unwrap();
    World {
        _base: base,
        data,
        key,
    }
}

struct Up {
    handle: Handle,
    _world: World,
    bus: Arc<FakeBus>,
    port: u16,
    lan_port: u16,
}

async fn up_with(bus: Arc<FakeBus>, host: Option<&str>, queue_cap: Option<usize>) -> Up {
    for _ in 0..10 {
        let (port, lan_port) = (free_port(), free_port());
        if port == lan_port {
            continue;
        }
        let w = world(json!({"port": port, "lan_port": lan_port, "allowed_hosts": ["streampc"]}));
        let out = Arc::new(Capture::default());
        let options = Options {
            flags: DashboardFlags {
                host: host.map(str::to_string),
                ..DashboardFlags::default()
            },
            data_dir: Some(w.data.clone()),
            key_file: Some(w.key.clone()),
            root: Some(w.data.clone()),
            lan_host: Some("127.0.0.1".into()),
            timeouts: Timeouts::default(),
            log: Log::Off,
            ui_dir: Some(w.data.join("no-ui")),
            docs_dir: Some(w.data.join("no-docs")),
            out,
            feed: FeedConfig {
                bus: Some(bus.clone() as Arc<dyn BusPort>),
                queue_cap,
                ..FeedConfig::default()
            },
            clock: None,
            stack: None,
            withhold_unlock_line: false,
            app_handler: None,
            helpers: None,
        };
        match start(options).await {
            Ok(handle) => {
                return Up {
                    handle,
                    _world: w,
                    bus,
                    port,
                    lan_port,
                };
            }
            Err(StartError::Listen(_)) => continue,
            Err(e) => panic!("{e}"),
        }
    }
    panic!("no free ports");
}

async fn up() -> Up {
    up_with(FakeBus::new(), None, None).await
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn open(
    port: u16,
    host: Option<&str>,
    origin: Option<&str>,
) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .unwrap();
    if let Some(h) = host {
        req.headers_mut().insert("Host", h.parse().unwrap());
    }
    if let Some(o) = origin {
        req.headers_mut().insert("Origin", o.parse().unwrap());
    }
    connect_async(req).await.map(|(s, _)| s)
}

async fn text(ws: &mut Ws) -> Option<Value> {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("a message within 10 s");
        match m {
            Some(Ok(Message::Text(t))) => return Some(serde_json::from_str(t.as_str()).unwrap()),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return None,
        }
    }
}

async fn until(what: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..1500 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {what}");
}

fn refusal(e: tokio_tungstenite::tungstenite::Error) -> u16 {
    match e {
        tokio_tungstenite::tungstenite::Error::Http(r) => r.status().as_u16(),
        other => panic!("not an HTTP refusal: {other}"),
    }
}

/// An upgrade request on its own connection, the key left out when `key` is false; the answer as read.
async fn raw_upgrade(port: u16, path: &str, headers: &[(&str, &str)], key: bool) -> common::Resp {
    let mut t = format!("GET {path} HTTP/1.1\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        t += &format!("Host: 127.0.0.1:{port}\r\n");
    }
    for (k, v) in headers {
        t += &format!("{k}: {v}\r\n");
    }
    t += "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n";
    if key {
        t += "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    }
    t += "\r\n";
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(t.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        let mut chunk = [0u8; 1024];
        loop {
            let n = s.read(&mut chunk).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
    })
    .await;
    parse_response(&buf)
}

const CHAT: &str = r#"{"platform":"twitch","user":"a","text":"hi"}"#;

// ------------------------------------------------------------------------------------------------------------- the upgrade

// @spec DSRV-WS-003, DASH-HOST-004, DASH-HOST-009
#[tokio::test]
async fn a_refused_host_is_a_403_with_no_body_before_the_library_looks_at_the_handshake() {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        // No key: the library would refuse it, but the guard comes first.
        let r = raw_upgrade(port, "/ws", &[("Host", "evil.example")], false).await;
        assert_eq!(r.status, 403, "port {port}");
        assert_eq!(r.header("content-length").as_deref(), Some("0"));
        assert_eq!(r.header("connection").as_deref(), Some("close"));
        assert!(r.body.is_empty());
    }
    t.handle.stop().await;
}

// @spec DSRV-WS-003, DASH-HOST-008
#[tokio::test]
async fn a_refused_origin_is_a_403_on_both_listeners_and_joins_nothing() {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        for origin in [
            "http://evil.example",
            "null",
            "not a url",
            "file://",
            "http://evil.example:80",
        ] {
            let r = raw_upgrade(port, "/ws", &[("Origin", origin)], false).await;
            assert_eq!(r.status, 403, "{port} {origin}");
            assert_eq!(r.header("content-length").as_deref(), Some("0"));
            assert!(r.body.is_empty());
        }
        assert_eq!(
            refusal(
                open(port, None, Some("http://evil.example"))
                    .await
                    .unwrap_err()
            ),
            403
        );
    }
    assert_eq!(t.handle.lan_pages(), 0);
    t.handle.stop().await;
}

// @spec DSRV-WS-003, DASH-HOST-002
#[tokio::test]
async fn an_upgrade_for_another_path_is_a_400_with_no_body_after_the_guard() {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        let r = raw_upgrade(port, "/nope", &[], false).await;
        assert_eq!(r.status, 400, "port {port}");
        assert_eq!(r.header("content-length").as_deref(), Some("0"));
        assert_eq!(r.header("connection").as_deref(), Some("close"));
        assert!(r.body.is_empty());
        let r = raw_upgrade(port, "/nope", &[("Origin", "http://evil.example")], false).await;
        assert_eq!(r.status, 403, "the guard comes before the path");
    }
    t.handle.stop().await;
}

// @spec DASH-HOST-008, DASH-HOST-001
#[tokio::test]
async fn an_upgrade_with_no_origin_or_its_own_host_as_origin_is_accepted_on_both_listeners() {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        let a = open(port, None, None).await.expect("no Origin");
        let b = open(port, None, Some(&format!("http://127.0.0.1:{port}")))
            .await
            .expect("same Origin");
        drop((a, b));
    }
    t.handle.stop().await;
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_handshake_the_library_refuses_is_the_libraries_text_after_the_guards_with_the_connection_kept()
 {
    let t = up().await;
    let key = "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
    // The text of each refusal is the library's, not the `ws` package's of the Node server (`Invalid Upgrade header`, `Missing or
    // invalid Sec-WebSocket-Key header`, `Missing or invalid Sec-WebSocket-Version header`, `Invalid HTTP method`, each with
    // `connection: close` and `content-type: text/html`).
    let cases = [
        ("a bad `Upgrade` value", format!("GET /ws HTTP/1.1\r\nHost: H\r\nUpgrade: foo\r\nConnection: Upgrade\r\n{key}Sec-WebSocket-Version: 13\r\n\r\n"), 400, "`Upgrade` header did not include 'websocket'"),
        ("no key", "GET /ws HTTP/1.1\r\nHost: H\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\r\n".to_string(), 400, "`Sec-WebSocket-Key` header missing"),
        ("a wrong version", format!("GET /ws HTTP/1.1\r\nHost: H\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n{key}Sec-WebSocket-Version: 12\r\n\r\n"), 400, "`Sec-WebSocket-Version` header did not include '13'"),
        ("no version", format!("GET /ws HTTP/1.1\r\nHost: H\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n{key}\r\n"), 400, "`Sec-WebSocket-Version` header did not include '13'"),
        ("a method other than GET", format!("POST /ws HTTP/1.1\r\nHost: H\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n{key}Sec-WebSocket-Version: 13\r\nContent-Length: 0\r\n\r\n"), 405, "Request method must be `GET`"),
    ];
    for port in [t.port, t.lan_port] {
        for (what, request, status, text) in &cases {
            let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            s.write_all(
                request
                    .replace("Host: H", &format!("Host: 127.0.0.1:{port}"))
                    .as_bytes(),
            )
            .await
            .unwrap();
            let mut buf = vec![0u8; 2048];
            let n = s.read(&mut buf).await.unwrap();
            let r = parse_response(&buf[..n]);
            assert_eq!(
                (r.status, r.text().as_str()),
                (*status, *text),
                "{what} on {port}"
            );
            assert_eq!(
                r.header("content-type").as_deref(),
                Some("text/plain; charset=utf-8"),
                "{what}"
            );
            assert!(
                r.header("connection").is_none(),
                "{what}: the connection is kept"
            );
        }
    }
    t.handle.stop().await;
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn a_handshake_the_library_accepts_chooses_no_subprotocol_and_does_not_check_the_keys_length()
{
    let t = up().await;
    for port in [t.port, t.lan_port] {
        // Node's `ws` chooses the first subprotocol a client offers and refuses a key that is not 16 bytes in base64.
        for (what, extra, accept) in [
            (
                "a subprotocol offered",
                "Sec-WebSocket-Protocol: chat, superchat\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
                "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=",
            ),
            (
                "a short key",
                "Sec-WebSocket-Key: short\r\n",
                "JQHdhQRrQ3pd0VAHx7vMGlEiL+4=",
            ),
        ] {
            let request = format!(
                "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n{extra}Sec-WebSocket-Version: 13\r\n\r\n"
            );
            let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            s.write_all(request.as_bytes()).await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = s.read(&mut buf).await.unwrap();
            let r = parse_response(&buf[..n]);
            assert_eq!(r.status, 101, "{what}");
            assert!(r.header("sec-websocket-protocol").is_none(), "{what}");
            assert_eq!(
                r.header("sec-websocket-accept").as_deref(),
                Some(accept),
                "{what}"
            );
        }
    }
    t.handle.stop().await;
}

// @spec DSRV-HTTP-006
#[tokio::test]
async fn the_answer_to_a_close_frame_is_the_librarys_and_goes_out_as_the_frame_is_read() {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        let mut ws = open(port, None, None).await.unwrap();
        text(&mut ws).await;
        text(&mut ws).await;
        ws.send(Message::Close(Some(
            tokio_tungstenite::tungstenite::protocol::CloseFrame {
                code: 4000.into(),
                reason: "bye".into(),
            },
        )))
        .await
        .unwrap();
        let mut answer = None;
        while let Some(m) = ws.next().await {
            match m {
                Ok(Message::Close(f)) => {
                    answer = Some(f.map(|f| (u16::from(f.code), f.reason.to_string())));
                    break;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        assert_eq!(
            answer,
            Some(Some((4000, "bye".to_string()))),
            "the close frame is echoed on {port}"
        );
    }
    t.handle.stop().await;
}

// @spec DASH-SRV-HTTP-003
#[tokio::test]
async fn a_plain_get_of_the_path_is_an_ordinary_request_and_a_404() {
    let t = up().await;
    assert_eq!(common::get(t.port, "/ws").await.status, 404);
    t.handle.stop().await;
}

// ------------------------------------------------------------------------------------------------------------- on connect

// @spec DASH-SRV-FEED-001, DASH-SRV-FEED-008, DASH-HOST-HELPER-009
#[tokio::test]
async fn a_client_gets_services_then_stack_then_the_replay_on_either_listener() {
    let bus = FakeBus::new();
    bus.event("chat.message", CHAT);
    let t = up_with(bus, None, None).await;
    for port in [t.port, t.lan_port] {
        let mut ws = open(port, None, None).await.unwrap();
        let a = text(&mut ws).await.unwrap();
        let b = text(&mut ws).await.unwrap();
        // The host helpers follow the stack on the loopback full surface and are not sent on the LAN listener
        // (DASH-HOST-HELPER-009); the replay comes after the snapshots.
        if port == t.port {
            let h = text(&mut ws).await.unwrap();
            assert_eq!(h["type"], "helpers");
            assert_eq!(h["helpers"][0]["id"], "desktop-audio");
        }
        let c = text(&mut ws).await.unwrap();
        assert_eq!(
            (a["type"].as_str(), b["type"].as_str(), c["type"].as_str()),
            (Some("services"), Some("stack"), Some("chat.message"))
        );
        assert_eq!(b["state"], "docker-unavailable");
        assert_eq!(c["replay"], true);
    }
    t.handle.stop().await;
}

// @spec DSRV-LAY-002, DASH-HOST-001
#[tokio::test]
async fn the_lan_page_count_is_the_open_sockets_of_the_lan_listener_and_a_peers_close_ends_one() {
    let t = up().await;
    let mut full = open(t.port, None, None).await.unwrap();
    text(&mut full).await;
    assert_eq!(
        t.handle.lan_pages(),
        0,
        "a full-surface socket is no LAN page"
    );
    let mut a = open(t.lan_port, None, None).await.unwrap();
    let b = open(t.lan_port, None, None).await.unwrap();
    until("two pages", || t.handle.lan_pages() == 2).await;
    a.close(None).await.unwrap();
    while a.next().await.is_some() {}
    until("one page", || t.handle.lan_pages() == 1).await;
    drop(b); // a dead connection ends the task as well
    until("none", || t.handle.lan_pages() == 0).await;
    t.handle.stop().await;
}

// @spec DASH-SET-FEED-011, DASH-SET-FEED-012, DASH-HOST-001
#[tokio::test]
async fn a_socket_of_the_lan_listener_is_redacted_even_from_the_loopback_address_and_the_full_surface_is_not()
 {
    let bus = FakeBus::new();
    bus.event("tool.request", r#"{"id":"c1","tool":"search","arguments":{"q":"secret"},"origin":"chat","round":1,"listed":true}"#);
    let t = up_with(bus, None, None).await;
    let mut lan = open(t.lan_port, None, None).await.unwrap();
    let mut full = open(t.port, None, None).await.unwrap();
    for ws in [&mut lan, &mut full] {
        text(ws).await;
        text(ws).await;
    }
    // The full surface on loopback is sent the host helpers too; the LAN socket is not (DASH-HOST-HELPER-009).
    assert_eq!(text(&mut full).await.unwrap()["type"], "helpers");
    let l = text(&mut lan).await.unwrap();
    assert_eq!(l["data"]["arguments"], json!({}));
    assert_eq!(l["data"]["redacted"], true);
    let f = text(&mut full).await.unwrap();
    assert_eq!(f["data"]["arguments"]["q"], "secret");
    t.handle.stop().await;
}

// @spec DASH-SET-FEED-011, DASH-HOST-HELPER-009
#[tokio::test]
async fn the_full_surface_bound_beyond_loopback_redacts_too() {
    let bus = FakeBus::new();
    bus.event("tool.request", r#"{"id":"c1","tool":"search","arguments":{"q":"secret"},"origin":"chat","round":1,"listed":true}"#);
    let t = up_with(bus, Some("0.0.0.0"), None).await;
    let mut ws = open(t.port, None, None).await.unwrap();
    text(&mut ws).await;
    text(&mut ws).await;
    // No `helpers` message on a redacted socket (DASH-HOST-HELPER-009): the event follows the two snapshots.
    assert_eq!(text(&mut ws).await.unwrap()["data"]["redacted"], true);
    t.handle.stop().await;
}

// ---------------------------------------------------------------------------------------------------------- live and ignored

// @spec DSRV-WS-006, DSRV-WS-007, DASH-SRV-FEED-002
#[tokio::test]
async fn messages_a_client_sends_are_ignored_whatever_their_size_and_live_events_keep_coming() {
    let t = up().await;
    let mut ws = open(t.lan_port, None, None).await.unwrap();
    text(&mut ws).await;
    text(&mut ws).await;
    text(&mut ws).await;
    ws.send(Message::text("x".repeat(10_000))).await.unwrap();
    ws.send(Message::binary(vec![1u8; 70_000])).await.unwrap(); // far over the relay's 4096
    ws.send(Message::text("{\"type\":\"anything\"}"))
        .await
        .unwrap();
    until("the feed's tails wait", || t.bus.reads().len() >= 2).await;
    t.bus.event("chat.message", CHAT);
    let live = text(&mut ws).await.unwrap();
    assert_eq!(live["type"], "chat.message");
    assert!(live.get("replay").is_none());
    assert_eq!(t.handle.lan_pages(), 1, "the socket is still open");
    t.handle.stop().await;
}

// @spec DSRV-WS-008
#[tokio::test]
async fn a_stopped_server_drops_its_sockets_without_a_close_frame() {
    let t = up().await;
    let mut ws = open(t.port, None, None).await.unwrap();
    text(&mut ws).await;
    t.handle.stop().await;
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("the connection ends")
        {
            Some(Ok(Message::Close(f))) => panic!("a close frame: {f:?}"),
            Some(Ok(_)) => continue,
            Some(Err(_)) | None => break,
        }
    }
}

// @spec DSRV-WS-008
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_socket_that_connects_while_the_server_stops_is_gone_when_stop_returns() {
    for round in 0..40 {
        let t = up().await;
        let feed = t.handle.feed().clone();
        let port = if round % 2 == 0 { t.port } else { t.lan_port };
        let opener = tokio::spawn(async move { open(port, None, None).await });
        for _ in 0..(round % 7) {
            tokio::task::yield_now().await;
        }
        t.handle.stop().await;
        assert_eq!(
            feed.client_count(),
            0,
            "round {round}: a socket outlived stop"
        );
        assert_eq!(
            feed.sockets(),
            0,
            "round {round}: a socket task outlived stop"
        );
        if let Ok(mut ws) = opener.await.unwrap() {
            loop {
                match tokio::time::timeout(Duration::from_secs(5), ws.next())
                    .await
                    .expect("the connection ends")
                {
                    Some(Ok(Message::Close(f))) => panic!("a close frame: {f:?}"),
                    Some(Ok(_)) => continue,
                    Some(Err(_)) | None => break,
                }
            }
        }
    }
}

// @spec DSRV-WS-004, DSRV-WS-005
#[tokio::test]
async fn a_socket_whose_queue_passes_the_cap_is_dropped_and_its_page_count_ends() {
    let bus = FakeBus::new();
    let t = up_with(bus, None, Some(200_000)).await;
    let mut stuck = open(t.lan_port, None, None).await.unwrap(); // never read from while the feed floods it
    until("one page", || t.handle.lan_pages() == 1).await;
    until("the feed's tails wait", || t.bus.reads().len() >= 2).await;
    let big = format!(
        r#"{{"platform":"twitch","user":"a","text":"{}"}}"#,
        "x".repeat(100_000)
    );
    for _ in 0..120 {
        t.bus.event("chat.message", &big);
    }
    until("the socket is dropped", || t.handle.lan_pages() == 0).await;
    // The peer finds the connection over once it reads: data first, then the end, a close frame of 1013 when one made it.
    loop {
        match tokio::time::timeout(Duration::from_secs(20), stuck.next())
            .await
            .expect("the connection ends")
        {
            Some(Ok(Message::Close(f))) => {
                if let Some(f) = f {
                    assert_eq!(u16::from(f.code), 1013);
                    assert_eq!(f.reason.as_str(), "try again later");
                }
                break;
            }
            Some(Ok(_)) => continue,
            Some(Err(_)) | None => break,
        }
    }
    // A fresh socket is served as before.
    let mut again = open(t.lan_port, None, None).await.unwrap();
    assert_eq!(text(&mut again).await.unwrap()["type"], "services");
    t.handle.stop().await;
}

// ------------------------------------------------------------------------------------------------------------ redis down

// @spec DASH-SRV-HTTP-012, DASH-SRV-FEED-009, DASH-SRV-FEED-008
#[tokio::test]
async fn with_redis_down_at_start_a_client_still_gets_both_snapshots_and_the_feed_recovers_when_it_returns()
 {
    let bus = FakeBus::new();
    bus.set_down(true);
    let t = up_with(bus.clone(), None, None).await;
    let mut ws = open(t.port, None, None).await.unwrap();
    assert_eq!(text(&mut ws).await.unwrap()["type"], "services");
    let first = text(&mut ws).await.unwrap();
    assert_eq!(first["type"], "stack");
    // The bus starts as connected; the first failed seed may land before or after this client's snapshot.
    let mut saw = vec![first["bus"].as_str().unwrap().to_owned()];
    while !saw.iter().any(|b: &String| b == "unreachable") {
        let m = text(&mut ws).await.unwrap();
        if m["type"] == "stack" {
            saw.push(m["bus"].as_str().unwrap().to_owned());
        }
    }
    bus.set_down(false);
    while saw.last().map(String::as_str) != Some("connected") {
        let m = text(&mut ws).await.unwrap();
        if m["type"] == "stack" {
            saw.push(m["bus"].as_str().unwrap().to_owned());
        }
    }
    until("the tails run", || bus.reads().len() >= 2).await;
    bus.event("chat.message", CHAT);
    loop {
        let m = text(&mut ws).await.unwrap();
        if m["type"] == "chat.message" {
            assert!(m.get("replay").is_none());
            break;
        }
    }
    t.handle.stop().await;
}

// ------------------------------------------------------------------------------------------------------------- heartbeat

// @spec DASH-SRV-HEALTH-001, DSRV-HB-001, DSRV-HB-002, DSRV-HB-003
#[tokio::test]
async fn the_dashboard_publishes_starting_then_ready_once_both_listeners_listen_and_stopping_on_stop()
 {
    let t = up().await;
    until("ready", || {
        t.bus.heartbeats().iter().any(|h| h["state"] == "ready")
    })
    .await;
    let states: Vec<String> = t
        .bus
        .heartbeats()
        .iter()
        .map(|h| h["state"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(states[0], "starting");
    assert_eq!(states[1], "ready");
    assert!(
        t.bus
            .heartbeats()
            .iter()
            .all(|h| h["service"] == "dashboard" && h["mode"] == "live")
    );
    // The heartbeat reaches the page's services snapshot through the feed's own health tail.
    let mut ws = open(t.port, None, None).await.unwrap();
    until("the dashboard is known", || t.bus.reads().len() >= 2).await;
    let bus = t.bus.clone();
    t.handle.stop().await;
    let after: Vec<String> = bus
        .heartbeats()
        .iter()
        .map(|h| h["state"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(after.last().unwrap(), "stopping");
    assert!(
        bus.is_closed(),
        "the bus is closed after the stopping heartbeat"
    );
    let _ = ws.next().await;
}
