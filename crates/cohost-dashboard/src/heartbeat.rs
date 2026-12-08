//! The dashboard's own heartbeat on the health stream, as the shared boot code of the Node server publishes it
//! (`packages/shared/src/lifecycle.ts`, `startHeartbeat`): `starting` at once, the same entry every 5 s, `ready` at once when told,
//! and one `stopping` at the end. A publish that fails is neither retried nor fatal; one warning is logged for each 60 s in which one
//! failed (DASH-SRV-HEALTH-001, DSRV-HB-001 to DSRV-HB-004, DSRV-EVT-021).
use crate::bus::BusPort;
use crate::events::{Json, SOURCE, normalise};
use cohost_bus::transport::{EntryFields, EventStream};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, watch};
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

/// One heartbeat to publish, in the order it was asked for; `done` is told once it has been written or has failed.
struct Beat {
    state: &'static str,
    done: Option<oneshot::Sender<()>>,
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
    /// To the one task that appends, so the entries land on the stream in the order the states were set (DSRV-HB-007).
    queue: mpsc::UnboundedSender<Beat>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// When the operating system started this process, in milliseconds since the epoch; where it does not say, the first time the crate
/// asked. The same value for every heartbeat of the process (DSRV-HB-005): the Node server reports the time its shared module was
/// loaded, which is the start of the process.
fn process_started_at() -> u64 {
    static STARTED: OnceLock<u64> = OnceLock::new();
    *STARTED.get_or_init(|| os_process_start().unwrap_or_else(now_ms))
}

#[cfg(target_os = "linux")]
fn os_process_start() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // Field 22 is the start in clock ticks after boot; the name in field 2 may hold spaces, so count from its closing bracket.
    let ticks: u64 = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()?;
    let boot: u64 = std::fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    // SAFETY: `sysconf` reads a system constant and touches no memory of ours.
    let per_second = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    (per_second > 0).then(|| boot * 1000 + ticks * 1000 / per_second)
}

#[cfg(not(target_os = "linux"))]
fn os_process_start() -> Option<u64> {
    None
}

/// `<hostname>-<8 hex digits>`, as the bus names its consumer (`${process.env.HOSTNAME ?? "local"}-...`): `local` only when
/// `HOSTNAME` is not set, so an empty one is kept (DSRV-HB-006).
pub fn instance_name(hostname: Option<&str>) -> String {
    let mut bytes = [0u8; 4];
    let _ = getrandom::fill(&mut bytes);
    format!(
        "{}-{}",
        hostname.unwrap_or("local"),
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
    // @spec DSRV-HB-001, DSRV-HB-007, DASH-SRV-HEALTH-001
    pub fn start(bus: Arc<dyn BusPort>) -> Heartbeat {
        let shared = Arc::new(Shared {
            bus,
            instance: instance_name(
                std::env::var_os("HOSTNAME")
                    .map(|h| h.to_string_lossy().into_owned())
                    .as_deref(),
            ),
            started_at: process_started_at(),
            dispatch: tracing::dispatcher::get_default(Clone::clone),
            state: Mutex::new(State {
                base: Base::Starting,
                last_warn: None,
                failed: 0,
                stopped: false,
            }),
        });
        let (queue, mut inbox) = mpsc::unbounded_channel::<Beat>();
        // The first heartbeat is `starting`, whatever is told after the call returns.
        let _ = queue.send(Beat {
            state: "starting",
            done: None,
        });
        // The one task that appends: each heartbeat is written, or has failed, before the next is begun.
        let writer = shared.clone();
        tokio::spawn(
            async move {
                while let Some(beat) = inbox.recv().await {
                    writer.publish(beat.state).await;
                    if let Some(done) = beat.done {
                        let _ = done.send(());
                    }
                    if beat.state == "stopping" {
                        return;
                    }
                }
            }
            .with_subscriber(shared.dispatch.clone()),
        );
        let (stop, mut stopped) = watch::channel(false);
        let (beat, every_queue) = (shared.clone(), queue.clone());
        tokio::spawn(
            async move {
                let every = Duration::from_millis(HEARTBEAT_EVERY_MS);
                let mut interval = tokio::time::interval_at(Instant::now() + every, every);
                loop {
                    tokio::select! {
                        _ = interval.tick() => {}
                        _ = stopped.changed() => return,
                    }
                    // Read the state and queue it together, as `ready` and `stop` do, so the order is the order they were set.
                    let s = beat.state.lock().unwrap_or_else(|e| e.into_inner());
                    if s.stopped {
                        return;
                    }
                    let _ = every_queue.send(Beat {
                        state: Shared::text(s.base),
                        done: None,
                    });
                }
            }
            .with_subscriber(shared.dispatch.clone()),
        );
        Heartbeat {
            shared,
            stop,
            queue,
        }
    }

    /// Publishes `ready` at once (DSRV-HB-002): both listeners listen.
    // @spec DSRV-HB-002, DSRV-HB-007, DASH-SRV-HEALTH-001
    pub fn ready(&self) {
        let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.stopped {
            return;
        }
        s.base = Base::Ready;
        let _ = self.queue.send(Beat {
            state: "ready",
            done: None,
        });
    }

    /// Publishes `stopping` once, behind every heartbeat asked for before it, waiting at most 2 s for it to be written, and ends the
    /// beat. Idempotent (DSRV-HB-003).
    // @spec DSRV-HB-003, DSRV-HB-007, DASH-SRV-HEALTH-001
    pub async fn stop(&self) {
        let (done, written) = oneshot::channel();
        {
            let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if s.stopped {
                return;
            }
            s.stopped = true;
            s.base = Base::Stopping;
            let _ = self.queue.send(Beat {
                state: "stopping",
                done: Some(done),
            });
        }
        self.stop.send_replace(true);
        let _ = tokio::time::timeout(STOP_WITHIN, written).await;
    }
}
