//! The bus event schemas in Rust: the payload of every event type `packages/bus/src/events.ts` defines, read as the zod schemas read it,
//! and the stream entry as `Bus` reads and writes it. The dashboard's feed hands the page what Node's does only because this module
//! drops, strips, orders and defaults as the zod schemas do (dashboard-server design, "The bus event schemas"); a differential test
//! against the zod schemas holds it to that.
//!
//! `catalog` is the schemas as data, `schema` the interpreter, `json` JavaScript's JSON and `envelope` the stream entry.

mod catalog;
mod envelope;
mod json;
mod schema;

pub use envelope::{Event, PublishFields, SOURCE, decode, js_number, publish_fields, ts_text};
pub use json::{Json, MAX_DEPTH, Text, number_text};
pub use schema::{Issue, PathSeg};

/// Why a payload was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// No schema holds the event type.
    UnknownType,
    /// The schema refuses the payload, with every issue zod reports for it, in zod's order.
    Invalid(Vec<Issue>),
    /// The event type is never published to the events stream: `service.heartbeat` goes on the health stream.
    HealthStream,
}

/// Every event type, in the order of `EventPayloads` in `packages/bus/src/events.ts`.
pub const EVENT_TYPES: &[&str] = &[
    "chat.message",
    "chat.removed",
    "vision.summary",
    "speech.heard",
    "speech.partial",
    "speech.early",
    "speech.retracted",
    "brain.say",
    "brain.clause",
    "brain.status",
    "attention.focus",
    "attention.resolve",
    "affect.state",
    "memory.recall.request",
    "memory.recall.reply",
    "memory.viewer",
    "memory.notes.request",
    "memory.notes.reply",
    "memory.viewers.request",
    "memory.viewers.reply",
    "voice.utterance",
    "voice.playing",
    "voice.done",
    "voice.stop",
    "voice.failed",
    "avatar.state",
    "control",
    "inject.request",
    "inject.result",
    "tool.request",
    "tool.result",
    "tool.catalog",
    "tool.timer",
    "tool.confirm",
    "tool.answer",
    "service.lifecycle",
    "service.heartbeat",
];

/// What the zod schema of an event type returns for a payload: the payload with the members the schema does not define removed, the
/// rest in the schema's member order and its defaults applied; or the refusal.
// @spec DSRV-EVT-001, DSRV-EVT-005, DSRV-EVT-006, DSRV-EVT-013, DSRV-EVT-018
pub fn normalise(event_type: &str, payload: Json) -> Result<Json, Refusal> {
    catalog::schema_of(event_type)
        .ok_or(Refusal::UnknownType)?
        .parse(payload)
        .map_err(Refusal::Invalid)
}

/// What the routing patch schema of `packages/bus/src/events.ts` (`RoutingPatch`) returns for the `outputs` of a `POST /mouth/routing`: a
/// record of output id to `{enabled?, gain_db?}` with no other member, or the issues it reports.
// @spec DASH-SRV-ROUTE-002
pub fn parse_routing_patch(outputs: Json) -> Result<Json, Vec<Issue>> {
    catalog::routing_patch().parse(outputs)
}

/// Whether a value is a line id: the UUID version 4 that the `control` event's `id` member holds (`LineId` in `events.ts`).
// @spec DASH-SAY-002
pub fn is_line_id(value: &Json) -> bool {
    schema::Schema::Uuid4.parse(value.clone()).is_ok()
}

/// Whether the schema of an event type is an object that has a member `name`: what `"name" in schema.shape` asks of the zod schema (a
/// union has no `shape`, so it has no member).
// @spec MOD-TEST-003
pub fn has_member(event_type: &str, name: &str) -> bool {
    matches!(
        catalog::schema_of(event_type),
        Some(schema::Schema::Object(o)) if o.fields.iter().any(|f| f.name == name)
    )
}

/// The structure of the schema of an event type as data, as the fingerprint of `golden/events.mts` records the zod schema's.
// @spec DSRV-EVT-016
pub fn describe(event_type: &str) -> Option<serde_json::Value> {
    catalog::schema_of(event_type).map(schema::Schema::describe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_types_is_the_catalog_in_order() {
        let table: Vec<&str> = catalog::table().iter().map(|(name, _)| *name).collect();
        assert_eq!(table, EVENT_TYPES);
    }
}
