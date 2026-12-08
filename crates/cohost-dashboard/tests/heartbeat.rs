//! The dashboard's own heartbeat on the health stream, as the shared boot code publishes it: `starting`, `ready`, `stopping`, the
//! 5 s beat and a publish that fails (DASH-SRV-HEALTH-001, DSRV-HB-001 to -004, DSRV-EVT-021). Time is the runtime's paused clock.
mod common;
use cohost_bus::transport::EventStream;
use cohost_dashboard::heartbeat::{HEARTBEAT_EVERY_MS, Heartbeat};
use common::fake_bus::FakeBus;
use common::logged;
use serde_json::Value;
use std::time::Duration;

async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

async fn advance(ms: u64) {
    settle().await;
    tokio::time::advance(Duration::from_millis(ms)).await;
    settle().await;
}

fn states(bus: &FakeBus) -> Vec<String> {
    bus.heartbeats()
        .iter()
        .map(|h| h["state"].as_str().unwrap().to_owned())
        .collect()
}

// @spec DSRV-HB-001, DSRV-EVT-021, DASH-SRV-HEALTH-001
#[tokio::test(start_paused = true)]
async fn the_first_heartbeat_is_starting_with_the_members_the_shared_boot_code_publishes_in_the_schemas_order()
 {
    let bus = FakeBus::new();
    let _hb = Heartbeat::start(bus.clone());
    settle().await;
    let appended = bus.appended();
    assert_eq!(appended.len(), 1);
    let (stream, fields) = &appended[0];
    assert_eq!(*stream, EventStream::Health);
    assert_eq!(fields.r#type, "service.heartbeat");
    assert_eq!(fields.source, "dashboard");
    assert!(
        fields.ts.chars().all(|c| c.is_ascii_digit()) && fields.ts.len() >= 13,
        "{}",
        fields.ts
    );
    let data: Value = serde_json::from_str(&fields.data).unwrap();
    let keys: Vec<_> = data.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "service",
            "instance",
            "pid",
            "version",
            "startedAt",
            "state",
            "deps",
            "mode",
            "intervalMs"
        ]
    );
    assert_eq!(data["service"], "dashboard");
    assert_eq!(data["state"], "starting");
    assert_eq!(data["deps"], serde_json::json!({}));
    assert_eq!(data["mode"], "live");
    assert_eq!(data["intervalMs"], 5000);
    assert_eq!(data["pid"], std::process::id());
    assert_eq!(data["version"], env!("CARGO_PKG_VERSION"));
    let instance = data["instance"].as_str().unwrap();
    let (host, suffix) = instance.rsplit_once('-').unwrap();
    assert!(
        !host.is_empty() && suffix.len() == 8 && suffix.chars().all(|c| c.is_ascii_hexdigit()),
        "{instance}"
    );
    assert!(data["startedAt"].as_u64().unwrap() <= fields.ts.parse::<u64>().unwrap());
    assert_eq!(HEARTBEAT_EVERY_MS, 5000);
}

// @spec DSRV-HB-001, DSRV-HB-002
#[tokio::test(start_paused = true)]
async fn it_beats_every_5_s_and_becomes_ready_at_once_when_told() {
    let bus = FakeBus::new();
    let hb = Heartbeat::start(bus.clone());
    settle().await;
    advance(4999).await;
    assert_eq!(states(&bus), ["starting"]);
    advance(1).await;
    assert_eq!(states(&bus), ["starting", "starting"]);
    hb.ready();
    settle().await;
    assert_eq!(
        states(&bus),
        ["starting", "starting", "ready"],
        "published at once, not at the next beat"
    );
    advance(5000).await;
    assert_eq!(states(&bus).last().unwrap(), "ready");
    assert_eq!(
        bus.heartbeats().last().unwrap()["startedAt"],
        bus.heartbeats()[0]["startedAt"]
    );
}

// @spec DSRV-HB-003
#[tokio::test(start_paused = true)]
async fn stop_publishes_one_stopping_and_the_beat_ends() {
    let bus = FakeBus::new();
    let hb = Heartbeat::start(bus.clone());
    hb.ready();
    settle().await;
    hb.stop().await;
    assert_eq!(states(&bus), ["starting", "ready", "stopping"]);
    hb.stop().await;
    advance(20_000).await;
    assert_eq!(
        states(&bus),
        ["starting", "ready", "stopping"],
        "stop is idempotent and ends the beat"
    );
}

// @spec DSRV-HB-004
#[tokio::test(start_paused = true)]
async fn a_failed_publish_is_not_fatal_and_logs_one_warning_for_each_60_s() {
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = logged(dir.path());
    let bus = FakeBus::new();
    bus.set_down(true);
    let hb = tracing::dispatcher::with_default(&dispatch, || Heartbeat::start(bus.clone()));
    settle().await;
    advance(55_000).await;
    let warns = || {
        out.entries()
            .iter()
            .filter(|e| e["msg"] == "heartbeat publish failed")
            .count()
    };
    assert_eq!(
        warns(),
        1,
        "twelve failed beats in the first minute, one warning"
    );
    advance(5_000).await;
    assert_eq!(warns(), 2);
    bus.set_down(false);
    advance(5_000).await;
    assert_eq!(
        states(&bus),
        ["starting"],
        "the next beat is published when Redis is back"
    );
    hb.stop().await;
}

// @spec DSRV-HB-003
#[tokio::test(start_paused = true)]
async fn stop_does_not_wait_longer_than_2_s_for_a_stuck_publish() {
    let bus = FakeBus::new();
    let hb = Heartbeat::start(bus.clone());
    settle().await;
    bus.set_hang_append(true);
    let started = tokio::time::Instant::now();
    hb.stop().await;
    assert!(started.elapsed() <= Duration::from_millis(2000));
}
