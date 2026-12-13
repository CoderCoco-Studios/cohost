//! The gate and the unlock routes (DASH-SRV-CTRL-011, DASH-SHELL-UNL-002 to -008, DASH-SHELL-OWN-001 to -006): the one function that
//! decides every control-token gate, in setup mode, in config recovery mode and in normal mode, the session cookie, the owner
//! session, the unlock nonces and their three routes.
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
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// The session cookie the unlock link sets (DASH-SHELL-UNL-003).
pub const SESSION_COOKIE: &str = "cohost_session";
/// 90 days: an unlocked page or the app's window makes a new link.
pub const SESSION_MAX_AGE: u64 = 7_776_000;
/// The owner session's cookie, which an app link opened from the machine itself sets (DASH-SHELL-OWN-003).
pub const OWNER_COOKIE: &str = "cohost_owner";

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

/// The owner key (DASH-SHELL-OWN-001): 32 random bytes made in memory when the process starts and held there alone. It is never
/// stored, logged, printed or sent; the value has no `Display`, its `Debug` names the type only, and nothing reads the bytes but the
/// MAC of an owner session.
#[derive(Clone)]
pub struct OwnerKey(Arc<Key>);

impl OwnerKey {
    /// A fresh key from the operating system's random source: what the library's start makes, once (DSRV-OWN-001).
    // @spec DASH-SHELL-OWN-001, DSRV-OWN-001
    pub fn generate() -> Result<Self, getrandom::Error> {
        Ok(OwnerKey(Arc::new(random::<32>()?)))
    }

    /// A key over bytes its caller names: for a test helper that builds a handler, which names the key it gives (DSRV-OWN-001).
    pub fn from_bytes(bytes: Key) -> Self {
        OwnerKey(Arc::new(bytes))
    }
}

impl std::fmt::Debug for OwnerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OwnerKey")
    }
}

/// A new owner session, `<id>.<mac>` under the owner key (DASH-SHELL-OWN-001). Nothing is stored: the MAC alone makes it valid, and
/// only for the process that holds the key.
// @spec DASH-SHELL-OWN-001
pub fn new_owner_session(key: &OwnerKey) -> Result<String, getrandom::Error> {
    new_session(&key.0)
}

/// True when `value` is an owner session made under `key`, compared in constant time (DASH-SHELL-OWN-001).
// @spec DASH-SHELL-OWN-001
pub fn owner_session_valid(key: &OwnerKey, value: Option<&str>) -> bool {
    session_valid(Some(&key.0), value)
}

/// The value of the cookie `name` in the text of a `Cookie` header, or `None`; the first one named so is the one read.
fn cookie_named(header: Option<&str>, name: &str) -> Option<String> {
    header?.split(';').find_map(|part| {
        let eq = part.find('=').filter(|eq| *eq > 0)?;
        (js_trim(&part[..eq]) == name).then(|| js_trim(&part[eq + 1..]).to_string())
    })
}

/// The value of the session cookie in the text of a `Cookie` header, or `None`.
pub fn session_cookie(header: Option<&str>) -> Option<String> {
    cookie_named(header, SESSION_COOKIE)
}

/// The value of the owner cookie in the text of a `Cookie` header, or `None`.
pub fn owner_cookie(header: Option<&str>) -> Option<String> {
    cookie_named(header, OWNER_COOKIE)
}

/// The two addresses of the socket a request arrived on and the kind of its listener, which the listener attaches to each request
/// before the handler runs (DSRV-OWN-002).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerSocket {
    /// The socket's remote address; none when the operating system could not tell it.
    pub remote: Option<SocketAddr>,
    /// The socket's own local address; none when the operating system could not tell it.
    pub local: Option<SocketAddr>,
    /// The request arrived on the LAN listener, where no request is the owner's (DASH-SHELL-OWN-004).
    pub lan: bool,
}

/// Whether a connection comes from the machine itself (DASH-SHELL-OWN-003): its remote address is a loopback address, or equals the
/// socket's own local address, which is what a connection from the same machine to one of its LAN addresses looks like. An
/// IPv4-mapped IPv6 address is read as its IPv4 address. No header takes part.
// @spec DASH-SHELL-OWN-003, DSRV-OWN-002
pub fn local_peer(remote: IpAddr, local: IpAddr) -> bool {
    let (remote, local) = (remote.to_canonical(), local.to_canonical());
    remote.is_loopback() || (remote == local && !local.is_unspecified())
}

impl PeerSocket {
    /// Whether an owner session can count for a request on this socket: a local peer, on a listener that is not the LAN listener.
    /// A socket whose addresses are unknown is not local.
    pub fn is_local(&self) -> bool {
        match (self.lan, self.remote, self.local) {
            (false, Some(remote), Some(local)) => local_peer(remote.ip(), local.ip()),
            _ => false,
        }
    }
}

/// What the gate reads of a request: its method, its headers, and whether it arrived from a local peer on a listener the owner
/// session counts on (DSRV-OWN-002).
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    pub method: &'a Method,
    pub headers: &'a HeaderMap,
    pub local: bool,
}

impl<'a> Asked<'a> {
    /// The request as its listener marked it; one that no listener marked (a handler called in a test) is not local.
    pub fn of(parts: &'a axum::http::request::Parts) -> Self {
        Asked {
            method: &parts.method,
            headers: &parts.headers,
            local: is_local(&parts.extensions),
        }
    }
}

/// Whether the request these extensions belong to arrived from a local peer on a listener the owner session counts on.
pub fn is_local(extensions: &axum::http::Extensions) -> bool {
    extensions
        .get::<PeerSocket>()
        .is_some_and(PeerSocket::is_local)
}

/// The `Cookie` header's text: several headers are joined with `; `, as the HTTP parser keeps them.
fn cookie_text(headers: &HeaderMap) -> Option<String> {
    let all: Vec<String> = headers.get_all(COOKIE).iter().map(latin1).collect();
    (!all.is_empty()).then(|| all.join("; "))
}

struct Held {
    nonce: String,
    /// The time it stops being accepted.
    until: i64,
    /// The nonce is an app link's (DASH-SHELL-OWN-002).
    app: bool,
}

struct Nonces {
    /// Oldest first.
    held: VecDeque<Held>,
    /// The most recent nonces whose link `/unlock` answered with a cookie, newest last; bounded.
    redeemed: VecDeque<String>,
    base: Option<String>,
}

/// Which kind of link a consumed nonce was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// A link `POST /unlock/link`, the start's terminal line or the caller's request for an ordinary link made.
    Ordinary,
    /// A link the program that runs the server asked for in process (DASH-SHELL-OWN-002, DSRV-EMB-025).
    App,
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

    /// A fresh nonce of an ordinary link.
    pub fn issue(&self) -> Result<String, getrandom::Error> {
        self.issue_until().map(|(n, _)| n)
    }

    /// A fresh nonce of an ordinary link and the time, in epoch milliseconds, at which it stops being accepted (DASH-SHELL-UNL-006).
    pub fn issue_until(&self) -> Result<(String, i64), getrandom::Error> {
        self.add(false)
    }

    /// A fresh nonce marked as an app link's (DASH-SHELL-OWN-002). Only the library's call for an app link reaches this
    /// (`Unlocker::app_link`, DSRV-EMB-025): no route does.
    // @spec DASH-SHELL-OWN-002
    pub fn issue_app(&self) -> Result<String, getrandom::Error> {
        self.add(true).map(|(n, _)| n)
    }

    fn add(&self, app: bool) -> Result<(String, i64), getrandom::Error> {
        let nonce = b64(&random::<32>()?);
        let until = (self.now)().saturating_add(self.ttl_ms);
        let mut s = lock(&self.state);
        s.held.push_back(Held {
            nonce: nonce.clone(),
            until,
            app,
        });
        while s.held.len() > self.max {
            s.held.pop_front();
        }
        Ok((nonce, until))
    }

    /// How many nonces are held, unused (expired ones count until they are replaced or consumed).
    pub fn unused(&self) -> usize {
        lock(&self.state).held.len()
    }

    /// True, once, for a nonce issued here within its lifetime; it is gone afterwards either way.
    pub fn consume(&self, nonce: Option<&str>) -> bool {
        self.consume_if(nonce, |_| true).is_some()
    }

    /// The kind of a nonce issued here within its lifetime, once: the nonce is gone afterwards, unless `take` refuses its kind, which
    /// leaves a nonce that is still good where it is (an app link opened where it can be answered with no cookie, DASH-SHELL-OWN-003).
    /// A nonce past its lifetime is gone whatever `take` would say.
    pub fn consume_if(
        &self,
        nonce: Option<&str>,
        take: impl FnOnce(LinkKind) -> bool,
    ) -> Option<LinkKind> {
        let n = nonce.filter(|n| !n.is_empty())?;
        let now = (self.now)();
        let mut s = lock(&self.state);
        let i = s
            .held
            .iter()
            .position(|h| same_bytes(h.nonce.as_bytes(), n.as_bytes()))?;
        let kind = if s.held[i].app {
            LinkKind::App
        } else {
            LinkKind::Ordinary
        };
        if now > s.held[i].until {
            s.held.remove(i);
            return None;
        }
        if !take(kind) {
            return None;
        }
        s.held.remove(i);
        Some(kind)
    }

    /// Records that the server answered `nonce`'s link with a session cookie or, for an app link, the owner cookie; only the most
    /// recent `REDEEMED_KEPT` are kept.
    pub fn mark_redeemed(&self, nonce: &str) {
        let mut s = lock(&self.state);
        s.redeemed.push_back(nonce.to_string());
        while s.redeemed.len() > REDEEMED_KEPT {
            s.redeemed.pop_front();
        }
    }

    /// Whether `/unlock` answered `nonce`'s link with a cookie (`mark_redeemed`): true from then on (for the most recent
    /// `REDEEMED_KEPT` nonces), false for one that is unused, expired, revoked, refused a cookie or unknown.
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
            .retain(|h| !same_bytes(h.nonce.as_bytes(), nonce.as_bytes()));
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
<p>Get a new one: in the cohost app's window, or in a browser that is already unlocked, open Access and choose "Unlock another browser". If the app runs without a window, start it again (<code>mise run app</code>): it prints a new link in its terminal.</p>
<p>If this browser is already unlocked, <a href="/">open the dashboard</a>.</p>
</body>
</html>
"##;

/// Where the gate reads the verifier and the session key from: the open settings store, or, in config recovery mode, which has no open
/// store, a read-only look at the store file and the session key its handler read while the stored settings alone were invalid
/// (DSRV-RCV-005), or, in setup mode, nowhere: no bearer and no session cookie counts there, so the owner session alone passes
/// (DASH-HOST-SETUP-009).
enum Backing {
    Store(Arc<Mutex<Store>>),
    Recovery {
        data_dir: PathBuf,
        session: SessionCell,
    },
    Setup,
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

/// What the one gate checks against (DASH-SRV-CTRL-011): the settings store's token verifier and its session key, and the owner key
/// of the run.
pub struct Gate {
    backing: Backing,
    checker: Arc<BearerChecker>,
    owner: OwnerKey,
}

impl Gate {
    /// The gate over the open store; `owner` is the run's owner key, which the caller names (DSRV-OWN-001).
    pub fn new(store: Arc<Mutex<Store>>, owner: OwnerKey) -> Self {
        Gate {
            backing: Backing::Store(store),
            checker: Arc::new(BearerChecker::new()),
            owner,
        }
    }

    /// The gate of config recovery mode over the store file under `data_dir`, read through the store's read-only peek whatever else is
    /// wrong with the store; its session key is the one `session` holds (DSRV-RCV-005), and `owner` is the run's owner key.
    pub fn for_recovery(data_dir: PathBuf, session: SessionCell, owner: OwnerKey) -> Self {
        Gate {
            backing: Backing::Recovery { data_dir, session },
            checker: Arc::new(BearerChecker::new()),
            owner,
        }
    }

    /// The gate of setup mode: the owner session alone passes it. It reads no verifier and no session key, so a bearer is refused
    /// without a check, even once the setup screen has set a token, and no session cookie counts (DASH-HOST-SETUP-009).
    // @spec DASH-SRV-CTRL-011, DASH-HOST-SETUP-009
    pub fn for_setup(owner: OwnerKey) -> Self {
        Gate {
            backing: Backing::Setup,
            checker: Arc::new(BearerChecker::new()),
            owner,
        }
    }

    /// The owner key this gate judges an owner session by.
    pub fn owner_key(&self) -> &OwnerKey {
        &self.owner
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
            // Setup mode checks no bearer: nothing is read and no check is submitted.
            Backing::Setup => return Ok(BearerResult::Bad),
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

    /// Drops what the gate holds of the token that was just replaced (DSRV-OWN-006): the bearers the checker remembered, and, in config
    /// recovery mode, the session key its handler read. The open store drops its own session key when it sets a token.
    // @spec DSRV-OWN-006
    pub fn forget(&self) {
        self.checker.forget();
        if let Backing::Recovery { session, .. } = &self.backing {
            session.set(None);
        }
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
            Backing::Setup => None,
        }
    }

    /// True when the request carries a valid session cookie, whatever its method and `Origin`.
    pub async fn has_session(&self, headers: &HeaderMap) -> bool {
        let cookie = session_cookie(cookie_text(headers).as_deref());
        session_valid(self.session_key().await.as_ref(), cookie.as_deref())
    }

    /// True when the request is an owner request (DASH-SHELL-OWN-004). It reads no store and checks no bearer.
    pub fn is_owner(&self, asked: &Asked<'_>) -> bool {
        owner_request(asked, &self.owner)
    }

    /// What the request is (DSRV-OWN-003): the one classification of DASH-SRV-CTRL-011 over the store and the owner key.
    pub async fn classify(&self, asked: &Asked<'_>) -> Result<Judged, StoreError> {
        classify(
            asked,
            &self.owner,
            |t| async move { self.verify(&t).await },
            || self.session_key(),
        )
        .await
    }

    /// Whether the request passes the gate, as the bearer check words it: `Ok` for a session, a bearer or the owner session.
    pub async fn authorized(&self, asked: &Asked<'_>) -> Result<BearerResult, StoreError> {
        Ok(match self.classify(asked).await? {
            Judged::Busy => BearerResult::Busy,
            Judged::Is(caller) if admits(Tier::Gate, caller) => BearerResult::Ok,
            Judged::Is(_) => BearerResult::Bad,
        })
    }
}

/// What a request is to the gate (DSRV-OWN-003).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// It carries nothing that counts: no accepted bearer, no valid cookie that its method and `Origin` let count.
    Nothing,
    /// A valid session cookie (DASH-SHELL-UNL-005).
    Session,
    /// `Authorization: Bearer <token>` with a token the store's verifier accepts.
    Bearer,
    /// An owner request (DASH-SHELL-OWN-004).
    Owner,
}

/// The gate's answer about a request: what it is, or that its bearer was not checked because too many checks wait (STORE-TOK-003).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judged {
    Is(Caller),
    Busy,
}

/// How strict a route is (DASH-SRV-CTRL-011).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// The gate: a session, a bearer or the owner session.
    Gate,
    /// `POST /access/token`: a bearer or the owner session, never a session cookie alone (DASH-SHELL-ACC-013).
    Token,
    /// The owner-only routes: the owner session alone (DASH-SHELL-OWN-005).
    Owner,
}

/// Whether a route of `tier` answers `caller`: every tier is this one comparison, so no route compares a cookie or a token itself
/// (DSRV-OWN-003).
// @spec DSRV-OWN-003, DASH-SRV-CTRL-011
pub fn admits(tier: Tier, caller: Caller) -> bool {
    match tier {
        Tier::Gate => caller != Caller::Nothing,
        Tier::Token => matches!(caller, Caller::Bearer | Caller::Owner),
        Tier::Owner => caller == Caller::Owner,
    }
}

/// Whether a cookie counts on this request (DASH-SRV-CTRL-011): on a request that changes state only with an `Origin` that names its
/// own `Host`, on a read with no `Origin` or that one.
fn cookie_counts(asked: &Asked<'_>) -> bool {
    match origin_text(asked.headers) {
        None => !is_state_changing(asked.method.as_str()),
        Some(origin) => origin_allowed(&origin, host_text(asked.headers).as_deref()),
    }
}

/// Whether the request is an owner request (DASH-SHELL-OWN-004): from a local peer on a listener the owner session counts on, with a
/// valid `cohost_owner` cookie, no `Authorization` header, and the `Origin` rule of a cookie.
// @spec DASH-SHELL-OWN-004
pub fn owner_request(asked: &Asked<'_>, owner: &OwnerKey) -> bool {
    asked.local
        && !asked.headers.contains_key(AUTHORIZATION)
        && cookie_counts(asked)
        && owner_session_valid(
            owner,
            owner_cookie(cookie_text(asked.headers).as_deref()).as_deref(),
        )
}

/// The one decision every control-token gate makes (DASH-SRV-CTRL-011), over a verifier, a session key and the owner key: what the
/// request is.
///
/// A request that carries `Authorization` is judged by that header alone: a bearer when the verifier accepts `Bearer <token>`, `Busy`
/// when too many checks wait, nothing otherwise. One without it is the owner's when it is an owner request, and else a session on a
/// valid session cookie whose request names its own origin (or, for a read, names none). Nothing else lifts the gate: not a loopback
/// bind, and not a loopback peer, which without the owner cookie is nothing.
// @spec DASH-SRV-CTRL-011, DASH-SHELL-OWN-004, DSRV-OWN-003
pub async fn classify<E, V, VF, K, KF>(
    asked: &Asked<'_>,
    owner: &OwnerKey,
    verify: V,
    session_key: K,
) -> Result<Judged, E>
where
    V: FnOnce(String) -> VF,
    VF: Future<Output = Result<BearerResult, E>>,
    K: FnOnce() -> KF,
    KF: Future<Output = Option<Key>>,
{
    if let Some(auth) = asked.headers.get(AUTHORIZATION) {
        let mut token = None;
        let judged = bearer_ok(Some(&latin1(auth)), |t| {
            token = Some(t.to_string());
            BearerResult::Ok
        });
        let result = match (judged, token) {
            (BearerResult::Ok, Some(t)) => verify(t).await?,
            (other, _) => other,
        };
        return Ok(match result {
            BearerResult::Ok => Judged::Is(Caller::Bearer),
            BearerResult::Busy => Judged::Busy,
            BearerResult::Bad => Judged::Is(Caller::Nothing),
        });
    }
    if owner_request(asked, owner) {
        return Ok(Judged::Is(Caller::Owner));
    }
    if !cookie_counts(asked) {
        return Ok(Judged::Is(Caller::Nothing));
    }
    let cookie = session_cookie(cookie_text(asked.headers).as_deref());
    Ok(Judged::Is(
        if session_valid(session_key().await.as_ref(), cookie.as_deref()) {
            Caller::Session
        } else {
            Caller::Nothing
        },
    ))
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

/// What the owner-only routes answer any request but the owner's (DASH-SHELL-OWN-005): 403, no challenge, nothing performed.
pub const OWNER_ONLY_DETAIL: &str =
    "this is done in the cohost app's window, on the machine cohost runs on";

/// The refusal of an owner-only route (DASH-SHELL-OWN-005): 403 `{ok: false, detail}` with `cache-control: no-store` and no
/// `www-authenticate`.
pub fn owner_only() -> Response {
    let body = serde_json::json!({"ok": false, "detail": OWNER_ONLY_DETAIL}).to_string();
    with_headers(
        StatusCode::FORBIDDEN,
        &[
            ("content-type", "application/json"),
            ("cache-control", "no-store"),
        ],
        Body::from(body),
    )
}

/// Runs the gate: `Ok(None)` when the request may go on, otherwise the refusal to answer.
pub async fn pass(gate: &Gate, asked: &Asked<'_>, json: bool) -> Result<Option<Response>, Fail> {
    pass_tier(gate, asked, Tier::Gate, json).await
}

/// Runs a route's tier (DASH-SRV-CTRL-011, DSRV-OWN-003): `Ok(None)` when the request may go on, otherwise the refusal to answer, the
/// gate's 401 or 429 for the gate and `POST /access/token`, and the 403 of DASH-SHELL-OWN-005 for an owner-only route. An owner-only
/// route is decided by the owner session alone: no bearer is checked for it, so nothing a request carries costs a token check there.
// @spec DASH-SRV-CTRL-011, DSRV-OWN-003, DASH-SHELL-OWN-004, DASH-SHELL-OWN-005
pub async fn pass_tier(
    gate: &Gate,
    asked: &Asked<'_>,
    tier: Tier,
    json: bool,
) -> Result<Option<Response>, Fail> {
    if tier == Tier::Owner {
        let caller = if gate.is_owner(asked) {
            Caller::Owner
        } else {
            Caller::Nothing
        };
        return Ok((!admits(tier, caller)).then(owner_only));
    }
    match gate.classify(asked).await {
        Ok(Judged::Is(caller)) if admits(tier, caller) => Ok(None),
        Ok(judged) => Ok(Some(unauthorized(json, judged == Judged::Busy))),
        Err(e) => Err(Fail::Error(format!("StoreError: {}", e.message))),
    }
}

fn session_set_cookie(value: &str, max_age: u64) -> String {
    format!("{SESSION_COOKIE}={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}")
}

/// The owner cookie (DASH-SHELL-OWN-003): a session cookie of the browser, with no `Max-Age`, since the owner session ends with the
/// process that made it; no `Secure`, since the dashboard serves plain HTTP.
fn owner_set_cookie(value: &str) -> String {
    format!("{OWNER_COOKIE}={value}; HttpOnly; SameSite=Strict; Path=/")
}

fn redirect_home(cookies: &[String]) -> Result<Response, Fail> {
    let mut r = with_headers(
        StatusCode::SEE_OTHER,
        &[
            ("location", "/"),
            ("cache-control", "no-store"),
            ("referrer-policy", "no-referrer"),
        ],
        Body::empty(),
    );
    for c in cookies {
        let v = HeaderValue::from_str(c).map_err(|e| Fail::Error(e.to_string()))?;
        r.headers_mut().append(SET_COOKIE, v);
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

fn bad_link() -> Response {
    with_headers(
        StatusCode::BAD_REQUEST,
        &[
            ("content-type", "text/html; charset=utf-8"),
            ("cache-control", "no-store"),
            ("referrer-policy", "no-referrer"),
        ],
        Body::from(BAD_LINK_PAGE),
    )
}

/// `GET /unlock?n=<nonce>` (DASH-SHELL-UNL-003, DASH-SHELL-UNL-004, DASH-SHELL-OWN-003).
///
/// An ordinary link gives the session cookie. An app link gives the owner cookie to a local peer, with the session cookie where the
/// mode can make a session; to any other peer it is an ordinary link where a session can be made, and where none can it is the
/// bad-link page and the nonce is left unused, so the app's own window or terminal line still works.
async fn open_link(
    gate: &Gate,
    links: &UnlockLinks,
    asked: &Asked<'_>,
    target: &Target,
) -> Result<Response, Fail> {
    let nonce = target.param("n");
    let key = gate.session_key().await;
    let local = asked.local;
    let kind = links.consume_if(nonce, |kind| match kind {
        LinkKind::Ordinary => true,
        LinkKind::App => local || key.is_some(),
    });
    let Some(kind) = kind else {
        // The browser the link already unlocked may open it again (a second click on the terminal line, a restored tab): it goes on
        // to its unlocked dashboard, keeping the session it holds.
        if gate.has_session(asked.headers).await {
            return redirect_home(&[]);
        }
        return Ok(bad_link());
    };
    let random = |e: getrandom::Error| Fail::Error(format!("Error: {e}"));
    let mut cookies = Vec::new();
    if kind == LinkKind::App && local {
        let owner = new_owner_session(gate.owner_key()).map_err(random)?;
        cookies.push(owner_set_cookie(&owner));
    }
    if let Some(key) = &key {
        let session = new_session(key).map_err(random)?;
        cookies.push(session_set_cookie(&session, SESSION_MAX_AGE));
    }
    if cookies.is_empty() {
        // An ordinary link in a mode that can make no session: it is used up and gives nothing.
        return Ok(bad_link());
    }
    if let Some(n) = nonce {
        links.mark_redeemed(n);
    }
    redirect_home(&cookies)
}

/// `GET /unlock?n=`, `POST /unlock/link` and `POST /unlock/forget`. `None` for any other request.
// @spec DASH-SHELL-UNL-003, DASH-SHELL-UNL-004, DASH-SHELL-UNL-006, DASH-SHELL-UNL-008, DASH-SHELL-OWN-002, DASH-SHELL-OWN-003
pub async fn handle_unlock(
    gate: &Gate,
    links: &UnlockLinks,
    asked: &Asked<'_>,
    target: &Target,
) -> Option<Result<Response, Fail>> {
    let (method, headers) = (asked.method, asked.headers);
    match (method.as_str(), target.path.as_str()) {
        ("GET", "/unlock") => Some(open_link(gate, links, asked, target).await),
        ("POST", "/unlock/link") => {
            // The one gate: the token, the session cookie of an unlocked browser minting a link for another, or the owner session
            // (DASH-SRV-CTRL-011). Whoever asks, the link is an ordinary one: no route makes an app link (DASH-SHELL-OWN-002).
            match pass(gate, asked, true).await {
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
            let (nonce, until) = match links.issue_until() {
                Ok(n) => n,
                Err(e) => return Some(Err(Fail::Error(format!("Error: {e}")))),
            };
            let url = unlock_url(&base, &nonce);
            Some(Ok(json_ok(
                serde_json::json!({"ok": true, "url": url, "expiresAt": until}),
            )))
        }
        // Removing access needs no credential; the Host and Origin checks in front of the handler keep another site from sending it.
        ("POST", "/unlock/forget") => {
            let mut r = with_headers(
                StatusCode::NO_CONTENT,
                &[("cache-control", "no-store")],
                Body::empty(),
            );
            for cookie in [
                "cohost_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
                "cohost_owner=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
            ] {
                r.headers_mut()
                    .append(SET_COOKIE, HeaderValue::from_static(cookie));
            }
            Some(Ok(r))
        }
        _ => None,
    }
}
