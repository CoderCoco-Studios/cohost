//! The avatar model routes, as the avatar leaf (DASH-AV-MDL) specifies them: `GET` and `HEAD /avatar/model` (the applied model),
//! `GET` and `HEAD /avatar/models/<name>`, `GET /avatar/models`, `DELETE /avatar/models/<name>` and the upload `POST /avatar/models`
//! (DSRV-RTE-099 to -105). A request never builds a path: a name from the path is decoded, held to the grammar by `ModelName::new` and matched
//! against the store's listing, and the store builds every path from its own folder (DASH-AV-MDL-007, DSRV-RTE-087).
use crate::applied::AppliedModel;
use crate::events::{Json, Text};
use crate::guards::{Target, latin1};
use crate::js::{decode_uri_component, trim};
use crate::models::{
    Commit, Head, HeadVerdict, MODEL_MAX_COUNT, MODEL_MAX_TOTAL_BYTES, ModelName, Pending, Stored,
    derived_name, hex, same_model,
};
use crate::routes::{App, Fail, blocking, errno_text, to_the_end};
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
use http_body_util::BodyExt;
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

/// An answer the model routes write with `connection: close`, as `stopped` of `model-routes.ts` does: `application/json`, `no-store`,
/// the challenge when there is one, then the close. A caller that has not read the whole request body says so with this, and the
/// listener closes the connection by the bounded discard (DSRV-HTTP-008, DSRV-RTE-102).
fn stopped(
    status: StatusCode,
    body: String,
    extra: Option<(&'static str, &'static str)>,
) -> Response {
    let mut r = json_answer(status, body);
    if let Some((k, v)) = extra {
        r.headers_mut()
            .insert(HeaderName::from_static(k), HeaderValue::from_static(v));
    }
    r.headers_mut()
        .insert(CONNECTION, HeaderValue::from_static("close"));
    r
}

/// `{"ok":false,"detail":<detail>}`, with the stored `name` after it when one is given.
fn refusal(detail: impl Into<Text>, name: Option<&str>) -> String {
    let mut m = vec![
        (key("ok"), Json::Bool(false)),
        (key("detail"), Json::Str(detail.into())),
    ];
    if let Some(n) = name {
        m.push((key("name"), Json::Str(Text::from(n))));
    }
    Json::Obj(m).stringify()
}

/// The gate's refusal of `DELETE /avatar/models/<name>` and `POST /avatar/models`: the JSON of the model routes with `connection:
/// close`, in the order Node writes them (DSRV-RTE-091).
// @spec DSRV-RTE-091
pub fn gate_refusal(busy: bool) -> Response {
    if busy {
        stopped(
            StatusCode::TOO_MANY_REQUESTS,
            refusal(
                "too many token checks are waiting; try again in a second",
                None,
            ),
            Some(("retry-after", "1")),
        )
    } else {
        stopped(
            StatusCode::UNAUTHORIZED,
            refusal("the control token is missing or wrong", None),
            Some(("www-authenticate", "Bearer")),
        )
    }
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
    local: bool,
    raw: String,
) -> Result<Response, Fail> {
    let asked = crate::access::Asked {
        method: &method,
        headers: &headers,
        local,
    };
    match app.gate.authorized(&asked).await {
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
    let local = crate::access::is_local(&parts.extensions);
    to_the_end(async move { delete_named(app, method, headers, local, raw).await }).await
}

// ---------------------------------------------------------------------------------------------------------------------- upload

/// The name of an operating-system error as Node's `err.code` carries it, for the errors the crate names.
fn code_of(e: &io::Error) -> Option<&'static str> {
    e.raw_os_error().and_then(errno_text).map(|(code, _)| code)
}

/// The code a failed listing carries in its text (`Error: <CODE>: <description>, <syscall> '<path>'`), which is all the failure keeps.
fn code_in(f: &Fail) -> Option<String> {
    match f {
        Fail::Error(t) => t
            .strip_prefix("Error: ")
            .and_then(|r| r.split_once(": "))
            .map(|(code, _)| code.to_string())
            .filter(|c| {
                !c.is_empty()
                    && c.bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            }),
        _ => None,
    }
}

/// The answer to a write or a commit that failed: `507` for a full disk and `500` otherwise, with the error's name and never a path
/// (DASH-AV-MDL-029, DSRV-RTE-105).
// @spec DASH-AV-MDL-029, DSRV-RTE-105
fn failure(code: Option<&str>) -> Response {
    let status = if code == Some("ENOSPC") {
        StatusCode::INSUFFICIENT_STORAGE
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    stopped(
        status,
        refusal(code.unwrap_or("the write failed"), None),
        None,
    )
}

/// How an upload's body ended.
enum Got {
    /// Whole, judged and written: the file and the byte count.
    Done(Pending, u64),
    /// Stopped with an answer, the temporary file already removed.
    Stop(StatusCode, Text),
    /// A write failed.
    Failed(io::Error),
    /// The client is gone.
    Gone,
}

fn stop(status: StatusCode, detail: impl Into<Text>) -> Got {
    Got::Stop(status, detail.into())
}

/// Streams an upload's body to the temporary file: the head is judged as its bytes arrive (DASH-AV-MDL-024), each chunk is written
/// before the next is taken from the request (DSRV-RTE-101), the cap is refused at the first chunk over it (DASH-AV-MDL-021), and no
/// chunk for the idle limit is a 408 (DASH-AV-MDL-023). Only the head is ever held in memory besides one chunk. Every return but `Done`
/// drops the temporary file, so it is removed before the answer.
// @spec DASH-AV-MDL-021, DASH-AV-MDL-023, DASH-AV-MDL-024, DASH-AV-MDL-027, DSRV-RTE-101, DSRV-RTE-106, DSRV-RTE-107
async fn stream_body(app: &Arc<App>, mut body: Body) -> Got {
    let (store, limits) = (&app.models.store, app.models.limits);
    let mut pending: Option<Pending> = None;
    let mut received: u64 = 0;
    let mut head: Vec<u8> = Vec::new();
    let mut need = 12usize;
    let mut total: Option<u64> = None;
    loop {
        let frame = match tokio::time::timeout(limits.idle, body.frame()).await {
            Err(_) => return stop(StatusCode::REQUEST_TIMEOUT, "no byte arrived for 30 s"),
            Ok(None) => break,
            Ok(Some(Err(_))) => return Got::Gone,
            Ok(Some(Ok(f))) => f,
        };
        let Ok(chunk) = frame.into_data() else {
            continue;
        };
        if chunk.is_empty() {
            continue;
        }
        received += chunk.len() as u64;
        // The size and the head are judged before the temporary file is made, so a chunk that stops the upload makes none, as in Node.
        if received > limits.max_bytes {
            return stop(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!(
                    "the file is over {} bytes, dashboard.models.max_bytes",
                    limits.max_bytes
                ),
            );
        }
        let mut first_write: Option<Bytes> = None;
        if total.is_none() {
            head.extend_from_slice(&chunk);
            if head.len() >= need {
                let buf = std::mem::take(&mut head);
                // A JSON chunk is up to 16 MiB, so the judgement is made off the async threads, one at a time (DSRV-RTE-085).
                let Ok((buf, verdict)) = store.judge_upload_async(buf).await else {
                    return Got::Failed(io::Error::other("the head judgement failed"));
                };
                match verdict {
                    HeadVerdict::Need(n) => {
                        need = n;
                        head = buf;
                    }
                    HeadVerdict::Error(text) => return Got::Stop(StatusCode::BAD_REQUEST, text),
                    // Node's `judgeHead` throws inside the `data` handler, which ends the process there (a defect left to the owner);
                    // here it is refused as the other head checks are, naming the entry as `Object.prototype.toString` does (DSRV-RTE-106).
                    HeadVerdict::Throws(tag) => {
                        return stop(
                            StatusCode::BAD_REQUEST,
                            format!(
                                "extensionsRequired names {tag}, which the renderer does not load"
                            ),
                        );
                    }
                    HeadVerdict::Ok { total: t, .. } => {
                        if u64::from(t) > limits.max_bytes {
                            return stop(
                                StatusCode::PAYLOAD_TOO_LARGE,
                                format!(
                                    "the header says {t} bytes, over dashboard.models.max_bytes"
                                ),
                            );
                        }
                        total = Some(u64::from(t));
                        first_write = Some(Bytes::from(buf));
                    }
                }
            }
        } else {
            first_write = Some(chunk);
        }
        // The temporary file is made once a chunk has passed, with the idle timer running (DSRV-RTE-101).
        if pending.is_none() {
            match store.begin_async().await {
                Ok(p) => pending = Some(p),
                Err(e) => return Got::Failed(e),
            }
        }
        if let Some(bytes) = first_write {
            let file = pending.as_mut().expect("the temporary file is open");
            if let Err(e) = store.write_async(file, bytes).await {
                return Got::Failed(e);
            }
        }
    }
    let Some(total) = total else {
        return stop(
            StatusCode::BAD_REQUEST,
            "the body ends before its glTF head is complete",
        );
    };
    if received != total {
        return stop(
            StatusCode::BAD_REQUEST,
            format!("the body is {received} bytes; its glTF header says {total}"),
        );
    }
    match pending {
        Some(p) => Got::Done(p, received),
        None => Got::Gone,
    }
}

/// The commit of a finished upload, holding the applied view's lock: the collision, total, count and name-clash checks again, then link
/// or rename, the applied view's refresh and the answer. It runs on a task of its own, so a client that leaves does not stop it, and it
/// holds the upload slot until it ends (DSRV-RTE-103, DSRV-RTE-104).
// @spec DASH-AV-MDL-019, DASH-AV-MDL-020, DASH-AV-MDL-028, DASH-AV-AVR-027, DASH-AV-AVR-028, DSRV-RTE-104
async fn commit_upload(
    app: Arc<App>,
    _slot: crate::models::UploadSlot,
    pending: Pending,
    name: ModelName,
    replace: bool,
    total: u64,
) -> Result<Response, Fail> {
    let (store, limits) = (app.models.store.clone(), app.models.limits);
    let _lock = app.models.applied.lock().await;
    let conflict = |detail: String, name: Option<&str>| -> Result<Response, Fail> {
        Ok(json_answer(StatusCode::CONFLICT, refusal(detail, name)))
    };
    let answered: Result<Response, Fail> = async {
        let listed = store.stored_async().await?;
        let existing = listed.iter().find(|s| same_model(&s.name, name.as_str()));
        if let Some(e) = existing.filter(|_| !replace) {
            return conflict(
                "a model of that name is stored; replace=1 replaces it".into(),
                Some(&e.name),
            );
        }
        let others: u64 =
            listed.iter().map(|s| s.bytes).sum::<u64>() - existing.map_or(0, |e| e.bytes);
        if others + total > limits.max_total_bytes {
            return conflict(
                format!(
                    "the stored models would total more than {} bytes; delete one first",
                    limits.max_total_bytes
                ),
                None,
            );
        }
        if existing.is_none() && listed.len() >= limits.max_models {
            return conflict(
                format!(
                    "{} models are stored, the most the store holds; delete one first",
                    limits.max_models
                ),
                None,
            );
        }
        // An entry the listing does not show (a directory, a link, a case variant) holding the name is a collision too.
        let own = existing.map(|e| e.name.as_str());
        if store
            .names_async()
            .await?
            .iter()
            .any(|n| same_model(n, name.as_str()) && Some(n.as_str()) != own)
        {
            return conflict(
                "a file that is not a stored model holds that name".into(),
                Some(name.as_str()),
            );
        }
        // A listed name is in the grammar, so the stored spelling always parses; were it not, renaming over another spelling would be worse
        // than failing.
        let dest = match existing {
            Some(e) => match ModelName::new(&e.name) {
                Some(n) => n,
                None => return Ok(failure(None)),
            },
            None => name.clone(),
        };
        let committed = store
            .commit_async(&pending, dest.clone(), existing.is_some())
            .await;
        match committed {
            Err(e) => return Ok(failure(code_of(&e))),
            Ok(Commit::Exists) => {
                return conflict(
                    "a model of that name was stored meanwhile".into(),
                    Some(name.as_str()),
                );
            }
            Ok(Commit::Ok) => {}
        }
        app.models.applied.refresh(&store.loadable_async().await?);
        let stored = store.stored_async().await?;
        let Some(entry) = stored.iter().find(|s| same_model(&s.name, dest.as_str())) else {
            return Ok(failure(None));
        };
        let active = app.models.applied.get().model.map(|m| m.name);
        let body = Json::Obj(vec![
            (key("ok"), Json::Bool(true)),
            (key("model"), entry_json(entry, active.as_deref())),
        ])
        .stringify();
        Ok(json_answer(StatusCode::CREATED, body))
    }
    .await;
    drop(pending); // the temporary file is removed in every case, before the answer
    // A listing or commit that fails is the failure answer of DSRV-RTE-105, with the error's name when the failure carries one.
    answered.or_else(|f| Ok(failure(code_in(&f).as_deref())))
}

/// Whether the request is the upload, `POST /avatar/models`, which the router hands its body.
pub fn is_upload(parts: &Parts, target: &Target) -> bool {
    parts.method == Method::POST && target.path == "/avatar/models"
}

/// `POST /avatar/models?name=&replace=1`: the gate, the refusals before the body, the streamed write and head checks, then the commit
/// (DASH-AV-MDL-015 to -032, DSRV-RTE-099 to -105). Before the body is whole a client that leaves abandons the upload: the handler's
/// future is dropped, which removes the temporary file and gives the slot back (DSRV-RTE-103).
// @spec DASH-AV-MDL-015, DASH-AV-MDL-016, DASH-AV-MDL-017, DASH-AV-MDL-018, DASH-AV-MDL-019, DASH-AV-MDL-020, DASH-AV-MDL-029, DSRV-RTE-099, DSRV-RTE-102, DSRV-RTE-103, DSRV-HTTP-001
pub async fn upload(
    app: &Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    match app.gate.authorized(&crate::access::Asked::of(parts)).await {
        Ok(BearerResult::Ok) => {}
        Ok(other) => return Ok(gate_refusal(other == BearerResult::Busy)),
        Err(e) => return Err(Fail::Error(format!("StoreError: {}", e.message))),
    }
    let limits = app.models.limits;
    let refuse = |status: StatusCode, detail: String, name: Option<&str>| {
        Ok(stopped(status, refusal(detail, name), None))
    };
    // `Number(header)` must be a safe non-negative integer; a chunked body declares nothing.
    let declared = match parts.headers.get(CONTENT_LENGTH) {
        None => None,
        Some(v) => {
            let n = latin1(v).trim().parse::<f64>().unwrap_or(f64::NAN);
            if !(n.is_finite() && n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&n))
            {
                return refuse(
                    StatusCode::BAD_REQUEST,
                    "Content-Length is not a byte count".into(),
                    None,
                );
            }
            Some(n as u64)
        }
    };
    if declared.is_some_and(|d| d > limits.max_bytes) {
        return refuse(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "the file is over {} bytes, dashboard.models.max_bytes",
                limits.max_bytes
            ),
            None,
        );
    }
    let Some(query) = target.param("name").filter(|q| !q.is_empty()) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "the name query is required".into(),
            None,
        );
    };
    let Some(name) = ModelName::new(&derived_name(query)) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "the name cannot be stored".into(),
            None,
        );
    };
    let replace = target.param("replace") == Some("1");
    let Some(slot) = app.models.store.take_slot() else {
        return refuse(
            StatusCode::CONFLICT,
            "another upload is running".into(),
            None,
        );
    };
    let listed = app.models.store.stored_async().await?;
    let existing = listed.iter().find(|s| same_model(&s.name, name.as_str()));
    if let Some(e) = existing.filter(|_| !replace) {
        return refuse(
            StatusCode::CONFLICT,
            "a model of that name is stored; replace=1 replaces it".into(),
            Some(&e.name),
        );
    }
    let others: u64 = listed.iter().map(|s| s.bytes).sum::<u64>() - existing.map_or(0, |e| e.bytes);
    if existing.is_none() && listed.len() >= limits.max_models {
        return refuse(
            StatusCode::CONFLICT,
            format!(
                "{} models are stored, the most the store holds; delete one first",
                limits.max_models
            ),
            None,
        );
    }
    if declared.is_some_and(|d| others + d > limits.max_total_bytes)
        || others > limits.max_total_bytes
    {
        return refuse(
            StatusCode::CONFLICT,
            format!(
                "the stored models would total more than {} bytes; delete one first",
                limits.max_total_bytes
            ),
            None,
        );
    }
    match stream_body(app, body).await {
        Got::Gone => {
            let mut r = Response::new(Body::empty());
            *r.status_mut() = StatusCode::BAD_REQUEST;
            Ok(r)
        }
        Got::Stop(status, detail) => Ok(stopped(status, refusal(detail, None), None)),
        Got::Failed(e) => Ok(failure(code_of(&e))),
        Got::Done(pending, total) => {
            let app = app.clone();
            to_the_end(async move { commit_upload(app, slot, pending, name, replace, total).await })
                .await
        }
    }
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
            None // `POST` is the upload's, which takes the body (`is_upload`)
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
