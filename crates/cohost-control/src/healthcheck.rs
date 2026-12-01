//! The container healthcheck (CTRL-CHECK-001, CTRL-CHECK-002, CTRL-CHECK-004): healthy iff the newest heartbeat of the service is younger than
//! 3 x its `intervalMs` by the Redis server's clock, is not `stopping` and is not `starting` while waiting for its credentials.

use crate::health::{HeartbeatData, STALE_FACTOR};
use serde_json::Value;
use std::future::Future;

/// The heartbeat detail of a unit waiting for its credentials message (shared-runtime SHARED-BOOT-009, which a test pins equal).
pub const WAITING_DETAIL: &str = "waiting for credentials";

/// One heartbeat as `recentHealth` returns it: its bus timestamp and its data.
#[derive(Debug, Clone, PartialEq)]
pub struct HeartbeatEvent {
    pub ts: f64,
    pub data: HeartbeatData,
}

impl HeartbeatEvent {
    /// The event a JSON object holds (`ts` and `data`); `None` when either is not a heartbeat's.
    pub fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            ts: v["ts"].as_f64()?,
            data: HeartbeatData::from_json(&v["data"])?,
        })
    }
}

// @spec CTRL-CHECK-001, STORE-DLV-005
pub fn is_healthy(service: &str, recent: &[HeartbeatEvent], now: f64) -> bool {
    let Some(latest) = recent.iter().rfind(|h| h.data.service == service) else {
        return false;
    };
    if latest.data.state == "stopping" {
        return false;
    }
    // A unit waiting for its credentials is not serving: past the healthcheck's start period it counts as unhealthy, so a Launch cannot report
    // success while a unit waits (settings-store STORE-DLV-005).
    if latest.data.state == "starting" && latest.data.detail.as_deref() == Some(WAITING_DETAIL) {
        return false;
    }
    now - latest.ts < STALE_FACTOR * latest.data.interval_ms
}

/// The part of the bus a check reads.
pub trait HealthSource {
    fn recent_health(
        &self,
        count: usize,
    ) -> impl Future<Output = Result<Vec<HeartbeatEvent>, String>> + Send;
    fn server_time(&self) -> impl Future<Output = Result<f64, String>> + Send;
}

/// Exit code for `service`: 0 healthy, 1 not (or unreadable). Freshness is judged on the Redis server's clock.
// @spec CTRL-CHECK-002, CTRL-CHECK-004
pub async fn check_health<S: HealthSource>(service: &str, bus: &S) -> i32 {
    let (recent, now) = tokio::join!(bus.recent_health(200), bus.server_time());
    match (recent, now) {
        (Ok(recent), Ok(now)) if is_healthy(service, &recent, now) => 0,
        _ => 1,
    }
}
