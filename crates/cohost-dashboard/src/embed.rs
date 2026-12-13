//! What the library offers the app that embeds it (dashboard-server design, "What the crate offers the app"; DSRV-EMB-001 to -019): the
//! unlock link on request, the report of a failed start, the notices of entering and leaving setup mode and config recovery mode, the
//! signal that ended the run, and the reads of the stored port and the data directory.
//!
//! The library ends no process and names no exit status: every end of a run is reported as a value, and what status the process ends with
//! is the caller's (DSRV-EMB-015).
use crate::listeners::ListenError;
use crate::locations::Given;
use crate::recovery::Cause;
use axum::http::{HeaderMap, Method, StatusCode};
use cohost_store::recovery::peek_store_without_side_files;
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

/// The signal that ended a run: SIGINT or SIGTERM (DSRV-EMB-009).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Interrupt,
    Terminate,
}

impl Signal {
    /// The signal's number, for a caller that ends with the status its own rule gives a signal.
    pub fn number(self) -> i32 {
        match self {
            Signal::Interrupt => libc::SIGINT,
            Signal::Terminate => libc::SIGTERM,
        }
    }
}

/// A start that failed (DSRV-PROC-004, DSRV-PROC-013, DSRV-START-002): what was logged at `fatal`, and each listener that could not bind
/// (DSRV-EMB-006). Everything the start opened is closed.
#[derive(Clone, Debug)]
pub struct StartFailure {
    /// The reason, as the log's `fatal` line says it (one `; `-joined line when more than one listener failed).
    pub message: String,
    /// Each listener that did not bind, with its port and the cause, in the order full surface, LAN; empty for a failure that is not a
    /// bind (DSRV-EMB-006).
    pub listeners: Vec<ListenError>,
}

impl StartFailure {
    pub(crate) fn of(message: impl Into<String>) -> StartFailure {
        StartFailure {
            message: message.into(),
            listeners: Vec::new(),
        }
    }

    pub(crate) fn binding(listeners: Vec<ListenError>, suffix: &str) -> StartFailure {
        let message = listeners
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        StartFailure {
            message: format!("{message}{suffix}"),
            listeners,
        }
    }
}

impl std::fmt::Display for StartFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for StartFailure {}

/// What the caller is told about the modes that come before normal mode: setup mode and config recovery mode (DSRV-EMB-007,
/// DSRV-EMB-008, DSRV-EMB-026).
#[derive(Clone, Debug)]
pub enum RecoveryNotice {
    /// The server entered setup mode (DASH-HOST-SETUP-001): told once the listener is bound, with the address and port it is bound to.
    /// `unlocker` makes app links (DSRV-EMB-025) and refuses an ordinary link, since setup mode can make no session. The mode is left
    /// when `Left` is told (normal mode started) or `Entered` (the store's check failed after setup was finished).
    Setup {
        address: SocketAddr,
        unlocker: Unlocker,
    },
    /// The server entered config recovery mode, or its cause changed while it was in the mode: told once the listener is bound, with
    /// the cause that holds then and the address and port the listener is bound to. `unlocker` asks for a link (DSRV-EMB-002,
    /// DSRV-EMB-014).
    Entered {
        cause: Cause,
        address: SocketAddr,
        unlocker: Unlocker,
    },
    /// Normal mode started after setup mode or config recovery mode, once its listeners are bound.
    Left,
    /// Normal mode started again in a start run again after a restore or an import (DSRV-START-024), once its listeners are bound and
    /// after any `Left`: what the handle of the first start gave the caller, of the server that runs now. The address of the full
    /// surface, the means to ask for links, and the count of the LAN listener's pages.
    Restarted {
        address: SocketAddr,
        unlocker: Unlocker,
        lan_pages: crate::listeners::LanPages,
    },
}

/// The caller's hook for `RecoveryNotice`s. A notice of `Setup` follows the rules given here for `Entered`. The notices are queued in the order they happen and the hook is called with them one at a
/// time on a thread of its own, never under a lock of the library and never on a runtime worker. It may therefore block, take a while,
/// ask the `Unlocker` for a link, or make a request to the dashboard that is being started, without holding anything up: a slow hook
/// only delays the notices behind it. A notice of `Entered` that is still queued when config recovery mode ends is dropped, and `Left`
/// comes after every `Entered` that is delivered. A panic in the hook loses that notice and no other.
pub type RecoveryNotify = Arc<dyn Fn(RecoveryNotice) + Send + Sync>;

pub(crate) type Job = Box<dyn FnOnce(&RecoveryNotify) + Send>;

/// The queue of notices to one `RecoveryNotify`, drained by one thread in order; the thread ends when the last handle is dropped.
#[derive(Clone)]
pub(crate) struct NoticeQueue {
    tx: std::sync::mpsc::Sender<Job>,
}

impl NoticeQueue {
    pub(crate) fn start(notify: RecoveryNotify) -> NoticeQueue {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new()
            .name("recovery-notices".into())
            .spawn(move || {
                for job in rx {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&notify)));
                }
            });
        // Without a thread there is nothing to drain the queue; the notices are lost, as with a hook that panics.
        drop(spawned);
        NoticeQueue { tx }
    }

    pub(crate) fn push(&self, job: Job) {
        let _ = self.tx.send(job);
    }
}

/// Why no link was made (DSRV-EMB-014).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnlockRefused {
    /// The server is in config recovery mode with a cause that leaves it no session key to make a session with (DASH-HOST-RCV-028).
    NoSession(Cause),
    /// The server is in setup mode, which has no session key to make a session with (DASH-HOST-SETUP-002).
    Setup,
    /// The mode the unlocker belongs to has ended (recovery mode was left or stopped, or normal mode stopped).
    Ended,
    /// The operating system's random source failed.
    Random(String),
}

impl std::fmt::Display for UnlockRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UnlockRefused::NoSession(c) => write!(
                f,
                "no unlock link can be made while the cause of config recovery mode is {}",
                c.name()
            ),
            UnlockRefused::Setup => f.write_str("no unlock link can be made in setup mode"),
            UnlockRefused::Ended => {
                f.write_str("no unlock link can be made: the mode it belongs to has ended")
            }
            UnlockRefused::Random(m) => write!(f, "cannot make an unlock link: {m}"),
        }
    }
}

impl std::error::Error for UnlockRefused {}

/// Asks the running server for a fresh one-time unlock link (DSRV-EMB-002): the URL of DASH-SHELL-UNL-001 over a new nonce of
/// DASH-SHELL-UNL-002, an ordinary link (`link`) or an app link (`app_link`, DSRV-EMB-025). In config recovery mode an ordinary link
/// follows the cause that holds when it is asked (DSRV-EMB-014). It holds its mode
/// weakly: once the mode has ended, a request is refused (`UnlockRefused::Ended`) and makes no nonce, and the unlocker keeps no state
/// of the mode alive.
#[derive(Clone)]
pub struct Unlocker {
    link: Arc<dyn Fn() -> Result<String, UnlockRefused> + Send + Sync>,
    app_link: Arc<dyn Fn() -> Result<String, UnlockRefused> + Send + Sync>,
    unused: Arc<dyn Fn() -> usize + Send + Sync>,
    redeemed: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    revoke: Arc<dyn Fn(&str) + Send + Sync>,
}

impl Unlocker {
    pub(crate) fn new(
        link: impl Fn() -> Result<String, UnlockRefused> + Send + Sync + 'static,
        app_link: impl Fn() -> Result<String, UnlockRefused> + Send + Sync + 'static,
        unused: impl Fn() -> usize + Send + Sync + 'static,
        redeemed: impl Fn(&str) -> bool + Send + Sync + 'static,
        revoke: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Unlocker {
            link: Arc::new(link),
            app_link: Arc::new(app_link),
            unused: Arc::new(unused),
            redeemed: Arc::new(redeemed),
            revoke: Arc::new(revoke),
        }
    }

    /// Whether a link this unlocker made was redeemed (DSRV-EMB-023): true once the server answered it with a session cookie or, for an
    /// app link, with the owner cookie; false for a link not yet used, revoked, expired, refused a cookie (an app link opened by a peer
    /// that is not local, in a mode that can make no session), made by another mode, or text that is no link.
    // @spec DSRV-EMB-023
    pub fn redeemed(&self, link: &str) -> bool {
        (self.redeemed)(link)
    }

    /// Makes a link this unlocker made, and nobody used, unusable (DSRV-EMB-024); a link already redeemed is unchanged.
    // @spec DSRV-EMB-024
    pub fn revoke(&self, link: &str) {
        (self.revoke)(link);
    }

    /// A fresh link, or the refusal; a refusal makes no nonce.
    // @spec DSRV-EMB-002, DSRV-EMB-014
    pub fn link(&self) -> Result<String, UnlockRefused> {
        (self.link)()
    }

    /// A fresh app link (DSRV-EMB-025): the URL of DASH-SHELL-UNL-001 over a new nonce marked as an app link's (DASH-SHELL-OWN-002).
    /// It is made in every mode, whatever the cause of config recovery mode, since the owner session it gives needs nothing of the
    /// settings store; this call is the only way a marked nonce is made. `redeemed` and `revoke` hold for it as for any link. Once
    /// the mode has ended it is refused (`UnlockRefused::Ended`) and makes no nonce.
    // @spec DSRV-EMB-025, DASH-SHELL-OWN-002
    pub fn app_link(&self) -> Result<String, UnlockRefused> {
        (self.app_link)()
    }

    /// How many nonces its mode holds unused; zero once the mode has ended. For tests.
    #[doc(hidden)]
    pub fn unused_nonces(&self) -> usize {
        (self.unused)()
    }
}

impl std::fmt::Debug for Unlocker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Unlocker")
    }
}

/// The location the start resolves could not be (DSRV-EMB-018): the reason, as the start's own refusal words it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocationRefused(pub String);

impl std::fmt::Display for LocationRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LocationRefused {}

/// The data directory the start resolves from the locations named (DSRV-LOC-001 to DSRV-LOC-020): the one named, or the default outside
/// a test run. In a test run whose data directory is not named it is refused and resolves none (DSRV-EMB-018).
// @spec DSRV-EMB-018
pub fn resolve_data_dir(given: &Given) -> Result<PathBuf, LocationRefused> {
    if crate::start::process_is_test_run() && given.data_dir.is_none() {
        return Err(LocationRefused(
            "this is a test run and the data directory was not named: no default directory is resolved, so a test names every location"
                .into(),
        ));
    }
    crate::start::resolve_process_locations(given.clone())
        .map(|l| l.data_dir)
        .map_err(LocationRefused)
}

/// Why the stored port was not read (DSRV-EMB-010): the caller decides what to do, and the library decides no default port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoredPortError {
    /// The store's location could not be resolved (DSRV-EMB-018).
    Location(String),
    /// The store cannot be read, or holds no `dashboard.port` that is a port.
    Unreadable(String),
}

impl std::fmt::Display for StoredPortError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoredPortError::Location(m) => f.write_str(m),
            StoredPortError::Unreadable(m) => {
                write!(f, "the stored dashboard.port cannot be read: {m}")
            }
        }
    }
}

impl std::error::Error for StoredPortError {}

/// The stored `dashboard.port` that the start would bind, read through a read-only open of the settings store at the location the start
/// resolves; nothing is written, created or checked, and no key is needed (DSRV-EMB-010). It is the port of the stored `dashboard`
/// section when that section validates against the schema (the rule config recovery mode's address uses, `recovery::recovery_address`),
/// and none otherwise, since the server then binds the schema default. Blocking: a caller on an async task runs it on the blocking pool.
// @spec DSRV-EMB-010
pub fn stored_port(given: &Given) -> Result<u16, StoredPortError> {
    let data = resolve_data_dir(given).map_err(|e| StoredPortError::Location(e.0))?;
    let unreadable = |m: &str| StoredPortError::Unreadable(m.to_string());
    let peek = peek_store_without_side_files(&data)
        .ok_or_else(|| unreadable("the settings store is missing or cannot be opened read-only"))?;
    if peek.dashboard.is_none() {
        return Err(unreadable("the store holds no dashboard section"));
    }
    crate::recovery::stored_dashboard_port(Some(&peek)).ok_or_else(|| {
        unreadable("the stored dashboard section is not valid, so its port is not the one the server binds")
    })
}

/// A request whose path begins `/app/`, as the caller's handler receives it (DSRV-EMB-003): everything the app's own rules read, and no
/// type of the server's.
#[derive(Clone, Debug)]
pub struct AppRequest {
    pub method: Method,
    /// The path as the server's routes see it: the URL standard's normalised path (DASH-SRV-HTTP-019), always beginning `/app/`.
    pub path: String,
    /// The query string as `URL.search` gives it: empty, or `?` and the query.
    pub query: String,
    pub headers: HeaderMap,
    /// The whole body, which the listener read up to its cap (`body::BODY_LIMIT`) before the handler was called (DSRV-EMB-019).
    pub body: Vec<u8>,
}

/// What the caller's handler answers: sent as given (DSRV-EMB-003), except that the server frames the answer and applies its own
/// connection rules, so it drops the handler's `content-length`, `transfer-encoding`, `connection`, `keep-alive` and `upgrade` headers,
/// and a 1xx status is answered as the server's 500 (a failed request).
#[derive(Clone, Debug)]
pub struct AppResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

/// The answer a handler gives when it has finished.
pub type AppFuture = Pin<Box<dyn Future<Output = AppResponse> + Send>>;

/// The caller's handler for the paths under `/app/` (DSRV-EMB-003, DSRV-EMB-013, DSRV-EMB-026): one handler, shared by normal mode's
/// full-surface listener, config recovery mode's listener and setup mode's. It may be slow or async and is called under no lock of the library, on a task of its
/// own that runs to its end whether or not the client stays; a panic in it is answered as any request's failure (DASH-SRV-HTTP-004).
pub type AppHandler = Arc<dyn Fn(AppRequest) -> AppFuture + Send + Sync>;
