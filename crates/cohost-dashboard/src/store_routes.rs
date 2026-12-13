//! The store routes of normal mode (DSRV-OWN-004 to -006): `POST /access/token`, which replaces the control token
//! (DASH-SHELL-ACC-013). Each is a call of the store crate on the blocking pool through the server's one store, and a write runs on a
//! task of its own, so it finishes when its client has gone. The routes hold no store logic: the token's length is the crate's to
//! refuse. The full surface only: the LAN listener's allow-list holds none of them (DASH-HOST-002).
use crate::access::{Asked, Tier, pass_tier};
use crate::body::{body_text, read_body};
use crate::guards::Target;
use crate::reads::{json_response, store_failure};
use crate::routes::{App, Fail, blocking, to_the_end};
use crate::setup::{BAD_TOKEN_BODY, BODY_LIMIT, Wanted, wanted};
use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::Response;
use cohost_store::error::StoreError;
use serde_json::{Value, json};
use std::sync::Arc;

/// The unit that holds the ears listener key in memory until it is restarted (settings-store STORE-TOK-002).
const LISTENER_KEY_UNIT: &str = "ears";

/// Whether a request names a store route.
pub fn is_store_route(parts: &Parts, target: &Target) -> bool {
    parts.method == Method::POST && target.path == "/access/token"
}

/// The answer to a request `is_store_route` named.
// @spec DSRV-OWN-004, DSRV-OWN-005
pub async fn handle_store(
    app: &Arc<App>,
    parts: &Parts,
    body: Body,
    _target: &Target,
) -> Result<Response, Fail> {
    replace_token(app, parts, body).await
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
        replaced(generated, &app.feed.running_units(), helper_runs())
    })
    .await
}

/// Whether the desktop audio helper runs: the server starts none, so none does.
fn helper_runs() -> bool {
    false
}
