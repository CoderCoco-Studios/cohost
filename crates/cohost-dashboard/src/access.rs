//! The gate and the unlock routes (DASH-SRV-CTRL-011, DASH-SHELL-UNL-002 to -008): the one function that decides every
//! control-token gate, the session cookie, the unlock nonces and their three routes.
use crate::guards::Target;
use crate::routes::{App, Fail};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use cohost_store::error::StoreError;
use cohost_store::keys::Key;
use cohost_store::store::Store;
use cohost_store::token::{BearerChecker, BearerResult};
use std::future::Future;
use std::sync::{Arc, Mutex};

/// The session cookie the unlock link sets (DASH-SHELL-UNL-003).
pub const SESSION_COOKIE: &str = "cohost_session";
/// 90 days: a new link is one `mise run dashboard:unlock` away.
pub const SESSION_MAX_AGE: u64 = 7_776_000;

/// A new session cookie value, `<id>.<mac>` under the session key (DASH-SHELL-UNL-005). Nothing is stored: the MAC alone makes it
/// valid.
// @spec DASH-SHELL-UNL-005
pub fn new_session(_key: &Key) -> String {
    todo!()
}

/// True when `value` is a session made under `key`, compared in constant time (DASH-SHELL-UNL-005); false with no key.
// @spec DASH-SHELL-UNL-005
pub fn session_valid(_key: Option<&Key>, _value: Option<&str>) -> bool {
    todo!()
}

/// The value of the session cookie in the text of a `Cookie` header, or `None`.
pub fn session_cookie(_header: Option<&str>) -> Option<String> {
    todo!()
}

/// The nonces of the unlock link: 32 random bytes each, accepted once within 10 minutes, at most 16 unused (DASH-SHELL-UNL-002).
// @spec DASH-SHELL-UNL-002
pub struct UnlockLinks {}

impl UnlockLinks {
    pub fn new() -> Self {
        todo!()
    }

    /// Links on `now`, a wall clock in milliseconds, so time the machine spent suspended counts too.
    pub fn with_clock(_now: Arc<dyn Fn() -> i64 + Send + Sync>, _ttl_ms: i64, _max: usize) -> Self {
        todo!()
    }

    /// A fresh nonce.
    pub fn issue(&self) -> String {
        todo!()
    }

    /// True, once, for a nonce issued here within its lifetime; it is gone afterwards either way.
    pub fn consume(&self, _nonce: Option<&str>) -> bool {
        todo!()
    }

    /// The full-surface address and port links name, set once the listener is bound (DASH-SHELL-UNL-001, DASH-SHELL-UNL-006).
    pub fn set_base(&self, _base: String) {
        todo!()
    }

    pub fn base(&self) -> Option<String> {
        todo!()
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
pub fn unlock_base(_bind: &str, _port: u16) -> String {
    todo!()
}

/// The unlock link of DASH-SHELL-UNL-001.
pub fn unlock_url(_base: &str, _nonce: &str) -> String {
    todo!()
}

/// The terminal line of DASH-SHELL-UNL-001.
pub fn unlock_line(_base: &str, _nonce: &str) -> String {
    todo!()
}

/// The answer to a link that is not valid (DASH-SHELL-UNL-004): static, the same bytes for every request.
pub const BAD_LINK_PAGE: &str = "";

/// What the one gate checks against (DASH-SRV-CTRL-011): the settings store's token verifier and its session key.
pub struct Gate {
    _store: Arc<Mutex<Store>>,
    _checker: Arc<BearerChecker>,
}

impl Gate {
    pub fn new(_store: Arc<Mutex<Store>>) -> Self {
        todo!()
    }

    /// Checks a presented bearer value (DSRV-LAY-005).
    pub async fn verify(&self, _token: &str) -> Result<BearerResult, StoreError> {
        todo!()
    }

    /// The store's session key, `None` when none can be read.
    pub async fn session_key(&self) -> Option<Key> {
        todo!()
    }

    /// True when the request carries a valid session cookie, whatever its method and `Origin`.
    pub async fn has_session(&self, _headers: &HeaderMap) -> bool {
        todo!()
    }

    /// The one decision of DASH-SRV-CTRL-011 over the store.
    pub async fn authorized(
        &self,
        _method: &Method,
        _headers: &HeaderMap,
    ) -> Result<BearerResult, StoreError> {
        todo!()
    }
}

/// The one decision every control-token gate makes (DASH-SRV-CTRL-011), over a verifier and a session key.
// @spec DASH-SRV-CTRL-011
pub async fn authorize<E, V, VF, K, KF>(
    _method: &Method,
    _headers: &HeaderMap,
    _verify: V,
    _session_key: K,
) -> Result<BearerResult, E>
where
    V: FnOnce(String) -> VF,
    VF: Future<Output = Result<BearerResult, E>>,
    K: FnOnce() -> KF,
    KF: Future<Output = Option<Key>>,
{
    todo!()
}

/// The gate's refusal: 401 with `www-authenticate: Bearer`, or, when the check was not run because too many wait, 429 with
/// `retry-after: 1` (STORE-TOK-003); as JSON `{ok: false, detail}` or, for the plain routes, as text.
pub fn unauthorized(_json: bool, _busy: bool) -> Response {
    todo!()
}

/// Runs the gate: `Ok(None)` when the request may go on, otherwise the refusal to answer.
pub async fn pass(
    _gate: &Gate,
    _method: &Method,
    _headers: &HeaderMap,
    _json: bool,
) -> Result<Option<Response>, Fail> {
    todo!()
}

/// `GET /unlock?n=`, `POST /unlock/link` and `POST /unlock/forget`. `None` for any other request.
// @spec DASH-SHELL-UNL-003, DASH-SHELL-UNL-004, DASH-SHELL-UNL-006, DASH-SHELL-UNL-008
pub async fn handle_unlock(
    _app: &App,
    _method: &Method,
    _headers: &HeaderMap,
    _target: &Target,
) -> Option<Result<Response, Fail>> {
    todo!()
}
