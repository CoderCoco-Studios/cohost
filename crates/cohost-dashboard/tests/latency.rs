//! `GET /latency` (DASH-SRV-HTTP-022 to -024, DSRV-RTE-118): the control crate's latency report over the bus history, served as
//! `{count, lines}` on the full surface alone. The bus is the fixtures' in-memory one, whose entries the route reads as the control
//! crate's bus link decodes them.
mod common;
use cohost_bus::transport::EventStream;
use cohost_control::bus::BusLink;
use cohost_control::latency::latency_report;
use cohost_dashboard::bus::BusPort;
use cohost_dashboard::guards::parse_target;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::reads::handle_reads;
use cohost_dashboard::routes::{self, App};
use common::fake_bus::FakeBus;
use common::*;
use serde_json::{Value, json};
use std::sync::Arc;
use tracing::instrument::WithSubscriber;

struct Site {
    l: Listeners,
    bus: Arc<FakeBus>,
    app: Arc<App>,
    log: Arc<Capture>,
    _dir: tempfile::TempDir,
}

async fn site() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path(), Some(TOKEN));
    let mut app = build_app(store, dir.path().join("ui"), dir.path().join("docs"));
    let bus = FakeBus::new();
    app.bus = bus.clone();
    let app = Arc::new(app);
    let (dispatch, log) = logged(dir.path());
    let l = start_listeners(ListenerOptions {
        router: routes::router(app.clone()),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .with_subscriber(dispatch)
    .await
    .unwrap();
    Site {
        l,
        bus,
        app,
        log,
        _dir: dir,
    }
}

impl Site {
    fn port(&self) -> u16 {
        self.l.full_addr.port()
    }
}

fn body(r: &Resp) -> Value {
    serde_json::from_str(&r.text()).unwrap_or_else(|e| panic!("{e}: {}", r.text()))
}

/// One answered line on the bus: a `brain.say` with every stamp, its first audio and its playback.
fn answered_line(bus: &FakeBus, id: &str) {
    const T: i64 = 1_000_000;
    let timing = json!({"audioEndedAt": T, "heardAt": T + 400, "focusedAt": T + 1000, "llmStartedAt": T + 1100,
        "llmEndedAt": T + 2100, "criticEndedAt": T + 2400});
    bus.event(
        "brain.say",
        &json!({"id": id, "text": "hi", "emotion": "happy", "timing": timing}).to_string(),
    );
    bus.event("voice.utterance", &json!({"id": id, "seq": 0}).to_string());
    bus.event(
        "voice.playing",
        &json!({"id": id, "seq": 0, "sink": "discord"}).to_string(),
    );
}

const BAD_COUNT: &str = r#"{"ok":false,"detail":"count must be a whole number from 1 to 100000"}"#;

// @spec DASH-SRV-HTTP-022, DSRV-RTE-118
#[tokio::test]
async fn the_answer_is_the_count_and_the_control_crate_s_report_lines_over_the_newest_events() {
    let s = site().await;
    answered_line(&s.bus, "a");
    s.bus.event("brain.say", "{broken");
    answered_line(&s.bus, "b");
    let appended_before = s.bus.appended().len();
    let r = get(s.port(), "/latency").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    // The same history as the control crate's bus link decodes it, through the control crate's report.
    let raw = s.bus.recent(EventStream::Events, 5000).await.unwrap();
    let events = BusLink::events_of(raw);
    assert_eq!(events.len(), 6, "the entry that is not JSON is left out");
    let lines = latency_report(&events, 5000);
    assert_eq!(body(&r), json!({"count": 5000, "lines": lines}));
    assert_eq!(lines[0], "speech path");
    assert!(lines.contains(&String::new()) && lines.contains(&"vision path".to_string()));
    assert!(
        lines.iter().all(|l| !l.contains('\n') && !l.contains('\r')),
        "{lines:?}"
    );
    // The route asked the bus for the events stream once and published nothing.
    assert!(s.bus.recents().contains(&(EventStream::Events, 5000)));
    assert_eq!(s.bus.appended().len(), appended_before);
    // Ungated: no token was sent. With a smaller count, only the newest events are read.
    let r = get(s.port(), "/latency?count=3&other=1&count=7").await;
    let raw = s.bus.recent(EventStream::Events, 3).await.unwrap();
    let lines = latency_report(&BusLink::events_of(raw), 3);
    assert_eq!(body(&r), json!({"count": 3, "lines": lines}));
}

// @spec DASH-SRV-HTTP-024
#[tokio::test]
async fn an_empty_history_is_a_200_with_the_no_samples_lines() {
    let s = site().await;
    let r = get(s.port(), "/latency?count=12").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        body(&r),
        json!({"count": 12, "lines": [
            "speech path",
            "latency: no speech-path samples in the last 12 events",
            "",
            "vision path",
            "latency: no vision-path samples in the last 12 events",
        ]})
    );
}

// @spec DASH-SRV-HTTP-023
#[tokio::test]
async fn a_count_that_is_not_a_whole_number_from_1_to_100000_is_a_400_and_nothing_is_read() {
    let s = site().await;
    for q in [
        "count=abc",
        "count=0",
        "count=100001",
        "count=",
        "count=-1",
        "count=%2B5",
        "count=1.5",
        "count=0000005",
        "count=1e3",
        "count=%205",
        "count=abc&count=5",
    ] {
        let r = get(s.port(), &format!("/latency?{q}")).await;
        assert_eq!(r.status, 400, "{q}");
        assert_eq!(r.text(), BAD_COUNT, "{q}");
        assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    }
    assert!(s.bus.recents().is_empty(), "{:?}", s.bus.recents());
    for (q, n) in [
        ("count=1", 1),
        ("count=100000", 100_000),
        ("count=000005", 5),
        ("x=1", 5000),
        ("count=%35", 5),
    ] {
        let r = get(s.port(), &format!("/latency?{q}")).await;
        assert_eq!(r.status, 200, "{q}");
        assert_eq!(body(&r)["count"], json!(n), "{q}");
    }
}

// @spec DASH-SRV-HTTP-024
#[tokio::test]
async fn a_bus_that_cannot_be_reached_is_a_503_with_the_bus_error_s_message_and_a_warning() {
    let s = site().await;
    s.bus.set_down(true);
    let r = get(s.port(), "/latency").await;
    assert_eq!(r.status, 503);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        r.text(),
        r#"{"ok":false,"detail":"cannot reach Redis: connect ECONNREFUSED 127.0.0.1:1"}"#
    );
    let warned: Vec<Value> = s
        .log
        .entries()
        .into_iter()
        .filter(|e| e["level"] == 40)
        .collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(!warned[0].to_string().contains("redis://"), "{warned:?}");
    // Once the bus answers again, so does the route.
    s.bus.set_down(false);
    assert_eq!(get(s.port(), "/latency").await.status, 200);
}

// @spec DASH-SRV-HTTP-024, DSRV-RTE-118
#[tokio::test(start_paused = true)]
async fn a_read_that_has_not_answered_within_5_s_is_a_503_and_holds_no_worker_while_it_waits() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path(), Some(TOKEN));
    let mut app = build_app(store, dir.path().join("ui"), dir.path().join("docs"));
    let bus = FakeBus::new();
    app.bus = bus.clone();
    bus.hold_recent();
    let (parts, ()) = axum::http::Request::get("/latency")
        .body(())
        .unwrap()
        .into_parts();
    let target = parse_target("/latency").unwrap();
    let started = tokio::time::Instant::now();
    // The single-threaded runtime's clock only moves while every task waits: the held read parks on the timer and blocks no thread.
    let r = handle_reads(&app, &parts, &target).await.unwrap().unwrap();
    assert_eq!(started.elapsed(), std::time::Duration::from_secs(5));
    assert_eq!(r.status(), 503);
    let bytes = axum::body::to_bytes(r.into_body(), 4096).await.unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        r#"{"ok":false,"detail":"cannot reach Redis: the read timed out"}"#
    );
    bus.release_recent();
}

// @spec DASH-SRV-HTTP-022, DSRV-RTE-118
#[tokio::test]
async fn only_get_on_the_exact_path_is_the_route_and_the_lan_listener_answers_404() {
    let s = site().await;
    for (method, path) in [
        ("POST", "/latency"),
        ("HEAD", "/latency"),
        ("GET", "/latency/"),
        ("GET", "/Latency"),
    ] {
        let r = raw(s.port(), method, path, &[], b"").await;
        assert_eq!(r.status, 404, "{method} {path}");
    }
    let lan = s.l.lan_addr.port();
    let r = get(lan, "/latency").await;
    assert_eq!(r.status, 404);
    let r = get(lan, "/latency?count=5").await;
    assert_eq!(r.status, 404);
    assert!(s.bus.recents().is_empty());
    let _ = &s.app;
}
