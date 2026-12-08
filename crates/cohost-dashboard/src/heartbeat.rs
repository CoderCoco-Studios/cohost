//! The dashboard's own heartbeat on the health stream, as the shared boot code of the Node server publishes it
//! (`packages/shared/src/lifecycle.ts`, `startHeartbeat`): `starting` at once, the same entry every 5 s, `ready` at once when told,
//! and one `stopping` at the end. A publish that fails is neither retried nor fatal; one warning is logged for each 60 s in which one
//! failed (DASH-SRV-HEALTH-001, DSRV-HB-001 to DSRV-HB-004, DSRV-EVT-021).
use crate::bus::BusPort;
use crate::events::{Json, SOURCE, normalise};
use cohost_bus::transport::{EntryFields, EventStream};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tokio::time::Instant;
use tracing::Dispatch;
use tracing::instrument::WithSubscriber;

/// The republish interval of every service's heartbeat, fixed (SHARED-LIFE-007).
pub const HEARTBEAT_EVERY_MS: u64 = 5000;
/// At most one failed-publish warning in this window.
const WARN_EVERY: Duration = Duration::from_secs(60);
/// The longest `stop` waits for the `stopping` heartbeat to be published (the shared shutdown's hook limit).
const STOP_WITHIN: Duration = Duration::from_millis(2000);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Base {
    Starting,
    Ready,
    Stopping,
}

struct State {
    base: Base,
    last_warn: Option<Instant>,
    failed: u64,
    stopped: bool,
}

struct Shared {
    bus: Arc<dyn BusPort>,
    instance: String,
    started_at: u64,
    dispatch: Dispatch,
    state: Mutex<State>,
}

pub struct Heartbeat {
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `<HOSTNAME or local>-<8 hex digits>`, as the bus names its consumer.
fn instance_name() -> String {
    let host = std::env::var("HOSTNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "local".into());
    let mut bytes = [0u8; 4];
    let _ = getrandom::fill(&mut bytes);
    format!(
        "{host}-{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

impl Shared {
    fn payload(&self, state: &str) -> String {
        let p: Value = json!({
            "service": "dashboard",
            "instance": self.instance,
            "pid": std::process::id(),
            "version": env!("CARGO_PKG_VERSION"),
            "startedAt": self.started_at,
            "state": state,
            "deps": {},
            "mode": "live",
            "intervalMs": HEARTBEAT_EVERY_MS,
        });
        // The payload as the schema returns it, in its member order (DSRV-EVT-021).
        Json::parse(&p.to_string())
            .and_then(|j| normalise("service.heartbeat", j).ok())
            .map_or_else(|| p.to_string(), |j| j.stringify())
    }

    async fn publish(&self, state: &str) {
        let fields = EntryFields {
            r#type: "service.heartbeat".into(),
            ts: now_ms().to_string(),
            source: SOURCE.into(),
            data: self.payload(state),
        };
        if self.bus.append(EventStream::Health, fields).await.is_err() {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            s.failed += 1;
            let now = Instant::now();
            if s.last_warn
                .is_none_or(|t| now.duration_since(t) >= WARN_EVERY)
            {
                s.last_warn = Some(now);
                let failed = std::mem::take(&mut s.failed);
                drop(s);
                tracing::dispatcher::with_default(&self.dispatch, || {
                    tracing::warn!(
                        service = "dashboard",
                        failed = failed,
                        "heartbeat publish failed"
                    );
                });
            }
        }
    }

    fn base(&self) -> Base {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).base
    }

    fn text(base: Base) -> &'static str {
        match base {
            Base::Starting => "starting",
            Base::Ready => "ready",
            Base::Stopping => "stopping",
        }
    }
}

impl Heartbeat {
    /// Publishes `starting` now and again every 5 s. Must be called inside a tokio runtime.
    // @spec DSRV-HB-001, DASH-SRV-HEALTH-001
    pub fn start(bus: Arc<dyn BusPort>) -> Heartbeat {
        let shared = Arc::new(Shared {
            bus,
            instance: instance_name(),
            started_at: now_ms(),
            dispatch: tracing::dispatcher::get_default(Clone::clone),
            state: Mutex::new(State {
                base: Base::Starting,
                last_warn: None,
                failed: 0,
                stopped: false,
            }),
        });
        let (stop, mut stopped) = watch::channel(false);
        let beat = shared.clone();
        tokio::spawn(
            async move {
                // The first heartbeat is `starting`, whatever has been told since the call returned.
                beat.publish("starting").await;
                let every = Duration::from_millis(HEARTBEAT_EVERY_MS);
                let mut interval = tokio::time::interval_at(Instant::now() + every, every);
                loop {
                    tokio::select! {
                        _ = interval.tick() => {}
                        _ = stopped.changed() => return,
                    }
                    let base = beat.base();
                    beat.publish(Shared::text(base)).await;
                }
            }
            .with_subscriber(shared.dispatch.clone()),
        );
        Heartbeat { shared, stop }
    }

    /// Publishes `ready` at once (DSRV-HB-002): both listeners listen.
    // @spec DSRV-HB-002, DASH-SRV-HEALTH-001
    pub fn ready(&self) {
        {
            let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if s.stopped {
                return;
            }
            s.base = Base::Ready;
        }
        let shared = self.shared.clone();
        tokio::spawn(
            async move { shared.publish("ready").await }
                .with_subscriber(self.shared.dispatch.clone()),
        );
    }

    /// Publishes `stopping` once, waiting at most 2 s for it, and ends the beat. Idempotent (DSRV-HB-003).
    // @spec DSRV-HB-003, DASH-SRV-HEALTH-001
    pub async fn stop(&self) {
        {
            let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if s.stopped {
                return;
            }
            s.stopped = true;
            s.base = Base::Stopping;
        }
        self.stop.send_replace(true);
        let _ = tokio::time::timeout(STOP_WITHIN, self.shared.publish("stopping")).await;
    }
}
