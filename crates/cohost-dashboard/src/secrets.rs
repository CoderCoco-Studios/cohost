//! `PUT /secrets/:path` and `PUT /secrets`, answered as the Node server's `secrets.ts` answers them (DSRV-RTE-065 to -073): the write-only
//! route over the settings store's encrypted credentials, on the full surface only. A value that arrives here is never printed: it is
//! held in types that do not derive `Debug`, and every text built from a failure goes through `scrub` before it reaches an answer or a log.
use crate::access::pass;
use crate::body::{read_text, too_large};
use crate::events::{Json, Text};
use crate::guards::Target;
use crate::js::{decode_uri_component, is_space};
use crate::reads::store_failure;
use crate::routes::{App, Fail, blocking, to_the_end};
use crate::settings::{json_reply, obj, s};
use crate::storewrite::{boundary_text, write_with_retry};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use cohost_config::secrets::{secret_path_matches, secret_path_of};
use cohost_control::manifest::service_manifest;
use cohost_store::error::StoreError;
use cohost_store::json_api::change_from_json;
use cohost_store::store::{WriteOptions, WriteResult};
use std::collections::HashSet;
use std::sync::Mutex;
use tokio::sync::oneshot;

const PREFIX: &str = "/secrets/";

/// The two credentials a Bedrock client needs together; exactly one set makes the services that build it refuse to start.
const BEDROCK_PAIR: [&str; 2] = ["llm.bedrock.access_key_id", "llm.bedrock.secret_access_key"];

/// Whether a request is one the secret routes answer: a `PUT` of `/secrets` or of a path under `/secrets/`. Any other method falls
/// through to the 404 of DASH-SRV-HTTP-003 (DSRV-RTE-073).
// @spec DSRV-RTE-073
pub fn is_secrets_route(parts: &Parts, target: &Target) -> bool {
    parts.method == Method::PUT && (target.path == "/secrets" || target.path.starts_with(PREFIX))
}

fn unknown(paths: Option<Vec<Text>>) -> Response {
    let mut members = vec![("ok", Json::Bool(false)), ("detail", s("unknown secret"))];
    if let Some(paths) = paths {
        members.push((
            "paths",
            Json::Arr(paths.into_iter().map(Json::Str).collect()),
        ));
    }
    json_reply(StatusCode::NOT_FOUND, &obj(members))
}

fn bad(detail: Text, paths: Option<Vec<Text>>, status: StatusCode) -> Response {
    let mut members = vec![("ok", Json::Bool(false)), ("detail", Json::Str(detail))];
    if let Some(paths) = paths {
        members.push((
            "paths",
            Json::Arr(paths.into_iter().map(Json::Str).collect()),
        ));
    }
    json_reply(status, &obj(members))
}

/// The 413 of a body over the cap: `{"ok":false,"detail":"body too large"}` as JSON, never cached, with `connection: close` and the
/// bounded discard of the listener (DSRV-RTE-065, DSRV-HTTP-008).
// @spec DSRV-RTE-065
fn over_the_cap() -> Response {
    let mut r = too_large();
    *r.body_mut() = Body::from(r#"{"ok":false,"detail":"body too large"}"#);
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// Replaces every occurrence of each submitted value in `text` with `[redacted]`, one value after the other in request order, as a
/// last line of defence for text bound for an answer or a log (DSRV-RTE-069). An empty value replaces nothing.
// @spec DSRV-RTE-069
pub fn scrub(text: &str, values: &[String]) -> String {
    values.iter().fold(text.to_string(), |t, v| {
        if v.is_empty() {
            t
        } else {
            t.replace(v.as_str(), "[redacted]")
        }
    })
}

/// A value after the checks: `None` clears the secret, `Some` sets it, trimmed. It holds a secret and so has no `Debug`
/// (DSRV-RTE-071).
type Checked = Option<Text>;

fn units_of(text: &Text) -> Vec<u16> {
    match text {
        Text::Utf8(s) => s.encode_utf16().collect(),
        Text::Wide(u) => u.clone(),
    }
}

/// A value that is `null`, or a string that is not empty after `String.prototype.trim` and holds no C0 or DEL character after it;
/// otherwise why not. The checks run over UTF-16 code units, so a lone surrogate is a character like any other.
// @spec DASH-SET-SECRET-006
fn check_value(v: &Json) -> Result<Checked, &'static str> {
    match v {
        Json::Null => Ok(None),
        Json::Str(t) => {
            let units = units_of(t);
            let space = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(is_space);
            let from = units.iter().position(|u| !space(u));
            let Some(from) = from else {
                return Err("value is empty after trimming; to remove a secret, send null");
            };
            let to = units.iter().rposition(|u| !space(u)).unwrap_or(from) + 1;
            let trimmed = &units[from..to];
            if trimmed.iter().any(|u| *u < 0x20 || *u == 0x7f) {
                return Err("value must be a single line of printable characters");
            }
            Ok(Some(Text::from_units(trimmed.to_vec())))
        }
        _ => Err("value must be a string, or null to clear the secret"),
    }
}

/// The server a `tools.servers.<name>.token` path names, as `/^tools\.servers\.(.+)\.token$/` captures it: `.` does not match a line
/// terminator.
fn server_of(path: &str) -> Option<&str> {
    let name = path
        .strip_prefix("tools.servers.")?
        .strip_suffix(".token")?;
    (!name.is_empty() && !name.contains(['\n', '\r', '\u{2028}', '\u{2029}'])).then_some(name)
}

/// The `tools.servers` names of the stored `tools` section, read fresh, on the blocking pool.
async fn saved_servers(app: &App) -> Result<HashSet<String>, Fail> {
    let store = app.store.clone();
    let tree = blocking(move || {
        store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settings_tree()
    })
    .await?
    .map_err(|e| store_failure(&e))?;
    Ok(tree
        .get("tools")
        .and_then(|t| t.get("servers"))
        .and_then(|s| s.as_object())
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default())
}

/// True for a set (a value that is not `null`, whatever its type) of a token whose server the saved section does not hold. The saved
/// section is read once for a request, when its first token needs it.
async fn ghosts(
    app: &App,
    held: &mut Option<HashSet<String>>,
    entries: &[(&Text, &Json)],
) -> Result<Vec<Text>, Fail> {
    let mut out = Vec::new();
    for (path, value) in entries {
        if matches!(value, Json::Null) {
            continue;
        }
        let Some(name) = path.as_str().and_then(server_of) else {
            continue;
        };
        if held.is_none() {
            *held = Some(saved_servers(app).await?);
        }
        if !held.as_ref().is_some_and(|h| h.contains(name)) {
            out.push((*path).clone());
        }
    }
    Ok(out)
}

/// The change a request asks for, its paths in request order. No `Debug`: it holds the values.
// @spec DSRV-RTE-071
struct Changes {
    entries: Vec<(String, Checked)>,
}

impl Changes {
    /// The trimmed values to scrub, in request order.
    fn values(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|(_, v)| v.as_ref().and_then(|t| t.as_str()))
            .map(String::from)
            .collect()
    }

    /// The text the store's change is read from: `{"secrets": {<path>: <value or null>}}`, the values handed over as DSRV-RTE-027 states.
    fn change_text(&self) -> String {
        let members = self
            .entries
            .iter()
            .map(|(p, v)| {
                (
                    Text::from(p.as_str()),
                    v.clone().map_or(Json::Null, Json::Str),
                )
            })
            .collect();
        boundary_text(&obj(vec![("secrets", Json::Obj(members))]))
    }
}

/// The body of a secret write read as an object, or `None` for text that is not JSON, is nested past the reader's depth or is not an
/// object (DSRV-RTE-072).
// @spec DSRV-RTE-072
fn parse_object(raw: &str) -> Option<Json> {
    Json::parse(raw).filter(|j| matches!(j, Json::Obj(_)))
}

/// What a request's own checks come to: the answer that refuses it, or what to write.
enum Checks {
    Refused(Response),
    Write(Changes),
}

fn refused(r: Response) -> Result<Checks, Fail> {
    Ok(Checks::Refused(r))
}

/// The checks of the multi form, in the order of `secrets.ts`: the shape of `values`, the unknown paths, the servers a token names, and
/// the first value refused.
// @spec DASH-SET-SECRET-011, DASH-SET-SECRET-015
async fn check_multi(app: &App, raw: &str) -> Result<Checks, Fail> {
    let shape = || {
        bad(
            Text::from(
                "the body must be { values: { <secret path>: <string | null>, ... } } with at least one path",
            ),
            None,
            StatusCode::BAD_REQUEST,
        )
    };
    let parsed = parse_object(raw);
    let Some(Json::Obj(values)) = parsed.as_ref().and_then(|p| p.get("values")) else {
        return refused(shape());
    };
    if values.is_empty() {
        return refused(shape());
    }
    let unknown_paths: Vec<Text> = values
        .iter()
        .filter(|(p, _)| p.as_str().and_then(secret_path_of).is_none())
        .map(|(p, _)| p.clone())
        .collect();
    if !unknown_paths.is_empty() {
        return refused(unknown(Some(unknown_paths)));
    }
    let entries: Vec<(&Text, &Json)> = values.iter().map(|(p, v)| (p, v)).collect();
    let mut held = None;
    let missing = ghosts(app, &mut held, &entries).await?;
    if !missing.is_empty() {
        return refused(unknown(Some(missing)));
    }
    let mut changes = Vec::new();
    for (path, value) in &entries {
        match check_value(value) {
            Ok(v) => changes.push((path.as_str().unwrap_or_default().to_string(), v)),
            Err(why) => {
                let mut detail = units_of(path);
                detail.extend(format!(": {why}").encode_utf16());
                return refused(bad(
                    Text::from_units(detail),
                    Some(vec![(*path).clone()]),
                    StatusCode::BAD_REQUEST,
                ));
            }
        }
    }
    Ok(Checks::Write(Changes { entries: changes }))
}

/// The checks of the single form: the path, the `value` member, the server a token names, and the value (DASH-SET-SECRET-005, -006,
/// -013, -014).
// @spec DASH-SET-SECRET-005, DASH-SET-SECRET-006, DASH-SET-SECRET-013, DASH-SET-SECRET-014
async fn check_single(app: &App, name: &str, raw: &str) -> Result<Checks, Fail> {
    let Some(path) = decode_uri_component(name) else {
        return refused(unknown(None));
    };
    if secret_path_of(&path).is_none() {
        return refused(unknown(None));
    }
    let parsed = parse_object(raw);
    let Some(value) = parsed.as_ref().and_then(|p| p.get("value")) else {
        return refused(bad(
            Text::from("the body must be { value: <string | null> }"),
            None,
            StatusCode::BAD_REQUEST,
        ));
    };
    let path_text = Text::from(path.as_str());
    let mut held = None;
    if !ghosts(app, &mut held, &[(&path_text, value)])
        .await?
        .is_empty()
    {
        return refused(unknown(None));
    }
    match check_value(value) {
        Ok(v) => Ok(Checks::Write(Changes {
            entries: vec![(path, v)],
        })),
        Err(why) => refused(bad(Text::from(why), None, StatusCode::BAD_REQUEST)),
    }
}

/// The answer to a secret write that did not go through, with the text of a failure scrubbed of the submitted values (DSRV-RTE-068,
/// DSRV-RTE-069); `None` for a write that committed. A store error is logged as `secret write failed` with its scrubbed text.
// @spec DSRV-RTE-068, DSRV-RTE-069, DASH-SET-SECRET-007, DASH-SET-SECRET-008
pub fn refusal(
    multi: bool,
    values: &[String],
    result: Result<WriteResult, StoreError>,
) -> Option<Response> {
    let failed = |detail: String| {
        Some(json_reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            &obj(vec![("ok", Json::Bool(false)), ("detail", s(&detail))]),
        ))
    };
    match result {
        Err(e) => {
            let detail = scrub(&e.message, values);
            tracing::error!(detail = %detail, "secret write failed");
            failed(detail)
        }
        Ok(WriteResult::Committed { .. }) => None,
        Ok(WriteResult::Conflict { .. }) => failed("the write failed".into()),
        Ok(WriteResult::Invalid { issues }) => {
            // A server the tools section no longer holds (the store checks it inside its transaction) is an unknown secret; any other
            // refusal names the path, never a value.
            let missing: Vec<Text> = issues
                .iter()
                .filter(|i| i.message.contains("holds no server"))
                .map(|i| Text::from(i.path.as_str()))
                .collect();
            if !missing.is_empty() {
                return Some(unknown(multi.then_some(missing)));
            }
            let joined = issues
                .iter()
                .map(|i| format!("{}: {}", i.path, i.message))
                .collect::<Vec<_>>()
                .join("; ");
            let joined = if joined.is_empty() {
                "the write failed".to_string()
            } else {
                joined
            };
            failed(scrub(&joined, values))
        }
    }
}

// ------------------------------------------------------------------------------------------------------------ the queue

/// The tail of the write queue: the receiver of the last write's place, which the next write takes and waits on (DSRV-RTE-066).
static TAIL: Mutex<Option<oneshot::Receiver<()>>> = Mutex::new(None);

/// A write's place in the queue.
struct Place {
    before: Option<oneshot::Receiver<()>>,
    done: oneshot::Sender<()>,
}

/// Takes the next place: a synchronous step, so the order of the places is the order the bodies were read. The place is let go of when
/// the `Place`'s sender is dropped, however the write ended, a panic or an abort included.
fn take_place() -> Place {
    let (done, next) = oneshot::channel();
    let before = TAIL.lock().unwrap_or_else(|e| e.into_inner()).replace(next);
    Place { before, done }
}

impl Place {
    /// Waits for the write before this one to end; the returned sender is dropped when this one does.
    async fn turn(self) -> oneshot::Sender<()> {
        if let Some(before) = self.before {
            // Closed (the sender dropped) is the signal.
            let _ = before.await;
        }
        self.done
    }
}

// ------------------------------------------------------------------------------------------------------------ the route

/// The answer to a request `is_secrets_route` accepted: the gate, the body (a JSON 413, UTF-8), the request's own checks, and then the
/// write on a task of its own that the client leaving does not end.
// @spec DASH-SET-SECRET-001, DASH-SET-SECRET-002, DASH-SET-SECRET-003, DASH-SET-SECRET-010, DSRV-RTE-042, DSRV-RTE-065, DSRV-RTE-066
pub async fn handle_secrets(
    app: &std::sync::Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    if let Some(refusal) = pass(&app.gate, &parts.method, &parts.headers, true).await? {
        return Ok(refusal);
    }
    let raw = match read_text(&parts.headers, body).await {
        Err(Fail::TooLarge) => return Ok(over_the_cap()),
        other => other?,
    };
    let multi = target.path == "/secrets";
    let checks = if multi {
        check_multi(app, &raw).await?
    } else {
        check_single(app, &target.path[PREFIX.len()..], &raw).await?
    };
    let changes = match checks {
        Checks::Refused(response) => return Ok(response),
        Checks::Write(changes) => changes,
    };
    drop(raw);
    // The place in the queue is taken here, before the work is spawned and with no wait between, so it is the place of this body.
    let place = take_place();
    let app = app.clone();
    to_the_end(async move {
        let _turn = place.turn().await;
        Ok(write(&app, multi, changes).await)
    })
    .await
}

/// The write of a request that has its turn: the Bedrock pair check, then the store's one write with retry, then the answer.
// @spec DASH-SET-SECRET-012, DASH-SET-SECRET-013, DSRV-RTE-067, DSRV-RTE-070
async fn write(app: &App, multi: bool, changes: Changes) -> Response {
    let values = changes.values();
    let thrown = |e: StoreError| refusal(multi, &values, Err(e)).expect("an error is refused");
    if changes
        .entries
        .iter()
        .any(|(p, _)| BEDROCK_PAIR.contains(&p.as_str()))
    {
        let store = app.store.clone();
        let held = blocking(move || {
            store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .secret_paths()
        })
        .await;
        let mut set: HashSet<String> = match held {
            Ok(Ok(paths)) => paths.into_iter().collect(),
            Ok(Err(e)) => return thrown(e),
            Err(Fail::Error(m)) => return thrown(StoreError::new("internal", m)),
            Err(_) => return thrown(StoreError::new("internal", "the read failed")),
        };
        for (p, v) in &changes.entries {
            if v.is_none() {
                set.remove(p);
            } else {
                set.insert(p.clone());
            }
        }
        if set.contains(BEDROCK_PAIR[0]) != set.contains(BEDROCK_PAIR[1]) {
            return bad(
                Text::from(format!(
                    "{} and {} must be set or cleared together: with only one of them set the services that build the model client refuse to start",
                    BEDROCK_PAIR[0], BEDROCK_PAIR[1]
                )),
                Some(BEDROCK_PAIR.iter().map(|p| Text::from(*p)).collect()),
                StatusCode::BAD_REQUEST,
            );
        }
    }
    let written = match change_from_json(&changes.change_text()) {
        Ok(change) => write_with_retry(&app.store, change, WriteOptions::default()).await,
        Err(e) => Err(e),
    };
    if let Some(answer) = refusal(multi, &values, written) {
        return answer;
    }
    app.host.saved();
    let paths: Vec<&str> = changes.entries.iter().map(|(p, _)| p.as_str()).collect();
    let running = app.feed.running_units();
    let restart: Vec<Json> = service_manifest()
        .iter()
        .filter(|u| running.iter().any(|r| r == u.id))
        .filter(|u| {
            u.secrets
                .iter()
                .any(|declared| paths.iter().any(|p| secret_path_matches(p, declared)))
        })
        .map(|u| s(u.id))
        .collect();
    let set = if multi {
        Json::Obj(
            changes
                .entries
                .iter()
                .map(|(p, v)| (Text::from(p.as_str()), Json::Bool(v.is_some())))
                .collect(),
        )
    } else {
        Json::Bool(changes.entries[0].1.is_some())
    };
    json_reply(
        StatusCode::OK,
        &obj(vec![
            ("ok", Json::Bool(true)),
            ("set", set),
            ("restart", Json::Arr(restart)),
        ]),
    )
}
