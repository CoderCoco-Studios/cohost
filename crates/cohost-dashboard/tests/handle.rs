//! The library's entry point over a real settings store (DSRV-LAY-002, DASH-SRV-HTTP-009, DASH-HOST-003, DASH-HOST-006).
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::listeners::Timeouts;
use cohost_dashboard::logging::{LoggingSettings, Sink, SinkOptions, TerminalOut};
use cohost_dashboard::{Handle, Log, Options, StartError, start};
use cohost_store::store::{Notice, Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

struct World {
    _base: tempfile::TempDir,
    data: PathBuf,
    key: PathBuf,
}

/// A port the system just handed out. The settings store cannot hold port 0 (a port is 1 to 65535), so the server has to be told
/// its ports; `start_on_free_ports` retries when one is taken in between.
fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

/// A store holding the keys the schema requires, the `dashboard` section given and a quiet `logging` section.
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
    World {
        _base: base,
        data,
        key,
    }
}

#[derive(Default)]
struct Capture(Mutex<String>);

impl TerminalOut for Capture {
    fn write(&self, text: &str) {
        self.0.lock().unwrap().push_str(text);
    }
    fn is_tty(&self) -> bool {
        false
    }
}

fn options(w: &World, host: Option<&str>, out: &Arc<Capture>) -> Options {
    let sink = Sink::new(SinkOptions::new(
        "dashboard",
        LoggingSettings::from_section(Some(&json!({"terminal": "json"}))),
        w.data.clone(),
        out.clone(),
    ));
    Options {
        flags: DashboardFlags {
            host: host.map(str::to_string),
            ..DashboardFlags::default()
        },
        data_dir: Some(w.data.clone()),
        key_file: Some(w.key.clone()),
        lan_host: Some("127.0.0.1".into()),
        timeouts: Timeouts::default(),
        log: Log::Dispatch(sink.dispatch()),
    }
}

/// Starts the server on two free ports with the `dashboard` section `extra` adds to; when either port is taken between being
/// chosen and being bound, it chooses again.
async fn start_on_free_ports(
    host: Option<&str>,
    extra: Value,
    out: &Arc<Capture>,
) -> (Handle, World, u16, u16) {
    for _ in 0..10 {
        let (port, lan_port) = (free_port(), free_port());
        if port == lan_port {
            continue;
        }
        let mut dashboard = json!({"port": port, "lan_port": lan_port});
        dashboard
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().cloned().unwrap_or_default());
        let w = world(dashboard);
        match start(options(&w, host, out)).await {
            Ok(h) => return (h, w, port, lan_port),
            Err(StartError::Listen(_)) => continue,
            Err(e) => panic!("{e}"),
        }
    }
    panic!("no free pair of ports in ten tries");
}

async fn status(port: u16, host: &str) -> u16 {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(
        format!("GET /health HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .await
    .unwrap();
    let mut buf = String::new();
    tokio::time::timeout(Duration::from_secs(5), s.read_to_string(&mut buf))
        .await
        .unwrap()
        .unwrap();
    buf.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(0)
}

// @spec DSRV-LAY-002, DASH-SRV-HTTP-009, DASH-HOST-001, DASH-HOST-006
#[tokio::test]
async fn the_handle_reports_the_ports_the_settings_name_and_logs_where_the_server_is_listening() {
    let out = Arc::new(Capture::default());
    let (h, _w, port, lan_port) = start_on_free_ports(None, json!({}), &out).await;
    assert_eq!(
        h.full_addr().to_string(),
        format!("127.0.0.1:{port}"),
        "the default address is 127.0.0.1"
    );
    assert_eq!(h.lan_addr().port(), lan_port);
    assert_eq!(h.lan_pages(), 0);
    assert_eq!(
        status(port, "localhost").await,
        404,
        "the routes of slice 1a hold the 404 alone"
    );
    assert_eq!(status(port, "evil.example").await, 403);
    let log = out.0.lock().unwrap().clone();
    let online: Value = serde_json::from_str(
        log.lines()
            .find(|l| l.contains("dashboard online"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(online["url"], format!("http://127.0.0.1:{port}"));
    assert_eq!(online["lanPort"], lan_port);
    assert_eq!(
        online["msg"],
        format!(
            "dashboard online: http://127.0.0.1:{port} (full surface), LAN listener (sink) on port {lan_port}"
        )
    );
    h.stop().await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

// @spec DSRV-LAY-002, DASH-SRV-CTRL-012, DASH-HOST-009
#[tokio::test]
async fn host_binds_the_full_surface_and_a_non_loopback_one_applies_the_lan_host_rule_with_the_allowed_names()
 {
    let out = Arc::new(Capture::default());
    let (h, _w, port, _) = start_on_free_ports(
        Some("0.0.0.0"),
        json!({"allowed_hosts": ["streampc"]}),
        &out,
    )
    .await;
    assert_eq!(h.full_addr().to_string(), format!("0.0.0.0:{port}"));
    assert_eq!(status(port, "streampc:3000").await, 404);
    assert_eq!(status(port, "192.168.1.5").await, 404);
    assert_eq!(status(port, "otherpc").await, 403);
    h.stop().await;
}

// @spec DSRV-LAY-002, DASH-HOST-003
#[tokio::test]
async fn a_port_that_cannot_be_bound_is_an_error_naming_the_address_and_port() {
    let blocker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = blocker.local_addr().unwrap().port();
    // The full surface binds first and fails, so the LAN port is never bound; it only has to differ from the taken one.
    let lan_port = if taken > 1 { taken - 1 } else { 2 };
    let w = world(json!({"port": taken, "lan_port": lan_port}));
    let out = Arc::new(Capture::default());
    let e = start(options(&w, None, &out))
        .await
        .err()
        .expect("the port is taken");
    assert!(e.to_string().contains(&format!("127.0.0.1:{taken}")), "{e}");
    assert!(e.to_string().contains("dashboard cannot listen on"), "{e}");
}
