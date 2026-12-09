//! The stack service: the state side of the Node server's `stack.ts` (dashboard-server design, "The stack service").
use crate::bus::BoxFut;
use crate::feed::{BusReach, StackLogBody, StackSource};
use cohost_control::compose::{ServiceDerivation, StackReader, StackSettings};
use cohost_control::exec::Exec;
use cohost_control::lock::LifecycleLock;
use cohost_control::stack::{StackController, StackStatus};
use cohost_store::error::StoreError;
use cohost_store::store::{StackRead, Store};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PROBE_MS: u64 = 5000;
pub const NOT_PROBED: &str = "stack status has not been probed yet";

/// The slice of the stack controller the service reads.
pub trait StackOps: Send + Sync {
    fn status(&self) -> BoxFut<'_, StackStatus>;
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus>;
}

/// The optional services' derivation from one read of the settings store; `None` while it cannot be read.
pub type Derive =
    Arc<dyn Fn() -> BoxFut<'static, Option<Vec<ServiceDerivation>>> + Send + Sync>;

pub fn store_derivation(_store: Arc<Mutex<Store>>) -> Derive {
    Arc::new(|| Box::pin(async { None }))
}

pub fn derivation_over(
    _read: Arc<dyn Fn() -> Result<StackRead, StoreError> + Send + Sync>,
) -> Derive {
    Arc::new(|| Box::pin(async { None }))
}

pub fn settings_from(_read: Result<StackRead, StoreError>) -> Result<Option<StackSettings>, String> {
    Ok(None)
}

/// The real executor's stack, behind the test run's refusal (DSRV-STK-002).
pub fn process_ops(
    _ctx: &StackContext,
    _test_run: bool,
    _temp: &Path,
) -> Result<Arc<dyn StackOps>, String> {
    Err("not built".into())
}

pub struct StoreStackReader {
    pub store: Arc<Mutex<Store>>,
}

impl StackReader for StoreStackReader {
    async fn read(&self) -> Result<Option<StackSettings>, String> {
        Ok(None)
    }
}

pub fn controller_ops<E, S>(_c: StackController<E, S>) -> Arc<dyn StackOps>
where
    E: Exec + Clone + Send + Sync + 'static,
    S: StackReader + Send + Sync + 'static,
{
    struct Nothing;
    impl StackOps for Nothing {
        fn status(&self) -> BoxFut<'_, StackStatus> {
            Box::pin(async { unreachable!() })
        }
        fn status_with_restarts(&self) -> BoxFut<'_, StackStatus> {
            Box::pin(async { unreachable!() })
        }
    }
    Arc::new(Nothing)
}

/// What a stack is built from: the server's root, its open settings store and the environment the programs would run in.
pub struct StackContext {
    pub root: PathBuf,
    pub store: Arc<Mutex<Store>>,
    pub env: BTreeMap<String, String>,
}

type Make = Box<dyn FnOnce(&StackContext) -> Result<Arc<dyn StackOps>, String> + Send>;

pub struct StackConfig {
    /// The environment the programs run in; the process's when absent.
    pub env: Option<BTreeMap<String, String>>,
    /// The time between probes; 5 s when absent.
    pub probe: Option<Duration>,
    pub(crate) make: Make,
}

impl StackConfig {
    pub fn process() -> StackConfig {
        StackConfig {
            env: None,
            probe: None,
            make: Box::new(|_| Err("not built".into())),
        }
    }

    pub fn with_exec<E>(_exec: E) -> StackConfig
    where
        E: Exec + Clone + Send + Sync + 'static,
    {
        StackConfig {
            env: None,
            probe: None,
            make: Box::new(|_| Err("not built".into())),
        }
    }
}

/// The refusal of a test run: `Err` with the reason unless every Docker program the environment's `PATH` resolves is under `temp`.
pub fn refuse_outside_temp(_env: &BTreeMap<String, String>, _temp: &Path) -> Result<(), String> {
    Ok(())
}

pub struct StackServiceOptions {
    pub bus: Arc<dyn Fn() -> BusReach + Send + Sync>,
    pub lock: Option<Arc<LifecycleLock>>,
    pub pid: Option<u32>,
    pub derive: Option<Derive>,
    pub probe: Duration,
}

/// The slot an action holds; dropping it frees the slot and the lifecycle lock.
pub struct SlotGuard {}

pub type Subscription = u64;

pub struct StackService {}

impl StackService {
    pub fn new(_o: StackServiceOptions) -> Arc<StackService> {
        Arc::new(StackService {})
    }
    pub fn attach(&self, _ops: Arc<dyn StackOps>) {}
    pub async fn probe(&self) {}
    pub async fn observe(&self, _s: StackStatus) {}
    pub fn start(self: &Arc<Self>) {}
    pub fn stop(&self) {}
    pub fn refresh(&self) {}
    pub fn snapshot_now(&self) -> Value {
        json!({})
    }
    pub async fn rederive(&self) {}
    pub fn on_change(&self, _cb: Arc<dyn Fn(&Value) + Send + Sync>) -> Subscription {
        0
    }
    pub fn off_change(&self, _id: Subscription) {}
    pub fn try_acquire(&self, _kind: &str) -> Option<SlotGuard> {
        None
    }
    pub fn busy_kind(&self) -> Option<String> {
        None
    }
    pub fn busy_detail(&self) -> String {
        String::new()
    }
    pub fn running_overrides(&self, _section: &str) -> Map<String, Value> {
        Map::new()
    }
}

impl StackSource for StackService {
    fn snapshot(&self, _bus: BusReach) -> Value {
        json!({})
    }
    fn progress(&self) -> Option<Value> {
        None
    }
    fn log_snapshot(&self) -> Option<StackLogBody> {
        None
    }
    fn running_units(&self) -> Vec<String> {
        Vec::new()
    }
}
