//! The one request-body reader (DSRV-LAY-004, DASH-SRV-HTTP-015, DASH-SRV-HTTP-018): a body up to the route's cap, the rest drained and
//! discarded, and text decoded strictly.
use crate::guards::latin1;
use crate::routes::Fail;
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;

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
pub async fn read_body(headers: &HeaderMap, mut body: Body, max: usize) -> Result<Read, Fail> {
    // `Number(header)`: a value that is no finite number declares nothing.
    let declared = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| latin1(v).trim().parse::<f64>().ok())
        .filter(|n| n.is_finite());
    let mut too_large = declared.is_some_and(|n| n > max as f64);
    let mut data: Vec<u8> = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| Fail::Error(e.to_string()))?;
        let Ok(chunk) = frame.into_data() else {
            continue;
        };
        if too_large {
            continue;
        }
        if data.len() + chunk.len() > max {
            too_large = true;
            data = Vec::new();
            continue;
        }
        data.extend_from_slice(&chunk);
    }
    if too_large {
        data = Vec::new();
    }
    Ok(Read { data, too_large })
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
