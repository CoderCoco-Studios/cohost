//! The routes: one request handler both listeners serve (DSRV-LAY-004), the gate and unlock routes, `GET /health`, the UI bundle, the
//! docs site, the 404 and the one error rule of DASH-SRV-HTTP-004.
use crate::access::{Gate, UnlockLinks};
use crate::guards::parse_target;
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use std::path::PathBuf;
use std::sync::Arc;

/// What the routes run over.
pub struct App {
    /// The one gate (DASH-SRV-CTRL-011) over the settings store.
    pub gate: Gate,
    /// The unlock link's nonces (DASH-SHELL-UNL-002).
    pub links: UnlockLinks,
    /// The built UI (`services/dashboard/dist-ui`); its files are read per request (DASH-SRV-BUILD-005).
    pub ui_dir: PathBuf,
    /// The built docs site (`docs/.vitepress/dist`); its files are read per request (DASH-SRV-DOCS-001).
    pub docs_dir: PathBuf,
    /// `cohost.name`, which fills `__COHOST_NAME__` in the page (DASH-SRV-HTTP-001).
    pub cohost_name: String,
}

/// Why a handler did not produce its answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Fail {
    /// The body was over the route's cap: 413 (DASH-SRV-HTTP-011).
    TooLarge,
    /// The body was not valid UTF-8: 400 (DASH-SRV-HTTP-018).
    NotUtf8,
    /// Any other failure: logged as `request failed` and answered 500 with its text (DASH-SRV-HTTP-004).
    Error(String),
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Fail::Error(e.to_string())
    }
}

/// A response with a text body and no `content-type`, as the Node server's `res.writeHead(status); res.end(text)` writes it.
pub fn text(status: StatusCode, body: &'static str) -> Response {
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = status;
    r
}

/// The error text of the 500 answer when a request target does not parse (DASH-SRV-HTTP-004, DASH-SRV-HTTP-020).
pub const INVALID_URL: &str = "TypeError: Invalid URL";

/// The one error rule (DASH-SRV-HTTP-004, DASH-SRV-HTTP-011, DASH-SRV-HTTP-018): a handler's answer, or the answer to its failure.
/// `path` is the request's path alone, never its query string, which can hold a nonce (DASH-SHELL-UNL-002).
// @spec DASH-SRV-HTTP-004, DASH-SRV-HTTP-011, DASH-SRV-HTTP-018
pub fn finish(_path: &str, _result: Result<Response, Fail>) -> Response {
    todo!()
}

// @spec DASH-SRV-HTTP-003, DASH-SRV-HTTP-004, DASH-SRV-HTTP-020
async fn dispatch(State(_app): State<Arc<App>>, req: Request) -> Response {
    if parse_target(&req.uri().to_string()).is_none() {
        // The path only: a query string can hold a nonce (DASH-SHELL-UNL-002).
        tracing::error!(err = INVALID_URL, path = "(unparsable)", "request failed");
        return text(StatusCode::INTERNAL_SERVER_ERROR, INVALID_URL);
    }
    text(StatusCode::NOT_FOUND, "not found")
}

/// The routes of the full surface; the LAN listener serves a restricted view of them.
pub fn router(app: Arc<App>) -> Router {
    Router::new().fallback(dispatch).with_state(app)
}
