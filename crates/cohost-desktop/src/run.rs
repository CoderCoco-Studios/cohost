//! The app's whole life as one function, `run` (DESK-PROC-001 to -021, DESK-WIN-*, DESK-UNL-*, DESK-HEAD-*, DESK-WV-*): `main` of a later slice
//! arms the process, builds real `Deps` and calls it. Every outside effect is a value of `Deps`, so a test runs the app against a fake window,
//! a fake opener, captured standard streams and a temporary site.
//!
//! # Runtime and threads
//!
//! `run` is an `async fn` that runs on the tokio runtime of its caller, which must be a multi-thread runtime that stays alive until `run`
//! returns: the dashboard server's tasks run on it, and so does every blocking call. `run` does not block the thread that polls it. Every call
//! into the window (`shell::Window`) is made on the runtime's blocking pool, so a GUI toolkit whose event loop owns the main thread runs the
//! runtime on other threads and the window's thread is never waited on from a runtime worker.
//!
//! # Start, in order
//!
//! 1. Parse the arguments; a bad one writes the usage to standard error and ends with status 2 before the store is opened or anything binds.
//! 2. Read the stored `dashboard.port` read-only (the schema default when it cannot be read).
//! 3. Probe the port at the address of `--host`. A running app answers: ask it to raise its window and end with its status (0 on 204).
//! 4. Make the raise nonce and write its file (a warning when it cannot be written), before any listener binds.
//! 5. Start the server with its unlock line withheld, this crate's handler for `/app/` and a shutdown whose first act is to delete the nonce file.
//! 6. When the first mode is ready, try the window once (`session::Session` decides what follows).
//!
//! # Stop, in order
//!
//! 1. A window close the library allows, or a signal, asks the library's shutdown; that runs the hook of step 5, which deletes the nonce file
//!    (when it still holds this process's nonce) while the listeners are still held, and starts the clock of `Deps::stop_limit`.
//! 2. The library stops the server and tells which signal ended the run.
//! 3. The status is `lifecycle::exit_status`; a stop that does not end within the limit is status 1.
//!
//! After the stop began the loop ignores the window: it prints nothing, calls no `Window` method but `close`, and never waits for one.

use crate::args::{USAGE, USAGE_STATUS, parse_args};
use crate::instance::{ask_to_raise, probe};
use crate::lifecycle::{
    BindFailure, CloseAction, DIALOG_DEFAULT, DialogAnswer, DialogOutcome, StartPlan, Stop,
    exit_status, on_close, on_dialog, plan_start,
};
use crate::nonce::{Held, publish};
use crate::opener::{Opener, open_in_browser};
use crate::policy::{Navigation, Policy};
use crate::routes::{WindowRaiser, app_handler};
use crate::session::{Action, Input, Session};
use crate::shell::{
    CloseAnswer, CloseDialog, NavigationAnswer, NewWindowAnswer, Window, WindowEvents,
    WindowFactory,
};
use crate::window::{shown_address, webview_directory, window_url};
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::embed::{
    RecoveryNotice, RecoveryNotify, Signal, UnlockRefused, Unlocker, resolve_data_dir, stored_port,
};
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::listeners::{LanPages, Timeouts};
use cohost_dashboard::locations::Given;
use cohost_dashboard::logging::TerminalOut;
use cohost_dashboard::start::{
    Shutdown, ShutdownTrigger, StackFactory, StartOptions, Started, start_dashboard,
};
use cohost_dashboard::{Log, Options};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Everything outside the process that `run` touches, injected. `main` builds the real ones; a test builds fakes and a temporary site.
pub struct Deps {
    /// The port to probe when the stored one cannot be read: `main` passes the settings schema's default
    /// (`instance::schema_default_port`), a test an OS-assigned free port, so that no test touches a default port.
    pub default_port: u16,
    /// The locations the library resolves the store, the key, the data directory and the built UI and docs from (DESK-PROC-019).
    pub given: Given,
    /// The environment the server reads `CONTROL_TOKEN` from; the process's when `None`.
    pub env: Option<BTreeMap<String, String>>,
    /// The LAN listener's address; all interfaces when `None`.
    pub lan_host: Option<String>,
    /// Where the server's log goes.
    pub log: Log,
    /// The feed's bus; a test run names one.
    pub feed: FeedConfig,
    /// The stack of the server; `None` runs none (a test).
    pub stack: Option<StackFactory>,
    /// The host helpers of the server (dashboard-server DSRV-HLP-001); `None` runs none (a test).
    pub helpers: Option<cohost_dashboard::helpers::HelpersConfig>,
    /// Makes the window, or fails (`shell::no_window_layer` in the windowless build).
    pub window: WindowFactory,
    /// Opens an address in the owner's browser.
    pub opener: Arc<dyn Opener>,
    /// Standard output: the unlock line and nothing else the app writes.
    pub stdout: Arc<dyn TerminalOut>,
    /// Standard error: usage, bind failures, warnings and errors.
    pub stderr: Arc<dyn TerminalOut>,
    /// The app's log: the warnings are written here as well as to standard error.
    pub log_warn: Arc<dyn Fn(&str) + Send + Sync>,
    /// What ends the run, and the trigger that asks for it: the library's `Shutdown::os_and_manual` in `main`.
    pub shutdown: (Shutdown, ShutdownTrigger),
    /// The most the probe and the raise request wait (2 seconds, `lifecycle::PROBE_TIMEOUT_MS`).
    pub probe_limit: Duration,
    /// The most the app waits for the server to stop (10 seconds, `lifecycle::STOP_TIMEOUT_SECS`).
    pub stop_limit: Duration,
}

/// What reaches the run loop.
enum Event {
    Notice(RecoveryNotice),
    /// The shutdown was asked for and nothing has been closed yet.
    StopBegan,
    /// The user closed the window while LAN pages are connected and the library cancelled the close: ask first.
    AskClose(usize),
    Dialog(DialogAnswer),
    /// A link to another origin the window must not open itself.
    Browser(String),
    WindowEnded,
    Attempt(Result<Arc<dyn Window>, String>),
    /// A load of the open window failed (`unredeemed`: its unlock link was not redeemed); `generation` is the number of its `Action::Load`.
    LoadFailed {
        generation: u64,
        cause: String,
        unredeemed: bool,
    },
}

/// The window the handler of `/app/` raises, set once the window is open and cleared when the app runs without one.
struct Raiser {
    window: Mutex<Option<Arc<dyn Window>>>,
    runtime: tokio::runtime::Handle,
    /// The app is stopping: no raise reaches the window.
    stopped: Arc<AtomicBool>,
}

impl Raiser {
    fn set(&self, window: Option<Arc<dyn Window>>) {
        if let Ok(mut w) = self.window.lock() {
            *w = window;
        }
    }
}

impl WindowRaiser for Raiser {
    fn raise(&self) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let window = self.window.lock().ok().and_then(|w| w.clone());
        if let Some(w) = window {
            drop(self.runtime.spawn_blocking(move || w.raise()));
        }
    }
}

/// What the window's events and the run loop share.
struct Shared {
    /// The directory the webview keeps its storage in (DESK-WV-007), or why the data directory cannot be resolved.
    webview_dir: Result<PathBuf, String>,
    policy: Mutex<Option<Policy>>,
    lan: Mutex<Option<LanPages>>,
    /// The shutdown was asked for: the window's end is no fallback, and a close is allowed.
    stopping: Arc<AtomicBool>,
    /// The app is closing because of the user's close of the window.
    closing: AtomicBool,
    dialog_open: AtomicBool,
    /// The window was closed by the app: a load that was queued and has not called the window yet does not (no call but `close` after it).
    window_closed: AtomicBool,
    trigger: ShutdownTrigger,
    events: UnboundedSender<Event>,
    /// The page address and the unlocker of the mode that holds now, read by a window attempt that was planned for an earlier mode.
    current: Mutex<Current>,
    /// Told whenever `current` changes and when the stop begins.
    changed: Condvar,
}

/// The mode that holds, as far as a window attempt needs it.
#[derive(Default)]
struct Current {
    address: String,
    unlocker: Option<Unlocker>,
    /// Counts the changes.
    version: u64,
}

/// The most a window attempt waits for the mode that follows one that ended before it could open (DESK-WIN-001).
const MODE_WAIT: Duration = Duration::from_secs(10);

impl Shared {
    fn set_unlocker(&self, unlocker: Unlocker) {
        if let Ok(mut c) = self.current.lock() {
            c.unlocker = Some(unlocker);
            c.version += 1;
        }
        self.changed.notify_all();
    }

    fn set_address(&self, address: &str) {
        if let Ok(mut c) = self.current.lock() {
            c.address = address.to_string();
            c.version += 1;
        }
        self.changed.notify_all();
    }

    /// The URL the window's first load is to name and the link it holds, from the mode that holds now (DESK-WIN-001, DESK-UNL-001): a fresh
    /// app link, made in process, in every mode. A mode that ended before the attempt got here is waited out, a bounded time, for the one
    /// that follows. Blocking.
    fn first_url(&self) -> Result<(String, Option<String>, Option<Unlocker>), String> {
        let started = std::time::Instant::now();
        loop {
            let (address, unlocker, version) = {
                let c = self.current.lock().map_err(|e| e.to_string())?;
                (c.address.clone(), c.unlocker.clone(), c.version)
            };
            match unlocker.as_ref().map(Unlocker::app_link) {
                Some(Err(UnlockRefused::Ended))
                    if !self.stopping.load(Ordering::SeqCst) && started.elapsed() < MODE_WAIT =>
                {
                    let c = self.current.lock().map_err(|e| e.to_string())?;
                    let _ = self
                        .changed
                        .wait_timeout_while(c, MODE_WAIT.saturating_sub(started.elapsed()), |c| {
                            c.version == version && !self.stopping.load(Ordering::SeqCst)
                        })
                        .map_err(|e| e.to_string())?;
                }
                other => {
                    let (url, link) = url_from(&address, other)?;
                    return Ok((url, link, unlocker));
                }
            }
        }
    }

    fn lan_pages(&self) -> usize {
        self.lan
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(LanPages::count))
            .unwrap_or(0)
    }

    fn decide(&self, target: &str, new_window: bool) -> Navigation {
        let policy = self.policy.lock();
        match policy.as_deref() {
            Ok(Some(p)) if new_window => p.new_window(target),
            Ok(Some(p)) => p.decide(target),
            _ => Navigation::Drop,
        }
    }

    fn close_for_good(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.trigger.fire();
    }
}

/// The window's side of the conversation: the library's answers, given at once and on the window's own thread.
struct Handler(Arc<Shared>);

impl WindowEvents for Handler {
    // @spec DESK-WIN-002, DESK-WIN-003, DESK-LAY-008
    fn on_close_requested(&self) -> CloseAnswer {
        if self.0.stopping.load(Ordering::SeqCst) {
            return CloseAnswer::Allow;
        }
        let pages = self.0.lan_pages();
        match on_close(pages) {
            CloseAction::Stop => {
                self.0.close_for_good();
                CloseAnswer::Allow
            }
            CloseAction::AskFirst => {
                if !self.0.dialog_open.swap(true, Ordering::SeqCst) {
                    let _ = self.0.events.send(Event::AskClose(pages));
                }
                CloseAnswer::Cancel
            }
        }
    }

    // @spec DESK-WV-001, DESK-WV-004, DESK-LAY-008
    fn on_navigation(&self, address: &str) -> NavigationAnswer {
        match self.0.decide(address, false) {
            Navigation::Stay => NavigationAnswer::Allow,
            Navigation::Browser(a) => {
                let _ = self.0.events.send(Event::Browser(a));
                NavigationAnswer::Deny
            }
            Navigation::Drop => NavigationAnswer::Deny,
        }
    }

    // @spec DESK-WV-006, DESK-LAY-008
    fn on_new_window(&self, address: &str) -> NewWindowAnswer {
        match self.0.decide(address, true) {
            Navigation::Stay => NewWindowAnswer::NavigateHere(address.trim().to_string()),
            Navigation::Browser(a) => {
                let _ = self.0.events.send(Event::Browser(a));
                NewWindowAnswer::Deny
            }
            Navigation::Drop => NewWindowAnswer::Deny,
        }
    }

    // @spec DESK-HEAD-006, DESK-LAY-008
    fn on_ended(&self) {
        if !self.0.stopping.load(Ordering::SeqCst) && !self.0.closing.load(Ordering::SeqCst) {
            let _ = self.0.events.send(Event::WindowEnded);
        }
    }
}

/// Removes the link and its nonce from a cause, so that a warning names the cause and never the link.
fn without_link(cause: &str, link: &str) -> String {
    let mut text = cause.replace(link, "<unlock link>");
    if let Some(nonce) = cohost_dashboard::access::nonce_of_link(link) {
        text = text.replace(nonce, "<nonce>");
    }
    text
}

/// The URL a window is to load and the link it holds (DESK-UNL-001, DESK-UNL-006, DESK-UNL-008): a fresh app link from the unlocker of
/// the mode that holds, whatever the mode. Only a mode that ended (`Ended`) gives the page's address; the session loads a link when the
/// next mode is reported.
fn url_for(address: &str, unlocker: Option<&Unlocker>) -> Result<(String, Option<String>), String> {
    url_from(address, unlocker.map(Unlocker::app_link))
}

fn url_from(
    address: &str,
    answer: Option<Result<String, UnlockRefused>>,
) -> Result<(String, Option<String>), String> {
    match answer {
        Some(Ok(link)) => Ok((link.clone(), Some(link))),
        Some(Err(UnlockRefused::Random(e))) => Err(e),
        _ => Ok((address.to_string(), None)),
    }
}

/// Whether the server reports `link` redeemed after the load; when it does not, the link is revoked and the cause says so (DESK-UNL-005).
fn check_redeemed(unlocker: &Unlocker, link: &str) -> Result<(), String> {
    if unlocker.redeemed(link) {
        return Ok(());
    }
    unlocker.revoke(link);
    Err("the webview did not redeem the unlock link, so it holds no session".to_string())
}

/// One attempt to open the window (DESK-WIN-001, DESK-UNL-001, DESK-UNL-003, DESK-UNL-005): make it, open it on a fresh app link, and ask
/// the server whether the link was redeemed, which the owner cookie alone counts as where the mode can make no session. The window is
/// closed on every failure. Blocking.
fn attempt(
    factory: &WindowFactory,
    shared: &Shared,
    events: Arc<dyn WindowEvents>,
) -> Result<Arc<dyn Window>, String> {
    let directory = shared.webview_dir.clone()?;
    let window = factory(&directory).map_err(|e| e.0)?;
    let (url, link, unlocker) = shared.first_url()?;
    let opened = window.open(&url, events).map_err(|e| match &link {
        Some(l) => without_link(&e.0, l),
        None => e.0,
    });
    let checked = opened.and_then(|()| match (&unlocker, &link) {
        (Some(u), Some(l)) => check_redeemed(u, l),
        _ => Ok(()),
    });
    match checked {
        Ok(()) => Ok(window),
        Err(cause) => {
            if let (Some(u), Some(l)) = (&unlocker, &link) {
                u.revoke(l);
            }
            window.close();
            Err(cause)
        }
    }
}

/// How a load of the open window failed.
struct LoadFault {
    cause: String,
    /// The load carried an unlock link and the server does not report it redeemed (DESK-UNL-007).
    unredeemed: bool,
}

/// Loads a fresh app link of a new mode in the open window, checked for redemption. A link the server does not report redeemed is
/// revoked, whatever the load answered. Blocking.
fn load(window: &dyn Window, address: &str, unlocker: Option<Unlocker>) -> Result<(), LoadFault> {
    let (url, link) = url_for(address, unlocker.as_ref()).map_err(|cause| LoadFault {
        cause,
        unredeemed: false,
    })?;
    let loaded = window.load(&url).map_err(|e| match &link {
        Some(l) => without_link(&e.0, l),
        None => e.0,
    });
    let redeemed = match (&unlocker, &link) {
        (Some(u), Some(l)) => check_redeemed(u, l),
        _ => Ok(()),
    };
    match (loaded, redeemed) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(cause), Err(_)) | (Ok(()), Err(cause)) => Err(LoadFault {
            cause,
            unredeemed: true,
        }),
        (Err(cause), Ok(())) => Err(LoadFault {
            cause,
            unredeemed: false,
        }),
    }
}

fn exit_of(signal: Option<Signal>, clean: bool) -> i32 {
    let stop = match signal {
        Some(s) => Stop::Signal(s.number()),
        None => Stop::WindowClosed,
    };
    exit_status(stop, clean)
}

/// The app's address of the one listener of recovery mode or setup mode, as the window shows it.
fn recovery_url(address: std::net::SocketAddr) -> String {
    window_url(Some(&address.ip().to_string()), address.port())
}

/// The whole life of the app; the status is the process's exit status.
///
/// `run` never waits for a `Window` call: each is made on the blocking pool and its answer comes back as an event, so a call that never
/// returns (a close dialog nobody answers) cannot keep `run` from returning, within `Deps::stop_limit` of a stop. Such a call may still be
/// blocked when `run` returns. What `main` must do then: shut the runtime down without waiting for its blocking tasks
/// (`Runtime::shutdown_background`, not a drop that joins them), end the GUI event loop (which destroys the window), and exit with the status.
// @spec DESK-PROC-001, DESK-PROC-002, DESK-PROC-003, DESK-PROC-004, DESK-PROC-005, DESK-PROC-007, DESK-PROC-009, DESK-PROC-010, DESK-PROC-011
// @spec DESK-PROC-014, DESK-PROC-015, DESK-PROC-016, DESK-PROC-018, DESK-PROC-019, DESK-PROC-021
// @spec DESK-LAY-004, DESK-WIN-001, DESK-WIN-002, DESK-WIN-003, DESK-WIN-004, DESK-WIN-005, DESK-WIN-006
// @spec DESK-UNL-001, DESK-UNL-002, DESK-UNL-003, DESK-UNL-004, DESK-UNL-005, DESK-UNL-006, DESK-UNL-007, DESK-UNL-008, DESK-WIN-007
// @spec DESK-HEAD-001, DESK-HEAD-002, DESK-HEAD-003, DESK-HEAD-005, DESK-HEAD-006, DESK-HEAD-008, DESK-HEAD-009, DESK-HEAD-010
// @spec DESK-WV-001, DESK-WV-004, DESK-WV-005, DESK-WV-006
pub async fn run(args: &[String], deps: Deps) -> i32 {
    let Deps {
        default_port,
        given,
        env,
        lan_host,
        log,
        feed,
        stack,
        helpers,
        window: factory,
        opener,
        stdout,
        stderr,
        log_warn,
        shutdown: (shutdown, trigger),
        probe_limit,
        stop_limit,
    } = deps;

    // 1. The arguments, before anything is opened or bound.
    let args = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            stderr.write(&format!("cohost: {}\n{USAGE}\n", e.reason));
            return USAGE_STATUS;
        }
    };
    let say = {
        let (stderr, log_warn) = (stderr.clone(), log_warn.clone());
        Arc::new(move |m: &str| {
            stderr.write(&format!("cohost: {m}\n"));
            log_warn(m);
        }) as Arc<dyn Fn(&str) + Send + Sync>
    };

    // 2 and 3. The stored port, read-only, and the probe of it at the address of `--host`.
    let port = {
        let given = given.clone();
        tokio::task::spawn_blocking(move || stored_port(&given).unwrap_or(default_port))
            .await
            .unwrap_or(default_port)
    };
    let probed = probe(&shown_address(args.host.as_deref()), port, probe_limit).await;
    match plan_start(probed.classification(), Ok(())) {
        StartPlan::Raise => {
            let Some(found) = probed.into_app() else {
                return 1;
            };
            let mut written = Vec::new();
            let status =
                ask_to_raise(&found, resolve_data_dir(&given), probe_limit, &mut written).await;
            if !written.is_empty() {
                stderr.write(&String::from_utf8_lossy(&written));
            }
            return status;
        }
        StartPlan::Serve | StartPlan::Fail { .. } => {}
    }

    // 4. The raise nonce, before any listener binds.
    let held: Arc<Held> = {
        let (given, say) = (given.clone(), say.clone());
        let made =
            tokio::task::spawn_blocking(move || publish(resolve_data_dir(&given), &*say)).await;
        match made {
            Ok(h) => Arc::new(h),
            Err(_) => return 1,
        }
    };

    // 5. The server.
    let (events, mut inbox) = unbounded_channel::<Event>();
    let runtime = tokio::runtime::Handle::current();
    let stopping = Arc::new(AtomicBool::new(false));
    let raiser = Arc::new(Raiser {
        window: Mutex::new(None),
        runtime: runtime.clone(),
        stopped: stopping.clone(),
    });
    let shared = Arc::new(Shared {
        webview_dir: resolve_data_dir(&given)
            .map(|d| webview_directory(&d))
            .map_err(|e| e.0),
        policy: Mutex::new(None),
        lan: Mutex::new(None),
        stopping,
        closing: AtomicBool::new(false),
        dialog_open: AtomicBool::new(false),
        window_closed: AtomicBool::new(false),
        trigger: trigger.clone(),
        events: events.clone(),
        current: Mutex::new(Current::default()),
        changed: Condvar::new(),
    });
    let shutdown = shutdown.before_stop({
        let (held, shared, say, events) =
            (held.clone(), shared.clone(), say.clone(), events.clone());
        Arc::new(move || {
            shared.stopping.store(true, Ordering::SeqCst);
            shared.changed.notify_all();
            if let Err(e) = held.retire() {
                say(&format!("the raise nonce file could not be deleted: {e}"));
            }
            let _ = events.send(Event::StopBegan);
        })
    });
    let on_recovery: RecoveryNotify = {
        let events = events.clone();
        Arc::new(move |n| {
            let _ = events.send(Event::Notice(n));
        })
    };
    let options = Options {
        flags: DashboardFlags {
            host: args.host.clone(),
            advanced: args.advanced,
        },
        data_dir: given.data_dir.clone(),
        key_file: given.key_file.clone(),
        root: given.root.clone(),
        lan_host,
        timeouts: Timeouts::default(),
        log,
        ui_dir: given.ui_dir.clone(),
        docs_dir: given.docs_dir.clone(),
        out: stdout.clone(),
        feed,
        clock: None,
        stack: None,
        withhold_unlock_line: true,
        app_handler: Some(app_handler(held.nonce().cloned(), raiser.clone())),
        helpers,
    };
    let mut start = Box::pin(start_dashboard(StartOptions {
        options,
        env,
        stack,
        shutdown: Some(shutdown),
        notice: None,
        on_recovery: Some(on_recovery),
    }));

    // 6. The loop: the start, the window's fortunes and the stop.
    let mut me = Loop {
        session: Session::new(),
        unlocker: None,
        window: None,
        shared: shared.clone(),
        raiser,
        factory,
        opener,
        stdout,
        stderr: stderr.clone(),
        say,
        log_warn,
        events,
        pending_close: None,
        host: args.host.clone(),
    };
    let mut start_done = false;
    let mut until: Option<tokio::task::JoinHandle<Option<Signal>>> = None;
    let mut deadline: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;
    loop {
        tokio::select! {
            started = &mut start, if !start_done => {
                start_done = true;
                match started {
                    Started::Running(r) => {
                        let address = window_url(args.host.as_deref(), r.handle.full_addr().port());
                        let unlocker = r.handle.unlocker();
                        shared.set_unlocker(unlocker.clone());
                        me.unlocker = Some(unlocker);
                        if let Ok(mut lan) = shared.lan.lock() {
                            *lan = Some(r.handle.lan_page_counter());
                        }
                        until = Some(tokio::spawn(r.until_shutdown()));
                        if !me.stopped() {
                            me.step(Input::Running { address });
                        }
                    }
                    Started::Stopped(signal) => return exit_of(signal, true),
                    Started::Failed(f) => {
                        let _ = held.retire();
                        let failures: Vec<BindFailure> = f
                            .listeners
                            .iter()
                            .map(|l| BindFailure { port: l.port, cause: l.message.clone() })
                            .collect();
                        if failures.is_empty() {
                            return 1;
                        }
                        return match plan_start(crate::lifecycle::Probe::NotApp, Err(failures)) {
                            StartPlan::Fail { lines, status } => {
                                for line in lines {
                                    me.say_plain(&line);
                                }
                                status
                            }
                            _ => 1,
                        };
                    }
                }
            }
            Some(event) = inbox.recv() => {
                match event {
                    Event::StopBegan => {
                        deadline = Some(Box::pin(tokio::time::sleep(stop_limit)));
                        me.handle(Event::StopBegan);
                    }
                    other => me.handle(other),
                }
            }
            ended = async { until.as_mut().expect("guarded").await }, if until.is_some() => {
                // `StopBegan` may still be queued behind this branch: the window is closed here whatever `select!` picked first.
                me.close_before_exit().await;
                return match ended {
                    Ok(signal) => exit_of(signal, true),
                    Err(_) => exit_of(None, false),
                };
            }
            () = async { deadline.as_mut().expect("guarded").await }, if deadline.is_some() => {
                if let Some(u) = until.take() {
                    u.abort();
                }
                me.close_before_exit().await;
                return exit_of(None, false);
            }
        }
    }
}

/// The run loop's state and the carrying out of what the session asks.
struct Loop {
    session: Session,
    /// The unlocker of the mode that holds.
    unlocker: Option<Unlocker>,
    window: Option<Arc<dyn Window>>,
    shared: Arc<Shared>,
    raiser: Arc<Raiser>,
    factory: WindowFactory,
    opener: Arc<dyn Opener>,
    stdout: Arc<dyn TerminalOut>,
    stderr: Arc<dyn TerminalOut>,
    say: Arc<dyn Fn(&str) + Send + Sync>,
    log_warn: Arc<dyn Fn(&str) + Send + Sync>,
    events: UnboundedSender<Event>,
    /// A close request with LAN pages that arrived while the window was opening, answered once it is open.
    pending_close: Option<usize>,
    /// The `--host` address, which the window's address of normal mode is made from.
    host: Option<String>,
}

impl Loop {
    /// A line on standard error as it is, with no prefix and no log entry: a bind failure's report (DESK-PROC-004).
    fn say_plain(&self, line: &str) {
        self.stderr.write(&format!("{line}\n"));
    }

    /// The app is stopping or about to: nothing is printed and no window method but `close` is called.
    fn stopped(&self) -> bool {
        self.shared.stopping.load(Ordering::SeqCst) || self.shared.closing.load(Ordering::SeqCst)
    }

    fn close_window(&mut self) {
        self.raiser.set(None);
        if let Some(window) = self.window.take() {
            self.shared.window_closed.store(true, Ordering::SeqCst);
            drop(tokio::task::spawn_blocking(move || window.close()));
        }
    }

    /// Closes a window still held when the run ends, and waits a bounded time for the call: the one call on the window after the stop began.
    async fn close_before_exit(&mut self) {
        self.raiser.set(None);
        if let Some(window) = self.window.take() {
            self.shared.window_closed.store(true, Ordering::SeqCst);
            let closing = tokio::task::spawn_blocking(move || window.close());
            let _ = tokio::time::timeout(Duration::from_secs(2), closing).await;
        }
    }

    fn step(&mut self, input: Input) {
        let actions = self.session.step(input);
        self.apply(actions);
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::StopBegan => self.close_window(),
            Event::Attempt(result) if self.stopped() => {
                // The stop began while the window was opening: the outcome is ignored and the window, if any, is destroyed.
                if let Ok(window) = result {
                    drop(tokio::task::spawn_blocking(move || window.close()));
                }
            }
            _ if self.stopped() => {}
            Event::Notice(RecoveryNotice::Entered {
                cause,
                address,
                unlocker,
            }) => {
                self.shared.set_unlocker(unlocker.clone());
                self.unlocker = Some(unlocker);
                self.step(Input::Entered {
                    cause,
                    address: recovery_url(address),
                });
            }
            // Setup mode is treated as recovery mode is (DESK-WIN-008): its unlocker makes the app links, its address is the window's.
            Event::Notice(RecoveryNotice::Setup { address, unlocker }) => {
                self.shared.set_unlocker(unlocker.clone());
                self.unlocker = Some(unlocker);
                self.step(Input::SetupEntered {
                    address: recovery_url(address),
                });
            }
            Event::Notice(RecoveryNotice::Left) => self.step(Input::Left),
            // Normal mode started again after a restore or an import ran the start again (DSRV-START-024): what the first start's
            // handle gave is taken from the notice, and the session is told as it is told of the first normal start.
            Event::Notice(RecoveryNotice::Restarted {
                address,
                unlocker,
                lan_pages,
            }) => {
                self.shared.set_unlocker(unlocker.clone());
                self.unlocker = Some(unlocker);
                if let Ok(mut lan) = self.shared.lan.lock() {
                    *lan = Some(lan_pages);
                }
                self.step(Input::Running {
                    address: window_url(self.host.as_deref(), address.port()),
                });
            }
            Event::Attempt(Ok(window)) => {
                self.raiser.set(Some(window.clone()));
                self.window = Some(window);
                self.step(Input::Opened);
                if self.window.is_some()
                    && let Some(pages) = self.pending_close.take()
                {
                    self.ask_close(pages);
                }
            }
            Event::Attempt(Err(cause)) => {
                self.step(Input::CouldNotOpen { cause });
            }
            Event::LoadFailed {
                generation,
                cause,
                unredeemed,
            } => self.step(Input::LoadFailed {
                generation,
                cause,
                unredeemed,
            }),
            Event::WindowEnded => self.step(Input::WindowEnded),
            Event::AskClose(pages) => self.ask_close(pages),
            Event::Dialog(answer) => {
                self.shared.dialog_open.store(false, Ordering::SeqCst);
                if on_dialog(answer) == DialogOutcome::Stop {
                    self.shared.close_for_good();
                }
            }
            Event::Browser(address) => {
                let (opener, log) = (self.opener.clone(), self.log_warn.clone());
                drop(tokio::task::spawn_blocking(move || {
                    open_in_browser(&*opener, &address, &*log);
                }));
            }
        }
    }

    /// The user closed the window while LAN pages are connected and the library cancelled the close: ask first. Without a window yet, the
    /// question waits for it.
    fn ask_close(&mut self, pages: usize) {
        let Some(window) = self.window.clone() else {
            if matches!(self.session.phase(), crate::session::Phase::Headless) {
                self.shared.dialog_open.store(false, Ordering::SeqCst);
            } else {
                self.pending_close = Some(pages);
            }
            return;
        };
        let events = self.events.clone();
        let dialog = CloseDialog {
            message: format!(
                "{pages} page{} connected through the LAN listener will be cut if the server stops. Stop the server?",
                if pages == 1 { " is" } else { "s are" }
            ),
            default: DIALOG_DEFAULT,
        };
        drop(tokio::task::spawn_blocking(move || {
            let answer = window.show_close_dialog(&dialog);
            let _ = events.send(Event::Dialog(answer));
        }));
    }

    fn apply(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Origin { address } => {
                    self.shared.set_address(&address);
                    if let Ok(mut p) = self.shared.policy.lock() {
                        *p = Policy::new(&address).ok();
                    }
                }
                // The attempt reads the mode that holds when it gets to the window, whatever mode it was planned for (DESK-WIN-001).
                Action::OpenWindow { .. } => {
                    let (factory, events, shared) = (
                        self.factory.clone(),
                        self.events.clone(),
                        self.shared.clone(),
                    );
                    let handler: Arc<dyn WindowEvents> = Arc::new(Handler(self.shared.clone()));
                    drop(tokio::task::spawn_blocking(move || {
                        let _ = events.send(Event::Attempt(attempt(&factory, &shared, handler)));
                    }));
                }
                Action::Load {
                    address,
                    generation,
                } => {
                    if let Some(window) = self.window.clone() {
                        let unlocker = self.unlocker.clone();
                        let events = self.events.clone();
                        let shared = self.shared.clone();
                        drop(tokio::task::spawn_blocking(move || {
                            if shared.window_closed.load(Ordering::SeqCst) {
                                return;
                            }
                            if let Err(fault) = load(&*window, &address, unlocker) {
                                let _ = events.send(Event::LoadFailed {
                                    generation,
                                    cause: fault.cause,
                                    unredeemed: fault.unredeemed,
                                });
                            }
                        }));
                    }
                }
                Action::WarnLoad { cause } => {
                    (self.log_warn)(&format!("the window could not load a page: {cause}"));
                }
                Action::WarnHeadless { cause } => {
                    self.close_window();
                    if self.pending_close.take().is_some()
                        || self.shared.dialog_open.load(Ordering::SeqCst)
                    {
                        self.shared.dialog_open.store(false, Ordering::SeqCst);
                    }
                    (self.say)(&format!(
                        "the window cannot be opened, so the app runs without one: {cause}"
                    ));
                }
                // The line goes to standard output and to no log, from a fresh app link (DESK-HEAD-008); where the link gives nothing to
                // a browser on another machine, the line under it says so (DESK-HEAD-010).
                Action::PrintUnlockLine { only_here } => {
                    if let Some(unlocker) = &self.unlocker {
                        match unlocker.app_link() {
                            Ok(link) => {
                                let note =
                                    only_here.map_or(String::new(), |s| format!("{}\n", s.line()));
                                self.stdout
                                    .write(&format!("Unlock this browser: {link}\n{note}"));
                            }
                            Err(UnlockRefused::Random(e)) => {
                                (self.say)(&format!("cannot make an unlock link: {e}"));
                            }
                            Err(
                                UnlockRefused::NoSession(_)
                                | UnlockRefused::Setup
                                | UnlockRefused::Ended,
                            ) => {}
                        }
                    }
                }
            }
        }
    }
}
