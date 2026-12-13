//! `POST /inject/text`, `/inject/event`, `/inject/image` and `/inject/audio`, answered as the Node server's `inject.ts` answers them.
//! The text and event routes: the gate, the 64 KiB read, the body's UTF-8 and JSON, the route's own checks in `inject.ts`'s order with
//! its texts, the not-running refusal, then the publish (DSRV-RTE-019). The binary routes: the gate, the query's checks, the content
//! type, the read up to the cap of the kind, the empty body, the not-running refusal, the store of the upload and the publish
//! (DSRV-RTE-022). Served on the full surface only (DASH-HOST-002). Where Node's text comes from zod the status and the content type are
//! Node's and the message is the crate's own (DSRV-EVT-003).
use crate::access::pass;
use crate::body::{BODY_LIMIT, body_text, read_body, too_large};
use crate::events::{EVENT_TYPES, Json, PathSeg, Refusal, Text, has_member, normalise};
use crate::guards::{Target, latin1};
use crate::js::{collapse_whitespace, is_blank, trim};
use crate::publish::{now_ms, publish};
use crate::routes::{App, Fail, to_the_end};
use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use cohost_control::health::HealthState;
use cohost_control::manifest::service_manifest;
use std::sync::Arc;

/// The kinds of a unit's test inputs that are not bus event types: the service-level injections of the other routes.
const SERVICE_KINDS: [&str; 3] = ["text", "image", "audio"];

const PLATFORMS: [&str; 3] = ["twitch", "youtube", "discord"];

/// Whether a request is one of the four routes': a `POST` to the exact path (DSRV-RTE-001).
// @spec DSRV-RTE-001, DSRV-RTE-019, DSRV-RTE-021, DSRV-RTE-022
pub fn is_inject_route(parts: &Parts, target: &Target) -> bool {
    parts.method == Method::POST
        && matches!(
            target.path.as_str(),
            "/inject/text" | "/inject/event" | "/inject/image" | "/inject/audio"
        )
}

/// The answer to a request `is_inject_route` accepted.
pub async fn handle_inject(
    app: &Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    match target.path.as_str() {
        "/inject/image" => return inject_binary(app, parts, body, target, Kind::Image).await,
        "/inject/audio" => return inject_binary(app, parts, body, target, Kind::Audio).await,
        _ => {}
    }
    let body = match read_object(app, parts, body).await? {
        Ok(body) => body,
        Err(refusal) => return Ok(refusal),
    };
    if target.path == "/inject/text" {
        inject_text(app, &body).await
    } else {
        inject_event(app, &body).await
    }
}

fn s(x: &str) -> Json {
    Json::Str(Text::from(x))
}

fn obj(members: Vec<(&str, Json)>) -> Json {
    Json::Obj(
        members
            .into_iter()
            .map(|(k, v)| (Text::from(k), v))
            .collect(),
    )
}

fn answer(status: StatusCode, content_type: &'static str, body: String) -> Response {
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    r
}

/// `send(res, status, text)` of `inject.ts`: a text body as `text/plain; charset=utf-8`.
fn refusal(status: StatusCode, text: &str) -> Response {
    answer(status, "text/plain; charset=utf-8", text.to_string())
}

fn bad(text: &str) -> Response {
    refusal(StatusCode::BAD_REQUEST, text)
}

/// `send(res, status, object)`: `application/json`.
fn json_answer(status: StatusCode, body: &Json) -> Response {
    answer(status, "application/json", body.stringify())
}

/// The gate, the read and the parse that both routes share: the body as an object, or the answer to refuse it with.
// @spec DSRV-RTE-017, DSRV-RTE-019, DASH-SRV-HTTP-011, DASH-SRV-HTTP-018, DSRV-HTTP-008
async fn read_object(app: &App, parts: &Parts, body: Body) -> Result<Result<Json, Response>, Fail> {
    if let Some(r) = pass(&app.gate, &crate::access::Asked::of(parts), false).await? {
        return Ok(Err(r));
    }
    let read = read_body(&parts.headers, body, BODY_LIMIT).await?;
    if read.too_large {
        let mut r = too_large();
        r.headers_mut().insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        return Ok(Err(r));
    }
    let text = body_text(&read.data)?;
    let Some(json) = Json::parse(&text) else {
        return Ok(Err(bad("body must be JSON")));
    };
    if !matches!(json, Json::Obj(_)) {
        return Ok(Err(bad("body must be a JSON object")));
    }
    Ok(Ok(json))
}

/// The 409 for a unit that is `down` or `unknown` in the feed's `services` list, a unit with no entry counting as `unknown`.
// @spec MOD-TEST-005, DSRV-RTE-020
fn not_running(app: &App, unit: &str) -> Option<Response> {
    let state = app
        .feed
        .services()
        .into_iter()
        .find(|h| h.service == unit)
        .map(|h| h.state);
    if !matches!(
        state,
        None | Some(HealthState::Down) | Some(HealthState::Unknown)
    ) {
        return None;
    }
    let body = obj(vec![
        ("ok", Json::Bool(false)),
        ("detail", s(&format!("service not running: {unit}"))),
    ]);
    Some(json_answer(StatusCode::CONFLICT, &body))
}

/// Publishes the event and answers 202 with the id the bus gave it.
// @spec DSRV-RTE-004, DSRV-RTE-013
async fn publish_accepted(app: &App, event_type: &str, payload: Json) -> Result<Response, Fail> {
    let id = publish(&*app.bus, event_type, payload, now_ms())
        .await
        .map_err(|e| Fail::Error(e.text()))?;
    Ok(accepted(&id))
}

/// Publishes the event and answers 202 with `id`, the one the event itself carries.
async fn publish_accepted_as(
    app: &App,
    event_type: &str,
    payload: Json,
    id: &str,
) -> Result<Response, Fail> {
    publish_event(app, event_type, payload).await?;
    Ok(accepted(id))
}

fn accepted(id: &str) -> Response {
    json_answer(StatusCode::ACCEPTED, &obj(vec![("id", s(id))]))
}

/// A random version 4 UUID in its text form, the id of a service-level request.
fn uuid() -> Result<String, Fail> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| Fail::Error(e.to_string()))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

/// `SOURCE_TAG.test(source)`: `[a-z][a-z0-9-]{0,31}` over the whole text (JavaScript's `$` does not match before a final newline).
fn is_source_tag(t: &Text) -> bool {
    t.as_str().is_some_and(is_tag)
}

fn is_tag(tag: &str) -> bool {
    let b = tag.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// The `as` of a text injection.
#[derive(Clone, Copy, PartialEq, Eq)]
enum As {
    Chat,
    Speech,
    Vision,
    Tool,
}

/// The optional member `key` as a boolean: `None` when absent, `Err` when present (`null` included) and not a boolean.
fn flag(b: &Json, key: &str) -> Result<Option<bool>, ()> {
    match b.get(key) {
        None => Ok(None),
        Some(Json::Bool(v)) => Ok(Some(*v)),
        Some(_) => Err(()),
    }
}

/// `POST /inject/text`: the checks of `inject.ts`, in its order, then the one publish the level and `as` name.
// @spec DASH-SRV-INJ-001, DASH-SRV-INJ-002, DASH-SRV-INJ-003, DASH-SRV-INJ-004, DASH-SRV-INJ-008, DASH-SRV-INJ-009, DASH-SRV-INJ-011, DASH-SRV-INJ-012, DSRV-RTE-019
async fn inject_text(app: &App, b: &Json) -> Result<Response, Fail> {
    let service = match b.get("level") {
        Some(Json::Str(t)) if t.is("service") => true,
        Some(Json::Str(t)) if t.is("bus") => false,
        _ => return Ok(bad("level must be 'service' or 'bus'")),
    };
    let kind = match b.get("as") {
        None | Some(Json::Null) => As::Chat,
        Some(Json::Str(t)) if t.is("chat") => As::Chat,
        Some(Json::Str(t)) if t.is("speech") => As::Speech,
        Some(Json::Str(t)) if t.is("vision") => As::Vision,
        Some(Json::Str(t)) if t.is("tool") => As::Tool,
        _ => return Ok(bad("as must be chat, speech, vision or tool")),
    };
    if kind == As::Tool && !service {
        return Ok(bad("as: tool is for level: service only"));
    }
    let text = match b.get("text") {
        Some(Json::Str(t)) if !is_blank(t) => t,
        _ => return Ok(bad("text must be a non-blank string")),
    };
    let Ok(remember) = flag(b, "remember") else {
        return Ok(bad("remember must be a boolean"));
    };
    let user = match b.get("user") {
        None => None,
        Some(Json::Str(t)) => Some(t),
        Some(_) => return Ok(bad("user must be a string")),
    };
    let platform = match b.get("platform") {
        None => None,
        Some(Json::Str(t)) if PLATFORMS.iter().any(|p| t.is(p)) => Some(t),
        Some(_) => return Ok(bad("platform must be twitch, youtube or discord")),
    };
    let Ok(is_mod) = flag(b, "isMod") else {
        return Ok(bad("isMod must be a boolean"));
    };
    let Ok(is_sub) = flag(b, "isSub") else {
        return Ok(bad("isSub must be a boolean"));
    };
    if service && !matches!(kind, As::Chat | As::Tool) {
        return Ok(bad(
            "service-level text injection supports only as: chat or tool; use level: bus for speech/vision",
        ));
    }
    let mut source = None;
    if let Some(v) = b.get("source") {
        if service || kind != As::Speech {
            return Ok(bad("source is only for level: bus, as: speech"));
        }
        match v {
            Json::Str(t) if is_source_tag(t) => source = Some(t),
            _ => return Ok(bad("source must match [a-z][a-z0-9-]{0,31}")),
        }
    }
    let text_json = Json::Str(text.clone());
    let remember_json = Json::Bool(remember == Some(true));

    if kind == As::Tool {
        if let Some(r) = not_running(app, "tools") {
            return Ok(r);
        }
        let id = uuid()?;
        let payload = obj(vec![
            ("id", s(&id)),
            ("target", s("tools")),
            ("kind", s("text")),
            ("text", text_json),
            ("remember", Json::Bool(false)),
        ]);
        publish_event(app, "inject.request", payload).await?;
        return Ok(accepted(&id));
    }
    if service && let Some(r) = not_running(app, "chat") {
        return Ok(r);
    }
    // A user that is empty is none: `user ? ... : ...` and `user || default` read it as falsy.
    let user = user.filter(|t| !t.is_empty());
    let collapsed = Json::Str(collapse_whitespace(text));

    if service {
        let mut meta = Vec::new();
        if let Some(u) = user {
            meta.push(("user", Json::Str(u.clone())));
        }
        if let Some(p) = platform {
            meta.push(("platform", Json::Str(p.clone())));
        }
        if let Some(m) = is_mod {
            meta.push(("isMod", Json::Bool(m)));
        }
        if let Some(m) = is_sub {
            meta.push(("isSub", Json::Bool(m)));
        }
        let id = uuid()?;
        let payload = obj(vec![
            ("id", s(&id)),
            ("target", s("chat")),
            ("kind", s("text")),
            ("text", text_json),
            ("meta", obj(meta)),
            ("remember", remember_json),
        ]);
        publish_event(app, "inject.request", payload).await?;
        return Ok(accepted(&id));
    }
    let (event_type, payload) = match kind {
        As::Chat => (
            "chat.message",
            obj(vec![
                (
                    "platform",
                    platform.map_or_else(|| s("twitch"), |p| Json::Str(p.clone())),
                ),
                (
                    "user",
                    user.map_or_else(|| s("injected_viewer"), |u| Json::Str(u.clone())),
                ),
                ("text", collapsed),
                ("isMod", Json::Bool(is_mod == Some(true))),
                ("isSub", Json::Bool(is_sub == Some(true))),
                ("injected", Json::Bool(true)),
                ("remember", remember_json),
            ]),
        ),
        As::Speech => {
            let mut members = vec![
                (
                    "speaker",
                    user.map_or_else(|| s("injected"), |u| Json::Str(u.clone())),
                ),
                ("text", collapsed),
                ("durationMs", Json::Num(0.0)),
                ("injected", Json::Bool(true)),
                ("remember", remember_json),
            ];
            if let Some(src) = source {
                members.push(("source", Json::Str(src.clone())));
            }
            ("speech.heard", obj(members))
        }
        _ => (
            "vision.summary",
            obj(vec![
                ("text", collapsed),
                ("changed", Json::Bool(true)),
                ("injected", Json::Bool(true)),
                ("remember", remember_json),
            ]),
        ),
    };
    publish_accepted(app, event_type, payload).await
}

async fn publish_event(app: &App, event_type: &str, payload: Json) -> Result<(), Fail> {
    publish(&*app.bus, event_type, payload, now_ms())
        .await
        .map(|_| ())
        .map_err(|e| Fail::Error(e.text()))
}

/// The issues of a refused `data` as `{ok: false, issues}`: each `{path, message}` with the path as `issue.path.join(".")` writes it and
/// the message the crate's own.
// @spec DSRV-EVT-003, DSRV-RTE-016
fn issues_answer(issues: &[crate::events::Issue]) -> Response {
    let list = issues
        .iter()
        .map(|issue| {
            let mut path: Vec<u16> = Vec::new();
            for (i, seg) in issue.path.iter().enumerate() {
                if i > 0 {
                    path.push(u16::from(b'.'));
                }
                match seg {
                    PathSeg::Index(n) => path.extend(n.to_string().encode_utf16()),
                    PathSeg::Key(Text::Utf8(k)) => path.extend(k.encode_utf16()),
                    PathSeg::Key(Text::Wide(u)) => path.extend(u.iter().copied()),
                }
            }
            obj(vec![
                ("path", Json::Str(Text::from_units(path))),
                ("message", s("the value is not valid")),
            ])
        })
        .collect();
    let body = obj(vec![("ok", Json::Bool(false)), ("issues", Json::Arr(list))]);
    json_answer(StatusCode::BAD_REQUEST, &body)
}

/// `POST /inject/event { unit, type, data }`: publishes one bus event as a test input to a unit, after checking the unit, that the type is
/// one of its declared inputs and that the data is valid for the type. The answer's id is the published event's bus id.
// @spec MOD-TEST-002, MOD-TEST-003, MOD-TEST-004, MOD-TEST-005, MOD-TEST-006, DSRV-EVT-003, DSRV-RTE-019, DSRV-RTE-020
async fn inject_event(app: &App, b: &Json) -> Result<Response, Fail> {
    let def = match b.get("unit") {
        Some(Json::Str(t)) => t.as_str().and_then(|unit| {
            service_manifest()
                .iter()
                .find(|d| d.id == unit && d.pnpm_filter.is_some())
        }),
        _ => None,
    };
    let Some(def) = def else {
        return Ok(bad("unit must be a unit of the stack"));
    };
    let inputs = def.test.inputs;
    let event_type = match b.get("type") {
        Some(Json::Str(t)) => t
            .as_str()
            .filter(|ty| !SERVICE_KINDS.contains(ty) && inputs.contains(ty)),
        _ => None,
    };
    let Some(event_type) = event_type else {
        let listed: Vec<&str> = inputs
            .iter()
            .copied()
            .filter(|i| !SERVICE_KINDS.contains(i))
            .collect();
        let listed = if listed.is_empty() {
            "none".to_string()
        } else {
            listed.join(", ")
        };
        return Ok(bad(&format!(
            "type must be one of {}'s test inputs: {listed}",
            def.id
        )));
    };
    if !EVENT_TYPES.contains(&event_type) {
        return Ok(bad(&format!("{event_type} is not a bus event type")));
    }
    // An absent `data` is `undefined` to zod and `null` here: both are one issue at the root.
    let data = b.get("data").cloned().unwrap_or(Json::Null);
    let parsed = match normalise(event_type, data) {
        Ok(parsed) => parsed,
        Err(Refusal::Invalid(issues)) => return Ok(issues_answer(&issues)),
        Err(_) => return Ok(bad(&format!("{event_type} is not a bus event type"))),
    };
    if let Some(r) = not_running(app, def.id) {
        return Ok(r);
    }
    let payload = match parsed {
        Json::Obj(mut members) if has_member(event_type, "injected") => {
            // `{...parsed.data, injected: true}`: an existing member keeps its place.
            match members.iter_mut().find(|(k, _)| k.is("injected")) {
                Some((_, v)) => *v = Json::Bool(true),
                None => members.push((Text::from("injected"), Json::Bool(true))),
            }
            Json::Obj(members)
        }
        other => other,
    };
    publish_accepted(app, event_type, payload).await
}

// ---------------------------------------------------------------------------------------------------------- the binary routes

/// The kind of clip a binary route takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Image,
    Audio,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Image => "image",
            Kind::Audio => "audio",
        }
    }

    fn types(self) -> &'static [&'static str] {
        match self {
            Kind::Image => &["image/png", "image/jpeg", "image/webp"],
            Kind::Audio => &[
                "audio/wav",
                "audio/x-wav",
                "audio/mpeg",
                "audio/ogg",
                "audio/webm",
                "audio/mp4",
            ],
        }
    }
}

/// The units an audio injection can be for (DASH-SRV-INJ-010).
const AUDIO_TARGETS: [&str; 2] = ["ears", "connector-discord"];

/// A random 128-bit id in lower-case hex, the key of a stored upload.
fn upload_id() -> Result<String, Fail> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| Fail::Error(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// The 413 of a body over the cap of its kind: `<kind> exceeds <cap> bytes` as `text/plain; charset=utf-8`, with `connection: close`
/// and the bounded discard of the listener (DSRV-HTTP-008).
fn over_the_cap(kind: Kind, cap: usize) -> Response {
    let mut r = too_large();
    *r.body_mut() = Body::from(format!("{} exceeds {cap} bytes", kind.name()));
    r.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    r
}

/// The content type as `inject.ts` reads it: the header's text, one character to a byte, before the first `;`, trimmed with
/// ECMAScript's `trim` and lower-cased. A missing header is the empty text.
fn content_type_of(headers: &axum::http::HeaderMap) -> String {
    let all = headers.get(CONTENT_TYPE).map(latin1).unwrap_or_default();
    let before = all.split(';').next().unwrap_or_default();
    trim(before).to_lowercase()
}

/// `POST /inject/image` and `POST /inject/audio`: the gate, then the refusals of `injectBinary` in its order, the upload's store and
/// the `inject.request` that names it.
// @spec DASH-SRV-INJ-005, DASH-SRV-INJ-006, DASH-SRV-INJ-008, DASH-SRV-INJ-009, DASH-SRV-INJ-010, MOD-TEST-005, DASH-SRV-UPL-001, DASH-SRV-UPL-002, DASH-SRV-UPL-003, DSRV-RTE-022, DSRV-RTE-023, DSRV-RTE-024, DSRV-RTE-042
async fn inject_binary(
    app: &Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
    kind: Kind,
) -> Result<Response, Fail> {
    if let Some(r) = pass(&app.gate, &crate::access::Asked::of(parts), false).await? {
        return Ok(r);
    }
    let audio = kind == Kind::Audio;
    match target.param("level").unwrap_or("service") {
        "service" => {}
        "bus" => {
            return Ok(bad(
                "bus-level injection is text only: use POST /inject/text",
            ));
        }
        _ => return Ok(bad("level must be 'service' or 'bus'")),
    }
    let source = target.param("source");
    if let Some(source) = source
        && (!audio || !is_tag(source))
    {
        return Ok(bad(if audio {
            "source must match [a-z][a-z0-9-]{0,31}"
        } else {
            "source is only for audio"
        }));
    }
    let to = target.param("target");
    if let Some(to) = to
        && (!audio || !AUDIO_TARGETS.contains(&to))
    {
        return Ok(bad(if audio {
            "target must be ears or connector-discord"
        } else {
            "target is only for audio"
        }));
    }
    if to == Some("connector-discord") && source.is_some() {
        return Ok(bad("source is for ears, not connector-discord"));
    }
    let content_type = content_type_of(&parts.headers);
    if !kind.types().contains(&content_type.as_str()) {
        return Ok(refusal(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            &format!("unsupported content type '{content_type}'"),
        ));
    }
    let cap = if audio {
        app.uploads.max_audio_bytes
    } else {
        app.uploads.max_image_bytes
    };
    let read = read_body(&parts.headers, body, cap).await?;
    if read.too_large {
        return Ok(over_the_cap(kind, cap));
    }
    if read.data.is_empty() {
        return Ok(bad("empty body"));
    }
    let unit = if audio { to.unwrap_or("ears") } else { "eyes" };
    if let Some(r) = not_running(app, unit) {
        return Ok(r);
    }

    let (app, data) = (app.clone(), read.data);
    let params = BinaryRequest {
        unit: unit.to_string(),
        kind,
        content_type,
        user: target
            .param("user")
            .filter(|u| !u.is_empty())
            .map(String::from),
        source: source.map(String::from),
        remember: matches!(target.param("remember"), Some("1" | "true")),
    };
    // From here the work ends whether or not the client stays: the upload is stored and then announced (DSRV-RTE-042).
    to_the_end(async move { store_and_announce(&app, data, params).await }).await
}

/// What `inject_binary` has settled about a request before the upload is stored.
struct BinaryRequest {
    unit: String,
    kind: Kind,
    content_type: String,
    user: Option<String>,
    source: Option<String>,
    remember: bool,
}

/// The upload's store and the `inject.request` that names it.
async fn store_and_announce(
    app: &App,
    data: Vec<u8>,
    request: BinaryRequest,
) -> Result<Response, Fail> {
    let BinaryRequest {
        unit,
        kind,
        content_type,
        user,
        source,
        remember,
    } = request;
    let id = upload_id()?;
    if app
        .bus
        .put_upload(id.clone(), data, app.uploads.ttl_ms)
        .await
        .is_err()
    {
        return Ok(refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "upload store unavailable",
        ));
    }
    let request_id = uuid()?;
    let mut members = vec![
        ("id", s(&request_id)),
        ("target", s(&unit)),
        ("kind", s(kind.name())),
        ("uploadId", s(&id)),
        ("contentType", s(&content_type)),
    ];
    if user.is_some() || source.is_some() {
        let mut meta = Vec::new();
        if let Some(u) = &user {
            meta.push(("user", s(u)));
        }
        if let Some(src) = &source {
            meta.push(("source", s(src)));
        }
        members.push(("meta", obj(meta)));
    }
    members.push(("remember", Json::Bool(remember)));
    // A failed append leaves the stored upload to its expiry, as Node does (DSRV-RTE-024).
    publish_accepted_as(app, "inject.request", obj(members), &request_id).await
}
