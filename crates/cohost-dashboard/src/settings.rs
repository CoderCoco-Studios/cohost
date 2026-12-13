//! `GET` and `PUT /avatar/expressions` and `PUT /personality`, answered as the Node server's `expressions.ts` and `routes.ts` answer them:
//! the gate, the body, the store's write with retry, the projections of the units that declare the document, and for the personality the
//! `control` event that tells cortex to read it again. Served on the full surface only (DSRV-RTE-038).
use crate::access::pass;
use crate::body::read_text;
use crate::events::{Json, Text, number_text};
use crate::guards::Target;
use crate::publish::{now_ms, publish};
use crate::reads::store_failure;
use crate::routes::{App, Fail, blocking, to_the_end};
use crate::storewrite::{boundary_text, from_boundary, write_with_retry};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use cohost_control::manifest::service_manifest;
use cohost_store::error::StoreError;
use cohost_store::json_api::{change_from_json, write_options_from_json};
use cohost_store::projection::{
    ProjectionUnit, expressions_units, personality_units, write_projections,
};
use cohost_store::store::{StoreChange, WriteOptions, WriteResult};
use std::sync::Arc;

const EXPRESSIONS: &str = "/avatar/expressions";
const PERSONALITY: &str = "/personality";

/// Whether a request is one of the three routes': a `GET` or `PUT` of the expressions path, or a `PUT` of the personality path. A
/// `GET` of the personality is a read route and answered before this one is asked (DSRV-RTE-001).
// @spec DSRV-RTE-001
pub fn is_settings_route(parts: &Parts, target: &Target) -> bool {
    match target.path.as_str() {
        EXPRESSIONS => parts.method == Method::GET || parts.method == Method::PUT,
        PERSONALITY => parts.method == Method::PUT,
        _ => false,
    }
}

/// The answer to a request `is_settings_route` accepted.
pub async fn handle_settings(
    app: &Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    match (target.path.as_str(), &parts.method) {
        (EXPRESSIONS, &Method::GET) => get_expressions(app).await,
        (EXPRESSIONS, _) => put_expressions(app, parts, body).await,
        _ => put_personality(app, parts, body).await,
    }
}

pub(crate) fn s(x: &str) -> Json {
    Json::Str(Text::from(x))
}

pub(crate) fn obj(members: Vec<(&str, Json)>) -> Json {
    Json::Obj(
        members
            .into_iter()
            .map(|(k, v)| (Text::from(k), v))
            .collect(),
    )
}

/// A JSON answer, `application/json` and never cached.
pub(crate) fn json_reply(status: StatusCode, body: &Json) -> Response {
    let mut r = Response::new(Body::from(body.stringify()));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// `{ok: false, issues: [{path: "", message}]}` as 400: the answer to a body that is not what the route reads.
pub(crate) fn body_issue(message: &str) -> Response {
    let issue = obj(vec![("path", s("")), ("message", s(message))]);
    json_reply(
        StatusCode::BAD_REQUEST,
        &obj(vec![
            ("ok", Json::Bool(false)),
            ("issues", Json::Arr(vec![issue])),
        ]),
    )
}

/// The answer to a write the store did not commit: 409 `{ok: false, etag}` with the current revision for a conflict, 400
/// `{ok: false, issues}` for the problems it found; `None` for a commit.
// @spec DSRV-RTE-033, DSRV-RTE-035
pub fn refused_write(result: &WriteResult) -> Option<Response> {
    match result {
        WriteResult::Committed { .. } => None,
        WriteResult::Conflict { revision } => Some(json_reply(
            StatusCode::CONFLICT,
            &obj(vec![
                ("ok", Json::Bool(false)),
                ("etag", s(&revision.to_string())),
            ]),
        )),
        WriteResult::Invalid { issues } => {
            let list = cohost_store::json_api::issues_json(issues);
            // The issues are a flat list of two texts each, far below the depth the JSON reader holds.
            let issues = from_boundary(&list).expect("a list of issues is shallow");
            Some(json_reply(
                StatusCode::BAD_REQUEST,
                &obj(vec![("ok", Json::Bool(false)), ("issues", issues)]),
            ))
        }
    }
}

/// `/^\d+$/.test(etag) ? Number(etag) : -1`: an etag is a revision when it is nothing but the ASCII digits (`007` is 7), and any other
/// text is none.
// @spec DSRV-RTE-033
pub fn expected_revision(etag: &str) -> f64 {
    if !etag.is_empty() && etag.bytes().all(|b| b.is_ascii_digit()) {
        etag.parse().unwrap_or(-1.0)
    } else {
        -1.0
    }
}

/// The value of `x-cohost-warning`: each UTF-16 code unit outside U+0020 to U+007E as `?`, cut to the first 500 units
/// (`warning.replace(/[^\x20-\x7e]/g, "?").slice(0, 500)`), so a header value can never hold a control character or a non-ASCII byte.
// @spec DSRV-RTE-036
pub fn warning_header(text: &str) -> String {
    text.encode_utf16()
        .take(500)
        .map(|u| match u {
            0x20..=0x7e => char::from(u as u8),
            _ => '?',
        })
        .collect()
}

/// The store failing a write as the route that catches it answers: `{ok: false, detail}` as 500.
pub(crate) fn write_failed(e: &StoreError) -> Response {
    json_reply(
        StatusCode::INTERNAL_SERVER_ERROR,
        &obj(vec![("ok", Json::Bool(false)), ("detail", s(&e.message))]),
    )
}

/// Writes the projections of `units` under the app's data directory on the blocking pool; the message of a failure.
async fn project(app: &App, units: Vec<ProjectionUnit>) -> Result<Option<String>, Fail> {
    let (store, data_dir) = (app.store.clone(), app.data_dir.clone());
    let done = blocking(move || {
        write_projections(
            &mut store.lock().unwrap_or_else(|e| e.into_inner()),
            &data_dir,
            Some(&units),
        )
    })
    .await?;
    Ok(done.err().map(|e| e.message))
}

/// `GET /avatar/expressions`: the stored document as written and the store's revision as the etag.
// @spec DSRV-RTE-028, DASH-SET-EXP-001
async fn get_expressions(app: &App) -> Result<Response, Fail> {
    let store = app.store.clone();
    let read = blocking(move || {
        let s = store.lock().unwrap_or_else(|e| e.into_inner());
        s.revision().and_then(|r| Ok((r, s.expressions_raw()?)))
    })
    .await?;
    let (revision, document) = read.map_err(|e| store_failure(&e))?;
    let expressions = match document {
        Some(d) => from_boundary(&d).map_err(|e| Fail::Error(e.to_string()))?,
        None => Json::Obj(vec![]),
    };
    Ok(json_reply(
        StatusCode::OK,
        &obj(vec![
            ("etag", s(&revision.to_string())),
            ("expressions", expressions),
        ]),
    ))
}

/// The store's one write of `{expressions}` against `etag`: the change and the options as the Node server's facade hands them over.
fn expressions_change(
    expressions: &Json,
    etag: &Text,
) -> Result<(StoreChange, WriteOptions), StoreError> {
    let expected = etag.as_str().map_or(-1.0, expected_revision);
    // A revision JSON cannot write (past the range of a double) is `null`, which equals no revision, as `JSON.stringify` writes it.
    let options = format!(
        r#"{{"expectedRevision":{}}}"#,
        number_text(expected).unwrap_or_else(|| "null".into())
    );
    let change = boundary_text(&obj(vec![("expressions", expressions.clone())]));
    Ok((
        change_from_json(&change)?,
        write_options_from_json(&options)?,
    ))
}

/// `PUT /avatar/expressions`: replaces the whole document, then rewrites the projections of the units that declare it.
// @spec DSRV-RTE-032, DSRV-RTE-033, DSRV-RTE-034, DSRV-RTE-043, DSRV-RTE-027, DASH-SET-EXP-002, DASH-SET-EXP-003, DASH-SET-EXP-004, DASH-SET-EXP-005, DSRV-RTE-042, STORE-PROJ-007
async fn put_expressions(app: &Arc<App>, parts: &Parts, body: Body) -> Result<Response, Fail> {
    if let Some(refusal) = pass(&app.gate, &crate::access::Asked::of(parts), false).await? {
        return Ok(refusal);
    }
    let raw = read_text(&parts.headers, body).await?;
    let Some(input) = Json::parse(&raw) else {
        return Ok(body_issue("the body is not JSON"));
    };
    let (Some(Json::Str(etag)), Some(expressions @ Json::Obj(_))) =
        (input.get("etag"), input.get("expressions"))
    else {
        return Ok(body_issue(
            "the body must be { etag: string, expressions: object }",
        ));
    };
    let (app, expressions, etag) = (app.clone(), expressions.clone(), etag.clone());
    // From here the work ends whether or not the client stays (DSRV-RTE-042).
    to_the_end(async move { save_expressions(&app, &expressions, &etag).await }).await
}

/// The save of `PUT /avatar/expressions` once its body is read: the write, the projections and the answer.
async fn save_expressions(app: &App, expressions: &Json, etag: &Text) -> Result<Response, Fail> {
    let written = match expressions_change(expressions, etag) {
        Ok((change, opts)) => write_with_retry(&app.store, &app.busy_wait, change, opts).await,
        Err(e) => Err(e),
    };
    let revision = match written {
        Err(e) => return Ok(write_failed(&e)),
        Ok(r) => match refused_write(&r) {
            Some(refusal) => return Ok(refusal),
            None => match r {
                WriteResult::Committed { revision } => revision,
                _ => unreachable!("a refused write returned above"),
            },
        },
    };
    // The document is saved: a projection that cannot be written is a warning, and a unit started later gets the map from the projection
    // its own start writes (STORE-PROJ-003).
    let mut warnings = Vec::new();
    if let Some(message) = project(app, expressions_units()).await? {
        let warning = format!(
            "the emotion map is saved, but its projections could not be rewritten: {message}; a unit started now reads the map its start projects"
        );
        tracing::warn!(err = %message, "{warning}");
        warnings.push(s(&warning));
    }
    let running = app.feed.running_units();
    let restart: Vec<Json> = service_manifest()
        .iter()
        .filter(|u| u.documents.contains(&"expressions") && running.iter().any(|r| r == u.id))
        .map(|u| s(u.id))
        .collect();
    Ok(json_reply(
        StatusCode::OK,
        &obj(vec![
            ("ok", Json::Bool(true)),
            ("etag", s(&revision.to_string())),
            ("restart", Json::Arr(restart)),
            ("warnings", Json::Arr(warnings)),
        ]),
    ))
}

/// `PUT /personality`: saves the body as the `personality` document, rewrites the projections of the units that declare it and tells
/// cortex to read it again.
// @spec DSRV-RTE-035, DSRV-RTE-036, DSRV-RTE-037, DASH-SRV-HTTP-006, DSRV-RTE-042, STORE-PROJ-006
async fn put_personality(app: &Arc<App>, parts: &Parts, body: Body) -> Result<Response, Fail> {
    if let Some(refusal) = pass(&app.gate, &crate::access::Asked::of(parts), false).await? {
        return Ok(refusal);
    }
    let text = read_text(&parts.headers, body).await?;
    let app = app.clone();
    // From here the work ends whether or not the client stays (DSRV-RTE-042).
    to_the_end(async move { save_personality(&app, &text).await }).await
}

/// The save of `PUT /personality` once its body is read: the write, the projections, the reload and the answer.
async fn save_personality(app: &App, text: &str) -> Result<Response, Fail> {
    let change = change_from_json(&boundary_text(&obj(vec![("personality", s(text))])))
        .map_err(|e| store_failure(&e))?;
    let written = write_with_retry(&app.store, &app.busy_wait, change, WriteOptions::default())
        .await
        .map_err(|e| store_failure(&e))?;
    if let Some(refusal) = refused_write(&written) {
        return Ok(refusal);
    }
    // The document is saved: a projection that cannot be written is a warning, and the units still reload what they hold.
    let mut warning = None;
    if let Some(message) = project(app, personality_units()).await? {
        let text = format!(
            "the personality is saved, but its projections could not be rewritten: {message}; units that start now read the previous text"
        );
        tracing::warn!(err = %message, "{text}");
        warning = Some(text);
    }
    publish(
        &*app.bus,
        "control",
        obj(vec![("cmd", s("reload_personality"))]),
        now_ms(),
    )
    .await
    .map_err(|e| Fail::Error(e.text()))?;
    let mut r = Response::new(Body::empty());
    *r.status_mut() = StatusCode::NO_CONTENT;
    if let Some(w) = warning {
        let value =
            HeaderValue::from_str(&warning_header(&w)).map_err(|e| Fail::Error(e.to_string()))?;
        r.headers_mut().insert("x-cohost-warning", value);
    }
    Ok(r)
}
