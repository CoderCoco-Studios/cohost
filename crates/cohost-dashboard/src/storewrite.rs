//! The settings store's write path for the routes that save a document or a setting: a write retried without holding the store's lock
//! while it waits (DSRV-RTE-026), and the two directions of the boundary a value crosses to and from the store (DSRV-RTE-027,
//! DSRV-RTE-028).
use crate::bus::BoxFut;
use crate::events::{Json, Text};
use crate::js::JsonTextError;
use cohost_store::error::StoreError;
use cohost_store::store::{BUSY_RETRY_MS, Store, StoreChange, WriteOptions, WriteResult};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The store as the routes share it.
pub type SharedStore = Arc<Mutex<Store>>;

/// How a write waits out a busy store between two attempts; the server's is the runtime's timer, a test's records the wait and returns
/// at once.
pub type BusyWait = Arc<dyn Fn(Duration) -> BoxFut<'static, ()> + Send + Sync>;

/// The wait of the running server: a timer of the runtime.
pub fn timer_wait() -> BusyWait {
    Arc::new(|d| Box::pin(tokio::time::sleep(d)))
}

/// `Store::write` with the retry the dashboard makes (STORE-SET-004): each attempt runs on the blocking pool with the store locked for
/// that attempt alone, and a `busy` failure is waited out with the lock released, 50, 100, 200, 400 and 800 ms, before the next attempt.
/// `Store::write_with_retry` would sleep its thread with the lock held for the whole of the waits, and every other request that needs
/// the store would wait behind it. Any other error, and every result a write returns (a conflict, issues), is final.
// @spec DSRV-RTE-026
pub async fn write_with_retry(
    store: &SharedStore,
    wait: &BusyWait,
    change: StoreChange,
    opts: WriteOptions,
) -> Result<WriteResult, StoreError> {
    let (change, opts) = (Arc::new(change), Arc::new(opts));
    let mut tries = 0;
    loop {
        let (store, change, opts) = (store.clone(), change.clone(), opts.clone());
        let attempt = tokio::task::spawn_blocking(move || {
            store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .write(&change, &opts)
        })
        .await
        .map_err(|e| StoreError::new("internal", e.to_string()))?;
        match attempt {
            Err(e) if e.kind == "busy" && tries < BUSY_RETRY_MS.len() => {
                wait(Duration::from_millis(BUSY_RETRY_MS[tries])).await;
                tries += 1;
            }
            done => return done,
        }
    }
}

/// `Store::write` once, on the blocking pool with the store locked for that attempt alone: the write of a dry run, which is never retried.
// @spec DSRV-RTE-060
pub async fn write_once(
    store: &SharedStore,
    change: StoreChange,
    opts: WriteOptions,
) -> Result<WriteResult, StoreError> {
    let store = store.clone();
    tokio::task::spawn_blocking(move || {
        store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(&change, &opts)
    })
    .await
    .map_err(|e| StoreError::new("internal", e.to_string()))?
}

/// The marker a number that is not finite crosses the boundary as (CORE-BND-001): a NUL character and `number:` before its name.
fn number_marker(n: f64) -> Text {
    let name = if n.is_nan() {
        "NaN"
    } else if n > 0.0 {
        "Infinity"
    } else {
        "-Infinity"
    };
    Text::from(format!("\u{0}number:{name}"))
}

fn marked(value: &Json) -> Json {
    match value {
        Json::Num(n) if !n.is_finite() => Json::Str(number_marker(*n)),
        Json::Arr(a) => Json::Arr(a.iter().map(marked).collect()),
        Json::Obj(m) => Json::Obj(m.iter().map(|(k, v)| (k.clone(), marked(v))).collect()),
        other => other.clone(),
    }
}

/// The text a value reaches the store as: what `toBoundaryJson` (`JSON.stringify` with the replacer that writes a number that is not
/// finite as its marker) writes of the value `JSON.parse` read from the request. The key order, the number text and an unpaired
/// surrogate's `\udXXX` escape are then those of the Node server, which the store reads as it reads that server's text.
// @spec DSRV-RTE-027
pub fn boundary_text(value: &Json) -> String {
    marked(value).stringify()
}

/// The marker of an unpaired surrogate (CORE-BND-001): a NUL character, `surrogate:` and the code unit as four lower-case hex digits.
const SURROGATE: &str = "\u{0}surrogate:";

/// The text with each surrogate marker replaced by the code unit it names, as `unmarked` of the Node facade does.
fn unmark(text: &Text) -> Text {
    let Text::Utf8(s) = text else {
        return text.clone();
    };
    if !s.contains(SURROGATE) {
        return text.clone();
    }
    let mut units: Vec<u16> = Vec::new();
    let mut rest = s.as_str();
    while let Some(at) = rest.find(SURROGATE) {
        let after = &rest[at + SURROGATE.len()..];
        let unit = after
            .get(..4)
            .filter(|h| {
                let b = h.as_bytes();
                b[0] == b'd'
                    && matches!(b[1], b'8'..=b'9' | b'a'..=b'f')
                    && b[2..]
                        .iter()
                        .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
            })
            .and_then(|h| u16::from_str_radix(h, 16).ok());
        match unit {
            Some(u) => {
                units.extend(rest[..at].encode_utf16());
                units.push(u);
                rest = &after[4..];
            }
            None => {
                let upto = at + SURROGATE.len();
                units.extend(rest[..upto].encode_utf16());
                rest = &rest[upto..];
            }
        }
    }
    units.extend(rest.encode_utf16());
    Text::from_units(units)
}

fn unmarked(value: Json) -> Json {
    match value {
        Json::Str(t) => match t.as_str() {
            Some("\u{0}number:Infinity") => Json::Num(f64::INFINITY),
            Some("\u{0}number:-Infinity") => Json::Num(f64::NEG_INFINITY),
            Some("\u{0}number:NaN") => Json::Num(f64::NAN),
            _ => Json::Str(unmark(&t)),
        },
        Json::Arr(a) => Json::Arr(a.into_iter().map(unmarked).collect()),
        Json::Obj(m) => Json::Obj(
            m.into_iter()
                .map(|(k, v)| (unmark(&k), unmarked(v)))
                .collect(),
        ),
        other => other,
    }
}

/// Text that a native crate wrote as JSON, read as `from_boundary` reads a value: the crate's own text of a value (DSRV-RTE-028).
// @spec DSRV-RTE-028
pub fn from_boundary_text(text: &str) -> Result<Json, JsonTextError> {
    Json::parse(text).map(unmarked).ok_or(JsonTextError)
}

/// A value the store returned, as JavaScript holds it: its text read as `JSON.parse` reads it, with each number marker as the number
/// and each surrogate marker as the code unit, in values and in keys (`fromBoundaryJson`). Fails only for a value nested deeper than the
/// crate's JSON reader holds (DSRV-EVT-014), which no document the store validates is.
// @spec DSRV-RTE-028
pub fn from_boundary(value: &Value) -> Result<Json, JsonTextError> {
    Json::parse(&value.to_string())
        .map(unmarked)
        .ok_or(JsonTextError)
}
