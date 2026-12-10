//! The one request-body reader (DSRV-LAY-004, DASH-SRV-HTTP-015, DASH-SRV-HTTP-018): a body up to the route's cap, a body over it
//! refused at once without reading the rest (DSRV-HTTP-008), and text decoded strictly.
use crate::guards::latin1;
use crate::routes::Fail;
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONNECTION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;

/// The answer to a body over its route's cap: 413 `body too large` and `connection: close` (DSRV-HTTP-008).
// @spec DASH-SRV-HTTP-011, DSRV-HTTP-008
pub fn too_large() -> Response {
    let mut r = Response::new(Body::from("body too large"));
    *r.status_mut() = StatusCode::PAYLOAD_TOO_LARGE;
    r.headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    r
}

/// The cap on every JSON or text body the dashboard reads.
pub const BODY_LIMIT: usize = 64 * 1024;

/// A body read up to a cap: `data` is empty and `too_large` true when it went over.
#[derive(Debug, PartialEq, Eq)]
pub struct Read {
    pub data: Vec<u8>,
    pub too_large: bool,
}

/// Collects a request body up to `max` bytes. A declared `content-length` over the cap is judged before any byte is read, and a body
/// that passes the cap stops being read at that chunk: `too_large` is true, `data` is empty and no further byte is taken from the
/// body, so the route can answer at once and close the connection (DSRV-HTTP-008).
// @spec DASH-SRV-HTTP-015, DSRV-HTTP-008
pub async fn read_body(headers: &HeaderMap, mut body: Body, max: usize) -> Result<Read, Fail> {
    // `Number(header)`: a value that is no finite number declares nothing.
    let declared = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| latin1(v).trim().parse::<f64>().ok())
        .filter(|n| n.is_finite());
    let over = Read {
        data: Vec::new(),
        too_large: true,
    };
    if declared.is_some_and(|n| n > max as f64) {
        return Ok(over);
    }
    // The buffer is sized from the declared length, which the cap bounds, so a large body is not held in a doubled buffer.
    let mut data: Vec<u8> =
        Vec::with_capacity(declared.map_or(0, |n| n.max(0.0) as usize).min(max));
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| Fail::Error(e.to_string()))?;
        let Ok(chunk) = frame.into_data() else {
            continue;
        };
        if data.len() + chunk.len() > max {
            return Ok(over);
        }
        data.extend_from_slice(&chunk);
    }
    Ok(Read {
        data,
        too_large: false,
    })
}

/// A body's bytes as text, decoded strictly: bytes that are not valid UTF-8 are `Fail::NotUtf8`. A byte order mark stays in the text.
// @spec DASH-SRV-HTTP-018
pub fn body_text(data: &[u8]) -> Result<String, Fail> {
    std::str::from_utf8(data)
        .map(str::to_string)
        .map_err(|_| Fail::NotUtf8)
}

/// The request body as UTF-8 text, up to `BODY_LIMIT`; past the cap `Fail::TooLarge`, and `Fail::NotUtf8` for bytes that are not UTF-8.
// @spec DASH-SRV-HTTP-015, DASH-SRV-HTTP-018
pub async fn read_text(headers: &HeaderMap, body: Body) -> Result<String, Fail> {
    let read = read_body(headers, body, BODY_LIMIT).await?;
    if read.too_large {
        return Err(Fail::TooLarge);
    }
    body_text(&read.data)
}

/// The answer to a body that is not valid UTF-8: 400 with one issue at the empty path, the shape of a refused store write.
// @spec DASH-SRV-HTTP-018
pub fn not_utf8() -> Response {
    let mut r = Response::new(Body::from(
        r#"{"ok":false,"issues":[{"path":"","message":"the body is not valid UTF-8"}]}"#,
    ));
    *r.status_mut() = StatusCode::BAD_REQUEST;
    r.headers_mut()
        .insert(CONTENT_TYPE, "application/json".parse().unwrap());
    r.headers_mut()
        .insert(CACHE_CONTROL, "no-store".parse().unwrap());
    r
}
