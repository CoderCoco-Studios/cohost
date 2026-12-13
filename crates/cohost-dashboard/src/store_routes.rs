//! The store routes of normal mode (DSRV-OWN-004 to -006): `POST /access/token`, which replaces the control token
//! (DASH-SHELL-ACC-013), `GET /store` and the `/store/*` routes of the Store screen (DASH-SET-STORE-001 to -012). Each is a call of
//! the store crate on the blocking pool through the server's one store, and a write runs on a task of its own, so it finishes when
//! its client has gone. The routes hold no store logic: the token's length, the passphrase's length, the import's plan and the
//! restore's checks are the crate's to refuse. The full surface only: the LAN listener's allow-list holds none of them
//! (DASH-HOST-002).
//!
//! Three values are ever put in an answer (STORE-APP-003, DSRV-OWN-005): a generated control token, the recovery key and the ears
//! listener key, each passed from the store's return value into the one body that carries it. No line logged here names a value a
//! request or an answer carried.
use crate::access::{Asked, Tier, pass_tier};
use crate::body::{body_text, read_body};
use crate::guards::Target;
use crate::reads::{json_response, store_failure};
use crate::recovery::{Guard, guarded};
use crate::routes::{App, Fail, blocking, to_the_end};
use crate::setup::{BAD_TOKEN_BODY, BODY_LIMIT, NO_KEY, Wanted, wanted};
use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use cohost_control::manifest::service_manifest;
use cohost_store::codec::{ImportPlan, export_store, import_plan, open_secrets, read_export};
use cohost_store::error::{StoreError, StoreIssue};
use cohost_store::paths::backup_dir;
use cohost_store::recovery::{list_backups, restore_backup};
use cohost_store::store::{Profile, Store, StoreOptions, WriteResult, check_store};
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// The unit that holds the ears listener key in memory until it is restarted (settings-store STORE-TOK-002).
const LISTENER_KEY_UNIT: &str = "ears";

/// Whether a request names a store route.
pub fn is_store_route(parts: &Parts, target: &Target) -> bool {
    route_of(&parts.method, &target.path).is_some()
}

/// The store routes, each with the tier that guards it (DASH-SRV-CTRL-004, DASH-SRV-CTRL-011, DASH-SHELL-OWN-005).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Token,
    State,
    Backup,
    Restore,
    Export,
    Import,
    RecoveryKey,
    RotateKey,
    ResetCredentials,
    ListenerKey,
}

fn route_of(method: &Method, path: &str) -> Option<Route> {
    Some(match (method.as_str(), path) {
        ("POST", "/access/token") => Route::Token,
        ("GET", "/store") => Route::State,
        ("POST", "/store/backups") => Route::Backup,
        ("POST", "/store/restore") => Route::Restore,
        ("POST", "/store/export") => Route::Export,
        ("POST", "/store/import") => Route::Import,
        ("GET", "/store/recovery-key") => Route::RecoveryKey,
        ("POST", "/store/rotate-key") => Route::RotateKey,
        ("POST", "/store/reset-credentials") => Route::ResetCredentials,
        ("GET", "/store/listener-key") => Route::ListenerKey,
        _ => return None,
    })
}

impl Route {
    /// The tier a request passes before anything of it is read; `GET /store` is a read of the full surface and has none.
    fn tier(self) -> Option<Tier> {
        match self {
            Route::State => None,
            Route::Token => Some(Tier::Token),
            Route::RecoveryKey | Route::RotateKey => Some(Tier::Owner),
            Route::Backup
            | Route::Restore
            | Route::Export
            | Route::Import
            | Route::ResetCredentials
            | Route::ListenerKey => Some(Tier::Gate),
        }
    }
}

/// The answer to a request `is_store_route` named.
// @spec DSRV-OWN-004, DSRV-OWN-005
pub async fn handle_store(
    app: &Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    let Some(route) = route_of(&parts.method, &target.path) else {
        return Err(Fail::Error("not a store route".into()));
    };
    if route == Route::Token {
        return replace_token(app, parts, body).await;
    }
    let (method, headers) = (parts.method.clone(), parts.headers.clone());
    let local = crate::access::is_local(&parts.extensions);
    let app = app.clone();
    // The tier and what follows it are one task, which runs to its end whether or not its client stays (DSRV-OWN-004).
    to_the_end(async move {
        if let Some(tier) = route.tier() {
            let asked = Asked {
                method: &method,
                headers: &headers,
                local,
            };
            if let Some(refused) = pass_tier(&app.gate, &asked, tier, true).await? {
                return Ok(refused);
            }
        }
        match route {
            Route::Token => Err(Fail::Error("not a store route".into())),
            Route::State => state(&app).await,
            Route::Backup => backup(&app).await,
            Route::Restore => restore(&app, &headers, body).await,
            Route::Export => export(&app, &headers, body).await,
            Route::Import => import(&app, &headers, body).await,
            Route::RecoveryKey => recovery_key(&app).await,
            Route::RotateKey => rotate_key(&app, &headers, body).await,
            Route::ResetCredentials => reset_credentials(&app, &headers, body).await,
            Route::ListenerKey => listener_key(&app).await,
        }
    })
    .await
}

fn refusal(status: StatusCode, message: &str) -> Result<Response, Fail> {
    json_response(status, &json!({"ok": false, "detail": message}), true)
}

/// What a body of `POST /access/token` asks for, or the 400 that answers it: the body is read under the 64 KiB cap.
pub(crate) async fn token_body(
    headers: &HeaderMap,
    body: Body,
) -> Result<Result<Wanted, Response>, Fail> {
    let read = read_body(headers, body, BODY_LIMIT).await?;
    if read.too_large {
        return Err(Fail::TooLarge);
    }
    Ok(match wanted(&body_text(&read.data)?) {
        Some(w) => Ok(w),
        None => Err(refusal(StatusCode::BAD_REQUEST, BAD_TOKEN_BODY)?),
    })
}

/// The answer of a replacement (DASH-SHELL-ACC-013): the generated token, in this one body and nowhere else (DSRV-OWN-005), the
/// running units that hold the replaced listener key, and whether the desktop audio helper runs.
pub(crate) fn replaced(
    generated: Option<String>,
    running: &[String],
    helper: bool,
) -> Result<Response, Fail> {
    let restart: Vec<&str> = running
        .iter()
        .map(String::as_str)
        .filter(|id| *id == LISTENER_KEY_UNIT)
        .collect();
    let mut body = json!({"ok": true, "restart": restart, "helper": helper});
    if let Some(token) = generated {
        body["token"] = Value::String(token);
    }
    json_response(StatusCode::OK, &body, true)
}

/// The store's answer to a `set_token` as the route's: a refused token is the 400 whose text names no token (STORE-TOK-001).
pub(crate) fn set_outcome(
    set: Result<Option<String>, StoreError>,
) -> Result<Result<Option<String>, Response>, Fail> {
    match set {
        Ok(generated) => Ok(Ok(generated)),
        Err(e) if e.kind == "usage" => Ok(Err(refusal(StatusCode::BAD_REQUEST, &e.message)?)),
        Err(e) => Err(store_failure(&e)),
    }
}

/// `POST /access/token` in normal mode: the current token as a bearer or the owner session, never a session cookie alone; the store
/// sets the token, the gate drops what it held of the replaced one before the answer (DSRV-OWN-006), and the line is logged with no
/// token.
// @spec DASH-SHELL-ACC-013, DASH-SRV-CTRL-004, DSRV-OWN-004, DSRV-OWN-005, DSRV-OWN-006
async fn replace_token(app: &Arc<App>, parts: &Parts, body: Body) -> Result<Response, Fail> {
    let (method, headers) = (parts.method.clone(), parts.headers.clone());
    let local = crate::access::is_local(&parts.extensions);
    let app = app.clone();
    // The gate and what follows it are one task, which runs to its end whether or not its client stays: a replacement that was asked
    // for with the token is made.
    to_the_end(async move {
        let asked = Asked {
            method: &method,
            headers: &headers,
            local,
        };
        if let Some(refused) = pass_tier(&app.gate, &asked, Tier::Token, true).await? {
            return Ok(refused);
        }
        let wanted = match token_body(&headers, body).await? {
            Ok(w) => w,
            Err(answer) => return Ok(answer),
        };
        let store = app.store.clone();
        let set =
            blocking(move || wanted.set(&mut store.lock().unwrap_or_else(|e| e.into_inner())))
                .await?;
        let generated = match set_outcome(set)? {
            Ok(generated) => generated,
            Err(answer) => return Ok(answer),
        };
        app.gate.forget();
        tracing::info!("the control token was replaced");
        replaced(generated, &app.feed.running_units(), app.helpers.runs())
    })
    .await
}

// ------------------------------------------------------------------------------------------------------------- the Store screen

/// The cap of an import's body (DASH-SET-STORE-005).
const IMPORT_LIMIT: usize = 1024 * 1024;
/// What the owner types to rotate the master key (DASH-SET-STORE-010) and to delete every credential (DASH-SET-STORE-011).
const ROTATE_CONFIRMATION: &str = "rotate key";
const RESET_CONFIRMATION: &str = "delete credentials";
const NO_LISTENER_KEY: &str =
    "the store holds no ears listener key: it is made when the control token is next set or used";
const BAD_EXPORT_BODY: &str =
    "the body must be { secrets: false } or { secrets: true, passphrase: string }";
const BAD_IMPORT_BODY: &str =
    "the body must be { text: string, passphrase?: string, dryRun: boolean, etag?: string }";
/// The names of the store's documents in an import's summary; every other name is a section's.
const DOCUMENTS: [&str; 2] = ["personality", "expressions"];

/// Runs a store call on the blocking pool under the server's one store's lock (DSRV-OWN-004).
async fn with_store<T: Send + 'static>(
    app: &App,
    f: impl FnOnce(&mut Store) -> T + Send + 'static,
) -> Result<T, Fail> {
    let store = app.store.clone();
    blocking(move || f(&mut store.lock().unwrap_or_else(|e| e.into_inner()))).await
}

/// How the open store's own file and key file are opened again or checked: the options `server::read_settings` opened it with.
fn options_of(store: &Store) -> StoreOptions {
    let mut o = StoreOptions::new(store.data_dir());
    o.key_file = Some(store.key_file().to_path_buf());
    o.profile = Profile::Dashboard;
    o.warn = Some(Box::new(|_| {}));
    o
}

/// The JSON object of a body read under `limit`, or the 400 `bad` answers; a body over the cap is the 413 of every route.
async fn object_body(
    headers: &HeaderMap,
    body: Body,
    limit: usize,
) -> Result<Option<Map<String, Value>>, Fail> {
    let read = read_body(headers, body, limit).await?;
    if read.too_large {
        return Err(Fail::TooLarge);
    }
    Ok(
        match serde_json::from_str::<Value>(&body_text(&read.data)?) {
            Ok(Value::Object(m)) => Some(m),
            _ => None,
        },
    )
}

/// Whether a body is `{confirm: <phrase>}` and nothing else.
async fn confirmed(headers: &HeaderMap, body: Body, phrase: &str) -> Result<bool, Fail> {
    Ok(object_body(headers, body, BODY_LIMIT)
        .await?
        .is_some_and(|m| m.len() == 1 && m.get("confirm").and_then(Value::as_str) == Some(phrase)))
}

fn issues_answer(issues: &[StoreIssue]) -> Result<Response, Fail> {
    let list: Vec<Value> = issues
        .iter()
        .map(|i| json!({"path": i.path, "message": i.message}))
        .collect();
    json_response(
        StatusCode::BAD_REQUEST,
        &json!({"ok": false, "issues": list}),
        true,
    )
}

fn one_issue(path: &str, message: &str) -> Result<Response, Fail> {
    issues_answer(&[StoreIssue {
        path: path.into(),
        message: message.into(),
    }])
}

fn backups_json(store: &Store) -> Value {
    list_backups(store.data_dir())
        .into_iter()
        .map(|b| json!({"name": b.name, "time": b.time}))
        .collect()
}

/// `GET /store`: the check, the backups and the flags, with no value of any kind (DASH-SET-STORE-001).
// @spec DASH-SET-STORE-001
async fn state(app: &App) -> Result<Response, Fail> {
    let read = with_store(app, |store| -> Result<Value, StoreError> {
        let problems: Vec<Value> = check_store(&options_of(store))?
            .iter()
            .map(|p| json!({"path": p.path, "message": p.message}))
            .collect();
        Ok(json!({
            "revision": store.revision()?.to_string(),
            "problems": problems,
            "backups": backups_json(store),
            "recoveryKeyUnconfirmed": store.recovery_key_unconfirmed()?,
            "listenerKeySet": store.ears_listener_key()?.is_some(),
            "secretsSet": store.secret_paths()?.len(),
        }))
    })
    .await?
    .map_err(|e| store_failure(&e))?;
    json_response(StatusCode::OK, &read, true)
}

/// `POST /store/backups`: a backup, and the list that now holds it (DASH-SET-STORE-002).
// @spec DASH-SET-STORE-002
async fn backup(app: &App) -> Result<Response, Fail> {
    let (name, backups) = with_store(app, |store| -> Result<(String, Value), StoreError> {
        let file = store.backup(None)?;
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok((name, backups_json(store)))
    })
    .await?
    .map_err(|e| store_failure(&e))?;
    tracing::info!(backup = %name, "a backup of the settings store was taken");
    json_response(
        StatusCode::OK,
        &json!({"ok": true, "name": name, "backups": backups}),
        true,
    )
}

/// Whether the store as it now stands is one normal mode would not have started on: no token verifier, or a problem its check
/// reports (DSRV-START-024). A store that cannot be read at all counts.
fn needs_start_again(store: &Store) -> bool {
    !store.has_verifier().unwrap_or(false)
        || check_store(&options_of(store)).map_or(true, |p| !p.is_empty())
}

/// The answer of a restore or an import that was carried out (DASH-SET-STORE-003, DASH-SET-STORE-005): the running units, which hold
/// the settings they started with, and whether the dashboard runs its start again, which it is asked to once this answer is sent or
/// its client has gone (DSRV-START-024).
// @spec DSRV-START-024
async fn replaced_store(app: &App, again: bool) -> Result<Response, Fail> {
    // What the gate remembered of the token and the session key belongs to the store that was replaced (DSRV-OWN-006).
    app.gate.forget();
    if !again {
        app.host.saved().await;
        // The replaced store may hold other `desktop_audio` settings, which the helper's entry shows (DASH-HOST-HELPER-009).
        app.helpers.settings_changed().await;
    }
    let answer = json_response(
        StatusCode::OK,
        &json!({"ok": true, "restart": app.feed.running_units(), "again": again}),
        true,
    )?;
    if !again {
        return Ok(answer);
    }
    let ask = app.again.clone();
    Ok(guarded(answer, vec![Guard::new(move || ask.ask())]))
}

/// `POST /store/restore`: a listed backup through the store's restore, after which the server's one store is opened again, since a
/// restore can put another key file in place and the handle that was open would keep the key it read (DASH-SET-STORE-003).
// @spec DASH-SET-STORE-003
async fn restore(app: &App, headers: &HeaderMap, body: Body) -> Result<Response, Fail> {
    let name = object_body(headers, body, BODY_LIMIT)
        .await?
        .and_then(|m| m.get("backup").and_then(Value::as_str).map(str::to_string));
    enum Done {
        Unlisted,
        Refused(String),
        Restored { again: bool },
    }
    let logged = name.clone();
    let done = with_store(app, move |store| -> Result<Done, StoreError> {
        let listed = list_backups(store.data_dir());
        let Some(name) = name.filter(|n| listed.iter().any(|b| &b.name == n)) else {
            return Ok(Done::Unlisted);
        };
        let opts = options_of(store);
        let source = backup_dir(store.data_dir()).join(&name);
        if let Err(e) = restore_backup(&source, &opts) {
            return Ok(Done::Refused(e.message));
        }
        // The store on disk is the backup's from here on: the open handle is replaced, and a store that cannot be opened again is
        // left to the start that runs again.
        match Store::open(&opts) {
            Ok(fresh) => {
                *store = fresh;
                Ok(Done::Restored {
                    again: needs_start_again(store),
                })
            }
            Err(_) => Ok(Done::Restored { again: true }),
        }
    })
    .await?
    .map_err(|e| store_failure(&e))?;
    match done {
        Done::Unlisted => refusal(StatusCode::NOT_FOUND, "no listed backup has that name"),
        Done::Refused(detail) => refusal(StatusCode::BAD_REQUEST, &detail),
        Done::Restored { again } => {
            tracing::info!(
                backup = %logged.unwrap_or_default(),
                again,
                "the settings store was restored from a backup"
            );
            replaced_store(app, again).await
        }
    }
}

/// `POST /store/export`: the export's text in the answer and in no file; credentials only sealed under the passphrase, whose
/// length the store refuses (DASH-SET-STORE-004). Neither the passphrase nor the text is logged.
// @spec DASH-SET-STORE-004
async fn export(app: &App, headers: &HeaderMap, body: Body) -> Result<Response, Fail> {
    let asked = object_body(headers, body, BODY_LIMIT).await?;
    let passphrase = match asked
        .as_ref()
        .map(|m| (m.get("secrets"), m.get("passphrase")))
    {
        Some((Some(Value::Bool(false)), None)) => None,
        Some((Some(Value::Bool(true)), Some(Value::String(p)))) => Some(p.clone()),
        _ => return refusal(StatusCode::BAD_REQUEST, BAD_EXPORT_BODY),
    };
    let secrets = passphrase.is_some();
    let made = with_store(app, move |store| export_store(store, passphrase.as_deref())).await?;
    match made {
        Ok(text) => {
            tracing::info!(secrets, "the settings were exported");
            json_response(StatusCode::OK, &json!({"ok": true, "text": text}), true)
        }
        Err(e) if e.kind == "usage" => refusal(StatusCode::BAD_REQUEST, &e.message),
        Err(e) => Err(store_failure(&e)),
    }
}

/// What an import would change, by name and path alone (DASH-SET-STORE-005).
fn plan_json(
    summary: &cohost_store::codec::ImportSummary,
    secrets: &[String],
    notes: &[String],
) -> Value {
    let part = |documents: bool| {
        let pick = |names: &[String]| -> Vec<String> {
            names
                .iter()
                .filter(|n| DOCUMENTS.contains(&n.as_str()) == documents)
                .cloned()
                .collect()
        };
        json!({"added": pick(&summary.added), "changed": pick(&summary.changed), "removed": pick(&summary.removed)})
    };
    let mut notes = notes.to_vec();
    if !summary.secrets_removed.is_empty() {
        notes.push(format!(
            "credentials stored now and not in the file are removed: {}",
            summary.secrets_removed.join(", ")
        ));
    }
    json!({"sections": part(false), "documents": part(true), "secrets": secrets, "notes": notes})
}

enum Imported {
    Issues(Vec<StoreIssue>),
    Conflict(String),
    Plan(String, Value),
    Done { again: bool },
}

/// The store's refusal of an import as the issues the 400 carries; any other failure is the route's 500.
fn import_issues(e: StoreError) -> Result<Imported, StoreError> {
    if !e.issues.is_empty() {
        return Ok(Imported::Issues(e.issues));
    }
    if e.kind == "usage" {
        return Ok(Imported::Issues(vec![StoreIssue {
            path: String::new(),
            message: e.message,
        }]));
    }
    Err(e)
}

/// The import of `text` into the open store, under its lock from the revision check to the write.
fn import_into(
    store: &mut Store,
    text: &str,
    passphrase: Option<&str>,
    etag: Option<&str>,
) -> Result<Imported, StoreError> {
    let (mut plan, mut issues): (ImportPlan, Vec<StoreIssue>) = read_export(text);
    if !issues.is_empty() {
        return Ok(Imported::Issues(issues));
    }
    let dry_run = etag.is_none();
    let revision = store.revision()?.to_string();
    // The credential paths the file would set: of the opened credentials, or of the sealed ones a dry run without the passphrase
    // lists, so the screen can ask for it.
    let mut secrets: Vec<String> = Vec::new();
    if let Some(sealed) = plan.sealed.take() {
        match passphrase.filter(|p| !p.is_empty()) {
            Some(p) => {
                let (values, more) = open_secrets(&sealed, p);
                issues.extend(more);
                if !issues.is_empty() {
                    return Ok(Imported::Issues(issues));
                }
                secrets = values.keys().cloned().collect();
                plan.secrets = Some(values);
            }
            None if dry_run => secrets = sealed.values.keys().cloned().collect(),
            None => {
                return Ok(Imported::Issues(vec![StoreIssue {
                    path: "secrets".into(),
                    message: "the export holds credentials: give its passphrase".into(),
                }]));
            }
        }
    }
    secrets.sort();
    if let Some(etag) = etag
        && etag != revision
    {
        return Ok(Imported::Conflict(revision));
    }
    let (result, summary) = match import_plan(store, &plan, dry_run) {
        Ok(done) => done,
        Err(e) => return import_issues(e),
    };
    match result {
        WriteResult::Invalid { issues } => Ok(Imported::Issues(issues)),
        WriteResult::Conflict { .. } => Ok(Imported::Conflict(store.revision()?.to_string())),
        WriteResult::Committed { .. } if dry_run => Ok(Imported::Plan(
            revision,
            plan_json(&summary, &secrets, &plan.notes),
        )),
        WriteResult::Committed { .. } => Ok(Imported::Done {
            again: needs_start_again(store),
        }),
    }
}

/// `POST /store/import`: the dry run answers the plan and the revision and writes nothing; the import is refused unless it names
/// that revision (DASH-SET-STORE-005). No answer or log line carries the passphrase or any text of the file.
// @spec DASH-SET-STORE-005
async fn import(app: &App, headers: &HeaderMap, body: Body) -> Result<Response, Fail> {
    let asked = object_body(headers, body, IMPORT_LIMIT).await?;
    let parts = asked.as_ref().and_then(|m| {
        let text = m.get("text")?.as_str()?.to_string();
        let passphrase = match m.get("passphrase") {
            None => None,
            Some(Value::String(p)) => Some(p.clone()),
            Some(_) => return None,
        };
        let etag = match (m.get("dryRun")?, m.get("etag")) {
            (Value::Bool(true), _) => None,
            (Value::Bool(false), Some(Value::String(e))) => Some(e.clone()),
            _ => return None,
        };
        Some((text, passphrase, etag))
    });
    let Some((text, passphrase, etag)) = parts else {
        return one_issue("", BAD_IMPORT_BODY);
    };
    let done = with_store(app, move |store| {
        import_into(store, &text, passphrase.as_deref(), etag.as_deref())
    })
    .await?
    .map_err(|e| store_failure(&e))?;
    match done {
        Imported::Issues(issues) => issues_answer(&issues),
        Imported::Conflict(etag) => json_response(
            StatusCode::CONFLICT,
            &json!({"ok": false, "etag": etag}),
            true,
        ),
        Imported::Plan(etag, plan) => json_response(
            StatusCode::OK,
            &json!({"ok": true, "etag": etag, "plan": plan}),
            true,
        ),
        Imported::Done { again } => {
            tracing::info!(again, "an export was imported into the settings store");
            replaced_store(app, again).await
        }
    }
}

/// `GET /store/recovery-key`: the key file's text for the owner alone, from the store's return value into this one body
/// (DASH-SET-STORE-008, DSRV-OWN-005).
// @spec DASH-SET-STORE-008, DASH-SHELL-OWN-005, STORE-APP-003
async fn recovery_key(app: &App) -> Result<Response, Fail> {
    match with_store(app, |store| store.recovery_key()).await? {
        Ok(key) => json_response(
            StatusCode::OK,
            &json!({"ok": true, "recoveryKey": key}),
            true,
        ),
        Err(_) => refusal(StatusCode::CONFLICT, NO_KEY),
    }
}

/// `POST /store/rotate-key`: the owner's alone, behind the typed confirmation; the new key is read with `GET /store/recovery-key`
/// and is in no answer of this route (DASH-SET-STORE-010).
// @spec DASH-SET-STORE-010, DASH-SHELL-OWN-005
async fn rotate_key(app: &App, headers: &HeaderMap, body: Body) -> Result<Response, Fail> {
    if !confirmed(headers, body, ROTATE_CONFIRMATION).await? {
        return refusal(
            StatusCode::BAD_REQUEST,
            &format!("type \"{ROTATE_CONFIRMATION}\" to confirm"),
        );
    }
    with_store(app, |store| store.rotate_key())
        .await?
        .map_err(|e| store_failure(&e))?;
    tracing::info!("the master key was rotated");
    json_response(StatusCode::OK, &json!({"ok": true}), true)
}

/// `POST /store/reset-credentials`: every credential and generated key deleted under a new key, after the store's own backup; the
/// session key is new, so every browser session ends, and the running units that declare a credential hold one the store no longer
/// has (DASH-SET-STORE-011).
// @spec DASH-SET-STORE-011
async fn reset_credentials(app: &App, headers: &HeaderMap, body: Body) -> Result<Response, Fail> {
    if !confirmed(headers, body, RESET_CONFIRMATION).await? {
        return refusal(
            StatusCode::BAD_REQUEST,
            &format!("type \"{RESET_CONFIRMATION}\" to confirm"),
        );
    }
    with_store(app, |store| store.reset_credentials())
        .await?
        .map_err(|e| store_failure(&e))?;
    app.gate.forget();
    app.host.saved().await;
    tracing::info!("every stored credential was deleted");
    let running = app.feed.running_units();
    let restart: Vec<&str> = service_manifest()
        .iter()
        .filter(|u| !u.secrets.is_empty() && running.iter().any(|r| r == u.id))
        .map(|u| u.id)
        .collect();
    json_response(
        StatusCode::OK,
        &json!({"ok": true, "restart": restart}),
        true,
    )
}

/// `GET /store/listener-key`: the ears listener key behind the gate, from the store's return value into this one body
/// (DASH-SET-STORE-012, DSRV-OWN-005).
// @spec DASH-SET-STORE-012, STORE-APP-003
async fn listener_key(app: &App) -> Result<Response, Fail> {
    let key = with_store(app, |store| store.ears_listener_key())
        .await?
        .map_err(|e| store_failure(&e))?;
    match key {
        Some(key) => json_response(
            StatusCode::OK,
            &json!({"ok": true, "listenerKey": key}),
            true,
        ),
        None => refusal(StatusCode::CONFLICT, NO_LISTENER_KEY),
    }
}
