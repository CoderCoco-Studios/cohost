//! `/avatar/ws` and `GET /avatar/renderer` over real sockets on both listeners, with an in-memory bus, a frame source the test drives
//! and a fake clock: admission and every refusal's raw answer, the connect pair, the caps, the message cap and rate with their close
//! codes, the model report reaching the snapshot, the applied view pushed to a socket, frames, pings, the LAN page count and the stop.
//! Ported from `services/dashboard/test/{relay-socket,relay-routes,relay-hardening}.test.ts` (DASH-AV-AVR-001 to -004, -010 to -012,
//! -016, -018, -021, -030, -033, DSRV-WS-001, -003, -009, -010, -014 to -017, DSRV-LAY-002, -004, DSRV-RTE-108).
mod common;
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::bus::BusPort;
use cohost_dashboard::config::{Framing, Loadable};
use cohost_dashboard::events::Json;
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::listeners::Timeouts;
use cohost_dashboard::{Handle, Log, Options, StartError, start};
use cohost_store::store::{Notice, Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use common::fake_bus::FakeBus;
use common::fake_clock::FakeClock;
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
    o.notice = Some(Notice {
        is_tty: false,
        write: Box::new(|_| {}),
        warn: Box::new(|_| {}),
    });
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
    s.set_token("test-control-token-0123456789abcdef-0123")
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
    clock: Arc<FakeClock>,
    port: u16,
    lan_port: u16,
}

async fn up() -> Up {
    for _ in 0..10 {
        let (port, lan_port) = (free_port(), free_port());
        if port == lan_port {
            continue;
        }
        let w = world(json!({"port": port, "lan_port": lan_port, "allowed_hosts": ["streampc"]}));
        let bus = FakeBus::new();
        let clock = FakeClock::new();
        let options = Options {
            flags: DashboardFlags::default(),
            data_dir: Some(w.data.clone()),
            key_file: Some(w.key.clone()),
            root: Some(w.data.clone()),
            lan_host: Some("127.0.0.1".into()),
            timeouts: Timeouts::default(),
            log: Log::Off,
            ui_dir: None,
            docs_dir: None,
            out: Arc::new(Capture::default()),
            open: None,
            feed: FeedConfig {
                bus: Some(bus.clone() as Arc<dyn BusPort>),
                ..FeedConfig::default()
            },
            clock: Some(clock.clone()),
            stack: None,
        };
        match start(options).await {
            Ok(handle) => {
                return Up {
                    handle,
                    _world: w,
                    bus,
                    clock,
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

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn open_as(
    port: u16,
    preview: bool,
    headers: &[(&str, &str)],
) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    let q = if preview { "?preview=1" } else { "" };
    let mut req = format!("ws://127.0.0.1:{port}/avatar/ws{q}")
        .into_client_request()
        .unwrap();
    for (k, v) in headers {
        req.headers_mut().insert(
            axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            v.parse().unwrap(),
        );
    }
    connect_async(req).await.map(|(s, _)| s)
}

/// A socket that has read its connect pair.
async fn join(port: u16, preview: bool) -> Ws {
    let mut ws = open_as(port, preview, &[]).await.expect("admitted");
    assert_eq!(text(&mut ws).await["type"], "view");
    assert_eq!(text(&mut ws).await["type"], "status");
    ws
}

async fn next(ws: &mut Ws) -> Option<Message> {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("a message within 10 s");
        match m {
            Some(Ok(Message::Pong(_))) => continue,
            Some(Ok(m)) => return Some(m),
            _ => return None,
        }
    }
}

async fn text(ws: &mut Ws) -> Value {
    match next(ws).await {
        Some(Message::Text(t)) => serde_json::from_str(t.as_str()).unwrap(),
        other => panic!("expected a text message, got {other:?}"),
    }
}

/// Returns once the server has handled everything this client sent before: it answers a ping after earlier messages, and what arrived
/// before the answer comes back as the texts seen on the way.
async fn barrier(ws: &mut Ws) -> Vec<String> {
    ws.send(Message::Ping(Vec::new().into())).await.unwrap();
    let mut seen = Vec::new();
    loop {
        let m = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("the pong within 10 s");
        match m {
            Some(Ok(Message::Pong(_))) => return seen,
            Some(Ok(Message::Text(t))) => seen.push(t.as_str().to_string()),
            other => panic!("the socket ended before the pong: {other:?}"),
        }
    }
}

async fn places(t: &Up, n: usize) {
    let mut rx = t.handle.relay().places();
    tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|c| *c == n))
        .await
        .expect("the relay's places")
        .unwrap();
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

/// A socket spoken at the byte level: the handshake done, frames written masked with a zero key and what the server sends kept as bytes,
/// for what a library client cannot say (an invalid text) or must not do (answer a close).
struct Raw {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Raw {
    async fn open(port: u16) -> Raw {
        let req = format!(
            "GET /avatar/ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut raw = Raw {
            stream,
            buf: Vec::new(),
        };
        let head = raw.until(b"\r\n\r\n").await;
        assert!(raw.buf[..head].starts_with(b"HTTP/1.1 101"), "upgraded");
        raw.buf.drain(..head);
        raw
    }

    async fn send(&mut self, opcode: u8, payload: &[u8]) {
        let mut f = vec![0x80 | opcode];
        match payload.len() {
            n if n < 126 => f.push(0x80 | n as u8),
            n => {
                f.push(0x80 | 126);
                f.extend_from_slice(&(n as u16).to_be_bytes());
            }
        }
        f.extend_from_slice(&[0, 0, 0, 0]);
        f.extend_from_slice(payload);
        self.stream.write_all(&f).await.unwrap();
    }

    /// Reads until the bytes held contain `needle`; the end of the needle's first occurrence.
    async fn until(&mut self, needle: &[u8]) -> usize {
        loop {
            if let Some(at) = self.buf.windows(needle.len()).position(|w| w == needle) {
                return at + needle.len();
            }
            let mut chunk = [0u8; 4096];
            let n = tokio::time::timeout(Duration::from_secs(10), self.stream.read(&mut chunk))
                .await
                .expect("bytes within 10 s")
                .unwrap_or(0);
            assert!(n > 0, "the connection ended before {needle:?}");
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Reads until the server ends the connection.
    async fn read_to_end(&mut self) {
        loop {
            let mut chunk = [0u8; 4096];
            match tokio::time::timeout(Duration::from_secs(10), self.stream.read(&mut chunk))
                .await
                .expect("the connection ends within 10 s")
            {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
        }
    }
}

fn frame(over: Value) -> Json {
    let mut f = json!({
        "mouthOpen": 0, "mouthSmile": 0.15, "headX": 0, "headY": 0, "headZ": 0, "eyeX": 0, "eyeY": 0,
        "blink": 0, "emotion": "neutral", "intensity": 0, "expression": ""
    });
    for (k, v) in over.as_object().unwrap() {
        f[k] = v.clone();
    }
    Json::parse(&f.to_string()).unwrap()
}

// -------------------------------------------------------------------------------------------------------------------- admission

// @spec DASH-AV-AVR-001, DASH-AV-AVR-005, DSRV-LAY-004
#[tokio::test]
async fn avatar_ws_upgrades_on_both_listeners_and_sends_only_view_then_status() {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        let mut ws = join(port, false).await;
        assert!(
            barrier(&mut ws).await.is_empty(),
            "no feed message follows the connect pair on {port}"
        );
    }
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-001
#[tokio::test]
async fn a_plain_get_of_avatar_ws_is_a_404_on_both_listeners() {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        assert_eq!(common::get(port, "/avatar/ws").await.status, 404, "{port}");
    }
    t.handle.stop().await;
}

// @spec DSRV-LAY-002
#[tokio::test]
async fn a_socket_through_the_lan_listener_is_a_lan_page_while_it_is_open_and_one_through_the_full_surface_is_not()
 {
    let t = up().await;
    let mut full = join(t.port, false).await;
    assert_eq!(t.handle.lan_pages(), 0);
    let mut lan = join(t.lan_port, false).await;
    barrier(&mut lan).await;
    assert_eq!(t.handle.lan_pages(), 1);
    lan.close(None).await.unwrap();
    while next(&mut lan).await.is_some() {}
    full.close(None).await.unwrap();
    while next(&mut full).await.is_some() {}
    // Both sockets' tasks have ended once the relay reports nothing left to wait for, and the count is released with the task.
    places(&t, 0).await;
    tokio::time::timeout(Duration::from_secs(10), t.handle.relay().idle())
        .await
        .expect("the sockets' tasks end");
    assert_eq!(t.handle.lan_pages(), 0);
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-002, DSRV-WS-003, DASH-HOST-008
#[tokio::test]
async fn a_cross_site_null_or_unparsable_origin_is_a_403_with_no_body_on_both_listeners_and_completes_no_socket()
 {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        for origin in ["http://evil.example", "null", "not a url"] {
            for path in ["/avatar/ws", "/avatar/ws?preview=1"] {
                let r = raw_upgrade(port, path, &[("Origin", origin)], false).await;
                assert_eq!(r.status, 403, "{port} {origin} {path}");
                assert_eq!(r.header("content-length").as_deref(), Some("0"));
                assert_eq!(r.header("connection").as_deref(), Some("close"));
                assert!(r.body.is_empty());
            }
        }
    }
    assert_eq!(
        t.bus.frame_reads(),
        (0, 0),
        "a refused upgrade starts no reader"
    );
    let own = format!("http://127.0.0.1:{}", t.port);
    assert!(
        open_as(t.port, false, &[("Origin", own.as_str())])
            .await
            .is_ok(),
        "an Origin equal to the Host is accepted"
    );
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-002, DASH-HOST-004, DASH-HOST-009
#[tokio::test]
async fn a_foreign_host_name_is_a_403_on_both_listeners_and_an_address_literal_is_accepted_on_the_lan_listener()
 {
    let t = up().await;
    for port in [t.port, t.lan_port] {
        let r = raw_upgrade(port, "/avatar/ws", &[("Host", "rebind.example")], false).await;
        assert_eq!(r.status, 403, "{port}");
    }
    let lan_host = format!("127.0.0.1:{}", t.lan_port);
    assert!(
        open_as(t.lan_port, false, &[("Host", lan_host.as_str())])
            .await
            .is_ok()
    );
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-003, DSRV-WS-003
#[tokio::test]
async fn a_fifth_page_on_a_listener_is_a_503_with_the_documented_bytes_and_a_close_frees_a_place() {
    let t = up().await;
    let mut keep = Vec::new();
    for port in [t.port, t.lan_port] {
        let mut held = Vec::new();
        for _ in 0..4 {
            held.push(join(port, false).await);
        }
        let r = raw_upgrade(port, "/avatar/ws", &[], true).await;
        assert_eq!(r.status, 503, "fifth page on {port}");
        assert_eq!(
            &r.names()[..3],
            ["retry-after", "connection", "content-length"]
        );
        assert_eq!(r.header("retry-after").as_deref(), Some("5"));
        assert_eq!(r.header("connection").as_deref(), Some("close"));
        assert_eq!(r.header("content-length").as_deref(), Some("0"));
        assert!(r.body.is_empty());
        let mut first = held.remove(0);
        first.close(None).await.unwrap();
        while next(&mut first).await.is_some() {}
        let n = if port == t.port { 3 } else { 7 };
        places(&t, n).await;
        held.push(join(port, false).await);
        keep.extend(held);
    }
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-003
#[tokio::test]
async fn a_third_preview_on_the_full_surface_is_a_503_and_preview_1_on_the_lan_listener_counts_as_a_page()
 {
    let t = up().await;
    let _p1 = join(t.port, true).await;
    let _p2 = join(t.port, true).await;
    assert_eq!(
        raw_upgrade(t.port, "/avatar/ws?preview=1", &[], true)
            .await
            .status,
        503
    );
    let mut pages = Vec::new();
    for _ in 0..4 {
        pages.push(join(t.port, false).await);
    }
    assert_eq!(
        raw_upgrade(t.port, "/avatar/ws", &[], true).await.status,
        503,
        "four pages fit beside two previews, a fifth does not"
    );
    let mut lan = Vec::new();
    for _ in 0..4 {
        lan.push(join(t.lan_port, true).await);
    }
    assert_eq!(
        raw_upgrade(t.lan_port, "/avatar/ws?preview=1", &[], true)
            .await
            .status,
        503
    );
    let s = common::get(t.port, "/avatar/renderer").await;
    let s: Value = serde_json::from_str(&s.text()).unwrap();
    assert_eq!(
        (s["previews"].clone(), s["pages"].as_array().unwrap().len()),
        (json!(2), 8)
    );
    t.handle.stop().await;
}

// @spec DSRV-WS-009
#[tokio::test]
async fn the_caps_are_judged_before_the_library_looks_at_the_handshake_and_a_refused_handshake_takes_no_place()
 {
    let t = up().await;
    // A handshake the library refuses (no key) leaves no place taken.
    for _ in 0..6 {
        let r = raw_upgrade(t.port, "/avatar/ws", &[], false).await;
        assert!((400..500).contains(&r.status), "{}", r.status);
    }
    let mut held = Vec::new();
    for _ in 0..4 {
        held.push(join(t.port, false).await);
    }
    // With every place taken, the same refused handshake is the cap's 503.
    assert_eq!(
        raw_upgrade(t.port, "/avatar/ws", &[], false).await.status,
        503
    );
    t.handle.stop().await;
}

// ------------------------------------------------------------------------------------------------------------- what a socket says

// @spec DASH-AV-AVR-030, DSRV-WS-010
#[tokio::test]
async fn a_message_over_4096_bytes_closes_the_socket_with_1009_on_either_listener_4096_is_accepted()
{
    let t = up().await;
    for port in [t.port, t.lan_port] {
        let mut ws = join(port, false).await;
        ws.send(Message::Text("x".repeat(4096).into()))
            .await
            .unwrap();
        assert!(
            barrier(&mut ws).await.is_empty(),
            "4096 bytes is within the cap"
        );
        ws.send(Message::Text("x".repeat(4097).into()))
            .await
            .unwrap();
        match next(&mut ws).await {
            Some(Message::Close(Some(f))) => {
                assert_eq!(u16::from(f.code), 1009);
                assert!(f.reason.is_empty());
            }
            other => panic!("expected a close of 1009, got {other:?}"),
        }
    }
    places(&t, 0).await;
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-033, DSRV-WS-001
#[tokio::test]
async fn a_socket_that_sends_more_than_20_messages_in_a_second_is_closed_with_1008_and_holds_no_place_from_then_on()
 {
    let t = up().await;
    let mut ok = join(t.port, false).await;
    for _ in 0..20 {
        ok.send(Message::Text("x".into())).await.unwrap();
    }
    assert!(
        barrier(&mut ok).await.is_empty(),
        "20 messages in a second are within the rate"
    );
    t.clock.advance(1000);
    for _ in 0..21 {
        ok.send(Message::Text("x".into())).await.unwrap();
    }
    match next(&mut ok).await {
        Some(Message::Close(Some(f))) => {
            assert_eq!(u16::from(f.code), 1008);
            assert_eq!(f.reason.as_str(), "too many messages");
        }
        other => panic!("expected a close of 1008, got {other:?}"),
    }
    places(&t, 0).await;
    // The peer that never answers the close is terminated a second later on the clock.
    t.clock.advance(1000);
    while next(&mut ok).await.is_some() {}
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-016, DASH-AV-AVR-018, DSRV-RTE-108
#[tokio::test]
async fn a_loopback_pages_model_report_reaches_the_renderer_snapshot_and_other_messages_do_not() {
    let t = up().await;
    let mut ws = join(t.port, false).await;
    let idle = common::get(t.port, "/avatar/renderer").await;
    assert_eq!(idle.status, 200);
    assert_eq!(idle.names()[..2], ["content-type", "cache-control"]);
    assert_eq!(
        idle.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(idle.header("cache-control").as_deref(), Some("no-store"));
    let at = t.clock.now_ms();
    assert_eq!(
        idle.text(),
        format!(
            r#"{{"state":"waiting","driver":null,"fps":null,"applied":{{"model":null,"configuredModel":"","zoom":1,"offsetY":0,"turn":0}},"pages":[{{"sentFps":0,"model":null,"since":{at}}}],"previews":0,"maxPages":4,"maxPreviews":2}}"#
        )
    );
    ws.send(Message::Text(
        r#"{"type":"model","version":"v1","state":"loading","detail":"fetching"}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(b"{\"type\":\"model\"}".to_vec().into()))
        .await
        .unwrap();
    ws.send(Message::Text("not json".into())).await.unwrap();
    barrier(&mut ws).await;
    let s: Value =
        serde_json::from_str(&common::get(t.port, "/avatar/renderer").await.text()).unwrap();
    assert_eq!(
        s["pages"][0]["model"],
        json!({"state": "loading", "detail": "fetching"})
    );
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-018, DSRV-RTE-108, DASH-SRV-CTRL-005
#[tokio::test]
async fn the_renderer_route_needs_no_token_answers_get_alone_and_is_a_404_on_the_lan_listener() {
    let t = up().await;
    assert_eq!(common::get(t.port, "/avatar/renderer").await.status, 200);
    assert_eq!(
        common::get(t.lan_port, "/avatar/renderer").await.status,
        404
    );
    for method in ["HEAD", "POST", "DELETE"] {
        let r = common::raw(t.port, method, "/avatar/renderer", &[], b"").await;
        assert_ne!(r.status, 200, "{method}");
    }
    assert_eq!(
        common::raw(t.lan_port, "HEAD", "/avatar/renderer", &[], b"")
            .await
            .status,
        404
    );
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-021, DASH-AV-AVR-006
#[tokio::test]
async fn an_applied_view_change_is_pushed_to_a_connected_socket_with_the_models_version() {
    let t = up().await;
    let mut ws = join(t.port, false).await;
    t.handle.models().applied.apply(
        &Framing {
            model: "Bea.vrm".into(),
            zoom: 2.0,
            offset_y: 0.0,
            turn: 30.0,
        },
        &[Loadable {
            name: "Bea.vrm".into(),
            version: "v-9".into(),
        }],
    );
    assert_eq!(
        text(&mut ws).await,
        json!({"type": "view", "model": {"version": "v-9"}, "framing": {"zoom": 2, "offsetY": 0, "turn": 30}})
    );
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-010, DASH-AV-AVR-011, DASH-AV-AVR-012
#[tokio::test]
async fn frames_from_the_source_reach_a_connected_socket_newest_of_a_batch_only_and_the_reader_follows_the_sockets()
 {
    let t = up().await;
    assert_eq!(t.bus.frame_reads(), (0, 0));
    let mut a = join(t.port, false).await;
    let mut b = join(t.lan_port, false).await;
    assert_eq!(t.bus.frame_reads(), (1, 0), "one reader for both listeners");
    t.bus.deliver_frames(vec![
        frame(json!({"mouthOpen": 0.1})),
        frame(json!({"mouthOpen": 0.3})),
    ]);
    for ws in [&mut a, &mut b] {
        let m = text(ws).await;
        assert_eq!(m["type"], "frame");
        assert_eq!(m["frame"]["mouthOpen"], 0.3);
    }
    a.close(None).await.unwrap();
    while next(&mut a).await.is_some() {}
    places(&t, 1).await;
    assert_eq!(t.bus.frame_reads(), (1, 0), "one socket is still open");
    b.close(None).await.unwrap();
    while next(&mut b).await.is_some() {}
    places(&t, 0).await;
    assert_eq!(t.bus.frame_reads(), (1, 1));
    t.handle.stop().await;
}

// @spec DASH-AV-AVR-004
#[tokio::test]
async fn the_relay_pings_a_connected_socket_every_10_s_of_its_clock() {
    let t = up().await;
    let mut ws = join(t.port, false).await;
    t.clock.advance(10_000);
    let got = tokio::time::timeout(Duration::from_secs(10), ws.next())
        .await
        .unwrap();
    assert!(matches!(got, Some(Ok(Message::Ping(_)))), "{got:?}");
    t.handle.stop().await;
}

// @spec DSRV-WS-015, DSRV-WS-014, DASH-SRV-HTTP-010
#[tokio::test]
async fn a_stop_drops_every_relay_socket_without_a_close_frame_stops_the_reader_and_leaves_no_listener()
 {
    let t = up().await;
    let mut a = join(t.port, false).await;
    let mut b = join(t.lan_port, false).await;
    let (port, lan_port, bus) = (t.port, t.lan_port, t.bus.clone());
    t.handle.stop().await;
    for ws in [&mut a, &mut b] {
        loop {
            match tokio::time::timeout(Duration::from_secs(10), ws.next())
                .await
                .unwrap()
            {
                Some(Ok(Message::Close(_))) => panic!("a close frame was sent"),
                Some(Ok(_)) => continue,
                _ => break,
            }
        }
    }
    assert_eq!(
        bus.frame_reads(),
        (1, 1),
        "the reader is stopped exactly once"
    );
    for p in [port, lan_port] {
        assert!(
            TcpStream::connect(("127.0.0.1", p)).await.is_err(),
            "{p} no longer listens"
        );
    }
}

// @spec DSRV-PROC-015
#[tokio::test]
async fn a_teardown_abandoned_at_its_bound_ends_the_feed_and_the_relay_and_the_listeners_it_had_not_reached()
 {
    use cohost_dashboard::relay::Listener;
    let t = up().await;
    // A request that was admitted and never joins holds the relay's drain for its 10 s, longer than the teardown's 5 s.
    let _held = t
        .handle
        .relay()
        .admit(Listener::Full, false, Some("127.0.0.1"))
        .unwrap_or_else(|_| panic!("the relay refused the request"));
    assert!(!*t.handle.feed().stopped().borrow());
    tokio::time::pause();
    let began = tokio::time::Instant::now();
    let ended = tokio::time::timeout(Duration::from_secs(5), t.handle.stop_teardown()).await;
    assert!(
        ended.is_err(),
        "the teardown was held by the admitted request"
    );
    let took = began.elapsed();
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_secs(6),
        "the bound, on the paused clock: {took:?}"
    );
    assert!(
        *t.handle.feed().stopped().borrow(),
        "the feed was left running after the bound passed"
    );
    assert!(
        t.handle
            .relay()
            .admit(Listener::Full, false, Some("127.0.0.1"))
            .is_err(),
        "the relay admits no request after the bound passed"
    );
    tokio::time::resume();
    for p in [t.port, t.lan_port] {
        assert!(
            TcpStream::connect(("127.0.0.1", p)).await.is_err(),
            "{p} still listens"
        );
    }
}

// @spec DSRV-WS-015
#[tokio::test]
async fn with_no_socket_open_at_the_stop_the_reader_was_never_started() {
    let t = up().await;
    let bus = t.bus.clone();
    t.handle.stop().await;
    assert_eq!(bus.frame_reads(), (0, 0));
}

// ----------------------------------------------------------------------------------- the socket task's waits end at the relay's kill

// @spec DSRV-WS-015, DSRV-WS-017
#[tokio::test]
async fn a_stop_ends_a_socket_that_waits_for_the_answer_to_its_1009_at_once() {
    let t = up().await;
    let mut raw = Raw::open(t.port).await;
    raw.send(1, &vec![b'x'; 4097]).await;
    raw.until(&[0x88, 0x02, 0x03, 0xf1]).await; // the close of 1009, which this peer never answers
    tokio::time::timeout(Duration::from_secs(3), t.handle.stop())
        .await
        .expect("the stop returns without waiting out the close's 30 s or the drain's 10 s");
}

// @spec DSRV-WS-017, DASH-AV-AVR-004
#[tokio::test]
async fn a_relay_drop_of_a_silent_socket_ends_the_task_that_waits_for_the_answer_to_its_1009() {
    let t = up().await;
    let mut raw = Raw::open(t.port).await;
    raw.send(1, &vec![b'x'; 4097]).await;
    raw.until(&[0x88, 0x02, 0x03, 0xf1]).await;
    t.clock.advance(20_000); // no pong in 20 s: the relay terminates the socket
    places(&t, 0).await;
    tokio::time::timeout(Duration::from_secs(3), t.handle.relay().idle())
        .await
        .expect("the socket's task ends with the relay's drop");
    t.handle.stop().await;
}

// @spec DSRV-WS-016
#[tokio::test]
async fn a_text_message_that_is_not_utf8_is_closed_with_1007_and_no_reason_as_ws_does() {
    let t = up().await;
    let mut raw = Raw::open(t.port).await;
    raw.send(1, &[0xff, 0xfe]).await;
    raw.until(&[0x88, 0x02, 0x03, 0xef]).await;
    raw.send(8, &[0x03, 0xef]).await; // the peer answers the close
    raw.read_to_end().await;
    places(&t, 0).await;
    t.handle.stop().await;
}
