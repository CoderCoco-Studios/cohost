//! Publishing an event from the dashboard: the entry `publish_fields` builds, appended to the events stream through the bus port
//! (DSRV-RTE-004).
use crate::bus::BusPort;
use crate::events::{Json, Refusal, publish_fields};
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
