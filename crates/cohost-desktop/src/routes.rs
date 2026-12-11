//! The handler for the paths under `/app/` (DESK-PROC-006 to -008, -012, -013, -020), supplied to the server as `Options.app_handler`
//! (DSRV-EMB-003). `decide` is a pure function over the method, path, headers and the nonce held; the handler answers what it decides and
//! raises the window through the `WindowRaiser` the window slice supplies.

use crate::nonce::RaiseNonce;
use cohost_dashboard::embed::{AppFuture, AppHandler, AppRequest, AppResponse};
use hyper::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use std::sync::Arc;

/// The body of `GET /app/identity`: the app's name, fixed (DESK-PROC-006).
pub const IDENTITY_BODY: &str = r#"{"app":"cohost-desktop"}"#;
/// The header of `POST /app/raise` that carries the raise nonce (DESK-PROC-013).
pub const RAISE_HEADER: &str = "x-cohost-raise";

/// Brings the app's window to the front and focuses it; it does nothing when there is no window (DESK-PROC-007).
pub trait WindowRaiser: Send + Sync {
    fn raise(&self);
}

/// What the handler does with a request.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Identity,
    Raise,
    /// 403: an `Origin` header, no or a wrong nonce header, or no nonce held.
    Refuse,
    /// 404: any other path or method.
    NotFound,
}

/// `GET /app/identity` answers; `POST /app/raise` raises when it carries no `Origin` header and exactly one `X-Cohost-Raise` header equal
/// to the nonce held, and is refused otherwise (also when no nonce is held, whatever it carries); everything else is not found.
pub fn decide(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    nonce: Option<&RaiseNonce>,
) -> Decision {
    match (method, path) {
        (&Method::GET, "/app/identity") => Decision::Identity,
        (&Method::POST, "/app/raise") => {
            if headers.contains_key(header::ORIGIN) {
                return Decision::Refuse;
            }
            let mut presented = headers.get_all(RAISE_HEADER).iter();
            match (nonce, presented.next(), presented.next()) {
                (Some(n), Some(v), None) if n.matches(v.as_bytes()) => Decision::Raise,
                _ => Decision::Refuse,
            }
        }
        _ => Decision::NotFound,
    }
}

fn answer(status: StatusCode, content_type: Option<&'static str>, body: &str) -> AppResponse {
    let mut headers = HeaderMap::new();
    if let Some(t) = content_type {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(t));
    }
    AppResponse {
        status,
        headers,
        body: body.as_bytes().to_vec(),
    }
}

/// The handler of DSRV-EMB-003 for the app: `nonce` is the one the process holds (none when its file could not be written), `window`
/// raises the window.
// @spec DESK-PROC-006, DESK-PROC-007, DESK-PROC-008, DESK-PROC-012, DESK-PROC-013, DESK-PROC-020
pub fn app_handler(nonce: Option<RaiseNonce>, window: Arc<dyn WindowRaiser>) -> AppHandler {
    Arc::new(move |req: AppRequest| -> AppFuture {
        let response = match decide(&req.method, &req.path, &req.headers, nonce.as_ref()) {
            Decision::Identity => answer(StatusCode::OK, Some("application/json"), IDENTITY_BODY),
            Decision::Raise => {
                window.raise();
                answer(StatusCode::NO_CONTENT, None, "")
            }
            Decision::Refuse => answer(StatusCode::FORBIDDEN, None, "forbidden"),
            Decision::NotFound => answer(StatusCode::NOT_FOUND, None, "not found"),
        };
        Box::pin(std::future::ready(response))
    })
}
