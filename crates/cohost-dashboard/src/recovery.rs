//! Config recovery mode's request handler (dashboard-server slice 7a, DSRV-RCV-001 to -009): what the server answers when the settings
//! store cannot be used, ported from `services/dashboard/src/recovery.ts`. The routes are the UI, `/health`, `GET /services/control`, the
//! unlock routes, `GET /recovery`, the seven recovery writes and, with the control token, the Stop; every other stack and lifecycle
//! `POST` is refused (409) and everything else is 503.
//!
//! The handler resolves no default location (DSRV-RCV-001): the store's directory, its key file, the UI directory, the lifecycle lock and
//! the stack are all in `RecoveryDeps`, and only the binary's start path (slice 7b) names defaults for them.
use crate::access::{Gate, SessionCell, UnlockLinks, handle_unlock, pass};
use crate::body::{body_text, read_body};
use crate::bus::BoxFut;
use crate::events::{Json, Text};
use crate::files::handle_ui;
use crate::guards::{Target, parse_target};
use crate::routes::{Fail, INVALID_URL, blocking, text, to_the_end};
use crate::settings::{body_issue, expected_revision, json_reply, obj, refused_write, s};
use crate::storewrite::boundary_text;
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use cohost_config::editor::{can_set_key, input_value, reset_path_of};
use cohost_config::presentation::presentation;
use cohost_config::schema::parse_section;
use cohost_control::gate::config_refusal;
use cohost_control::lock::{Acquire, LifecycleLock};
use cohost_control::stack::StackResult;
use cohost_store::codec::{import_to_store, open_secrets, read_export};
use cohost_store::error::{StoreError, StoreIssue};
use cohost_store::keys::Notice;
use cohost_store::paths::backup_dir;
use cohost_store::recovery::{list_backups, restore_backup};
use cohost_store::store::{
    ExpectedRevision, Profile, Store, StoreOptions, StorePeek, StoreProblem, WriteOptions,
    WriteResult, check_store, peek_store, section_of,
};
use http_body_util::BodyExt;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{Notify, OnceCell};
use tracing::instrument::WithSubscriber;

/// The host commands that fix a store whose verifier cannot be read (DASH-HOST-RCV-028).
pub const HOST_COMMANDS: &str = "mise run config:restore -- <backup>, mise run config:import -- <export file>, or mise run config:key -- --restore";
/// The cap on a `POST /recovery/import` body, which carries a whole export (DASH-SRV-HTTP-015).
pub const IMPORT_LIMIT: usize = 1024 * 1024;
/// What `POST /recovery/discard-credentials` needs typed (DASH-HOST-RCV-027).
pub const DISCARD_CONFIRMATION: &str = "delete credentials";
const BODY_LIMIT: usize = 64 * 1024;
const RECOVERY_DETAIL: &str =
    "the dashboard is in config recovery mode: fix the settings store on its recovery screen first";
const FAILED: &str = "the request failed; the dashboard's log has the details";
/// The largest list index `set` pads a list up to; a list that long cannot be valid settings.
const MAX_INDEX: usize = 100_000;

/// Why the settings store cannot be used, the first that applies (STORE-RCV-001).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cause {
    Damaged,
    Newer,
    MissingKey,
    Invalid,
}

impl Cause {
    fn of(p: &StoreProblem) -> Option<Cause> {
        Some(match p.cause.as_str() {
            "damaged" => Cause::Damaged,
            "newer" => Cause::Newer,
            "key" => Cause::MissingKey,
            "settings" => Cause::Invalid,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Cause::Damaged => "damaged-store",
            Cause::Newer => "newer-store",
            Cause::MissingKey => "missing-key",
            Cause::Invalid => "invalid-settings",
        }
    }

    /// The cause as the log line and the refusal of a write name it.
    pub fn text(self) -> &'static str {
        match self {
            Cause::Damaged => "damaged store",
            Cause::Newer => "newer store",
            Cause::MissingKey => "missing key",
            Cause::Invalid => "invalid settings",
        }
    }
}

/// One problem as `GET /recovery` serves it (DASH-HOST-RCV-004).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub message: String,
    pub sensitive: bool,
    pub section: Option<(String, String)>,
    pub set: bool,
    pub reset: bool,
}

impl Problem {
    fn json(&self) -> Json {
        let mut m = vec![
            ("path", s(&self.path)),
            ("message", s(&self.message)),
            ("sensitive", Json::Bool(self.sensitive)),
        ];
        if let Some((path, title)) = &self.section {
            m.push(("section", obj(vec![("path", s(path)), ("title", s(title))])));
        }
        m.push((
            "actions",
            obj(vec![
                ("set", Json::Bool(self.set)),
                ("reset", Json::Bool(self.reset)),
            ]),
        ));
        obj(m)
    }
}

fn get_in<'a>(root: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let mut segs = path.split('.');
    let mut cur = root.get(segs.next()?)?;
    for k in segs {
        cur = cur.as_object()?.get(k)?;
    }
    Some(cur)
}

/// Whether the presentation table marks the key a path names `sensitive`: the key itself or, for an entry `key[i]`, its list.
fn is_sensitive(path: &str) -> bool {
    presentation()["keys"]
        .get(reset_path_of(path))
        .is_some_and(|k| k["sensitive"] == Value::Bool(true))
}

/// The cause of a problem list: the first problem's (they are all of one cause, STORE-RCV-001).
pub fn cause_of(problems: &[StoreProblem]) -> Option<Cause> {
    problems.first().and_then(Cause::of)
}

/// The problems as the recovery screen shows them (DASH-HOST-RCV-004). For invalid settings each names its key, its section and what can
/// be done: `set` for a key the schema defines or a single-value list entry, `reset` when the stored settings `tree` hold the key or
/// list at the path before its first `[`. Every other cause is one problem with no path and no action, whose message names the fix.
// @spec DASH-HOST-RCV-004
pub fn recovery_problems(
    problems: &[StoreProblem],
    tree: Option<&Map<String, Value>>,
) -> Vec<Problem> {
    problems
        .iter()
        .map(|p| {
            if p.cause != "settings" {
                let message = if p.cause == "newer" {
                    format!("{}. Nothing on this page changes the store: update cohost (git pull), then start the dashboard again.", p.message)
                } else {
                    p.message.clone()
                };
                return Problem {
                    path: String::new(),
                    message,
                    sensitive: false,
                    section: None,
                    set: false,
                    reset: false,
                };
            }
            // The store names a list entry by a numeric segment (`dashboard.allowed_hosts.0`); the screen and the writes name it `[0]`.
            let mut path = String::new();
            for (i, seg) in p.path.as_deref().unwrap_or("").split('.').enumerate() {
                if i > 0 && !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) {
                    path.push_str(&format!("[{seg}]"));
                } else {
                    if i > 0 {
                        path.push('.');
                    }
                    path.push_str(seg);
                }
            }
            let key = reset_path_of(&path);
            let section = section_of(key).map(|sec| {
                let title = presentation()["sections"][sec]["title"]
                    .as_str()
                    .unwrap_or(sec);
                (sec.to_string(), title.to_string())
            });
            let held = !path.is_empty() && tree.is_some_and(|t| get_in(t, key).is_some());
            Problem {
                sensitive: is_sensitive(&path),
                section,
                set: !path.is_empty() && can_set_key(&path),
                reset: held,
                path,
                message: p.message.clone(),
            }
        })
        .collect()
}

/// The recovery listener's port and allowed host names (DASH-HOST-RCV-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryAddress {
    pub port: u16,
    pub allowed_hosts: Vec<String>,
    /// Whether they are the stored `dashboard` section's; false for the schema defaults.
    pub from_store: bool,
}

/// The stored `dashboard` section when the store can be read and the section validates against the `dashboard` schema, else the
/// schema defaults.
// @spec DASH-HOST-RCV-002
pub fn recovery_address(peek: Option<&StorePeek>) -> RecoveryAddress {
    let stored = peek
        .and_then(|p| p.dashboard.as_ref())
        .and_then(|d| parse_section("dashboard", Some(d)).ok())
        .filter(|r| r.issues.is_empty() && r.value.is_some());
    let from_store = stored.is_some();
    let value = stored
        .and_then(|r| r.value)
        .or_else(|| parse_section("dashboard", None).ok().and_then(|r| r.value))
        .unwrap_or(Value::Null);
    RecoveryAddress {
        port: value["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(3000),
        allowed_hosts: value["allowed_hosts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|h| h.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
        from_store,
    }
}

/// Where a recovery key made by discarding the credentials goes: the terminal only (DASH-HOST-RCV-027).
#[derive(Clone)]
pub struct NoticeSink {
    pub is_tty: bool,
    pub write: Arc<dyn Fn(&str) + Send + Sync>,
    pub warn: Arc<dyn Fn(&str) + Send + Sync>,
}

impl NoticeSink {
    pub(crate) fn notice(&self) -> Notice {
        let (w, v) = (self.write.clone(), self.warn.clone());
        Notice {
            is_tty: self.is_tty,
            write: Box::new(move |t| w(t)),
            warn: Box::new(move |t| v(t)),
        }
    }
}

/// What the Stop runs: `docker compose stop` of the whole stack, which needs no usable store (CTRL-GATE-002).
pub trait StopAll: Send + Sync {
    fn stop_all(&self) -> BoxFut<'_, StackResult>;
}

/// The stack service's operations as a `StopAll`.
pub struct StackOpsStop(pub Arc<dyn crate::stack::StackOps>);

impl StopAll for StackOpsStop {
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        self.0.stop_all()
    }
}

/// The signal of leaving recovery mode: the hook counts its calls and a waiter is released by the first.
#[derive(Clone, Default)]
pub struct Valid(Arc<ValidInner>);

#[derive(Default)]
struct ValidInner {
    count: AtomicUsize,
    notify: Notify,
}

impl Valid {
    pub fn new() -> Valid {
        Valid::default()
    }

    /// How many times the hook has been called.
    pub fn count(&self) -> usize {
        self.0.count.load(Ordering::SeqCst)
    }

    /// Resolves once the hook has been called.
    pub async fn wait(&self) {
        loop {
            let n = self.0.notify.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if self.count() > 0 {
                return;
            }
            n.await;
        }
    }

    pub fn hook(&self) -> Arc<dyn Fn() + Send + Sync> {
        let v = self.0.clone();
        Arc::new(move || {
            v.count.fetch_add(1, Ordering::SeqCst);
            v.notify.notify_waiters();
        })
    }
}

/// What the handler runs over. Every location is named here (DSRV-RCV-001).
pub struct RecoveryDeps {
    /// The settings store's data directory.
    pub data_dir: PathBuf,
    /// The master key file.
    pub key_file: PathBuf,
    /// The built UI.
    pub ui_dir: PathBuf,
    /// The `--advanced` flag `GET /services/control` reports.
    pub advanced: bool,
    /// The port the recovery listener is bound to: a valid answer says `moved` when the normal dashboard will listen elsewhere.
    pub bound_port: Option<u16>,
    pub links: Arc<UnlockLinks>,
    /// The lifecycle lock the Stop takes (DASH-HOST-STACK-009), over a directory its caller names.
    pub lock: Arc<LifecycleLock>,
    pub stack: Arc<dyn StopAll>,
    pub notice: NoticeSink,
    /// Called once a response that found the store usable has been sent, or its client has gone, and every running Stop was answered.
    pub on_valid: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
struct Where {
    data: PathBuf,
    key: PathBuf,
    notice: NoticeSink,
}

impl Where {
    /// The options of every open (the store's types are not `Send`, so each blocking closure builds its own).
    fn opts(&self, key_optional: bool) -> StoreOptions {
        let mut o = StoreOptions::new(&self.data);
        o.key_file = Some(self.key.clone());
        o.profile = Profile::Dashboard;
        o.seed = false;
        o.key_optional = key_optional;
        o.warn = Some(Box::new(|_| {}));
        o.notice = Some(self.notice.notice());
        o
    }
}

/// A closure that runs when it is dropped: leaving recovery mode when a response is finished or gone, a Stop answered.
struct Guard(Option<Box<dyn FnOnce() + Send>>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

/// What one request holds until its response is sent or gone: the leave of recovery mode, so that it is never before the answer.
type Held = Arc<Mutex<Vec<Guard>>>;

tokio::task_local! {
    static HELD: Held;
}

/// The response with its body holding `guards`: they drop when the body is sent to its end or dropped (the client gone).
fn guarded(resp: Response, guards: Vec<Guard>) -> Response {
    let (parts, body) = resp.into_parts();
    let body = body.map_frame(move |f| {
        let _held = &guards;
        f
    });
    Response::from_parts(parts, Body::new(body))
}

fn store_fail(e: StoreError) -> Fail {
    Fail::Error(format!("StoreError: {}", e.message))
}

/// A blocking call off the async threads; a panic in it is a failed request with the panic's message.
async fn work<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(f).await.map_err(|e| {
        Fail::Error(match e.try_into_panic() {
            Ok(p) => format!("Error: {}", crate::stack::panic_message(p.as_ref())),
            Err(e) => e.to_string(),
        })
    })
}

/// The text of a string that goes to the store, to a file, to a comparison or into an answer: a lone UTF-16 surrogate, which
/// `JSON.parse` keeps and a Rust string cannot hold, is the marker the store's schema reads and refuses at its key (CORE-BND-001,
/// STORE-IO-007), and an answer writes it back as the code unit. Nothing is ever converted lossily on this path.
fn store_text(j: &Json) -> Option<String> {
    match j {
        Json::Str(Text::Utf8(t)) => Some(t.clone()),
        Json::Str(Text::Wide(_)) => {
            match cohost_store::json_api::parse(&boundary_text(j), "the text") {
                Ok(Value::String(marked)) => Some(marked),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The export passphrase: the text Node's UTF-8 encoding of it gives, where each lone surrogate is U+FFFD's bytes `EF BF BD`, so a
/// passphrase that holds one opens what the same passphrase opens in Node. It is compared by the key derivation alone, never stored,
/// written or echoed.
fn passphrase_text(j: &Json) -> Option<String> {
    match j {
        Json::Str(Text::Utf8(t)) => Some(t.clone()),
        Json::Str(Text::Wide(u)) => Some(String::from_utf16_lossy(u)),
        _ => None,
    }
}

fn issue(path: &str, message: &str) -> StoreIssue {
    StoreIssue {
        path: path.into(),
        message: message.into(),
    }
}

/// `{ok: false, issues}` as 400.
fn refuse(issues: Vec<StoreIssue>) -> Response {
    refused_write(&WriteResult::Invalid { issues }).expect("an invalid result is a refusal")
}

fn detail(status: StatusCode, message: &str) -> Response {
    json_reply(
        status,
        &obj(vec![("ok", Json::Bool(false)), ("detail", s(message))]),
    )
}

/// The failure of a request as the one error rule answers it (DSRV-RCV-006): a body over its cap is 413, a body that is not UTF-8 400,
/// anything else is logged with the path alone (never the query string) and answered 500 with a fixed text.
// @spec DSRV-RCV-006, DASH-SRV-HTTP-011, DASH-SRV-HTTP-018
fn finish(path: &str, result: Result<Response, Fail>) -> Response {
    match result {
        Ok(r) => r,
        Err(Fail::TooLarge) => crate::body::too_large(),
        Err(Fail::NotUtf8) => crate::body::not_utf8(),
        Err(Fail::Error(err)) => {
            tracing::error!(err = %err, path = %path, "config recovery: request failed");
            detail(StatusCode::INTERNAL_SERVER_ERROR, FAILED)
        }
    }
}

/// What a test sets to break the store between a request's check and the operation that follows it: it is called, in the blocking
/// closure and before the store is opened or read, with the operation's name (`session-key`, `tree`, `set`, `reset`, `reset-all`,
/// `key`, `discard` or `peek`). A panic in it is a failed read; a change it makes to the store files is a store that cannot be opened.
#[doc(hidden)]
pub type Fault = Arc<dyn Fn(&'static str) + Send + Sync>;

/// The recovery handler: shared state of one run of config recovery mode.
pub struct Recovery {
    d: RecoveryDeps,
    at: Where,
    cause: Mutex<Option<Cause>>,
    session: SessionCell,
    gate: Gate,
    first: OnceCell<()>,
    left: AtomicBool,
    stops: AtomicUsize,
    stops_done: Notify,
    fault: Mutex<Option<Fault>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Recovery {
    // @spec DSRV-RCV-001, DSRV-RCV-005
    pub fn new(d: RecoveryDeps) -> Arc<Recovery> {
        let session = SessionCell::default();
        Arc::new(Recovery {
            at: Where {
                data: d.data_dir.clone(),
                key: d.key_file.clone(),
                notice: d.notice.clone(),
            },
            gate: Gate::for_recovery(d.data_dir.clone(), session.clone()),
            session,
            cause: Mutex::new(None),
            first: OnceCell::new(),
            left: AtomicBool::new(false),
            stops: AtomicUsize::new(0),
            stops_done: Notify::new(),
            fault: Mutex::new(None),
            d,
        })
    }

    /// The routes of config recovery mode; the Host and Origin checks wrap it at the listener.
    pub fn router(self: &Arc<Self>) -> Router {
        Router::new().fallback(dispatch).with_state(self.clone())
    }

    fn cause(&self) -> Option<Cause> {
        *lock(&self.cause)
    }

    /// Installs a `Fault` (a test seam; nothing in the program does).
    #[doc(hidden)]
    pub fn inject_fault(&self, f: Fault) {
        *lock(&self.fault) = Some(f);
    }

    fn fault(&self) -> Option<Fault> {
        lock(&self.fault).clone()
    }

    /// Opens the store for one operation with the key optional, so a missing key is not a failure to open; a failure to open is the
    /// operation's own error, as in `withStore`, where the open and the call fail alike.
    async fn with_store_raw<T: Send + 'static>(
        &self,
        op: &'static str,
        f: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<Result<T, StoreError>, Fail> {
        let at = self.at.clone();
        let fault = self.fault();
        work(move || {
            if let Some(f) = &fault {
                f(op);
            }
            let mut store = Store::open(&at.opts(true))?;
            f(&mut store)
        })
        .await
    }

    /// `with_store_raw` for an operation whose `StoreError` is a failed request (500): a route that catches it uses `with_store_raw`.
    async fn with_store<T: Send + 'static>(
        &self,
        op: &'static str,
        f: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, Fail> {
        self.with_store_raw(op, f).await?.map_err(store_fail)
    }

    async fn peek(&self) -> Result<Option<StorePeek>, Fail> {
        let data = self.at.data.clone();
        let fault = self.fault();
        work(move || {
            if let Some(f) = &fault {
                f("peek");
            }
            peek_store(&data)
        })
        .await
    }

    async fn etag(&self) -> Result<Option<String>, Fail> {
        Ok(self
            .peek()
            .await?
            .and_then(|p| p.revision)
            .map(|r| r.to_string()))
    }

    /// Checks the store, records the cause and, while the cause is invalid settings (the master key can be used then), the session key.
    async fn check(&self) -> Result<Vec<StoreProblem>, Fail> {
        let at = self.at.clone();
        let problems = work(move || check_store(&at.opts(true)))
            .await?
            .map_err(store_fail)?;
        let cause = cause_of(&problems);
        *lock(&self.cause) = cause;
        self.session.set(None);
        if cause == Some(Cause::Invalid) {
            let key = self
                .with_store("session-key", |st| st.session_key())
                .await
                .ok()
                .flatten();
            self.session.set(key);
        }
        Ok(problems)
    }

    async fn tree(&self) -> Option<Map<String, Value>> {
        self.with_store("tree", |st| st.settings_tree()).await.ok()
    }

    /// Where the normal dashboard listens once the store is usable, said only when it is not the recovery listener's port.
    async fn moved(&self) -> Result<Vec<(&'static str, Json)>, Fail> {
        let port = recovery_address(self.peek().await?.as_ref()).port;
        Ok(match self.d.bound_port {
            Some(bound) if bound != port => vec![
                ("moved", Json::Bool(true)),
                ("port", Json::Num(f64::from(port))),
            ],
            _ => Vec::new(),
        })
    }

    /// Leaves recovery mode, once, when the answer is sent or its client has gone, so a dropped page cannot strand the server; a Stop
    /// still running is waited for first, so `docker compose stop` finishes and is answered before the listener closes (DSRV-RCV-002).
    // @spec DSRV-RCV-002
    fn leave(self: &Arc<Self>) {
        if self.left.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = self.clone();
        // The task logs to the subscriber of the request that found the store usable.
        let go = async move {
            loop {
                let n = this.stops_done.notified();
                tokio::pin!(n);
                n.as_mut().enable();
                if this.stops.load(Ordering::SeqCst) == 0 {
                    break;
                }
                n.await;
            }
            tracing::info!(
                "config recovery: the settings store can be used; leaving config recovery mode"
            );
            (this.d.on_valid)();
        }
        .with_current_subscriber();
        let runtime = tokio::runtime::Handle::current();
        // The request holds the guard until its response, whatever it is, has been sent or is gone (`Held`).
        let _ = HELD.try_with(|held| {
            lock(held).push(Guard(Some(Box::new(move || {
                runtime.spawn(go);
            }))));
        });
    }

    /// Answers a write that has been carried out: the fresh problem list, and leaving recovery mode when it is empty.
    async fn written(self: &Arc<Self>, what: &str) -> Result<Response, Fail> {
        let problems = self.check().await?;
        tracing::info!("config recovery: {what}");
        let n = problems.len();
        if n > 0 {
            tracing::info!(
                "config recovery: {n} problem{} remain{}",
                if n == 1 { "" } else { "s" },
                if n == 1 { "s" } else { "" }
            );
        } else {
            self.leave();
        }
        let valid = n == 0;
        let etag = self.etag().await?;
        let tree = self.tree().await;
        let shown = recovery_problems(&problems, tree.as_ref());
        let mut m = vec![("ok", Json::Bool(true))];
        if let Some(e) = etag {
            m.push(("etag", s(&e)));
        }
        m.push((
            "problems",
            Json::Arr(shown.iter().map(Problem::json).collect()),
        ));
        m.push(("valid", Json::Bool(valid)));
        if valid {
            m.extend(self.moved().await?);
        }
        Ok(json_reply(StatusCode::OK, &obj(m)))
    }

    /// `POST /stack/stop`: `docker compose stop` through the injected stack, under the lifecycle lock, answered with its result since
    /// this mode has no feed to carry it (DASH-HOST-RCV-019). Recovery mode is not left while it runs.
    // @spec DASH-HOST-RCV-019, DSRV-RCV-002, DSRV-RCV-008
    async fn stop(self: &Arc<Self>) -> Result<Response, Fail> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        let this = self.clone();
        let answered = Guard(Some(Box::new(move || {
            this.stops.fetch_sub(1, Ordering::SeqCst);
            this.stops_done.notify_waiters();
        })));
        let lock = self.d.lock.clone();
        let held = match work(move || lock.try_acquire_detailed("stop")).await? {
            Err(e) => return Err(Fail::Error(crate::stack::lock_error_text(&e))),
            Ok(Acquire::Busy { detail: d, .. }) => {
                return Ok(guarded(detail(StatusCode::CONFLICT, &d), vec![answered]));
            }
            Ok(Acquire::Acquired(g)) => g,
        };
        tracing::info!("config recovery: stop");
        // The lock is released however the stack ends, a panic included.
        let r = self.d.stack.stop_all().await;
        held.release();
        drop(held);
        if r.ok {
            let body = obj(vec![("ok", Json::Bool(true)), ("action", s("stop"))]);
            return Ok(guarded(json_reply(StatusCode::OK, &body), vec![answered]));
        }
        let why = r
            .detail
            .unwrap_or_else(|| "docker compose stop failed".into());
        tracing::error!(detail = %why, "config recovery: stop failed: {why}");
        Ok(guarded(
            detail(StatusCode::BAD_GATEWAY, &why),
            vec![answered],
        ))
    }
}

/// The routes in the order the Node handler tries them, over one request that runs to its end on its own task whether or not its client
/// stays (DSRV-RCV-007).
// @spec DSRV-RCV-006, DSRV-RCV-007, DASH-HOST-RCV-003, DASH-HOST-RCV-004, DASH-HOST-RCV-022
async fn dispatch(State(rec): State<Arc<Recovery>>, req: Request) -> Response {
    let target = parse_target(&req.uri().to_string());
    let path = target
        .as_ref()
        .map_or("(unparsable)".to_string(), |t| t.path.clone());
    let (parts, body) = req.into_parts();
    let held: Held = Arc::default();
    let result = to_the_end(HELD.scope(held.clone(), async move {
        handle(&rec, parts, body, target).await
    }))
    .await;
    // Whatever the request came to, the answer (a 500 included) holds what leaving recovery mode waits for: the answer is sent first.
    let guards = std::mem::take(&mut *lock(&held));
    guarded(finish(&path, result), guards)
}

async fn handle(
    rec: &Arc<Recovery>,
    parts: Parts,
    body: Body,
    target: Option<Target>,
) -> Result<Response, Fail> {
    // The first check, before the first request is answered: the session key the unlock link needs is read by it.
    rec.first
        .get_or_init(|| async {
            let _ = rec.check().await;
        })
        .await;
    let Some(target) = target else {
        return Err(Fail::Error(INVALID_URL.into()));
    };
    let (method, headers, path) = (&parts.method, &parts.headers, target.path.as_str());
    let ui = {
        let (dir, m, h, t) = (
            rec.d.ui_dir.clone(),
            method.clone(),
            headers.clone(),
            target.clone(),
        );
        blocking(move || handle_ui(&dir, "cohost", &m, &h, &t)).await?
    };
    if let Some(r) = ui {
        return r;
    }
    if path == "/health" {
        return Ok(text(StatusCode::OK, "ok"));
    }
    if *method == Method::GET && path == "/services/control" {
        let unlocked = rec.gate.has_session(headers).await;
        let body = obj(vec![
            ("runtime", s("compose")),
            ("advanced", Json::Bool(rec.d.advanced)),
            ("unlocked", Json::Bool(unlocked)),
        ]);
        return Ok(json_reply(StatusCode::OK, &body));
    }
    if let Some(r) = handle_unlock(&rec.gate, &rec.d.links, method, headers, &target).await {
        return r;
    }
    // The Access dialog's token check (DASH-HOST-RCV-022): the gate, then "unknown secret" for every path. It reads no body and writes
    // nothing; a secret is set on the Settings screen once the dashboard is back.
    if *method == Method::PUT && path.starts_with("/secrets/") {
        if let Some(refusal) = pass(&rec.gate, method, headers, true).await? {
            return Ok(refusal);
        }
        return Ok(detail(StatusCode::NOT_FOUND, "unknown secret"));
    }
    if *method == Method::GET && path == "/recovery" {
        return state(rec).await;
    }
    if *method == Method::POST && path == "/stack/stop" {
        if let Some(refusal) = pass(&rec.gate, method, headers, true).await? {
            return Ok(refusal);
        }
        return rec.stop().await;
    }
    if *method == Method::POST && (is_stack_post(path) || is_lifecycle_post(path)) {
        let at = rec.at.clone();
        let problems = work(move || check_store(&at.opts(true)))
            .await?
            .map_err(store_fail)?;
        let refusal = config_refusal(&problems).unwrap_or_else(|| RECOVERY_DETAIL.into());
        return Ok(detail(StatusCode::CONFLICT, &refusal));
    }
    let op = path
        .strip_prefix("/recovery/")
        .filter(|op| {
            *method == Method::POST
                && matches!(
                    *op,
                    "set"
                        | "reset"
                        | "reset-all"
                        | "restore"
                        | "import"
                        | "key"
                        | "discard-credentials"
                )
        })
        .map(str::to_string);
    let Some(op) = op else {
        return Ok(detail(StatusCode::SERVICE_UNAVAILABLE, RECOVERY_DETAIL));
    };
    write(rec, &op, &parts, body).await
}

fn is_stack_post(path: &str) -> bool {
    path.strip_prefix("/stack/")
        .is_some_and(|n| !n.is_empty() && !n.contains('/'))
}

fn is_lifecycle_post(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/services/") else {
        return false;
    };
    let mut parts = rest.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(id), Some("start" | "stop" | "restart"), None) if !id.is_empty()
    )
}

/// `GET /recovery`: the problem list, or `{active: false}` once the store is usable, which also leaves recovery mode.
// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-011
async fn state(rec: &Arc<Recovery>) -> Result<Response, Fail> {
    let problems = rec.check().await?;
    if problems.is_empty() {
        rec.leave();
        let mut m = vec![("active", Json::Bool(false))];
        m.extend(rec.moved().await?);
        return Ok(json_reply(StatusCode::OK, &obj(m)));
    }
    let peek = rec.peek().await?;
    let etag = peek
        .as_ref()
        .and_then(|p| p.revision)
        .map(|r| r.to_string());
    let tree = rec.tree().await;
    let shown = recovery_problems(&problems, tree.as_ref());
    let data = rec.at.data.clone();
    let backups = work(move || list_backups(&data)).await?;
    let mut m = vec![
        ("active", Json::Bool(true)),
        ("cause", s(rec.cause().map_or("", Cause::name))),
    ];
    if let Some(e) = etag {
        m.push(("etag", s(&e)));
    }
    m.push((
        "problems",
        Json::Arr(shown.iter().map(Problem::json).collect()),
    ));
    m.push((
        "backups",
        Json::Arr(
            backups
                .iter()
                .map(|b| obj(vec![("name", s(&b.name)), ("time", s(&b.time))]))
                .collect(),
        ),
    ));
    m.push((
        "gated",
        Json::Bool(peek.as_ref().is_some_and(|p| p.verifier.is_some())),
    ));
    Ok(json_reply(StatusCode::OK, &obj(m)))
}

fn wrong_cause(rec: &Recovery, want: &[Cause]) -> Option<Response> {
    let cause = rec.cause()?;
    if want.contains(&cause) {
        return None;
    }
    Some(detail(
        StatusCode::CONFLICT,
        &format!(
            "this action does not apply while the cause is {}",
            cause.text()
        ),
    ))
}

/// A `POST /recovery/<op>`: the verifier, the gate, the body, the store's check, then the operation.
// @spec DASH-HOST-RCV-005, DASH-HOST-RCV-006, DASH-HOST-RCV-007, DASH-HOST-RCV-024, DASH-HOST-RCV-025, DASH-HOST-RCV-026, DASH-HOST-RCV-027, DASH-HOST-RCV-028
// @spec DSRV-RCV-009, DSRV-RCV-010, DSRV-RCV-011, DASH-SRV-HTTP-015, DASH-SRV-HTTP-018
async fn write(rec: &Arc<Recovery>, op: &str, parts: &Parts, body: Body) -> Result<Response, Fail> {
    // A store whose verifier cannot be read (or holds none) is fixed on the host, as the owner's OS user (DASH-HOST-RCV-028).
    if rec.peek().await?.and_then(|p| p.verifier).is_none() {
        return Ok(detail(
            StatusCode::CONFLICT,
            &format!(
                "the settings store's token verifier cannot be read, so the dashboard cannot check the control token: fix it on the host with {HOST_COMMANDS}"
            ),
        ));
    }
    // Every recovery write passes the one gate, whatever address the full surface is bound to: no write is exempt (DASH-HOST-RCV-003).
    if let Some(refusal) = pass(&rec.gate, &parts.method, &parts.headers, true).await? {
        return Ok(refusal);
    }
    let limit = if op == "import" {
        IMPORT_LIMIT
    } else {
        BODY_LIMIT
    };
    let read = read_body(&parts.headers, body, limit).await?;
    if read.too_large {
        return Err(Fail::TooLarge);
    }
    let text = body_text(&read.data)?;
    let Some(body @ Json::Obj(_)) = Json::parse(&text) else {
        return Ok(body_issue("the body is not a JSON object"));
    };
    let problems = rec.check().await?;
    if problems.is_empty() {
        return Ok(detail(
            StatusCode::CONFLICT,
            "the settings store can be used: reload the page",
        ));
    }
    match op {
        "set" | "reset" | "reset-all" => edit(rec, op, &body, &problems).await,
        "restore" | "import" => {
            let want = [Cause::Damaged, Cause::MissingKey, Cause::Invalid];
            if let Some(r) = wrong_cause(rec, &want) {
                return Ok(r);
            }
            if op == "restore" {
                restore(rec, &body).await
            } else {
                import(rec, &body).await
            }
        }
        _ => {
            if let Some(r) = wrong_cause(rec, &[Cause::MissingKey]) {
                return Ok(r);
            }
            if op == "key" {
                key(rec, parts, &body).await
            } else {
                discard(rec, &body).await
            }
        }
    }
}

/// `set`, `reset` and `reset-all`: one write of the stored settings against the etag the page read.
async fn edit(
    rec: &Arc<Recovery>,
    op: &str,
    body: &Json,
    problems: &[StoreProblem],
) -> Result<Response, Fail> {
    if let Some(r) = wrong_cause(rec, &[Cause::Invalid]) {
        return Ok(r);
    }
    let etag = body.get("etag").and_then(store_text);
    let path = body.get("path").and_then(store_text);
    let Some(etag) = etag.filter(|_| op == "reset-all" || path.is_some()) else {
        let message = if op == "reset-all" {
            "the body must be { etag: string }"
        } else {
            "the body must be { etag: string, path: string, ... }"
        };
        return Ok(refuse(vec![issue("", message)]));
    };
    let current = rec.etag().await?;
    if current.as_deref() != Some(etag.as_str()) {
        let mut m = vec![("ok", Json::Bool(false))];
        if let Some(c) = current {
            m.push(("etag", s(&c)));
        }
        return Ok(json_reply(StatusCode::CONFLICT, &obj(m)));
    }
    let opts = WriteOptions {
        expected_revision: Some(match expected_revision(&etag) {
            n if n >= 0.0 && n <= i64::MAX as f64 => ExpectedRevision::Is(n as i64),
            _ => ExpectedRevision::NoRevision,
        }),
        ..WriteOptions::default()
    };
    let tree = rec.tree().await;
    let shown = recovery_problems(problems, tree.as_ref());
    let path = path.unwrap_or_default();
    let (result, what) = match op {
        "set" => {
            if !can_set_key(&path) {
                return Ok(refuse(vec![issue(
                    &path,
                    "this key cannot be set on its own: reset it, or set its keys one at a time",
                )]));
            }
            let value = match body.get("value") {
                None => Value::Null,
                Some(v) => match store_text(v) {
                    Some(typed) => input_value(&path, &typed),
                    None => cohost_store::json_api::parse(&boundary_text(v), "the value")
                        .map_err(store_fail)?,
                },
            };
            let p = path.clone();
            let r = rec
                .with_store("set", move |st| set(st, &p, &value, &opts))
                .await?;
            (r, format!("set {path}"))
        }
        "reset" => {
            let Some(found) = shown
                .iter()
                .find(|x| x.reset && (x.path == path || reset_path_of(&x.path) == path))
            else {
                return Ok(refuse(vec![issue(
                    &path,
                    "no failing key at this path can be reset",
                )]));
            };
            let key = reset_path_of(&found.path).to_string();
            let k = key.clone();
            let r = rec
                .with_store("reset", move |st| st.reset_key(&k, &opts))
                .await?;
            (r, format!("reset {key}"))
        }
        _ => {
            let mut keys: Vec<String> = Vec::new();
            for x in shown.iter().filter(|x| x.reset) {
                let k = reset_path_of(&x.path).to_string();
                if !keys.contains(&k) {
                    keys.push(k);
                }
            }
            let outer: Vec<String> = keys
                .iter()
                .filter(|k| {
                    !keys
                        .iter()
                        .any(|o| o != *k && k.starts_with(&format!("{o}.")))
                })
                .cloned()
                .collect();
            let n = outer.len();
            let r = rec
                .with_store("reset-all", move |st| st.reset_keys(&outer, &opts))
                .await?;
            (
                r,
                format!("reset all ({n} key{})", if n == 1 { "" } else { "s" }),
            )
        }
    };
    if let Some(refusal) = refused_write(&result) {
        return Ok(refusal);
    }
    rec.written(&what).await
}

/// `set` of one key, or of one entry of a stored list: the list is read, the entry replaced and the whole list written.
fn set(
    st: &mut Store,
    path: &str,
    value: &Value,
    opts: &WriteOptions,
) -> Result<WriteResult, StoreError> {
    let entry = path.strip_suffix(']').and_then(|p| {
        let open = p.rfind('[')?;
        let (list, idx) = (&p[..open], &p[open + 1..]);
        (!list.is_empty() && !idx.is_empty() && idx.bytes().all(|b| b.is_ascii_digit()))
            .then(|| (list.to_string(), idx.to_string()))
    });
    let Some((list, idx)) = entry else {
        return st.set_key(path, value, opts);
    };
    let tree = st.settings_tree()?;
    let Some(Value::Array(stored)) = get_in(&tree, &list) else {
        return Ok(WriteResult::Invalid {
            issues: vec![issue(
                path,
                "the store holds no list here: reset it or set the whole list",
            )],
        });
    };
    let Some(at) = idx.parse::<usize>().ok().filter(|i| *i <= MAX_INDEX) else {
        return Ok(WriteResult::Invalid {
            issues: vec![issue(path, "the index is out of range")],
        });
    };
    let mut next = stored.clone();
    if next.len() <= at {
        next.resize(at + 1, Value::Null);
    }
    next[at] = value.clone();
    st.set_key(&list, &Value::Array(next), opts)
}

/// `restore`: a listed backup replaces the store.
// @spec DASH-HOST-RCV-024
async fn restore(rec: &Arc<Recovery>, body: &Json) -> Result<Response, Fail> {
    let name = body.get("backup").and_then(store_text);
    let data = rec.at.data.clone();
    let listed = work(move || list_backups(&data)).await?;
    let Some(name) = name.filter(|n| listed.iter().any(|b| &b.name == n)) else {
        return Ok(detail(
            StatusCode::NOT_FOUND,
            "no listed backup has that name",
        ));
    };
    let at = rec.at.clone();
    let source = backup_dir(&at.data).join(&name);
    let restored = work(move || restore_backup(&source, &at.opts(false))).await?;
    if let Err(e) = restored {
        return Ok(detail(StatusCode::BAD_REQUEST, &e.message));
    }
    rec.written(&format!("restored {name}")).await
}

/// `import`: an export file replaces the stored settings, its credentials opened with the passphrase.
// @spec DASH-HOST-RCV-025
async fn import(rec: &Arc<Recovery>, body: &Json) -> Result<Response, Fail> {
    let text = body.get("text").and_then(store_text);
    let passphrase = body.get("passphrase");
    let well_formed = text.is_some() && matches!(passphrase, None | Some(Json::Str(_)));
    let (true, Some(text)) = (well_formed, text) else {
        return Ok(refuse(vec![issue(
            "",
            "the body must be { text: string, passphrase?: string }",
        )]));
    };
    let passphrase = passphrase.and_then(passphrase_text);
    let (plan, issues) = work(move || {
        let (mut plan, mut issues) = read_export(&text);
        if issues.is_empty()
            && let Some(sealed) = plan.sealed.as_ref()
        {
            match passphrase.as_deref() {
                None | Some("") => issues.push(issue(
                    "secrets",
                    "the export holds credentials: give its passphrase",
                )),
                Some(p) => {
                    let (values, more) = open_secrets(sealed, p);
                    issues.extend(more);
                    plan.secrets = Some(values);
                }
            }
        }
        (plan, issues)
    })
    .await?;
    if !issues.is_empty() {
        return Ok(refuse(issues));
    }
    let at = rec.at.clone();
    let imported = work(move || import_to_store(&plan, at.opts(false), false)).await?;
    let outcome = match imported {
        Ok(o) => o,
        Err(e) => {
            let issues = if e.issues.is_empty() {
                vec![issue("", &e.message)]
            } else {
                e.issues
            };
            return Ok(refuse(issues));
        }
    };
    match outcome.result {
        WriteResult::Committed { .. } => {}
        WriteResult::Conflict { .. } => {
            return Ok(refuse(vec![issue(
                "",
                "the store changed during the import; try again",
            )]));
        }
        WriteResult::Invalid { issues } => return Ok(refuse(issues)),
    }
    rec.written("imported").await
}

/// `key`: the recovery key restores the key file, accepted from this machine only, whatever the Host header says.
// @spec DASH-HOST-RCV-026
async fn key(rec: &Arc<Recovery>, parts: &Parts, body: &Json) -> Result<Response, Fail> {
    let peer = parts
        .extensions
        .get::<crate::relay_ws::Peer>()
        .and_then(|p| p.address.as_deref());
    if !cohost_control::config::is_loopback_peer(peer) {
        return Ok(detail(
            StatusCode::FORBIDDEN,
            "the recovery key is accepted only from this machine: restore it on the host with mise run config:key -- --restore",
        ));
    }
    let Some(key) = body.get("recoveryKey").and_then(store_text) else {
        return Ok(refuse(vec![issue(
            "recoveryKey",
            "the body must be { recoveryKey: string }",
        )]));
    };
    // `try { await withStore(...) } catch (e) { if (!(e instanceof StoreError)) throw e; 400 }`: a store that cannot be opened is as much
    // a 400 as a key it refuses.
    let restored = rec
        .with_store_raw("key", move |st| st.restore_key(&key))
        .await?;
    if let Err(e) = restored {
        return Ok(detail(StatusCode::BAD_REQUEST, &e.message));
    }
    rec.written("key restored").await
}

/// `discard-credentials`: every stored credential and generated key is deleted under a new key, which is shown on the terminal alone.
// @spec DASH-HOST-RCV-027
async fn discard(rec: &Arc<Recovery>, body: &Json) -> Result<Response, Fail> {
    let confirmed = body
        .get("confirm")
        .and_then(store_text)
        .is_some_and(|c| c == DISCARD_CONFIRMATION);
    if !confirmed {
        return Ok(detail(
            StatusCode::BAD_REQUEST,
            &format!("type \"{DISCARD_CONFIRMATION}\" to confirm"),
        ));
    }
    let sink = rec.d.notice.clone();
    rec.with_store("discard", move |st| st.reset_credentials(&sink.notice()))
        .await?;
    rec.written("credentials discarded").await
}
