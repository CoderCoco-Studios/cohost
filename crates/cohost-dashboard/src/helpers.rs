//! The host helpers (DASH-HOST-HELPER-001 to -011, DSRV-HLP-001 to -006): the programs the app starts on the host beside itself and
//! stops again. There is one, `desktop-audio`, the desktop capture helper of ears. This module holds its state, the last exit and the
//! kept output lines, the start and stop routes, and what the feed's `helpers` message carries.
//!
//! The state machine runs over a small interface, `HelperRunner`, which starts a program with arguments and bytes for its standard
//! input and gives back the child's output lines and its exit, so a test drives it over a scripted runner and never a process. Only
//! the binary builds the real runner (`HelpersConfig::process`), under the refusals the real Docker executor has.
use crate::access::pass;
use crate::feed::Feed;
use crate::guards::Target;
use crate::locations::{Surroundings, armed, canonical_temp};
use crate::publish::now_ms;
use crate::reads::json_response;
use crate::routes::{App, Fail, to_the_end};
use crate::stack::is_test_harness;
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use cohost_store::store::Store;
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::Dispatch;
use tracing::instrument::WithSubscriber;

/// The id of the one helper.
pub const DESKTOP_AUDIO: &str = "desktop-audio";
/// The detail of a server that was given no helpers (DSRV-HLP-001).
pub const NOT_CONFIGURED: &str = "no helper is configured";
pub const ALREADY_RUNNING: &str = "the desktop audio helper is already running";
pub const NOT_RUNNING: &str = "the desktop audio helper is not running";
pub const NO_LISTENER_KEY: &str = "the settings store holds no ears listener key, which the helper sends to ears: it is made when the control token is next set or used";
pub const KILLED: &str = "the helper did not stop within 30 s and was killed";
pub const UNKNOWN_HELPER: &str = "unknown helper";
const STOPPING: &str = "the dashboard is stopping";

/// How long a Stop waits for the helper after SIGTERM before it kills it (DASH-HOST-HELPER-005).
pub const STOP_WAIT: Duration = Duration::from_secs(30);
/// The same when the server stops (DASH-HOST-HELPER-010).
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);
/// The output kept for `last.detail` (DASH-HOST-HELPER-007).
pub const TAIL_LINES: usize = 20;
pub const TAIL_BYTES: usize = 4096;
/// The longest line read from the helper (DSRV-HLP-004).
pub const LINE_BYTES: usize = 4096;
/// How long the lines still in the pipes are read once the process has ended, for a pipe a descendant of the helper keeps open.
const DRAIN: Duration = Duration::from_secs(1);

// ------------------------------------------------------------------------------------------------------------ the runner's interface

/// Bytes for a child's standard input that hold a credential: never printed, and overwritten when dropped.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Secret {
        Secret(bytes)
    }

    /// The bytes, for the one write that hands them to the child.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in &mut self.0 {
            // SAFETY: `b` is a valid, aligned, exclusive reference to one byte.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// What a runner starts: the program with its arguments, with no shell, in `cwd`, and the bytes it writes to the child's standard input
/// before it closes it.
#[derive(Debug)]
pub struct HelperCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub stdin: Secret,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperSignal {
    Term,
    Kill,
}

/// How a helper's process ended: its exit status, or the name of the signal that ended it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HelperExit {
    pub code: Option<i32>,
    pub signal: Option<String>,
}

/// Sends a signal to a started helper; it does nothing once the helper has been reaped.
pub type SignalFn = Arc<dyn Fn(HelperSignal) + Send + Sync>;

/// A started helper: its process id, the lines of its standard output and standard error (the channel closes when both have ended),
/// its exit once the process has been reaped, and a way to signal it that does nothing once it has been reaped.
pub struct HelperProcess {
    pub pid: u32,
    pub lines: mpsc::Receiver<String>,
    pub exit: oneshot::Receiver<HelperExit>,
    pub signal: SignalFn,
}

/// Starts a helper's program. The error is the operating system's reason when it cannot be started.
pub trait HelperRunner: Send + Sync {
    fn start(&self, command: HelperCommand) -> Result<HelperProcess, String>;
}

type MakeRunner =
    Arc<dyn Fn(Option<&Path>) -> Result<Option<Arc<dyn HelperRunner>>, String> + Send + Sync>;

/// The host helpers a server is given (DSRV-HLP-001): where the desktop audio helper's program is and the runner that starts it.
#[derive(Clone)]
pub struct HelpersConfig {
    /// The helper's program; `target/release/cohost-desktop-audio` under the workspace root when absent, and none in a test run
    /// (DSRV-HLP-002).
    pub program: Option<PathBuf>,
    /// How long a Stop waits after SIGTERM; 30 s when absent.
    pub stop_wait: Option<Duration>,
    pub(crate) make: MakeRunner,
}

impl HelpersConfig {
    /// The real runner, which starts a process: the one constructor that builds it (DSRV-HLP-003). Only the binary calls it, and
    /// building the runner is refused in every process that `main` of the binary did not arm.
    pub fn process() -> HelpersConfig {
        HelpersConfig {
            program: None,
            stop_wait: None,
            make: Arc::new(|program| {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("the running program cannot be told: {e}"))?;
                let test_env = std::env::var_os("COHOST_TEST_ENV");
                let temp = std::env::temp_dir();
                let around = Surroundings::of_process();
                let under =
                    runner_refusal(armed(), &exe, test_env.as_ref(), program, &temp, &around)?;
                Ok(program.map(|_| Arc::new(ProcessRunner { under }) as Arc<dyn HelperRunner>))
            }),
        }
    }

    /// The same with the program at `program` when one is named; none keeps the default (DSRV-HLP-002).
    pub fn at(mut self, program: Option<PathBuf>) -> HelpersConfig {
        self.program = program;
        self
    }

    /// A runner of the caller's (a test's scripted one): nothing starts a process.
    pub fn with_runner(runner: Arc<dyn HelperRunner>) -> HelpersConfig {
        HelpersConfig {
            program: None,
            stop_wait: None,
            make: Arc::new(move |program| Ok(program.map(|_| runner.clone()))),
        }
    }
}

/// Whether the real runner may be built (DSRV-HLP-003): `Err` with the reason in a process that `main` of the binary has not armed,
/// when the running program `exe` is a Rust test harness binary, and, while `test_env` (`COHOST_TEST_ENV`) is set and not empty, unless
/// `program` resolves, symbolic links followed, to a place under the system temporary directory `temp`. `Ok` carries the resolved
/// temporary directory in that last case, under which the runner checks the program again at each start. A pure function of its inputs:
/// nothing is read but the paths it is given, and nothing is started.
// @spec DSRV-HLP-003
pub fn runner_refusal(
    armed: bool,
    exe: &Path,
    test_env: Option<&OsString>,
    program: Option<&Path>,
    temp: &Path,
    around: &Surroundings,
) -> Result<Option<PathBuf>, String> {
    if !armed {
        return Err(
            "the process is not armed, so it never gets the real runner of host helpers: only the binary's main arms it".into(),
        );
    }
    if is_test_harness(exe) {
        return Err(format!(
            "the running program {} is a Rust test harness, which never gets the real runner of host helpers",
            exe.display()
        ));
    }
    if !test_env.is_some_and(|v| !v.is_empty()) {
        return Ok(None);
    }
    let temp =
        canonical_temp(temp, around).map_err(|why| format!("COHOST_TEST_ENV is set: {why}"))?;
    if let Some(program) = program {
        crate::locations::resolved_under_temp(program, &temp).map_err(|why| {
            format!(
                "COHOST_TEST_ENV is set and the desktop audio helper's program {} is refused: {why}",
                program.display()
            )
        })?;
    }
    Ok(Some(temp))
}

// ------------------------------------------------------------------------------------------------------------ the kept output

/// The last lines a helper wrote (DASH-HOST-HELPER-007): at most `TAIL_LINES` lines and `TAIL_BYTES` bytes of UTF-8 in all, the line
/// breaks between them counted, oldest dropped first.
// @spec DASH-HOST-HELPER-007
#[derive(Default)]
pub struct Tail(VecDeque<String>);

impl Tail {
    pub fn push(&mut self, line: &str) {
        let mut end = line.len().min(TAIL_BYTES);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        self.0.push_back(line[..end].to_string());
        while self.0.len() > TAIL_LINES || self.bytes() > TAIL_BYTES {
            self.0.pop_front();
        }
    }

    fn bytes(&self) -> usize {
        self.0.iter().map(String::len).sum::<usize>() + self.0.len().saturating_sub(1)
    }

    /// The kept lines joined by line breaks; none when nothing was written.
    pub fn text(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| self.0.iter().cloned().collect::<Vec<_>>().join("\n"))
    }
}

// ------------------------------------------------------------------------------------------------------------ the state

struct Live {
    pid: u32,
    started_at: u64,
    device: String,
    signal: SignalFn,
    run: u64,
}

enum Phase {
    Stopped,
    /// A start has been accepted and its process does not exist yet: a second start is refused as one of a running helper.
    Starting,
    Running(Live),
    Stopping(Live),
}

struct Last {
    ok: bool,
    exit_code: Option<i32>,
    signal: Option<String>,
    detail: Option<String>,
    finished_at: u64,
}

struct State {
    phase: Phase,
    last: Option<Last>,
    /// The stored `desktop_audio.device` and `desktop_audio.autostart` as last read, which an entry shows (DASH-HOST-HELPER-002).
    device: String,
    autostart: bool,
    tail: Tail,
    /// The number of the latest process started and of the latest one that ended.
    runs: u64,
    ended: u64,
    /// Set when the server stops: no helper starts from then on.
    closing: bool,
}

struct Configured {
    program: PathBuf,
    runner: Arc<dyn HelperRunner>,
}

/// What the helpers are built over.
pub struct HelpersSetup {
    /// The program and its runner; none reports the helper `unavailable` as `no helper is configured` (DSRV-HLP-001).
    pub configured: Option<(PathBuf, Arc<dyn HelperRunner>)>,
    /// The server's one settings store (DSRV-HLP-005).
    pub store: Arc<Mutex<Store>>,
    /// The data directory, the helper's working directory (DASH-HOST-HELPER-004).
    pub root: PathBuf,
    /// The Redis URL and the prefix the server's own bus was built with.
    pub redis_url: String,
    pub prefix: String,
    /// The feed the `helpers` message goes out through (DASH-HOST-HELPER-009).
    pub feed: Feed,
    /// The log the helper's lines and its end are written to.
    pub dispatch: Dispatch,
    /// The stored `desktop_audio.device` and `desktop_audio.autostart` at the server's start.
    pub device: String,
    pub autostart: bool,
    pub stop_wait: Duration,
}

/// The host helpers of one server.
// @spec DASH-HOST-HELPER-001
pub struct Helpers {
    configured: Option<Configured>,
    store: Arc<Mutex<Store>>,
    root: PathBuf,
    redis_url: String,
    prefix: String,
    feed: Feed,
    dispatch: Dispatch,
    stop_wait: Duration,
    state: Mutex<State>,
    /// Bumped at each change of the state, for those that wait on one.
    changed: watch::Sender<u64>,
    /// Held from the read of the state to its push, so that the pushes go out in the order of the changes.
    publish: Mutex<()>,
}

/// How a start ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Start {
    Started {
        pid: u32,
    },
    /// Refused before anything was started: the status and the reason.
    Refused {
        status: u16,
        detail: String,
    },
    /// The process could not be started: the operating system's reason (502).
    Failed(String),
    /// The settings store could not be read.
    Store(String),
}

/// How a stop ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Stopped { killed: bool },
    NotRunning,
}

/// Frees an accepted start that ended without a process, a dropped one included.
struct Reservation<'a>(&'a Helpers, bool);

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if self.1 {
            let mut st = self.0.lock();
            if matches!(st.phase, Phase::Starting) {
                st.phase = Phase::Stopped;
            }
            drop(st);
            self.0.bump();
        }
    }
}

fn shown(device: &str) -> &str {
    if device.is_empty() {
        "the default output"
    } else {
        device
    }
}

impl Helpers {
    pub fn new(o: HelpersSetup) -> Arc<Helpers> {
        let helpers = Arc::new(Helpers {
            configured: o
                .configured
                .map(|(program, runner)| Configured { program, runner }),
            store: o.store,
            root: o.root,
            redis_url: o.redis_url,
            prefix: o.prefix,
            feed: o.feed,
            dispatch: o.dispatch,
            stop_wait: o.stop_wait,
            state: Mutex::new(State {
                phase: Phase::Stopped,
                last: None,
                device: o.device,
                autostart: o.autostart,
                tail: Tail::default(),
                runs: 0,
                ended: 0,
                closing: false,
            }),
            changed: watch::channel(0).0,
            publish: Mutex::new(()),
        });
        helpers.push();
        helpers
    }

    /// The helpers of a server that was given none: `unavailable`, and nothing ever starts.
    pub fn none(store: Arc<Mutex<Store>>, feed: Feed) -> Arc<Helpers> {
        Helpers::new(HelpersSetup {
            configured: None,
            store,
            root: PathBuf::new(),
            redis_url: String::new(),
            prefix: String::new(),
            feed,
            dispatch: crate::logging::silent_dispatch(),
            device: String::new(),
            autostart: false,
            stop_wait: STOP_WAIT,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    /// Why the helper cannot be started, judged now (DSRV-HLP-002): no helper is configured, or its program is not a regular file.
    // @spec DSRV-HLP-001, DSRV-HLP-002
    fn unavailable(&self) -> Option<String> {
        let Some(c) = &self.configured else {
            return Some(NOT_CONFIGURED.into());
        };
        let built = std::fs::metadata(&c.program).is_ok_and(|m| m.is_file());
        (!built).then(|| {
            format!(
                "the desktop audio helper is not built: {}",
                c.program.display()
            )
        })
    }

    /// The `GET /helpers` list: one entry per helper (DASH-HOST-HELPER-002). No member holds a credential.
    // @spec DASH-HOST-HELPER-001, DASH-HOST-HELPER-002
    pub fn list(&self) -> Value {
        let unavailable = self.unavailable();
        let st = self.lock();
        let mut e = Map::new();
        e.insert("id".into(), DESKTOP_AUDIO.into());
        let live = match &st.phase {
            Phase::Running(l) => Some(("running", l)),
            Phase::Stopping(l) => Some(("stopping", l)),
            Phase::Stopped | Phase::Starting => None,
        };
        match (&live, unavailable) {
            (Some((state, _)), _) => {
                e.insert("state".into(), (*state).into());
            }
            (None, Some(detail)) => {
                e.insert("state".into(), "unavailable".into());
                e.insert("detail".into(), detail.into());
            }
            (None, None) => {
                e.insert("state".into(), "stopped".into());
            }
        }
        if let Some((_, l)) = &live {
            e.insert("pid".into(), l.pid.into());
            e.insert("startedAt".into(), l.started_at.into());
        }
        let device = live.map_or(&st.device, |(_, l)| &l.device);
        e.insert("device".into(), device.as_str().into());
        // The stored device under its own member, which the next start captures whatever the running process captures.
        e.insert("storedDevice".into(), st.device.as_str().into());
        e.insert("autostart".into(), st.autostart.into());
        if let Some(l) = &st.last {
            let mut last = Map::new();
            last.insert("ok".into(), l.ok.into());
            if let Some(code) = l.exit_code {
                last.insert("exitCode".into(), code.into());
            }
            if let Some(signal) = &l.signal {
                last.insert("signal".into(), signal.as_str().into());
            }
            if let Some(detail) = &l.detail {
                last.insert("detail".into(), detail.as_str().into());
            }
            last.insert("finishedAt".into(), l.finished_at.into());
            e.insert("last".into(), Value::Object(last));
        }
        Value::Array(vec![Value::Object(e)])
    }

    /// Whether the helper's process runs, which the answer of a replaced control token reports (DASH-SHELL-ACC-013).
    pub fn runs(&self) -> bool {
        matches!(self.lock().phase, Phase::Running(_))
    }

    /// Tells the feed the list as it is now; the feed sends it on when it differs from the last one told (DASH-HOST-HELPER-009).
    // @spec DASH-HOST-HELPER-009
    fn push(&self) {
        let _order = self.publish.lock().unwrap_or_else(|e| e.into_inner());
        self.feed.helpers_changed(&self.list());
    }

    fn changed(&self) {
        self.bump();
        self.push();
    }

    fn record_failure(&self, detail: &str) {
        self.lock().last = Some(Last {
            ok: false,
            exit_code: None,
            signal: None,
            detail: Some(detail.to_string()),
            finished_at: now_ms(),
        });
    }

    /// Starts the helper as a request asks (DASH-HOST-HELPER-003, DASH-HOST-HELPER-004).
    pub async fn start(self: &Arc<Self>) -> Start {
        self.begin().await
    }

    /// The start at the server's own start (DASH-HOST-HELPER-008): nothing unless `desktop_audio.autostart` is stored true; a refusal
    /// or a failed start is a warning and a `last`, never a failure of the server's start.
    // @spec DASH-HOST-HELPER-008
    pub async fn autostart(self: &Arc<Self>) {
        if !self.lock().autostart {
            return;
        }
        let why = match self.begin().await {
            Start::Started { .. } => return,
            // A start that could not run its process has recorded and logged its reason already.
            Start::Failed(_) => return,
            Start::Refused { detail, .. } => detail,
            Start::Store(e) => format!("the settings store could not be read: {e}"),
        };
        self.record_failure(&why);
        tracing::warn!(detail = %why, "the desktop audio helper was not started with the app");
        self.changed();
    }

    // @spec DASH-HOST-HELPER-003, DASH-HOST-HELPER-004, DSRV-HLP-004, DSRV-HLP-005
    async fn begin(self: &Arc<Self>) -> Start {
        let refused = |status: u16, detail: &str| Start::Refused {
            status,
            detail: detail.to_string(),
        };
        let unavailable = self.unavailable();
        let (program, runner) = {
            let mut st = self.lock();
            if st.closing {
                return refused(503, STOPPING);
            }
            if let Some(detail) = unavailable {
                return refused(503, &detail);
            }
            if !matches!(st.phase, Phase::Stopped) {
                return refused(409, ALREADY_RUNNING);
            }
            st.phase = Phase::Starting;
            let c = self
                .configured
                .as_ref()
                .expect("an available helper is configured");
            (c.program.clone(), c.runner.clone())
        };
        let mut reservation = Reservation(self, true);
        // The key and the settings of this start, read now and not before, on the blocking pool under the store's one lock.
        let store = self.store.clone();
        let read = tokio::task::spawn_blocking(move || {
            let store = store.lock().unwrap_or_else(|e| e.into_inner());
            let key = store.ears_listener_key().map_err(|e| e.message)?;
            let config = store.config().map_err(|e| e.message)?;
            // The key and one newline: all the child's standard input ever holds (EARS-SRC-021).
            let key = key.map(|k| {
                let mut bytes = Vec::with_capacity(k.len() + 1);
                bytes.extend_from_slice(k.as_bytes());
                bytes.push(b'\n');
                Secret::new(bytes)
            });
            Ok::<_, String>((key, config))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        let (key, config) = match read {
            Ok(r) => r,
            Err(e) => return Start::Store(e),
        };
        let device = config["desktop_audio"]["device"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let autostart = config["desktop_audio"]["autostart"]
            .as_bool()
            .unwrap_or(false);
        {
            let mut st = self.lock();
            st.device.clone_from(&device);
            st.autostart = autostart;
        }
        let Some(key) = key else {
            drop(reservation);
            self.push();
            return refused(409, NO_LISTENER_KEY);
        };
        let port = config["ears"]["http"]["port"].as_u64().unwrap_or(8765);
        let mut args = vec![
            "--key-stdin".to_string(),
            "--redis-url".into(),
            self.redis_url.clone(),
            "--prefix".into(),
            self.prefix.clone(),
            "--url".into(),
            format!("http://127.0.0.1:{port}/audio?source=desktop"),
        ];
        if !device.is_empty() {
            args.push("--device".into());
            args.push(device.clone());
        }
        let command = HelperCommand {
            program: program.clone(),
            args,
            cwd: self.root.clone(),
            stdin: key,
        };
        let started = tokio::task::spawn_blocking(move || runner.start(command))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        let process = match started {
            Ok(p) => p,
            Err(reason) => {
                self.record_failure(&reason);
                drop(reservation);
                tracing::warn!(
                    program = %program.display(),
                    detail = %reason,
                    "the desktop audio helper could not be started"
                );
                self.push();
                return Start::Failed(reason);
            }
        };
        let HelperProcess {
            pid,
            lines,
            exit,
            signal,
        } = process;
        let run = {
            let mut st = self.lock();
            st.runs += 1;
            st.tail = Tail::default();
            st.phase = Phase::Running(Live {
                pid,
                started_at: now_ms(),
                device: device.clone(),
                signal,
                run: st.runs,
            });
            st.runs
        };
        reservation.1 = false;
        tracing::info!(
            program = %program.display(),
            device = %shown(&device),
            pid = u64::from(pid),
            "the desktop audio helper started"
        );
        tokio::spawn(
            monitor(Arc::downgrade(self), run, lines, exit).with_subscriber(self.dispatch.clone()),
        );
        self.changed();
        Start::Started { pid }
    }

    // @spec DASH-HOST-HELPER-007
    fn line(&self, line: &str) {
        tracing::info!("{DESKTOP_AUDIO} | {line}");
        self.lock().tail.push(line);
    }

    /// The helper's process ended (DASH-HOST-HELPER-006): the state is `stopped`, `last` says how, and nothing starts it again.
    // @spec DASH-HOST-HELPER-006
    fn ended(&self, run: u64, exit: HelperExit) {
        let ok = exit.code == Some(0);
        let detail = {
            let mut st = self.lock();
            let detail = st.tail.text();
            st.phase = Phase::Stopped;
            st.ended = st.ended.max(run);
            st.last = Some(Last {
                ok,
                exit_code: exit.code,
                signal: exit.signal.clone(),
                detail: detail.clone(),
                finished_at: now_ms(),
            });
            detail
        };
        let how = match (&exit.code, &exit.signal) {
            (Some(code), _) => format!("exited with code {code}"),
            (None, Some(signal)) => format!("ended by signal {signal}"),
            (None, None) => "ended".to_string(),
        };
        if ok {
            tracing::info!("the desktop audio helper {how}");
        } else {
            tracing::warn!(
                detail = %detail.as_deref().unwrap_or_default(),
                "the desktop audio helper {how}"
            );
        }
        self.changed();
    }

    /// Returns once the process numbered `run` has ended.
    async fn until_ended(&self, run: u64) {
        let mut rx = self.changed.subscribe();
        loop {
            if self.lock().ended >= run {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    /// The running process's signal and number once it is marked `stopping`; none unless the state is `running`.
    fn mark_stopping(&self) -> Option<(SignalFn, u64)> {
        let mut st = self.lock();
        match std::mem::replace(&mut st.phase, Phase::Stopped) {
            Phase::Running(live) => {
                let out = (live.signal.clone(), live.run);
                st.phase = Phase::Stopping(live);
                Some(out)
            }
            other => {
                st.phase = other;
                None
            }
        }
    }

    /// Stops the helper as a request asks (DASH-HOST-HELPER-005): SIGTERM, a wait, SIGKILL when it has not ended, and the answer once
    /// the process has ended.
    // @spec DASH-HOST-HELPER-005
    pub async fn stop(self: &Arc<Self>) -> Stop {
        let Some((signal, run)) = self.mark_stopping() else {
            return Stop::NotRunning;
        };
        self.changed();
        signal(HelperSignal::Term);
        let killed = tokio::time::timeout(self.stop_wait, self.until_ended(run))
            .await
            .is_err();
        if killed {
            signal(HelperSignal::Kill);
            self.until_ended(run).await;
        }
        Stop::Stopped { killed }
    }

    /// Stops a running helper when the server stops (DASH-HOST-HELPER-010, DSRV-HLP-006): SIGTERM, up to 5 s, then SIGKILL, and it
    /// returns only once the process has been reaped. No helper starts from then on.
    // @spec DASH-HOST-HELPER-010, DSRV-HLP-006
    pub async fn shutdown(&self) {
        self.lock().closing = true;
        // A start that was accepted settles first: its process then exists, or it never will.
        let mut rx = self.changed.subscribe();
        while matches!(self.lock().phase, Phase::Starting) {
            if rx.changed().await.is_err() {
                break;
            }
        }
        let (signal, run) = match self.mark_stopping() {
            Some((signal, run)) => {
                self.changed();
                signal(HelperSignal::Term);
                (signal, run)
            }
            // A Stop that is waiting has sent SIGTERM already.
            None => match &self.lock().phase {
                Phase::Stopping(live) => (live.signal.clone(), live.run),
                _ => return,
            },
        };
        if tokio::time::timeout(SHUTDOWN_WAIT, self.until_ended(run))
            .await
            .is_err()
        {
            signal(HelperSignal::Kill);
            self.until_ended(run).await;
        }
    }

    /// Kills the helper's process at once, without waiting: what a server dropped without a stop does (DSRV-HLP-006).
    // @spec DSRV-HLP-006
    pub fn kill_now(&self) {
        let mut st = self.lock();
        st.closing = true;
        if let Phase::Running(live) | Phase::Stopping(live) = &st.phase {
            (live.signal)(HelperSignal::Kill);
        }
    }

    /// Reads the stored `desktop_audio` settings again after a save, a restore or an import, and tells the feed when an entry
    /// changed (DASH-HOST-HELPER-009). Nothing is started or stopped (DASH-HOST-HELPER-008).
    // @spec DASH-HOST-HELPER-008, DASH-HOST-HELPER-009
    pub async fn settings_changed(&self) {
        let store = self.store.clone();
        let read = tokio::task::spawn_blocking(move || {
            store.lock().unwrap_or_else(|e| e.into_inner()).config()
        })
        .await;
        let Ok(Ok(config)) = read else {
            return;
        };
        {
            let mut st = self.lock();
            st.device = config["desktop_audio"]["device"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            st.autostart = config["desktop_audio"]["autostart"]
                .as_bool()
                .unwrap_or(false);
        }
        self.push();
    }
}

/// Kills the helper when the server's handle is dropped without a stop (DSRV-HLP-006).
pub struct KillOnDrop(pub Arc<Helpers>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.0.kill_now();
    }
}

/// Follows one process: each line it writes is logged and kept, and its end is recorded once the process has been reaped and its
/// outputs read (the lines still coming after the exit are read for a moment more, for a pipe a descendant keeps open).
async fn monitor(
    helpers: Weak<Helpers>,
    run: u64,
    mut lines: mpsc::Receiver<String>,
    mut exit: oneshot::Receiver<HelperExit>,
) {
    let on_line = |line: String| {
        if let Some(h) = helpers.upgrade() {
            h.line(&line);
        }
    };
    let mut status: Option<HelperExit> = None;
    loop {
        tokio::select! {
            biased;
            line = lines.recv() => match line {
                Some(line) => on_line(line),
                None => break,
            },
            ended = &mut exit, if status.is_none() => {
                status = Some(ended.unwrap_or_default());
                let rest = async {
                    while let Some(line) = lines.recv().await {
                        on_line(line);
                    }
                };
                let _ = tokio::time::timeout(DRAIN, rest).await;
                break;
            }
        }
    }
    let status = match status {
        Some(s) => s,
        None => exit.await.unwrap_or_default(),
    };
    if let Some(h) = helpers.upgrade() {
        h.ended(run, status);
    }
}

// ------------------------------------------------------------------------------------------------------------ the routes

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Start,
    Stop,
}

/// The raw id and the verb of `^/helpers/([^/]+)/(start|stop)$`.
fn action_of(path: &str) -> Option<(&str, Verb)> {
    let (id, verb) = path.strip_prefix("/helpers/")?.rsplit_once('/')?;
    if id.is_empty() || id.contains('/') {
        return None;
    }
    let verb = match verb {
        "start" => Verb::Start,
        "stop" => Verb::Stop,
        _ => return None,
    };
    Some((id, verb))
}

/// Whether the request is one of the helper routes: `GET /helpers`, or a `POST` of a start or a stop (DSRV-RTE-001).
pub fn is_helpers_route(parts: &Parts, target: &Target) -> bool {
    (parts.method == Method::GET && target.path == "/helpers")
        || (parts.method == Method::POST && action_of(&target.path).is_some())
}

fn answer(status: u16, body: &Value) -> Result<Response, Fail> {
    json_response(
        StatusCode::from_u16(status).map_err(|e| Fail::Error(e.to_string()))?,
        body,
        true,
    )
}

/// `GET /helpers`, ungated as `GET /stack` is and reading no store; `POST /helpers/<id>/(start|stop)` behind the control-token gate,
/// the body never read (DASH-HOST-HELPER-002, -003, -005, -011). The LAN listener serves none of them: they are outside its allow-list
/// (DSRV-RTE-119).
// @spec DASH-HOST-HELPER-002, DASH-HOST-HELPER-003, DASH-HOST-HELPER-005, DASH-HOST-HELPER-011, DSRV-RTE-119
pub async fn handle_helpers(app: &App, parts: &Parts, target: &Target) -> Result<Response, Fail> {
    if parts.method == Method::GET {
        return answer(200, &json!({"helpers": app.helpers.list()}));
    }
    if let Some(refusal) = pass(&app.gate, &crate::access::Asked::of(parts), false).await? {
        return Ok(refusal);
    }
    let (id, verb) = action_of(&target.path).expect("is_helpers_route named it");
    if id != DESKTOP_AUDIO {
        return answer(404, &json!({"ok": false, "detail": UNKNOWN_HELPER}));
    }
    let helpers = app.helpers.clone();
    // A start or a stop that began runs to its end, whether or not its client is still there.
    to_the_end(async move {
        match verb {
            Verb::Start => match helpers.start().await {
                Start::Started { pid } => {
                    answer(200, &json!({"ok": true, "state": "running", "pid": pid}))
                }
                Start::Refused { status, detail } => {
                    answer(status, &json!({"ok": false, "detail": detail}))
                }
                Start::Failed(detail) => answer(502, &json!({"ok": false, "detail": detail})),
                Start::Store(e) => Err(Fail::Error(format!("StoreError: {e}"))),
            },
            Verb::Stop => match helpers.stop().await {
                Stop::NotRunning => answer(409, &json!({"ok": false, "detail": NOT_RUNNING})),
                Stop::Stopped { killed: false } => {
                    answer(200, &json!({"ok": true, "state": "stopped"}))
                }
                Stop::Stopped { killed: true } => answer(
                    200,
                    &json!({"ok": true, "state": "stopped", "detail": KILLED}),
                ),
            },
        }
    })
    .await
}

// ------------------------------------------------------------------------------------------------------------ the real runner

/// The runner that starts a process (DSRV-HLP-004). In a test run it holds the temporary directory the program must resolve under,
/// checked again at each start.
struct ProcessRunner {
    under: Option<PathBuf>,
}

/// The name of a signal's number, as the page shows it.
pub fn signal_name(n: i32) -> String {
    match n {
        libc::SIGHUP => "SIGHUP".into(),
        libc::SIGINT => "SIGINT".into(),
        libc::SIGQUIT => "SIGQUIT".into(),
        libc::SIGILL => "SIGILL".into(),
        libc::SIGABRT => "SIGABRT".into(),
        libc::SIGBUS => "SIGBUS".into(),
        libc::SIGFPE => "SIGFPE".into(),
        libc::SIGKILL => "SIGKILL".into(),
        libc::SIGSEGV => "SIGSEGV".into(),
        libc::SIGPIPE => "SIGPIPE".into(),
        libc::SIGALRM => "SIGALRM".into(),
        libc::SIGTERM => "SIGTERM".into(),
        n => format!("SIG{n}"),
    }
}

/// Reads `from` to its end and sends each line: a line longer than `LINE_BYTES` is cut to that, and bytes that are not valid UTF-8
/// are read as U+FFFD. It reads on when nobody takes the lines, so the child never blocks on a full pipe.
// @spec DSRV-HLP-004
pub fn read_lines(mut from: impl std::io::Read, to: &mpsc::Sender<String>) {
    let mut open = true;
    let mut send = |line: &mut Vec<u8>| {
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if open {
            open = to
                .blocking_send(String::from_utf8_lossy(line).into_owned())
                .is_ok();
        }
        line.clear();
    };
    let mut line: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for &b in &buf[..n] {
            if b == b'\n' {
                send(&mut line);
            } else if line.len() < LINE_BYTES {
                line.push(b);
            }
        }
    }
    if !line.is_empty() {
        send(&mut line);
    }
}

/// The child as the signals see it: its process id, and whether it has been reaped, after which the id may name another process.
struct Reaped {
    pid: libc::pid_t,
    reaped: bool,
}

impl HelperRunner for ProcessRunner {
    // @spec DSRV-HLP-003, DSRV-HLP-004, DASH-HOST-HELPER-004, DASH-HOST-HELPER-010
    fn start(&self, command: HelperCommand) -> Result<HelperProcess, String> {
        use std::io::Write;
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        use std::process::{Command, Stdio};
        if let Some(temp) = &self.under {
            let real = std::fs::canonicalize(&command.program).map_err(|e| e.to_string())?;
            if !real.starts_with(temp) {
                return Err(format!(
                    "COHOST_TEST_ENV is set and the program resolves to {}, outside the temporary directory {}",
                    real.display(),
                    temp.display()
                ));
            }
        }
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32, String>>();
        let (line_tx, lines) = mpsc::channel::<String>(256);
        let (exit_tx, exit) = oneshot::channel::<HelperExit>();
        let child_state = Arc::new(Mutex::new(Reaped {
            pid: 0,
            reaped: false,
        }));
        let for_thread = child_state.clone();
        // The child's parent is this thread, which lives until the child has been reaped: the parent-death signal is sent when the
        // thread that started the child ends, so it is sent when the process ends and never before.
        std::thread::Builder::new()
            .name("desktop-audio".into())
            .spawn(move || {
                // SAFETY: `getpid` has no preconditions.
                let parent = unsafe { libc::getpid() };
                let mut cmd = Command::new(&command.program);
                cmd.args(&command.args)
                    .current_dir(&command.cwd)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                // SAFETY: the closure runs in the forked child before the program is executed and calls only `prctl` and `getppid`,
                // which are async-signal-safe; it allocates nothing.
                unsafe {
                    cmd.pre_exec(move || {
                        #[cfg(target_os = "linux")]
                        if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) != 0
                        {
                            return Err(std::io::Error::last_os_error());
                        }
                        // The server may have ended between the fork and the request above: no signal would come then.
                        if libc::getppid() != parent {
                            return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                        }
                        Ok(())
                    });
                }
                let mut child = match cmd.spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let pid = child.id();
                for_thread.lock().unwrap_or_else(|e| e.into_inner()).pid =
                    libc::pid_t::try_from(pid).unwrap_or(0);
                let _ = ready_tx.send(Ok(pid));
                let mut readers = Vec::new();
                if let Some(out) = child.stdout.take() {
                    let to = line_tx.clone();
                    readers.push(std::thread::spawn(move || read_lines(out, &to)));
                }
                if let Some(err) = child.stderr.take() {
                    let to = line_tx.clone();
                    readers.push(std::thread::spawn(move || read_lines(err, &to)));
                }
                drop(line_tx);
                // The key and its newline, then the end of the input; the bytes are overwritten when `command` is dropped.
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(command.stdin.expose());
                }
                drop(command);
                // Wait for the end without reaping, then reap under the lock a signal takes: no signal is sent to a process id that
                // has been given back to the system.
                loop {
                    // SAFETY: `info` is a valid place for `waitid` to write, and the id is this thread's own child.
                    let rc = unsafe {
                        let mut info: libc::siginfo_t = std::mem::zeroed();
                        libc::waitid(
                            libc::P_PID,
                            pid as libc::id_t,
                            &mut info,
                            libc::WEXITED | libc::WNOWAIT,
                        )
                    };
                    if rc == 0
                        || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                    {
                        break;
                    }
                }
                let status = {
                    let mut st = for_thread.lock().unwrap_or_else(|e| e.into_inner());
                    let status = child.wait();
                    st.reaped = true;
                    status
                };
                let ended = match status {
                    Ok(s) => HelperExit {
                        code: s.code(),
                        signal: s.signal().map(signal_name),
                    },
                    Err(_) => HelperExit::default(),
                };
                let _ = exit_tx.send(ended);
                for r in readers {
                    let _ = r.join();
                }
            })
            .map_err(|e| e.to_string())?;
        let pid = ready_rx
            .recv()
            .map_err(|_| "the helper's thread ended before it started the program".to_string())??;
        let signal = Arc::new(move |s: HelperSignal| {
            let st = child_state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.reaped && st.pid > 0 {
                let n = match s {
                    HelperSignal::Term => libc::SIGTERM,
                    HelperSignal::Kill => libc::SIGKILL,
                };
                // SAFETY: the id is the child's, which has not been reaped while the lock is held.
                unsafe { libc::kill(st.pid, n) };
            }
        });
        Ok(HelperProcess {
            pid,
            lines,
            exit,
            signal,
        })
    }
}
