//! The stack action routes: `POST /stack/(launch|rebuild|stop|restart|consolidate|reembed|reflect)` and the lifecycle routes
//! `POST /services/:id/(start|stop|restart)`, as `routes.ts` serves them. Both pass the one gate (DASH-SRV-CTRL-004) and share the
//! stack service's one action slot (DASH-HOST-STACK-003).
use crate::access::pass;
use crate::body::read_text;
use crate::events::Json;
use crate::guards::Target;
use crate::js::{decode_uri_component, trim};
use crate::reads::json_response;
use crate::routes::{App, Fail, text, to_the_end};
use crate::stack::{NOT_PROBED, Refusal, StackRequest};
use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use cohost_control::controller::{ActionOptions, LifecycleAction, Refusal as Refused};
use cohost_control::manifest::StartMode;
use cohost_control::stack::StackActionKind;
use serde_json::{Value, json};

/// The kind a path names under `/stack/`, as `^/stack/(launch|rebuild|stop|restart|consolidate|reembed|reflect)$` matches it.
// @spec DSRV-STK-039, DASH-HOST-STACK-025
fn stack_action(path: &str) -> Option<StackActionKind> {
    Some(match path.strip_prefix("/stack/")? {
        "launch" => StackActionKind::Launch,
        "rebuild" => StackActionKind::Rebuild,
        "stop" => StackActionKind::Stop,
        "restart" => StackActionKind::Restart,
        "consolidate" => StackActionKind::Consolidate,
        "reembed" => StackActionKind::Reembed,
        "reflect" => StackActionKind::Reflect,
        _ => return None,
    })
}

/// The raw id and the action of `^/services/([^/]+)/(start|stop|restart)$`.
fn lifecycle(path: &str) -> Option<(&str, LifecycleAction)> {
    let (id, action) = path.strip_prefix("/services/")?.rsplit_once('/')?;
    if id.is_empty() || id.contains('/') {
        return None;
    }
    let action = match action {
        "start" => LifecycleAction::Start,
        "stop" => LifecycleAction::Stop,
        "restart" => LifecycleAction::Restart,
        _ => return None,
    };
    Some((id, action))
}

/// Whether the request is one of these routes: a `POST` of an exact path, or `GET /stack/log` (DSRV-RTE-001).
pub fn is_stack_route(parts: &Parts, target: &Target) -> bool {
    (parts.method == Method::POST
        && (stack_action(&target.path).is_some() || lifecycle(&target.path).is_some()))
        || is_log(parts, target)
}

fn is_log(parts: &Parts, target: &Target) -> bool {
    parts.method == Method::GET && target.path == "/stack/log"
}

/// A JSON answer: `application/json` and no `cache-control`, as `res.writeHead(status, {"content-type": "application/json"})` writes it.
fn answer(status: u16, body: &Value) -> Result<Response, Fail> {
    json_response(
        StatusCode::from_u16(status).map_err(|e| Fail::Error(e.to_string()))?,
        body,
        false,
    )
}

fn not_probed() -> Result<Response, Fail> {
    answer(503, &json!({"ok": false, "detail": NOT_PROBED}))
}

/// The failure of a lifecycle lock that cannot be taken at all: the text of the error Node throws, which the one error rule answers 500
/// with (DSRV-STK-017).
fn lock_failure(why: String) -> Fail {
    Fail::Error(why)
}

// @spec DASH-SRV-CTRL-001, DASH-SRV-CTRL-004, DASH-HOST-STACK-002, DSRV-STK-014, DSRV-STK-017
pub async fn handle_stack(
    app: &App,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    if is_log(parts, target) {
        return build_log(app, parts).await;
    }
    if let Some(kind) = stack_action(&target.path) {
        return action(app, parts, kind).await;
    }
    let (id, verb) = lifecycle(&target.path).expect("is_stack_route named it");
    lifecycle_request(app, parts, body, id, verb).await
}

/// `GET /stack/log`: through the control-token gate, the record's plain-text log as a file, or 404 `no build log` when there is no record
/// (the LAN listener never reaches it, DASH-HOST-002).
// @spec DASH-HOST-STACK-021, DASH-HOST-STACK-022, DSRV-STK-024
async fn build_log(app: &App, parts: &Parts) -> Result<Response, Fail> {
    if let Some(refusal) = pass(&app.gate, &crate::access::Asked::of(parts), true).await? {
        return Ok(refusal);
    }
    let Some(file) = app.stack.as_ref().and_then(|s| s.log_file()) else {
        return answer_no_store(404, &json!({"ok": false, "detail": "no build log"}));
    };
    let mut r = Response::new(Body::from(file.text));
    r.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        "text/plain; charset=utf-8".parse().expect("a header value"),
    );
    r.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        "no-store".parse().expect("a header value"),
    );
    // The name is the kind and the start time: nothing in it needs escaping.
    r.headers_mut().insert(
        axum::http::header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{}\"", file.name)
            .parse()
            .map_err(|_| Fail::Error("the log's name is not a header value".into()))?,
    );
    Ok(r)
}

fn answer_no_store(status: u16, body: &Value) -> Result<Response, Fail> {
    json_response(
        StatusCode::from_u16(status).map_err(|e| Fail::Error(e.to_string()))?,
        body,
        true,
    )
}

/// A stack action: the gate, then the service's checks. The body is never read, and the action runs on its own task after the answer.
// @spec DASH-HOST-STACK-002, DASH-HOST-STACK-003, DASH-HOST-STACK-004, DASH-HOST-STACK-005, DASH-HOST-STACK-009, DSRV-STK-014, DSRV-STK-017
async fn action(app: &App, parts: &Parts, kind: StackActionKind) -> Result<Response, Fail> {
    if let Some(refusal) = pass(&app.gate, &crate::access::Asked::of(parts), false).await? {
        return Ok(refusal);
    }
    let Some(svc) = &app.stack else {
        return not_probed();
    };
    match svc.request(kind).map_err(lock_failure)? {
        StackRequest::Started(k) => answer(202, &json!({"ok": true, "action": k.as_str()})),
        StackRequest::Refused { status, detail } => {
            answer(status, &json!({"ok": false, "detail": detail}))
        }
    }
}

/// `mode` and `isolated` of a lifecycle body, the only members read; `None` where the body is malformed.
// @spec DASH-SRV-SVC-002
fn parse_body(raw: &str) -> Option<ActionOptions> {
    if trim(raw).is_empty() {
        return Some(ActionOptions::default());
    }
    let json = Json::parse(raw)?;
    if !matches!(json, Json::Obj(_)) {
        return None;
    }
    let mode = match json.get("mode") {
        None => None,
        Some(Json::Str(t)) if t.is("resume") => Some(StartMode::Resume),
        Some(Json::Str(t)) if t.is("fresh") => Some(StartMode::Fresh),
        Some(_) => return None,
    };
    let isolated = match json.get("isolated") {
        None => false,
        Some(Json::Bool(b)) => *b,
        Some(_) => return None,
    };
    Some(ActionOptions { mode, isolated })
}

/// A lifecycle request: the gate, the id (a malformed escape is an unknown service), the body, the slot, the controller's verb and its
/// answer. Everything after the body runs to its end when the client leaves (DSRV-RTE-042).
// @spec DASH-SRV-SVC-001, DASH-SRV-SVC-002, DASH-SRV-SVC-003, DASH-SRV-HTTP-013, DASH-HOST-STACK-003, DASH-HOST-STACK-009, DSRV-RTE-042, DSRV-STK-014, DSRV-STK-017
async fn lifecycle_request(
    app: &App,
    parts: &Parts,
    body: Body,
    raw_id: &str,
    verb: LifecycleAction,
) -> Result<Response, Fail> {
    if let Some(refusal) = pass(&app.gate, &crate::access::Asked::of(parts), false).await? {
        return Ok(refusal);
    }
    let Some(id) = decode_uri_component(raw_id) else {
        return answer(404, &json!({"ok": false, "detail": "unknown service"}));
    };
    let raw = read_text(&parts.headers, body).await?;
    let Some(opts) = parse_body(&raw) else {
        return Ok(text(StatusCode::BAD_REQUEST, "bad request body"));
    };
    let svc = app.stack.clone();
    to_the_end(async move {
        let Some(svc) = svc else {
            return not_probed();
        };
        let slot = match svc.try_acquire(&format!("service-{}", verb.as_str())) {
            Ok(s) => s,
            Err(Refusal::Busy) => {
                return answer(409, &json!({"ok": false, "detail": svc.busy_detail()}));
            }
            Err(Refusal::Failed(why)) => return Err(lock_failure(why)),
        };
        let Some(ops) = svc.ops() else {
            return not_probed();
        };
        let out = ops.lifecycle(verb, &id, opts).await;
        drop(slot);
        if let Some(refused) = out.refused {
            let status = match refused {
                Refused::Unknown => 404,
                Refused::Forbidden => 403,
            };
            return answer(status, &json!({"ok": false, "detail": out.detail}));
        }
        let mut body = json!({"ok": out.ok});
        if let Some(d) = out.detail.filter(|d| !d.is_empty()) {
            body["detail"] = d.into();
        }
        answer(200, &body)
    })
    .await
}
