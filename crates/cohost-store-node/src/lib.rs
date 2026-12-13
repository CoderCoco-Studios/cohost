//! The napi wrapper of `cohost-store`: it converts between napi values and the functions of the pure crate and holds no logic of its own
//! (CORE-LAY-003). A failure is thrown as an error whose message is the JSON of `json_api::error_json` (CORE-BND-002). The store is the one
//! object that stays live across the boundary (CORE-BND-001); calls on it run one at a time in call order (CORE-BND-010), and a call on a
//! closed handle fails as kind `closed` (CORE-BND-008). A handle that was never closed is closed when it is collected and when the
//! process exits (CORE-BND-009). A bearer check is settled from its checker's own thread through a deferred
//! promise, so it takes no thread of Node's shared pool (STORE-TOK-006).

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use cohost_store::codec::{ExportSecrets, ImportParts, ImportPlan};
use cohost_store::error::StoreError;
use cohost_store::json_api::{self as api, Sink};
use cohost_store::projection::ProjectionUnit;
use cohost_store::store::Store;
use cohost_store::token::{BearerChecker, BearerResult, NewToken};
use cohost_store::turns::Turns;
use napi::bindgen_prelude::{AsyncTask, Object};
use napi::{Env, Error, JsDeferred, Result, Status, Task};
use napi_derive::napi;
use serde_json::{Value, json};

fn fail(e: StoreError) -> Error {
    Error::new(Status::GenericFailure, api::error_json(&e))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn text(v: &Value) -> String {
    v.to_string()
}

fn answer(r: BearerResult) -> String {
    match r {
        BearerResult::Ok => "ok",
        BearerResult::Bad => "bad",
        BearerResult::Busy => "busy",
    }
    .to_string()
}

/// A job that runs off the Node thread and resolves with JSON text.
pub struct JsonTask(Option<Box<dyn FnOnce() -> std::result::Result<String, String> + Send>>);

impl Task for JsonTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<String> {
        match self.0.take() {
            Some(job) => job().map_err(|json| Error::new(Status::GenericFailure, json)),
            None => Err(Error::new(Status::GenericFailure, "the job already ran")),
        }
    }

    fn resolve(&mut self, _env: Env, output: String) -> Result<String> {
        Ok(output)
    }
}

fn job(
    f: impl FnOnce() -> std::result::Result<String, StoreError> + Send + 'static,
) -> AsyncTask<JsonTask> {
    AsyncTask::new(JsonTask(Some(Box::new(move || {
        f().map_err(|e| api::error_json(&e))
    }))))
}

/// A job whose failure is already the error's JSON, with the outlets' text in it.
fn job_json(
    f: impl FnOnce() -> std::result::Result<String, String> + Send + 'static,
) -> AsyncTask<JsonTask> {
    AsyncTask::new(JsonTask(Some(Box::new(f))))
}

/// What a deferred promise is resolved with on the Node thread.
type Resolver = Box<dyn FnOnce(Env) -> Result<String> + Send>;

/// What settles a promise of JSON text, from any thread.
struct Settle(JsDeferred<String, Resolver>);

impl Settle {
    /// `Ok` resolves the promise with the text, `Err` rejects it with the error's JSON.
    fn settle(self, r: std::result::Result<String, StoreError>) {
        match r {
            Ok(text) => self.0.resolve(Box::new(move |_| Ok(text))),
            Err(e) => self.0.reject(fail(e)),
        }
    }
}

/// A promise of JSON text and what settles it.
fn promised(env: &Env) -> Result<(Settle, Object<'_>)> {
    let (deferred, promise) = env.create_deferred::<String, Resolver>()?;
    Ok((Settle(deferred), promise))
}

/// A store as its handle and the jobs of its calls share it: `None` once it is closed.
type Shared = Mutex<Option<Store>>;

/// The bearer checkers of each Node environment, by the environment's address, and the environments that have a cleanup hook.
static CHECKERS: Mutex<Vec<(usize, Weak<BearerChecker>)>> = Mutex::new(Vec::new());
static HOOKED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// The open stores of each Node environment, by the environment's address, which the cleanup hook closes (CORE-BND-009).
static STORES: Mutex<Vec<(usize, Weak<Shared>)>> = Mutex::new(Vec::new());

/// Closes the open stores of one Node environment, or of every one. Closing a store rolls back a transaction it had open; a call
/// still running finishes first.
fn close_stores(env: Option<usize>) {
    let open: Vec<Arc<Shared>> = {
        let mut all = lock(&STORES);
        let open = all
            .iter()
            .filter(|(e, _)| env.is_none_or(|id| *e == id))
            .filter_map(|(_, s)| s.upgrade())
            .collect();
        all.retain(|(e, _)| env.is_some_and(|id| *e != id));
        open
    };
    for store in open {
        lock(&store).take();
    }
}

/// What the C library runs when the process exits: `process.exit`, and a signal Node turns into one, end the process without
/// tearing its environment down, so no cleanup hook runs.
extern "C" fn close_every_store() {
    close_stores(None);
}

/// Notes an open store, so that it is closed when the process exits by any path Node handles: a normal exit tears the environment
/// down and runs its cleanup hook, and every other exit runs `close_every_store`.
// @spec CORE-BND-009
fn close_at_exit(env: &Env, store: &Arc<Shared>) {
    static AT_EXIT: std::sync::Once = std::sync::Once::new();
    AT_EXIT.call_once(|| {
        // SAFETY: `atexit` takes a function of the C calling convention that takes nothing, returns nothing and never unwinds;
        // `close_every_store` is one, and it is a static item, so it outlives the process's exit.
        unsafe {
            libc::atexit(close_every_store);
        }
    });
    let mut all = lock(&STORES);
    all.retain(|(_, s)| s.strong_count() > 0);
    all.push((env.raw() as usize, Arc::downgrade(store)));
}

/// A bearer checker that is stopped when its Node environment is torn down, so no thread of it outlives the environment
/// (STORE-TOK-006).
fn new_checker(env: &Env) -> Result<Arc<BearerChecker>> {
    let id = env.raw() as usize;
    let checker = Arc::new(BearerChecker::new());
    {
        let mut all = lock(&CHECKERS);
        all.retain(|(_, c)| c.strong_count() > 0);
        all.push((id, Arc::downgrade(&checker)));
    }
    let mut hooked = lock(&HOOKED);
    if !hooked.contains(&id) {
        env.add_env_cleanup_hook(id, |id| {
            lock(&HOOKED).retain(|e| *e != id);
            let mine: Vec<Arc<BearerChecker>> = {
                let mut all = lock(&CHECKERS);
                let mine = all
                    .iter()
                    .filter(|(e, _)| *e == id)
                    .filter_map(|(_, c)| c.upgrade())
                    .collect();
                all.retain(|(e, _)| *e != id);
                mine
            };
            for checker in mine {
                checker.stop();
            }
            close_stores(Some(id));
        })?;
        hooked.push(id);
    }
    Ok(checker)
}

/// The crate's version, which the facade compares with the one it was built against (CORE-BND-007).
#[napi]
pub fn version() -> String {
    cohost_store::VERSION.to_string()
}

/// The open settings store.
#[napi]
pub struct StoreHandle {
    inner: Arc<Shared>,
    /// The line of this handle's calls: each runs when the calls made before it have ended (CORE-BND-010).
    turns: Arc<Turns>,
    checker: Arc<BearerChecker>,
    out: Sink,
}

impl StoreHandle {
    /// Runs a call on the open store when the calls made before it have ended; a closed handle fails as `closed`.
    // @spec CORE-BND-008, CORE-BND-010
    fn with<T>(
        &self,
        f: impl FnOnce(&mut Store) -> std::result::Result<T, StoreError>,
    ) -> Result<T> {
        let turn = self.turns.take();
        turn.wait();
        let mut guard = lock(&self.inner);
        match guard.as_mut() {
            Some(s) => f(s).map_err(fail),
            None => Err(fail(StoreError::new(
                "closed",
                "the settings store is closed",
            ))),
        }
    }
}

#[napi]
impl StoreHandle {
    /// Opens the store (`api::options_from_json` names the options); the warnings it gave wait in `take_output`.
    #[napi(constructor)]
    pub fn new(env: &Env, options: String) -> Result<Self> {
        let out: Sink = Arc::new(Mutex::new(Vec::new()));
        let failed = |e: StoreError, out: &Sink| {
            Error::new(Status::GenericFailure, api::error_json_with_out(&e, out))
        };
        let opts = api::options_from_json(&options, &out).map_err(|e| failed(e, &out))?;
        let store = Store::open(&opts).map_err(|e| failed(e, &out))?;
        let inner = Arc::new(Mutex::new(Some(store)));
        let checker = new_checker(env)?;
        close_at_exit(env, &inner);
        Ok(Self {
            inner,
            turns: Turns::new(),
            checker,
            out,
        })
    }

    /// The warnings calls gave since the last call, as a JSON list of `{stream, text}`.
    #[napi]
    pub fn take_output(&self) -> String {
        text(&json!(std::mem::take(&mut *lock(&self.out))))
    }

    /// Closes the store; a second close does nothing, and a call that was running finishes first.
    #[napi]
    pub fn close(&self) {
        let turn = self.turns.take();
        turn.wait();
        lock(&self.inner).take();
    }

    #[napi]
    pub fn info(&self) -> Result<String> {
        self.with(|s| {
            Ok(text(&json!({
                "file": s.file(), "keyFile": s.key_file(), "dataDir": s.data_dir(), "storeId": s.store_id()?, "busyTimeoutMs": s.busy_timeout_ms(),
                "keyProblem": s.key_problem().map(|e| serde_json::from_str::<Value>(&api::error_json(e)).unwrap_or(Value::Null)),
            })))
        })
    }

    #[napi]
    pub fn revision(&self) -> Result<f64> {
        self.with(|s| s.revision().map(|r| r as f64))
    }

    #[napi]
    pub fn sections(&self) -> Result<String> {
        self.with(|s| s.sections().map(|v| text(&Value::Object(v))))
    }

    #[napi]
    pub fn settings_tree(&self) -> Result<String> {
        self.with(|s| s.settings_tree().map(|v| text(&Value::Object(v))))
    }

    #[napi]
    pub fn config(&self) -> Result<String> {
        self.with(|s| s.config().map(|v| text(&v)))
    }

    #[napi]
    pub fn issues(&self) -> Result<String> {
        self.with(|s| s.issues().map(|i| text(&api::issues_json(&i))))
    }

    #[napi]
    pub fn personality(&self) -> Result<Option<String>> {
        self.with(|s| s.personality())
    }

    #[napi]
    pub fn expressions_raw(&self) -> Result<Option<String>> {
        self.with(|s| s.expressions_raw().map(|v| v.map(|v| text(&v))))
    }

    #[napi]
    pub fn secret_paths(&self) -> Result<String> {
        self.with(|s| s.secret_paths().map(|v| text(&json!(v))))
    }

    #[napi]
    pub fn secret(&self, path: String) -> Result<Option<String>> {
        self.with(|s| s.secret(&path))
    }

    #[napi]
    pub fn secret_values(&self) -> Result<String> {
        self.with(|s| s.secret_values().map(|v| text(&json!(v))))
    }

    #[napi]
    pub fn verify_rows(&self) -> Result<()> {
        self.with(|s| s.verify_rows())
    }

    #[napi]
    pub fn stack_read(&self) -> Result<String> {
        self.with(|s| {
            s.stack_read()
                .map(|r| text(&json!({"config": r.config, "credentials": r.credentials})))
        })
    }

    #[napi]
    pub fn write(&self, change: String, options: String) -> Result<String> {
        self.with(|s| {
            let r = s.write(
                &api::change_from_json(&change)?,
                &api::write_options_from_json(&options)?,
            )?;
            Ok(text(&api::write_result_json(&r)))
        })
    }

    #[napi]
    pub fn set_key(&self, path: String, value: String, options: String) -> Result<String> {
        self.with(|s| {
            let v = api::parse(&value, "the value")?;
            Ok(text(&api::write_result_json(&s.set_key(
                &path,
                &v,
                &api::write_options_from_json(&options)?,
            )?)))
        })
    }

    #[napi]
    pub fn reset_key(&self, path: String, options: String) -> Result<String> {
        self.with(|s| {
            Ok(text(&api::write_result_json(&s.reset_key(
                &path,
                &api::write_options_from_json(&options)?,
            )?)))
        })
    }

    #[napi]
    pub fn reset_keys(&self, paths: String, options: String) -> Result<String> {
        self.with(|s| {
            let list: Vec<String> = serde_json::from_str(&paths)
                .map_err(|e| StoreError::new("usage", format!("the paths are not JSON: {e}")))?;
            Ok(text(&api::write_result_json(&s.reset_keys(
                &list,
                &api::write_options_from_json(&options)?,
            )?)))
        })
    }

    #[napi]
    pub fn has_verifier(&self) -> Result<bool> {
        self.with(|s| s.has_verifier())
    }

    /// Sets the control token: the one given, or with none a token the store generates, which is the value returned
    /// (settings-store STORE-TOK-001).
    #[napi]
    pub fn set_token(&self, token: Option<String>) -> Result<Option<String>> {
        self.with(|s| {
            s.set_token(match &token {
                Some(given) => NewToken::Given(given),
                None => NewToken::Generated,
            })
        })
    }

    /// Checks a presented bearer value: answered at once when it cannot verify, was remembered or finds the line full, else from the
    /// checker's own thread; the store is locked only to read the verifier and to store a listener key.
    #[napi]
    pub fn check_bearer<'env>(&self, env: &'env Env, value: String) -> Result<Object<'env>> {
        let (settle, promise) = promised(env)?;
        let turn = self.turns.take();
        turn.wait();
        let verifier = match lock(&self.inner).as_ref().map(Store::verifier_text) {
            Some(Ok(verifier)) => verifier,
            Some(Err(e)) => {
                settle.settle(Err(e));
                return Ok(promise);
            }
            None => {
                settle.settle(Err(StoreError::new(
                    "closed",
                    "the settings store is closed",
                )));
                return Ok(promise);
            }
        };
        drop(turn);
        let (inner, turns, verified) = (self.inner.clone(), self.turns.clone(), value.clone());
        self.checker.submit(verifier, value, move |r| {
            settle.settle(r.and_then(|r| {
                if r == BearerResult::Ok {
                    let turn = turns.take();
                    turn.wait();
                    if let Some(s) = lock(&inner).as_mut() {
                        s.adopt_listener_key(&verified)?;
                    }
                }
                Ok(answer(r))
            }));
        });
        Ok(promise)
    }

    #[napi]
    pub fn session_key(&self) -> Result<Option<String>> {
        self.with(|s| s.session_key().map(|k| k.map(|k| api::b64(&k))))
    }

    /// The stored ears listener key, for tests: the app reads it from the crate (settings-store STORE-TOK-007).
    #[napi]
    pub fn ears_listener_key(&self) -> Result<Option<String>> {
        self.with(|s| s.ears_listener_key())
    }

    #[napi]
    pub fn state_key(&self, unit: String) -> Result<String> {
        self.with(|s| s.state_key(&unit).map(|k| api::b64(&k)))
    }

    #[napi]
    pub fn recovery_key(&self) -> Result<String> {
        self.with(|s| s.recovery_key())
    }

    #[napi]
    pub fn recovery_key_unconfirmed(&self) -> Result<bool> {
        self.with(|s| s.recovery_key_unconfirmed())
    }

    #[napi]
    pub fn confirm_recovery_key(&self) -> Result<()> {
        self.with(|s| s.confirm_recovery_key())
    }

    #[napi]
    pub fn rotate_key(&self) -> Result<()> {
        self.with(|s| s.rotate_key())
    }

    #[napi]
    pub fn restore_key(&self, recovery: String) -> Result<()> {
        self.with(|s| s.restore_key(&recovery))
    }

    #[napi]
    pub fn reset_credentials(&self) -> Result<()> {
        self.with(|s| s.reset_credentials())
    }

    #[napi]
    pub fn replace_from(&self, source: String) -> Result<f64> {
        self.with(|s| s.replace_from(Path::new(&source)).map(|r| r as f64))
    }

    /// Takes a backup off the Node thread; resolves with the file written.
    #[napi]
    pub fn backup(&self, keep: Option<String>) -> AsyncTask<JsonTask> {
        let (inner, turn) = (self.inner.clone(), self.turns.take());
        job(move || {
            turn.wait();
            match lock(&inner).as_ref() {
                Some(s) => s
                    .backup(keep.as_deref().map(Path::new))
                    .map(|p| p.to_string_lossy().into_owned()),
                None => Err(StoreError::new("closed", "the settings store is closed")),
            }
        })
    }

    #[napi]
    pub fn daily_backup(&self, now_unix_secs: f64) -> Result<Option<String>> {
        self.with(|s| {
            cohost_store::store::daily_backup(s, now_unix_secs as i64)
                .map(|p| p.map(|p| p.to_string_lossy().into_owned()))
        })
    }

    #[napi]
    pub fn projection_of(&self, unit: String) -> Result<String> {
        self.with(|s| {
            let u = ProjectionUnit::from_json(&parse(&unit)?)?;
            cohost_store::projection::projection_of(s, &u).map(|v| text(&v))
        })
    }

    #[napi]
    pub fn write_projections(&self, root: String, only: Option<String>) -> Result<()> {
        self.with(|s| {
            let only: Option<Vec<ProjectionUnit>> = match only {
                None => None,
                Some(t) => match parse(&t)? {
                    Value::Array(a) => Some(
                        a.iter()
                            .map(ProjectionUnit::from_json)
                            .collect::<std::result::Result<_, _>>()?,
                    ),
                    _ => return Err(StoreError::new("usage", "the units must be a list")),
                },
            };
            cohost_store::projection::write_projections(s, Path::new(&root), only.as_deref())
        })
    }

    /// The stack read and every projection from one read transaction; writes the projections and returns the stack read.
    #[napi]
    pub fn project_stack(&self, root: String) -> Result<String> {
        self.with(|s| {
            cohost_store::projection::project_stack(s, Path::new(&root))
                .map(|r| text(&json!({"config": r.config, "credentials": r.credentials})))
        })
    }

    #[napi]
    pub fn credentials_message(&self, unit: String) -> Result<Option<String>> {
        self.with(|s| {
            cohost_store::delivery::credentials_message(s, &unit)
                .map(|m| m.map(|m| text(&m.to_json())))
        })
    }

    #[napi]
    pub fn pocket_token(&self) -> Result<String> {
        self.with(|s| cohost_store::delivery::pocket_token(s))
    }

    #[napi]
    pub fn apply_personality_outbox(&self, data: String) -> Result<String> {
        self.with(|s| {
            use cohost_store::outbox::{OutboxResult, apply_personality_outbox};
            Ok(text(
                &match apply_personality_outbox(s, Path::new(&data))? {
                    OutboxResult::None => json!({"outcome": "none"}),
                    OutboxResult::Applied { revision } => {
                        json!({"outcome": "applied", "revision": revision})
                    }
                    OutboxResult::Kept { reason, message } => {
                        json!({"outcome": "kept", "reason": reason, "message": message})
                    }
                },
            ))
        })
    }

    #[napi]
    pub fn export_store(&self, passphrase: Option<String>) -> Result<String> {
        self.with(|s| cohost_store::codec::export_store(s, passphrase.as_deref()))
    }

    #[napi]
    pub fn plan_change(&self, plan: String) -> Result<String> {
        self.with(|s| {
            let (change, summary) = cohost_store::codec::plan_change(
                s,
                &ImportPlan::from_json(&api::parse(&plan, "the import plan")?)?,
            )?;
            Ok(text(
                &json!({"change": api::change_to_json(&change), "summary": summary.to_json()}),
            ))
        })
    }

    /// Imports a plan: validates, takes a backup unless `dry_run`, writes. Resolves with `{result, summary}`.
    #[napi]
    pub fn import_plan(&self, plan: String, dry_run: bool) -> AsyncTask<JsonTask> {
        let (inner, turn) = (self.inner.clone(), self.turns.take());
        job(move || {
            turn.wait();
            let plan = ImportPlan::from_json(&api::parse(&plan, "the import plan")?)?;
            match lock(&inner).as_mut() {
                Some(s) => {
                    let (result, summary) = cohost_store::codec::import_plan(s, &plan, dry_run)?;
                    Ok(text(
                        &json!({"result": api::write_result_json(&result), "summary": summary.to_json()}),
                    ))
                }
                None => Err(StoreError::new("closed", "the settings store is closed")),
            }
        })
    }
}

/// The value of JSON text that names units, which holds no setting's text and reaches no write: read as `serde_json` reads it.
fn parse(t: &str) -> std::result::Result<Value, StoreError> {
    serde_json::from_str(t).map_err(|e| StoreError::new("usage", format!("not JSON: {e}")))
}

fn with_sink(
    options: &str,
    f: impl FnOnce(cohost_store::store::StoreOptions) -> std::result::Result<Value, StoreError>,
) -> std::result::Result<String, String> {
    let sink: Sink = Arc::new(Mutex::new(Vec::new()));
    let opts =
        api::options_from_json(options, &sink).map_err(|e| api::error_json_with_out(&e, &sink))?;
    match f(opts) {
        Ok(value) => Ok(api::with_out(value, &sink)),
        Err(e) => Err(api::error_json_with_out(&e, &sink)),
    }
}

/// The problems that stop the store's use, off the Node thread: `{value: [{cause, message, path?}], out}`.
#[napi]
pub fn check_store(options: String) -> AsyncTask<JsonTask> {
    job_json(move || {
        with_sink(&options, |o| {
            let problems = cohost_store::store::check_store(&o)?;
            Ok(json!(
                problems
                    .iter()
                    .map(|p| {
                        let mut v = json!({"cause": p.cause, "message": p.message});
                        if let Some(path) = &p.path {
                            v["path"] = json!(path);
                        }
                        v
                    })
                    .collect::<Vec<_>>()
            ))
        })
    })
}

/// Restores a backup, off the Node thread: `{value: revision, out}`.
#[napi]
pub fn restore_backup(source: String, options: String) -> AsyncTask<JsonTask> {
    job_json(move || {
        with_sink(&options, |o| {
            cohost_store::store::restore_backup(Path::new(&source), &o).map(|r| json!(r))
        })
    })
}

/// Imports a plan into the store at `options`, off the Node thread: `{value: {result, summary, moved?, damaged?}, out}`.
#[napi]
pub fn import_to_store(plan: String, options: String, dry_run: bool) -> AsyncTask<JsonTask> {
    job_json(move || {
        with_sink(&options, |o| {
            let out = cohost_store::codec::import_to_store(
                &ImportPlan::from_json(&api::parse(&plan, "the import plan")?)?,
                o,
                dry_run,
            )?;
            let mut v = json!({"result": api::write_result_json(&out.result), "summary": out.summary.to_json()});
            if let Some(m) = &out.moved {
                v["moved"] = json!(m.to_string_lossy());
                v["damaged"] = json!(out.damaged);
            }
            Ok(v)
        })
    })
}

#[napi]
pub fn peek_store(data: String) -> Option<String> {
    cohost_store::store::peek_store(Path::new(&data)).map(|p| {
        text(&json!({"verifier": p.verifier, "dashboard": p.dashboard, "revision": p.revision}))
    })
}

#[napi]
pub fn list_backups(data: String) -> String {
    text(&json!(
        cohost_store::store::list_backups(Path::new(&data))
            .iter()
            .map(|b| json!({"name": b.name, "time": b.time}))
            .collect::<Vec<_>>()
    ))
}

#[napi]
pub fn move_damaged_aside(data: String) -> Result<String> {
    cohost_store::store::move_damaged_aside(Path::new(&data))
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(fail)
}

/// Reads an export, given as the JSON text of its text, so an unpaired UTF-16 surrogate in it reaches the crate (CORE-BND-001).
#[napi]
pub fn read_export(source: String) -> Result<String> {
    let source = match api::parse(&source, "the export's text").map_err(fail)? {
        Value::String(s) => s,
        _ => return Err(fail(StoreError::new("usage", "the export must be text"))),
    };
    let (plan, issues) = cohost_store::codec::read_export(&source);
    Ok(text(
        &json!({"plan": plan.to_json(), "issues": api::issues_json(&issues)}),
    ))
}

#[napi]
pub fn read_parts(parts: String) -> Result<String> {
    let v = api::parse(&parts, "the parts").map_err(fail)?;
    let part = |k: &str| v.get(k).and_then(Value::as_str).map(String::from);
    let (plan, issues) = cohost_store::codec::read_parts(&ImportParts {
        settings: part("settings"),
        personality: part("personality"),
        expressions: part("expressions"),
        secrets: part("secrets"),
    });
    Ok(text(
        &json!({"plan": plan.to_json(), "issues": api::issues_json(&issues)}),
    ))
}

#[napi]
pub fn open_secrets(sealed: String, passphrase: String) -> Result<String> {
    let v = parse(&sealed).map_err(fail)?;
    let object = |k: &str| {
        v.get(k).and_then(Value::as_object).cloned().ok_or_else(|| {
            fail(StoreError::new(
                "usage",
                "the sealed credentials need kdf and values",
            ))
        })
    };
    let (values, issues) = cohost_store::codec::open_secrets(
        &ExportSecrets {
            kdf: object("kdf")?,
            values: object("values")?,
        },
        &passphrase,
    );
    Ok(text(
        &json!({"values": values, "issues": api::issues_json(&issues)}),
    ))
}

#[napi]
pub fn generate_token() -> Result<String> {
    cohost_store::token::generate_token().map_err(fail)
}

#[napi]
pub fn make_verifier(token: String) -> Result<String> {
    cohost_store::token::make_verifier(&token)
        .map(|v| v.to_json())
        .map_err(fail)
}

#[napi]
pub fn parse_verifier(verifier: String) -> Option<String> {
    cohost_store::token::parse_verifier(Some(&verifier)).map(|v| v.to_json())
}

#[napi]
pub fn ears_listener_key(token: String) -> String {
    cohost_store::token::ears_listener_key(&token)
}

/// The id of a key given as base64url.
#[napi]
pub fn key_id(key: String) -> Result<String> {
    api::key_id_of_b64(&key).ok_or_else(|| fail(StoreError::new("usage", "not a 32-byte key")))
}

/// The key a recovery key's text holds, as base64url, or nothing when the text is not a recovery key.
#[napi]
pub fn parse_key(text: String) -> Option<String> {
    cohost_store::keys::parse_key(&text).map(|k| api::b64(&k))
}

/// Creates the master key file, or reads the one another program made first: `{key, created}`, the key as base64url.
#[napi]
pub fn create_key_file(file: String) -> Result<String> {
    cohost_store::keys::create_key_file(Path::new(&file))
        .map(|(k, created)| text(&json!({"key": api::b64(&k), "created": created})))
        .map_err(fail)
}

#[napi]
pub fn key_file_path(test_env: bool, named: Option<String>, home: String) -> Result<String> {
    cohost_store::keys::key_file_path(test_env, named.as_deref(), Path::new(&home))
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(fail)
}

#[napi]
pub fn section_of(path: String) -> Option<String> {
    cohost_store::store::section_of(&path).map(String::from)
}

#[napi]
pub fn split_settings(tree: String) -> Result<String> {
    let v = api::parse(&tree, "the settings tree").map_err(fail)?;
    let s = cohost_store::store::split_settings(&v);
    Ok(text(
        &json!({"sections": s.sections, "issues": api::issues_json(&s.issues), "credentials": s.credentials}),
    ))
}

#[napi]
pub fn assemble_settings(sections: String) -> Result<String> {
    match api::parse(&sections, "the sections").map_err(fail)? {
        Value::Object(m) => Ok(text(&Value::Object(
            cohost_store::store::assemble_settings(&m),
        ))),
        _ => Err(fail(StoreError::new(
            "usage",
            "the sections must be a mapping",
        ))),
    }
}

#[napi]
pub fn projected_units() -> String {
    text(&json!(
        cohost_store::projection::projected_units()
            .iter()
            .map(ProjectionUnit::to_json)
            .collect::<Vec<_>>()
    ))
}

#[napi]
pub fn personality_units() -> String {
    text(&json!(
        cohost_store::projection::personality_units()
            .iter()
            .map(ProjectionUnit::to_json)
            .collect::<Vec<_>>()
    ))
}

#[napi]
pub fn expressions_units() -> String {
    text(&json!(
        cohost_store::projection::expressions_units()
            .iter()
            .map(ProjectionUnit::to_json)
            .collect::<Vec<_>>()
    ))
}

/// A bearer checker of its own, for a program that holds the verifier's text without a store (the dashboard's recovery mode).
#[napi]
pub struct NativeChecker {
    inner: Arc<BearerChecker>,
}

#[napi]
impl NativeChecker {
    #[napi(constructor)]
    pub fn new(env: &Env) -> Result<Self> {
        Ok(Self {
            inner: new_checker(env)?,
        })
    }

    /// Checks `value` against the verifier text, from the checker's own thread: `ok`, `bad` or `busy`.
    #[napi]
    pub fn check<'env>(
        &self,
        env: &'env Env,
        verifier: Option<String>,
        value: String,
    ) -> Result<Object<'env>> {
        let (settle, promise) = promised(env)?;
        self.inner.submit(verifier, value, move |r| {
            settle.settle(r.map(answer));
        });
        Ok(promise)
    }

    /// How many scrypt computations this checker ran.
    #[napi]
    pub fn computed(&self) -> f64 {
        self.inner.computed() as f64
    }
}
