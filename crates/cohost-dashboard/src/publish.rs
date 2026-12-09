//! Publishing an event from the dashboard: the entry `publish_fields` builds, appended to the events stream through the bus port
//! (DSRV-RTE-004).
use crate::bus::BusPort;
use crate::events::{Json, Refusal};
use cohost_bus::BusError;

/// Why an event was not published.
#[derive(Debug)]
pub enum PublishError {
    /// The event's schema refuses the payload, or no schema holds the type.
    Refused(Refusal),
    /// The append failed.
    Bus(BusError),
}

/// Appends the event to the events stream and returns the id the stream gave it.
// @spec DSRV-RTE-004
pub async fn publish(
    _bus: &dyn BusPort,
    _event_type: &str,
    _payload: Json,
    _now_ms: u64,
) -> Result<String, PublishError> {
    unimplemented!("DSRV-RTE-004")
}
