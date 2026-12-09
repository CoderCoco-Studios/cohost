//! The `/viewers` routes (dashboard viewers leaf, DASH-VIEWERS-001 to -009, -018, -019, -024 to -027) and the client that waits for memory's
//! reply (DSRV-RTE-007 to -011). Answered as the Node server's `viewers.ts` answers: the gate first, for any method and path under
//! `/viewers`, then the body of a POST and its `reason`, then the path, then the request to memory.
use crate::body::read_text;
use crate::bus::BusPort;
use crate::events::{Event, Json, Text};
use crate::feed::Hook;
use crate::guards::Target;
use crate::js::{decode_uri_component, trim};
use crate::publish::{PublishError, publish};
use crate::routes::{App, Fail};
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use cohost_store::token::BearerResult;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout_at};

/// How long a `/viewers` route waits for memory's `memory.viewers.reply` (DSRV-RTE-008).
pub const REPLY_TIMEOUT: Duration = Duration::from_millis(3000);

/// A `memory.viewers.reply`.
#[derive(Debug)]
pub struct Reply {
    pub ok: bool,
    pub error: Option<Text>,
    pub detail: Option<Text>,
    /// The operation's result; `None` when the reply holds none or holds `null`, which `reply.data ?? {}` treats alike.
    pub data: Option<Json>,
}

impl Reply {
    fn of(ev: &Event) -> (Option<String>, Reply) {
        let text = |k: &str| match ev.data.get(k) {
            Some(Json::Str(t)) => Some(t.clone()),
            _ => None,
        };
        let id = match ev.data.get("id") {
            Some(Json::Str(Text::Utf8(s))) => Some(s.clone()),
            _ => None,
        };
        let data = match ev.data.get("data") {
            None | Some(Json::Null) => None,
            Some(d) => Some(d.clone()),
        };
        let ok = matches!(ev.data.get("ok"), Some(Json::Bool(true)));
        (
            id,
            Reply {
                ok,
                error: text("error"),
                detail: text("detail"),
                data,
            },
        )
    }
}

/// Publishes `memory.viewers.request`s and matches memory's replies, which the feed's bus tail hands to `on_reply` (DSRV-RTE-007).
pub struct Viewers {
    bus: Arc<dyn BusPort>,
    timeout: Duration,
    pending: Mutex<HashMap<String, oneshot::Sender<Reply>>>,
}

/// A waiting request's entry, removed when the request ends for any reason, its future dropped included.
struct Entry<'a> {
    viewers: &'a Viewers,
    id: String,
}

impl Drop for Entry<'_> {
    fn drop(&mut self) {
        self.viewers.lock().remove(&self.id);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A random version 4 UUID in its text form.
fn uuid() -> Result<String, getrandom::Error> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    ))
}

impl Viewers {
    /// A client that waits `timeout` for each reply (DSRV-RTE-008).
    pub fn new(bus: Arc<dyn BusPort>, timeout: Duration) -> Arc<Viewers> {
        Arc::new(Viewers {
            bus,
            timeout,
            pending: Mutex::new(HashMap::new()),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<Reply>>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hands a reply to the request that waits for it; a reply that matches none (late, foreign or repeated) is dropped.
    // @spec DSRV-RTE-007
    pub fn on_reply(&self, ev: &Event) {
        let (Some(id), reply) = Reply::of(ev) else {
            return;
        };
        if let Some(tx) = self.lock().remove(&id) {
            let _ = tx.send(reply);
        }
    }

    /// The hook the feed runs for each `memory.viewers.reply` (DSRV-RTE-009).
    // @spec DSRV-RTE-009
    pub fn hook(self: &Arc<Self>) -> Hook<Event> {
        let me = self.clone();
        Arc::new(move |ev: &Event| me.on_reply(ev))
    }

    /// The number of requests in flight.
    pub fn pending(&self) -> usize {
        self.lock().len()
    }

    /// Publishes `op` (an object without its `id`) and waits for its reply: `None` when none arrives in time. The wait begins before
    /// the publish and the entry goes when this future ends, however it ends.
    // @spec DSRV-RTE-007, DSRV-RTE-008, DSRV-RTE-011
    pub async fn request(&self, op: Json) -> Result<Option<Reply>, Fail> {
        let deadline = Instant::now() + self.timeout;
        let id = uuid().map_err(|e| Fail::Error(e.to_string()))?;
        let (tx, rx) = oneshot::channel();
        self.lock().insert(id.clone(), tx);
        let _entry = Entry {
            viewers: self,
            id: id.clone(),
        };
        let mut members = vec![(Text::from("id"), Json::Str(Text::Utf8(id)))];
        if let Json::Obj(rest) = op {
            members.extend(rest);
        }
        publish(
            &*self.bus,
            "memory.viewers.request",
            Json::Obj(members),
            now_ms(),
        )
        .await
        .map_err(|e| {
            Fail::Error(match e {
                PublishError::Bus(e) => e.to_string(),
                PublishError::Refused(r) => format!("{r:?}"),
            })
        })?;
        Ok(timeout_at(deadline, rx).await.ok().and_then(Result::ok))
    }
}

fn header(r: &mut Response, name: &'static str, value: &'static str) {
    r.headers_mut()
        .insert(name, HeaderValue::from_static(value));
}

/// `send(res, status, text)` of `viewers.ts`: a text body as `text/plain; charset=utf-8`.
fn text_answer(status: StatusCode, body: &'static str) -> Response {
    let mut r = Response::new(Body::from(body));
    *r.status_mut() = status;
    r.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    r
}

/// `send(res, status, object)`: JSON as `application/json` with `no-store`.
fn json_answer(status: StatusCode, body: &Json) -> Response {
    let mut r = Response::new(Body::from(body.stringify()));
    *r.status_mut() = status;
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// The gate's refusal on a `/viewers` route: 401 with `www-authenticate: Bearer`, or 429 with `retry-after: 1` when too many token
/// checks wait, each as `text/plain; charset=utf-8` (which the gate's usual refusal is not).
// @spec DASH-VIEWERS-007
pub fn refusal(busy: bool) -> Response {
    if busy {
        let mut r = text_answer(
            StatusCode::TOO_MANY_REQUESTS,
            "too many token checks are waiting; try again in a second",
        );
        header(&mut r, "retry-after", "1");
        r
    } else {
        let mut r = text_answer(StatusCode::UNAUTHORIZED, "unauthorized");
        header(&mut r, "www-authenticate", "Bearer");
        r
    }
}

fn not_found() -> Response {
    text_answer(StatusCode::NOT_FOUND, "not found")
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

/// `x` is a string that is not blank by JavaScript's `trim`; text holding a lone surrogate always has a character that is not space.
fn non_blank(x: Option<&Json>) -> Option<&Json> {
    match x {
        Some(Json::Str(Text::Utf8(t))) if trim(t).is_empty() => None,
        Some(j @ Json::Str(_)) => Some(j),
        _ => None,
    }
}

/// `decodeURIComponent` of a path segment, `None` where it throws or where the text is empty (`if (key)`).
fn decode_nonempty(seg: &str) -> Option<String> {
    decode_uri_component(seg).filter(|k| !k.is_empty())
}

/// The answer to a `/viewers` request, or `None` for a request none of the routes names.
// @spec DASH-VIEWERS-007, DASH-VIEWERS-009, DASH-VIEWERS-024, DASH-VIEWERS-026, DASH-VIEWERS-027
pub async fn handle_viewers(
    app: &App,
    parts: &Parts,
    body: Body,
    target: &Target,
) -> Option<Result<Response, Fail>> {
    let path = target.path.as_str();
    if path != "/viewers" && !path.starts_with("/viewers/") {
        return None;
    }
    Some(serve(app, parts, body, target).await)
}

async fn serve(app: &App, parts: &Parts, body: Body, target: &Target) -> Result<Response, Fail> {
    match app.gate.authorized(&parts.method, &parts.headers).await {
        Ok(BearerResult::Ok) => {}
        Ok(other) => return Ok(refusal(other == BearerResult::Busy)),
        Err(e) => return Err(Fail::Error(format!("StoreError: {}", e.message))),
    }
    let seg: Vec<&str> = target.path.split('/').skip(2).collect();
    let op = if parts.method == Method::GET {
        get_op(target, &seg)
    } else if parts.method == Method::POST {
        let raw = match read_text(&parts.headers, body).await {
            Ok(t) => t,
            Err(Fail::TooLarge) => {
                let mut r = text_answer(StatusCode::PAYLOAD_TOO_LARGE, "body too large");
                header(&mut r, "connection", "close");
                return Ok(r);
            }
            Err(Fail::NotUtf8) => return Err(Fail::NotUtf8),
            // Any other failure of the read (a client that went away, a broken chunk, a timer) is a body that is no JSON object.
            Err(Fail::Error(_)) => {
                return Ok(text_answer(
                    StatusCode::BAD_REQUEST,
                    "body must be a JSON object",
                ));
            }
        };
        let parsed = if trim(&raw).is_empty() {
            Some(Json::Obj(vec![]))
        } else {
            Json::parse(&raw)
        };
        let Some(json @ Json::Obj(_)) = parsed else {
            return Ok(text_answer(
                StatusCode::BAD_REQUEST,
                "body must be a JSON object",
            ));
        };
        let reason = match json.get("reason") {
            None => None,
            Some(r @ Json::Str(_)) => Some(r.clone()),
            Some(_) => {
                return Ok(text_answer(
                    StatusCode::BAD_REQUEST,
                    "reason must be a string",
                ));
            }
        };
        match post_op(&seg, &json, reason) {
            Ok(op) => op,
            Err(refused) => return Ok(refused),
        }
    } else {
        None
    };
    let Some(op) = op else {
        return Ok(not_found());
    };
    let reply = app.viewers.request(op).await?;
    Ok(answer(reply))
}

/// The request of a `GET` route.
// @spec DASH-VIEWERS-001, DASH-VIEWERS-002
fn get_op(target: &Target, seg: &[&str]) -> Option<Json> {
    if seg.is_empty() || (seg.len() == 1 && seg[0].is_empty()) {
        return Some(match target.param("q").filter(|q| !q.is_empty()) {
            Some(q) => obj(vec![("op", s("list")), ("query", s(q))]),
            None => obj(vec![("op", s("list"))]),
        });
    }
    if seg.len() == 1 {
        let key = decode_nonempty(seg[0])?;
        return Some(obj(vec![("op", s("get")), ("key", Json::Str(key.into()))]));
    }
    None
}

/// The request of a `POST` route over its parsed body; `Err` is the 400 of a body the route refuses.
// @spec DASH-VIEWERS-003, DASH-VIEWERS-004, DASH-VIEWERS-005, DASH-VIEWERS-006, DASH-VIEWERS-018, DASH-VIEWERS-019
fn post_op(seg: &[&str], json: &Json, reason: Option<Json>) -> Result<Option<Json>, Response> {
    let key = seg.first().and_then(|k| decode_nonempty(k));
    let mut op = None;
    if seg.len() == 1 && seg[0] == "regular" {
        let regular = match json.get("regular") {
            Some(Json::Bool(b)) => Some(*b),
            _ => None,
        };
        let (k, name) = (non_blank(json.get("key")), non_blank(json.get("name")));
        let Some(regular) = regular.filter(|_| k.is_some() || name.is_some()) else {
            return Err(text_answer(
                StatusCode::BAD_REQUEST,
                "body needs a boolean regular and a key or a name",
            ));
        };
        op = Some(match (k, name) {
            (Some(k), _) => obj(vec![
                ("op", s("set_regular")),
                ("key", k.clone()),
                ("regular", Json::Bool(regular)),
            ]),
            (None, name) => obj(vec![
                ("op", s("set_regular")),
                ("name", name.cloned().unwrap_or(Json::Null)),
                ("regular", Json::Bool(regular)),
            ]),
        });
    }
    if seg.len() == 1 && seg[0] == "links" {
        let (id, k, name) = (
            non_blank(json.get("discordId")),
            non_blank(json.get("key")),
            non_blank(json.get("name")),
        );
        let Some(id) = id.filter(|_| k.is_some() || name.is_some()) else {
            return Err(text_answer(
                StatusCode::BAD_REQUEST,
                "body needs a discordId and a key or a name",
            ));
        };
        op = Some(match (k, name) {
            (Some(k), _) => obj(vec![
                ("op", s("link_discord")),
                ("discordId", id.clone()),
                ("key", k.clone()),
            ]),
            (None, name) => obj(vec![
                ("op", s("link_discord")),
                ("discordId", id.clone()),
                ("name", name.cloned().unwrap_or(Json::Null)),
            ]),
        });
    } else if seg.len() == 3
        && seg[0] == "links"
        && seg[2] == "delete"
        && let Some(id) = decode_nonempty(seg[1])
    {
        op = Some(obj(vec![
            ("op", s("unlink_discord")),
            ("discordId", Json::Str(id.into())),
        ]));
    }
    // Only a malformed escape names no deletion; an empty id is published as Node publishes it. The branches are told apart by the
    // number of segments, so one that does not match falls through to none of the others.
    if op.is_none()
        && seg.len() == 3
        && seg[0] == "deletions"
        && seg[2] == "restore"
        && let Some(id) = decode_uri_component(seg[1])
    {
        op = Some(obj(vec![
            ("op", s("restore")),
            ("deletionId", Json::Str(id.into())),
        ]));
    } else if op.is_none()
        && seg.len() == 4
        && seg[1] == "notes"
        && seg[3] == "delete"
        && key.is_some()
        && let Some(note) = decode_nonempty(seg[2])
    {
        let mut m = vec![("op", s("delete_note")), ("noteId", Json::Str(note.into()))];
        m.extend(reason.map(|r| ("reason", r)));
        op = Some(obj(m));
    } else if op.is_none()
        && seg.len() == 2
        && seg[1] == "clear"
        && let Some(key) = key
    {
        let mut m = vec![("op", s("clear")), ("key", Json::Str(key.into()))];
        m.extend(reason.map(|r| ("reason", r)));
        op = Some(obj(m));
    }
    Ok(op)
}

/// The answer to a reply, or to none.
// @spec DASH-VIEWERS-008
fn answer(reply: Option<Reply>) -> Response {
    let Some(reply) = reply else {
        return json_answer(
            StatusCode::GATEWAY_TIMEOUT,
            &obj(vec![
                ("ok", Json::Bool(false)),
                ("detail", s("memory did not answer")),
            ]),
        );
    };
    if reply.ok {
        return json_answer(
            StatusCode::OK,
            &reply.data.unwrap_or_else(|| Json::Obj(vec![])),
        );
    }
    let not_found = reply.error.as_ref().is_some_and(|e| e.is("not_found"));
    let status = if not_found {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let error = reply.error.map_or_else(|| s("failed"), Json::Str);
    let detail = reply.detail.map_or_else(
        || {
            s(if not_found {
                "not found"
            } else {
                "memory failed"
            })
        },
        Json::Str,
    );
    json_answer(
        status,
        &obj(vec![
            ("ok", Json::Bool(false)),
            ("error", error),
            ("detail", detail),
        ]),
    )
}
