//! The avatar model routes, as `services/dashboard/src/model-routes.ts` answers them: `GET` and `HEAD /avatar/model` (the applied model),
//! `GET` and `HEAD /avatar/models/<name>`, `GET /avatar/models` and `DELETE /avatar/models/<name>`. The upload `POST /avatar/models` is a
//! later slice's. A request never builds a path: a name from the path is decoded, held to the grammar by `ModelName::new` and matched
//! against the store's listing, and the store builds every path from its own folder (DASH-AV-MDL-007, DSRV-RTE-087).
use crate::applied::AppliedModel;
use crate::events::{Json, Text};
use crate::guards::{Target, latin1};
use crate::js::{decode_uri_component, trim};
use crate::models::{
    Head, MODEL_MAX_COUNT, MODEL_MAX_TOTAL_BYTES, ModelName, Stored, hex, same_model,
};
use crate::routes::{App, Fail, blocking, to_the_end};
use axum::body::Body;
use axum::http::header::{
    CACHE_CONTROL, CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use cohost_store::token::BearerResult;
use std::fs::File;
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PREFIX: &str = "/avatar/models/";

/// How much of a model one read of the stream takes (DSRV-RTE-088): what the Node server's file stream reads at a time.
const CHUNK: u64 = 64 * 1024;

/// A model file opened for serving: the open handle, its size and the etag its size and modification time make.
pub struct OpenModel {
    pub file: File,
    pub len: u64,
    pub etag: String,
}

/// Opens `path` without following a link and without blocking on a FIFO or a device, and takes the size and the modification time from
/// the open file; `None` when it cannot be opened or is not a regular file (DSRV-RTE-088, DSRV-RTE-089).
// @spec DSRV-RTE-088, DSRV-RTE-089
pub fn open_model(path: &Path) -> Option<OpenModel> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let md = file.metadata().ok()?;
    if !md.is_file() {
        return None;
    }
    // Whole milliseconds, truncated toward zero, as the integer division of the Node server's nanosecond count is.
    let ns = i128::from(md.mtime()) * 1_000_000_000 + i128::from(md.mtime_nsec());
    let etag = format!("W/\"{:x}-{}\"", md.len(), hex((ns / 1_000_000) as i64));
    Some(OpenModel {
        len: md.len(),
        file,
        etag,
    })
}

/// Whether `If-None-Match` (the values joined by `, `) matches `etag`: `*` as one of its parts, or a part equal to the etag, each part
/// trimmed and without a leading `W/` (DSRV-RTE-090).
// @spec DSRV-RTE-090
pub fn not_modified(if_none_match: &str, etag: &str) -> bool {
    if if_none_match.is_empty() {
        return false;
    }
    let strip = |t: &str| {
        t.strip_prefix("W/")
            .map_or_else(|| t.to_string(), str::to_string)
    };
    let tags: Vec<&str> = if_none_match.split(',').map(trim).collect();
    tags.contains(&"*") || tags.iter().any(|t| strip(t) == strip(etag))
}

// ------------------------------------------------------------------------------------------------------------------- answers

fn json_answer(status: StatusCode, body: String) -> Response {
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn not_found(detail: &str) -> Result<Response, Fail> {
    Ok(json_answer(
        StatusCode::NOT_FOUND,
        format!(r#"{{"ok":false,"detail":"{detail}"}}"#),
    ))
}

/// The gate's refusal of `DELETE /avatar/models/<name>`: the JSON of the model routes with `connection: close`, in the order Node
/// writes them (DSRV-RTE-091).
// @spec DSRV-RTE-091
pub fn gate_refusal(busy: bool) -> Response {
    let (status, challenge, detail) = if busy {
        (
            StatusCode::TOO_MANY_REQUESTS,
            ("retry-after", "1"),
            "too many token checks are waiting; try again in a second",
        )
    } else {
        (
            StatusCode::UNAUTHORIZED,
            ("www-authenticate", "Bearer"),
            "the control token is missing or wrong",
        )
    };
    let mut r = json_answer(status, format!(r#"{{"ok":false,"detail":"{detail}"}}"#));
    r.headers_mut().insert(
        HeaderName::from_static(challenge.0),
        HeaderValue::from_static(challenge.1),
    );
    r.headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    r
}

/// The body of a model: 64 KiB reads of the open file on the blocking pool, one at a time as the connection takes them. A file that
/// ends before its length, or fails to read, ends the stream in an error, which cuts the connection; the file closes when the stream is
/// dropped, whether it ended or the client left (DSRV-RTE-088). It declares the length `len` it was given and sends no more than that:
/// a file that grew since is sent to `len` (DSRV-RTE-098), one that shrank ends the stream in an error (DSRV-RTE-097).
// @spec DSRV-RTE-088, DSRV-RTE-097, DSRV-RTE-098
#[doc(hidden)]
pub fn file_body(file: File, len: u64) -> Body {
    let stream =
        futures_util::stream::unfold((Arc::new(file), 0u64), move |(file, at)| async move {
            if at >= len {
                return None;
            }
            let want = CHUNK.min(len - at) as usize;
            let reader = file.clone();
            let read = tokio::task::spawn_blocking(move || {
                let mut buf = vec![0u8; want];
                let n = reader.read_at(&mut buf, at)?;
                buf.truncate(n);
                Ok::<_, io::Error>(buf)
            })
            .await;
            match read {
                Ok(Ok(buf)) if !buf.is_empty() => {
                    let next = at + buf.len() as u64;
                    Some((Ok(Bytes::from(buf)), (file, next)))
                }
                Ok(Ok(_)) => Some((
                    Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the model file ended before its length",
                    )),
                    (file, len),
                )),
                Ok(Err(e)) => Some((Err(e), (file, len))),
                Err(e) => Some((Err(io::Error::other(e)), (file, len))),
            }
        });
    Body::from_stream(stream)
}

/// Answers a stored file: the headers of DASH-AV-MDL-004, or `304` for a current etag (DASH-AV-MDL-005).
// @spec DASH-AV-MDL-004, DASH-AV-MDL-005, DSRV-RTE-088, DSRV-RTE-089, DSRV-RTE-090
async fn serve_file(parts: &Parts, path: PathBuf) -> Result<Response, Fail> {
    let Some(opened) = blocking(move || open_model(&path)).await? else {
        return not_found("the model file is not there");
    };
    let inm = parts
        .headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .map(latin1)
        .collect::<Vec<_>>()
        .join(", ");
    let etag = HeaderValue::from_str(&opened.etag).map_err(|e| Fail::Error(e.to_string()))?;
    let mut r = Response::new(Body::empty());
    if not_modified(&inm, &opened.etag) {
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        r.headers_mut().insert(ETAG, etag);
        r.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        return Ok(r);
    }
    let h = r.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("model/gltf-binary"));
    h.insert(CONTENT_LENGTH, HeaderValue::from(opened.len));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(ETAG, etag);
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if parts.method != Method::HEAD {
        *r.body_mut() = file_body(opened.file, opened.len);
    }
    Ok(r)
}

fn decoded_name(raw: &str) -> Option<ModelName> {
    decode_uri_component(raw).and_then(|n| ModelName::new(&n))
}

/// `GET`/`HEAD /avatar/model`: the applied model, on both listeners and ungated (DASH-AV-MDL-008, DASH-AV-MDL-006).
// @spec DASH-AV-MDL-006, DASH-AV-MDL-008, DASH-AV-AVR-026
async fn serve_applied(app: &Arc<App>, parts: &Parts) -> Result<Response, Fail> {
    let Some(AppliedModel { name, .. }) = app.models.applied.get().model else {
        return not_found("no model is applied");
    };
    let stored = app.models.store.stored_async().await?;
    match stored.into_iter().find(|s| same_model(&s.name, &name)) {
        Some(s) => serve_file(parts, s.path).await,
        None => not_found("the applied model has no file in the model store"),
    }
}

/// `GET`/`HEAD /avatar/models/<name>`: one listed model without an error, as `/avatar/model` serves it (DASH-AV-MDL-009).
// @spec DASH-AV-MDL-009, DASH-AV-MDL-007
async fn serve_named(app: &Arc<App>, parts: &Parts, raw: &str) -> Result<Response, Fail> {
    let Some(name) = decoded_name(raw) else {
        return not_found("no listed model has that name");
    };
    let stored = app.models.store.stored_async().await?;
    match stored
        .into_iter()
        .find(|s| same_model(&s.name, name.as_str()) && s.error().is_none())
    {
        Some(s) => serve_file(parts, s.path).await,
        None => not_found("no listed model has that name"),
    }
}

// --------------------------------------------------------------------------------------------------------------- the listing

fn key(k: &str) -> Text {
    Text::from(k)
}

/// A stored model as `GET /avatar/models` lists it (DASH-AV-MDL-011, DSRV-RTE-094).
fn entry_json(s: &Stored, active: Option<&str>) -> Json {
    let mut m = vec![
        (key("name"), Json::Str(Text::from(s.name.as_str()))),
        (key("bytes"), Json::Num(s.bytes as f64)),
        (key("modified"), Json::Num(s.modified as f64)),
        (key("active"), Json::Bool(active == Some(s.name.as_str()))),
    ];
    match &s.head {
        Head::Error(e) => m.extend([
            (key("error"), Json::Str(e.clone())),
            (key("vrm"), Json::Null),
            (key("title"), Json::Null),
            (key("authors"), Json::Arr(Vec::new())),
            (key("license"), Json::Null),
            (key("usage"), Json::Arr(Vec::new())),
            (key("expressions"), Json::Arr(Vec::new())),
        ]),
        Head::Meta(meta) => {
            if let Json::Obj(members) = meta.to_json() {
                m.extend(members);
            }
        }
    }
    Json::Obj(m)
}

/// `GET /avatar/models`: the list, the applied name and the limits (DASH-AV-MDL-010, DASH-AV-MDL-011).
// @spec DASH-AV-MDL-010, DASH-AV-MDL-011, DASH-AV-AVR-026, DSRV-RTE-094
async fn list(app: &Arc<App>) -> Result<Response, Fail> {
    let active = app.models.applied.get().model.map(|m| m.name);
    let stored = app.models.store.stored_async().await?;
    let models = stored
        .iter()
        .map(|s| entry_json(s, active.as_deref()))
        .collect();
    let body = Json::Obj(vec![
        (key("models"), Json::Arr(models)),
        (
            key("active"),
            active.map_or(Json::Null, |n| Json::Str(Text::from(n))),
        ),
        (
            key("maxBytes"),
            Json::Num(app.models.limits.max_bytes as f64),
        ),
        (key("maxModels"), Json::Num(MODEL_MAX_COUNT as f64)),
        (
            key("maxTotalBytes"),
            Json::Num(MODEL_MAX_TOTAL_BYTES as f64),
        ),
    ])
    .stringify();
    Ok(json_answer(StatusCode::OK, body))
}

// ---------------------------------------------------------------------------------------------------------------------- delete

/// The work of `DELETE /avatar/models/<name>`: the gate, the name, then, holding the applied view's lock, the listing, the applied
/// check and the removal (DASH-AV-MDL-033 to -036, DSRV-RTE-092).
// @spec DASH-AV-MDL-034, DASH-AV-MDL-035, DASH-AV-MDL-036, DASH-AV-AVR-028, DSRV-RTE-092, DSRV-RTE-093
async fn delete_named(
    app: Arc<App>,
    method: Method,
    headers: HeaderMap,
    raw: String,
) -> Result<Response, Fail> {
    match app.gate.authorized(&method, &headers).await {
        Ok(BearerResult::Ok) => {}
        Ok(other) => return Ok(gate_refusal(other == BearerResult::Busy)),
        Err(e) => return Err(Fail::Error(format!("StoreError: {}", e.message))),
    }
    let gone = "no stored model has that name";
    let Some(name) = decoded_name(&raw) else {
        return not_found(gone);
    };
    let _lock = app.models.applied.lock().await;
    let stored = app.models.store.stored_async().await?;
    let Some(s) = stored
        .into_iter()
        .find(|s| same_model(&s.name, name.as_str()))
    else {
        return not_found(gone);
    };
    if app
        .models
        .applied
        .get()
        .model
        .is_some_and(|cur| same_model(&cur.name, &s.name))
    {
        return Ok(json_answer(
            StatusCode::CONFLICT,
            r#"{"ok":false,"detail":"that model is applied: select another model, or none, and save first"}"#.into(),
        ));
    }
    // The listing holds only names in the grammar; the stored spelling is the file's.
    let Some(stored_name) = ModelName::new(&s.name) else {
        return not_found(gone);
    };
    let store = app.models.store.clone();
    blocking(move || store.remove(&stored_name))
        .await?
        .map_err(|e| Fail::io(&e, "unlink", &s.path))?;
    Ok(json_answer(StatusCode::OK, r#"{"ok":true}"#.into()))
}

/// `DELETE /avatar/models/<name>`: a request with no body has its whole work after the body, so the gate and what follows run to
/// their end when the client leaves (DSRV-RTE-092).
// @spec DASH-AV-MDL-033, DSRV-RTE-091, DSRV-RTE-092
async fn delete(app: &Arc<App>, parts: &Parts, raw: &str) -> Result<Response, Fail> {
    let (app, method, headers, raw) = (
        app.clone(),
        parts.method.clone(),
        parts.headers.clone(),
        raw.to_string(),
    );
    to_the_end(async move { delete_named(app, method, headers, raw).await }).await
}

// ---------------------------------------------------------------------------------------------------------------------- routes

/// The model routes' answer, or `None` for a request they do not own: any other method of these paths falls to the 404 of the router
/// (DSRV-RTE-095). The listener's allow-list passes only `GET` and `HEAD /avatar/model` to the LAN listener (DASH-HOST-002).
// @spec DASH-AV-MDL-008, DASH-AV-MDL-009, DASH-AV-MDL-010, DASH-AV-MDL-033, DSRV-RTE-095
pub async fn handle_models(
    app: &Arc<App>,
    parts: &Parts,
    target: &Target,
) -> Option<Result<Response, Fail>> {
    let path = target.path.as_str();
    let get = parts.method == Method::GET || parts.method == Method::HEAD;
    if path == "/avatar/model" {
        return if get {
            Some(serve_applied(app, parts).await)
        } else {
            None
        };
    }
    if path == "/avatar/models" {
        return if parts.method == Method::GET {
            Some(list(app).await)
        } else {
            None // `POST` is the upload's (DASH-AV-MDL-015)
        };
    }
    let raw = path.strip_prefix(PREFIX)?;
    if get {
        Some(serve_named(app, parts, raw).await)
    } else if parts.method == Method::DELETE {
        Some(delete(app, parts, raw).await)
    } else {
        None
    }
}
