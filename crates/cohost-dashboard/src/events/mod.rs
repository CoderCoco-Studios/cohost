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
pub use json::{Json, number_text};

/// Why a payload was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No schema holds the event type.
    UnknownType,
    /// The schema refuses the payload.
    Invalid,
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
// @spec DSRV-EVT-001, DSRV-EVT-005, DSRV-EVT-006
pub fn normalise(event_type: &str, payload: &Json) -> Result<Json, Refusal> {
    catalog::schema_of(event_type)
        .ok_or(Refusal::UnknownType)?
        .parse(payload)
        .ok_or(Refusal::Invalid)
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
