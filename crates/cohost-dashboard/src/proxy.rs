//! The routes that call another service: `GET /options/voices`, `GET /options/models` (full surface only) and `GET /audio/*` (both
//! listeners). Ungated, answered as the Node server answers them (`options.ts`, the audio route of `routes.ts`); the limits and
//! the client are in `upstream` (dashboard-server design, "Outgoing requests").
use crate::events::{Json, Text};
use crate::js::json_text;
use crate::routes::{App, Fail, blocking};
use crate::upstream::{Fault, declared_length, read_body};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use serde_json::json;
use tokio::time::Instant;

/// A JSON answer with its text written already: `application/json`, `no-store`.
fn json_answer(status: StatusCode, text: String) -> Response {
    let mut r = Response::new(Body::from(text));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, "application/json".parse().unwrap());
    r.headers_mut()
        .insert(CACHE_CONTROL, "no-store".parse().unwrap());
    r
}

/// `{ok: false, detail}` with `status`.
fn refusal(status: StatusCode, detail: &str) -> Result<Response, Fail> {
    let text = json_text(&json!({"ok": false, "detail": detail}))
        .map_err(|e| Fail::Error(e.to_string()))?;
    Ok(json_answer(status, text))
}

/// The answer to a proxy route, or `None` for a request none of them names.
// @spec DSRV-RTE-001, DASH-SRV-SINK-001
pub async fn handle_proxies(
    app: &App,
    parts: &Parts,
    path: &str,
) -> Option<Result<Response, Fail>> {
    if parts.method != Method::GET {
        return None;
    }
    if path.starts_with("/audio/") {
        return Some(audio(app, path).await);
    }
    Some(match path {
        "/options/voices" => voices(app).await,
        "/options/models" => models(app).await,
        _ => return None,
    })
}

/// A pick list's 502 text: the one Node builds.
type Refused = String;

/// Whether `status` is one `fetch` with `redirect: "error"` fails on.
fn is_redirect(status: StatusCode) -> bool {
    matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308)
}

/// GETs `<base><path>` once for a pick list and returns the parsed JSON body, or the text of the 502 that refuses it.
// @spec DASH-SET-OPT-003, DASH-SET-OPT-004, DSRV-UP-009
async fn fetch_json(app: &App, base: &str, path: &str, who: &str) -> Result<Json, Refused> {
    let limits = app.upstream.limits;
    let deadline = Instant::now() + limits.options_deadline;
    let late = || {
        format!(
            "{who} did not answer within {} s",
            limits.options_deadline.as_secs_f64()
        )
    };
    let reply = match app
        .upstream
        .send(base, path, Some("application/json"), deadline)
        .await
    {
        Ok(r) => r,
        Err(Fault::Timeout) => return Err(late()),
        Err(_) => return Err(format!("{who} is unreachable")),
    };
    let status = reply.status();
    if is_redirect(status) {
        return Err(format!("{who} is unreachable"));
    }
    if !status.is_success() {
        return Err(format!("{who} answered {}", status.as_u16()));
    }
    let over = || format!("{who} answered more than 1 MiB");
    if declared_length(reply.headers()).is_some_and(|n| n > limits.options_max_bytes as u64) {
        return Err(over());
    }
    let declared = declared_length(reply.headers());
    let bytes = match read_body(
        reply.into_body(),
        deadline,
        limits.options_max_bytes,
        declared,
    )
    .await
    {
        Ok(b) => b,
        Err(Fault::TooLarge) => return Err(over()),
        Err(Fault::Timeout) => return Err(late()),
        Err(_) => return Err(format!("{who} dropped the answer")),
    };
    Json::parse(&String::from_utf8_lossy(&bytes))
        .ok_or_else(|| format!("{who} answered something other than JSON"))
}

/// A string's UTF-16 code units, the order JavaScript's default sort compares.
fn units(t: &Text) -> Vec<u16> {
    match t {
        Text::Utf8(s) => s.encode_utf16().collect(),
        Text::Wide(u) => u.clone(),
    }
}

/// `{<key>: [names]}` as `JSON.stringify` writes it, the names sorted by UTF-16 code unit.
fn list_answer(key: &str, mut names: Vec<Text>) -> Response {
    names.sort_by_cached_key(units);
    let list = Json::Obj(vec![(
        Text::from(key),
        Json::Arr(names.into_iter().map(Json::Str).collect()),
    )]);
    json_answer(StatusCode::OK, list.stringify())
}

/// The pick-list answer for `result`: the 502 of a refusal.
fn pick(result: Result<Response, Refused>) -> Result<Response, Fail> {
    match result {
        Ok(r) => Ok(r),
        Err(detail) => refusal(StatusCode::BAD_GATEWAY, &detail),
    }
}

/// The voice ids of the voice server, sorted and without duplicates, while the stored engine is `kokoro`.
// @spec DASH-SET-OPT-001, DASH-SET-OPT-005
async fn voices(app: &App) -> Result<Response, Fail> {
    let store = app.store.clone();
    let config = blocking(move || store.lock().unwrap_or_else(|e| e.into_inner()).config()).await?;
    let config = match config {
        Ok(c) => c,
        Err(e) => return refusal(StatusCode::INTERNAL_SERVER_ERROR, &e.message),
    };
    let engine = match config.get("voice").and_then(|v| v.get("engine")) {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => "undefined".to_string(),
    };
    if engine != "kokoro" {
        return refusal(
            StatusCode::BAD_GATEWAY,
            &format!("no voice list for engine {engine}"),
        );
    }
    let who = "the voice server";
    pick(
        async {
            let body = fetch_json(app, &app.urls.tts, "/v1/audio/voices", who).await?;
            let not_a_list = || format!("{who} answered a body that is not a voice list");
            let Some(Json::Arr(items)) = body.get("voices") else {
                return Err(not_a_list());
            };
            let mut ids = Vec::new();
            for item in items {
                match item {
                    Json::Str(t) => ids.push(t.clone()),
                    _ => return Err(not_a_list()),
                }
            }
            ids.sort_by_cached_key(units);
            ids.dedup();
            Ok(list_answer("voices", ids))
        }
        .await,
    )
}

/// The names of Ollama's installed models, sorted, each as often as Ollama lists it.
// @spec DASH-SET-OPT-002
async fn models(app: &App) -> Result<Response, Fail> {
    let who = "Ollama";
    pick(
        async {
            let body = fetch_json(app, &app.urls.ollama, "/api/tags", who).await?;
            let not_a_list = || format!("{who} answered a body that is not a model list");
            let Some(Json::Arr(items)) = body.get("models") else {
                return Err(not_a_list());
            };
            let mut names = Vec::new();
            for item in items {
                match item.get("name") {
                    Some(Json::Str(t)) => names.push(t.clone()),
                    _ => return Err(not_a_list()),
                }
            }
            Ok(list_answer("models", names))
        }
        .await,
    )
}

/// The voice service's reply to `GET <path>`, whole, answered with its status and content-type and no other header.
// @spec DASH-SRV-SINK-001, DSRV-UP-003, DSRV-UP-004, DSRV-UP-005, DSRV-UP-006, DSRV-UP-007, DSRV-UP-008, DSRV-UP-011, DASH-SRV-HTTP-004
async fn audio(app: &App, path: &str) -> Result<Response, Fail> {
    let limits = app.upstream.limits;
    // The place comes first and the deadline starts after it: waiting for a turn is not part of the 30 s (DSRV-UP-011).
    let _slot = app.upstream.audio_slot().await;
    let deadline = Instant::now() + limits.audio_deadline;
    let late = || {
        Fail::Error(format!(
            "Error: the voice service's reply was not complete within {} s",
            limits.audio_deadline.as_secs_f64()
        ))
    };
    let big = || {
        Fail::Error(format!(
            "Error: the voice service's reply is larger than {} bytes",
            limits.audio_max_bytes
        ))
    };
    let reply = match app
        .upstream
        .send(&app.voice_url, path, None, deadline)
        .await
    {
        Ok(r) => r,
        Err(Fault::Timeout) => return Err(late()),
        Err(_) => return Err(Fail::Error("TypeError: fetch failed".into())),
    };
    let declared = declared_length(reply.headers());
    if declared.is_some_and(|n| n > limits.audio_max_bytes as u64) {
        return Err(big());
    }
    let (status, content_type) = {
        let types: Vec<&[u8]> = reply
            .headers()
            .get_all(CONTENT_TYPE)
            .iter()
            .map(|v| v.as_bytes())
            .collect();
        let value = if types.is_empty() {
            HeaderValue::from_static("audio/wav")
        } else {
            HeaderValue::from_bytes(&types.join(&b", "[..]))
                .map_err(|e| Fail::Error(e.to_string()))?
        };
        (reply.status(), value)
    };
    // The whole body before any header is written: a body that fails part-way is still a 500 (DASH-SRV-HTTP-004).
    let body = match read_body(
        reply.into_body(),
        deadline,
        limits.audio_max_bytes,
        declared,
    )
    .await
    {
        Ok(b) => b,
        Err(Fault::TooLarge) => return Err(big()),
        Err(Fault::Timeout) => return Err(late()),
        Err(_) => return Err(Fail::Error("TypeError: terminated".into())),
    };
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = status;
    r.headers_mut().insert(CONTENT_TYPE, content_type);
    r.headers_mut()
        .insert(CACHE_CONTROL, "no-store".parse().unwrap());
    Ok(r)
}
