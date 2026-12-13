//! The control token (STORE-TOK-001 to -004) and the units' state keys (STORE-STATE-001): the scrypt verifier, the bearer check with its
//! one-at-a-time gate, the session key and the ears listener key.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::StoreError;
use crate::keys::Key;
use crate::store::{Store, Vault, bump, meta_get, meta_set, revision_of};

/// The shortest control token the store accepts, after trimming (control-plane CTRL-CONFIG-001).
pub const MIN_TOKEN_LENGTH: usize = 32;

/// The scrypt parameters of the token verifier.
const SCRYPT_LOG_N: u8 = 15;
const SCRYPT_N: u64 = 1 << SCRYPT_LOG_N;
const SCRYPT_R: u32 = 8;
const SCRYPT_P: u32 = 1;
/// The memory the verifier records as `maxmem`, 64 MiB (STORE-TOK-002): the bound a check holds a stored verifier to (STORE-TOK-003).
const SCRYPT_MAXMEM: u64 = 64 * 1024 * 1024;

/// The scrypt parameters of the token verifier as JSON (`N`, `r`, `p`, `maxmem`).
#[allow(non_snake_case)]
pub fn TOKEN_SCRYPT_PARAMS() -> Value {
    json!({"N": SCRYPT_N, "r": SCRYPT_R, "p": SCRYPT_P, "maxmem": SCRYPT_MAXMEM})
}

/// The label the ears listener key is an HMAC of (control-plane CTRL-RUNTIME-017).
pub const EARS_LISTENER_LABEL: &str = "cohost/ears-listener/v1";

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// `meta.token_verifier` (STORE-TOK-002).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenVerifier {
    pub n: u64,
    pub r: u32,
    pub p: u32,
    pub maxmem: u64,
    pub salt: String,
    pub hash: String,
}

impl TokenVerifier {
    /// The JSON text `meta.token_verifier` holds: `{alg, N, r, p, maxmem, salt, hash}`.
    pub fn to_json(&self) -> String {
        json!({"alg": "scrypt", "N": self.n, "r": self.r, "p": self.p, "maxmem": self.maxmem, "salt": self.salt, "hash": self.hash})
            .to_string()
    }
}

pub(crate) fn scrypt_hash(
    value: &str,
    salt: &[u8],
    n: u64,
    r: u32,
    p: u32,
) -> Result<Vec<u8>, StoreError> {
    if !n.is_power_of_two() || n < 2 {
        return Err(StoreError::new(
            "usage",
            "the verifier's scrypt cost is not a power of two",
        ));
    }
    let params = scrypt::Params::new(n.trailing_zeros() as u8, r, p).map_err(|e| {
        StoreError::new(
            "usage",
            format!("the verifier's scrypt parameters are refused: {e}"),
        )
    })?;
    let mut out = vec![0u8; 32];
    scrypt::scrypt(value.as_bytes(), salt, &params, &mut out)
        .map_err(|e| StoreError::new("usage", format!("scrypt failed: {e}")))?;
    Ok(out)
}

/// A new control token: 32 random bytes in base64url, 43 characters (STORE-TOK-001).
// @spec STORE-TOK-001
pub fn generate_token() -> Result<String, StoreError> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| StoreError::new("io", format!("no randomness: {e}")))?;
    Ok(b64(&b))
}

/// The verifier of `token` (already trimmed) with the given salt.
pub fn make_verifier_with_salt(token: &str, salt: &[u8]) -> Result<TokenVerifier, StoreError> {
    let hash = scrypt_hash(token, salt, SCRYPT_N, SCRYPT_R, SCRYPT_P)?;
    Ok(TokenVerifier {
        n: SCRYPT_N,
        r: SCRYPT_R,
        p: SCRYPT_P,
        maxmem: SCRYPT_MAXMEM,
        salt: b64(salt),
        hash: b64(&hash),
    })
}

/// The verifier of `token` (already trimmed) with a new 16-byte salt (STORE-TOK-002).
// @spec STORE-TOK-002
pub fn make_verifier(token: &str) -> Result<TokenVerifier, StoreError> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| StoreError::new("io", format!("no randomness: {e}")))?;
    make_verifier_with_salt(token, &salt)
}

/// The verifier `meta.token_verifier` holds, or `None` when the text is not one.
pub fn parse_verifier(text: Option<&str>) -> Option<TokenVerifier> {
    let v: Value = serde_json::from_str(text?).ok()?;
    if v.get("alg")?.as_str()? != "scrypt" {
        return None;
    }
    let whole = |k: &str| v.get(k)?.as_u64().filter(|n| *n > 0);
    Some(TokenVerifier {
        n: whole("N")?,
        r: u32::try_from(whole("r")?).ok()?,
        p: u32::try_from(whole("p")?).ok()?,
        maxmem: v
            .get("maxmem")
            .and_then(Value::as_u64)
            .unwrap_or(SCRYPT_MAXMEM),
        salt: v.get("salt")?.as_str()?.to_string(),
        hash: v.get("hash")?.as_str()?.to_string(),
    })
}

/// The ears listener key: HMAC-SHA256 keyed with the trimmed token of `EARS_LISTENER_LABEL`, 64 lowercase hex (CTRL-RUNTIME-017).
// @spec STORE-TOK-002
pub fn ears_listener_key(token: &str) -> String {
    let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(token.trim().as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(EARS_LISTENER_LABEL.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// What a bearer check answers: verified, refused, or not run because too many checks are waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BearerResult {
    Ok,
    Bad,
    Busy,
}

#[derive(Default)]
struct Gate {
    running: bool,
    waiting: usize,
    /// Slots handed straight to a waiter, so a newcomer never slips in between.
    handed: usize,
    remembered: Vec<String>,
    remembered_for: Option<String>,
}

/// Whether scrypt's memory for these parameters (128·r·(N + p + 2) bytes) is within the stated `maxmem`.
fn within_maxmem(n: u64, r: u32, p: u32) -> bool {
    128u128 * u128::from(r) * (u128::from(n) + u128::from(p) + 2) <= u128::from(SCRYPT_MAXMEM)
}

/// What a submitted check's answer is handed to.
type Answer = Box<dyn FnOnce(Result<BearerResult, StoreError>) + Send>;

/// A check admitted by `BearerChecker::submit`, waiting for the checker's thread.
struct Admitted {
    verifier: Option<String>,
    value: String,
    answer: Answer,
}

/// The line of submitted checks and the thread that runs them.
#[derive(Default)]
struct Line {
    waiting: VecDeque<Admitted>,
    /// The thread took a check and has not finished it.
    computing: bool,
    /// The thread exists and will look at the line again.
    alive: bool,
    stopped: bool,
    thread: Option<JoinHandle<()>>,
}

/// Checks presented bearer values against the verifier (STORE-TOK-003): scrypt with the stored parameters, compared in constant time;
/// one computation at a time with at most four waiting, a fifth answered `Busy` at once. It remembers the SHA-256 of up to four values
/// that verified against the current verifier, which then skip scrypt, and forgets them when the verifier changes.
///
/// `check` computes on the calling thread and blocks it while it waits its turn. `submit` never blocks: its checks run in the order they
/// were admitted on one thread of the checker's own (STORE-TOK-006). A checker is used through one of the two.
pub struct BearerChecker {
    gate: Mutex<Gate>,
    turn: Condvar,
    computed: AtomicUsize,
    line: Mutex<Line>,
}

impl Default for BearerChecker {
    fn default() -> Self {
        Self::new()
    }
}

impl BearerChecker {
    pub const MAX_WAITING: usize = 4;
    pub const MAX_REMEMBERED: usize = 4;

    pub fn new() -> Self {
        Self {
            gate: Mutex::new(Gate::default()),
            turn: Condvar::new(),
            computed: AtomicUsize::new(0),
            line: Mutex::new(Line::default()),
        }
    }

    /// How many scrypt computations this checker ran.
    pub fn computed(&self) -> usize {
        self.computed.load(Ordering::SeqCst)
    }

    fn lock(&self) -> MutexGuard<'_, Gate> {
        self.gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn line(&self) -> MutexGuard<'_, Line> {
        self.line
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether the checker's thread exists: it does from the first admitted check until no admitted check is left.
    pub fn working(&self) -> bool {
        self.line().alive
    }

    /// What a check answers without computing: `Bad` for a value that cannot verify, `Ok` for a remembered one.
    fn known(&self, verifier_text: Option<&str>, value: &str) -> Option<BearerResult> {
        let Some(v) = parse_verifier(verifier_text) else {
            return Some(BearerResult::Bad);
        };
        if value.is_empty() || !within_maxmem(v.n, v.r, v.p) {
            return Some(BearerResult::Bad);
        }
        let digest = hex::encode(Sha256::digest(value.as_bytes()));
        let g = self.lock();
        (g.remembered_for.as_deref() == verifier_text && g.remembered.contains(&digest))
            .then_some(BearerResult::Ok)
    }

    /// Checks `value` against the stored verifier text without blocking the caller, and hands the answer to `answer` exactly once
    /// (STORE-TOK-006). A value that cannot verify or was remembered, and a check that finds one running and four waiting (`Busy`),
    /// are answered before this returns, on the calling thread. Any other is admitted and answered from the checker's own thread, which
    /// runs the admitted checks one at a time in the order they were admitted, starts with the first of them and ends when none is
    /// left. A check that panics is answered as an `internal` error, and one made after `stop` as `closed`.
    // @spec STORE-TOK-006, STORE-TOK-003
    pub fn submit(
        self: &Arc<Self>,
        verifier_text: Option<String>,
        value: String,
        answer: impl FnOnce(Result<BearerResult, StoreError>) + Send + 'static,
    ) {
        if let Some(known) = self.known(verifier_text.as_deref(), &value) {
            return answer(Ok(known));
        }
        // A refusal is decided with the line locked and answered with it released.
        let refusal = {
            let mut line = self.line();
            let refusal = if line.stopped {
                Some(Err(stopped()))
            } else if line.waiting.len() + usize::from(line.computing) > Self::MAX_WAITING {
                Some(Ok(BearerResult::Busy))
            } else if line.alive {
                None
            } else {
                let me = self.clone();
                match std::thread::Builder::new()
                    .name("cohost-bearer-check".into())
                    .spawn(move || me.work())
                {
                    Ok(thread) => {
                        line.alive = true;
                        line.thread = Some(thread);
                        None
                    }
                    Err(e) => Some(Err(StoreError::new(
                        "io",
                        format!("the bearer check's thread could not be started: {e}"),
                    ))),
                }
            };
            match refusal {
                Some(refusal) => refusal,
                None => {
                    line.waiting.push_back(Admitted {
                        verifier: verifier_text,
                        value,
                        answer: Box::new(answer),
                    });
                    return;
                }
            }
        };
        answer(refusal);
    }

    /// The checker's thread: it takes the admitted checks in order and ends when none is left.
    fn work(self: Arc<Self>) {
        loop {
            let next = {
                let mut line = self.line();
                match line.waiting.pop_front() {
                    Some(next) => {
                        line.computing = true;
                        next
                    }
                    None => {
                        line.alive = false;
                        return;
                    }
                }
            };
            let result = catch_unwind(AssertUnwindSafe(|| {
                self.check(next.verifier.as_deref(), &next.value)
            }))
            .map_err(|_| StoreError::new("internal", "the bearer check panicked"));
            self.line().computing = false;
            // A receiver that panics has taken its answer; the thread goes on to the next check.
            let answer = next.answer;
            let _ = catch_unwind(AssertUnwindSafe(move || answer(result)));
        }
    }

    /// Forgets every value that verified: the next check of each computes again. For the program that has just set a new token, so
    /// nothing it remembered stands in for the replaced verifier (STORE-TOK-003).
    // @spec STORE-TOK-003
    pub fn forget(&self) {
        let mut g = self.lock();
        g.remembered.clear();
        g.remembered_for = None;
    }

    /// Ends the checker for good: the checks still waiting are answered `closed` without being computed, the one being computed is
    /// answered as it ends, and this returns when the thread has ended. A later `submit` is answered `closed`. It is for the owner
    /// whose environment is going away (a Node environment being torn down), and is not called from an answer.
    // @spec STORE-TOK-006
    pub fn stop(&self) {
        let (waiting, thread) = {
            let mut line = self.line();
            line.stopped = true;
            (std::mem::take(&mut line.waiting), line.thread.take())
        };
        for check in waiting {
            (check.answer)(Err(stopped()));
        }
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }

    /// Checks `value` against the stored verifier text.
    // @spec STORE-TOK-003
    pub fn check(&self, verifier_text: Option<&str>, value: &str) -> BearerResult {
        let Some(v) = parse_verifier(verifier_text) else {
            return BearerResult::Bad;
        };
        if value.is_empty() || !within_maxmem(v.n, v.r, v.p) {
            // A verifier asking for more than the stated memory is refused without computing: it is read from a file anyone who can
            // write the store could change.
            return BearerResult::Bad;
        }
        let digest = hex::encode(Sha256::digest(value.as_bytes()));
        {
            let mut g = self.lock();
            if g.remembered_for.as_deref() != verifier_text {
                g.remembered.clear();
                g.remembered_for = verifier_text.map(str::to_string);
            }
            if g.remembered.contains(&digest) {
                return BearerResult::Ok;
            }
            if g.running {
                if g.waiting >= Self::MAX_WAITING {
                    return BearerResult::Busy;
                }
                g.waiting += 1;
                while g.handed == 0 {
                    g = self
                        .turn
                        .wait(g)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
                g.handed -= 1;
                g.waiting -= 1;
            }
            g.running = true;
        }
        self.computed.fetch_add(1, Ordering::SeqCst);
        // Releases the slot even when the computation panics, so a failure never leaves every later check waiting.
        struct Slot<'a>(&'a BearerChecker, Option<String>, String, bool);
        impl Drop for Slot<'_> {
            fn drop(&mut self) {
                let mut g = self.0.lock();
                if self.3 && g.remembered_for == self.1 {
                    let digest = std::mem::take(&mut self.2);
                    g.remembered.retain(|d| d != &digest);
                    g.remembered.insert(0, digest);
                    g.remembered.truncate(BearerChecker::MAX_REMEMBERED);
                }
                if g.waiting > g.handed {
                    g.handed += 1;
                    self.0.turn.notify_all();
                } else {
                    g.running = false;
                }
            }
        }
        let mut slot = Slot(self, verifier_text.map(str::to_string), digest, false);
        let verified = b64_decode(&v.salt)
            .zip(b64_decode(&v.hash))
            .and_then(|(salt, want)| {
                scrypt_hash(value, &salt, v.n, v.r, v.p)
                    .ok()
                    .map(|got| constant_time_eq(&got, &want))
            })
            .unwrap_or(false);
        slot.3 = verified;
        drop(slot);
        if verified {
            BearerResult::Ok
        } else {
            BearerResult::Bad
        }
    }
}

fn stopped() -> StoreError {
    StoreError::new("closed", "the bearer checker is stopped")
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s).ok()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn key_of(plain: Vec<u8>, what: &str) -> Result<Key, StoreError> {
    Key::try_from(plain.as_slice()).map_err(|_| {
        StoreError::new(
            "damaged",
            format!("the settings store is damaged: {what} is not 32 bytes"),
        )
    })
}

/// The token a `set_token` sets: one the store generates and returns once, or one its caller gives (STORE-TOK-001).
#[derive(Clone, Copy)]
pub enum NewToken<'a> {
    Generated,
    Given(&'a str),
}

/// A token to set never prints: a `Given` one is the owner's.
impl std::fmt::Debug for NewToken<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NewToken::Generated => "NewToken::Generated",
            NewToken::Given(_) => "NewToken::Given(…)",
        })
    }
}

impl Store {
    /// The text of `meta.token_verifier`, which a `BearerChecker` checks against.
    pub fn verifier_text(&self) -> Result<Option<String>, StoreError> {
        meta_get(self.db.conn(), "token_verifier")
    }

    /// Whether the store holds a token verifier.
    pub fn has_verifier(&self) -> Result<bool, StoreError> {
        Ok(parse_verifier(self.verifier_text()?.as_deref()).is_some())
    }

    /// Sets the control token (STORE-TOK-001, STORE-TOK-002, STORE-TOK-008), the one operation for a first token and for a new one:
    /// in one transaction the scrypt verifier, a new session key and the ears listener key derived from the token, and nothing
    /// else: no credential, state key, setting or document changes, and the master key stays. The token itself is stored nowhere.
    /// `NewToken::Generated` sets 32 random bytes in base64url and returns them, the one time the store gives the token to anyone;
    /// `NewToken::Given` sets the caller's token, trimmed, returns nothing, and refuses one shorter than 32 characters with a
    /// message that never includes it, changing nothing.
    // @spec STORE-TOK-001, STORE-TOK-002, STORE-TOK-008
    pub fn set_token(&mut self, token: NewToken<'_>) -> Result<Option<String>, StoreError> {
        let (generated, given) = match token {
            NewToken::Generated => (Some(generate_token()?), None),
            NewToken::Given(given) => (None, Some(given.trim())),
        };
        let t = generated.as_deref().or(given).unwrap_or_default();
        if t.encode_utf16().count() < MIN_TOKEN_LENGTH {
            return Err(StoreError::new(
                "usage",
                format!(
                    "the control token must be at least {MIN_TOKEN_LENGTH} characters long (after trimming); nothing was changed"
                ),
            ));
        }
        self.vault().key()?;
        let verifier = make_verifier(t)?.to_json();
        let session = crate::keys::new_key()?;
        let listener = ears_listener_key(t);
        let (key, store_id, file) = (self.key, self.store_id.clone(), self.file.clone());
        self.immediate(|c| {
            let vault = Vault {
                key: key.as_ref(),
                problem: None,
                store_id: &store_id,
                file: &file,
            };
            meta_set(c, "token_verifier", &verifier)?;
            vault.put(c, "keys", "session", &session)?;
            vault.put(c, "keys", "ears-listener", listener.as_bytes())?;
            let r = revision_of(c)?;
            bump(c, r).map(|_| ())
        })?;
        // The session key this store read before is the replaced one: the next read takes the new one.
        self.session = None;
        Ok(generated)
    }

    /// Checks a presented bearer value (STORE-TOK-003). When it verifies while the store holds no ears listener key (after the
    /// credentials were discarded), the key is derived from it and stored.
    // @spec STORE-TOK-003
    pub fn check_bearer(
        &mut self,
        checker: &BearerChecker,
        value: &str,
    ) -> Result<BearerResult, StoreError> {
        let text = self.verifier_text()?;
        let result = checker.check(text.as_deref(), value);
        if result == BearerResult::Ok {
            self.adopt_listener_key(value)?;
        }
        Ok(result)
    }

    /// Stores the ears listener key derived from a verified bearer value when the store holds none.
    pub fn adopt_listener_key(&mut self, verified: &str) -> Result<(), StoreError> {
        let missing = self
            .db
            .conn()
            .query_row(
                "SELECT 1 FROM keys WHERE name = 'ears-listener'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_none();
        if !missing || self.key.is_none() {
            return Ok(());
        }
        let listener = ears_listener_key(verified);
        let (key, store_id, file) = (self.key, self.store_id.clone(), self.file.clone());
        self.immediate(|c| {
            Vault {
                key: key.as_ref(),
                problem: None,
                store_id: &store_id,
                file: &file,
            }
            .put(c, "keys", "ears-listener", listener.as_bytes())?;
            let r = revision_of(c)?;
            bump(c, r).map(|_| ())
        })
    }

    /// The session key (`keys.session`), read again when `meta.revision` changed since it was last read (STORE-TOK-004).
    // @spec STORE-TOK-004
    pub fn session_key(&mut self) -> Result<Option<Key>, StoreError> {
        let rev = self.revision()?;
        if let Some((at, key)) = &self.session
            && *at == rev
        {
            return Ok(*key);
        }
        let key = self
            .vault()
            .row(self.db.conn(), "keys", "session")?
            .map(|p| key_of(p, "keys.session"))
            .transpose()?;
        self.session = Some((rev, key));
        Ok(key)
    }

    /// The stored ears listener key (`keys.ears-listener`) as 64 lowercase hex, for the program that holds the store open, or
    /// `None` when none is stored: no token was ever set, or the credentials were reset (STORE-TOK-007). A read: it changes
    /// nothing and logs nothing.
    // @spec STORE-TOK-007
    pub fn ears_listener_key(&self) -> Result<Option<String>, StoreError> {
        Ok(self
            .vault()
            .row(self.db.conn(), "keys", "ears-listener")?
            .map(|p| String::from_utf8_lossy(&p).into_owned()))
    }

    /// The state key of `unit` (`keys.state:<unit>`, STORE-STATE-001): 32 bytes, created at random and stored encrypted when the store
    /// holds none, so a unit keeps the key across deliveries and its encrypted state files stay readable.
    // @spec STORE-STATE-001
    pub fn state_key(&mut self, unit: &str) -> Result<Key, StoreError> {
        let name = format!("state:{unit}");
        if let Some(p) = self.vault().row(self.db.conn(), "keys", &name)? {
            return key_of(p, &format!("keys.{name}"));
        }
        let fresh = crate::keys::new_key()?;
        let (key, store_id, file) = (self.key, self.store_id.clone(), self.file.clone());
        let name2 = name.clone();
        self.immediate(|c| {
            let vault = Vault {
                key: key.as_ref(),
                problem: None,
                store_id: &store_id,
                file: &file,
            };
            if let Some(raced) = vault.row(c, "keys", &name2)? {
                return key_of(raced, &format!("keys.{name2}"));
            }
            vault.put(c, "keys", &name2, &fresh)?;
            let r = revision_of(c)?;
            bump(c, r)?;
            Ok(fresh)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // @spec STORE-TOK-003
    #[test]
    fn only_the_four_newest_verified_values_are_remembered() {
        let checker = BearerChecker::new();
        let text =
            make_verifier_with_salt("the-real-token-the-real-token-1234", b"0123456789abcdef")
                .unwrap()
                .to_json();
        {
            let mut g = checker.lock();
            g.remembered_for = Some(text.clone());
            g.remembered = (0..4).map(|i| format!("d{i}")).collect();
        }
        assert_eq!(
            checker.check(Some(&text), "the-real-token-the-real-token-1234"),
            BearerResult::Ok
        );
        let g = checker.lock();
        assert_eq!(g.remembered.len(), BearerChecker::MAX_REMEMBERED);
        assert_eq!(
            g.remembered[0],
            hex::encode(Sha256::digest(b"the-real-token-the-real-token-1234"))
        );
        assert!(
            !g.remembered.contains(&"d3".to_string()),
            "the oldest was forgotten"
        );
    }
}
