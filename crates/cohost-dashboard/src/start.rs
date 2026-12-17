//! The library's start path (dashboard-server slice 7b, DSRV-START-001 to -012, DSRV-PROC-002 to -004): the normal start,
//! recovery mode's start, setup mode's and the process's shutdown.
//!
//! The start checks the settings store, opens it when it can, builds the log from its `logging` section, refuses a `CONTROL_TOKEN` in
//! the environment, runs config recovery mode while the check finds problems and setup mode while a usable store holds no token
//! verifier, applies the personality outbox, takes the day's backup and starts normal operation (`server::start`). Every default of the process is a value its caller
//! may name; in a test run none is resolved (`locations`).
use crate::access::{OwnerKey, UnlockLinks, unlock_base, unlock_line, unlock_url};
use crate::args::DashboardFlags;
use crate::bus::BoxFut;
pub use crate::embed::StartFailure;
use crate::embed::{
    AppHandler, NoticeQueue, RecoveryNotice, RecoveryNotify, Signal, UnlockRefused, Unlocker,
};
use crate::feed::FeedConfig;
use crate::listeners::{
    RecoveryListener, RecoveryListenerOptions, Timeouts, start_recovery_listener_with_app,
    start_setup_listener,
};
use crate::locations::{
    Given, Locations, Surroundings, armed, resolve_locations, test_run_of, unnamed_bus,
};
use crate::logging::{LoggingSettings, Sink, SinkOptions, TerminalOut};
use crate::recovery::{
    Cause, NoticeSink, Recovery, RecoveryDeps, StackOpsStop, StopAll, Valid, cause_of,
    recovery_address,
};
use crate::server::{Handle, Log, Options, StartError, start_in};
use crate::setup::{Setup, SetupDeps};
use crate::stack::{StackConfig, StackContext, lossy_env};
use cohost_control::deliveries::control_token_refusal;
use cohost_control::lock::{LifecycleLock, LockOptions};
use cohost_control::stack::StackResult;
use cohost_store::error::StoreError;
use cohost_store::outbox::{OutboxResult, apply_personality_outbox};
use cohost_store::projection::{personality_units, write_projections};
use cohost_store::recovery::daily_backup;
use cohost_store::store::{
    Profile, Store, StoreOptions, StoreProblem, check_store, default_key_file, peek_store,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::signal::unix::{Signal as OsSignal, SignalKind, signal};
use tokio::sync::Notify;
use tracing::Dispatch;
use tracing::instrument::WithSubscriber;

/// Builds the stack of one start: config recovery mode's Stop and normal operation each build their own from it (DSRV-START-011). Only
/// the binary names the real one (`StackConfig::process`, DSRV-STK-002).
pub type StackFactory = Arc<dyn Fn() -> StackConfig + Send + Sync>;

/// What ends a start: SIGINT or SIGTERM (`Shutdown::os`), a trigger a test or an embedding app fires (`Shutdown::manual`), or both
/// (`Shutdown::os_and_manual`).
pub struct Shutdown {
    os: Option<Box<Signals>>,
    manual: Arc<Manual>,
    before: Option<Hook>,
}

/// What a caller runs once a shutdown has been asked for, before anything is stopped.
pub type Hook = Arc<dyn Fn() + Send + Sync>;

struct Signals {
    interrupt: OsSignal,
    terminate: OsSignal,
}

/// The trigger's state: a permit for the one waiter, and the signal the trigger named, if any.
#[derive(Default)]
struct Manual {
    notify: Notify,
    signal: std::sync::Mutex<Option<Signal>>,
}

impl Manual {
    fn take_signal(&self) -> Option<Signal> {
        self.signal.lock().ok().and_then(|mut s| s.take())
    }
}

/// Fires a `Shutdown::manual` or the trigger half of `Shutdown::os_and_manual`.
#[derive(Clone)]
pub struct ShutdownTrigger(Arc<Manual>);

impl ShutdownTrigger {
    /// Asks the start to shut down, once, naming no signal; a call made before the start waits for it is kept.
    pub fn fire(&self) {
        self.0.notify.notify_one();
    }

    /// The same, naming the signal that is reported as having ended the run (DSRV-EMB-009), so that a test or an embedding app that
    /// takes its signals itself says which one arrived without raising a real one.
    pub fn fire_signal(&self, signal: Signal) {
        if let Ok(mut held) = self.0.signal.lock() {
            *held = Some(signal);
        }
        self.0.notify.notify_one();
    }
}

impl Shutdown {
    /// SIGINT and SIGTERM, handled from now on: a signal that arrives before anything waits for it is kept, and one that arrives after
    /// the shutdown began changes nothing (DSRV-PROC-002).
    pub fn os() -> std::io::Result<Shutdown> {
        Ok(Shutdown::os_and_manual()?.0)
    }

    /// A shutdown that nothing but the returned trigger asks for.
    pub fn manual() -> (Shutdown, ShutdownTrigger) {
        let manual = Arc::new(Manual::default());
        (
            Shutdown {
                os: None,
                manual: manual.clone(),
                before: None,
            },
            ShutdownTrigger(manual),
        )
    }

    /// SIGINT and SIGTERM as `os` handles them, and also the returned trigger: an embedding app whose window closing is another end
    /// of the run asks for the shutdown through it.
    pub fn os_and_manual() -> std::io::Result<(Shutdown, ShutdownTrigger)> {
        let (mut shutdown, trigger) = Shutdown::manual();
        shutdown.os = Some(Box::new(Signals {
            interrupt: signal(SignalKind::interrupt())?,
            terminate: signal(SignalKind::terminate())?,
        }));
        Ok((shutdown, trigger))
    }

    /// Runs `hook` once, as soon as the shutdown is asked for and before the run closes anything (a listener, a connection, the store):
    /// on every stop path (a stop before a phase of the start, in config recovery mode and in normal operation) and not on a start that
    /// failed with no shutdown asked for. It runs on the thread that took the request, which may be a runtime worker, so it does short
    /// file work at most (deleting a file) and never waits on another task or on the network.
    pub fn before_stop(mut self, hook: Hook) -> Shutdown {
        self.before = Some(hook);
        self
    }

    fn asked(&self) {
        if let Some(hook) = &self.before {
            hook();
        }
    }

    /// Whether a shutdown has been asked for and not yet taken: a signal that arrived while nothing waited for it, or a fired trigger.
    /// The answer is the signal that asked, or none for a trigger that named none.
    fn requested(&mut self) -> Option<Option<Signal>> {
        use futures_util::FutureExt;
        let mut asked = None;
        if let Some(s) = &mut self.os {
            if s.interrupt.recv().now_or_never().is_some() {
                asked = Some(Some(Signal::Interrupt));
            } else if s.terminate.recv().now_or_never().is_some() {
                asked = Some(Some(Signal::Terminate));
            }
        }
        if asked.is_none() && self.manual.notify.notified().now_or_never().is_some() {
            asked = Some(self.manual.take_signal());
        }
        if asked.is_some() {
            self.asked();
        }
        asked
    }

    /// Waits for the shutdown and answers the signal that asked, or none for a trigger that named none.
    async fn wait(&mut self) -> Option<Signal> {
        let manual = self.manual.clone();
        let signal = match &mut self.os {
            Some(s) => tokio::select! {
                _ = s.interrupt.recv() => Some(Signal::Interrupt),
                _ = s.terminate.recv() => Some(Signal::Terminate),
                () = manual.notify.notified() => manual.take_signal(),
            },
            None => {
                manual.notify.notified().await;
                manual.take_signal()
            }
        };
        self.asked();
        signal
    }
}

/// Waits for the shutdown, forever when there is none, and answers the signal that asked (none for a trigger).
async fn wait_for(shutdown: &mut Option<Shutdown>) -> Option<Signal> {
    match shutdown {
        Some(s) => s.wait().await,
        None => std::future::pending().await,
    }
}

/// The end of the run when a shutdown was asked for before the phase that comes next (DSRV-PROC-012), reporting the signal that asked
/// (DSRV-EMB-009).
fn stop_requested(shutdown: &mut Option<Shutdown>) -> Option<Started> {
    shutdown
        .as_mut()
        .and_then(Shutdown::requested)
        .map(Started::Stopped)
}

/// How the start was called.
pub struct StartOptions {
    /// The options of normal operation. `root`, `data_dir`, `key_file`, `ui_dir` and `docs_dir` are the locations named (DSRV-LOC-001);
    /// `stack` is ignored in favour of the factory below, and `log` and `open` serve both modes.
    pub options: Options,
    /// The environment the start reads `CONTROL_TOKEN` from; the process's when absent.
    pub env: Option<BTreeMap<String, String>>,
    /// The stack of config recovery mode's Stop and of normal operation; none runs no stack.
    pub stack: Option<StackFactory>,
    /// What ends the start; none installs nothing.
    pub shutdown: Option<Shutdown>,
    /// Where the store's warnings go; the terminal (`options.out`) when absent.
    pub notice: Option<NoticeSink>,
    /// Told when setup mode is entered, when config recovery mode is entered or its cause changes, when normal mode starts after
    /// either, and when normal mode has started again after a start run again (DSRV-EMB-007, DSRV-EMB-008, DSRV-EMB-026).
    pub on_recovery: Option<RecoveryNotify>,
}

/// How the start ended. The library ends no process and names no exit status (DSRV-EMB-015, DSRV-PROC-004): what status the process
/// ends with is the caller's.
#[allow(clippy::large_enum_variant)]
pub enum Started {
    /// Normal operation runs.
    Running(Running),
    /// A shutdown ended the run before normal operation began (before a phase of the start or in config recovery mode): the signal
    /// that asked for it, none when a `ShutdownTrigger` did (DSRV-EMB-009). Everything the start opened is closed.
    Stopped(Option<Signal>),
    /// The start failed (a refusal, a bind failure, a store that cannot be used): what was logged and each listener that did not bind
    /// (DSRV-EMB-006). Everything the start opened is closed.
    Failed(StartFailure),
}

/// Normal operation: the server's handle, what ends it, and what the start keeps to run again (DSRV-START-024).
pub struct Running {
    pub handle: Handle,
    shutdown: Option<Shutdown>,
    run: Run,
}

/// The time each phase of a shutdown is allowed, as Node's `runShutdown` and `runService` allow it (DSRV-PROC-005): the pre-shutdown
/// hooks 2 s (the `stopping` heartbeat), the teardown steps 5 s in all, the bus 2 s (BUS-NAT-ACK-007). A phase past its bound is
/// abandoned and the next one begins; no phase takes time from another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShutdownBounds {
    pub hooks: Duration,
    pub teardown: Duration,
    pub bus: Duration,
}

impl ShutdownBounds {
    /// Node's bounds.
    pub const fn node() -> ShutdownBounds {
        ShutdownBounds {
            hooks: Duration::from_secs(2),
            teardown: Duration::from_secs(5),
            bus: Duration::from_secs(2),
        }
    }
}

/// Waits for the shutdown, then runs the three phases in order, each under its own bound, and answers the signal that asked for the
/// shutdown (none for a trigger). The shutdown is waited for once: a signal that arrives from then on is not waited for again and
/// changes nothing (DSRV-PROC-005, DSRV-PROC-008).
// @spec DSRV-PROC-002, DSRV-PROC-005, DSRV-PROC-006, DSRV-PROC-007, DSRV-PROC-008
pub async fn shutdown_sequence(
    shutdown: &mut Option<Shutdown>,
    bounds: ShutdownBounds,
    hooks: BoxFut<'_, ()>,
    teardown: BoxFut<'_, ()>,
    bus: BoxFut<'_, ()>,
) -> Option<Signal> {
    let signal = wait_for(shutdown).await;
    let _ = tokio::time::timeout(bounds.hooks, hooks).await;
    let _ = tokio::time::timeout(bounds.teardown, teardown).await;
    let _ = tokio::time::timeout(bounds.bus, bus).await;
    signal
}

impl Running {
    /// Waits for the shutdown, stops the server as DASH-SRV-HTTP-010 specifies, each phase within `ShutdownBounds::node()`, and reports
    /// the signal that asked for it (none for a trigger); the exit status is the caller's (DSRV-EMB-009, DSRV-EMB-015).
    ///
    /// While it waits, a restore or an import that left a store normal mode would not have started on asks for the start to run
    /// again (DSRV-START-024): normal operation is stopped through the same phases under the same bounds, the stack untouched, and the
    /// start runs again from the store's check with the same owner key. The caller is told of the mode it enters as at a first
    /// start, of `Left` when normal mode starts again, and then of `Restarted`, which carries what the first start's handle gave it.
    /// A start run again that fails or is shut down ends the run: its failure is logged, and the signal that stopped it is reported.
    // @spec DSRV-PROC-002, DSRV-PROC-005, DSRV-EMB-009, DSRV-EMB-015, DSRV-START-024, DSRV-EMB-026
    pub async fn until_shutdown(self) -> Option<Signal> {
        let Running {
            mut handle,
            mut shutdown,
            mut run,
        } = self;
        loop {
            let again = handle.run_again();
            let signal = tokio::select! {
                signal = wait_for(&mut shutdown) => Some(signal),
                () = again.wait() => None,
            };
            let bounds = ShutdownBounds::node();
            let _ = tokio::time::timeout(bounds.hooks, handle.stop_hooks()).await;
            let _ = tokio::time::timeout(bounds.teardown, handle.stop_teardown()).await;
            let _ = tokio::time::timeout(bounds.bus, handle.stop_bus()).await;
            if let Some(signal) = signal {
                return signal;
            }
            drop(handle);
            run.lines.info(
                "the settings store was replaced: normal operation stopped, and the start runs again from the store's check",
            );
            let entered = match run.checked().await {
                Ok((problems, store)) => run.enter(&mut shutdown, problems, store).await,
                Err(ended) => Err(ended),
            };
            handle = match entered {
                Ok(handle) => handle,
                Err(Started::Stopped(signal)) => return signal,
                Err(_) => return None,
            };
            if let Some(queue) = &run.notices {
                let (address, unlocker, lan_pages) = (
                    handle.full_addr(),
                    handle.unlocker(),
                    handle.lan_page_counter(),
                );
                queue.push(Box::new(move |notify| {
                    notify(RecoveryNotice::Restarted {
                        address,
                        unlocker,
                        lan_pages,
                    })
                }));
            }
        }
    }
}

// ----------------------------------------------------------------------------------------------------------------- log lines

#[derive(Clone)]
struct Lines(Dispatch);

impl Lines {
    fn info(&self, text: &str) {
        tracing::dispatcher::with_default(&self.0, || tracing::info!("{text}"));
    }

    fn warn(&self, text: &str) {
        tracing::dispatcher::with_default(&self.0, || tracing::warn!("{text}"));
    }

    fn warn_err(&self, text: &str, err: &str) {
        tracing::dispatcher::with_default(&self.0, || tracing::warn!(err = %err, "{text}"));
    }

    fn error(&self, text: &str) {
        tracing::dispatcher::with_default(&self.0, || tracing::error!("{text}"));
    }

    fn fatal(&self, text: &str) {
        tracing::dispatcher::with_default(&self.0, || crate::fatal!("{text}"));
    }
}

/// The log of `log`: the process's sink with the settings of the `logging` section (installed as the process's output when `install`
/// is true), a test's dispatcher or none.
fn dispatch_of(
    log: &Log,
    logging: Option<&Value>,
    data_dir: &std::path::Path,
    out: &Arc<dyn TerminalOut>,
    install: bool,
    file: bool,
) -> Dispatch {
    match log {
        Log::Process => {
            let mut o = SinkOptions::new(
                "dashboard",
                LoggingSettings::from_section(logging),
                data_dir.to_path_buf(),
                out.clone(),
            );
            o.file = file;
            let sink = Sink::new(o);
            if install {
                sink.install();
            }
            sink.dispatch()
        }
        Log::Dispatch(d) => d.clone(),
        Log::Off => crate::logging::silent_dispatch(),
    }
}

// ----------------------------------------------------------------------------------------------------------------- the store

/// Where the store is and how it is opened; the store's option types are not `Send`, so each blocking closure builds its own.
#[derive(Clone)]
struct Where {
    data: PathBuf,
    key: Option<PathBuf>,
    seed: PathBuf,
    notice: Option<NoticeSink>,
}

impl Where {
    fn opts(&self) -> StoreOptions {
        let mut o = StoreOptions::new(&self.data);
        o.key_file = self.key.clone();
        o.profile = Profile::Dashboard;
        o.seed_dir = Some(self.seed.clone());
        if let Some(n) = &self.notice {
            let warn = n.warn.clone();
            o.warn = Some(Box::new(move |m| warn(m)));
        }
        o
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

/// Applies the reflection pass's personality outbox on `store` (STORE-OUT-002) and logs what it did to the current log: an applied
/// block at `info`, after which the personality projections under the store's data directory are rewritten, a failure of that being a warning; a kept outbox
/// as its message at `warn`; nothing when there is no outbox. The start calls it once the store is usable, and the stack service after a
/// reflect that ended `ok` (DSRV-STK-040).
// @spec DSRV-START-005, DSRV-START-016, DSRV-START-018, STORE-OUT-002
pub(crate) fn apply_outbox(
    store: &mut cohost_store::store::Store,
) -> Result<OutboxResult, StoreError> {
    let data = store.data_dir().to_path_buf();
    let done = apply_personality_outbox(store, &data)?;
    match &done {
        OutboxResult::Applied { .. } => {
            tracing::info!("applied the reflection pass's personality block");
            if let Err(e) = write_projections(store, &data, Some(&personality_units())) {
                tracing::warn!(err = %e.message, "the personality projections could not be rewritten");
            }
        }
        OutboxResult::Kept { message, .. } => tracing::warn!("{message}"),
        OutboxResult::None => {}
    }
    Ok(done)
}

fn store_text(e: &StoreError) -> String {
    format!("StoreError: {}", e.message)
}

/// What config recovery mode's Stop does when the start was given no stack.
struct NoStack;

impl StopAll for NoStack {
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(async {
            StackResult {
                ok: false,
                detail: Some("no stack is configured".into()),
                ..Default::default()
            }
        })
    }
}

/// The Stop of config recovery mode: the stack of `factory` over a context whose settings read opens the store afresh and never creates
/// its key or seeds it, so it answers no settings for a store that cannot be used (DSRV-STK-003). The refusals of the real executor
/// apply when it is built (DSRV-START-011).
fn recovery_stop(
    factory: &Option<StackFactory>,
    loc: &Locations,
    advanced: bool,
) -> Result<Arc<dyn StopAll>, String> {
    let Some(factory) = factory else {
        return Ok(Arc::new(NoStack));
    };
    let config = factory();
    let given = config.env.clone();
    let env = given.unwrap_or_else(crate::programs::process_host_env);
    let (data, key) = (loc.data_dir.clone(), loc.key_file.clone());
    let ctx = StackContext {
        layout: loc.layout.clone(),
        read: Arc::new(move || {
            let mut o = StoreOptions::new(&data);
            o.key_file = key.clone();
            o.profile = Profile::Dashboard;
            o.seed = false;
            o.create_key = false;
            o.key_optional = true;
            o.warn = Some(Box::new(|_| {}));
            Store::open(&o)?.stack_read()
        }),
        env,
        data_dir: loc.data_dir.clone(),
        key_file: loc.key_file.clone(),
        advanced,
        bus: Default::default(),
        service: Default::default(),
    };
    (config.make)(&ctx).map(|ops| Arc::new(StackOpsStop(ops)) as Arc<dyn StopAll>)
}

// ----------------------------------------------------------------------------------------------------------------- recovery

#[allow(clippy::large_enum_variant)]
enum RecoveryEnd {
    /// A request found the store usable.
    Valid,
    /// A shutdown ended the run, or the mode could not start; the start ends with it.
    End(Started),
}

struct Recover<'a> {
    lines: &'a Lines,
    dispatch: &'a Dispatch,
    flags: &'a DashboardFlags,
    loc: &'a Locations,
    problems: &'a [StoreProblem],
    out: &'a Arc<dyn TerminalOut>,
    stack: Arc<dyn StopAll>,
    timeouts: Timeouts,
    shutdown: &'a mut Option<Shutdown>,
    withhold_unlock_line: bool,
    app: Option<AppHandler>,
    notify: Option<NoticeQueue>,
    /// The run's owner key, the one every mode's handler is given (DSRV-OWN-001).
    owner: OwnerKey,
}

/// Runs config recovery mode: one full-surface listener with the recovery routes, until a request finds the store usable (or the
/// shutdown, or a port that cannot be bound).
// @spec DSRV-START-006, DSRV-START-007, DSRV-START-008, DSRV-START-009, DSRV-START-010, DSRV-START-012, DSRV-EMB-001, DSRV-EMB-006, DSRV-EMB-007, DSRV-EMB-009, DSRV-EMB-014, DASH-HOST-RCV-001, DASH-HOST-RCV-002, DASH-HOST-RCV-003, DASH-HOST-RCV-011, DASH-SHELL-UNL-001
async fn run_recovery(r: Recover<'_>) -> RecoveryEnd {
    let bind = r
        .flags
        .host
        .clone()
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let links = Arc::new(UnlockLinks::new());
    let data = r.loc.data_dir.clone();
    let peek = blocking(move || peek_store(&data)).await.ok().flatten();
    let address = recovery_address(peek.as_ref());
    let key_file = match &r.loc.key_file {
        Some(k) => k.clone(),
        None => match default_key_file() {
            Ok(k) => k,
            Err(e) => {
                let why = format!("the dashboard cannot start: {}", e.message);
                r.lines.fatal(&why);
                return RecoveryEnd::End(Started::Failed(StartFailure::of(why)));
            }
        },
    };
    let valid = Valid::new();
    let rec = Recovery::new(RecoveryDeps {
        data_dir: r.loc.data_dir.clone(),
        key_file,
        ui_dir: r.loc.ui_dir.clone(),
        installed: r.loc.layout.checkout().is_none(),
        advanced: r.flags.advanced,
        bound_port: Some(address.port),
        links: links.clone(),
        owner: r.owner.clone(),
        lock: Arc::new(LifecycleLock::new(LockOptions {
            by: "dashboard".into(),
            dir: r.loc.data_dir.clone(),
            pid: None,
            alive: None,
            now: None,
        })),
        stack: r.stack.clone(),
        on_valid: valid.hook(),
    });
    let listener: RecoveryListener = match start_recovery_listener_with_app(
        RecoveryListenerOptions {
            router: rec.router(),
            bind: bind.clone(),
            port: address.port,
            allowed_hosts: address.allowed_hosts.clone(),
            timeouts: r.timeouts,
        },
        r.app.clone(),
    )
    .with_subscriber(r.dispatch.clone())
    .await
    {
        Ok(l) => l,
        Err(e) => {
            // A stored dashboard section that cannot be used leaves nothing but the default port: say so, so the owner knows what to free.
            let why = if address.from_store {
                String::new()
            } else {
                format!(
                    "; the stored dashboard section could not be used, so the default port {} was used: free that port",
                    address.port
                )
            };
            r.lines.fatal(&format!("{e}{why}"));
            return RecoveryEnd::End(Started::Failed(StartFailure::binding(vec![e], &why)));
        }
    };
    let ip = listener.addr.ip();
    let host = if ip.is_ipv6() {
        format!("[{ip}]")
    } else {
        ip.to_string()
    };
    let url = format!("http://{host}:{}", listener.addr.port());
    let n = r.problems.len();
    let cause = cause_of(r.problems).unwrap_or(Cause::Invalid);
    tracing::dispatcher::with_default(r.dispatch, || {
        tracing::error!(
            url = %url,
            "config recovery mode: {}, {n} problem{}; fix them at {url}",
            cause.text(),
            if n == 1 { "" } else { "s" }
        );
    });
    let base = unlock_base(&bind, listener.addr.port());
    links.set_base(base.clone());
    // Only while the session key can be read is a link any use (DASH-SHELL-UNL-001, DASH-HOST-RCV-028), and no nonce is made for a line
    // that is withheld when nothing opens it. It is made before the caller is told, so a notice sees the nonces this mode holds.
    let first = if cause == Cause::Invalid && !r.withhold_unlock_line {
        match links.issue() {
            Ok(nonce) => Some(nonce),
            Err(e) => {
                let why = format!("cannot make an unlock link: {e}");
                r.lines.fatal(&why);
                listener.stop().await;
                rec.end();
                return RecoveryEnd::End(Started::Failed(StartFailure::of(why)));
            }
        }
    } else {
        None
    };
    // The caller is told once the listener is bound, with a means to ask for a link that follows the cause that holds when it asks
    // (DSRV-EMB-007, DSRV-EMB-014). The unlocker holds this run weakly, so neither the hook below nor a copy the caller keeps keeps the
    // run alive, and it refuses once the run has ended (DSRV-EMB-002).
    if let Some(notify) = &r.notify {
        let unlocker = {
            let (run, issuing, base) = (Arc::downgrade(&rec), links.clone(), base.clone());
            let held = run.clone();
            // A fresh link of either kind. An ordinary link is refused while the cause leaves no session key (DSRV-EMB-014); an app
            // link is made whatever the cause, since the owner session needs nothing of the store (DSRV-EMB-025).
            let make = move |app_link: bool| {
                let rec = run
                    .upgrade()
                    .filter(|r| !r.ended())
                    .ok_or(UnlockRefused::Ended)?;
                let held = rec.cause().unwrap_or(cause);
                if !app_link && held != Cause::Invalid {
                    return Err(UnlockRefused::NoSession(held));
                }
                let nonce = if app_link {
                    issuing.issue_app()
                } else {
                    issuing.issue()
                }
                .map_err(|e| UnlockRefused::Random(e.to_string()))?;
                // The run may have ended while the nonce was made: no link is handed out then, and the nonce is dropped.
                if rec.ended() {
                    issuing.revoke(&nonce);
                    return Err(UnlockRefused::Ended);
                }
                Ok(unlock_url(&base, &nonce))
            };
            let make_app = make.clone();
            Unlocker::new(
                move || make(false),
                move || make_app(true),
                {
                    let links = links.clone();
                    move || {
                        held.upgrade()
                            .filter(|r| !r.ended())
                            .map_or(0, |_| links.unused())
                    }
                },
                {
                    let links = links.clone();
                    move |link: &str| {
                        crate::access::nonce_of_link(link).is_some_and(|n| links.redeemed(n))
                    }
                },
                {
                    let links = links.clone();
                    move |link: &str| {
                        if let Some(n) = crate::access::nonce_of_link(link) {
                            links.revoke(n);
                        }
                    }
                },
            )
        };
        let (queue, address, run) = (notify.clone(), listener.addr, Arc::downgrade(&rec));
        // The registration tells the cause that holds now, the entry, and every later change, each with the delivery lock held; the
        // hook only queues the notice, and the caller's hook runs on the queue's thread, never under that lock. A notice that was
        // queued before the run ended is dropped.
        rec.watch_cause(
            cause,
            Arc::new(move |cause| {
                let (unlocker, run) = (unlocker.clone(), run.clone());
                queue.push(Box::new(move |notify| {
                    if run.upgrade().is_some_and(|r| !r.ended()) {
                        notify(RecoveryNotice::Entered {
                            cause,
                            address,
                            unlocker,
                        });
                    }
                }));
            }),
        );
    }
    if let Some(nonce) = first
        && !r.withhold_unlock_line
    {
        r.out.write(&format!("{}\n", unlock_line(&base, &nonce)));
    }
    let end = tokio::select! {
        () = valid.wait() => RecoveryEnd::Valid,
        signal = wait_for(r.shutdown) => RecoveryEnd::End(Started::Stopped(signal)),
    };
    // The listener and every connection of it are closed before the start goes on (DSRV-START-009), and the run's state is let go.
    listener.stop().await;
    rec.end();
    end
}

// ----------------------------------------------------------------------------------------------------------------- setup

#[allow(clippy::large_enum_variant)]
enum SetupEnd {
    /// `POST /setup/finish` was answered.
    Finished,
    /// A shutdown ended the run, or the mode could not start; the start ends with it.
    End(Started),
}

struct SetUp<'a> {
    lines: &'a Lines,
    dispatch: &'a Dispatch,
    flags: &'a DashboardFlags,
    loc: &'a Locations,
    timeouts: Timeouts,
    shutdown: &'a mut Option<Shutdown>,
    app: Option<AppHandler>,
    notify: Option<NoticeQueue>,
    /// The run's owner key, the one every mode's handler is given (DSRV-OWN-001).
    owner: OwnerKey,
}

/// Runs setup mode: one listener, bound as config recovery mode binds its own, with the setup routes, until `POST /setup/finish` is
/// answered (or the shutdown, or a port that cannot be bound). No LAN listener, bus, heartbeat, feed or stack probe is started.
// @spec DSRV-START-003, DSRV-START-025, DSRV-EMB-025, DSRV-EMB-026, DSRV-OWN-001, DASH-HOST-SETUP-001, DASH-HOST-SETUP-010, STORE-APP-002
async fn run_setup(r: SetUp<'_>) -> SetupEnd {
    let bind = r
        .flags
        .host
        .clone()
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let links = Arc::new(UnlockLinks::new());
    let data = r.loc.data_dir.clone();
    let peek = blocking(move || peek_store(&data)).await.ok().flatten();
    let address = recovery_address(peek.as_ref());
    let key_file = match &r.loc.key_file {
        Some(k) => k.clone(),
        None => match default_key_file() {
            Ok(k) => k,
            Err(e) => {
                let why = format!("the dashboard cannot start: {}", e.message);
                r.lines.fatal(&why);
                return SetupEnd::End(Started::Failed(StartFailure::of(why)));
            }
        },
    };
    let finished = Valid::new();
    let setup = Setup::new(SetupDeps {
        data_dir: r.loc.data_dir.clone(),
        key_file,
        ui_dir: r.loc.ui_dir.clone(),
        installed: r.loc.layout.checkout().is_none(),
        advanced: r.flags.advanced,
        bound_port: Some(address.port),
        links: links.clone(),
        owner: r.owner.clone(),
        on_finish: finished.hook(),
    });
    let listener: RecoveryListener = match start_setup_listener(
        RecoveryListenerOptions {
            router: setup.router(),
            bind: bind.clone(),
            port: address.port,
            allowed_hosts: address.allowed_hosts.clone(),
            timeouts: r.timeouts,
        },
        r.app.clone(),
    )
    .with_subscriber(r.dispatch.clone())
    .await
    {
        Ok(l) => l,
        Err(e) => {
            let why = if address.from_store {
                String::new()
            } else {
                format!(
                    "; the stored dashboard section could not be used, so the default port {} was used: free that port",
                    address.port
                )
            };
            r.lines.fatal(&format!("{e}{why}"));
            return SetupEnd::End(Started::Failed(StartFailure::binding(vec![e], &why)));
        }
    };
    let ip = listener.addr.ip();
    let host = if ip.is_ipv6() {
        format!("[{ip}]")
    } else {
        ip.to_string()
    };
    let url = format!("http://{host}:{}", listener.addr.port());
    tracing::dispatcher::with_default(r.dispatch, || {
        tracing::warn!(
            url = %url,
            "setup mode: no control token is set; finish setup in the app's window"
        );
    });
    let base = unlock_base(&bind, listener.addr.port());
    links.set_base(base.clone());
    // The caller is told once the listener is bound, with a means to ask for an app link (DSRV-EMB-026, DSRV-EMB-025). The unlocker
    // holds this run weakly and refuses once the run has ended; an ordinary link is refused, setup mode having no session to give.
    if let Some(notify) = &r.notify {
        let unlocker = {
            let (run, issuing, base) = (Arc::downgrade(&setup), links.clone(), base.clone());
            let held = run.clone();
            Unlocker::new(
                || Err(UnlockRefused::Setup),
                move || {
                    let setup = run
                        .upgrade()
                        .filter(|s| !s.ended())
                        .ok_or(UnlockRefused::Ended)?;
                    let nonce = issuing
                        .issue_app()
                        .map_err(|e| UnlockRefused::Random(e.to_string()))?;
                    // The run may have ended while the nonce was made: no link is handed out then, and the nonce is dropped.
                    if setup.ended() {
                        issuing.revoke(&nonce);
                        return Err(UnlockRefused::Ended);
                    }
                    Ok(unlock_url(&base, &nonce))
                },
                {
                    let links = links.clone();
                    move || {
                        held.upgrade()
                            .filter(|s| !s.ended())
                            .map_or(0, |_| links.unused())
                    }
                },
                {
                    let links = links.clone();
                    move |link: &str| {
                        crate::access::nonce_of_link(link).is_some_and(|n| links.redeemed(n))
                    }
                },
                {
                    let links = links.clone();
                    move |link: &str| {
                        if let Some(n) = crate::access::nonce_of_link(link) {
                            links.revoke(n);
                        }
                    }
                },
            )
        };
        let (address, run) = (listener.addr, Arc::downgrade(&setup));
        // A notice still queued when the run has ended is dropped.
        notify.push(Box::new(move |notify| {
            if run.upgrade().is_some_and(|s| !s.ended()) {
                notify(RecoveryNotice::Setup { address, unlocker });
            }
        }));
    }
    let end = tokio::select! {
        () = finished.wait() => SetupEnd::Finished,
        signal = wait_for(r.shutdown) => SetupEnd::End(Started::Stopped(signal)),
    };
    // The listener and every connection of it are closed before the start goes on (DASH-HOST-SETUP-005, DSRV-START-025).
    listener.stop().await;
    setup.end();
    end
}

// ----------------------------------------------------------------------------------------------------------------- the start

/// The logging source is the store's own section; while the store cannot be used the defaults apply (DSRV-START-001).
fn logging_of(s: Option<&Store>) -> Option<Value> {
    s.and_then(|s| s.sections().ok())
        .and_then(|m| m.get("logging").cloned())
}

/// The dashboard's start (DSRV-START-001 to -012): see the module.
// @spec DSRV-EMB-006, DSRV-EMB-008, DSRV-EMB-009, DSRV-EMB-015, DSRV-EMB-016, DSRV-EMB-017, DSRV-START-001, DSRV-START-002, DSRV-START-003, DSRV-START-004, DSRV-START-005, DSRV-START-011, DSRV-START-013, DSRV-START-014, DSRV-START-015, DSRV-START-016, DSRV-START-017, DSRV-START-018, DSRV-START-019, DSRV-PROC-004, DSRV-PROC-012, DSRV-PROC-013, DSRV-LOC-001, DSRV-LOC-002, DSRV-LOC-003, DSRV-LOC-005, DSRV-LOC-014, DSRV-LOC-019, DSRV-LOC-020, DASH-SRV-HTTP-016, DASH-SRV-CTRL-002, DASH-HOST-RCV-001, DASH-HOST-RCV-011, DASH-HOST-SETUP-001, DASH-HOST-SETUP-005, STORE-APP-002, STORE-PKG-003, STORE-TOK-005, STORE-OUT-002, STORE-DB-008
pub async fn start_dashboard(o: StartOptions) -> Started {
    let StartOptions {
        options,
        env,
        stack,
        mut shutdown,
        notice,
        on_recovery,
    } = o;
    let out = options.out.clone();
    // The refusal of a location, and every line before the store can be read, is written on a sink of the defaults that writes no file.
    let early = Lines(dispatch_of(
        &options.log,
        None,
        std::path::Path::new("/"),
        &out,
        false,
        false,
    ));
    // The owner key of the run: made once, before the first mode, held in memory alone and handed to the handler of each mode in turn,
    // so an owner session made in one mode is valid in the next (DASH-SHELL-OWN-001, DSRV-OWN-001).
    let owner = match OwnerKey::generate() {
        Ok(key) => key,
        Err(e) => return fail(&early, None, &format!("cannot make the owner key: {e}")),
    };
    let test_run = process_is_test_run();
    let given = Given {
        root: options.root.clone(),
        data_dir: options.data_dir.clone(),
        key_file: options.key_file.clone(),
        ui_dir: options.ui_dir.clone(),
        docs_dir: options.docs_dir.clone(),
    };
    let loc = match resolve_process_locations(given) {
        Ok(l) => l,
        Err(why) => return fail(&early, None, &why),
    };
    // The helper's program is a location like the others: one named in a test run lies under the temporary directory, or the start is
    // refused before anything is opened (DSRV-HLP-002, DSRV-LOC-002).
    if let Some(helpers) = &options.helpers
        && let Err(why) = crate::locations::helper_program(
            helpers.program.as_deref(),
            test_run,
            &loc.layout,
            &std::env::temp_dir(),
            &Surroundings::of_process(),
        )
    {
        return fail(&early, None, &why);
    }
    if let Err(what) = unnamed_bus(
        test_run,
        options.feed.bus.is_some(),
        options.feed.redis_url.is_some(),
    ) {
        return fail(
            &early,
            None,
            &format!(
                "this is a test run and the {what} was not named: the server takes no default Redis address, so a test names its bus or its Redis URL"
            ),
        );
    }
    if let Some(ended) = stop_requested(&mut shutdown) {
        return ended;
    }
    let flags = options.flags.clone();
    let timeouts = options.timeouts;
    let notice = notice.unwrap_or_else(|| {
        let (w, v) = (out.clone(), early.clone());
        NoticeSink {
            is_tty: out.is_tty(),
            write: Arc::new(move |t| w.write(t)),
            warn: Arc::new(move |t| v.warn(t)),
        }
    });
    let at = Where {
        data: loc.data_dir.clone(),
        key: loc.key_file.clone(),
        seed: loc.seed_dir.clone(),
        notice: Some(notice.clone()),
    };
    let w = at.clone();
    let checked = blocking(move || check_store(&w.opts())).await;
    let problems = match checked {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => return crash(&early, &store_text(&e)),
        Err(e) => return crash(&early, &e),
    };
    if let Some(ended) = stop_requested(&mut shutdown) {
        return ended;
    }
    let mut store: Option<Store> = None;
    if problems.is_empty() {
        let w = at.clone();
        match blocking(move || Store::open(&w.opts())).await {
            Ok(Ok(s)) => store = Some(s),
            Ok(Err(e)) => return crash(&early, &store_text(&e)),
            Err(e) => return crash(&early, &e),
        }
    }
    let dispatch = dispatch_of(
        &options.log,
        logging_of(store.as_ref()).as_ref(),
        &loc.data_dir,
        &out,
        true,
        true,
    );
    let lines = Lines(dispatch.clone());

    let env = env.unwrap_or_else(|| lossy_env(std::env::vars_os()));
    if let Some(refusal) = control_token_refusal(&env) {
        return fail(
            &lines,
            store,
            &format!("{refusal}; unset it once the token is in your password manager"),
        );
    }
    // The caller's notices, in order, on one thread of their own (DSRV-EMB-007, DSRV-EMB-008, DSRV-EMB-026).
    let notices = on_recovery.clone().map(NoticeQueue::start);
    let mut run = Run {
        // The log is built from the store's own `logging` section once the store can be used (DSRV-START-001).
        log_from_defaults: store.is_none(),
        flags,
        lan_host: options.lan_host,
        timeouts,
        out,
        feed: options.feed,
        clock: options.clock,
        withhold_unlock_line: options.withhold_unlock_line,
        app_handler: options.app_handler,
        log: options.log,
        stack,
        helpers: options.helpers,
        loc,
        at,
        dispatch,
        lines,
        notices,
        owner,
    };
    match run.enter(&mut shutdown, problems, store).await {
        Ok(handle) => Started::Running(Running {
            handle,
            shutdown,
            run,
        }),
        Err(ended) => ended,
    }
}

/// What a start keeps of how it was called, so that it can run again from the store's check in the same process, with the same owner
/// key (DSRV-START-024).
struct Run {
    flags: DashboardFlags,
    lan_host: Option<String>,
    timeouts: Timeouts,
    out: Arc<dyn TerminalOut>,
    feed: FeedConfig,
    clock: Option<Arc<dyn crate::relay::Clock>>,
    withhold_unlock_line: bool,
    app_handler: Option<AppHandler>,
    log: Log,
    stack: Option<StackFactory>,
    /// The host helpers of normal operation (DSRV-HLP-001); config recovery mode and setup mode start none.
    helpers: Option<crate::helpers::HelpersConfig>,
    loc: Locations,
    at: Where,
    dispatch: Dispatch,
    lines: Lines,
    log_from_defaults: bool,
    notices: Option<NoticeQueue>,
    owner: OwnerKey,
}

impl Run {
    /// The options of normal operation, the same at each start of the run.
    fn options(&self) -> Options {
        Options {
            flags: self.flags.clone(),
            data_dir: Some(self.loc.data_dir.clone()),
            key_file: self.loc.key_file.clone(),
            lan_host: self.lan_host.clone(),
            timeouts: self.timeouts,
            log: Log::Dispatch(self.dispatch.clone()),
            root: self.loc.layout.checkout().map(Path::to_path_buf),
            ui_dir: Some(self.loc.ui_dir.clone()),
            docs_dir: Some(self.loc.docs_dir.clone()),
            out: self.out.clone(),
            feed: FeedConfig {
                bus: self.feed.bus.clone(),
                redis_url: self.feed.redis_url.clone(),
                stack: self.feed.stack.clone(),
                hooks: self.feed.hooks.clone(),
                queue_cap: self.feed.queue_cap,
            },
            clock: self.clock.clone(),
            stack: self.stack.as_ref().map(|f| f()),
            withhold_unlock_line: self.withhold_unlock_line,
            app_handler: self.app_handler.clone(),
            helpers: self.helpers.clone(),
        }
    }

    /// The store's check and, when it finds no problem, the store opened: where a start run again begins (DSRV-START-024).
    #[allow(clippy::result_large_err)]
    async fn checked(&self) -> Result<(Vec<StoreProblem>, Option<Store>), Started> {
        let w = self.at.clone();
        let problems = match blocking(move || check_store(&w.opts())).await {
            Ok(Ok(p)) => p,
            Ok(Err(e)) => return Err(crash(&self.lines, &store_text(&e))),
            Err(e) => return Err(crash(&self.lines, &e)),
        };
        if !problems.is_empty() {
            return Ok((problems, None));
        }
        let w = self.at.clone();
        match blocking(move || Store::open(&w.opts())).await {
            Ok(Ok(s)) => Ok((problems, Some(s))),
            Ok(Err(e)) => Err(crash(&self.lines, &store_text(&e))),
            Err(e) => Err(crash(&self.lines, &e)),
        }
    }

    /// From the store's check to normal operation: config recovery mode and setup mode for as long as the store asks for them, the
    /// outbox and the day's backup, then normal mode's start. The error is how the start ended without normal operation.
    // @spec DSRV-START-003, DSRV-START-005, DSRV-EMB-008, DSRV-EMB-026
    #[allow(clippy::result_large_err)]
    async fn enter(
        &mut self,
        shutdown: &mut Option<Shutdown>,
        mut problems: Vec<StoreProblem>,
        mut store: Option<Store>,
    ) -> Result<Handle, Started> {
        let mut left_a_mode = false;
        // Config recovery mode while the check finds problems, setup mode while a usable store holds no token verifier, in whatever order
        // the store's state asks for them: a recovery that restores a backup older than its token leads to setup, and a setup finished
        // over a store that has since been broken leads to recovery (DSRV-START-003, DASH-HOST-SETUP-005).
        let mut store = loop {
            if !problems.is_empty() {
                drop(store.take());
                for p in &problems {
                    self.lines.error(&format!(
                        "{}: {}{}",
                        p.cause,
                        p.path.as_ref().map_or(String::new(), |p| format!("{p}: ")),
                        p.message
                    ));
                }
                let stop = match recovery_stop(&self.stack, &self.loc, self.flags.advanced) {
                    Ok(s) => s,
                    Err(why) => return Err(fail(&self.lines, None, &why)),
                };
                let end = run_recovery(Recover {
                    lines: &self.lines,
                    dispatch: &self.dispatch,
                    flags: &self.flags,
                    loc: &self.loc,
                    problems: &problems,
                    out: &self.out,
                    stack: stop,
                    timeouts: self.timeouts,
                    shutdown,
                    withhold_unlock_line: self.withhold_unlock_line,
                    app: self.app_handler.clone(),
                    notify: self.notices.clone(),
                    owner: self.owner.clone(),
                })
                .await;
                match end {
                    RecoveryEnd::End(ended) => return Err(ended),
                    RecoveryEnd::Valid => left_a_mode = true,
                }
                let w = self.at.clone();
                problems = match blocking(move || check_store(&w.opts())).await {
                    Ok(Ok(p)) => p,
                    Ok(Err(e)) => return Err(crash(&self.lines, &store_text(&e))),
                    Err(e) => return Err(crash(&self.lines, &e)),
                };
                continue;
            }
            let open = match store.take() {
                Some(s) => s,
                None => {
                    let w = self.at.clone();
                    match blocking(move || Store::open(&w.opts())).await {
                        Ok(Ok(s)) => s,
                        Ok(Err(e)) => return Err(crash(&self.lines, &store_text(&e))),
                        Err(e) => return Err(crash(&self.lines, &e)),
                    }
                }
            };
            // Recovery mode made the store usable: the log reads the store's own `logging` section from here on (DSRV-START-001).
            if self.log_from_defaults {
                self.log_from_defaults = false;
                if matches!(self.log, Log::Process) {
                    self.dispatch = dispatch_of(
                        &self.log,
                        logging_of(Some(&open)).as_ref(),
                        &self.loc.data_dir,
                        &self.out,
                        true,
                        true,
                    );
                    self.lines = Lines(self.dispatch.clone());
                }
            }
            match open.has_verifier() {
                Ok(true) => break open,
                Ok(false) => {}
                Err(e) => return Err(fail(&self.lines, Some(open), &store_text(&e))),
            }
            // A store that can be used and holds no control token is not a failure: setup mode, whose handler opens the store for each
            // request, runs until the owner finishes it, and then the store is checked again (DSRV-START-003).
            drop(open);
            if let Some(ended) = stop_requested(shutdown) {
                return Err(ended);
            }
            let end = run_setup(SetUp {
                lines: &self.lines,
                dispatch: &self.dispatch,
                flags: &self.flags,
                loc: &self.loc,
                timeouts: self.timeouts,
                shutdown,
                app: self.app_handler.clone(),
                notify: self.notices.clone(),
                owner: self.owner.clone(),
            })
            .await;
            match end {
                SetupEnd::End(ended) => return Err(ended),
                SetupEnd::Finished => left_a_mode = true,
            }
            let w = self.at.clone();
            problems = match blocking(move || check_store(&w.opts())).await {
                Ok(Ok(p)) => p,
                Ok(Err(e)) => return Err(crash(&self.lines, &store_text(&e))),
                Err(e) => return Err(crash(&self.lines, &e)),
            };
        };

        if let Some(ended) = stop_requested(shutdown) {
            return Err(ended);
        }
        // The reflection outbox, then the day's backup (DSRV-START-005).
        let l = self.lines.clone();
        let done = blocking(move || {
            if let Err(e) = tracing::dispatcher::with_default(&l.0, || apply_outbox(&mut store)) {
                return Err(store_text(&e));
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
            if let Err(e) = daily_backup(&store, now) {
                l.warn_err(
                    "the day's backup of the settings store could not be taken",
                    &e.message,
                );
            }
            Ok(())
        })
        .await;
        match done {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(crash(&self.lines, &e)),
            Err(e) => return Err(crash(&self.lines, &e)),
        }

        if let Some(ended) = stop_requested(shutdown) {
            return Err(ended);
        }
        let options = self.options();
        match start_in(options, self.owner.clone(), Some(self.loc.layout.clone())).await {
            Ok(handle) => {
                // Told once normal mode's listeners are bound, and only when setup mode or recovery mode ran (DSRV-EMB-008,
                // DSRV-EMB-026).
                if left_a_mode && let Some(queue) = &self.notices {
                    queue.push(Box::new(|notify| notify(RecoveryNotice::Left)));
                }
                Ok(handle)
            }
            Err(StartError::Listen(errors)) => {
                // One `fatal` line for each listener that did not bind (DSRV-PROC-004, DSRV-EMB-006).
                for e in &errors {
                    self.lines.fatal(&e.to_string());
                }
                Err(Started::Failed(StartFailure::binding(errors, "")))
            }
            Err(e) => Err(crash(&self.lines, &e.to_string())),
        }
    }
}

/// Runs `body`, the process's work, and answers its exit status; a panic that reaches it (the panic hook has logged it at `fatal` as the
/// uncaught exception of CFG-LOG-023 and printed it to standard error) ends the process with status 1, as Node ends one with an
/// uncaught exception (DSRV-PROC-011).
// @spec DSRV-PROC-011
pub fn run_to_status(body: impl FnOnce() -> i32) -> i32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).unwrap_or(1)
}

/// A failure that is not the store's refusal: logged at `error` as `fatal` and reported to the caller (DSRV-PROC-004, DSRV-PROC-013).
fn crash(lines: &Lines, err: &str) -> Started {
    tracing::dispatcher::with_default(&lines.0, || tracing::error!(err = %err, "fatal"));
    Started::Failed(StartFailure::of(err))
}

/// A refusal of the start: logged at `fatal` as `the dashboard cannot start: <message>`, the store (when open) closed, and reported to
/// the caller (DSRV-START-002, DSRV-LOC-002, DSRV-LOC-020).
fn fail(lines: &Lines, store: Option<Store>, message: &str) -> Started {
    let why = format!("the dashboard cannot start: {message}");
    lines.fatal(&why);
    drop(store);
    Started::Failed(StartFailure::of(why))
}

/// Whether this process is a test run (DSRV-LOC-001): not armed, or `COHOST_TEST_ENV` set and not empty, or a Rust test harness.
pub(crate) fn process_is_test_run() -> bool {
    let exe = std::env::current_exe().unwrap_or_default();
    test_run_of(armed(), std::env::var_os("COHOST_TEST_ENV"), &exe)
}

/// The locations the start resolves from the ones named (DSRV-LOC-001 to DSRV-LOC-020), for the start and for the reads the caller
/// is offered (DSRV-EMB-010, DSRV-EMB-018).
pub(crate) fn resolve_process_locations(given: Given) -> Result<Locations, String> {
    resolve_locations(
        given,
        process_is_test_run(),
        &std::env::temp_dir(),
        &Surroundings::of_process(),
    )
}
