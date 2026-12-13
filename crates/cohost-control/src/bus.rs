//! The control crate's link to the bus (CORE-BND-013, CORE-LAY-002): the lifecycle audit, the consumer-group reset, the heartbeat history and
//! the server clock a healthcheck reads, and the event history the latency report reads, all over `cohost-bus`'s transport.

use crate::controller::{Audit, GroupResetter, LifecycleAction, LifecycleRecord};
use crate::health::HeartbeatData;
use crate::healthcheck::{HealthSource, HeartbeatEvent};
use crate::util::js_trim;
use cohost_bus::codec::parse_heartbeat;
use cohost_bus::transport::{EntryFields, EventStream, RawEntry};
use cohost_bus::{BusError, Transport, TransportOptions};
use serde_json::{Map, Value};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// The stream-key prefix of a running stack (BUS-STREAM-008).
pub const DEFAULT_PREFIX: &str = "cohost";

/// What a link does when Redis cannot be reached or its connection drops; each caller of `BusLink::new` names its choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectMode {
    /// One connect attempt, ever: once it failed, every later command is refused at once with `BUS_CONNECTION` (BUS-STREAM-009). `cohostctl`'s
    /// choice, so a command against a stopped stack ends with one line instead of waiting (CTRL-CLI-017).
    FailFast,
    /// The connection is opened again after a failure, so a later command succeeds once Redis is back: the choice of a long-running caller
    /// (the dashboard server) and of the container healthcheck.
    Reconnect,
}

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

/// `Number(text ?? 0)` for an envelope `ts`: 0 for a missing or blank text, a decimal number, `Infinity` with or without a sign, or a
/// `0x`, `0o` or `0b` whole number; NaN for any other text (`inf`, `nan`, `1_000`).
fn js_ts(text: Option<&str>) -> f64 {
    let t = js_trim(text.unwrap_or("0"));
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            return digits
                .chars()
                .try_fold(0.0, |n, c| {
                    Some(n * f64::from(radix) + f64::from(c.to_digit(radix)?))
                })
                .filter(|_| !digits.is_empty())
                .unwrap_or(f64::NAN);
        }
    }
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if t.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c)) => {
            t.parse().unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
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
    // @spec CTRL-CLI-017
    pub fn new(url: &str, prefix: &str, source: &str, connect: ConnectMode) -> Self {
        let transport = Transport::new(
            url,
            TransportOptions {
                prefix: prefix.into(),
                fail_fast: connect == ConnectMode::FailFast,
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

    /// A link over a transport another owner opened: the dashboard server's, whose one connection the link shares.
    pub fn over(transport: Arc<Transport>, source: &str) -> Self {
        Self {
            transport,
            source: source.into(),
        }
    }

    /// The newest `count` events of the events stream, oldest first, each as `{id, type, ts, source, data}`. An entry whose type is missing or
    /// whose data is not JSON is left out, as the TypeScript `Bus.recent` leaves out an entry it cannot decode (the payload schemas are not
    /// checked here).
    // @spec CTRL-LAT-002
    pub async fn recent_events(&self, count: usize) -> Result<Vec<Value>, BusError> {
        let raw = self.transport.recent(EventStream::Events, count).await?;
        Ok(Self::events_of(raw))
    }

    /// The entries of the events stream as `recent_events` gives them: the decoding alone, for a caller that holds the entries.
    pub fn events_of(raw: Vec<RawEntry>) -> Vec<Value> {
        raw.into_iter()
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
            .collect()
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
            .map_err(|e| e.message)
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
            .map_err(|e| e.message)?;
        if !created {
            self.transport
                .move_group_to_latest(group)
                .await
                .map_err(|e| e.message)?;
        }
        Ok(())
    }
}

impl HealthSource for BusLink {
    async fn recent_health(&self, count: usize) -> Result<Vec<HeartbeatEvent>, String> {
        self.health_history(count).await.map_err(|e| e.message)
    }

    async fn server_time(&self) -> Result<f64, String> {
        self.server_clock().await.map_err(|e| e.message)
    }
}
