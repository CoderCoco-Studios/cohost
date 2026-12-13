//! `PUT /secrets/:path` and `PUT /secrets`, answered as the Node server's `secrets.ts` answers them (DSRV-RTE-065 to -073): the write-only
//! route over the settings store's encrypted credentials, on the full surface only. A value that arrives here is never printed: from the
//! moment the body is parsed into its entries it is held in a `Secret`, whose `Debug` prints a placeholder, and the parsed body is dropped
//! before anything is awaited; every text built from a failure goes through `scrub` before it reaches an answer or a log.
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
use futures_util::FutureExt;
use std::collections::HashSet;
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::Mutex;
use tokio::sync::oneshot;

const PREFIX: &str = "/secrets/";

/// Steps of a secret write at which a test can hold the request or make it fail; every method does nothing by default.
pub trait SecretHooks: Send + Sync {
    /// Called on the blocking pool just before the stored `tools` section is read for the check of a token's server.
    fn before_store_read(&self) {}
    /// Called when a write has its turn, before any of its work.
    fn in_turn(&self) {}
    /// Called right after a request took its place in the queue, before any await: the calls come in the order of the places.
    fn place_taken(&self) {}
    /// Called when a request that passed its own checks starts waiting for the places before it to end.
    fn awaiting_turn(&self) {}
}

struct NoHooks;

impl SecretHooks for NoHooks {}

/// The hooks that do nothing.
pub fn no_hooks() -> std::sync::Arc<dyn SecretHooks> {
    std::sync::Arc::new(NoHooks)
}

/// The two credentials a Bedrock client needs together; exactly one set makes the services that build it refuse to start.
const BEDROCK_PAIR: [&str; 2] = ["llm.bedrock.access_key_id", "llm.bedrock.secret_access_key"];

/// Whether a request is one the secret routes answer: a `PUT` of `/secrets` or of a path under `/secrets/`. Any other method falls
/// through to the 404 of DASH-SRV-HTTP-003 (DSRV-RTE-073).
// @spec DSRV-RTE-073
pub fn is_secrets_route(parts: &Parts, target: &Target) -> bool {
    parts.method == Method::PUT && (target.path == "/secrets" || target.path.starts_with(PREFIX))
}

const UNKNOWN_SECRET: &str = "unknown secret";

/// A refusal as `{"ok":false,"detail":<detail>[,"paths":[...]]}` with the status, as JSON.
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

/// A value a secret route received, held from the moment the body is parsed into its entries until it is handed to the store's change.
/// Its `Debug` prints a placeholder and it has no `Display`, so no log call, error text or panic that formats it can print the value
/// (DSRV-RTE-071).
#[derive(Clone)]
pub struct Secret(Text);

impl Secret {
    pub fn new(text: Text) -> Secret {
        Secret(text)
    }

    fn text(&self) -> &Text {
        &self.0
    }

    fn units(&self) -> Vec<u16> {
        units_of(&self.0)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(PLACEHOLDER)
    }
}

/// What `Debug` prints for a `Secret`.
pub const PLACEHOLDER: &str = "[secret]";

/// Replaces every occurrence of each submitted value in `text` with `[redacted]`, one value after the other in request order, as a
/// last line of defence for text bound for an answer or a log (DSRV-RTE-069). The match is over UTF-16 code units, as `replaceAll` over
/// a JavaScript string is, so a value that holds a lone surrogate is replaced like any other. An empty value replaces nothing.
// @spec DSRV-RTE-069
pub fn scrub(text: &Text, values: &[Secret]) -> Text {
    let redacted: Vec<u16> = "[redacted]".encode_utf16().collect();
    let mut units = units_of(text);
    for value in values {
        let needle = value.units();
        if needle.is_empty() {
            continue;
        }
        let mut out = Vec::with_capacity(units.len());
        let mut i = 0;
        while i < units.len() {
            if units[i..].starts_with(&needle) {
                out.extend_from_slice(&redacted);
                i += needle.len();
            } else {
                out.push(units[i]);
                i += 1;
            }
        }
        units = out;
    }
    Text::from_units(units)
}

/// The text for a log field: a lone surrogate, which a Rust string cannot hold, becomes U+FFFD.
fn for_log(text: &Text) -> String {
    match text {
        Text::Utf8(s) => s.clone(),
        Text::Wide(u) => String::from_utf16_lossy(u),
    }
}

/// A member of the parsed body, taken out of it: the rest of the body is dropped with the parsed value.
fn take_member(body: Json, key: &str) -> Option<Json> {
    match body {
        Json::Obj(members) => members.into_iter().find(|(k, _)| k.is(key)).map(|(_, v)| v),
        _ => None,
    }
}

/// A submitted value as the checks see it, made as soon as the parsed body is taken apart: `null`, a string (a `Secret`), or any other
/// value, whose content is dropped, as no check or answer uses it.
#[derive(Debug)]
enum Entry {
    Clear,
    Set(Secret),
    Other,
}

fn entry_of(v: Json) -> Entry {
    match v {
        Json::Null => Entry::Clear,
        Json::Str(t) => Entry::Set(Secret(t)),
        _ => Entry::Other,
    }
}

/// A value after the checks: `None` clears the secret, `Some` sets it, trimmed.
type Checked = Option<Secret>;

fn units_of(text: &Text) -> Vec<u16> {
    match text {
        Text::Utf8(s) => s.encode_utf16().collect(),
        Text::Wide(u) => u.clone(),
    }
}

/// A value that is `null`, or a string that is not empty after `String.prototype.trim` and holds no C0 or DEL character after it;
/// otherwise why not. The checks run over UTF-16 code units, so a lone surrogate is a character like any other.
// @spec DASH-SET-SECRET-006
fn check_value(v: &Entry) -> Result<Checked, &'static str> {
    match v {
        Entry::Clear => Ok(None),
        Entry::Set(t) => {
            let units = t.units();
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
            Ok(Some(Secret(Text::from_units(trimmed.to_vec()))))
        }
        Entry::Other => Err("value must be a string, or null to clear the secret"),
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
    let hooks = app.secret_hooks.clone();
    let tree = blocking(move || {
        hooks.before_store_read();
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

/// The paths of the sets (`(path, true)`: a value that is not `null`, whatever its type) of a token whose server the saved section does
/// not hold. The saved section is read once for a request, when its first token needs it.
async fn ghosts(
    app: &App,
    held: &mut Option<HashSet<String>>,
    entries: &[(&Text, bool)],
) -> Result<Vec<Text>, Fail> {
    let mut out = Vec::new();
    for (path, is_set) in entries {
        if !is_set {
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

/// The change a request asks for, its paths in request order. Its values are `Secret`s, so its `Debug` prints placeholders
/// (DSRV-RTE-071).
// @spec DSRV-RTE-071
#[derive(Debug)]
struct Changes {
    entries: Vec<(String, Checked)>,
}

impl Changes {
    /// The trimmed values to scrub, in request order.
    fn secrets(&self) -> Vec<Secret> {
        self.entries.iter().filter_map(|(_, v)| v.clone()).collect()
    }

    /// The text the store's change is read from: `{"secrets": {<path>: <value or null>}}`, the values handed over as DSRV-RTE-027 states.
    fn change_text(&self) -> String {
        let members = self
            .entries
            .iter()
            .map(|(p, v)| {
                (
                    Text::from(p.as_str()),
                    v.as_ref()
                        .map_or(Json::Null, |v| Json::Str(v.text().clone())),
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
/// the first value refused. The body is parsed into its entries at once and the parsed value is dropped with the text, before the
/// first await.
// @spec DASH-SET-SECRET-011, DASH-SET-SECRET-015
async fn check_multi(app: &App, raw: String) -> Result<Checks, Fail> {
    let shape = || {
        bad(
            Text::from(
                "the body must be { values: { <secret path>: <string | null>, ... } } with at least one path",
            ),
            None,
            StatusCode::BAD_REQUEST,
        )
    };
    let parsed = parse_object(&raw);
    drop(raw);
    let Some(Json::Obj(members)) = parsed.and_then(|p| take_member(p, "values")) else {
        return refused(shape());
    };
    let entries: Vec<(Text, Entry)> = members.into_iter().map(|(p, v)| (p, entry_of(v))).collect();
    if entries.is_empty() {
        return refused(shape());
    }
    let unknown_paths: Vec<Text> = entries
        .iter()
        .filter(|(p, _)| p.as_str().and_then(secret_path_of).is_none())
        .map(|(p, _)| p.clone())
        .collect();
    if !unknown_paths.is_empty() {
        return refused(bad(
            UNKNOWN_SECRET.into(),
            Some(unknown_paths),
            StatusCode::NOT_FOUND,
        ));
    }
    let sets: Vec<(&Text, bool)> = entries
        .iter()
        .map(|(p, v)| (p, !matches!(v, Entry::Clear)))
        .collect();
    let mut held = None;
    let missing = ghosts(app, &mut held, &sets).await?;
    if !missing.is_empty() {
        return refused(bad(
            UNKNOWN_SECRET.into(),
            Some(missing),
            StatusCode::NOT_FOUND,
        ));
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
                    Some(vec![path.clone()]),
                    StatusCode::BAD_REQUEST,
                ));
            }
        }
    }
    Ok(Checks::Write(Changes { entries: changes }))
}

/// The checks of the single form: the path, the `value` member, the server a token names, and the value (DASH-SET-SECRET-005, -006,
/// -013, -014). As in the multi form, the parsed body is dropped before the first await.
// @spec DASH-SET-SECRET-005, DASH-SET-SECRET-006, DASH-SET-SECRET-013, DASH-SET-SECRET-014
async fn check_single(app: &App, name: &str, raw: String) -> Result<Checks, Fail> {
    let unknown = || refused(bad(UNKNOWN_SECRET.into(), None, StatusCode::NOT_FOUND));
    let Some(path) = decode_uri_component(name) else {
        return unknown();
    };
    if secret_path_of(&path).is_none() {
        return unknown();
    }
    let parsed = parse_object(&raw);
    drop(raw);
    let Some(value) = parsed.and_then(|p| take_member(p, "value")).map(entry_of) else {
        return refused(bad(
            Text::from("the body must be { value: <string | null> }"),
            None,
            StatusCode::BAD_REQUEST,
        ));
    };
    let path_text = Text::from(path.as_str());
    let mut held = None;
    let sets = [(&path_text, !matches!(value, Entry::Clear))];
    if !ghosts(app, &mut held, &sets).await?.is_empty() {
        return unknown();
    }
    match check_value(&value) {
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
    values: &[Secret],
    result: Result<WriteResult, StoreError>,
) -> Option<Response> {
    let failed = |detail: Text| Some(bad(detail, None, StatusCode::INTERNAL_SERVER_ERROR));
    match result {
        Err(e) => {
            let detail = scrub(&Text::from(e.message), values);
            tracing::error!(detail = %for_log(&detail), "secret write failed");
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
                return Some(bad(
                    UNKNOWN_SECRET.into(),
                    multi.then_some(missing),
                    StatusCode::NOT_FOUND,
                ));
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
            failed(scrub(&Text::from(joined), values))
        }
    }
}

// ------------------------------------------------------------------------------------------------------------ the queue

/// What a place sends the place behind it when it ends: nothing when it ended after its turn, and the place that was ahead of it when it
/// was given up without one.
struct Handoff(Option<Ahead>);

/// The end of the line of places ahead of a request: it closes when the place it belongs to ends after its turn, and delivers the place
/// that was ahead of it when it was given up without one.
struct Ahead(oneshot::Receiver<Handoff>);

type Tail = Mutex<Option<Ahead>>;

/// The tail of the write queue: the end of the last place, which the next place takes and waits on (DSRV-RTE-066).
static TAIL: Tail = Mutex::new(None);

/// A request's place in the queue.
struct Place {
    before: Option<Ahead>,
    done: Option<oneshot::Sender<Handoff>>,
}

/// Takes the next place: a synchronous step, so the order of the places is the order the bodies were read.
fn take_place() -> Place {
    place_after(&TAIL)
}

fn place_after(tail: &Tail) -> Place {
    let (done, next) = oneshot::channel();
    let before = tail
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(Ahead(next));
    Place {
        before,
        done: Some(done),
    }
}

/// A write that has its turn; the place behind it is released when this is dropped, however the write ended.
struct Turn(#[allow(dead_code)] oneshot::Sender<Handoff>);

impl Place {
    /// Waits for every place before this one to end and then returns the turn.
    async fn turn(mut self) -> Turn {
        // The place stays in `before` while it is waited on, so a wait that is cancelled still hands it to the place behind.
        while let Some(Ahead(end)) = self.before.as_mut() {
            // Closed (the sender dropped) means that place ended after its turn; a place given up without one hands over the place that
            // was ahead of it, which is waited on in its stead.
            let ended = end.await;
            self.before = ended.ok().and_then(|Handoff(next)| next);
        }
        Turn(self.done.take().expect("a place is taken once"))
    }
}

impl Drop for Place {
    /// A place given up without its turn (the request was refused, failed or panicked) hands the place behind it the place that was ahead
    /// of this one: the next write still waits for the writes ahead of this one and for no longer than they take, with no task and no
    /// runtime needed to pass it on.
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(Handoff(self.before.take()));
        }
    }
}

// ------------------------------------------------------------------------------------------------------------ the route

/// The answer to a request `is_secrets_route` accepted: the gate, the body (a JSON 413, UTF-8), and then, on a task of its own that the
/// client leaving does not end, the request's own checks, its turn in the queue and the write. The place in the queue is taken the moment
/// the body has been read, with no await between, so the writes run in the order the bodies were read however long a request's own
/// checks take; a request the checks refuse gives its place up at once (DSRV-RTE-066).
// @spec DASH-SET-SECRET-001, DASH-SET-SECRET-002, DASH-SET-SECRET-003, DASH-SET-SECRET-010, DSRV-RTE-042, DSRV-RTE-065, DSRV-RTE-066
pub async fn handle_secrets(
    app: &std::sync::Arc<App>,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Result<Response, Fail> {
    if let Some(refusal) = pass(&app.gate, &crate::access::Asked::of(parts), true).await? {
        return Ok(refusal);
    }
    let raw = match read_text(&parts.headers, body).await {
        Err(Fail::TooLarge) => return Ok(over_the_cap()),
        other => other?,
    };
    let place = take_place();
    app.secret_hooks.place_taken();
    let name = target.path.strip_prefix(PREFIX).map(String::from);
    let app = app.clone();
    to_the_end(async move {
        let checks = match &name {
            None => check_multi(&app, raw).await,
            Some(name) => check_single(&app, name, raw).await,
        };
        let changes = match checks? {
            Checks::Refused(response) => return Ok(response),
            Checks::Write(changes) => changes,
        };
        app.secret_hooks.awaiting_turn();
        let _turn = place.turn().await;
        let multi = name.is_none();
        // A panic of the write is caught here: its message is scrubbed of the submitted values before it is logged or answered, and the
        // turn, dropped on the way out, releases the next write.
        match AssertUnwindSafe(write(&app, multi, &changes))
            .catch_unwind()
            .await
        {
            Ok(answer) => Ok(answer),
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("the write panicked");
                let detail = scrub(&Text::from(message), &changes.secrets());
                Err(Fail::Error(for_log(&detail)))
            }
        }
    })
    .await
}

/// The write of a request that has its turn: the Bedrock pair check, then the store's one write with retry, then the answer.
// @spec DASH-SET-SECRET-012, DASH-SET-SECRET-013, DSRV-RTE-067, DSRV-RTE-070
async fn write(app: &App, multi: bool, changes: &Changes) -> Response {
    app.secret_hooks.in_turn();
    let values = changes.secrets();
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
        Ok(change) => {
            write_with_retry(&app.store, &app.busy_wait, change, WriteOptions::default()).await
        }
        Err(e) => Err(e),
    };
    if let Some(answer) = refusal(multi, &values, written) {
        return answer;
    }
    app.host.saved().await;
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

#[cfg(test)]
mod tests {
    use super::*;

    // @spec DSRV-RTE-071
    #[test]
    fn the_entries_the_checked_values_and_the_changes_print_the_placeholder_and_not_the_value() {
        let value = "test-value-1";
        let entry = Entry::Set(Secret(Text::from(format!("  {value}  "))));
        let checked = check_value(&entry);
        assert!(
            matches!(&checked, Ok(Some(s)) if s.units() == value.encode_utf16().collect::<Vec<_>>())
        );
        let changes = Changes {
            entries: vec![
                ("llm.openai.api_key".into(), checked.clone().unwrap()),
                ("llm.claude.api_key".into(), None),
            ],
        };
        for printed in [
            format!("{entry:?}"),
            format!("{checked:?}"),
            format!("{changes:?}"),
            format!("{changes:#?}"),
            format!("{:?}", changes.secrets()),
        ] {
            assert!(printed.contains(PLACEHOLDER), "{printed}");
            assert!(!printed.contains(value), "{printed}");
        }
    }

    // @spec DSRV-RTE-066, DSRV-RTE-074
    #[tokio::test]
    async fn a_place_given_up_without_its_turn_keeps_the_next_behind_every_place_ahead_of_it() {
        let tail = Tail::new(None);
        let (first, refused, also_refused, last) = (
            place_after(&tail),
            place_after(&tail),
            place_after(&tail),
            place_after(&tail),
        );
        let held = first.turn().await;
        // Given up on a thread with no runtime, as a place is when the runtime of its request has gone, and in the order that hands one
        // given-up place to another.
        std::thread::spawn(move || {
            drop(also_refused);
            drop(refused);
        })
        .join()
        .unwrap();
        let mut behind = Box::pin(last.turn());
        assert!(
            (&mut behind).now_or_never().is_none(),
            "the last waits for the first, not for the places given up"
        );
        drop(held);
        let turn = tokio::time::timeout(std::time::Duration::from_secs(30), behind).await;
        assert!(turn.is_ok(), "the last has its turn once the first ended");
    }
}
