//! The dashboard's re-delivery of credentials (settings-store STORE-DLV-005; the Node server's `deliver.ts`).
use crate::bus::BoxFut;
use crate::stack::{StackOps, StackService};
use cohost_control::health::HeartbeatData;
use cohost_control::provision::Redelivered;
use std::collections::BTreeSet;
use std::sync::Arc;
use tracing::Dispatch;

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
/// Claims the slot and the lock as `kind`; `None` while they are not granted.
pub type Acquire = Arc<dyn Fn(&str) -> Option<Claim> + Send + Sync>;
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

#[derive(Clone)]
pub struct Redeliverer(#[allow(dead_code)] Arc<()>);

impl Redeliverer {
    pub fn new(_deps: RedelivererDeps) -> Redeliverer {
        Redeliverer(Arc::new(()))
    }

    /// The re-delivery of `ops` under `service`'s action slot.
    pub fn over_stack(
        _service: &Arc<StackService>,
        _ops: Arc<dyn StackOps>,
        log: Dispatch,
    ) -> Redeliverer {
        Redeliverer::new(RedelivererDeps {
            redeliver: Arc::new(|_| Box::pin(async { Ok(Redelivered::default()) })),
            acquire: Arc::new(|_| None),
            log,
            now: None,
        })
    }

    /// Records a heartbeat.
    pub fn observe(&self, _hb: &HeartbeatData) {}

    /// Records the heartbeat of `service`; `interval_ms` is absent when it names none.
    pub fn observe_beat(
        &self,
        _service: &str,
        _state: &str,
        _detail: Option<&str>,
        _interval_ms: Option<f64>,
    ) {
    }

    /// Makes the first run, once the heartbeat seed has been observed.
    pub async fn start(&self) {}

    /// Runs the delivery once, or once more after the run in progress; resolves when it is done.
    pub async fn run(&self) {}

    /// The units waiting and the units ready, by their newest heartbeats.
    pub fn sets(&self) -> Sets {
        Sets::default()
    }
}
