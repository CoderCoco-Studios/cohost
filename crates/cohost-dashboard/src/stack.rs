//! The stack service: the state side of the Node server's `stack.ts` (dashboard-server design, "The stack service"). The probe of
//! the Compose status, the restart counts kept across reads, the derivation of the optional services, the one action slot with the
//! lifecycle lock, and the listeners the feed hears the changes through.
use crate::bus::BoxFut;
use crate::feed::{BusReach, StackLogBody, StackSource};
use cohost_control::compose::{
    ComposeBuilderOptions, ServiceDerivation, StackReader, StackSettings, derive_optional_services,
    stack_settings,
};
use cohost_control::exec::Exec;
use cohost_control::health::{ServiceHealth, with_container_restarts};
use cohost_control::lock::{Acquire, LifecycleLock, LockGuard};
use cohost_control::manifest::service_manifest;
use cohost_control::process::ProcessExec;
use cohost_control::provision::{BoxFuture, Prepared, Provisioner};
use cohost_control::runtime::ComposeRuntimeOptions;
use cohost_control::stack::{
    ContainerStatus, ONE_SHOTS, StackController, StackControllerOptions, StackStatus, stack_state,
};
use cohost_store::error::StoreError;
use cohost_store::store::{StackRead, Store};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::task::JoinHandle;

pub const PROBE_MS: u64 = 5000;
pub const NOT_PROBED: &str = "stack status has not been probed yet";

/// The slice of the stack controller the service reads.
pub trait StackOps: Send + Sync {
    fn status(&self) -> BoxFut<'_, StackStatus>;
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus>;
}

struct Controller<E, S>(StackController<E, S>);

impl<E, S> StackOps for Controller<E, S>
where
    E: Exec + Clone + Send + Sync + 'static,
    S: StackReader + Send + Sync + 'static,
{
    fn status(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(self.0.status())
    }
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(self.0.status_with_restarts())
    }
}

/// A stack controller as the service's operations.
pub fn controller_ops<E, S>(c: StackController<E, S>) -> Arc<dyn StackOps>
where
    E: Exec + Clone + Send + Sync + 'static,
    S: StackReader + Send + Sync + 'static,
{
    Arc::new(Controller(c))
}

// ------------------------------------------------------------------------------------------------------------ the store's reads

/// Whether a failed read only met another connection's lock: the store's own `busy`, or SQLite's `SQLITE_BUSY`.
fn busy(e: &StoreError) -> bool {
    e.kind == "busy" || e.sqlite_code.is_some_and(|c| c & 0xff == 5)
}

/// Whether a failed read is another program writing, worth another try: the store's `busy`, or SQLite's `SQLITE_BUSY` or
/// `SQLITE_LOCKED` with any extended code.
fn transient(e: &StoreError) -> bool {
    e.kind == "busy" || e.sqlite_code.is_some_and(|c| matches!(c & 0xff, 5 | 6))
}

/// The optional services' derivation from one read of the settings store; `None` while it cannot be read.
pub type Derive = Arc<dyn Fn() -> BoxFut<'static, Option<Vec<ServiceDerivation>>> + Send + Sync>;

pub type Read = Arc<dyn Fn() -> Result<StackRead, StoreError> + Send + Sync>;

/// The derivation over `read`, run on the blocking pool. A read that fails only because the store is busy answers the last
/// derivation, so lock contention does not drop it; any other failure answers none (STORE-SET-008, DASH-HOST-STACK-018).
// @spec DASH-HOST-STACK-018
pub fn derivation_over(read: Read) -> Derive {
    let last: Arc<Mutex<Option<Vec<ServiceDerivation>>>> = Arc::default();
    Arc::new(move || {
        let (read, last) = (read.clone(), last.clone());
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
                match read() {
                    Ok(r) => *last = Some(derive_optional_services(&r)),
                    Err(e) if !busy(&e) => *last = None,
                    Err(_) => {}
                }
                last.clone()
            })
            .await
            .unwrap_or(None)
        })
    })
}

/// The derivation over the settings store the server holds open.
pub fn store_derivation(store: Arc<Mutex<Store>>) -> Derive {
    derivation_over(Arc::new(move || {
        store.lock().unwrap_or_else(|e| e.into_inner()).stack_read()
    }))
}

/// The observe-scope read of the `stack` section from one read of the store: its settings, none when the store cannot be used (the
/// defaults apply), the failure for a busy store (CTRL-STACK-035).
// @spec DSRV-STK-003
pub fn settings_from(read: Result<StackRead, StoreError>) -> Result<Option<StackSettings>, String> {
    match read {
        Ok(r) => Ok(Some(stack_settings(&r.config))),
        Err(e) if transient(&e) => Err(e.message),
        Err(_) => Ok(None),
    }
}

/// A wait between tries of a busy store; the clock the waits are taken from.
pub type Sleep = Arc<dyn Fn(Duration) -> BoxFut<'static, ()> + Send + Sync>;

/// Tries of a busy store before the read gives up and reports it, and the wait after try `n`, `n` times this (compose.ts).
pub const BUSY_TRIES: u32 = 4;
pub const BUSY_WAIT_MS: u64 = 100;

/// The settings of one read of the store, tried again while the store is busy or locked, with a wait of 100 ms times the number of
/// the try between tries; after the fourth busy answer the failure is answered (CTRL-STACK-035).
// @spec DSRV-STK-003, DSRV-STK-008
pub async fn read_settings(read: Read, sleep: &Sleep) -> Result<Option<StackSettings>, String> {
    let mut tries: u32 = 1;
    loop {
        let r = read.clone();
        let got = tokio::task::spawn_blocking(move || r())
            .await
            .map_err(|e| format!("the settings store call did not finish: {e}"))?;
        match got {
            Err(e) if transient(&e) && tries < BUSY_TRIES => {
                sleep(Duration::from_millis(BUSY_WAIT_MS * u64::from(tries))).await;
                tries += 1;
            }
            other => return settings_from(other),
        }
    }
}

/// The controller's `stack` settings reader over the settings store the server holds open.
pub struct StoreStackReader {
    store: Arc<Mutex<Store>>,
    sleep: Sleep,
}

impl StoreStackReader {
    /// A reader that waits between tries of a busy store on the tokio clock.
    pub fn new(store: Arc<Mutex<Store>>) -> StoreStackReader {
        let sleep: Sleep = Arc::new(|d| Box::pin(tokio::time::sleep(d)));
        StoreStackReader { store, sleep }
    }
}

impl StackReader for StoreStackReader {
    // @spec DSRV-STK-003
    async fn read(&self) -> Result<Option<StackSettings>, String> {
        let store = self.store.clone();
        let read: Read =
            Arc::new(move || store.lock().unwrap_or_else(|e| e.into_inner()).stack_read());
        read_settings(read, &self.sleep).await
    }
}

// ------------------------------------------------------------------------------------------------------------ building the stack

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

/// The stack actions need the delivery of credentials, which a later slice brings; until then a start refuses.
struct Unprovisioned;

impl Provisioner for Unprovisioned {
    fn before(&self) -> BoxFuture<'_, Result<Prepared, String>> {
        Box::pin(async { Err("the stack actions are not available yet".to_string()) })
    }
}

fn build_ops<E>(exec: E, ctx: &StackContext) -> Arc<dyn StackOps>
where
    E: Exec + Clone + Send + Sync + 'static,
{
    controller_ops(StackController::new(StackControllerOptions {
        runtime: ComposeRuntimeOptions {
            compose: ComposeBuilderOptions {
                exec,
                cwd: ctx.root.clone(),
                env: ctx.env.clone(),
                on_path: None,
                observe: StoreStackReader::new(ctx.store.clone()),
                gpu: None,
            },
            manifest: None,
            provision: Arc::new(Unprovisioned),
            warn: None,
        },
        on_phase: None,
        on_output: None,
        clock: None,
    }))
}

impl StackConfig {
    /// The real Docker CLI, run as a process: the one constructor that does (DSRV-STK-002). Only the binary calls it.
    pub fn process() -> StackConfig {
        StackConfig {
            env: None,
            probe: None,
            make: Box::new(|ctx| {
                let test_run = std::env::var_os("COHOST_TEST_ENV").is_some_and(|v| !v.is_empty());
                let exe = std::env::current_exe()
                    .map_err(|e| format!("the running program cannot be told: {e}"))?;
                process_ops(ctx, test_run, &std::env::temp_dir(), &exe)
            }),
        }
    }

    /// The real controller over an executor of the caller's (a test's scripted one).
    pub fn with_exec<E>(exec: E) -> StackConfig
    where
        E: Exec + Clone + Send + Sync + 'static,
    {
        StackConfig {
            env: None,
            probe: None,
            make: Box::new(move |ctx| Ok(build_ops(exec, ctx))),
        }
    }
}

/// The real executor's stack. It is refused when `exe`, the running program, is a Rust test harness, whatever the environment says, and
/// in a test run (`COHOST_TEST_ENV` set) unless `refuse_outside_temp` accepts the `PATH` the programs would run with; building it
/// starts no process.
// @spec DSRV-STK-002, DSRV-STK-006, DSRV-STK-007
pub fn process_ops(
    ctx: &StackContext,
    test_run: bool,
    temp: &Path,
    exe: &Path,
) -> Result<Arc<dyn StackOps>, String> {
    if is_test_harness(exe) {
        return Err(format!(
            "the running program {} is a Rust test harness, which never gets the real Docker executor",
            exe.display()
        ));
    }
    refuse_outside_temp(ctx.env.get("PATH").map(String::as_str), temp, test_run)
        .map_err(|why| format!("COHOST_TEST_ENV is set: {why}"))?;
    Ok(build_ops(ProcessExec::default(), ctx))
}

/// Whether `exe` is a Rust test harness binary: `<profile directory>/deps/<name>-<hash>`, where the real binary is
/// `<profile directory>/cohost-dashboard`.
// @spec DSRV-STK-006
pub fn is_test_harness(exe: &Path) -> bool {
    let Some(deps) = exe
        .parent()
        .filter(|d| d.file_name().is_some_and(|n| n == "deps"))
    else {
        return false;
    };
    deps.parent().and_then(Path::file_name).is_some()
}

/// The programs a test run must not reach by name outside the temporary directory.
const GUARDED: [&str; 4] = ["docker", "docker.exe", "nvidia-smi", "nvidia-smi.exe"];

/// In a test run, `Err` with the reason unless nothing a program search over `path` (the `PATH` the stack's programs would run with)
/// can reach is outside the system temporary directory `temp`: `temp` resolves and is not the root, `path` is set and not empty, and
/// every entry is an absolute path that resolves, links followed, to a directory under `temp`, in which any `docker`, `docker.exe`,
/// `nvidia-smi` or `nvidia-smi.exe` also resolves under `temp`. The executable bit and the lookup order do not matter: with every
/// entry under `temp`, no program can come from anywhere else. Outside a test run nothing is judged.
// @spec DSRV-STK-002, DSRV-STK-005
pub fn refuse_outside_temp(path: Option<&str>, temp: &Path, test_run: bool) -> Result<(), String> {
    if !test_run {
        return Ok(());
    }
    let temp = std::fs::canonicalize(temp).map_err(|e| {
        format!(
            "the temporary directory {} cannot be resolved: {e}",
            temp.display()
        )
    })?;
    if !temp
        .components()
        .any(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return Err(format!(
            "the temporary directory {} is the root of the file system, so nothing can be shown to be inside it",
            temp.display()
        ));
    }
    let path = path.filter(|p| !p.is_empty()).ok_or_else(|| {
        "PATH is not set or is empty: a program would be found by the system's default search"
            .to_string()
    })?;
    for entry in path.split(':') {
        if entry.is_empty() {
            return Err(format!(
                "PATH has an empty entry (the current directory): {path:?}"
            ));
        }
        let dir = Path::new(entry);
        if !dir.is_absolute() {
            return Err(format!("PATH entry {entry:?} is not an absolute path"));
        }
        let real = std::fs::canonicalize(dir)
            .map_err(|e| format!("PATH entry {entry:?} cannot be resolved: {e}"))?;
        if !real.is_dir() {
            return Err(format!("PATH entry {entry:?} is not a directory"));
        }
        if !real.starts_with(&temp) {
            return Err(format!(
                "PATH entry {entry:?} resolves to {}, outside the temporary directory {}: a test run starts no program from anywhere else",
                real.display(),
                temp.display()
            ));
        }
        for name in GUARDED {
            let file = dir.join(name);
            if std::fs::symlink_metadata(&file).is_err() {
                continue;
            }
            let real = std::fs::canonicalize(&file)
                .map_err(|e| format!("{name} in PATH entry {entry:?} cannot be resolved: {e}"))?;
            if !real.starts_with(&temp) {
                return Err(format!(
                    "{name} in PATH entry {entry:?} resolves to {}, outside the temporary directory {}",
                    real.display(),
                    temp.display()
                ));
            }
        }
    }
    Ok(())
}

/// The environment of a process from its variables as Node's `process.env` presents them: a name or value that is not UTF-8 has its
/// invalid bytes replaced by U+FFFD, and no variable makes this fail.
// @spec DSRV-STK-009
pub fn lossy_env(
    vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> BTreeMap<String, String> {
    vars.into_iter()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

// ------------------------------------------------------------------------------------------------------------ the service

pub struct StackServiceOptions {
    /// The feed's bus reachability (DASH-SRV-FEED-009).
    pub bus: Arc<dyn Fn() -> BusReach + Send + Sync>,
    /// The control plane's lifecycle lock, shared with cohostctl (DASH-HOST-STACK-009); none means no cross-process lock.
    pub lock: Option<Arc<LifecycleLock>>,
    /// This process's pid, named as the holder in an in-process busy refusal.
    pub pid: Option<u32>,
    /// The optional services' derivation, read at each `rederive`.
    pub derive: Option<Derive>,
    /// The time between probes.
    pub probe: Duration,
}

pub type Subscription = u64;
type Listener = Arc<dyn Fn(&Value) + Send + Sync>;

#[derive(Default)]
struct State {
    ops: Option<Arc<dyn StackOps>>,
    status: Option<StackStatus>,
    derived: Option<Vec<ServiceDerivation>>,
    slot: Option<String>,
    foreign: Option<String>,
    /// The last restart count of each container, by container id, for the containers of the latest status (DASH-HOST-STACK-016).
    counts: HashMap<String, u64>,
    probing: bool,
    last_key: String,
    listeners: Vec<(Subscription, Listener)>,
    next_id: Subscription,
    timer: Option<JoinHandle<()>>,
}

/// The dashboard's stack state: the latest Compose status probe, the one action slot and the listeners told of each change.
// @spec DASH-HOST-STACK-001, DASH-HOST-STACK-003, DASH-HOST-STACK-007, DASH-HOST-STACK-009
pub struct StackService {
    o: StackServiceOptions,
    state: Mutex<State>,
}

/// Ends the probe loop of its service when dropped.
pub struct LoopGuard(Arc<StackService>);

impl Drop for LoopGuard {
    fn drop(&mut self) {
        self.0.abort_loop();
    }
}

impl Drop for StackService {
    fn drop(&mut self) {
        if let Some(t) = self
            .state
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .timer
            .take()
        {
            t.abort();
        }
    }
}

/// Why a claim of the action slot failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Another action holds the slot or the lifecycle lock; `busy_detail` names the holder.
    Busy,
    /// The lifecycle lock could not be taken at all (its directory or file cannot be used).
    Failed(String),
}

/// The slot an action holds; dropping it frees the slot and the lifecycle lock.
pub struct SlotGuard {
    svc: Arc<StackService>,
    kind: String,
    held: Option<LockGuard>,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        let mut st = self.svc.lock();
        if st.slot.as_deref() == Some(self.kind.as_str()) {
            st.slot = None;
            drop(st);
            if let Some(g) = self.held.take() {
                g.release();
            }
        }
    }
}

fn sorted(status: &StackStatus) -> Vec<&ContainerStatus> {
    let mut v: Vec<&ContainerStatus> = status.services.iter().collect();
    v.sort_by(|a, b| a.service.encode_utf16().cmp(b.service.encode_utf16()));
    v
}

fn container_json(c: &ContainerStatus) -> Value {
    let mut m = Map::new();
    m.insert("service".into(), c.service.clone().into());
    m.insert("status".into(), c.status.clone().into());
    if let Some(h) = c.health.as_ref().filter(|h| !h.is_empty()) {
        m.insert("health".into(), h.clone().into());
    }
    if let Some(n) = c.restart_count {
        m.insert("restartCount".into(), n.into());
    }
    if let Some(o) = &c.overrides {
        m.insert("overrides".into(), json!(o));
    }
    let one_shot = ONE_SHOTS.contains(&c.service.as_str());
    if one_shot {
        m.insert("oneShot".into(), true.into());
        if let Some(code) = c.exit_code {
            m.insert("exitCode".into(), code.into());
        }
    }
    Value::Object(m)
}

impl StackService {
    pub fn new(o: StackServiceOptions) -> Arc<StackService> {
        Arc::new(StackService {
            o,
            state: Mutex::new(State::default()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn attach(&self, ops: Arc<dyn StackOps>) {
        self.lock().ops = Some(ops);
    }

    fn build(&self, bus: BusReach) -> Value {
        let st = self.lock();
        let mut m = Map::new();
        match &st.status {
            Some(s) => {
                m.insert("state".into(), stack_state(s, None).as_str().into());
                let mut d = Map::new();
                d.insert("ok".into(), s.docker.ok.into());
                if let Some(detail) = &s.docker.detail {
                    d.insert("detail".into(), detail.clone().into());
                }
                m.insert("docker".into(), Value::Object(d));
            }
            None => {
                m.insert("state".into(), "docker-unavailable".into());
                m.insert("docker".into(), json!({"ok": false, "detail": NOT_PROBED}));
            }
        }
        m.insert("bus".into(), bus.as_str().into());
        m.insert("action".into(), Value::Null);
        m.insert("last".into(), Value::Null);
        let services: Vec<Value> = st
            .status
            .as_ref()
            .map(|s| sorted(s).into_iter().map(container_json).collect())
            .unwrap_or_default();
        m.insert("services".into(), Value::Array(services));
        if let Some(derived) = &st.derived {
            let list = derived.iter().map(|d| match &d.reason {
                Some(r) => json!({"service": d.service, "on": d.on, "reason": r}),
                None => json!({"service": d.service, "on": d.on}),
            });
            m.insert("derived".into(), Value::Array(list.collect()));
        }
        Value::Object(m)
    }

    /// The snapshot `GET /stack` answers and the feed sends.
    // @spec DASH-HOST-STACK-001, DASH-HOST-STACK-010
    pub fn snapshot_now(&self) -> Value {
        self.build((self.o.bus)())
    }

    /// Recomputes the snapshot and tells the listeners when it differs from the last one told, after releasing the service's lock.
    // @spec DASH-SRV-FEED-008, DSRV-STK-004
    pub fn refresh(&self) {
        let bus = (self.o.bus)();
        let snap = self.build(bus);
        let key = snap.to_string();
        let listeners: Vec<Listener> = {
            let mut st = self.lock();
            if st.last_key == key {
                return;
            }
            st.last_key = key;
            st.listeners.iter().map(|(_, l)| l.clone()).collect()
        };
        for l in listeners {
            l(&snap);
        }
    }

    // @spec DASH-SRV-FEED-008
    pub fn on_change(&self, cb: Listener) -> Subscription {
        let mut st = self.lock();
        st.next_id += 1;
        let id = st.next_id;
        st.listeners.push((id, cb));
        id
    }

    pub fn off_change(&self, id: Subscription) {
        self.lock().listeners.retain(|(i, _)| *i != id);
    }

    /// Reads the derivation again and tells the listeners when the snapshot changed: after each status probe and each committed save,
    /// never by `GET /stack` (DASH-HOST-STACK-018).
    // @spec DASH-HOST-STACK-018, DSRV-RTE-075
    pub async fn rederive(&self) {
        let Some(derive) = &self.o.derive else { return };
        let derived = derive().await;
        self.lock().derived = derived;
        self.refresh();
    }

    /// Takes a status as current, keeping each container's restart count across reads that lack one (DASH-HOST-STACK-016).
    // @spec DASH-HOST-STACK-016
    pub async fn observe(&self, s: StackStatus) {
        {
            let mut st = self.lock();
            if !s.docker.ok {
                // A failed read lists no containers: it says nothing about the counts, so they are kept.
                st.status = Some(s);
            } else {
                // Rebuilt from each status, so a container that is gone leaves no count behind.
                let mut next = HashMap::new();
                let services = s
                    .services
                    .into_iter()
                    .map(|c| {
                        let Some(id) = c.id.clone() else { return c };
                        let prior = st.counts.get(&id).copied();
                        let count = match c.restart_count {
                            None => prior,
                            Some(n) => Some(n.max(prior.unwrap_or(0))),
                        };
                        let Some(count) = count else { return c };
                        next.insert(id, count);
                        ContainerStatus {
                            restart_count: Some(count),
                            ..c
                        }
                    })
                    .collect();
                st.counts = next;
                st.status = Some(StackStatus {
                    docker: s.docker,
                    services,
                });
            }
        }
        self.rederive().await;
        self.refresh();
    }

    /// One status probe; skipped while another is in flight.
    // @spec DASH-HOST-STACK-007
    pub async fn probe(&self) {
        struct Done<'a>(&'a StackService);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.lock().probing = false;
            }
        }
        let ops = {
            let mut st = self.lock();
            let Some(ops) = st.ops.clone() else { return };
            if st.probing {
                return;
            }
            st.probing = true;
            ops
        };
        let _done = Done(self);
        let status = ops.status_with_restarts().await;
        self.observe(status).await;
    }

    /// Probes now and then every `probe` (at least 1 ms, as `setInterval` takes it) until `stop()`, the service's drop or its guard's.
    /// The loop holds the service only while it probes. A tick that falls while a probe is in flight starts nothing.
    // @spec DASH-HOST-STACK-007, DSRV-STK-010
    pub fn start(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        let every = self.o.probe.max(Duration::from_millis(1)).as_nanos();
        let task = tokio::spawn(async move {
            // The grid of `every` from the start: the next probe is at the first grid time after the one that ended.
            let begun = tokio::time::Instant::now();
            loop {
                let Some(svc) = me.upgrade() else { break };
                svc.probe().await;
                drop(svc);
                let n = (tokio::time::Instant::now() - begun).as_nanos() / every + 1;
                tokio::time::sleep_until(begun + Duration::from_nanos((every * n) as u64)).await;
            }
        });
        if let Some(old) = self.lock().timer.replace(task) {
            old.abort();
        }
    }

    /// Ends the probe loop and returns once its task has ended.
    // @spec DSRV-STK-011
    pub async fn stop(&self) {
        let task = self.lock().timer.take();
        if let Some(t) = task {
            t.abort();
            let _ = t.await;
        }
    }

    fn abort_loop(&self) {
        if let Some(t) = self.lock().timer.take() {
            t.abort();
        }
    }

    /// A guard that ends the probe loop when it is dropped.
    // @spec DSRV-STK-011
    pub fn guard(self: &Arc<Self>) -> LoopGuard {
        LoopGuard(self.clone())
    }

    /// Claims the one action slot for a per-service lifecycle request; dropping the guard frees it. `None` when busy.
    // @spec DASH-HOST-STACK-003, DASH-HOST-STACK-009, DSRV-STK-012
    pub fn try_acquire(self: &Arc<Self>, kind: &str) -> Result<SlotGuard, Refusal> {
        let mut st = self.lock();
        if st.slot.is_some() {
            return Err(Refusal::Busy);
        }
        st.foreign = None;
        let held = match self.o.lock.as_ref().map(|l| l.try_acquire(kind)) {
            None => None,
            Some(Ok(Acquire::Acquired(g))) => Some(g),
            Some(Ok(Acquire::Busy { detail, .. })) => {
                st.foreign = Some(detail);
                return Err(Refusal::Busy);
            }
            Some(Err(detail)) => return Err(Refusal::Failed(detail)),
        };
        st.slot = Some(kind.to_string());
        Ok(SlotGuard {
            svc: self.clone(),
            kind: kind.to_string(),
            held,
        })
    }

    /// What holds the slot now, if anything.
    pub fn busy_kind(&self) -> Option<String> {
        self.lock().slot.clone()
    }

    /// The `detail` of a refused claim: the in-process holder, else the other process holding the lock (CTRL-LOCK-002).
    pub fn busy_detail(&self) -> String {
        let st = self.lock();
        match &st.slot {
            Some(k) => format!(
                "busy: {k} held by dashboard (pid {})",
                self.o.pid.unwrap_or_else(std::process::id)
            ),
            None => st.foreign.clone().unwrap_or_else(|| "busy".into()),
        }
    }

    /// The isolation overrides the running units that declare `section` were started with, from the latest status: override name to
    /// unit ids, in manifest order (MOD-CFG-018).
    // @spec DSRV-RTE-076, DSRV-STK-013
    pub fn running_overrides(&self, section: &str) -> Map<String, Value> {
        let st = self.lock();
        let mut out: Map<String, Value> = Map::new();
        let Some(status) = st.status.as_ref().filter(|s| s.docker.ok) else {
            return out;
        };
        for unit in service_manifest()
            .iter()
            .filter(|u| u.config.contains(&section))
        {
            // The last of the containers of one service name, as the Node server's `Map` keeps it.
            let started = sorted(status)
                .into_iter()
                .rev()
                .find(|c| c.service == unit.id && c.status == "running" && c.overrides.is_some());
            for name in started
                .and_then(|c| c.overrides.as_ref())
                .into_iter()
                .flat_map(|o| o.keys())
            {
                let ids = out.entry(name.clone()).or_insert_with(|| json!([]));
                ids.as_array_mut().expect("an array").push(unit.id.into());
            }
        }
        out
    }
}

impl StackSource for StackService {
    fn snapshot(&self, bus: BusReach) -> Value {
        self.build(bus)
    }

    fn progress(&self) -> Option<Value> {
        None
    }

    fn log_snapshot(&self) -> Option<StackLogBody> {
        None
    }

    // @spec DSRV-FEED-005
    fn running_units(&self) -> Vec<String> {
        let st = self.lock();
        match st.status.as_ref().filter(|s| s.docker.ok) {
            Some(s) => sorted(s)
                .into_iter()
                .filter(|c| c.status == "running")
                .map(|c| c.service.clone())
                .collect(),
            None => Vec::new(),
        }
    }

    // @spec DASH-SRV-FEED-010
    fn decorate(&self, services: Vec<ServiceHealth>) -> Vec<ServiceHealth> {
        let status = {
            let st = self.lock();
            match &st.status {
                Some(s) if s.docker.ok => StackStatus {
                    docker: s.docker.clone(),
                    services: sorted(s).into_iter().cloned().collect(),
                },
                _ => return services,
            }
        };
        with_container_restarts(services, &status)
    }
}
