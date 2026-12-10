//! The library's entry point over a real settings store (DSRV-LAY-002, DASH-SRV-HTTP-009, DASH-HOST-003, DASH-HOST-006, DSRV-RTE-009).
mod common;
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::listeners::Timeouts;
use cohost_dashboard::logging::{LoggingSettings, Sink, SinkOptions, TerminalOut};
use cohost_dashboard::server::Open;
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
    s.set_token("test-control-token-0123456789abcdef-0123")
        .unwrap();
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

fn options(w: &World, host: Option<&str>, out: &Arc<Capture>, open: Option<Open>) -> Options {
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
        root: Some(w.data.clone()),
        lan_host: Some("127.0.0.1".into()),
        timeouts: Timeouts::default(),
        log: Log::Dispatch(sink.dispatch()),
        ui_dir: None,
        docs_dir: None,
        out: out.clone(),
        open,
        // A port nothing listens on: these tests never reach a Redis, least of all one that a running stack uses.
        feed: cohost_dashboard::feed::FeedConfig {
            redis_url: Some("redis://127.0.0.1:1".into()),
            ..cohost_dashboard::feed::FeedConfig::default()
        },
        clock: None,
        stack: None,
    }
}

/// Starts the server on two free ports with the `dashboard` section `extra` adds to; when either port is taken between being
/// chosen and being bound, it chooses again.
async fn start_on_free_ports(
    host: Option<&str>,
    extra: Value,
    out: &Arc<Capture>,
) -> (Handle, World, u16, u16) {
    start_opening(host, extra, out, None).await
}

async fn start_opening(
    host: Option<&str>,
    extra: Value,
    out: &Arc<Capture>,
    open: Option<Open>,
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
        match start(options(&w, host, out, open.clone())).await {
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
    assert_eq!(status(port, "localhost").await, 200, "GET /health");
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
    assert_eq!(status(port, "streampc:3000").await, 200);
    assert_eq!(status(port, "192.168.1.5").await, 200);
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
    let e = start(options(&w, None, &out, None))
        .await
        .err()
        .expect("the port is taken");
    assert!(e.to_string().contains(&format!("127.0.0.1:{taken}")), "{e}");
    assert!(e.to_string().contains("dashboard cannot listen on"), "{e}");
}

/// The terminal line `Unlock this browser: <url>` among what the server wrote, and every log line (the JSON ones).
fn unlock_lines(out: &Capture) -> (Vec<String>, Vec<String>) {
    let text = out.0.lock().unwrap().clone();
    let (log, plain): (Vec<_>, Vec<_>) = text
        .lines()
        .map(str::to_string)
        .partition(|l| serde_json::from_str::<Value>(l).is_ok());
    (plain, log)
}

async fn path_status(port: u16, path: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut buf = String::new();
    tokio::time::timeout(Duration::from_secs(5), s.read_to_string(&mut buf))
        .await
        .unwrap()
        .unwrap();
    (
        buf.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(0),
        buf,
    )
}

// @spec DASH-SHELL-UNL-001, DASH-SHELL-UNL-002, DASH-SHELL-UNL-003, DSRV-DEF-001
#[tokio::test]
async fn the_start_writes_one_plain_unlock_line_to_standard_output_and_never_to_the_log() {
    let out = Arc::new(Capture::default());
    let (h, _w, port, _) = start_on_free_ports(None, json!({}), &out).await;
    let (plain, log) = unlock_lines(&out);
    assert_eq!(plain.len(), 1, "{plain:?}");
    let prefix = format!("Unlock this browser: http://127.0.0.1:{port}/unlock?n=");
    let nonce = plain[0]
        .strip_prefix(&prefix)
        .unwrap_or_else(|| panic!("{}", plain[0]));
    assert_eq!(nonce.len(), 43);
    assert!(
        log.iter()
            .all(|l| !l.contains("unlock?n=") && !l.contains(nonce)),
        "never through the logger: {log:?}"
    );
    assert!(
        log.iter().any(|l| l
            .contains("the dashboard is locked: open the unlock link printed in this terminal")),
        "{log:?}"
    );
    // The link works once.
    let (status, reply) = path_status(port, &format!("/unlock?n={nonce}")).await;
    assert_eq!(status, 303, "{reply}");
    assert!(reply.contains("set-cookie: cohost_session="), "{reply}");
    assert_eq!(
        path_status(port, &format!("/unlock?n={nonce}")).await.0,
        400
    );
    h.stop().await;
}

// @spec DASH-SHELL-UNL-001
#[tokio::test]
async fn the_unlock_link_names_the_address_it_was_started_on_an_unspecified_one_as_the_loopback_of_its_family()
 {
    let out = Arc::new(Capture::default());
    let (h, _w, port, _) = start_on_free_ports(Some("0.0.0.0"), json!({}), &out).await;
    let (plain, _) = unlock_lines(&out);
    assert!(
        plain[0].starts_with(&format!(
            "Unlock this browser: http://127.0.0.1:{port}/unlock?n="
        )),
        "{}",
        plain[0]
    );
    h.stop().await;
}

// @spec DSRV-LAY-002, DASH-SHELL-UNL-014
#[tokio::test]
async fn the_first_unlock_url_goes_once_to_the_opener_the_binary_set_and_to_none_without_one() {
    let urls: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = urls.clone();
    let open: Open = Arc::new(move |url, warn| {
        seen.lock().unwrap().push(url.to_string());
        warn(
            "--open: the browser opener test could not be started (ENOENT); open the unlock link printed in this terminal",
        );
    });
    let out = Arc::new(Capture::default());
    let (h, _w, port, _) = start_opening(None, json!({}), &out, Some(open)).await;
    let (plain, log) = unlock_lines(&out);
    let line_url = plain[0]
        .strip_prefix("Unlock this browser: ")
        .unwrap()
        .to_string();
    assert_eq!(
        *urls.lock().unwrap(),
        vec![line_url.clone()],
        "once, the line's own URL"
    );
    assert!(line_url.starts_with(&format!("http://127.0.0.1:{port}/unlock?n=")));
    // Its warning is one log line of level warn that does not hold the link.
    let warns: Vec<&String> = log.iter().filter(|l| l.contains("\"level\":40")).collect();
    assert_eq!(warns.len(), 1, "{log:?}");
    assert!(
        warns[0].contains("--open: the browser opener test could not be started"),
        "{}",
        warns[0]
    );
    assert!(!warns[0].contains("unlock?n="));
    h.stop().await;

    let none = Arc::new(Capture::default());
    let (h, _w, _, _) = start_on_free_ports(None, json!({}), &none).await;
    assert_eq!(urls.lock().unwrap().len(), 1, "no opener, nothing opened");
    h.stop().await;
}

// @spec DSRV-LOC-012
#[tokio::test]
async fn a_start_that_reaches_the_unlock_link_in_a_process_that_is_not_armed_spawns_no_opener_and_warns_without_the_link()
 {
    use cohost_dashboard::opener::{SpawnOutcome, open_through, process_open_gate};
    let spawned: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = spawned.clone();
    // The seam records what would have been spawned and starts nothing; the gate is the process's own, which refuses an unarmed process.
    let open = open_through(
        Arc::new(move |cmd: &str, _args: &[String]| {
            seen.lock().unwrap().push(cmd.to_string());
            SpawnOutcome::Exited {
                code: Some(0),
                signal: None,
            }
        }),
        Arc::new(process_open_gate),
    );
    let out = Arc::new(Capture::default());
    let (h, _w, _, _) = start_opening(None, json!({}), &out, Some(open)).await;
    h.stop().await;
    assert!(
        spawned.lock().unwrap().is_empty(),
        "an unarmed process starts no opener"
    );
    let log = out.0.lock().unwrap().clone();
    let warns: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("\"level\":40") && l.contains("--open"))
        .collect();
    assert_eq!(warns.len(), 1, "{log:?}");
    assert!(warns[0].contains("not armed"), "{}", warns[0]);
    assert!(!warns[0].contains("unlock?n="), "{}", warns[0]);
}

// @spec DSRV-LAY-003, DSRV-LAY-002
#[test]
fn the_binarys_options_set_the_opener_only_for_open_and_the_app_leaves_it_unset() {
    let flags = |open| DashboardFlags {
        open,
        ..DashboardFlags::default()
    };
    assert!(
        Options::headless(flags(true)).open.is_some(),
        "--open hands the first unlock link to the platform's opener"
    );
    assert!(Options::headless(flags(false)).open.is_none());
}

// @spec DSRV-RTE-009
#[tokio::test]
async fn the_started_servers_viewers_route_is_answered_from_the_feeds_bus_and_a_callers_hook_sees_the_same_reply()
 {
    let fake = common::fake_bus::FakeBus::new();
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let out = Arc::new(Capture::default());
    let mut handle = None;
    for _ in 0..10 {
        let (port, lan_port) = (free_port(), free_port());
        if port == lan_port {
            continue;
        }
        let w = world(json!({"port": port, "lan_port": lan_port}));
        let mut o = options(&w, None, &out, None);
        o.feed = cohost_dashboard::feed::FeedConfig {
            bus: Some(fake.clone()),
            ..cohost_dashboard::feed::FeedConfig::default()
        };
        let sink = seen.clone();
        o.feed.hooks.viewers_reply = Some(Arc::new(move |e: &cohost_dashboard::events::Event| {
            sink.lock().unwrap().push(e.event_type.clone());
        }));
        match start(o).await {
            Ok(h) => {
                handle = Some((h, w, port));
                break;
            }
            Err(StartError::Listen(_)) => continue,
            Err(e) => panic!("{e}"),
        }
    }
    let (h, _w, port) = handle.expect("a free pair of ports");
    for _ in 0..1000 {
        if fake.reads().len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let auth = format!("Bearer {}", "test-control-token-0123456789abcdef-0123");
    let request = tokio::spawn(async move {
        common::raw(port, "GET", "/viewers", &[("authorization", &auth)], b"").await
    });
    let mut id = Value::Null;
    for _ in 0..1000 {
        let sent = fake.appended();
        if let Some((_, f)) = sent
            .iter()
            .find(|(_, f)| f.r#type == "memory.viewers.request")
        {
            id = serde_json::from_str::<Value>(&f.data).unwrap()["id"].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(id.is_string(), "the request reached the feed's bus");
    fake.event(
        "memory.viewers.reply",
        &json!({"id": id, "ok": true, "data": {"viewers": []}}).to_string(),
    );
    let r = tokio::time::timeout(Duration::from_secs(10), request)
        .await
        .expect("answered before the 3000 ms wait ends")
        .unwrap();
    assert_eq!((r.status, r.text().as_str()), (200, r#"{"viewers":[]}"#));
    assert_eq!(*seen.lock().unwrap(), ["memory.viewers.reply"]);
    h.stop().await;
}

// ------------------------------------------------------------------------------------------------ the avatar model store at start

/// Writes the `renderer` section into the world's settings store.
fn seed_renderer(w: &World, renderer: Value) {
    let mut o = StoreOptions::new(&w.data);
    o.key_file = Some(w.key.clone());
    o.notice = Some(Notice {
        is_tty: false,
        write: Box::new(|_| {}),
        warn: Box::new(|_| {}),
    });
    o.warn = Some(Box::new(|_| {}));
    o.seed = false;
    let mut s = Store::open(&o).unwrap();
    let change = StoreChange {
        sections: json!({ "renderer": renderer }).as_object().cloned(),
        ..StoreChange::default()
    };
    assert!(matches!(
        s.write(&change, &WriteOptions::default()).unwrap(),
        WriteResult::Committed { .. }
    ));
}

/// A glTF binary holding a VRM 1.0 head: the header and one JSON chunk.
fn model_bytes() -> Vec<u8> {
    let mut json =
        br#"{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"name":"x"}}}}"#
            .to_vec();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((20 + json.len()) as u32).to_le_bytes());
    out.extend((json.len() as u32).to_le_bytes());
    out.extend(0x4e4f534au32.to_le_bytes());
    out.extend(json);
    out
}

/// A world on two free ports holding the avatar folder `with`, which gets the given files.
fn world_with_models(files: &[(&str, &[u8])]) -> (World, u16, u16) {
    let (port, lan_port) = loop {
        let (a, b) = (free_port(), free_port());
        if a != b {
            break (a, b);
        }
    };
    let w = world(json!({"port": port, "lan_port": lan_port}));
    let dir = w.data.join("dashboard").join("avatar-models");
    std::fs::create_dir_all(&dir).unwrap();
    for (n, b) in files {
        std::fs::write(dir.join(n), b).unwrap();
    }
    (w, port, lan_port)
}

// @spec DSRV-RTE-084, DSRV-RTE-077, DASH-AV-MDL-031, DASH-AV-AVR-023
#[tokio::test]
async fn the_start_reads_the_model_folder_of_its_own_data_directory_and_sets_the_applied_view_from_renderer()
 {
    let (w, _, _) = world_with_models(&[
        ("Hana.vrm", &model_bytes()),
        (".incoming-0123456789abcdef", b"partial"),
    ]);
    seed_renderer(
        &w,
        json!({"model": "hana.vrm", "zoom": 1.75, "offset_y": -0.5, "turn": 12}),
    );
    let out = Arc::new(Capture::default());
    let h = start(options(&w, None, &out, None)).await.unwrap();
    let dir = w.data.join("dashboard").join("avatar-models");
    assert!(
        !dir.join(".incoming-0123456789abcdef").exists(),
        "the sweep ran"
    );
    let a = h.models().applied.get();
    let m = a.model.expect("the stored model is applied");
    assert_eq!(
        (m.name.as_str(), a.configured_model.as_str()),
        ("Hana.vrm", "hana.vrm")
    );
    assert_eq!((a.zoom, a.offset_y, a.turn), (1.75, -0.5, 12.0));
    assert_eq!(h.models().store.dir(), dir);
    assert!(
        !out.0
            .lock()
            .unwrap()
            .contains("renderer.model names no stored model"),
        "a model that loads logs no warning"
    );
    h.stop().await;
}

// @spec DSRV-RTE-084, DASH-AV-AVR-023
#[tokio::test]
async fn a_renderer_model_that_does_not_load_applies_none_and_logs_a_warning_naming_it_and_an_absent_folder_is_not_made()
 {
    let (w, _, _) = world_with_models(&[("Broken.vrm", b"not a model, but a file of some length")]);
    seed_renderer(&w, json!({"model": "Broken.vrm"}));
    let out = Arc::new(Capture::default());
    let h = start(options(&w, None, &out, None)).await.unwrap();
    assert_eq!(h.models().applied.get().model, None);
    assert_eq!(h.models().applied.get().configured_model, "Broken.vrm");
    let log = out.0.lock().unwrap().clone();
    let line: Value = serde_json::from_str(
        log.lines()
            .find(|l| l.contains("renderer.model names no stored model"))
            .expect("a warning is logged"),
    )
    .unwrap();
    assert_eq!(
        (
            line["level"].as_i64(),
            line["key"].as_str(),
            line["model"].as_str()
        ),
        (Some(40), Some("renderer.model"), Some("Broken.vrm"))
    );
    h.stop().await;
    // A data directory with no model folder starts, and the start makes no folder.
    let w2 = world(json!({"port": free_port(), "lan_port": free_port()}));
    let h2 = start(options(&w2, None, &out, None)).await.unwrap();
    assert!(!w2.data.join("dashboard").join("avatar-models").exists());
    assert_eq!(h2.models().applied.get().model, None);
    h2.stop().await;
}

// @spec DSRV-RTE-084
#[tokio::test]
async fn a_model_folder_that_cannot_be_read_fails_the_start_before_either_listener_binds() {
    let (port, lan_port) = loop {
        let (a, b) = (free_port(), free_port());
        if a != b {
            break (a, b);
        }
    };
    let w = world(json!({"port": port, "lan_port": lan_port}));
    std::fs::create_dir_all(w.data.join("dashboard")).unwrap();
    std::fs::write(w.data.join("dashboard").join("avatar-models"), b"a file").unwrap();
    let out = Arc::new(Capture::default());
    let e = start(options(&w, None, &out, None))
        .await
        .err()
        .expect("the folder cannot be read");
    assert!(matches!(e, StartError::Models(_)), "{e}");
    assert!(e.to_string().contains("ENOTDIR"), "{e}");
    assert!(
        TcpStream::connect(("127.0.0.1", port)).await.is_err(),
        "no listener was bound"
    );
    assert!(TcpStream::connect(("127.0.0.1", lan_port)).await.is_err());
}
