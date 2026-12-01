//! The control crate's view of the bus (CORE-BND-013): the lifecycle audit, the consumer-group reset, the heartbeat history and the server
//! clock, over a real Redis (the tests skip, as the bus crate's do, when none answers at `REDIS_URL`).

use cohost_control::bus::BusLink;
use cohost_control::controller::{Audit, GroupResetter, LifecycleAction, LifecycleRecord};
use cohost_control::healthcheck::check_health;
use redis::AsyncCommands;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static N: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    prefix: String,
    url: String,
    raw: redis::aio::MultiplexedConnection,
}

impl Fixture {
    async fn connect(name: &str) -> Option<Fixture> {
        let url = std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into());
        let client = redis::Client::open(url.as_str()).ok()?;
        let raw = match tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client.get_multiplexed_async_connection(),
        )
        .await
        {
            Ok(Ok(c)) => c,
            _ => {
                eprintln!("SKIP {name}: Redis unreachable at {url} (set REDIS_URL)");
                return None;
            }
        };
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        // Never the prefix `cohost`: a test must not touch a running stack's streams.
        let prefix = format!(
            "ctltest-{name}-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        );
        Some(Fixture { prefix, url, raw })
    }

    fn link(&self, source: &str) -> BusLink {
        BusLink::new(&self.url, &self.prefix, source)
    }

    async fn xadd(&mut self, stream: &str, kind: &str, ts: u64, source: &str, data: &str) {
        let _: String = redis::cmd("XADD")
            .arg(format!("{}:{stream}", self.prefix))
            .arg("*")
            .arg("type")
            .arg(kind)
            .arg("ts")
            .arg(ts.to_string())
            .arg("source")
            .arg(source)
            .arg("data")
            .arg(data)
            .query_async(&mut self.raw)
            .await
            .unwrap();
    }

    async fn cleanup(&mut self) {
        let keys: Vec<String> = self
            .raw
            .keys(format!("{}:*", self.prefix))
            .await
            .unwrap_or_default();
        for k in keys {
            let _: () = self.raw.del(k).await.unwrap_or(());
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn heartbeat(service: &str, state: &str, interval: u64) -> String {
    json!({
        "service": service, "instance": "i-1", "pid": 42, "version": "1.0.0", "startedAt": 1000,
        "state": state, "deps": {"redis": "ok"}, "mode": "run", "intervalMs": interval
    })
    .to_string()
}

// @spec CTRL-CLI-004, BUS-EVT-008
#[tokio::test]
async fn the_audit_publishes_a_service_lifecycle_event_from_its_source() {
    let Some(mut f) = Fixture::connect("audit").await else {
        return;
    };
    let link = f.link("cohostctl");
    link.record(&LifecycleRecord {
        service: "brain".into(),
        action: LifecycleAction::Restart,
        by: "cohostctl".into(),
        ok: false,
        detail: Some("boom".into()),
    })
    .await
    .unwrap();
    link.record(&LifecycleRecord {
        service: "ears".into(),
        action: LifecycleAction::Stop,
        by: "dashboard".into(),
        ok: true,
        detail: None,
    })
    .await
    .unwrap();
    let events = link.recent_events(10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["type"], "service.lifecycle");
    assert_eq!(events[0]["source"], "cohostctl");
    assert!(
        events[0]["ts"].as_f64().unwrap() > 1.0e12,
        "the envelope ts is the publisher's wall clock in ms"
    );
    // The member order is the schema's, and an absent detail is absent.
    assert_eq!(
        events[0]["data"].to_string(),
        r#"{"service":"brain","action":"restart","by":"cohostctl","ok":false,"detail":"boom"}"#
    );
    assert_eq!(
        events[1]["data"].to_string(),
        r#"{"service":"ears","action":"stop","by":"dashboard","ok":true}"#
    );
    link.close().await;
    f.cleanup().await;
}

// @spec CTRL-GUARD-004, BUS-GROUP-001
#[tokio::test]
async fn reset_group_creates_a_missing_group_and_moves_an_existing_one_to_the_newest_entry() {
    let Some(mut f) = Fixture::connect("group").await else {
        return;
    };
    let link = f.link("cohostctl");
    let stream = format!("{}:events", f.prefix);
    link.reset_group("g1").await.unwrap();
    let groups: Vec<redis::streams::StreamInfoGroupsReply> = vec![
        redis::cmd("XINFO")
            .arg("GROUPS")
            .arg(&stream)
            .query_async(&mut f.raw)
            .await
            .unwrap(),
    ];
    assert_eq!(groups[0].groups.len(), 1);
    assert_eq!(groups[0].groups[0].name, "g1");

    f.xadd("events", "chat.message", now_ms(), "t", "{}").await;
    f.xadd("events", "chat.message", now_ms(), "t", "{}").await;
    let newest: Vec<(String, Value)> = {
        let r: redis::streams::StreamRangeReply = redis::cmd("XREVRANGE")
            .arg(&stream)
            .arg("+")
            .arg("-")
            .arg("COUNT")
            .arg(1)
            .query_async(&mut f.raw)
            .await
            .unwrap();
        r.ids.into_iter().map(|i| (i.id, Value::Null)).collect()
    };
    link.reset_group("g1").await.unwrap();
    let info: redis::streams::StreamInfoGroupsReply = redis::cmd("XINFO")
        .arg("GROUPS")
        .arg(&stream)
        .query_async(&mut f.raw)
        .await
        .unwrap();
    assert_eq!(
        info.groups[0].last_delivered_id, newest[0].0,
        "an existing group is moved to $"
    );
    link.close().await;
    f.cleanup().await;
}

// @spec CTRL-CHECK-002, BUS-HEALTH-004
#[tokio::test]
async fn recent_health_returns_valid_heartbeats_oldest_first_and_check_health_reads_them() {
    let Some(mut f) = Fixture::connect("health").await else {
        return;
    };
    let link = f.link("cohostctl");
    let t = now_ms();
    f.xadd(
        "health",
        "service.heartbeat",
        t - 2000,
        "brain",
        &heartbeat("brain", "ready", 1000),
    )
    .await;
    f.xadd("health", "service.heartbeat", t - 1000, "brain", "not json")
        .await;
    f.xadd(
        "health",
        "service.heartbeat",
        t - 1000,
        "brain",
        &json!({"service": "brain"}).to_string(),
    )
    .await;
    f.xadd(
        "health",
        "other.type",
        t - 1000,
        "brain",
        &heartbeat("brain", "ready", 1000),
    )
    .await;
    f.xadd(
        "health",
        "service.heartbeat",
        t - 500,
        "ears",
        &heartbeat("ears", "stopping", 1000),
    )
    .await;
    let recent = link.health_history(200).await.unwrap();
    let names: Vec<&str> = recent.iter().map(|h| h.data.service.as_str()).collect();
    assert_eq!(names, ["brain", "ears"]);
    assert_eq!(recent[0].ts, (t - 2000) as f64);
    assert_eq!(
        recent[0].data.deps,
        vec![("redis".to_string(), "ok".to_string())]
    );

    let now = link.server_clock().await.unwrap();
    assert!(
        (now - t as f64).abs() < 10_000.0,
        "the Redis clock is near ours"
    );
    assert_eq!(check_health("brain", &link).await, 0, "fresh and ready");
    assert_eq!(check_health("ears", &link).await, 1, "stopping");
    assert_eq!(check_health("voice", &link).await, 1, "no heartbeat");
    link.close().await;
    f.cleanup().await;
}

// @spec CTRL-LAT-002
#[tokio::test]
async fn recent_events_decodes_the_envelope_and_skips_what_it_cannot_read() {
    let Some(mut f) = Fixture::connect("recent").await else {
        return;
    };
    let link = f.link("cohostctl");
    f.xadd(
        "events",
        "brain.say",
        1_700_000_000_000,
        "brain",
        r#"{"id":"a"}"#,
    )
    .await;
    f.xadd("events", "brain.say", 1_700_000_000_001, "brain", "{broken")
        .await;
    let events = link.recent_events(10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["type"], "brain.say");
    assert_eq!(events[0]["ts"], 1_700_000_000_000u64);
    assert_eq!(events[0]["source"], "brain");
    assert_eq!(events[0]["data"], json!({"id": "a"}));
    assert!(events[0]["id"].as_str().unwrap().contains('-'));
    link.close().await;
    f.cleanup().await;
}

// @spec CTRL-CLI-017
#[tokio::test]
async fn an_unreachable_redis_is_an_error_value_with_a_connection_code() {
    let link = BusLink::new("redis://127.0.0.1:1", "ctltest-unreachable", "cohostctl");
    let err = link.recent_events(5).await.unwrap_err();
    assert_eq!(err.code.as_str(), "BUS_CONNECTION", "{err}");
    link.close().await;
}
