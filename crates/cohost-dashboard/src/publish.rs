//! Publishing an event from the dashboard: the entry `publish_fields` builds, appended to the events stream through the bus port
//! (DSRV-RTE-004).
use crate::bus::BusPort;
use crate::events::{Json, PathSeg, Refusal, Text, publish_fields};
use cohost_bus::BusError;
use cohost_bus::transport::{EntryFields, EventStream};

/// Why an event was not published.
#[derive(Debug)]
pub enum PublishError {
    /// The event's schema refuses the payload, or no schema holds the type.
    Refused(Refusal),
    /// The append failed.
    Bus(BusError),
}

impl PublishError {
    /// The text a route answers 500 with when an event cannot be published: for a payload the schema refuses, the text a zod error
    /// has, a JSON array that begins with `[` (DSRV-RTE-015), and for a failed append `Error: ` and the message of the bus error, as
    /// `String(err)` writes it (DSRV-RTE-013).
    // @spec DSRV-RTE-013, DSRV-RTE-015, DSRV-RTE-016
    pub fn text(&self) -> String {
        match self {
            PublishError::Refused(Refusal::Invalid(issues)) => {
                let list: Vec<serde_json::Value> = issues
                    .iter()
                    .map(|i| {
                        let path: Vec<serde_json::Value> = i
                            .path
                            .iter()
                            .map(|seg| match seg {
                                PathSeg::Index(n) => serde_json::json!(n),
                                PathSeg::Key(Text::Utf8(k)) => serde_json::json!(k),
                                PathSeg::Key(Text::Wide(u)) => {
                                    serde_json::json!(String::from_utf16_lossy(u))
                                }
                            })
                            .collect();
                        serde_json::json!({"path": path, "message": "the value is not valid"})
                    })
                    .collect();
                serde_json::to_string_pretty(&list).unwrap_or_else(|_| "[]".into())
            }
            PublishError::Refused(Refusal::UnknownType) => {
                "Error: no schema holds the event type".into()
            }
            PublishError::Refused(Refusal::HealthStream) => {
                "Error: the event type is published to the health stream".into()
            }
            PublishError::Bus(e) => format!("Error: {}", e.message),
        }
    }
}

/// The wall clock in milliseconds since the epoch, the `ts` of an entry.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Appends the event to the events stream and returns the id the stream gave it.
// @spec DSRV-RTE-004
pub async fn publish(
    bus: &dyn BusPort,
    event_type: &str,
    payload: Json,
    now_ms: u64,
) -> Result<String, PublishError> {
    let fields = publish_fields(event_type, payload, now_ms).map_err(PublishError::Refused)?;
    bus.append(
        EventStream::Events,
        EntryFields {
            r#type: fields.event_type,
            ts: fields.ts,
            source: fields.source,
            data: fields.data,
        },
    )
    .await
    .map_err(PublishError::Bus)
}
