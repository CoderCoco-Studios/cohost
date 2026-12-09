//! The routes. Slice 1a holds the fallback every request reaches: the 404, and the 500 of a target that does not parse.
use crate::guards::parse_target;
use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::Response;

/// A response with a text body and no `content-type`, as the Node server's `res.writeHead(status); res.end(text)` writes it.
pub fn text(status: StatusCode, body: &'static str) -> Response {
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = status;
    r
}

/// The error text of the 500 answer when a request target does not parse (DASH-SRV-HTTP-004, DASH-SRV-HTTP-020).
pub const INVALID_URL: &str = "TypeError: Invalid URL";

// @spec DASH-SRV-HTTP-003, DASH-SRV-HTTP-004, DASH-SRV-HTTP-020
async fn fallback(req: Request) -> Response {
    if parse_target(&req.uri().to_string()).is_none() {
        // The path only: a query string can hold a nonce (DASH-SHELL-UNL-002).
        tracing::error!(err = INVALID_URL, path = "(unparsable)", "request failed");
        return text(StatusCode::INTERNAL_SERVER_ERROR, INVALID_URL);
    }
    text(StatusCode::NOT_FOUND, "not found")
}

/// The routes of the full surface; the LAN listener serves a restricted view of them.
pub fn router() -> Router {
    Router::new().fallback(fallback)
}
