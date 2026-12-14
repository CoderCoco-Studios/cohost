//! Setup mode's request handler (DSRV-SETUP-001; DASH-HOST-SETUP-001 to -010): what the server answers while the settings store can be
//! used and holds no control token. The owner session sets the token, reads the recovery key, confirms it and finishes; everyone else
//! gets the UI's files, `/health`, `GET /services/control`, `GET /setup`, `GET /recovery` and refusals.
//!
//! The handler resolves no default location: the store's directory, its key file, the UI directory, the owner key and the leave hook are
//! all in `SetupDeps`, and only the library's start names them. It holds no open store: each request that needs the store opens it for
//! its own work on the blocking pool, one at a time (DSRV-OWN-004).
use crate::access::{Asked, Gate, OwnerKey, Tier, UnlockLinks, handle_unlock, pass, pass_tier};
use crate::body::{body_text, read_body};
use crate::files::handle_ui;
use crate::guards::{Target, parse_target};
use crate::reads::json_response;
use crate::recovery::{Guard, guarded, recovery_address};
use crate::routes::{Fail, INVALID_URL, blocking, text, to_the_end};
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use cohost_store::error::StoreError;
use cohost_store::store::{Profile, Store, StoreOptions, peek_store};
use cohost_store::token::{NewToken, parse_verifier};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::instrument::WithSubscriber;

/// What every route setup mode does not serve answers (DASH-HOST-SETUP-002).
pub const SETUP_DETAIL: &str =
    "cohost is not set up yet: setup is finished in the cohost app's window";
/// What `POST /unlock/link` answers in setup mode: no session can be made, so there is no link to make (DASH-HOST-SETUP-002).
pub const NO_LINK_DETAIL: &str = "cohost is not set up yet, so no unlock link can be made: setup is finished in the cohost app's window";
/// What the setup writes answer outside setup mode (DASH-HOST-SETUP-004).
pub const NOT_IN_SETUP: &str = "the dashboard is not in setup mode: a control token is already set";
const NO_TOKEN_YET: &str = "no control token is set yet: set one before finishing setup";
const FINISHED: &str = "setup is finished: the dashboard is starting";
pub(crate) const NO_KEY: &str = "the recovery key cannot be shown: the key file cannot be read";
pub(crate) const BAD_TOKEN_BODY: &str = "the body must be { generate: true } or { token: string }, the token at least 32 characters long";
const FAILED: &str = "the request failed; the dashboard's log has the details";
pub(crate) const BODY_LIMIT: usize = 64 * 1024;
/// What `POST /access/token` answers in setup mode (DASH-SHELL-ACC-016).
pub const TOKEN_IN_SETUP: &str =
    "no control token is set yet: the token is set on the setup screen, in the cohost app's window";

/// What the handler runs over. Every location is named here (DSRV-SETUP-001).
pub struct SetupDeps {
    /// The settings store's data directory.
    pub data_dir: PathBuf,
    /// The master key file.
    pub key_file: PathBuf,
    /// The built UI.
    pub ui_dir: PathBuf,
    /// Whether the app runs in the installed layout (DASH-SRV-BUILD-005).
    pub installed: bool,
    /// The `--advanced` flag `GET /services/control` reports.
    pub advanced: bool,
    /// The port the setup listener is bound to: the answer of `POST /setup/finish` says `moved` when the normal dashboard will listen
    /// elsewhere.
    pub bound_port: Option<u16>,
    /// The nonces of the app links the caller asks for (DSRV-EMB-025); no route of this mode makes one.
    pub links: Arc<UnlockLinks>,
    /// The run's owner key (DASH-SHELL-OWN-001), which the start hands to each mode's handler in turn (DSRV-OWN-001).
    pub owner: OwnerKey,
    /// Called once, after the answer of `POST /setup/finish` is sent or its client has gone.
    pub on_finish: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
struct Where {
    data: PathBuf,
    key: PathBuf,
}

impl Where {
    /// The options of every open (the store's types are not `Send`, so each blocking closure builds its own). Nothing is seeded and no
    /// key is created: the start made the store, and a request only works on it.
    fn opts(&self) -> StoreOptions {
        let mut o = StoreOptions::new(&self.data);
        o.key_file = Some(self.key.clone());
        o.profile = Profile::Dashboard;
        o.seed = false;
        o.create_key = false;
        o.key_optional = true;
        o.warn = Some(Box::new(|_| {}));
        o
    }
}

/// The setup handler: shared state of one run of setup mode.
pub struct Setup {
    d: SetupDeps,
    at: Where,
    gate: Gate,
    /// One store call at a time, in the order the requests took it (DSRV-OWN-004).
    turn: tokio::sync::Mutex<()>,
    /// `POST /setup/finish` was answered 200: the token is not replaced from here on (DASH-HOST-SETUP-004).
    finished: AtomicBool,
    ended: AtomicBool,
}

fn detail(status: StatusCode, message: &str) -> Result<Response, Fail> {
    json_response(status, &json!({"ok": false, "detail": message}), true)
}

fn store_fail(e: &StoreError) -> Fail {
    Fail::Error(format!("StoreError: {}", e.message))
}

/// The failure of a request (DASH-HOST-SETUP-009): a body over its cap is 413, a body that is not UTF-8 400, anything else is logged with
/// the path alone and answered 500 with a fixed text, so no answer carries an error's text.
pub(crate) fn finish(path: &str, result: Result<Response, Fail>) -> Response {
    match result {
        Ok(r) => r,
        Err(Fail::TooLarge) => crate::body::too_large(),
        Err(Fail::NotUtf8) => crate::body::not_utf8(),
        Err(Fail::Error(err)) => {
            tracing::error!(err = %err, path = %path, "setup: request failed");
            detail(StatusCode::INTERNAL_SERVER_ERROR, FAILED).unwrap_or_else(|_| {
                let mut r = Response::new(Body::from(FAILED));
                *r.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
                r
            })
        }
    }
}

impl Setup {
    // @spec DSRV-SETUP-001
    pub fn new(d: SetupDeps) -> Arc<Setup> {
        Arc::new(Setup {
            at: Where {
                data: d.data_dir.clone(),
                key: d.key_file.clone(),
            },
            gate: Gate::for_setup(d.owner.clone()),
            turn: tokio::sync::Mutex::new(()),
            finished: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            d,
        })
    }

    /// The routes of setup mode; the Host and Origin checks wrap it at the listener.
    pub fn router(self: &Arc<Self>) -> Router {
        Router::new().fallback(dispatch).with_state(self.clone())
    }

    /// Ends the run's interest: an unlocker made over this run refuses from here on.
    pub(crate) fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// One call of the store, opened for it, on the blocking pool, after every call that was asked for before it (DSRV-OWN-004).
    // @spec DSRV-OWN-004
    async fn with_store<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<Result<T, StoreError>, Fail> {
        let _turn = self.turn.lock().await;
        let at = self.at.clone();
        blocking(move || {
            let mut store = Store::open(&at.opts())?;
            f(&mut store)
        })
        .await
    }

    /// Whether the store holds a token verifier, through the read-only peek: nothing is opened, written or decrypted for it.
    async fn token_set(&self) -> Result<bool, Fail> {
        let data = self.at.data.clone();
        let peek = blocking(move || peek_store(&data)).await?;
        Ok(peek.is_some_and(|p| parse_verifier(p.verifier.as_deref()).is_some()))
    }
}

// @spec DASH-HOST-SETUP-002, DASH-HOST-SETUP-009, DASH-SHELL-ACC-016
async fn dispatch(State(setup): State<Arc<Setup>>, req: Request) -> Response {
    let target = parse_target(&req.uri().to_string());
    let path = target
        .as_ref()
        .map_or("(unparsable)".to_string(), |t| t.path.clone());
    let (parts, body) = req.into_parts();
    // The request runs to its end on a task of its own whether or not its client stays (DSRV-OWN-004): a token that began to be set is
    // set, and a finish that was answered leaves the mode.
    let result = to_the_end(async move { handle(&setup, parts, body, target).await }).await;
    finish(&path, result)
}

async fn handle(
    setup: &Arc<Setup>,
    parts: Parts,
    body: Body,
    target: Option<Target>,
) -> Result<Response, Fail> {
    let Some(target) = target else {
        return Err(Fail::Error(INVALID_URL.into()));
    };
    let (method, headers, path) = (&parts.method, &parts.headers, target.path.as_str());
    let ui = {
        let (dir, installed, m, h, t) = (
            setup.d.ui_dir.clone(),
            setup.d.installed,
            method.clone(),
            headers.clone(),
            target.clone(),
        );
        blocking(move || handle_ui(&dir, installed, "cohost", &m, &h, &t)).await?
    };
    if let Some(r) = ui {
        return r;
    }
    if path == "/health" {
        return Ok(text(StatusCode::OK, "ok"));
    }
    let asked = Asked::of(&parts);
    if *method == Method::GET && path == "/services/control" {
        // No session exists in this mode; `owner` says whether the page shows the setup screen (DASH-SHELL-OWN-006).
        let body = json!({
            "runtime": "compose",
            "advanced": setup.d.advanced,
            "unlocked": false,
            "owner": setup.gate.is_owner(&asked),
        });
        return json_response(StatusCode::OK, &body, true);
    }
    // No route makes a link here: an ordinary link would give nothing, there being no session key (DASH-HOST-SETUP-002).
    if *method == Method::POST && path == "/unlock/link" {
        return detail(StatusCode::CONFLICT, NO_LINK_DETAIL);
    }
    if let Some(r) = handle_unlock(&setup.gate, &setup.d.links, &asked, &target).await {
        return r;
    }
    match (method.as_str(), path) {
        // The token is this mode's own to set, on the setup screen (DASH-SHELL-ACC-016): nothing is read and nothing changes.
        ("POST", "/access/token") => detail(StatusCode::CONFLICT, TOKEN_IN_SETUP),
        ("GET", "/setup") => state(setup, &asked).await,
        ("GET", "/recovery") => recovery_state(setup).await,
        ("POST", "/setup/token") => {
            if let Some(refusal) = pass_tier(&setup.gate, &asked, Tier::Owner, true).await? {
                return Ok(refusal);
            }
            set_token(setup, &parts, body).await
        }
        ("POST", "/setup/finish") => {
            if let Some(refusal) = pass_tier(&setup.gate, &asked, Tier::Owner, true).await? {
                return Ok(refusal);
            }
            finish_setup(setup).await
        }
        ("GET", "/store/recovery-key") => {
            if let Some(refusal) = pass_tier(&setup.gate, &asked, Tier::Owner, true).await? {
                return Ok(refusal);
            }
            recovery_key(setup).await
        }
        ("POST", "/recovery/key-confirmed") => {
            if let Some(refusal) = pass(&setup.gate, &asked, true).await? {
                return Ok(refusal);
            }
            key_confirmed(setup).await
        }
        _ => detail(StatusCode::SERVICE_UNAVAILABLE, SETUP_DETAIL),
    }
}

/// `GET /setup` in setup mode: that setup is active, whether the asker is the owner and whether a token is set, and nothing else.
// @spec DASH-HOST-SETUP-003
async fn state(setup: &Setup, asked: &Asked<'_>) -> Result<Response, Fail> {
    let body = json!({
        "active": true,
        "owner": setup.gate.is_owner(asked),
        "tokenSet": setup.token_set().await?,
    });
    json_response(StatusCode::OK, &body, true)
}

/// `GET /recovery` in setup mode: `{active: false}`, with the flag of an unconfirmed recovery key (DASH-HOST-RCV-029).
// @spec DASH-HOST-SETUP-002, DASH-HOST-RCV-029
async fn recovery_state(setup: &Setup) -> Result<Response, Fail> {
    let unconfirmed = setup
        .with_store(|st| st.recovery_key_unconfirmed())
        .await?
        .map_err(|e| store_fail(&e))?;
    let body = if unconfirmed {
        json!({"active": false, "recoveryKeyUnconfirmed": true})
    } else {
        json!({"active": false})
    };
    json_response(StatusCode::OK, &body, true)
}

/// The token a body asks for: `{generate: true}` or `{token: <string>}` and nothing else.
pub(crate) enum Wanted {
    Generated,
    Given(String),
}

impl Wanted {
    /// Sets this token through the store's one operation (STORE-TOK-001): the generated token, when the store made one.
    pub(crate) fn set(&self, store: &mut Store) -> Result<Option<String>, StoreError> {
        match self {
            Wanted::Generated => store.set_token(NewToken::Generated),
            Wanted::Given(t) => store.set_token(NewToken::Given(t)),
        }
    }
}

pub(crate) fn wanted(text: &str) -> Option<Wanted> {
    let Ok(Value::Object(body)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    if body.len() != 1 {
        return None;
    }
    match (body.get("generate"), body.get("token")) {
        (Some(Value::Bool(true)), None) => Some(Wanted::Generated),
        (None, Some(Value::String(t))) => Some(Wanted::Given(t.clone())),
        _ => None,
    }
}

/// `POST /setup/token`: the store sets a token it generates, which this one answer carries, or the owner's own (settings-store
/// STORE-TOK-001). The generated token goes from the store's return value into the response body and is held nowhere else
/// (DSRV-OWN-005).
// @spec DASH-HOST-SETUP-004, DSRV-OWN-005
async fn set_token(setup: &Arc<Setup>, parts: &Parts, body: Body) -> Result<Response, Fail> {
    let read = read_body(&parts.headers, body, BODY_LIMIT).await?;
    if read.too_large {
        return Err(Fail::TooLarge);
    }
    let Some(wanted) = wanted(&body_text(&read.data)?) else {
        return detail(StatusCode::BAD_REQUEST, BAD_TOKEN_BODY);
    };
    if setup.finished.load(Ordering::SeqCst) {
        return detail(StatusCode::CONFLICT, FINISHED);
    }
    let set = setup.with_store(move |st| wanted.set(st)).await?;
    let generated = match set {
        Ok(generated) => generated,
        // The store's refusal of a short token names no token (STORE-TOK-001).
        Err(e) if e.kind == "usage" => return detail(StatusCode::BAD_REQUEST, &e.message),
        Err(e) => return Err(store_fail(&e)),
    };
    tracing::info!("setup: the control token was set");
    let body = match generated {
        Some(token) => json!({"ok": true, "token": token}),
        None => json!({"ok": true}),
    };
    json_response(StatusCode::OK, &body, true)
}

/// `POST /setup/finish`: refused while no token is set; otherwise answered, and the mode is left once the answer is sent or its client
/// has gone (DSRV-SETUP-001).
// @spec DASH-HOST-SETUP-005, DSRV-SETUP-001
async fn finish_setup(setup: &Arc<Setup>) -> Result<Response, Fail> {
    // Under the store's turn, so a token that is being set is set before the finish reads whether one is.
    let turn = setup.turn.lock().await;
    if !setup.token_set().await? {
        return detail(StatusCode::CONFLICT, NO_TOKEN_YET);
    }
    let first = !setup.finished.swap(true, Ordering::SeqCst);
    drop(turn);
    let mut body = json!({"ok": true});
    let data = setup.at.data.clone();
    let port = recovery_address(blocking(move || peek_store(&data)).await?.as_ref()).port;
    if setup.d.bound_port.is_some_and(|bound| bound != port) {
        body["moved"] = json!(true);
        body["port"] = json!(port);
    }
    let answer = json_response(StatusCode::OK, &body, true)?;
    if !first {
        return Ok(answer);
    }
    // The leave is held by the answer's body: it runs when the body is sent to its end or dropped, never before.
    let this = setup.clone();
    let go = async move {
        tracing::info!("setup is finished");
        (this.d.on_finish)();
    }
    .with_current_subscriber();
    let runtime = tokio::runtime::Handle::current();
    Ok(guarded(
        answer,
        vec![Guard::new(move || {
            runtime.spawn(go);
        })],
    ))
}

/// `GET /store/recovery-key` in setup mode: the key file's text, for the owner alone (DASH-SET-STORE-008). The key goes from the
/// store's return value into the response body and is held nowhere else (DSRV-OWN-005).
// @spec DASH-HOST-SETUP-002, DASH-SET-STORE-008, DSRV-OWN-005
async fn recovery_key(setup: &Setup) -> Result<Response, Fail> {
    match setup.with_store(|st| st.recovery_key()).await? {
        Ok(key) => json_response(
            StatusCode::OK,
            &json!({"ok": true, "recoveryKey": key}),
            true,
        ),
        Err(_) => detail(StatusCode::CONFLICT, NO_KEY),
    }
}

/// `POST /recovery/key-confirmed` in setup mode: the store clears the flag, 204 (DASH-HOST-RCV-029).
// @spec DASH-HOST-RCV-029
async fn key_confirmed(setup: &Setup) -> Result<Response, Fail> {
    setup
        .with_store(|st| st.confirm_recovery_key())
        .await?
        .map_err(|e| store_fail(&e))?;
    tracing::info!("the recovery key is marked as saved");
    let mut r = Response::new(Body::empty());
    *r.status_mut() = StatusCode::NO_CONTENT;
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(r)
}

/// Whether a request names one of the setup routes: `GET /setup`, `POST /setup/token` and `POST /setup/finish`.
pub fn is_setup_route(parts: &Parts, target: &Target) -> bool {
    match parts.method {
        Method::GET => target.path == "/setup",
        Method::POST => matches!(target.path.as_str(), "/setup/token" | "/setup/finish"),
        _ => false,
    }
}

/// The answer to a request `is_setup_route` named in normal mode and in config recovery mode: `GET /setup` says setup is not active,
/// and the two writes, owner-only as in setup mode (DASH-SHELL-OWN-005), answer the owner 409. The body is never read.
// @spec DASH-HOST-SETUP-003, DASH-HOST-SETUP-004, DASH-SHELL-OWN-005
pub async fn handle_outside_setup(gate: &Gate, parts: &Parts) -> Result<Response, Fail> {
    if parts.method == Method::GET {
        return json_response(StatusCode::OK, &json!({"active": false}), true);
    }
    if let Some(refusal) = pass_tier(gate, &Asked::of(parts), Tier::Owner, true).await? {
        return Ok(refusal);
    }
    detail(StatusCode::CONFLICT, NOT_IN_SETUP)
}
