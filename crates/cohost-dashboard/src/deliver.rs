//! The dashboard's re-delivery of credentials (settings-store STORE-DLV-005; the Node server's `deliver.ts`): at its start, and
//! afterwards while it runs, it delivers credentials to every running unit that waits for them or whose container was started since
//! its last delivery, through the control crate's provisioner, whenever no lifecycle action holds the slot and the lifecycle lock.
//!
//! The re-deliverer follows the heartbeats and runs the delivery when asked (at start, on a `waiting for credentials` heartbeat, on a
//! change of the stack snapshot). A unit counts as waiting only for a waiting heartbeat received after its last delivery, so one
//! delivery per container start is made; a run asked for while one is running runs once more after it; a run that finds a lifecycle
//! action holding the slot is skipped (that action delivers to what it starts).
//!
//! Its log lines carry unit ids and the control plane's failure texts only, never a credential value (DSRV-STK-033): it handles no
//! message, only the sets of unit ids it gives the delivery and the unit ids and texts the delivery answers.
use crate::bus::BoxFut;
use crate::stack::{Refusal, StackOps, StackService};
use cohost_control::health::HeartbeatData;
use cohost_control::healthcheck::WAITING_DETAIL;
use cohost_control::provision::Redelivered;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tracing::Dispatch;
use tracing::instrument::WithSubscriber;

/// The heartbeat interval assumed for a heartbeat that names none (shared-runtime's default).
const DEFAULT_INTERVAL_MS: f64 = 5000.0;

/// The units waiting for their credentials and the units ready, by their newest heartbeats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sets {
    pub waiting: BTreeSet<String>,
    pub ready: BTreeSet<String>,
}

/// The delivery the control plane runs, given the units waiting and the units ready; `Err` is a delivery that failed outright.
pub type Redeliver =
    Arc<dyn Fn(Sets) -> BoxFut<'static, Result<Redelivered, String>> + Send + Sync>;
/// What a claim of the action slot and the lifecycle lock holds; dropping it frees both.
pub type Claim = Box<dyn Send>;
/// Claims the slot and the lock as `kind`; the refusal says whether they are held by another (`Busy`) or the lock could not be taken
/// at all (`Failed`, with the text of the error).
pub type Acquire = Arc<dyn Fn(&str) -> Result<Claim, Refusal> + Send + Sync>;
/// The time in milliseconds.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub struct RedelivererDeps {
    pub redeliver: Redeliver,
    pub acquire: Acquire,
    /// Where the lines of the re-delivery are logged.
    pub log: Dispatch,
    /// The system's time when absent.
    pub now: Option<Clock>,
}

struct Beat {
    state: String,
    detail: Option<String>,
    at: u64,
    interval_ms: f64,
}

#[derive(Default)]
struct State {
    beats: BTreeMap<String, Beat>,
    /// The time of the run that last delivered to each unit.
    delivered: BTreeMap<String, u64>,
    /// The run in progress: resolves to `true` when it has ended.
    running: Option<watch::Receiver<bool>>,
    /// Whether a run was asked for while one was running.
    again: bool,
    /// False until `start`: no run is made before the heartbeat seed has been observed whole.
    live: bool,
}

struct Inner {
    deps: RedelivererDeps,
    now: Clock,
    handle: Handle,
    state: Mutex<State>,
    /// True once `start` has been called.
    live: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct Redeliverer(Arc<Inner>);

/// Whether `unit` waits: its newest heartbeat says so and arrived more than one heartbeat interval after its last delivery. A waiting
/// heartbeat the unit sent before it took the delivered message can arrive just after the delivery; holding off for one interval keeps
/// a second message from being left unclaimed in its `/run/cohost`. A container started again meanwhile is still delivered to, by its
/// changed `StartedAt`.
fn waits(st: &State, unit: &str) -> bool {
    let Some(b) = st.beats.get(unit) else {
        return false;
    };
    if b.state != "starting" || b.detail.as_deref() != Some(WAITING_DETAIL) {
        return false;
    }
    match st.delivered.get(unit) {
        None => true,
        Some(last) => (b.at as f64) > (*last as f64) + b.interval_ms,
    }
}

impl Redeliverer {
    /// Built inside a runtime, which the runs are spawned on.
    pub fn new(deps: RedelivererDeps) -> Redeliverer {
        let now = deps
            .now
            .clone()
            .unwrap_or_else(|| Arc::new(crate::publish::now_ms));
        Redeliverer(Arc::new(Inner {
            deps,
            now,
            handle: Handle::current(),
            state: Mutex::new(State::default()),
            live: watch::channel(false).0,
        }))
    }

    /// The re-delivery of `ops` under `service`'s action slot and lifecycle lock. It holds the service weakly, so the service's
    /// listeners, which hold the re-deliverer, make no cycle.
    pub fn over_stack(
        service: &Arc<StackService>,
        ops: Arc<dyn StackOps>,
        log: Dispatch,
    ) -> Redeliverer {
        let service: Weak<StackService> = Arc::downgrade(service);
        Redeliverer::new(RedelivererDeps {
            redeliver: Arc::new(move |sets: Sets| {
                let ops = ops.clone();
                Box::pin(async move { Ok(ops.redeliver(sets.waiting, sets.ready).await) })
            }),
            acquire: Arc::new(move |kind: &str| {
                let svc = service.upgrade().ok_or(Refusal::Busy)?;
                svc.try_acquire(kind).map(|g| Box::new(g) as Claim)
            }),
            log,
            now: None,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records a heartbeat; a `waiting for credentials` one asks for a run.
    // @spec DSRV-STK-028, DSRV-STK-029
    pub fn observe(&self, hb: &HeartbeatData) {
        self.observe_beat(
            &hb.service,
            &hb.state,
            hb.detail.as_deref(),
            Some(hb.interval_ms),
        );
    }

    /// Records the heartbeat of `service`; `interval_ms` is absent when it names none, and 5000 ms is taken.
    // @spec DSRV-STK-028, DSRV-STK-029
    pub fn observe_beat(
        &self,
        service: &str,
        state: &str,
        detail: Option<&str>,
        interval_ms: Option<f64>,
    ) {
        let at = (self.0.now)();
        let ask = {
            let mut st = self.lock();
            st.beats.insert(
                service.to_string(),
                Beat {
                    state: state.to_string(),
                    detail: detail.map(String::from),
                    at,
                    interval_ms: interval_ms.unwrap_or(DEFAULT_INTERVAL_MS),
                },
            );
            st.live && state == "starting" && detail == Some(WAITING_DETAIL) && waits(&st, service)
        };
        if ask {
            self.ask();
        }
    }

    /// Makes the first run, once the heartbeat seed has been observed, and lets every later trigger run: a run asked for before (a
    /// seeded `waiting` heartbeat, a stack probe change) would miss the `ready` heartbeats seeded after it.
    // @spec DSRV-STK-027
    pub async fn start(&self) {
        self.lock().live = true;
        let done = self.request();
        self.0.live.send_replace(true);
        if let Some(mut done) = done {
            let _ = done.wait_for(|d| *d).await;
        }
    }

    /// Resolves once `start` has been called, with its first run made or in progress.
    #[doc(hidden)]
    pub async fn started(&self) {
        let _ = self.0.live.subscribe().wait_for(|l| *l).await;
    }

    /// Resolves when the run in progress, if any, has ended; it asks for no run.
    #[doc(hidden)]
    pub async fn idle(&self) {
        let running = self.lock().running.clone();
        if let Some(mut done) = running {
            let _ = done.wait_for(|d| *d).await;
        }
    }

    /// The units waiting and the units ready, by their newest heartbeats.
    // @spec DSRV-STK-028
    pub fn sets(&self) -> Sets {
        let st = self.lock();
        let mut out = Sets::default();
        for (unit, b) in &st.beats {
            if waits(&st, unit) {
                out.waiting.insert(unit.clone());
            } else if b.state == "ready" || b.state == "degraded" {
                out.ready.insert(unit.clone());
            }
        }
        out
    }

    /// Asks for a run without waiting for it (a change of the stack snapshot, a waiting heartbeat).
    // @spec DSRV-STK-029
    pub fn ask(&self) {
        let _ = self.request();
    }

    /// Runs the delivery once (or once more after the run in progress); resolves when it is done. A caller that stops waiting leaves
    /// the run going.
    // @spec DSRV-STK-030
    pub async fn run(&self) {
        if let Some(mut done) = self.request() {
            let _ = done.wait_for(|d| *d).await;
        }
    }

    /// Starts a run, or marks that the one in progress is to run once more; `None` before `start`.
    fn request(&self) -> Option<watch::Receiver<bool>> {
        let (tx, rx) = {
            let mut st = self.lock();
            if !st.live {
                return None;
            }
            if let Some(rx) = st.running.clone() {
                st.again = true;
                return Some(rx);
            }
            let (tx, rx) = watch::channel(false);
            st.running = Some(rx.clone());
            st.again = false;
            (tx, rx)
        };
        let me = self.clone();
        self.0.handle.spawn(
            async move {
                let mut run = Run {
                    me: me.clone(),
                    tx,
                    clean: false,
                };
                loop {
                    me.once().await;
                    let mut st = me.lock();
                    if st.again {
                        st.again = false;
                        continue;
                    }
                    st.running = None;
                    break;
                }
                run.clean = true;
            }
            .with_subscriber(self.0.deps.log.clone()),
        );
        Some(rx)
    }

    /// One delivery under the slot and the lock.
    // @spec DSRV-STK-031, DSRV-STK-032, DSRV-STK-033
    async fn once(&self) {
        let claim = match (self.0.deps.acquire)("deliver") {
            Ok(claim) => claim,
            // Another holds the slot or the lock: that holder delivers to what it starts.
            Err(Refusal::Busy) => return,
            // The lock cannot be used at all: the run is skipped and the next trigger tries again.
            Err(Refusal::Failed(why)) => {
                tracing::warn!(err = %why, "the credentials could not be delivered");
                return;
            }
        };
        let (redeliver, sets) = (self.0.deps.redeliver.clone(), self.sets());
        // The delivery runs on a task of its own so that a panic in it ends this run and not the loop that makes the next one, under
        // the re-deliverer's log. A panic is logged here as a fixed message: its payload, which the process's panic hook prints where
        // the panic happens, is never read.
        let delivery = async move { redeliver(sets).await };
        let result = match self
            .0
            .handle
            .spawn(delivery.with_subscriber(self.0.deps.log.clone()))
            .await
        {
            Ok(r) => r,
            Err(e) if e.is_panic() => Err("the delivery panicked".to_string()),
            Err(_) => Err("the delivery was cancelled".to_string()),
        };
        match result {
            Ok(r) => {
                let at = (self.0.now)();
                {
                    let mut st = self.lock();
                    for u in &r.delivered {
                        st.delivered.insert(u.clone(), at);
                    }
                }
                for u in &r.delivered {
                    tracing::info!("delivered credentials to {u}");
                }
                for f in &r.failures {
                    tracing::warn!("{f}");
                }
            }
            Err(e) => tracing::warn!(err = %e, "the credentials could not be delivered"),
        }
        drop(claim);
    }
}

/// A run in progress. However it ends (a panic in the run included), the next trigger can start a run, and everyone waiting for it is
/// answered.
struct Run {
    me: Redeliverer,
    tx: watch::Sender<bool>,
    /// Set when the loop ended normally, having cleared the state itself under the lock that decided it was over.
    clean: bool,
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.clean {
            let mut st = self.me.lock();
            st.running = None;
            st.again = false;
        }
        let _ = self.tx.send(true);
    }
}
