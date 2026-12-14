//! The library's entry point (DSRV-LAY-002): starts the server from parsed options and returns a handle that reports the bound
//! addresses and the number of LAN pages, and stops it.
use crate::access::{Gate, OwnerKey, UnlockLinks, unlock_base, unlock_line, unlock_url};
use crate::args::DashboardFlags;
use crate::avatar::{AvatarHost, AvatarModels};
use crate::bus::{BusPort, DEFAULT_PREFIX, RedisBus, redis_url_from_env};
use crate::config::Framing;
use crate::embed::{UnlockRefused, Unlocker};
use crate::events::Event;
use crate::feed::{BusReach, Feed, FeedConfig, FeedOptions, IdleStack, QUEUE_CAP};
use crate::heartbeat::Heartbeat;
use crate::listeners::{
    ListenError, ListenerOptions, Listeners, Timeouts, start_listeners_with_app,
};
use crate::locations::{
    Layout, Surroundings, armed, read_only_default, test_run_of, unnamed_location,
};
use crate::logging::{LoggingSettings, Sink, SinkOptions, Stdout, TerminalOut};
use crate::models::ModelLimits;
use crate::relay::{Clock, Relay, RelayDeps, SystemClock};
use crate::routes::{self, App, RunAgain};
use crate::stack::{
    PROBE_MS, StackConfig, StackContext, StackService, StackServiceOptions, store_derivation,
};
use crate::uploads::Uploads;
use crate::urls::service_urls_from_env;
use crate::viewers::{REPLY_TIMEOUT, Viewers};
use crate::ws::FeedState;
use cohost_control::config::is_loopback;
use cohost_control::health::HeartbeatData;
use cohost_control::lock::{LifecycleLock, LockOptions};
use cohost_store::store::{Profile, Store, StoreOptions};
use serde_json::Value;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tracing::Dispatch;
use tracing::instrument::WithSubscriber;

/// Where the server's log entries go.
pub enum Log {
    /// The process's logging sink: standard output and `<data dir>/logs/dashboard.log` (DSRV-PROC-001), installed as the
    /// process's `tracing` output.
    Process,
    /// Another `tracing` dispatcher, for a test or an embedding program.
    Dispatch(Dispatch),
    Off,
}

pub struct Options {
    /// The parsed arguments (DASH-SRV-CTRL-012).
    pub flags: DashboardFlags,
    /// The data directory the settings store lives in; the process's (`COHOST_DATA_DIR` in the test environment) when absent.
    pub data_dir: Option<PathBuf>,
    /// The store's master key file; the default of STORE-KEY-001 when absent.
    pub key_file: Option<PathBuf>,
    /// The LAN listener's address; all interfaces when absent.
    pub lan_host: Option<String>,
    pub timeouts: Timeouts,
    pub log: Log,
    /// The checkout root the UI, the docs, the seed directory and the Compose files are under (the checkout layout); every write goes
    /// to the data directory instead. Without one the installed layout is used, found from the executable, and a start with
    /// `COHOST_TEST_ENV` set is refused (DSRV-RTE-039, DSRV-LOC-003).
    pub root: Option<PathBuf>,
    /// The directory of the built UI; the layout's when absent (DSRV-LOC-024).
    pub ui_dir: Option<PathBuf>,
    /// The directory of the built docs site; the layout's when absent (DSRV-LOC-024, DASH-SRV-DOCS-001).
    pub docs_dir: Option<PathBuf>,
    /// Where the unlock line is written (DASH-SHELL-UNL-001): standard output, never the log.
    pub out: Arc<dyn TerminalOut>,
    /// The feed's wiring: its bus, stack, hooks and queue cap; every part has a default.
    pub feed: FeedConfig,
    /// The relay's clock (DSRV-WS-011); the system's when absent.
    pub clock: Option<Arc<dyn Clock>>,
    /// The stack (DSRV-STK-001): with none the server runs no stack service, probes nothing and starts no process. Only the binary
    /// names the real one (DSRV-STK-002).
    pub stack: Option<StackConfig>,
    /// Withholds the unlock line that normal mode and config recovery mode write to `out` (DASH-SHELL-UNL-001), so that a window
    /// consumes a link that nothing printed; the caller asks for one with `Handle::unlock_link` (DSRV-EMB-001, DSRV-EMB-002).
    pub withhold_unlock_line: bool,
    /// The caller's handler for the paths under `/app/` on the full-surface listener, in normal mode and in config recovery mode
    /// (DSRV-EMB-003, DSRV-EMB-013). None answers those paths 404 (DSRV-EMB-004); the binary supplies none.
    pub app_handler: Option<crate::embed::AppHandler>,
    /// The host helpers (DSRV-HLP-001): the desktop audio helper's program and the runner that starts it. With none the server starts
    /// no process and reports the helper `unavailable`. Only the binary names the real runner (DSRV-HLP-003).
    pub helpers: Option<crate::helpers::HelpersConfig>,
}

#[derive(Debug)]
pub enum StartError {
    /// The settings store could not be opened or read.
    Settings(String),
    /// Each listener that could not bind, with its port and cause (DASH-HOST-003, DSRV-EMB-006).
    Listen(Vec<ListenError>),
    /// No checkout root was named and none may be assumed (DSRV-RTE-039).
    Root(String),
    /// The operating system's random source failed, so no unlock link could be made.
    Random(String),
    /// The operating system's random source failed, so no owner key could be made (DASH-SHELL-OWN-001).
    OwnerKey(String),
    /// The avatar model folder could not be read (DSRV-RTE-084).
    Models(String),
    /// The stack could not be built (DSRV-STK-002).
    Stack(String),
    /// The host helpers could not be built: the program's location or the real runner was refused (DSRV-HLP-002, DSRV-HLP-003).
    Helpers(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Settings(m) => write!(f, "cannot read the settings store: {m}"),
            StartError::Listen(errors) => {
                for (i, e) in errors.iter().enumerate() {
                    if i > 0 {
                        f.write_str("; ")?;
                    }
                    e.fmt(f)?;
                }
                Ok(())
            }
            StartError::Root(m) => f.write_str(m),
            StartError::Random(m) => write!(f, "cannot make an unlock link: {m}"),
            StartError::OwnerKey(m) => write!(f, "cannot make the owner key: {m}"),
            StartError::Models(m) => write!(f, "cannot read the avatar model folder: {m}"),
            StartError::Stack(m) => write!(f, "cannot build the stack: {m}"),
            StartError::Helpers(m) => write!(f, "cannot build the host helpers: {m}"),
        }
    }
}

impl std::error::Error for StartError {}

pub struct Handle {
    stack: Option<(
        Arc<StackService>,
        [crate::stack::Subscription; 3],
        Option<crate::stack::Subscription>,
    )>,
    /// The credentials re-delivery, with a stack only (DSRV-STK-026).
    redeliverer: Option<crate::deliver::Redeliverer>,
    /// Ends the probe loop when the handle is dropped without `stop`.
    _probe: Option<crate::stack::LoopGuard>,
    models: Arc<AvatarModels>,
    listeners: Listeners,
    feed: Feed,
    relay: Relay,
    heartbeat: Heartbeat,
    bus: Arc<dyn BusPort>,
    unlocker: Unlocker,
    /// The host helpers (DSRV-HLP-001), and what kills a running one when the handle is dropped without a stop (DSRV-HLP-006).
    helpers: Arc<crate::helpers::Helpers>,
    _helper: crate::helpers::KillOnDrop,
    /// Asked by a restore or an import that left a store normal mode would not have started on (DSRV-START-024).
    again: RunAgain,
    /// Set when the server stops, so that an unlocker made over it refuses (DSRV-EMB-002).
    ended: Arc<AtomicBool>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
    }
}

impl Handle {
    /// Asks the running server for a fresh one-time unlock link (DSRV-EMB-002).
    // @spec DSRV-EMB-002
    pub fn unlock_link(&self) -> Result<String, UnlockRefused> {
        self.unlocker.link()
    }

    /// Asks the running server for a fresh app link (DSRV-EMB-025): the one way a nonce marked as an app link's is made.
    // @spec DSRV-EMB-025
    pub fn app_link(&self) -> Result<String, UnlockRefused> {
        self.unlocker.app_link()
    }

    /// The request for the start to run again (DSRV-START-024), which `start::Running` waits for beside the shutdown.
    pub fn run_again(&self) -> RunAgain {
        self.again.clone()
    }

    /// The same, as a value the caller can keep and call from where it has no handle.
    pub fn unlocker(&self) -> Unlocker {
        self.unlocker.clone()
    }

    pub fn full_addr(&self) -> SocketAddr {
        self.listeners.full_addr
    }

    pub fn lan_addr(&self) -> SocketAddr {
        self.listeners.lan_addr
    }

    /// The number of LAN pages: open `/ws` and `/avatar/ws` sockets that came through the LAN listener.
    pub fn lan_pages(&self) -> usize {
        self.listeners.lan_pages.count()
    }

    /// The LAN page count as a value the caller can keep and read from where it has no handle (the close rule of an app's window reads it
    /// on the window's own thread).
    pub fn lan_page_counter(&self) -> crate::listeners::LanPages {
        self.listeners.lan_pages.clone()
    }

    /// The avatar model store and the applied view the server built at start (DSRV-RTE-084).
    pub fn models(&self) -> &Arc<AvatarModels> {
        &self.models
    }

    /// The renderer relay.
    pub fn relay(&self) -> &Relay {
        &self.relay
    }

    /// The stack service, when the server was given a stack (DSRV-STK-001).
    pub fn stack(&self) -> Option<&Arc<StackService>> {
        self.stack.as_ref().map(|(s, ..)| s)
    }

    /// The credentials re-delivery, when the server was given a stack (DSRV-STK-026).
    pub fn redeliverer(&self) -> Option<&crate::deliver::Redeliverer> {
        self.redeliverer.as_ref()
    }

    /// The host helpers (DSRV-HLP-001).
    pub fn helpers(&self) -> &Arc<crate::helpers::Helpers> {
        &self.helpers
    }

    /// The live feed, which the stack controller tells of the stack's changes.
    pub fn feed(&self) -> &Feed {
        &self.feed
    }

    /// Stops the server: publishes `stopping` (DSRV-HB-003), ends the feed and drops its sockets without a close frame
    /// (DSRV-WS-008), closes both listeners and then the bus, as the Node server's shutdown does in that order. Unbounded: the
    /// process bounds each phase (`start::shutdown_sequence`, DSRV-PROC-005).
    // @spec DSRV-HB-003, DSRV-WS-008, DSRV-WS-015, DASH-SRV-HTTP-010
    pub async fn stop(self) {
        self.stop_hooks().await;
        self.stop_teardown().await;
        self.stop_bus().await;
    }

    /// The first phase of a shutdown: the `stopping` heartbeat, Node's pre-shutdown hook (DSRV-HB-003).
    pub async fn stop_hooks(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.heartbeat.stop().await;
    }

    /// The second phase: the stack's probe and subscriptions, the relay, both listeners and the feed (DASH-SRV-HTTP-010); a stack
    /// action that is running is neither waited for nor cancelled (DSRV-STK-034). A running host helper is stopped beside them and
    /// the phase ends only once its process has been reaped (DSRV-HLP-006): the one process the server waits for.
    ///
    /// When the caller gives up on this future (the shutdown's bound passed), the listeners' tasks, the relay's sockets and the feed's
    /// tasks are ended with it, so nothing of the server keeps running after the stop was abandoned (DSRV-PROC-015).
    // @spec DSRV-PROC-015, DSRV-HLP-006, DASH-HOST-HELPER-010
    pub async fn stop_teardown(&self) {
        struct Abandon<'a>(&'a Handle, bool);
        impl Drop for Abandon<'_> {
            fn drop(&mut self) {
                if self.1 {
                    self.0.relay.stop();
                    self.0.feed.stop();
                }
            }
        }
        let mut abandon = Abandon(self, true);
        // The helper is stopped before the bus is (the next phase), while the rest of the teardown runs.
        tokio::join!(self.helpers.shutdown(), self.teardown_steps());
        abandon.1 = false;
    }

    async fn teardown_steps(&self) {
        if let Some((stack, [change, progress, log], redelivery)) = &self.stack {
            // No change of the snapshot asks for a run from here on.
            if let Some(redelivery) = redelivery {
                stack.off_change(*redelivery);
            }
            stack.stop().await;
            stack.off_change(*change);
            stack.off_progress(*progress);
            stack.off_log(*log);
        }
        // The relay first: it refuses every later upgrade and drops its sockets (DSRV-WS-015). Then the listeners, so no upgrade is
        // accepted once the feed has stopped, and the feed, which waits for its sockets.
        self.relay.stop();
        self.listeners.stop().await;
        self.relay.drained().await;
        self.feed.stop_and_drain().await;
    }

    /// The last phase: the bus, which sends the acknowledgements its subscriptions have queued first.
    pub async fn stop_bus(&self) {
        self.bus.close().await;
    }
}

/// The configuration the server needs at start.
struct Settings {
    cohost_name: String,
    port: u16,
    lan_port: u16,
    allowed_hosts: Vec<String>,
    logging: Option<Value>,
    uploads: Uploads,
    /// `renderer.model`, `zoom`, `offset_y` and `turn`, which the applied view starts from (DASH-AV-AVR-023).
    renderer: Framing,
    models: ModelLimits,
    /// `desktop_audio.device` and `desktop_audio.autostart`, which the helper's entry shows (DASH-HOST-HELPER-002).
    helper_device: String,
    helper_autostart: bool,
}

// @spec DSRV-LOC-005
fn read_settings(
    data_dir: PathBuf,
    key_file: Option<PathBuf>,
    seed_dir: PathBuf,
) -> Result<(Settings, Store), StartError> {
    let settings_err = |m: String| StartError::Settings(m);
    let mut o = StoreOptions::new(&data_dir);
    o.key_file = key_file;
    // A store this start creates is seeded from the layout's examples (DSRV-LOC-005).
    o.seed_dir = Some(seed_dir);
    o.profile = Profile::Dashboard;
    let store = Store::open(&o).map_err(|e| settings_err(e.message))?;
    let cfg = store.config().map_err(|e| settings_err(e.message))?;
    let dash = &cfg["dashboard"];
    let port = |k: &str| dash[k].as_u64().and_then(|p| u16::try_from(p).ok());
    let settings = Settings {
        cohost_name: cfg["cohost"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        port: port("port").ok_or_else(|| settings_err("dashboard.port is not a port".into()))?,
        lan_port: port("lan_port")
            .ok_or_else(|| settings_err("dashboard.lan_port is not a port".into()))?,
        allowed_hosts: dash["allowed_hosts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|h| h.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        logging: cfg.get("logging").cloned(),
        uploads: Uploads::from_config(&cfg).map_err(settings_err)?,
        renderer: Framing {
            model: cfg["renderer"]["model"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            zoom: cfg["renderer"]["zoom"].as_f64().unwrap_or(f64::NAN),
            offset_y: cfg["renderer"]["offset_y"].as_f64().unwrap_or(f64::NAN),
            turn: cfg["renderer"]["turn"].as_f64().unwrap_or(f64::NAN),
        },
        models: ModelLimits::from_config(&cfg).map_err(settings_err)?,
        helper_device: cfg["desktop_audio"]["device"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        helper_autostart: cfg["desktop_audio"]["autostart"].as_bool().unwrap_or(false),
    };
    Ok((settings, store))
}

/// The checkout root the binary names to the library: the value of `COHOST_TEST_ROOT` when `COHOST_TEST_ENV` is set and not empty and
/// `COHOST_TEST_ROOT` is not empty, and none otherwise, so that outside a test run the variable is ignored (DSRV-RTE-040,
/// DSRV-RTE-041).
// @spec DSRV-RTE-040, DSRV-RTE-041
pub fn root_from_env(
    test_env: Option<std::ffi::OsString>,
    test_root: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    test_env
        .filter(|v| !v.is_empty())
        .and(test_root)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The layout the read-only resources are found in: the checkout layout of the explicit root; else, unless the test environment is
/// set, the installed layout of the executable `exe` (DSRV-LOC-003, DSRV-LOC-023). Without a root the test environment is refused
/// (DSRV-RTE-039): it would name the developer's installed app. The working directory plays no part (DSRV-LOC-025).
// @spec DSRV-RTE-039, DSRV-LOC-003, DSRV-LOC-023
pub fn resolve_layout(
    explicit: Option<PathBuf>,
    test_env: bool,
    exe: &std::path::Path,
) -> Result<Layout, StartError> {
    match explicit {
        Some(root) => Ok(Layout::Checkout { root }),
        None if test_env => Err(StartError::Root(
            "COHOST_TEST_ENV is set but no checkout root was named: refusing to fall back to the installed app's resources; a test \
             must pass the root option, which the binary reads from COHOST_TEST_ROOT"
                .into(),
        )),
        None => crate::locations::installed_layout(exe).map_err(StartError::Root),
    }
}

/// The control setup's start lines, in Node's order: the cleartext warning for a non-loopback `--host` (DASH-SRV-CTRL-003), the
/// `--advanced` warning (DASH-SRV-CTRL-008), then the `service control ready` line. Config recovery mode logs none of them.
// @spec DASH-SRV-CTRL-003, DASH-SRV-CTRL-008
fn log_control_setup(dispatch: &Dispatch, bind: &str, advanced: bool) {
    tracing::dispatcher::with_default(dispatch, || {
        if !is_loopback(bind) {
            tracing::warn!(
                bind = %bind,
                "the dashboard is bound to a non-loopback address: the control token and the session cookie travel in cleartext over plain HTTP; use it on a network you trust, or reach it through an SSH tunnel"
            );
        }
        if advanced {
            tracing::warn!("--advanced: redis/postgres can be stopped from the dashboard");
        }
        tracing::info!(runtime = "compose", bind = %bind, "service control ready");
    });
}

/// Starts the server: reads the settings, builds the logging sink, binds both listeners and logs where it listens.
// @spec DSRV-LOC-006, DSRV-LOC-009, DSRV-LOC-014, DSRV-LAY-002, DSRV-EMB-001, DASH-SRV-HTTP-009, DASH-HOST-001, DASH-HOST-003, DASH-HOST-006, DSRV-PROC-001, DSRV-RTE-003
pub async fn start(options: Options) -> Result<Handle, StartError> {
    // The owner key is made here, once, before the one mode this start runs (DASH-SHELL-OWN-001, DSRV-OWN-001).
    let owner = OwnerKey::generate().map_err(|e| StartError::OwnerKey(e.to_string()))?;
    start_with_owner(options, owner).await
}

/// `start` with the run's owner key, which a start that ran another mode first made before it (DSRV-OWN-001): an owner session made in
/// that mode is valid in this one.
// @spec DSRV-OWN-001
pub async fn start_with_owner(options: Options, owner: OwnerKey) -> Result<Handle, StartError> {
    start_in(options, owner, None).await
}

/// `start_with_owner` over the layout `resolved` when the caller has already resolved it, as the start path has before it opened
/// anything (DSRV-LOC-023): the server then resolves no layout of its own.
pub(crate) async fn start_in(
    options: Options,
    owner: OwnerKey,
    resolved: Option<Layout>,
) -> Result<Handle, StartError> {
    // A process that `main` of the binary did not arm is a test run, whatever its environment says: it resolves no default location
    // that would reach the developer's own settings store, master key or workspace (DSRV-LOC-006, DSRV-LOC-007).
    let test_run = test_run_of(
        armed(),
        std::env::var_os("COHOST_TEST_ENV"),
        &std::env::current_exe().unwrap_or_default(),
    );
    unnamed_location(
        test_run,
        options.root.as_deref(),
        options.data_dir.as_deref(),
        options.key_file.as_deref(),
    )
    .map_err(|what| {
        StartError::Root(format!(
            "this is a test run and the {what} was not named: the server resolves no default location, so a test names every one"
        ))
    })?;
    crate::locations::unnamed_bus(
        test_run,
        options.feed.bus.is_some(),
        options.feed.redis_url.is_some(),
    )
    .map_err(|what| {
        StartError::Root(format!(
            "this is a test run and the {what} was not named: the server takes no default Redis address, so a test names its bus or its Redis URL"
        ))
    })?;
    let layout = match resolved {
        Some(layout) => layout,
        None => resolve_layout(
            options.root,
            test_run,
            &std::env::current_exe().unwrap_or_default(),
        )?,
    };
    // The host helpers, when the options carry them: the program's place and the runner are settled before anything is opened, so a
    // refusal (DSRV-HLP-002, DSRV-HLP-003) ends the start with nothing started.
    let helper_stop_wait = options.helpers.as_ref().and_then(|h| h.stop_wait);
    let helper = match &options.helpers {
        None => None,
        Some(config) => {
            let program = crate::locations::helper_program(
                config.program.as_deref(),
                test_run,
                &layout,
                &std::env::temp_dir(),
                &Surroundings::of_process(),
            )
            .map_err(StartError::Helpers)?;
            let runner = (config.make)(program.as_deref()).map_err(StartError::Helpers)?;
            program.zip(runner)
        }
    };
    let checkout = Surroundings::of_process().checkout;
    let ui_dir = read_only_default(
        options.ui_dir,
        test_run,
        "UI directory",
        &layout.ui_dir(),
        checkout.as_deref(),
    )
    .map_err(StartError::Root)?;
    let docs_dir = read_only_default(
        options.docs_dir,
        test_run,
        "docs directory",
        &layout.docs_dir(),
        checkout.as_deref(),
    )
    .map_err(StartError::Root)?;
    let data_dir = match options.data_dir {
        Some(d) => d,
        None => cohost_config::paths::data_dir().map_err(|e| StartError::Settings(e.message))?,
    };
    let key_file = options.key_file.clone();
    let stack_key_file = options.key_file;
    let dir = data_dir.clone();
    let seed_dir = layout.seed_dir();
    let models_data_dir = data_dir.clone();
    let (settings, store) =
        tokio::task::spawn_blocking(move || read_settings(dir, key_file, seed_dir))
            .await
            .map_err(|e| StartError::Settings(e.to_string()))??;
    let dispatch = match options.log {
        Log::Dispatch(d) => d,
        Log::Off => crate::logging::silent_dispatch(),
        Log::Process => {
            let sink = Sink::new(SinkOptions::new(
                "dashboard",
                LoggingSettings::from_section(settings.logging.as_ref()),
                data_dir,
                Arc::new(Stdout),
            ));
            sink.install();
            sink.dispatch()
        }
    };
    tracing::dispatcher::with_default(&dispatch, crate::urls::warn_unusable_from_env);
    let bind = options
        .flags
        .host
        .clone()
        .unwrap_or_else(|| "127.0.0.1".to_string());
    log_control_setup(&dispatch, &bind, options.flags.advanced);
    let store = Arc::new(Mutex::new(store));
    // The stack, when the options carry one: its controller is built before anything runs, so a refusal (DSRV-STK-002) ends the start
    // with nothing started. The feed's bus state reaches the service through a cell filled once the feed exists.
    let feed_cell: Arc<OnceLock<Feed>> = Arc::new(OnceLock::new());
    let bus_cell: crate::stack::BusCell = Arc::new(OnceLock::new());
    let service_cell: crate::stack::ServiceCell = Arc::new(OnceLock::new());
    let mut stack_ops: Option<Arc<dyn crate::stack::StackOps>> = None;
    let stack = match options.stack {
        None => None,
        Some(config) => {
            let given = config.env.clone();
            let env = given.unwrap_or_else(|| crate::stack::lossy_env(std::env::vars_os()));
            let ctx = StackContext {
                layout: layout.clone(),
                read: crate::stack::read_of(store.clone()),
                env,
                data_dir: models_data_dir.clone(),
                key_file: stack_key_file,
                advanced: options.flags.advanced,
                bus: bus_cell.clone(),
                service: service_cell.clone(),
            };
            let ops = (config.make)(&ctx).map_err(StartError::Stack)?;
            let cell = feed_cell.clone();
            let service = StackService::new(StackServiceOptions {
                bus: Arc::new(move || cell.get().map_or(BusReach::Connected, |f| f.bus_state())),
                lock: Some(Arc::new(LifecycleLock::new(LockOptions {
                    by: "dashboard".into(),
                    dir: models_data_dir.clone(),
                    pid: None,
                    alive: None,
                    now: None,
                }))),
                pid: None,
                derive: Some(store_derivation(store.clone())),
                probe: config.probe.unwrap_or(Duration::from_millis(PROBE_MS)),
                now: config.now,
            });
            // A reflect's personality outbox is applied on this server's own store, under its data directory (DSRV-STK-040).
            service.apply_outbox_with(crate::stack::outbox_after_reflect(
                store.clone(),
                bus_cell.clone(),
                dispatch.clone(),
            ));
            let _ = service_cell.set(Arc::downgrade(&service));
            stack_ops = Some(ops.clone());
            service.attach(ops);
            Some(service)
        }
    };
    // The model folder lives under the data directory this start was given, never under a default lookup (DSRV-RTE-077); the sweep, the
    // listing and the applied view's start come before anything listens, and a folder that cannot be read fails the start (DSRV-RTE-084).
    let models = Arc::new(AvatarModels::new(&models_data_dir, settings.models));
    models
        .start(&settings.renderer)
        .with_subscriber(dispatch.clone())
        .await
        .map_err(|e| {
            StartError::Models(match e {
                crate::routes::Fail::Error(text) => text,
                other => format!("{other:?}"),
            })
        })?;
    // The credentials re-delivery exists only with a stack (DSRV-STK-026); the real delivery is the stack's own, built where the real
    // executor is (DSRV-STK-002).
    let redeliverer = match (&stack, stack_ops) {
        (Some(service), Some(ops)) => Some(crate::deliver::Redeliverer::over_stack(
            service,
            ops,
            dispatch.clone(),
        )),
        _ => None,
    };
    // The bus, the dashboard's own heartbeat (`starting` now) and the feed, which seeds and follows the bus in the background; they
    // keep trying while Redis is down (DASH-SRV-HTTP-012).
    let (bus, heartbeat, feed, viewers, redis_url) =
        tracing::dispatcher::with_default(&dispatch, || {
            let feed_config = options.feed;
            // The Redis URL the bus is built with, which a host helper is handed for its own registration (DSRV-HLP-005).
            let redis_url = feed_config.redis_url.unwrap_or_else(redis_url_from_env);
            let bus: Arc<dyn BusPort> = feed_config
                .bus
                .unwrap_or_else(|| Arc::new(RedisBus::new(&redis_url, DEFAULT_PREFIX)));
            let heartbeat = Heartbeat::start(bus.clone());
            let mut feed_options = FeedOptions::new(bus.clone());
            feed_options.stack = match &stack {
                Some(s) => s.clone(),
                None => feed_config.stack.unwrap_or_else(|| Arc::new(IdleStack)),
            };
            // The viewers client sees every reply first; a hook the caller supplied sees it after (DSRV-RTE-009).
            let viewers = Viewers::new(bus.clone(), REPLY_TIMEOUT);
            feed_options.hooks = feed_config.hooks;
            let own = viewers.hook();
            feed_options.hooks.viewers_reply =
                Some(match feed_options.hooks.viewers_reply.take() {
                    Some(theirs) => Arc::new(move |e: &Event| {
                        own(e);
                        theirs(e);
                    }),
                    None => own,
                });
            // The relay takes the driver of each `avatar.state` the feed sees, before a hook the caller supplied (DASH-AV-AVR-020).
            let relay = Relay::new(RelayDeps {
                bus: bus.clone(),
                applied: models.applied.clone(),
                clock: options.clock.unwrap_or_else(|| SystemClock::new()),
            });
            let observer = relay.clone();
            feed_options.hooks.avatar_state = Some(match feed_options.hooks.avatar_state.take() {
                Some(theirs) => Arc::new(move |driver: &str| {
                    observer.observe_state(driver);
                    theirs(driver);
                }),
                None => Arc::new(move |driver: &str| observer.observe_state(driver)),
            });
            // Every heartbeat, seeded and live, reaches the re-delivery, before a hook the caller supplied.
            if let Some(redeliverer) = redeliverer.clone() {
                feed_options.hooks.heartbeat = Some(match feed_options.hooks.heartbeat.take() {
                    Some(theirs) => Arc::new(move |hb: &HeartbeatData| {
                        redeliverer.observe(hb);
                        theirs(hb);
                    }),
                    None => Arc::new(move |hb: &HeartbeatData| redeliverer.observe(hb)),
                });
            }
            let queue_cap = feed_config.queue_cap.unwrap_or(QUEUE_CAP);
            let feed = Feed::new(feed_options);
            let _ = feed_cell.set(feed.clone());
            let seeding = feed.clone();
            let first = redeliverer.clone();
            tokio::spawn(
                async move {
                    seeding.start().await;
                    // The first run waits for the seed, so a unit already ready is skipped; a server stopped meanwhile makes none
                    // (DSRV-STK-027).
                    if let Some(redeliverer) = first
                        && !*seeding.stopped().borrow()
                    {
                        redeliverer.start().await;
                    }
                }
                .with_subscriber(dispatch.clone()),
            );
            (bus, heartbeat, (feed, queue_cap, relay), viewers, redis_url)
        });
    let (feed, queue_cap, relay) = feed;
    let _ = bus_cell.set(bus.clone());
    let again = RunAgain::new();
    let helpers = crate::helpers::Helpers::new(crate::helpers::HelpersSetup {
        configured: helper,
        store: store.clone(),
        cwd: models_data_dir.clone(),
        redis_url,
        prefix: DEFAULT_PREFIX.to_string(),
        feed: feed.clone(),
        dispatch: dispatch.clone(),
        device: settings.helper_device,
        autostart: settings.helper_autostart,
        stop_wait: helper_stop_wait.unwrap_or(crate::helpers::STOP_WAIT),
    });
    let app = Arc::new(App {
        helpers: helpers.clone(),
        stack: stack.clone(),
        gate: Gate::new(store.clone(), owner),
        links: UnlockLinks::new(),
        ui_dir,
        installed: layout.checkout().is_none(),
        docs_dir,
        cohost_name: settings.cohost_name,
        store,
        advanced: options.flags.advanced,
        urls: service_urls_from_env(),
        feed: feed.clone(),
        voice_url: crate::urls::voice_url_from_env(),
        upstream: crate::upstream::Upstream::default(),
        uploads: settings.uploads,
        data_dir: models_data_dir.clone(),
        viewers,
        bus: bus.clone(),
        host: match &stack {
            Some(s) => Arc::new(AvatarHost::with_stack(models.clone(), s.clone())),
            None => Arc::new(AvatarHost::new(models.clone())),
        },
        models: models.clone(),
        secret_hooks: crate::secrets::no_hooks(),
        busy_wait: crate::storewrite::timer_wait(),
        again: again.clone(),
    });
    let router = routes::router(app.clone())
        .layer(axum::Extension(FeedState {
            feed: feed.clone(),
            queue_cap,
        }))
        .layer(axum::Extension(relay.clone()));
    let listeners = match start_listeners_with_app(
        ListenerOptions {
            router,
            bind: bind.clone(),
            port: settings.port,
            lan_port: settings.lan_port,
            lan_host: options.lan_host,
            allowed_hosts: settings.allowed_hosts,
            timeouts: options.timeouts,
        },
        options.app_handler.clone(),
    )
    .with_subscriber(dispatch.clone())
    .await
    {
        Ok(l) => l,
        Err(e) => {
            heartbeat.stop().await;
            relay.stop();
            feed.stop();
            bus.close().await;
            return Err(StartError::Listen(e));
        }
    };
    // Both listeners listen: the heartbeat is `ready` (DSRV-HB-002), and the stack probes (DASH-HOST-STACK-007).
    heartbeat.ready();
    let stack = stack.map(|s| {
        let told = feed.clone();
        let change = s.on_change(Arc::new(move |_| told.stack_changed()));
        let told = feed.clone();
        let progress = s.on_progress(Arc::new(move |p| told.stack_progress(p.clone())));
        let told = feed.clone();
        let log = s.on_log(Arc::new(move |m| told.stack_log(m.clone())));
        // Every change of the stack's snapshot (a container restarted by Docker) asks for a re-delivery (DSRV-STK-029).
        let redelivery = redeliverer
            .clone()
            .map(|r| s.on_change(Arc::new(move |_| r.ask())));
        s.start();
        (s, [change, progress, log], redelivery)
    });
    let ip = listeners.full_addr.ip();
    let host = if ip.is_ipv6() {
        format!("[{ip}]")
    } else {
        ip.to_string()
    };
    let url = format!("http://{host}:{}", listeners.full_addr.port());
    let lan_port = listeners.lan_addr.port();
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::info!(
            url = %url,
            lanPort = u64::from(lan_port),
            "dashboard online: {url} (full surface), LAN listener (sink) on port {lan_port}"
        );
    });
    // The first unlock line of the process, on standard output alone and never through the log (DASH-SHELL-UNL-001).
    let base = unlock_base(&bind, listeners.full_addr.port());
    app.links.set_base(base.clone());
    // No nonce is made for a line that is withheld when nothing opens it: the caller asks for its own link (DSRV-EMB-001).
    let nonce = if options.withhold_unlock_line {
        None
    } else {
        match app.links.issue() {
            Ok(n) => Some(n),
            Err(e) => {
                heartbeat.stop().await;
                relay.stop();
                listeners.stop().await;
                relay.drained().await;
                feed.stop_and_drain().await;
                bus.close().await;
                return Err(StartError::Random(e.to_string()));
            }
        }
    };
    if let Some(nonce) = &nonce
        && !options.withhold_unlock_line
    {
        options
            .out
            .write(&format!("{}\n", unlock_line(&base, nonce)));
    }
    let withheld = options.withhold_unlock_line;
    tracing::dispatcher::with_default(&dispatch, || {
        if withheld {
            tracing::info!(
                "the dashboard is locked: paste the control token from your password manager when the page asks"
            );
        } else {
            tracing::info!(
                "the dashboard is locked: open the unlock link printed in this terminal, or paste the control token from your password manager when the page asks"
            );
        }
    });
    let _probe = stack.as_ref().map(|(s, ..)| s.guard());
    // Normal operation has started: the helper starts with it when `desktop_audio.autostart` says so, and a start that is refused or
    // fails is a warning and never a failed start of the server (DASH-HOST-HELPER-008).
    {
        let helpers = helpers.clone();
        tokio::spawn(async move { helpers.autostart().await }.with_subscriber(dispatch.clone()));
    }
    let ended = Arc::new(AtomicBool::new(false));
    let unlocker = {
        let (app, flag, base) = (Arc::downgrade(&app), ended.clone(), base.clone());
        let (counted, counted_flag) = (app.clone(), ended.clone());
        let (redeem_app, revoke_app) = (app.clone(), app.clone());
        // A fresh link of either kind: an ordinary one, or an app link's marked nonce (DSRV-EMB-025).
        let make = move |app_link: bool| {
            let app = app
                .upgrade()
                .filter(|_| !flag.load(Ordering::SeqCst))
                .ok_or(UnlockRefused::Ended)?;
            let nonce = if app_link {
                app.links.issue_app()
            } else {
                app.links.issue()
            }
            .map_err(|e| UnlockRefused::Random(e.to_string()))?;
            // The run may have ended while the nonce was made: no link is handed out then, and the nonce is dropped.
            if flag.load(Ordering::SeqCst) {
                app.links.revoke(&nonce);
                return Err(UnlockRefused::Ended);
            }
            Ok(unlock_url(&base, &nonce))
        };
        let make_app = make.clone();
        Unlocker::new(
            move || make(false),
            move || make_app(true),
            move || {
                counted
                    .upgrade()
                    .filter(|_| !counted_flag.load(Ordering::SeqCst))
                    .map_or(0, |a| a.links.unused())
            },
            {
                let app = redeem_app;
                move |link: &str| {
                    app.upgrade().is_some_and(|a| {
                        crate::access::nonce_of_link(link).is_some_and(|n| a.links.redeemed(n))
                    })
                }
            },
            {
                let app = revoke_app;
                move |link: &str| {
                    if let (Some(a), Some(n)) = (app.upgrade(), crate::access::nonce_of_link(link))
                    {
                        a.links.revoke(n);
                    }
                }
            },
        )
    };
    Ok(Handle {
        _helper: crate::helpers::KillOnDrop(helpers.clone()),
        helpers,
        unlocker,
        again,
        ended,
        stack,
        redeliverer,
        _probe,
        models,
        listeners,
        feed,
        relay,
        heartbeat,
        bus,
    })
}
