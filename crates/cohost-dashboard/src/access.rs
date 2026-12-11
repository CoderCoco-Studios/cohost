//! The gate and the unlock routes (DASH-SRV-CTRL-011, DASH-SHELL-UNL-002 to -008): the one function that decides every
//! control-token gate, the session cookie, the unlock nonces and their three routes.
use crate::guards::{Target, host_text, is_state_changing, latin1, origin_allowed, origin_text};
use crate::routes::Fail;
use axum::body::Body;
use axum::http::header::{AUTHORIZATION, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cohost_control::config::bearer_ok;
use cohost_control::util::js_trim;
use cohost_store::error::StoreError;
use cohost_store::keys::Key;
use cohost_store::store::{Store, peek_store};
use cohost_store::token::{BearerChecker, BearerResult};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::collections::VecDeque;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// The session cookie the unlock link sets (DASH-SHELL-UNL-003).
pub const SESSION_COOKIE: &str = "cohost_session";
/// 90 days: a new link is one `mise run dashboard:unlock` away.
pub const SESSION_MAX_AGE: u64 = 7_776_000;

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `N` random bytes; the operating system's random source failing is an error the request answers 500.
fn random<const N: usize>() -> Result<[u8; N], getrandom::Error> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b)?;
    Ok(b)
}

fn mac(key: &Key, id: &str) -> String {
    let mut m =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("an HMAC takes a key of any length");
    m.update(id.as_bytes());
    b64(&m.finalize().into_bytes())
}

/// Equal bytes, compared in time that depends on the length alone.
fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A new session cookie value, `<id>.<mac>` under the session key (DASH-SHELL-UNL-005). Nothing is stored: the MAC alone makes it
/// valid.
// @spec DASH-SHELL-UNL-005
pub fn new_session(key: &Key) -> Result<String, getrandom::Error> {
    let id = b64(&random::<16>()?);
    Ok(format!("{id}.{}", mac(key, &id)))
}

/// True when `value` is a session made under `key`, compared in constant time (DASH-SHELL-UNL-005); false with no key.
// @spec DASH-SHELL-UNL-005
pub fn session_valid(key: Option<&Key>, value: Option<&str>) -> bool {
    let (Some(key), Some(value)) = (key, value) else {
        return false;
    };
    match value.find('.') {
        Some(dot) if dot > 0 => {
            let want = mac(key, &value[..dot]);
            same_bytes(&value.as_bytes()[dot + 1..], want.as_bytes())
        }
        _ => false,
    }
}

/// The value of the session cookie in the text of a `Cookie` header, or `None`.
pub fn session_cookie(header: Option<&str>) -> Option<String> {
    header?.split(';').find_map(|part| {
        let eq = part.find('=').filter(|eq| *eq > 0)?;
        (js_trim(&part[..eq]) == SESSION_COOKIE).then(|| js_trim(&part[eq + 1..]).to_string())
    })
}

/// The `Cookie` header's text: several headers are joined with `; `, as the HTTP parser keeps them.
fn cookie_text(headers: &HeaderMap) -> Option<String> {
    let all: Vec<String> = headers.get_all(COOKIE).iter().map(latin1).collect();
    (!all.is_empty()).then(|| all.join("; "))
}

struct Nonces {
    /// Oldest first, each with the time it stops being accepted.
    held: VecDeque<(String, i64)>,
    /// The most recent nonces whose link `/unlock` answered with a session cookie, newest last; bounded.
    redeemed: VecDeque<String>,
    base: Option<String>,
}

/// How many redeemed nonces are remembered, for `UnlockLinks::redeemed`.
const REDEEMED_KEPT: usize = 64;

/// The nonce of a link of DASH-SHELL-UNL-001 (`.../unlock?n=<nonce>`), none for text that is no such link.
pub fn nonce_of_link(link: &str) -> Option<&str> {
    link.rsplit_once("/unlock?n=")
        .map(|(_, n)| n)
        .filter(|n| !n.is_empty())
}

/// The nonces of the unlock link: 32 random bytes each, accepted once within 10 minutes, at most 16 unused (DASH-SHELL-UNL-002).
// @spec DASH-SHELL-UNL-002
pub struct UnlockLinks {
    now: Arc<dyn Fn() -> i64 + Send + Sync>,
    ttl_ms: i64,
    max: usize,
    state: Mutex<Nonces>,
}

fn wall_clock_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl UnlockLinks {
    pub fn new() -> Self {
        Self::with_clock(Arc::new(wall_clock_ms), 10 * 60_000, 16)
    }

    /// Links on `now`, a wall clock in milliseconds, so time the machine spent suspended counts too.
    pub fn with_clock(now: Arc<dyn Fn() -> i64 + Send + Sync>, ttl_ms: i64, max: usize) -> Self {
        UnlockLinks {
            now,
            ttl_ms,
            max,
            state: Mutex::new(Nonces {
                held: VecDeque::new(),
                redeemed: VecDeque::new(),
                base: None,
            }),
        }
    }

    /// A fresh nonce.
    pub fn issue(&self) -> Result<String, getrandom::Error> {
        let n = b64(&random::<32>()?);
        let until = (self.now)().saturating_add(self.ttl_ms);
        let mut s = lock(&self.state);
        s.held.push_back((n.clone(), until));
        while s.held.len() > self.max {
            s.held.pop_front();
        }
        Ok(n)
    }

    /// How many nonces are held, unused (expired ones count until they are replaced or consumed).
    pub fn unused(&self) -> usize {
        lock(&self.state).held.len()
    }

    /// True, once, for a nonce issued here within its lifetime; it is gone afterwards either way.
    pub fn consume(&self, nonce: Option<&str>) -> bool {
        let Some(n) = nonce.filter(|n| !n.is_empty()) else {
            return false;
        };
        let until = {
            let mut s = lock(&self.state);
            let Some(i) = s
                .held
                .iter()
                .position(|(held, _)| same_bytes(held.as_bytes(), n.as_bytes()))
            else {
                return false;
            };
            s.held.remove(i).map_or(0, |(_, until)| until)
        };
        (self.now)() <= until
    }

    /// Records that the server answered `nonce`'s link with a session cookie; only the most recent `REDEEMED_KEPT` are kept.
    pub fn mark_redeemed(&self, nonce: &str) {
        let mut s = lock(&self.state);
        s.redeemed.push_back(nonce.to_string());
        while s.redeemed.len() > REDEEMED_KEPT {
            s.redeemed.pop_front();
        }
    }

    /// Whether `/unlock` answered `nonce`'s link with a session cookie (`mark_redeemed`): true from then on (for the most recent
    /// `REDEEMED_KEPT` nonces), false for one that is unused, expired, revoked, refused a session or unknown.
    pub fn redeemed(&self, nonce: &str) -> bool {
        lock(&self.state)
            .redeemed
            .iter()
            .any(|r| same_bytes(r.as_bytes(), nonce.as_bytes()))
    }

    /// Makes an unused nonce unusable; a nonce already accepted stays accepted.
    pub fn revoke(&self, nonce: &str) {
        let mut s = lock(&self.state);
        s.held
            .retain(|(held, _)| !same_bytes(held.as_bytes(), nonce.as_bytes()));
    }

    /// The full-surface address and port links name, set once the listener is bound (DASH-SHELL-UNL-001, DASH-SHELL-UNL-006).
    pub fn set_base(&self, base: String) {
        lock(&self.state).base = Some(base);
    }

    pub fn base(&self) -> Option<String> {
        lock(&self.state).base.clone()
    }
}

impl Default for UnlockLinks {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the dashboard bound to `bind` is reached from this machine: the bound address, an unspecified one at the loopback address of
/// its family, an IPv6 address in brackets.
// @spec DASH-SHELL-UNL-001, DASH-SHELL-UNL-007
pub fn unlock_base(bind: &str, port: u16) -> String {
    let host = match bind {
        "0.0.0.0" | "" => "127.0.0.1",
        "::" => "::1",
        other => other,
    };
    if host.contains(':') {
        format!("http://[{host}]:{port}")
    } else {
        format!("http://{host}:{port}")
    }
}

/// The unlock link of DASH-SHELL-UNL-001.
pub fn unlock_url(base: &str, nonce: &str) -> String {
    format!("{base}/unlock?n={nonce}")
}

/// The terminal line of DASH-SHELL-UNL-001.
pub fn unlock_line(base: &str, nonce: &str) -> String {
    format!("Unlock this browser: {}", unlock_url(base, nonce))
}

/// The answer to a link that is not valid (DASH-SHELL-UNL-004): static, the same bytes for every request.
pub const BAD_LINK_PAGE: &str = r##"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Unlock link not valid</title></head>
<body style="font-family: system-ui, sans-serif; max-width: 40rem; margin: 2rem auto; padding: 0 1rem; line-height: 1.5">
<h1>This unlock link is not valid</h1>
<p>It was already used, it expired (a link lasts 10 minutes), or it is from an earlier start of the dashboard.</p>
<p>Get a new one: run <code>mise run dashboard:unlock</code> in the cohost folder, or restart the dashboard (<code>mise run app</code>): its window opens unlocked, and without a window it prints the link in its terminal.</p>
<p>If this browser is already unlocked, <a href="/">open the dashboard</a>.</p>
</body>
</html>
"##;

/// Where the gate reads the verifier and the session key from: the open settings store, or, in config recovery mode, which has no open
/// store, a read-only look at the store file and the session key its handler read while the stored settings alone were invalid
/// (DSRV-RCV-005).
enum Backing {
    Store(Arc<Mutex<Store>>),
    Recovery {
        data_dir: PathBuf,
        session: SessionCell,
    },
}

/// The session key config recovery mode can use now: set by the handler's check, empty whenever the master key cannot be used
/// (DASH-HOST-RCV-028).
#[derive(Clone, Default)]
pub struct SessionCell(Arc<Mutex<Option<Key>>>);

impl SessionCell {
    pub fn set(&self, key: Option<Key>) {
        *lock(&self.0) = key;
    }

    pub fn get(&self) -> Option<Key> {
        *lock(&self.0)
    }
}

/// What the one gate checks against (DASH-SRV-CTRL-011): the settings store's token verifier and its session key.
pub struct Gate {
    backing: Backing,
    checker: Arc<BearerChecker>,
}

impl Gate {
    pub fn new(store: Arc<Mutex<Store>>) -> Self {
        Gate {
            backing: Backing::Store(store),
            checker: Arc::new(BearerChecker::new()),
        }
    }

    /// The gate of config recovery mode over the store file under `data_dir`, read through the store's read-only peek whatever else is
    /// wrong with the store; its session key is the one `session` holds (DSRV-RCV-005).
    pub fn for_recovery(data_dir: PathBuf, session: SessionCell) -> Self {
        Gate {
            backing: Backing::Recovery { data_dir, session },
            checker: Arc::new(BearerChecker::new()),
        }
    }

    /// Checks a presented bearer value (DSRV-LAY-005): the verifier is read before the check (the store locked for that read alone, or
    /// the file peeked), the check itself is submitted to the checker's own thread, and this waits for its answer holding no thread and
    /// no lock; after a value verifies the store is locked once more, only to keep the ears listener key it derives when it holds none
    /// (config recovery mode has no store to keep it in).
    // @spec DSRV-LAY-005, DSRV-RCV-005
    pub async fn verify(&self, token: &str) -> Result<BearerResult, StoreError> {
        let verifier = match &self.backing {
            Backing::Store(store) => {
                let store = store.clone();
                tokio::task::spawn_blocking(move || lock(&store).verifier_text())
                    .await
                    .map_err(|e| StoreError::new("internal", e.to_string()))??
            }
            Backing::Recovery { data_dir, .. } => {
                let dir = data_dir.clone();
                tokio::task::spawn_blocking(move || peek_store(&dir).and_then(|p| p.verifier))
                    .await
                    .map_err(|e| StoreError::new("internal", e.to_string()))?
            }
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.checker.submit(verifier, token.to_string(), move |r| {
            let _ = tx.send(r);
        });
        let result = rx.await.map_err(|_| {
            StoreError::new("internal", "the bearer check ended without an answer")
        })??;
        if let (BearerResult::Ok, Backing::Store(store)) = (&result, &self.backing) {
            let (store, value) = (store.clone(), token.to_string());
            tokio::task::spawn_blocking(move || lock(&store).adopt_listener_key(&value))
                .await
                .map_err(|e| StoreError::new("internal", e.to_string()))??;
        }
        Ok(result)
    }

    /// Ends the checker for good; a later check is answered as a store error (STORE-TOK-006).
    pub fn stop(&self) {
        self.checker.stop();
    }

    /// The session key, `None` when none can be read.
    pub async fn session_key(&self) -> Option<Key> {
        match &self.backing {
            Backing::Store(store) => {
                let store = store.clone();
                tokio::task::spawn_blocking(move || lock(&store).session_key().ok().flatten())
                    .await
                    .ok()
                    .flatten()
            }
            Backing::Recovery { session, .. } => session.get(),
        }
    }

    /// True when the request carries a valid session cookie, whatever its method and `Origin`.
    pub async fn has_session(&self, headers: &HeaderMap) -> bool {
        let cookie = session_cookie(cookie_text(headers).as_deref());
        session_valid(self.session_key().await.as_ref(), cookie.as_deref())
    }

    /// The one decision of DASH-SRV-CTRL-011 over the store.
    pub async fn authorized(
        &self,
        method: &Method,
        headers: &HeaderMap,
    ) -> Result<BearerResult, StoreError> {
        authorize(
            method,
            headers,
            |t| async move { self.verify(&t).await },
            || self.session_key(),
        )
        .await
    }
}

/// The one decision every control-token gate makes (DASH-SRV-CTRL-011), over a verifier and a session key.
///
/// A request that carries `Authorization` is judged by that header alone: `Bearer <token>` that the verifier accepts, `Busy` when
/// too many checks wait. One without it passes on a valid session cookie whose request names its own origin (or, for a read, names
/// none). Nothing else lifts it: not a loopback bind, not a loopback peer.
// @spec DASH-SRV-CTRL-011
pub async fn authorize<E, V, VF, K, KF>(
    method: &Method,
    headers: &HeaderMap,
    verify: V,
    session_key: K,
) -> Result<BearerResult, E>
where
    V: FnOnce(String) -> VF,
    VF: Future<Output = Result<BearerResult, E>>,
    K: FnOnce() -> KF,
    KF: Future<Output = Option<Key>>,
{
    if let Some(auth) = headers.get(AUTHORIZATION) {
        let mut token = None;
        let judged = bearer_ok(Some(&latin1(auth)), |t| {
            token = Some(t.to_string());
            BearerResult::Ok
        });
        return match (judged, token) {
            (BearerResult::Ok, Some(t)) => verify(t).await,
            (other, _) => Ok(other),
        };
    }
    let cookie = session_cookie(cookie_text(headers).as_deref());
    if !session_valid(session_key().await.as_ref(), cookie.as_deref()) {
        return Ok(BearerResult::Bad);
    }
    let counts = match origin_text(headers) {
        None => !is_state_changing(method.as_str()),
        Some(origin) => origin_allowed(&origin, host_text(headers).as_deref()),
    };
    Ok(if counts {
        BearerResult::Ok
    } else {
        BearerResult::Bad
    })
}

fn with_headers(
    status: StatusCode,
    headers: &[(&'static str, &'static str)],
    body: Body,
) -> Response {
    let mut r = Response::new(body);
    *r.status_mut() = status;
    for (k, v) in headers {
        r.headers_mut()
            .insert(HeaderName::from_static(k), HeaderValue::from_static(v));
    }
    r
}

/// The gate's refusal: 401 with `www-authenticate: Bearer`, or, when the check was not run because too many wait, 429 with
/// `retry-after: 1` (STORE-TOK-003); as JSON `{ok: false, detail}` or, for the plain routes, as text.
pub fn unauthorized(json: bool, busy: bool) -> Response {
    let status = if busy {
        StatusCode::TOO_MANY_REQUESTS
    } else {
        StatusCode::UNAUTHORIZED
    };
    let challenge = if busy {
        ("retry-after", "1")
    } else {
        ("www-authenticate", "Bearer")
    };
    let detail = if busy {
        "too many token checks are waiting; try again in a second"
    } else {
        "unauthorized"
    };
    if json {
        let body = serde_json::json!({"ok": false, "detail": detail}).to_string();
        return with_headers(
            status,
            &[
                ("content-type", "application/json"),
                ("cache-control", "no-store"),
                challenge,
            ],
            Body::from(body),
        );
    }
    with_headers(status, &[challenge], Body::from(detail))
}

/// Runs the gate: `Ok(None)` when the request may go on, otherwise the refusal to answer.
pub async fn pass(
    gate: &Gate,
    method: &Method,
    headers: &HeaderMap,
    json: bool,
) -> Result<Option<Response>, Fail> {
    match gate.authorized(method, headers).await {
        Ok(BearerResult::Ok) => Ok(None),
        Ok(other) => Ok(Some(unauthorized(json, other == BearerResult::Busy))),
        Err(e) => Err(Fail::Error(format!("StoreError: {}", e.message))),
    }
}

fn session_set_cookie(value: &str, max_age: u64) -> String {
    format!("{SESSION_COOKIE}={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}")
}

fn redirect_home(cookie: Option<String>) -> Result<Response, Fail> {
    let mut r = with_headers(
        StatusCode::SEE_OTHER,
        &[
            ("location", "/"),
            ("cache-control", "no-store"),
            ("referrer-policy", "no-referrer"),
        ],
        Body::empty(),
    );
    if let Some(c) = cookie {
        let v = HeaderValue::from_str(&c).map_err(|e| Fail::Error(e.to_string()))?;
        r.headers_mut().insert(SET_COOKIE, v);
    }
    Ok(r)
}

fn json_ok(value: serde_json::Value) -> Response {
    with_headers(
        StatusCode::OK,
        &[
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
        ],
        Body::from(value.to_string()),
    )
}

/// `GET /unlock?n=`, `POST /unlock/link` and `POST /unlock/forget`. `None` for any other request.
// @spec DASH-SHELL-UNL-003, DASH-SHELL-UNL-004, DASH-SHELL-UNL-006, DASH-SHELL-UNL-008
pub async fn handle_unlock(
    gate: &Gate,
    links: &UnlockLinks,
    method: &Method,
    headers: &HeaderMap,
    target: &Target,
) -> Option<Result<Response, Fail>> {
    match (method.as_str(), target.path.as_str()) {
        ("GET", "/unlock") => {
            let ok = links.consume(target.param("n"));
            // The browser the link already unlocked may open it again (a second click on the terminal line, a restored tab): it
            // goes on to its unlocked dashboard, keeping the session it holds.
            if !ok && gate.has_session(headers).await {
                return Some(redirect_home(None));
            }
            let key = gate.session_key().await;
            let Some(key) = key.filter(|_| ok) else {
                return Some(Ok(with_headers(
                    StatusCode::BAD_REQUEST,
                    &[
                        ("content-type", "text/html; charset=utf-8"),
                        ("cache-control", "no-store"),
                        ("referrer-policy", "no-referrer"),
                    ],
                    Body::from(BAD_LINK_PAGE),
                )));
            };
            let session = match new_session(&key) {
                Ok(s) => s,
                Err(e) => return Some(Err(Fail::Error(format!("Error: {e}")))),
            };
            if let Some(n) = target.param("n") {
                links.mark_redeemed(n);
            }
            Some(redirect_home(Some(session_set_cookie(
                &session,
                SESSION_MAX_AGE,
            ))))
        }
        ("POST", "/unlock/link") => {
            // The one gate: the token, or the session cookie of an unlocked browser minting a link for another (DASH-SRV-CTRL-011).
            match pass(gate, method, headers, true).await {
                Ok(Some(refusal)) => return Some(Ok(refusal)),
                Ok(None) => {}
                Err(e) => return Some(Err(e)),
            }
            let base = links.base().unwrap_or_else(|| {
                format!(
                    "http://{}",
                    host_text(headers).unwrap_or_else(|| "127.0.0.1".into())
                )
            });
            let nonce = match links.issue() {
                Ok(n) => n,
                Err(e) => return Some(Err(Fail::Error(format!("Error: {e}")))),
            };
            let url = unlock_url(&base, &nonce);
            Some(Ok(json_ok(serde_json::json!({"ok": true, "url": url}))))
        }
        // Removing access needs no credential; the Host and Origin checks in front of the handler keep another site from sending it.
        ("POST", "/unlock/forget") => {
            let mut r = with_headers(
                StatusCode::NO_CONTENT,
                &[("cache-control", "no-store")],
                Body::empty(),
            );
            r.headers_mut().insert(
                SET_COOKIE,
                HeaderValue::from_static(
                    "cohost_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
                ),
            );
            Some(Ok(r))
        }
        _ => None,
    }
}
