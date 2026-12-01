//! The control crate's link to the bus (CORE-BND-013, CORE-LAY-002): the lifecycle audit, the consumer-group reset, the heartbeat history and
//! the server clock a healthcheck reads, and the event history the latency report reads, all over `cohost-bus`'s transport.

use crate::controller::{Audit, GroupResetter, LifecycleAction, LifecycleRecord};
use crate::health::HeartbeatData;
use crate::healthcheck::{HealthSource, HeartbeatEvent};
use cohost_bus::codec::parse_heartbeat;
use cohost_bus::transport::{EntryFields, EventStream};
use cohost_bus::{BusError, Transport, TransportOptions};
use serde_json::{Map, Value};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// The stream-key prefix of a running stack (BUS-STREAM-008).
pub const DEFAULT_PREFIX: &str = "cohost";

/// A connection to the bus with the source name its events are published under (`cohostctl` or `dashboard`).
#[derive(Clone)]
pub struct BusLink {
    transport: Arc<Transport>,
    source: String,
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// `Number(text ?? 0)`: NaN for text that is not a number.
fn js_ts(text: Option<&str>) -> f64 {
    match text.map(str::trim) {
        None => 0.0,
        Some("") => 0.0,
        Some(t) => t.parse().unwrap_or(f64::NAN),
    }
}

/// The envelope `ts` as JSON: a whole number as an integer, NaN as null (what `JSON.stringify` makes of it).
fn ts_value(n: f64) -> Value {
    if n.is_finite() {
        crate::health::num(n)
    } else {
        Value::Null
    }
}

impl BusLink {
    /// Begins opening the connection in the background; never blocks or fails. Must be called inside a tokio runtime.
    pub fn new(url: &str, prefix: &str, source: &str) -> Self {
        let transport = Transport::new(
            url,
            TransportOptions {
                prefix: prefix.into(),
                fail_fast: false,
            },
        );
        Self {
            transport: Arc::new(transport),
            source: source.into(),
        }
    }

    /// Closes the connection; never fails.
    pub async fn close(&self) {
        self.transport.close().await;
    }

    /// The newest `count` events of the events stream, oldest first, each as `{id, type, ts, source, data}`. An entry whose type is missing or
    /// whose data is not JSON is left out, as the TypeScript `Bus.recent` leaves out an entry it cannot decode (the payload schemas are not
    /// checked here).
    // @spec CTRL-LAT-002
    pub async fn recent_events(&self, count: usize) -> Result<Vec<Value>, BusError> {
        let raw = self.transport.recent(EventStream::Events, count).await?;
        Ok(raw
            .into_iter()
            .filter_map(|e| {
                let kind = e.r#type.filter(|t| !t.is_empty())?;
                let data: Value = serde_json::from_str(e.data.as_deref().unwrap_or("{}")).ok()?;
                let mut m = Map::new();
                m.insert("id".into(), e.id.into());
                m.insert("type".into(), kind.into());
                m.insert("ts".into(), ts_value(js_ts(e.ts.as_deref())));
                m.insert(
                    "source".into(),
                    e.source.unwrap_or_else(|| "?".into()).into(),
                );
                m.insert("data".into(), data);
                Some(Value::Object(m))
            })
            .collect())
    }

    /// The Redis server's clock in ms (`TIME`).
    // @spec CTRL-CHECK-004
    pub async fn server_clock(&self) -> Result<f64, BusError> {
        Ok(self.transport.server_time().await? as f64)
    }

    /// The newest `count` heartbeats of the health stream, oldest first; an entry that is not a valid heartbeat is left out.
    // @spec BUS-HEALTH-004
    pub async fn health_history(&self, count: usize) -> Result<Vec<HeartbeatEvent>, BusError> {
        let raw = self.transport.recent(EventStream::Health, count).await?;
        Ok(raw
            .into_iter()
            .filter(|e| e.r#type.as_deref() == Some("service.heartbeat"))
            .filter_map(|e| {
                let data: Value = serde_json::from_str(e.data.as_deref().unwrap_or("{}")).ok()?;
                parse_heartbeat(&data).ok()?;
                Some(HeartbeatEvent {
                    ts: js_ts(e.ts.as_deref()),
                    data: HeartbeatData::from_json(&data)?,
                })
            })
            .collect())
    }
}

fn action_text(a: LifecycleAction) -> &'static str {
    match a {
        LifecycleAction::Start => "start",
        LifecycleAction::Stop => "stop",
        LifecycleAction::Restart => "restart",
    }
}

impl Audit for BusLink {
    /// Publishes the `service.lifecycle` event; its members are in the payload schema's order, and an absent detail is left out.
    // @spec CTRL-CLI-004, BUS-EVT-008
    async fn record(&self, rec: &LifecycleRecord) -> Result<(), String> {
        let mut data = Map::new();
        data.insert("service".into(), rec.service.clone().into());
        data.insert("action".into(), action_text(rec.action).into());
        data.insert("by".into(), rec.by.clone().into());
        data.insert("ok".into(), rec.ok.into());
        if let Some(d) = &rec.detail {
            data.insert("detail".into(), d.clone().into());
        }
        let fields = EntryFields {
            r#type: "service.lifecycle".into(),
            ts: now_ms().to_string(),
            source: self.source.clone(),
            data: Value::Object(data).to_string(),
        };
        self.transport
            .append(EventStream::Events, fields)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

impl GroupResetter for BusLink {
    /// Points the group at the stream's newest entry, creating it (and the stream) at `$` when it does not exist.
    // @spec CTRL-GUARD-004, BUS-GROUP-001
    async fn reset_group(&self, group: &str) -> Result<(), String> {
        let created = self
            .transport
            .create_group(group)
            .await
            .map_err(|e| e.to_string())?;
        if !created {
            self.transport
                .move_group_to_latest(group)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

impl HealthSource for BusLink {
    async fn recent_health(&self, count: usize) -> Result<Vec<HeartbeatEvent>, String> {
        self.health_history(count).await.map_err(|e| e.to_string())
    }

    async fn server_time(&self) -> Result<f64, String> {
        self.server_clock().await.map_err(|e| e.to_string())
    }
}
