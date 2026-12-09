//! The routes that read a body and publish: `POST /sink`, `POST /control`, `POST /mouth/routing` and `POST /tools/answer`. Answered as
//! the Node server's `routes.ts`, `routing.ts` and `tools-routes.ts` answer them, in the order they check: the gate (not for `/sink`),
//! the body, its JSON, the route's own checks, then the publish. `/sink` is served on both listeners; the others only on the full surface
//! (DASH-HOST-002). Where Node's text comes from the JavaScript engine or zod the status, the content type and the prefix are Node's and
//! the rest is the crate's own (DSRV-RTE-012); a failed append is `Error: <message>` as `String(err)` writes it (DSRV-RTE-013).
use crate::access::pass;
use crate::body::read_text;
use crate::events::{Issue, Json, PathSeg, Refusal, Text, is_line_id, parse_routing_patch};
use crate::guards::Target;
use crate::js::trim;
use crate::publish::{PublishError, now_ms, publish};
use crate::routes::{App, Fail, text};
use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;

/// Whether a request is one of the four routes': a `POST` to the exact path (DSRV-RTE-001).
// @spec DSRV-RTE-001, DASH-HOST-002
pub fn is_write_route(parts: &Parts, target: &Target) -> bool {
    parts.method == Method::POST
        && matches!(
            target.path.as_str(),
            "/sink" | "/control" | "/mouth/routing" | "/tools/answer"
        )
}

/// The answer to a request `is_write_route` accepted.
pub async fn handle_writes(
    app: &App,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    match target.path.as_str() {
        "/sink" => sink(app, parts, body).await,
        "/control" => control(app, parts, body).await,
        "/mouth/routing" => mouth_routing(app, parts, body).await,
        _ => tools_answer(app, parts, body).await,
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

/// `res.writeHead(status); res.end()`.
fn empty(status: StatusCode) -> Response {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = status;
    r
}

/// What `String(err)` writes for a zod error: the issues as indented JSON, a text that begins with `[`. The paths are the schema's and the
/// message is the crate's own.
fn zod_text(issues: &[Issue]) -> String {
    let list: Vec<serde_json::Value> = issues
        .iter()
        .map(|i| {
            let path: Vec<serde_json::Value> = i
                .path
                .iter()
                .map(|seg| match seg {
                    PathSeg::Index(n) => serde_json::json!(n),
                    PathSeg::Key(Text::Utf8(k)) => serde_json::json!(k),
                    PathSeg::Key(Text::Wide(u)) => serde_json::json!(String::from_utf16_lossy(u)),
                })
                .collect();
            serde_json::json!({"code": "invalid_value", "path": path, "message": "Invalid input"})
        })
        .collect();
    serde_json::to_string_pretty(&list).unwrap_or_else(|_| "[]".into())
}

/// The failure of a `JSON.parse` that throws: `SyntaxError`, the text after it the crate's own (DSRV-RTE-012).
fn syntax_error() -> Fail {
    Fail::Error("SyntaxError: the body is not valid JSON".into())
}

/// The failure of destructuring a body that is `null`: `TypeError`, the text after it the crate's own (DSRV-RTE-012).
fn null_body(first: &str) -> Fail {
    Fail::Error(format!(
        "TypeError: Cannot destructure property '{first}' of 'body' as it is null."
    ))
}

/// Publishes the event; a payload the schema refuses is the text of a zod error, a JSON array of its issues, which the crate writes in
/// its own words (DSRV-RTE-012) and a failed append is
/// `Error: <message>` (DSRV-RTE-013).
// @spec DSRV-RTE-004, DSRV-RTE-012, DSRV-RTE-013
async fn publish_event(app: &App, event_type: &str, payload: Json) -> Result<(), Fail> {
    match publish(&*app.bus, event_type, payload, now_ms()).await {
        Ok(_) => Ok(()),
        Err(PublishError::Refused(Refusal::Invalid(issues))) => Err(Fail::Error(zod_text(&issues))),
        Err(PublishError::Refused(other)) => Err(Fail::Error(format!("Error: {other:?}"))),
        Err(PublishError::Bus(e)) => Err(Fail::Error(format!("Error: {}", e.message))),
    }
}

/// The gate's refusal, or `None` when the request may go on.
async fn gated(app: &App, parts: &Parts, json: bool) -> Result<Option<Response>, Fail> {
    pass(&app.gate, &parts.method, &parts.headers, json).await
}

/// Whether a body's member `key` is present as the string `want`.
fn is_str(v: Option<&Json>, want: &str) -> bool {
    matches!(v, Some(Json::Str(t)) if t.is(want))
}

/// A JSON number that `Number.isInteger` accepts and `< 0` does not refuse.
fn non_negative_integer(v: Option<&Json>) -> bool {
    matches!(v, Some(Json::Num(n)) if n.is_finite() && n.fract() == 0.0 && *n >= 0.0)
}

/// `POST /sink`: the browser audio sink's report, published as `voice.playing` or `voice.done`.
// @spec DASH-SRV-SINK-002, DASH-SRV-SINK-003, DASH-SAY-SINK-005, DASH-SAY-SINK-006, DASH-SAY-SINK-007, DASH-SAY-SINK-008, DASH-SRV-HTTP-004
async fn sink(app: &App, parts: &Parts, body: Body) -> Result<Response, Fail> {
    let raw = read_text(&parts.headers, body).await?;
    let json = Json::parse(&raw).ok_or_else(syntax_error)?;
    if json == Json::Null {
        return Err(null_body("event"));
    }
    let event = json.get("event");
    let playing = is_str(event, "playing");
    if !playing && !is_str(event, "done") {
        return Ok(text(
            StatusCode::BAD_REQUEST,
            "event must be 'playing' or 'done'",
        ));
    }
    let seq = json.get("seq");
    if !non_negative_integer(seq) {
        return Ok(text(
            StatusCode::BAD_REQUEST,
            "seq must be a non-negative integer",
        ));
    }
    // A report is checked against the event's schema by the publish, so a value it refuses is a failure and nothing is published.
    let mut payload = Vec::new();
    for (key, v) in [("id", json.get("id")), ("seq", seq)] {
        if let Some(v) = v {
            payload.push((Text::from(key), v.clone()));
        }
    }
    payload.push((Text::from("sink"), s("dashboard")));
    let mut members = vec!["preview"];
    if !playing {
        members.extend(["interrupted", "spokenText", "unsaidText", "final"]);
    }
    for key in members {
        if let Some(v) = json.get(key) {
            payload.push((Text::from(key), v.clone()));
        }
    }
    let event_type = if playing {
        "voice.playing"
    } else {
        "voice.done"
    };
    publish_event(app, event_type, Json::Obj(payload)).await?;
    Ok(empty(StatusCode::NO_CONTENT))
}

/// Why a `POST /control` body is refused before anything is published, or `None`. What the event schema refuses is not checked here:
/// it stays a failure of the publish (DASH-SAY-009).
// @spec DASH-SAY-002, DASH-SAY-003, DASH-SAY-004, DASH-SAY-005, DASH-SAY-006
fn say_refusal(body: &Json) -> Option<String> {
    if !matches!(body, Json::Obj(_)) {
        return None;
    }
    let say = is_str(body.get("cmd"), "say");
    let route = body.get("route");
    let dashboard_only =
        matches!(route, Some(Json::Arr(a)) if a.len() == 1 && is_str(a.first(), "dashboard"));
    let preview = matches!(body.get("preview"), Some(Json::Bool(true)));
    if !say {
        let extra: Vec<&str> = ["voice", "speed", "preview", "id"]
            .into_iter()
            .filter(|k| body.get(k).is_some())
            .collect();
        if !extra.is_empty() {
            let verb = if extra.len() == 1 { "is" } else { "are" };
            return Some(format!("{} {verb} only for cmd \"say\"", extra.join(", ")));
        }
        return dashboard_only.then(|| "the route [\"dashboard\"] is only for a preview".into());
    }
    if !body.get("id").is_some_and(is_line_id) {
        return Some("a say needs an id that is a UUID version 4".into());
    }
    let blank = match body.get("text") {
        Some(Json::Str(t)) => t.as_str().is_some_and(|t| trim(t).is_empty()),
        _ => true,
    };
    if blank {
        return Some("a say needs a non-blank text".into());
    }
    if body.get("target").is_some() && !is_str(body.get("target"), "cortex") {
        return Some("a say's target can only be cortex".into());
    }
    if preview && route.is_some() && !dashboard_only {
        return Some("a preview's route can only be [\"dashboard\"]".into());
    }
    if dashboard_only && !preview {
        return Some("the route [\"dashboard\"] is only for a preview".into());
    }
    None
}

/// `POST /control`: an operator command, published as a `control` event; a `say` is answered 202 with its line id, every other command 204.
// @spec DASH-SRV-HTTP-007, DASH-SRV-HTTP-008, DASH-SRV-HTTP-017, DASH-SAY-001, DASH-SAY-002, DASH-SAY-003, DASH-SAY-004, DASH-SAY-005, DASH-SAY-006, DASH-SAY-007, DASH-SAY-008, DASH-SAY-009, DASH-SAY-024
async fn control(app: &App, parts: &Parts, body: Body) -> Result<Response, Fail> {
    if let Some(refusal) = gated(app, parts, false).await? {
        return Ok(refusal);
    }
    let raw = read_text(&parts.headers, body).await?;
    let json = Json::parse(&raw).ok_or_else(syntax_error)?;
    if let Some(why) = say_refusal(&json) {
        let mut r = Response::new(Body::from(why));
        *r.status_mut() = StatusCode::BAD_REQUEST;
        r.headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
        return Ok(r);
    }
    if json == Json::Null {
        return Err(null_body("cmd"));
    }
    // A preview goes to the dashboard tab that minted it: its route is ["dashboard"], set when the body has none (DASH-SAY-007); a
    // `null` route counts as none, as `route ?? ...` reads it.
    let route = match json.get("route") {
        None | Some(Json::Null) if matches!(json.get("preview"), Some(Json::Bool(true))) => {
            Some(Json::Arr(vec![s("dashboard")]))
        }
        None | Some(Json::Null) => None,
        Some(r) => Some(r.clone()),
    };
    let mut payload = Vec::new();
    for key in [
        "cmd", "text", "target", "route", "id", "voice", "speed", "preview",
    ] {
        let v = if key == "route" {
            route.clone()
        } else {
            json.get(key).cloned()
        };
        if let Some(v) = v {
            payload.push((Text::from(key), v));
        }
    }
    publish_event(app, "control", Json::Obj(payload)).await?;
    // A say is answered with the line id the page minted (DASH-SAY-001); every other cmd with 204.
    if is_str(json.get("cmd"), "say") {
        let id = json.get("id").cloned().unwrap_or(Json::Null);
        let mut r = Response::new(Body::from(obj(vec![("id", id)]).stringify()));
        *r.status_mut() = StatusCode::ACCEPTED;
        r.headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        return Ok(r);
    }
    Ok(empty(StatusCode::NO_CONTENT))
}

/// `send(res, 400, why)` of `routing.ts`: a text body as `text/plain; charset=utf-8`.
fn routing_refusal(why: &str) -> Response {
    let mut r = Response::new(Body::from(why.to_string()));
    *r.status_mut() = StatusCode::BAD_REQUEST;
    r.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    r
}

/// `POST /mouth/routing`: re-routes mouth's outputs by sending it a `set_routing` command; the dashboard keeps no routing state.
// @spec DASH-SRV-ROUTE-001, DASH-SRV-ROUTE-002, DASH-SRV-ROUTE-003
async fn mouth_routing(app: &App, parts: &Parts, body: Body) -> Result<Response, Fail> {
    if let Some(refusal) = gated(app, parts, false).await? {
        return Ok(refusal);
    }
    let raw = read_text(&parts.headers, body).await?;
    let Some(json) = Json::parse(&raw) else {
        return Ok(routing_refusal("body must be JSON"));
    };
    // The text after `bad outputs: ` is zod's message in Node and the crate's own here (DSRV-RTE-012).
    let patch = match json.get("outputs") {
        Some(outputs) => parse_routing_patch(outputs.clone()),
        None => Err(vec![]),
    };
    let patch = match patch {
        Ok(Json::Obj(m)) if m.is_empty() => {
            return Ok(routing_refusal("outputs must name at least one output"));
        }
        Ok(p) => p,
        Err(_) => return Ok(routing_refusal("bad outputs: Invalid input")),
    };
    let payload = obj(vec![
        ("cmd", s("set_routing")),
        ("target", s("mouth")),
        ("routing", patch),
    ]);
    publish_event(app, "control", payload).await?;
    Ok(empty(StatusCode::NO_CONTENT))
}

/// `POST /tools/answer { id, allow }`: publishes `tool.answer` for a confirmation prompt; nothing but `id` and `allow` reaches the bus.
// @spec DASH-SET-TOOL-001, DASH-SET-TOOL-002
async fn tools_answer(app: &App, parts: &Parts, body: Body) -> Result<Response, Fail> {
    if let Some(refusal) = gated(app, parts, true).await? {
        return Ok(refusal);
    }
    let raw = read_text(&parts.headers, body).await?;
    let Some(json) = Json::parse(&raw) else {
        return Ok(text(StatusCode::BAD_REQUEST, "body must be JSON"));
    };
    if !matches!(json, Json::Obj(_)) {
        return Ok(text(StatusCode::BAD_REQUEST, "body must be a JSON object"));
    }
    // The length is JavaScript's: UTF-16 code units.
    let (Some(id @ Json::Str(t)), Some(allow @ Json::Bool(_))) =
        (json.get("id"), json.get("allow"))
    else {
        return Ok(shape_refused());
    };
    if !(1..=256).contains(&t.utf16_len()) {
        return Ok(shape_refused());
    }
    let payload = obj(vec![("id", id.clone()), ("allow", allow.clone())]);
    publish_event(app, "tool.answer", payload).await?;
    Ok(empty(StatusCode::ACCEPTED))
}

fn shape_refused() -> Response {
    text(
        StatusCode::BAD_REQUEST,
        "body must be { id: string of 1 to 256 characters, allow: boolean }",
    )
}
