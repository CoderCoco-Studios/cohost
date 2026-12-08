//! The one request-body reader (DSRV-LAY-004, DASH-SRV-HTTP-015, DASH-SRV-HTTP-018): a body up to the route's cap, the rest drained and
//! discarded, and text decoded strictly.
use crate::routes::Fail;
use axum::body::Body;
use axum::http::HeaderMap;
use axum::response::Response;

/// The cap on every JSON or text body the dashboard reads.
pub const BODY_LIMIT: usize = 64 * 1024;

/// A body read up to a cap: `data` is empty and `too_large` true when it went over.
#[derive(Debug, PartialEq, Eq)]
pub struct Read {
    pub data: Vec<u8>,
    pub too_large: bool,
}

/// Collects a request body up to `max` bytes. Past the cap the rest is drained and discarded, `too_large` is true and `data` is
/// empty; a declared `content-length` over the cap is judged before any byte is kept.
// @spec DASH-SRV-HTTP-015
pub async fn read_body(_headers: &HeaderMap, _body: Body, _max: usize) -> Result<Read, Fail> {
    todo!()
}

/// A body's bytes as text, decoded strictly: bytes that are not valid UTF-8 are `Fail::NotUtf8`. A byte order mark stays in the text.
// @spec DASH-SRV-HTTP-018
pub fn body_text(_data: &[u8]) -> Result<String, Fail> {
    todo!()
}

/// The request body as UTF-8 text, up to `BODY_LIMIT`; past the cap `Fail::TooLarge`, and `Fail::NotUtf8` for bytes that are not UTF-8.
// @spec DASH-SRV-HTTP-015, DASH-SRV-HTTP-018
pub async fn read_text(_headers: &HeaderMap, _body: Body) -> Result<String, Fail> {
    todo!()
}

/// The answer to a body that is not valid UTF-8: 400 with one issue at the empty path, the shape of a refused store write.
// @spec DASH-SRV-HTTP-018
pub fn not_utf8() -> Response {
    todo!()
}
