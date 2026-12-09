//! What a socket that arrived beyond loopback is sent in place of a tool event (DASH-SET-FEED-011): the members that hold the owner's
//! private text emptied, and `redacted: true` appended to `data` when something held was emptied.
use crate::events::{Event, Json, Text};

type Members = Vec<(Text, Json)>;

fn get<'a>(m: &'a Members, key: &str) -> Option<&'a Json> {
    m.iter().find(|(k, _)| k.is(key)).map(|(_, v)| v)
}

/// `{...m, key: value}`: an existing member keeps its place, a new one goes last.
fn set(m: &mut Members, key: &str, value: Json) {
    match m.iter_mut().find(|(k, _)| k.is(key)) {
        Some(slot) => slot.1 = value,
        None => m.push((key.into(), value)),
    }
}

fn empty_text() -> Json {
    Json::Str("".into())
}

/// A plain object: one that is not an array and not null.
fn is_plain(v: &Json) -> bool {
    matches!(v, Json::Obj(_))
}

/// An object with no member at all: the only `arguments` with nothing in it to hide (anything else fails closed).
fn is_empty_object(v: Option<&Json>) -> bool {
    matches!(v, Some(Json::Obj(m)) if m.is_empty())
}

fn is_empty_text(v: Option<&Json>) -> bool {
    matches!(v, Some(Json::Str(t)) if t.is_empty())
}

fn marked(m: &mut Members, held: bool) {
    if held {
        set(m, "redacted", Json::Bool(true));
    }
}

/// The form of an event a redacted socket is sent: `tool.request` and `tool.confirm` with `arguments: {}`, `tool.result` with empty
/// `content` and no `truncated`, an `inject.request` for the tools unit with empty `text`, a `tool.timer` with empty `note`, a
/// `memory.recall.request` with empty `query` and a `memory.recall.reply` with the empty `text` of each memory; every other event is
/// unchanged. An event that had something held to empty gets `redacted: true` last in its `data`, so the owner's page can say why a call
/// shows no arguments. The event is copied, never changed in place: a loopback socket on the same feed gets it whole.
// @spec DASH-SET-FEED-011
pub fn redact_event(mut ev: Event) -> Event {
    let Json::Obj(data) = &mut ev.data else {
        return ev;
    };
    match ev.event_type.as_str() {
        "tool.request" | "tool.confirm" => {
            let held = !is_empty_object(get(data, "arguments"));
            set(data, "arguments", Json::Obj(Vec::new()));
            marked(data, held);
        }
        "tool.result" => {
            data.retain(|(k, _)| !k.is("truncated"));
            let held = !is_empty_text(get(data, "content"));
            set(data, "content", empty_text());
            marked(data, held);
        }
        "inject.request"
            if get(data, "target").is_some_and(|t| matches!(t, Json::Str(s) if s.is("tools"))) =>
        {
            set(data, "text", empty_text());
        }
        "tool.timer" => set(data, "note", empty_text()),
        "memory.recall.request" => {
            let held = !is_empty_text(get(data, "query"));
            set(data, "query", empty_text());
            marked(data, held);
        }
        "memory.recall.reply" => {
            let (held, emptied) = match get(data, "memories") {
                Some(Json::Arr(list)) => (
                    list.iter()
                        .any(|m| !(is_plain(m) && is_empty_text(m.get("text")))),
                    list.iter()
                        .map(|m| match m {
                            Json::Obj(members) => {
                                let mut members = members.clone();
                                set(&mut members, "text", empty_text());
                                Json::Obj(members)
                            }
                            _ => Json::Obj(vec![("text".into(), empty_text())]),
                        })
                        .collect(),
                ),
                other => (other.is_some(), Vec::new()),
            };
            set(data, "memories", Json::Arr(emptied));
            marked(data, held);
        }
        _ => {}
    }
    ev
}
