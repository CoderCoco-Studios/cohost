//! The container healthcheck (CTRL-CHECK-001, CTRL-CHECK-002, CTRL-CHECK-004, STORE-DLV-005). Ported from `healthcheck.test.ts`.
use cohost_control::health::HeartbeatData;
use cohost_control::healthcheck::{
    HealthSource, HeartbeatEvent, WAITING_DETAIL, check_health, is_healthy,
};

fn rec(service: &str, age_ms: f64, state: &str, now: f64) -> HeartbeatEvent {
    HeartbeatEvent {
        ts: now - age_ms,
        data: HeartbeatData {
            service: service.into(),
            instance: "i".into(),
            pid: 1.0,
            version: "0".into(),
            started_at: 1.0,
            state: state.into(),
            deps: vec![],
            mode: "live".into(),
            detail: None,
            interval_ms: 5000.0,
        },
    }
}

fn r(service: &str, age_ms: f64) -> HeartbeatEvent {
    rec(service, age_ms, "ready", 1_000_000.0)
}

// @spec CTRL-CHECK-001
#[test]
fn a_fresh_heartbeat_is_healthy() {
    assert!(is_healthy("chat", &[r("chat", 2000.0)], 1_000_000.0));
}

// @spec CTRL-CHECK-001
#[test]
fn a_silent_service_is_unhealthy() {
    assert!(!is_healthy("chat", &[], 1_000_000.0));
    assert!(!is_healthy("chat", &[r("chat", 20_000.0)], 1_000_000.0));
    assert!(!is_healthy("chat", &[r("voice", 1000.0)], 1_000_000.0));
    assert!(
        !is_healthy("chat", &[r("chat", 15_000.0)], 1_000_000.0),
        "exactly 3x the interval is not younger than it"
    );
}

// @spec CTRL-CHECK-001
#[test]
fn stopping_is_unhealthy_even_when_fresh_and_only_the_newest_heartbeat_counts() {
    assert!(!is_healthy(
        "chat",
        &[rec("chat", 1000.0, "stopping", 1_000_000.0)],
        1_000_000.0
    ));
    assert!(is_healthy(
        "chat",
        &[
            rec("chat", 9000.0, "stopping", 1_000_000.0),
            r("chat", 1000.0)
        ],
        1_000_000.0
    ));
}

// @spec CTRL-CHECK-001, STORE-DLV-005
#[test]
fn a_fresh_heartbeat_of_a_unit_waiting_for_its_credentials_is_unhealthy_and_one_starting_for_another_reason_is_not()
 {
    assert_eq!(WAITING_DETAIL, "waiting for credentials");
    let mut waiting = rec("chat", 1000.0, "starting", 1_000_000.0);
    waiting.data.detail = Some(WAITING_DETAIL.into());
    assert!(!is_healthy(
        "chat",
        std::slice::from_ref(&waiting),
        1_000_000.0
    ));
    assert!(is_healthy(
        "chat",
        &[rec("chat", 1000.0, "starting", 1_000_000.0)],
        1_000_000.0
    ));
    assert!(
        is_healthy("chat", &[waiting, r("chat", 500.0)], 1_000_000.0),
        "the newest heartbeat decides"
    );
}

struct Fake {
    recent: Result<Vec<HeartbeatEvent>, String>,
    time: Result<f64, String>,
}

impl HealthSource for Fake {
    async fn recent_health(&self, _count: usize) -> Result<Vec<HeartbeatEvent>, String> {
        self.recent.clone()
    }
    async fn server_time(&self) -> Result<f64, String> {
        self.time.clone()
    }
}

// @spec CTRL-CHECK-004
#[tokio::test]
async fn freshness_is_judged_against_the_redis_servers_clock_not_the_containers() {
    let hbs = vec![rec("chat", 2000.0, "ready", 5_000_000.0)]; // stamped 2 s before Redis time 5 000 000
    assert_eq!(
        check_health(
            "chat",
            &Fake {
                recent: Ok(hbs.clone()),
                time: Ok(5_000_000.0)
            }
        )
        .await,
        0
    );
    assert_eq!(
        check_health(
            "chat",
            &Fake {
                recent: Ok(hbs),
                time: Ok(5_020_000.0)
            }
        )
        .await,
        1,
        "20 s of Redis time later it is stale"
    );
}

// @spec CTRL-CHECK-004
#[tokio::test]
async fn an_unreadable_server_time_or_a_bus_that_fails_is_unhealthy() {
    let hbs = vec![rec("chat", 1000.0, "ready", 5_000_000.0)];
    assert_eq!(
        check_health(
            "chat",
            &Fake {
                recent: Ok(hbs.clone()),
                time: Err("no redis".into())
            }
        )
        .await,
        1
    );
    assert_eq!(
        check_health(
            "chat",
            &Fake {
                recent: Err("no redis".into()),
                time: Ok(5_000_000.0)
            }
        )
        .await,
        1
    );
}

// @spec CTRL-CHECK-002
#[test]
fn heartbeat_events_are_read_from_the_json_the_bus_gives() {
    let ev = HeartbeatEvent::from_json(&serde_json::json!({
        "id": "1", "type": "service.heartbeat", "ts": 1_000_000 - 2000, "source": "chat",
        "data": {"service": "chat", "instance": "i", "pid": 1, "version": "0", "startedAt": 1, "state": "ready", "deps": {}, "mode": "live", "intervalMs": 5000}
    }))
    .unwrap();
    assert!(is_healthy("chat", &[ev], 1_000_000.0));
    assert!(
        HeartbeatEvent::from_json(&serde_json::json!({"ts": 1, "data": {"service": "chat"}}))
            .is_none(),
        "an event without the heartbeat's fields is not one"
    );
}
