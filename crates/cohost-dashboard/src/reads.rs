//! The read routes of the full surface: `GET /personality`, `GET /services`, `GET /services/manifest`, `GET /services/control` and
//! `GET /egress`. Ungated, answered as the Node server answers them: the same status, headers and body bytes. A route answers only
//! `GET` and the exact path (DSRV-RTE-001); the LAN listener never reaches them (DASH-HOST-002).
use crate::js::json_text;
use crate::routes::{App, Fail, blocking};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use cohost_config::egress::egress_destinations;
use cohost_control::manifest::unit_descriptors;
use cohost_store::error::StoreError;
use serde_json::{Value, json};

/// A JSON answer: `application/json`, and `no-store` where the route says so.
pub(crate) fn json_response(
    status: StatusCode,
    body: &Value,
    no_store: bool,
) -> Result<Response, Fail> {
    let text = json_text(body).map_err(|e| Fail::Error(e.to_string()))?;
    let mut r = Response::new(Body::from(text));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, "application/json".parse().unwrap());
    if no_store {
        r.headers_mut()
            .insert(CACHE_CONTROL, "no-store".parse().unwrap());
    }
    Ok(r)
}

/// A failed store call as `String(err)` prints the `StoreError` the Node store throws (DASH-SRV-HTTP-004).
pub fn store_failure(e: &StoreError) -> Fail {
    Fail::Error(format!("StoreError: {}", e.message))
}

/// The answer to a read route, or `None` for a request none of them names.
// @spec DSRV-RTE-001
pub async fn handle_reads(app: &App, parts: &Parts, path: &str) -> Option<Result<Response, Fail>> {
    if parts.method != Method::GET {
        return None;
    }
    Some(match path {
        "/personality" => personality(app).await,
        "/services" => services(app),
        "/services/manifest" => manifest(),
        "/services/control" => control(app, parts).await,
        "/stack" => stack(app),
        "/egress" => egress(app).await,
        _ => return None,
    })
}

/// The stored personality as UTF-8 text, empty when none is stored; no `cache-control`.
// @spec DASH-SRV-HTTP-005
async fn personality(app: &App) -> Result<Response, Fail> {
    let store = app.store.clone();
    let text = blocking(move || {
        store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .personality()
    })
    .await?
    .map_err(|e| store_failure(&e))?
    .unwrap_or_default();
    let mut r = Response::new(Body::from(text));
    r.headers_mut()
        .insert(CONTENT_TYPE, "text/plain; charset=utf-8".parse().unwrap());
    Ok(r)
}

/// Every known service with its derived state, as the feed sends the list.
// @spec DASH-SRV-FEED-006, DSRV-RTE-005
fn services(app: &App) -> Result<Response, Fail> {
    let list: Vec<Value> = app.feed.services().iter().map(|s| s.to_json()).collect();
    json_response(StatusCode::OK, &json!({ "services": list }), true)
}

/// The control plane's units, in manifest order.
// @spec DASH-SRV-HTTP-014
fn manifest() -> Result<Response, Fail> {
    json_response(
        StatusCode::OK,
        &json!({ "units": unit_descriptors() }),
        true,
    )
}

/// The stack snapshot as it stands: ungated, and never reading the settings store (the derivation follows the probes and the writes).
// @spec DASH-HOST-STACK-001, DASH-HOST-STACK-018, DASH-SRV-CTRL-005
fn stack(app: &App) -> Result<Response, Fail> {
    json_response(StatusCode::OK, &app.feed.stack_snapshot(), true)
}

/// The runtime (always `compose`), whether `--advanced` was given, whether the request holds a valid session, and whether it is an
/// owner request; nothing else about the owner session (DASH-SHELL-OWN-006).
// @spec DASH-SRV-CTRL-007, DASH-SHELL-OWN-006
async fn control(app: &App, parts: &Parts) -> Result<Response, Fail> {
    let unlocked = app.gate.has_session(&parts.headers).await;
    let owner = app.gate.is_owner(&crate::access::Asked::of(parts));
    json_response(
        StatusCode::OK,
        &json!({"runtime": "compose", "advanced": app.advanced, "unlocked": unlocked, "owner": owner}),
        true,
    )
}

/// The destinations of the stored settings, read on each request; a configuration the store refuses is a 500 that is never cached.
// @spec DASH-HOST-EGR-001, DASH-HOST-EGR-002, DASH-HOST-EGR-003, DASH-HOST-EGR-004
async fn egress(app: &App) -> Result<Response, Fail> {
    let store = app.store.clone();
    let config = blocking(move || store.lock().unwrap_or_else(|e| e.into_inner()).config()).await?;
    match config {
        Ok(config) => {
            let destinations = egress_destinations(&config, &app.urls);
            json_response(
                StatusCode::OK,
                &json!({ "destinations": destinations }),
                false,
            )
        }
        Err(e) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &json!({"ok": false, "detail": e.message}),
            true,
        ),
    }
}
