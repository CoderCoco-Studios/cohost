//! The stack service: the state side of the Node server's `stack.ts` (dashboard-server design, "The stack service"). The probe of
//! the Compose status, the restart counts kept across reads, the derivation of the optional services, the one action slot with the
//! lifecycle lock, and the listeners the feed hears the changes through.
use crate::bus::{BoxFut, BusPort};
use crate::events::Json;
use crate::feed::{BusReach, StackLogBody, StackSource};
use crate::locations::{Surroundings, armed, canonical_temp, test_run_of};
use crate::publish::{now_ms, publish};
use crate::stack_record::{Ended, FRAME_MS, PROGRESS_MS, Record, WAITING_LINE, is_recorded};
use cohost_control::build_events::BuildEvent;
use cohost_control::build_progress::{BuildProgress, container_service};
use cohost_control::compose::{
    ComposeBuilder, ComposeBuilderOptions, ServiceDerivation, StackReader, StackSettings,
    derive_optional_services, stack_settings,
};
use cohost_control::controller::{
    ActionOptions, Audit, ControlResult, ControllerOptions, GroupResetter, LifecycleAction,
    LifecycleRecord, RuntimeResult, ServiceController,
};
use cohost_control::exec::{Exec, ExecError, ExecOptions, ExecOutput};
use cohost_control::health::{ServiceHealth, with_container_restarts};
use cohost_control::lock::{Acquire, LifecycleLock, LockError, LockGuard, LockStep};
use cohost_control::manifest::service_manifest;
use cohost_control::process::ProcessExec;
use cohost_control::provision::{
    BoxFuture, ComposeProvisioner, DockerRun, DockerRunOpts, ProvisionerOptions, Redelivered,
};
use cohost_control::runtime::{ComposeRuntime, ComposeRuntimeOptions};
use cohost_control::stack::{
    ContainerStatus, ONE_SHOTS, RestartOutcome, RunningAction, StackActionKind, StackController,
    StackControllerOptions, StackResult, StackState, StackStatus, StatusHooks, is_ready,
    stack_state, stack_versions,
};
use cohost_control::store_source::StoreSource;
use cohost_store::error::StoreError;
use cohost_store::store::{StackRead, Store};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;
use tokio::task::JoinHandle;

pub const PROBE_MS: u64 = 5000;
pub const NOT_PROBED: &str = "stack status has not been probed yet";

/// The slice of the stack controller the service drives: the status reads, the seven stack actions and the service controller's
/// lifecycle verbs (the Node server's `StackOps`, with the restart-all's service controller and the lifecycle's inside it).
pub trait StackOps: Send + Sync {
    fn status(&self) -> BoxFut<'_, StackStatus>;
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus>;
    fn launch(&self) -> BoxFut<'_, StackResult>;
    fn rebuild(&self) -> BoxFut<'_, StackResult>;
    fn stop_all(&self) -> BoxFut<'_, StackResult>;
    /// Restarts every running application unit through the service controller.
    fn restart_all(&self) -> BoxFut<'_, StackResult>;
    fn consolidate(&self) -> BoxFut<'_, RuntimeResult>;
    /// The memory re-embedding one-shot (DSRV-STK-039).
    fn reembed(&self) -> BoxFut<'_, RuntimeResult>;
    /// The reflection pass one-shot (DSRV-STK-039).
    fn reflect(&self) -> BoxFut<'_, RuntimeResult>;
    /// Delivers credentials to the running units that wait for them or were started since their last delivery (STORE-DLV-005); the
    /// scripted operations of a test deliver nothing unless they say otherwise.
    fn redeliver(
        &self,
        _waiting: BTreeSet<String>,
        _ready: BTreeSet<String>,
    ) -> BoxFut<'_, Redelivered> {
        Box::pin(async { Redelivered::default() })
    }
    /// One lifecycle request of `POST /services/:id/(start|stop|restart)`, through the service controller.
    fn lifecycle(
        &self,
        action: LifecycleAction,
        id: &str,
        opts: ActionOptions,
    ) -> BoxFut<'_, ControlResult>;
}

/// The server's one bus port as the service controller's consumer-group reset and audit sink (DSRV-STK-018), through a cell the server
/// fills once the bus exists.
pub type BusCell = Arc<OnceLock<Arc<dyn BusPort>>>;

/// The stack service as the controller's hooks reach it, through a cell the server fills once the service exists.
pub type ServiceCell = Arc<OnceLock<Weak<StackService>>>;

#[derive(Clone)]
struct Bridge(BusCell);

impl GroupResetter for Bridge {
    async fn reset_group(&self, group: &str) -> Result<(), String> {
        let bus = self.0.get().ok_or("the bus is not up yet")?;
        bus.reset_group(group).await.map_err(|e| e.message)
    }
}

impl Audit for Bridge {
    /// Appends the `service.lifecycle` record; its members are in the schema's order and an absent detail is left out (BUS-EVT-008). A
    /// failure is logged as the Node server logs it, `could not publish service.lifecycle` with the error and the record, and returned
    /// for the controller to drop (DASH-SRV-SVC-004).
    // @spec DSRV-STK-018, DASH-SRV-SVC-004
    async fn record(&self, rec: &LifecycleRecord) -> Result<(), String> {
        let mut data = Map::new();
        data.insert("service".into(), rec.service.clone().into());
        data.insert("action".into(), rec.action.as_str().into());
        data.insert("by".into(), rec.by.clone().into());
        data.insert("ok".into(), rec.ok.into());
        if let Some(d) = &rec.detail {
            data.insert("detail".into(), d.clone().into());
        }
        let data = Value::Object(data).to_string();
        let sent = self.append(&data).await;
        if let Err(err) = &sent {
            tracing::warn!(err = %err, rec = %data, "could not publish service.lifecycle");
        }
        sent
    }
}

impl Bridge {
    async fn append(&self, data: &str) -> Result<(), String> {
        let bus = self.0.get().ok_or("the bus is not up yet")?;
        let payload = Json::parse(data).ok_or("the record is not JSON")?;
        publish(bus.as_ref(), "service.lifecycle", payload, now_ms())
            .await
            .map(|_| ())
            .map_err(|e| e.text())
    }
}

/// The hooks the controller's status reads go through: one queue for every read, and the plain status reads are the service's current
/// status (DSRV-STK-020).
struct Hooks(ServiceCell);

impl StatusHooks for Hooks {
    // @spec DSRV-STK-020
    fn observed<'a>(&'a self, read: BoxFuture<'a, StackStatus>) -> BoxFuture<'a, StackStatus> {
        Box::pin(async move {
            let Some(svc) = self.0.get().and_then(Weak::upgrade) else {
                return read.await;
            };
            svc.observed(read).await
        })
    }

    // @spec DSRV-STK-020
    fn exclusive<'a>(&'a self, read: BoxFuture<'a, StackStatus>) -> BoxFuture<'a, StackStatus> {
        Box::pin(async move {
            let Some(svc) = self.0.get().and_then(Weak::upgrade) else {
                return read.await;
            };
            svc.exclusive(read).await
        })
    }
}

type Service<E, S> = ServiceController<ComposeRuntime<E, S>, Bridge, Bridge>;

struct Controller<E, S> {
    stack: StackController<E, S>,
    service: Service<E, S>,
    redeliver: RedeliverFn,
}

/// The delivery of credentials to the units waiting for them (STORE-DLV-005) over the control crate's provisioner.
type RedeliverFn =
    Arc<dyn Fn(BTreeSet<String>, BTreeSet<String>) -> BoxFut<'static, Redelivered> + Send + Sync>;

impl<E, S> StackOps for Controller<E, S>
where
    E: Exec + Clone + Send + Sync + 'static,
    S: StackReader + Send + Sync + 'static,
{
    fn status(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(self.stack.status())
    }
    // @spec DSRV-STK-035
    fn redeliver(
        &self,
        waiting: BTreeSet<String>,
        ready: BTreeSet<String>,
    ) -> BoxFut<'_, Redelivered> {
        (self.redeliver)(waiting, ready)
    }
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(self.stack.status_with_restarts())
    }
    fn launch(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.stack.launch())
    }
    fn rebuild(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.stack.rebuild())
    }
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.stack.stop_all())
    }
    fn restart_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.stack.restart_all(&self.service))
    }
    fn consolidate(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(self.stack.consolidate())
    }
    // @spec DSRV-STK-039
    fn reembed(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(self.stack.reembed())
    }
    // @spec DSRV-STK-039
    fn reflect(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(self.stack.reflect())
    }
    fn lifecycle(
        &self,
        action: LifecycleAction,
        id: &str,
        opts: ActionOptions,
    ) -> BoxFut<'_, ControlResult> {
        let id = id.to_string();
        Box::pin(async move {
            match action {
                LifecycleAction::Start => self.service.start(&id, opts).await,
                LifecycleAction::Stop => self.service.stop(&id).await,
                LifecycleAction::Restart => self.service.restart(&id, opts).await,
            }
        })
    }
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

/// What the stack service runs after a reflect that ended `ok`: the start's own outbox function (`start::apply_outbox`) on the store the
/// server holds open, with the personality projections rewritten under its data directory, and after an applied block the `reload_personality`
/// control event, as `PUT /personality` sends it. A failed publish is a warning. A store that cannot be read or written is a warning
/// too, and reads as an outbox kept: the block was not applied and the dashboard's next start tries it again.
// @spec DSRV-STK-040, DASH-HOST-STACK-028, STORE-OUT-002
pub fn outbox_after_reflect(
    store: Arc<Mutex<Store>>,
    bus: BusCell,
    log: tracing::Dispatch,
) -> AfterReflect {
    use cohost_store::outbox::OutboxResult;
    use tracing::instrument::WithSubscriber;
    Arc::new(move || {
        let (store, bus, log) = (store.clone(), bus.clone(), log.clone());
        Box::pin(async move {
            let l = log.clone();
            let applied = tokio::task::spawn_blocking(move || {
                tracing::dispatcher::with_default(&l, || {
                    let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
                    crate::start::apply_outbox(&mut store)
                })
            })
            .await;
            let failed = |err: &str| {
                tracing::dispatcher::with_default(&log, || {
                    tracing::warn!(err = %err, "the reflection pass's personality block could not be applied");
                });
                Personality::Kept
            };
            match applied {
                Ok(Ok(OutboxResult::None)) => Personality::None,
                Ok(Ok(OutboxResult::Kept { .. })) => Personality::Kept,
                Ok(Ok(OutboxResult::Applied { .. })) => {
                    let sent = match bus.get() {
                        None => Err("the bus is not up yet".to_string()),
                        Some(bus) => publish(
                            bus.as_ref(),
                            "control",
                            crate::settings::obj(vec![(
                                "cmd",
                                crate::settings::s("reload_personality"),
                            )]),
                            now_ms(),
                        )
                        .with_subscriber(log.clone())
                        .await
                        .map(|_| ())
                        .map_err(|e| e.text()),
                    };
                    if let Err(err) = sent {
                        tracing::dispatcher::with_default(&log, || {
                            tracing::warn!(err = %err, "could not publish control reload_personality after the reflection pass");
                        });
                    }
                    Personality::Applied
                }
                Ok(Err(e)) => failed(&e.message),
                Err(e) => failed(&e.to_string()),
            }
        })
    })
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
    read: Read,
    sleep: Sleep,
}

impl StoreStackReader {
    /// A reader that waits between tries of a busy store on the tokio clock.
    pub fn new(store: Arc<Mutex<Store>>) -> StoreStackReader {
        Self::over(read_of(store))
    }

    /// A reader over one read of the store that the caller supplies: config recovery mode's, which opens the store afresh for each read
    /// and so answers no settings for a store that cannot be opened (DSRV-STK-003).
    pub fn over(read: Read) -> StoreStackReader {
        let sleep: Sleep = Arc::new(|d| Box::pin(tokio::time::sleep(d)));
        StoreStackReader { read, sleep }
    }
}

/// One read of the stack's settings from the store the server holds open.
pub fn read_of(store: Arc<Mutex<Store>>) -> Read {
    Arc::new(move || store.lock().unwrap_or_else(|e| e.into_inner()).stack_read())
}

impl StackReader for StoreStackReader {
    // @spec DSRV-STK-003
    async fn read(&self) -> Result<Option<StackSettings>, String> {
        read_settings(self.read.clone(), &self.sleep).await
    }
}

// ------------------------------------------------------------------------------------------------------------ building the stack

/// What a stack is built from: the layout of the app's resources (DSRV-LOC-024), whose Compose files' directory Compose runs in, a read of its settings store's `stack` section and the environment the programs would run in, the data
/// directory and key file the control plane opens the store from for the delivery of credentials, the `--advanced` switch, and the
/// cells that hold the bus and the service once they exist.
// @spec DSRV-LOC-024
pub struct StackContext {
    pub layout: crate::locations::Layout,
    pub read: Read,
    pub env: BTreeMap<String, String>,
    pub data_dir: PathBuf,
    pub key_file: Option<PathBuf>,
    pub advanced: bool,
    pub bus: BusCell,
    pub service: ServiceCell,
}

type Make = Box<dyn FnOnce(&StackContext) -> Result<Arc<dyn StackOps>, String> + Send>;

pub struct StackConfig {
    /// The environment the programs run in; the process's when absent.
    pub env: Option<BTreeMap<String, String>>,
    /// The time between probes; 5 s when absent.
    pub probe: Option<Duration>,
    /// The time an action's `startedAt` and `finishedAt` are taken from, in milliseconds since the epoch; the system's when absent.
    pub now: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
    pub(crate) make: Make,
}

/// A `DockerRun` over the Compose builder: a `compose` command as an observe-scope command, any other with the builder's executable
/// (`builderDocker` of the Node control plane).
struct BuilderDocker<E> {
    exec: E,
    builder: ComposeBuilder<E, StoreStackReader>,
}

impl<E: Exec + Clone + Send + Sync + 'static> DockerRun for BuilderDocker<E> {
    async fn run(&self, args: &[String], opts: DockerRunOpts) -> Result<ExecOutput, ExecError> {
        // Every command runs in the runtime copy (control-plane CTRL-STACK-001); a Compose command writes it first, and a plain Docker
        // command, which reads no file there, only needs the folder to exist.
        let cwd = self.builder.runtime_dir().to_path_buf();
        let _ = std::fs::create_dir_all(&cwd);
        let extra = |env: BTreeMap<String, String>| ExecOptions {
            env,
            cwd: cwd.clone(),
            timeout_ms: opts.timeout_ms,
            input: opts.input.clone(),
            ..Default::default()
        };
        if args.first().map(String::as_str) == Some("compose") {
            let cmd = self
                .builder
                .observe(&args[1..])
                .await
                .map_err(ExecError::new)?;
            return self.exec.exec(&cmd.bin, &cmd.args, &extra(cmd.env)).await;
        }
        let d = self.builder.docker().await.map_err(ExecError::new)?;
        self.exec.exec(&d.bin, args, &extra(d.env)).await
    }
}

fn runtime_options<E>(
    exec: &E,
    ctx: &StackContext,
    provision: Arc<dyn cohost_control::provision::Provisioner + Send + Sync>,
) -> ComposeRuntimeOptions<E, StoreStackReader>
where
    E: Exec + Clone + Send + Sync + 'static,
{
    ComposeRuntimeOptions {
        compose: ComposeBuilderOptions {
            exec: exec.clone(),
            files: ctx.layout.compose_files(),
            data_dir: ctx.data_dir.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            env: ctx.env.clone(),
            on_path: None,
            observe: StoreStackReader::over(ctx.read.clone()),
            gpu: None,
        },
        manifest: None,
        provision,
        warn: Some(Arc::new(|m: &str| tracing::warn!("{m}"))),
    }
}

/// The stack over `exec`: the controller whose phases, build output and status reads report to the service, the service controller over
/// a runtime of its own, and the control crate's provisioner (the projections and the delivery of credentials, over the settings store
/// of the data directory) shared by both (DSRV-STK-019).
// @spec DSRV-STK-018, DSRV-STK-019
fn build_ops<E>(exec: E, ctx: &StackContext) -> Arc<dyn StackOps>
where
    E: Exec + Clone + Send + Sync + 'static,
{
    let (dir, key) = (ctx.data_dir.clone(), ctx.key_file.clone());
    let make: cohost_control::store_source::MakeOptions = Arc::new(move || {
        let mut o = cohost_store::store::StoreOptions::new(&dir);
        o.key_file = key.clone();
        o
    });
    let docker = BuilderDocker {
        exec: exec.clone(),
        builder: ComposeBuilder::new(ComposeBuilderOptions {
            exec: exec.clone(),
            files: ctx.layout.compose_files(),
            data_dir: ctx.data_dir.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            env: ctx.env.clone(),
            on_path: None,
            observe: StoreStackReader::over(ctx.read.clone()),
            gpu: None,
        }),
    };
    let provision = Arc::new(ComposeProvisioner::new(ProvisionerOptions {
        data_dir: ctx.data_dir.clone(),
        docker,
        env: ctx.env.clone(),
        source: StoreSource::new(ctx.data_dir.clone(), make),
        manifest: None,
    }));
    let redelivery = provision.clone();
    let (phases, outputs) = (ctx.service.clone(), ctx.service.clone());
    let stack = StackController::new(StackControllerOptions {
        runtime: runtime_options(&exec, ctx, provision.clone()),
        on_phase: Some(Arc::new(move |kind, phase| {
            if let Some(svc) = phases.get().and_then(Weak::upgrade) {
                svc.on_phase(kind, phase);
            }
        })),
        on_output: Some(Arc::new(move |kind, event| {
            if let Some(svc) = outputs.get().and_then(Weak::upgrade) {
                svc.build_output(kind, event);
            }
        })),
        clock: None,
    })
    .with_status_hooks(Arc::new(Hooks(ctx.service.clone())));
    let bridge = Bridge(ctx.bus.clone());
    let service = ServiceController::new(ControllerOptions {
        runtime: ComposeRuntime::new(runtime_options(&exec, ctx, provision)),
        groups: bridge.clone(),
        audit: Some(bridge),
        by: "dashboard".into(),
        advanced: ctx.advanced,
        manifest: None,
    });
    // As Node's `storeRedeliver` does, find Docker first: a missing one is one failure with the builder's reason, not the
    // provisioner's listing failure.
    let checker = Arc::new(ComposeBuilder::new(ComposeBuilderOptions {
        exec: exec.clone(),
        files: ctx.layout.compose_files(),
        data_dir: ctx.data_dir.clone(),
        version: env!("CARGO_PKG_VERSION").into(),
        env: ctx.env.clone(),
        on_path: None,
        observe: StoreStackReader::over(ctx.read.clone()),
        gpu: None,
    }));
    let redeliver: RedeliverFn = Arc::new(move |waiting, ready| {
        let (checker, provision) = (checker.clone(), redelivery.clone());
        Box::pin(async move {
            if let Err(reason) = checker.docker().await {
                return Redelivered {
                    delivered: vec![],
                    failures: vec![reason],
                };
            }
            provision.redeliver(&waiting, &ready).await
        })
    });
    Arc::new(Controller {
        stack,
        service,
        redeliver,
    })
}

impl StackConfig {
    /// The real Docker CLI, run as a process: the one constructor that does (DSRV-STK-002). Only the binary calls it, and building the
    /// executor is refused in every process that `main` of the binary did not arm (DSRV-STK-006).
    pub fn process() -> StackConfig {
        StackConfig {
            env: None,
            probe: None,
            now: None,
            make: Box::new(|ctx| {
                let test_run = test_run_of(
                    armed(),
                    std::env::var_os("COHOST_TEST_ENV"),
                    &std::env::current_exe().unwrap_or_default(),
                );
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
            now: None,
            make: Box::new(move |ctx| Ok(build_ops(exec, ctx))),
        }
    }

    /// A stack whose operations are the caller's (a test's scripted ones): nothing is built over an executor.
    pub fn with_ops(ops: Arc<dyn StackOps>) -> StackConfig {
        StackConfig {
            env: None,
            probe: None,
            now: None,
            make: Box::new(move |_| Ok(ops)),
        }
    }
}

/// Whether the real executor may be built: `Ok` only in a process that `main` of the binary armed, and, in a test run, only when the
/// program is no Rust test harness binary and the `PATH` the programs would run with (`path`) lies under a temporary directory that
/// vouches for it (`refuse_outside_temp`). A pure function of its inputs: nothing is read but the paths it is given.
// @spec DSRV-STK-002, DSRV-STK-006, DSRV-STK-007
pub fn stack_refusal(
    armed: bool,
    test_run: bool,
    exe: &Path,
    path: Option<&str>,
    temp: &Path,
    around: &Surroundings,
) -> Result<(), String> {
    if !armed {
        return Err(
            "the process is not armed, so it never gets the real Docker executor: only the binary's main arms it".into(),
        );
    }
    if is_test_harness(exe) {
        return Err(format!(
            "the running program {} is a Rust test harness, which never gets the real Docker executor",
            exe.display()
        ));
    }
    refuse_outside_temp(path, temp, test_run, around)
        .map_err(|why| format!("COHOST_TEST_ENV is set: {why}"))
}

/// The real executor's stack, built (not run) when `stack_refusal` accepts. Not public: a test reaches the decision through
/// `stack_refusal`, never the executor.
// @spec DSRV-STK-002, DSRV-STK-006, DSRV-STK-007
pub(crate) fn process_ops(
    ctx: &StackContext,
    test_run: bool,
    temp: &Path,
    exe: &Path,
) -> Result<Arc<dyn StackOps>, String> {
    stack_refusal(
        armed(),
        test_run,
        exe,
        ctx.env.get("PATH").map(String::as_str),
        temp,
        &Surroundings::of_process(),
    )?;
    Ok(build_ops(ProcessExec::default(), ctx))
}

/// Whether `exe` is a Rust test harness binary: `<profile directory>/deps/<name>-<hash>`, or any file whose name ends in the 16 hex digits
/// of cargo's metadata hash (`<name>-<hash>`, as under a split build directory such as `build/<package>/<hash>/out/`), where the real binary
/// is `<profile directory>/cohost-dashboard`.
// @spec DSRV-STK-006
pub fn is_test_harness(exe: &Path) -> bool {
    let hashed = exe
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.rsplit_once('-'))
        .is_some_and(|(_, h)| {
            h.len() == 16
                && h.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        });
    let in_deps = exe
        .parent()
        .filter(|d| d.file_name().is_some_and(|n| n == "deps"))
        .and_then(|deps| deps.parent())
        .and_then(Path::file_name)
        .is_some();
    hashed || in_deps
}

/// The programs a test run must not reach by name outside the temporary directory: the Docker CLI, the GPU probe and the two browser openers the app can start.
const GUARDED: [&str; 6] = [
    "docker",
    "docker.exe",
    "nvidia-smi",
    "nvidia-smi.exe",
    "wslview",
    "xdg-open",
];

/// In a test run, `Err` with the reason unless nothing a program search over `path` (the `PATH` the stack's programs would run with)
/// can reach is outside the system temporary directory `temp`: `temp` resolves and is not the root, `path` is set and not empty, and
/// every entry is an absolute path that resolves, links followed, to a directory under `temp`, in which any `docker`, `docker.exe`,
/// `nvidia-smi`, `nvidia-smi.exe`, `wslview` or `xdg-open` also resolves under `temp`. The executable bit and the lookup order do not matter: with every
/// entry under `temp`, no program can come from anywhere else. Outside a test run nothing is judged.
// @spec DSRV-STK-002, DSRV-STK-005
pub fn refuse_outside_temp(
    path: Option<&str>,
    temp: &Path,
    test_run: bool,
    around: &Surroundings,
) -> Result<(), String> {
    if !test_run {
        return Ok(());
    }
    let temp = canonical_temp(temp, around)?;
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
    /// The control plane's lifecycle lock (DASH-HOST-STACK-009); none means no cross-process lock.
    pub lock: Option<Arc<LifecycleLock>>,
    /// This process's pid, named as the holder in an in-process busy refusal.
    pub pid: Option<u32>,
    /// The optional services' derivation, read at each `rederive`.
    pub derive: Option<Derive>,
    /// The time between probes.
    pub probe: Duration,
    /// The time an action's `startedAt` and `finishedAt` are taken from, in milliseconds since the epoch; the system's when absent.
    pub now: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
}

pub type Subscription = u64;
type Listener = Arc<dyn Fn(&Value) + Send + Sync>;
/// Hears each progress record the service pushes (DASH-HOST-FEED-013).
pub type ProgressListener = Arc<dyn Fn(&Value) + Send + Sync>;
/// Hears each `stack-log` message (DASH-HOST-FEED-015, -017).
pub type LogListener = Arc<dyn Fn(&StackLogBody) + Send + Sync>;

/// The record's plain-text log as `GET /stack/log` answers it (DASH-HOST-STACK-021).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFile {
    pub name: String,
    pub text: String,
}

#[derive(Default)]
struct State {
    ops: Option<Arc<dyn StackOps>>,
    status: Option<StackStatus>,
    derived: Option<Vec<ServiceDerivation>>,
    slot: Option<String>,
    foreign: Option<String>,
    /// The last restart count of each container, by container id, for the containers of the latest status (DASH-HOST-STACK-016).
    counts: HashMap<String, u64>,
    /// The version label of each container, by container id, kept across the reads that do not read it (DASH-HOST-STACK-029).
    versions: HashMap<String, String>,
    probing: bool,
    /// The action that holds the slot, as the snapshot shows it, and the result of the last one that ended.
    action: Option<Action>,
    last: Option<Last>,
    /// Set while a launch's readiness wait polls: the service's own probe is skipped and the wait's statuses are used instead.
    waiting: bool,
    /// The progress record of the last launch, rebuild or restart-all, kept until the next one starts (DASH-HOST-STACK-011).
    record: Option<Record>,
    progress_listeners: Vec<(Subscription, ProgressListener)>,
    log_listeners: Vec<(Subscription, LogListener)>,
    progress_timer: Option<JoinHandle<()>>,
    /// The number of the throttle window now open, or the last one: a window's task that wakes after another opened or the flush that ended
    /// it finds its number passed and does nothing (DSRV-STK-025).
    progress_window: u64,
    progress_dirty: bool,
    last_key: String,
    listeners: Vec<(Subscription, Listener)>,
    next_id: Subscription,
    timer: Option<JoinHandle<()>>,
    /// What applies the personality outbox once a reflect has ended `ok` (DSRV-STK-040); none means no outbox is read.
    after_reflect: Option<AfterReflect>,
}

struct Action {
    kind: StackActionKind,
    phase: String,
    started_at: u64,
}

struct Last {
    kind: StackActionKind,
    ok: bool,
    detail: Option<String>,
    services: Vec<ContainerStatus>,
    /// What became of the personality outbox after a reflect that ended `ok` (DASH-HOST-STACK-028); no other action has it.
    personality: Option<Personality>,
    finished_at: u64,
}

/// What applying the reflection pass's personality outbox did, as `last.personality` names it (DASH-HOST-STACK-028).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Personality {
    /// The outbox's text is the stored personality now.
    Applied,
    /// There was an outbox and it was not applied.
    Kept,
    /// There was no outbox.
    None,
}

impl Personality {
    pub fn as_str(self) -> &'static str {
        match self {
            Personality::Applied => "applied",
            Personality::Kept => "kept",
            Personality::None => "none",
        }
    }
}

/// Applies the personality outbox after a reflect that ended `ok`, and says what it did; the service runs it while the action still
/// holds the slot and the lifecycle lock.
pub type AfterReflect = Arc<dyn Fn() -> BoxFut<'static, Personality> + Send + Sync>;

/// What an action's end carries, from a stack action's result or a one-shot's.
struct Outcome {
    ok: bool,
    detail: Option<String>,
    services: Option<Vec<ContainerStatus>>,
    restarts: Vec<RestartOutcome>,
}

impl From<RuntimeResult> for Outcome {
    fn from(r: RuntimeResult) -> Outcome {
        Outcome {
            ok: r.ok,
            detail: r.detail,
            services: None,
            restarts: vec![],
        }
    }
}

impl From<StackResult> for Outcome {
    fn from(r: StackResult) -> Outcome {
        Outcome {
            ok: r.ok,
            detail: r.detail,
            services: r.services,
            restarts: r.restarts,
        }
    }
}

/// What `request` answers: started, or refused with the HTTP status the route sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StackRequest {
    Started(StackActionKind),
    Refused { status: u16, detail: String },
}

/// The dashboard's stack state: the latest Compose status probe, the one action slot and the listeners told of each change.
// @spec DASH-HOST-STACK-001, DASH-HOST-STACK-003, DASH-HOST-STACK-007, DASH-HOST-STACK-009
pub struct StackService {
    /// The service itself, for the tasks it starts, which must not keep it alive.
    me: std::sync::Weak<StackService>,
    o: StackServiceOptions,
    state: Mutex<State>,
    /// The one queue the status reads go through, so two never overlap (DSRV-STK-020).
    chain: tokio::sync::Mutex<()>,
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
        let st = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = st.timer.take() {
            t.abort();
        }
        if let Some(t) = st.progress_timer.take() {
            t.abort();
        }
    }
}

/// Why a claim of the action slot failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Another action holds the slot or the lifecycle lock; `busy_detail` names the holder.
    Busy,
    /// The lifecycle lock could not be taken at all (its directory or file cannot be used): the text of the error the Node server
    /// throws for it, `Error: ` and all (`lock_error_text`).
    Failed(String),
}

/// A lifecycle lock that could not be taken as the Node server's `String(err)` prints what its lock throws (DSRV-STK-017): the raw
/// `fs` error of the `mkdir` of the lock's directory or the `open` of its file, a `write` error with no path, or, when three attempts
/// found the file there and none created it, `Error: cannot take the lifecycle lock <file>`. The two steps that only this lock
/// implementation has (the directory's `open` and `flock` that serialise processes) are worded the same way.
pub(crate) fn lock_error_text(e: &LockError) -> String {
    let syscall = match e.step {
        LockStep::Retries => return format!("Error: {e}"),
        LockStep::CreateDir => "mkdir",
        LockStep::OpenDir | LockStep::CreateFile => "open",
        LockStep::FlockDir => "flock",
        LockStep::WriteFile => "write",
    };
    let Some(src) = &e.source else {
        return format!("Error: {e}");
    };
    let text = match crate::routes::Fail::io(src, syscall, &e.path) {
        crate::routes::Fail::Error(t) => t,
        _ => src.to_string(),
    };
    if e.step == LockStep::WriteFile {
        // Node's `writeSync` error names no path.
        return match src.raw_os_error().and_then(crate::routes::errno_text) {
            Some((code, what)) => format!("Error: {code}: {what}, write"),
            None => format!("Error: {src}"),
        };
    }
    if text.starts_with("Error: ") {
        text
    } else {
        format!("Error: {text}")
    }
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

fn container_json(c: &ContainerStatus, stale: bool) -> Value {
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
    if let Some(v) = &c.version {
        m.insert("version".into(), v.clone().into());
    }
    if stale {
        m.insert("stale".into(), true.into());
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

/// `last` as the snapshot shows it: the kind, the result and the long-running containers that were not ready.
fn last_json(l: &Last) -> Value {
    let mut m = Map::new();
    m.insert("kind".into(), l.kind.as_str().into());
    m.insert("ok".into(), l.ok.into());
    if let Some(d) = l.detail.as_ref().filter(|d| !d.is_empty()) {
        m.insert("detail".into(), d.clone().into());
    }
    if !l.services.is_empty() {
        let list = l.services.iter().map(|c| {
            let mut s = Map::new();
            s.insert("service".into(), c.service.clone().into());
            s.insert("status".into(), c.status.clone().into());
            if let Some(h) = c.health.as_ref().filter(|h| !h.is_empty()) {
                s.insert("health".into(), h.clone().into());
            }
            Value::Object(s)
        });
        m.insert("services".into(), Value::Array(list.collect()));
    }
    if let Some(p) = l.personality {
        m.insert("personality".into(), p.as_str().into());
    }
    m.insert("finishedAt".into(), l.finished_at.into());
    Value::Object(m)
}

/// The containers of the latest status: the health a record's rows take while its action runs.
fn current_services(st: &State) -> Vec<ContainerStatus> {
    st.status
        .as_ref()
        .map(|s| s.services.clone())
        .unwrap_or_default()
}

/// While a launch or rebuild builds, in any phase but `waiting`: the services Compose has acted on, by the containers of the output so
/// far (DASH-HOST-STACK-014); a container that is not running and whose service is not among them is stale. None at any other time.
// @spec DASH-HOST-STACK-014
fn stale_test(st: &State) -> Option<std::collections::HashSet<String>> {
    let a = st.action.as_ref()?;
    let parser = st.record.as_ref().filter(|r| r.running)?.parser.as_ref()?;
    if !matches!(a.kind, StackActionKind::Launch | StackActionKind::Rebuild) || a.phase == "waiting"
    {
        return None;
    }
    let names: Vec<String> = st
        .status
        .iter()
        .flat_map(|s| s.services.iter().map(|c| c.service.clone()))
        .collect();
    Some(
        parser
            .touched()
            .iter()
            .filter_map(|n| container_service(n, &names))
            .collect(),
    )
}

/// The text of a panic, as the message of the error Node's controller would have thrown.
pub(crate) fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "the action panicked".into())
}

fn system_now() -> u64 {
    now_ms()
}

impl StackService {
    pub fn new(o: StackServiceOptions) -> Arc<StackService> {
        Arc::new_cyclic(|me| StackService {
            me: me.clone(),
            o,
            state: Mutex::new(State::default()),
            chain: tokio::sync::Mutex::new(()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn attach(&self, ops: Arc<dyn StackOps>) {
        self.lock().ops = Some(ops);
    }

    /// Gives the service what applies the personality outbox after a reflect that ended `ok` (DSRV-STK-040).
    pub fn apply_outbox_with(&self, apply: AfterReflect) {
        self.lock().after_reflect = Some(apply);
    }

    fn build(&self, bus: BusReach) -> Value {
        let st = self.lock();
        let running = match st.action.as_ref().map(|a| a.kind) {
            Some(StackActionKind::Launch | StackActionKind::Rebuild) => Some(RunningAction::Launch),
            Some(StackActionKind::Stop) => Some(RunningAction::Stop),
            _ => None,
        };
        let mut m = Map::new();
        match &st.status {
            Some(s) => {
                m.insert("state".into(), stack_state(s, running).as_str().into());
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
        m.insert(
            "action".into(),
            match &st.action {
                Some(a) => {
                    json!({"kind": a.kind.as_str(), "phase": a.phase, "startedAt": a.started_at})
                }
                None => Value::Null,
            },
        );
        m.insert(
            "last".into(),
            match &st.last {
                Some(l) => last_json(l),
                None => Value::Null,
            },
        );
        let touched = stale_test(&st);
        let services: Vec<Value> = st
            .status
            .as_ref()
            .map(|s| {
                sorted(s)
                    .into_iter()
                    .map(|c| {
                        let stale = touched
                            .as_ref()
                            .is_some_and(|t| c.status != "running" && !t.contains(&c.service));
                        container_json(c, stale)
                    })
                    .collect()
            })
            .unwrap_or_default();
        m.insert("services".into(), Value::Array(services));
        if let Some(derived) = &st.derived {
            let list = derived.iter().map(|d| match &d.reason {
                Some(r) => json!({"service": d.service, "on": d.on, "reason": r}),
                None => json!({"service": d.service, "on": d.on}),
            });
            m.insert("derived".into(), Value::Array(list.collect()));
        }
        // DASH-HOST-STACK-029: the app's version, and the stack's versions when the control plane finds another (CTRL-STACK-068).
        let app = env!("CARGO_PKG_VERSION");
        let mut version = Map::new();
        version.insert("app".into(), app.into());
        if let Some(found) = st.status.as_ref().and_then(|s| stack_versions(s, app)) {
            version.insert("stack".into(), json!(found));
        }
        m.insert("version".into(), Value::Object(version));
        Value::Object(m)
    }

    /// Hears each progress record pushed, throttled as DASH-HOST-FEED-013 says.
    pub fn on_progress(&self, cb: ProgressListener) -> Subscription {
        let mut st = self.lock();
        st.next_id += 1;
        let id = st.next_id;
        st.progress_listeners.push((id, cb));
        id
    }

    pub fn off_progress(&self, id: Subscription) {
        self.lock().progress_listeners.retain(|(i, _)| *i != id);
    }

    /// Hears each `stack-log` delta and each new record's empty snapshot (DASH-HOST-FEED-015, -017).
    pub fn on_log(&self, cb: LogListener) -> Subscription {
        let mut st = self.lock();
        st.next_id += 1;
        let id = st.next_id;
        st.log_listeners.push((id, cb));
        id
    }

    pub fn off_log(&self, id: Subscription) {
        self.lock().log_listeners.retain(|(i, _)| *i != id);
    }

    /// The record's plain-text log as a file, or none when there is no record (DASH-HOST-STACK-021).
    // @spec DASH-HOST-STACK-021
    pub fn log_file(&self) -> Option<LogFile> {
        let st = self.lock();
        st.record.as_ref().map(|r| LogFile {
            name: r.log_name(),
            text: r.log_text(),
        })
    }

    /// The progress record as `stack-progress` carries it; none before the first (DASH-HOST-STACK-011).
    // @spec DASH-HOST-STACK-011, DASH-HOST-FEED-013
    fn progress_value(&self) -> Option<Value> {
        let st = self.lock();
        let record = st.record.as_ref()?;
        Some(record.progress(&current_services(&st)))
    }

    /// Hands `m` to every log listener, with no lock of the service's held (DSRV-STK-023).
    fn emit_log(&self, m: StackLogBody) {
        let listeners: Vec<LogListener> = self
            .lock()
            .log_listeners
            .iter()
            .map(|(_, l)| l.clone())
            .collect();
        for l in listeners {
            l(&m);
        }
    }

    fn emit_progress(&self) {
        let (value, listeners): (Option<Value>, Vec<ProgressListener>) = {
            let mut st = self.lock();
            st.progress_dirty = false;
            let value = st
                .record
                .as_ref()
                .map(|r| r.progress(&current_services(&st)));
            (
                value,
                st.progress_listeners
                    .iter()
                    .map(|(_, l)| l.clone())
                    .collect(),
            )
        };
        if let Some(p) = value {
            for l in listeners {
                l(&p);
            }
        }
    }

    /// Leading and trailing throttle: a change with no push in the window goes at once; later ones wait for the window's end. With
    /// `flush` the push goes at once and a record still running opens a window, so the output that follows waits for its end.
    // @spec DASH-HOST-FEED-013, DSRV-STK-022
    fn progress_changed(&self, flush: bool) {
        let push = {
            let mut st = self.lock();
            if flush {
                st.progress_window += 1;
                if let Some(t) = st.progress_timer.take() {
                    t.abort();
                }
                if st.record.as_ref().is_some_and(|r| r.running) {
                    st.progress_timer = Some(self.open_window(&mut st));
                }
                true
            } else if st.progress_timer.is_some() {
                st.progress_dirty = true;
                false
            } else {
                st.progress_timer = Some(self.open_window(&mut st));
                true
            }
        };
        if push {
            self.emit_progress();
        }
    }

    /// A throttle window, numbered under the lock that opens it: at its end the latest record goes out when it changed meanwhile, and the
    /// next window opens.
    fn open_window(&self, st: &mut State) -> JoinHandle<()> {
        st.progress_window += 1;
        let window = st.progress_window;
        let me = self.me.clone();
        tokio::spawn(
            tracing::instrument::WithSubscriber::with_current_subscriber(async move {
                tokio::time::sleep(Duration::from_millis(PROGRESS_MS)).await;
                if let Some(svc) = me.upgrade() {
                    svc.progress_window_ended(window);
                }
            }),
        )
    }

    /// The number of the throttle window now open (a seam of the throttle's tests).
    #[doc(hidden)]
    pub fn progress_window(&self) -> u64 {
        self.lock().progress_window
    }

    /// The end of throttle window number `window`, which the window's task runs when its time is up: a window that another has replaced
    /// since it opened (the task woke and waited for the lock while a flush or a new window took it) does nothing, where it would
    /// otherwise clear the live window's timer and let the next change go out inside it (a seam of the throttle's tests).
    // @spec DSRV-STK-025
    #[doc(hidden)]
    pub fn progress_window_ended(&self, window: u64) {
        let again = {
            let mut st = self.lock();
            if st.progress_window != window {
                return;
            }
            st.progress_timer = None;
            if st.progress_dirty {
                st.progress_timer = Some(self.open_window(&mut st));
                true
            } else {
                false
            }
        };
        if again {
            self.emit_progress();
        }
    }

    /// The record's 100 ms frames (DASH-HOST-STACK-019): each asks its build terminal for one and sends a non-empty frame as a delta.
    fn spawn_frames(&self) -> JoinHandle<()> {
        let me = self.me.clone();
        tokio::spawn(
            tracing::instrument::WithSubscriber::with_current_subscriber(async move {
                let every = Duration::from_millis(FRAME_MS);
                let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    tick.tick().await;
                    let Some(svc) = me.upgrade() else { return };
                    svc.write_frame();
                }
            }),
        )
    }

    /// Asks the running record's build terminal for a frame and writes a non-empty one to its screen; the delta goes out after the
    /// terminal and the numbering are settled under the one lock (DSRV-STK-021).
    // @spec DASH-HOST-STACK-019, DASH-HOST-FEED-015, DSRV-STK-021
    fn write_frame(&self) {
        let delta = {
            let now = self.now();
            let mut st = self.lock();
            match st.record.as_mut().filter(|r| r.running && !r.ending) {
                Some(r) => r.frame(now),
                None => None,
            }
        };
        if let Some(d) = delta {
            self.emit_log(d);
        }
    }

    /// The snapshot `GET /stack` answers and the feed sends.
    // @spec DASH-HOST-STACK-001, DASH-HOST-STACK-010, DASH-HOST-STACK-029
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

    /// Takes a status as current, keeping each container's restart count and version across reads that lack them (DASH-HOST-STACK-016,
    /// DASH-HOST-STACK-029).
    // @spec DASH-HOST-STACK-016, DASH-HOST-STACK-029
    pub async fn observe(&self, s: StackStatus) {
        let live = self.rows_key();
        {
            let mut st = self.lock();
            if !s.docker.ok {
                // A failed read lists no containers: it says nothing about the counts, so they are kept.
                st.status = Some(s);
            } else {
                // Rebuilt from each status, so a container that is gone leaves no count behind.
                let mut next = HashMap::new();
                let mut next_versions = HashMap::new();
                let services = s
                    .services
                    .into_iter()
                    .map(|c| {
                        let Some(id) = c.id.clone() else { return c };
                        let version = c.version.clone().or_else(|| st.versions.get(&id).cloned());
                        if let Some(v) = &version {
                            next_versions.insert(id.clone(), v.clone());
                        }
                        let c = ContainerStatus { version, ..c };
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
                st.versions = next_versions;
                st.status = Some(StackStatus {
                    docker: s.docker,
                    services,
                });
            }
        }
        self.rederive().await;
        self.refresh();
        // A started row takes its container's health from this status (DASH-HOST-STACK-011).
        if live.is_some() && self.rows_key() != live {
            self.progress_changed(false);
        }
    }

    /// The running record's rows as text, to see whether a status changed them; none unless a launch or rebuild builds.
    fn rows_key(&self) -> Option<String> {
        let st = self.lock();
        let r = st
            .record
            .as_ref()
            .filter(|r| r.running && r.parser.is_some())?;
        Some(Value::Array(r.rows(&current_services(&st))).to_string())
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
            if st.probing || st.waiting {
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

    /// The operations the service was attached, for the lifecycle routes.
    pub fn ops(&self) -> Option<Arc<dyn StackOps>> {
        self.lock().ops.clone()
    }

    /// Runs one status read of the controller's own on the queue and takes its result as the current status (DSRV-STK-020).
    // @spec DSRV-STK-020, DASH-HOST-STACK-015
    pub async fn observed(&self, read: BoxFuture<'_, StackStatus>) -> StackStatus {
        let _turn = self.chain.lock().await;
        let s = read.await;
        self.observe(s.clone()).await;
        s
    }

    /// Runs one read on the queue, after every earlier one (DSRV-STK-020).
    // @spec DSRV-STK-020, DASH-HOST-STACK-007
    pub async fn exclusive(&self, read: BoxFuture<'_, StackStatus>) -> StackStatus {
        let _turn = self.chain.lock().await;
        read.await
    }

    fn now(&self) -> u64 {
        self.o.now.as_ref().map_or_else(system_now, |f| f())
    }

    /// A phase change of the running action `kind`: a probe follows unless a launch's readiness wait polls (DASH-HOST-STACK-007).
    // @spec DASH-HOST-STACK-007
    pub fn on_phase(self: &Arc<Self>, kind: StackActionKind, phase: &str) {
        let mut changed = false;
        {
            let mut st = self.lock();
            if st.action.as_ref().is_none_or(|a| a.kind != kind) {
                return;
            }
            if let Some(a) = st.action.as_mut() {
                a.phase = phase.to_string();
            }
            let waits = matches!(kind, StackActionKind::Launch | StackActionKind::Rebuild)
                && phase == "waiting";
            if waits {
                st.waiting = true;
            }
            if let Some(r) = st
                .record
                .as_mut()
                .filter(|r| r.running && !r.ending && r.kind == kind)
            {
                if kind == StackActionKind::Restart && phase.starts_with("restarting ") {
                    // DASH-HOST-STACK-013
                    r.restarting(phase, &phase["restarting ".len()..]);
                    changed = true;
                }
                if waits {
                    // DASH-HOST-STACK-023
                    r.line(WAITING_LINE);
                    changed = true;
                }
            }
        }
        if changed {
            self.progress_changed(false);
        }
        self.refresh();
        if !self.lock().waiting {
            let me = self.clone();
            tokio::spawn(async move { me.probe().await });
        }
    }

    /// One decoded output line of a launch's or rebuild's `up`: to the record's build terminal and its parser (DASH-HOST-STACK-011); a
    /// container line can end a container's stale mark (DASH-HOST-STACK-014).
    // @spec DASH-HOST-STACK-011, DASH-HOST-STACK-014
    pub fn build_output(&self, kind: StackActionKind, event: &BuildEvent) {
        let (rows, lines) = {
            let mut st = self.lock();
            let Some(r) = st
                .record
                .as_mut()
                .filter(|r| r.running && !r.ending && r.kind == kind)
            else {
                return;
            };
            let before = r.log_count();
            (r.push(event), r.log_count() != before)
        };
        if rows {
            self.refresh();
        }
        if rows || lines {
            self.progress_changed(false);
        }
    }

    /// Validates a stack action and, when allowed, starts it on its own task (DASH-HOST-STACK-002 to -005, -009). The refusals are
    /// checked in this order: the slot, Docker, the precondition, the lifecycle lock. `Err` is a lifecycle lock that cannot be taken at
    /// all (DSRV-STK-017).
    // @spec DASH-HOST-STACK-002, DASH-HOST-STACK-003, DASH-HOST-STACK-004, DASH-HOST-STACK-005, DASH-HOST-STACK-009, DASH-HOST-STACK-025, DASH-HOST-STACK-026
    pub fn request(self: &Arc<Self>, kind: StackActionKind) -> Result<StackRequest, String> {
        let refuse = |status: u16, detail: String| Ok(StackRequest::Refused { status, detail });
        let ops = {
            let st = self.lock();
            if st.slot.is_some() {
                drop(st);
                return refuse(409, self.busy_detail());
            }
            let ready = st.status.as_ref().filter(|s| s.docker.ok);
            let (Some(status), Some(ops)) = (ready, st.ops.clone()) else {
                let detail = st.status.as_ref().and_then(|s| s.docker.detail.clone());
                return refuse(503, detail.unwrap_or_else(|| NOT_PROBED.into()));
            };
            if kind == StackActionKind::Restart && stack_state(status, None) == StackState::Down {
                return refuse(
                    409,
                    "the stack is down: nothing to restart; launch it first".into(),
                );
            }
            // DASH-HOST-STACK-005, DASH-HOST-STACK-026: no memory one-shot runs beside the memory service.
            let beside_memory = match kind {
                StackActionKind::Consolidate => Some(
                    "the memory service is running and consolidates on its own; stop the stack (or memory) first",
                ),
                StackActionKind::Reembed => Some(
                    "the memory service is running and reads the vectors a re-embed rewrites; stop the stack (or memory) first",
                ),
                StackActionKind::Reflect => Some(
                    "the memory service is running and writes the memories the reflection pass reads; stop the stack (or memory) first",
                ),
                _ => None,
            };
            if let Some(why) = beside_memory
                && status
                    .services
                    .iter()
                    .any(|c| c.service == "memory" && c.status == "running")
            {
                return refuse(409, why.into());
            }
            ops
        };
        let guard = match self.try_acquire(kind.as_str()) {
            Ok(g) => g,
            Err(Refusal::Busy) => return refuse(409, self.busy_detail()),
            Err(Refusal::Failed(why)) => return Err(why),
        };
        let mut reset: Option<StackLogBody> = None;
        {
            let mut st = self.lock();
            st.action = Some(Action {
                kind,
                phase: "starting".into(),
                started_at: self.now(),
            });
            if is_recorded(kind) {
                let parser = matches!(kind, StackActionKind::Launch | StackActionKind::Rebuild)
                    .then(|| {
                        BuildProgress::new(
                            service_manifest()
                                .iter()
                                .map(|d| d.compose_name.to_string())
                                .chain(ONE_SHOTS.iter().map(|s| s.to_string()))
                                .collect(),
                        )
                    });
                let started = st.action.as_ref().map_or(0, |a| a.started_at);
                let mut r = Record::new(kind, started, parser);
                r.set_frames(self.spawn_frames());
                // The old record is dropped with its frames; DASH-HOST-FEED-017: the new empty terminal goes out before its first progress.
                reset = Some(r.snapshot());
                st.record = Some(r);
            }
        }
        if let Some(m) = reset {
            self.emit_log(m);
            self.progress_changed(true);
        }
        tracing::info!(kind = kind.as_str(), "stack {} started", kind.as_str());
        self.refresh();
        let me = self.clone();
        tokio::spawn(
            tracing::instrument::WithSubscriber::with_current_subscriber(async move {
                me.run(kind, ops, guard).await
            }),
        );
        Ok(StackRequest::Started(kind))
    }

    /// The action's work to its end, and what follows it: `last`, the slot and the lock freed, the log, the snapshot and a probe. A
    /// panic of the work is a failed result.
    // @spec DASH-HOST-STACK-006, DASH-HOST-STACK-009, DASH-HOST-STACK-027, DASH-HOST-STACK-028, DSRV-STK-016, DSRV-STK-040
    async fn run(self: Arc<Self>, kind: StackActionKind, ops: Arc<dyn StackOps>, guard: SlotGuard) {
        use futures_util::FutureExt;
        let work = async {
            match kind {
                StackActionKind::Launch => Outcome::from(ops.launch().await),
                StackActionKind::Rebuild => Outcome::from(ops.rebuild().await),
                StackActionKind::Stop => Outcome::from(ops.stop_all().await),
                StackActionKind::Restart => Outcome::from(ops.restart_all().await),
                StackActionKind::Consolidate => Outcome::from(ops.consolidate().await),
                StackActionKind::Reembed => Outcome::from(ops.reembed().await),
                StackActionKind::Reflect => Outcome::from(ops.reflect().await),
            }
        };
        let res = match std::panic::AssertUnwindSafe(work).catch_unwind().await {
            Ok(r) => r,
            Err(p) => Outcome {
                ok: false,
                detail: Some(panic_message(p.as_ref())),
                services: None,
                restarts: vec![],
            },
        };
        // A reflect that ended `ok` has its personality outbox applied here, while the slot and the lock are still this action's, so
        // nothing runs between the one-shot and the apply and the outcome is in `last` (DASH-HOST-STACK-028). A failed one reads none.
        let after_reflect = self.lock().after_reflect.clone();
        let personality = match after_reflect {
            Some(apply) if kind == StackActionKind::Reflect && res.ok => {
                match std::panic::AssertUnwindSafe(apply()).catch_unwind().await {
                    Ok(p) => Some(p),
                    Err(p) => {
                        tracing::warn!(
                            err = %panic_message(p.as_ref()),
                            "the reflection pass's personality block could not be applied"
                        );
                        Some(Personality::Kept)
                    }
                }
            }
            _ => None,
        };
        // The record's end sequence (DASH-HOST-STACK-024): its last frame goes out before the final progress, and a failure of it is
        // logged and does not keep the slot (DSRV-STK-016).
        let ending = {
            let now = self.now();
            let mut st = self.lock();
            let status = current_services(&st);
            st.record
                .as_mut()
                .filter(|r| r.running && r.kind == kind)
                .map(|r| {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        r.end(
                            &Ended {
                                ok: res.ok,
                                detail: res.detail.as_deref(),
                                services: res.services.as_deref(),
                                restarts: &res.restarts,
                            },
                            &status,
                            now,
                        )
                    }))
                })
        };
        match ending {
            Some(Ok(Some(last))) => self.emit_log(last),
            Some(Err(_)) => tracing::error!(
                kind = kind.as_str(),
                "stack {}: ending its progress record failed",
                kind.as_str()
            ),
            _ => {}
        }
        let not_ready: Vec<ContainerStatus> = res
            .services
            .iter()
            .flatten()
            .filter(|c| !ONE_SHOTS.contains(&c.service.as_str()) && !is_ready(c))
            .cloned()
            .collect();
        {
            let mut st = self.lock();
            st.last = Some(Last {
                kind,
                ok: res.ok,
                detail: res.detail.clone(),
                services: not_ready,
                personality,
                finished_at: self.now(),
            });
            st.action = None;
            st.waiting = false;
            let at = self.now();
            if let Some(r) = st.record.as_mut().filter(|r| r.running && r.kind == kind) {
                r.finish(res.ok, at);
            }
        }
        drop(guard);
        if res.ok {
            tracing::info!(
                kind = kind.as_str(),
                detail = res.detail.as_deref(),
                "stack {} finished",
                kind.as_str()
            );
        } else {
            tracing::warn!(
                kind = kind.as_str(),
                detail = res.detail.as_deref(),
                "stack {} failed",
                kind.as_str()
            );
        }
        self.refresh();
        if self.lock().record.as_ref().is_some_and(|r| r.kind == kind) {
            self.progress_changed(true);
        }
        self.probe().await;
    }

    /// Claims the one action slot for a per-service lifecycle request; dropping the guard frees it. `None` when busy.
    // @spec DASH-HOST-STACK-003, DASH-HOST-STACK-009, DSRV-STK-012
    pub fn try_acquire(self: &Arc<Self>, kind: &str) -> Result<SlotGuard, Refusal> {
        let mut st = self.lock();
        if st.slot.is_some() {
            return Err(Refusal::Busy);
        }
        st.foreign = None;
        let held = match self.o.lock.as_ref().map(|l| l.try_acquire_detailed(kind)) {
            None => None,
            Some(Ok(Acquire::Acquired(g))) => Some(g),
            Some(Ok(Acquire::Busy { detail, .. })) => {
                st.foreign = Some(detail);
                return Err(Refusal::Busy);
            }
            Some(Err(e)) => return Err(Refusal::Failed(lock_error_text(&e))),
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

    // @spec DSRV-FEED-006, DSRV-STK-029
    fn refresh_stack(&self) -> bool {
        self.refresh();
        true
    }

    // @spec DSRV-STK-023
    fn progress(&self) -> Option<Value> {
        self.progress_value()
    }

    // @spec DSRV-STK-023, DASH-HOST-FEED-014
    fn log_snapshot(&self) -> Option<StackLogBody> {
        self.lock().record.as_mut().map(Record::snapshot)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn err(step: LockStep, errno: Option<i32>) -> LockError {
        LockError {
            step,
            path: PathBuf::from("/r/data/control.lock"),
            source: errno.map(std::io::Error::from_raw_os_error),
        }
    }

    // @spec DSRV-STK-017
    #[test]
    fn a_lock_error_reads_as_the_error_the_node_lock_throws() {
        let text = |step, errno| lock_error_text(&err(step, errno));
        assert_eq!(
            text(LockStep::CreateFile, Some(libc::EACCES)),
            "Error: EACCES: permission denied, open '/r/data/control.lock'"
        );
        assert_eq!(
            text(LockStep::CreateDir, Some(libc::EROFS)),
            "Error: EROFS: read-only file system, mkdir '/r/data/control.lock'"
        );
        // A failed `writeSync` names no path.
        assert_eq!(
            text(LockStep::WriteFile, Some(libc::ENOSPC)),
            "Error: ENOSPC: no space left on device, write"
        );
        // Three attempts that found the file and none that created it.
        assert_eq!(
            text(LockStep::Retries, None),
            "Error: cannot take the lifecycle lock /r/data/control.lock"
        );
        // An errno the table lacks keeps the operating system's text.
        assert!(text(LockStep::CreateFile, Some(libc::EDQUOT)).starts_with("Error: "));
    }
}
