//! The bus event schemas in Rust (stub: written test-first, DSRV-EVT-001 to DSRV-EVT-011).
use cohost_bus::transport::RawEntry;

/// A JSON value as JavaScript holds it.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(_text: &str) -> Option<Json> {
        None
    }
    pub fn stringify(&self) -> String {
        String::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    UnknownType,
    Invalid,
}

pub const EVENT_TYPES: &[&str] = &[];

pub fn normalise(_event_type: &str, _payload: &Json) -> Result<Json, Refusal> {
    Err(Refusal::Invalid)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    pub event_type: String,
    pub ts: f64,
    pub source: String,
    pub data: Json,
}

impl Event {
    pub fn to_json(&self) -> String {
        String::new()
    }
}

pub fn decode(_entry: &RawEntry) -> Option<Event> {
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishFields {
    pub event_type: String,
    pub ts: String,
    pub source: String,
    pub data: String,
}

pub fn publish_fields(_event_type: &str, _payload: &Json, _now_ms: u64) -> Result<PublishFields, Refusal> {
    Err(Refusal::Invalid)
}
