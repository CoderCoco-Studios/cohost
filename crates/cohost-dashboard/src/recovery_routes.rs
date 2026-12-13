//! The `/recovery` routes of normal mode, as `routes.ts` serves them between the egress route and the config routes: `GET /recovery`
//! (`{active: false}` and whether the store's recovery key is unconfirmed), `POST /recovery/key-confirmed` (the gate, then the store clears
//! the flag) and the 409 of every other `POST /recovery/<text>` (DSRV-RTE-113 to -116). Config recovery mode's own `/recovery` routes are
//! `recovery.rs`'s. The full surface only: the LAN listener's allow-list holds none of them (DASH-HOST-002).
use crate::access::pass;
use crate::guards::Target;
use crate::reads::{json_response, store_failure};
use crate::routes::{App, Fail, blocking, to_the_end};
use axum::body::Body;
use axum::http::header::CACHE_CONTROL;
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use serde_json::json;
use std::sync::Arc;

/// What `POST /recovery/<other>` answers, in normal mode (DASH-HOST-RCV-010).
const NOT_IN_RECOVERY: &str =
    "the dashboard is not in config recovery mode: the settings store can be used";

/// Whether a request is one of the three routes: `GET /recovery`, and a `POST` whose path is `/recovery/` and anything after it.
pub fn is_recovery_route(parts: &Parts, target: &Target) -> bool {
    match parts.method {
        Method::GET => target.path == "/recovery",
        Method::POST => target.path.starts_with("/recovery/"),
        _ => false,
    }
}

/// The answer to a request `is_recovery_route` named. The body is never read.
// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-010, DASH-HOST-RCV-029, DSRV-RTE-113, DSRV-RTE-114, DSRV-RTE-115, DSRV-RTE-116
pub async fn handle_recovery(
    app: Arc<App>,
    parts: &Parts,
    target: &Target,
) -> Result<Response, Fail> {
    if parts.method == Method::GET {
        return state(&app).await;
    }
    if target.path == "/recovery/key-confirmed" {
        return key_confirmed(app, parts).await;
    }
    json_response(
        StatusCode::CONFLICT,
        &json!({"ok": false, "detail": NOT_IN_RECOVERY}),
        true,
    )
}

/// `{"active":false}`, and `"recoveryKeyUnconfirmed":true` while the store's flag is set (STORE-KEY-010).
async fn state(app: &App) -> Result<Response, Fail> {
    let store = app.store.clone();
    let unconfirmed = blocking(move || {
        store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .recovery_key_unconfirmed()
    })
    .await?
    .map_err(|e| store_failure(&e))?;
    let body = if unconfirmed {
        json!({"active": false, "recoveryKeyUnconfirmed": true})
    } else {
        json!({"active": false})
    };
    json_response(StatusCode::OK, &body, true)
}

/// `POST /recovery/key-confirmed`: through the gate with its JSON refusal, the flag cleared, the line logged, 204. The gate and what follows
/// it are one task: Node's handler runs on when the client has gone, so a confirm that began is finished (DSRV-RTE-042).
async fn key_confirmed(app: Arc<App>, parts: &Parts) -> Result<Response, Fail> {
    let (method, headers) = (parts.method.clone(), parts.headers.clone());
    let local = crate::access::is_local(&parts.extensions);
    let refused = to_the_end(async move {
        let asked = crate::access::Asked {
            method: &method,
            headers: &headers,
            local,
        };
        if let Some(refusal) = pass(&app.gate, &asked, true).await? {
            return Ok(Some(refusal));
        }
        let store = app.store.clone();
        blocking(move || {
            store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .confirm_recovery_key()
        })
        .await?
        .map_err(|e| store_failure(&e))?;
        tracing::info!("the recovery key is marked as saved");
        Ok(None)
    })
    .await?;
    if let Some(refusal) = refused {
        return Ok(refusal);
    }
    let mut r = Response::new(Body::empty());
    *r.status_mut() = StatusCode::NO_CONTENT;
    r.headers_mut()
        .insert(CACHE_CONTROL, "no-store".parse().expect("a header value"));
    Ok(r)
}
