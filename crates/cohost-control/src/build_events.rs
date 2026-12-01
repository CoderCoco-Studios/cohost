//! The build events of `docker compose --progress json up --build` (CTRL-STACK-039).
//!
//! Compose writes one JSON object per line on both streams: BuildKit's `SolveStatus` objects (the build steps, their progress, output
//! and warnings) on standard output, and Compose's own events (`Image ...`, `Container ...`, and a last `{"error": true, "message"}` on a
//! failure) on standard error. The format is not a documented contract, so whatever is not recognised degrades to a text line and
//! changes no row.

use crate::exec::OutputStream;
use crate::util::js_trim_end;
use base64::Engine;
use serde_json::{Map, Value, json};

/// One build step record (a `vertexes` entry); a step is sent again each time it changes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SolveVertex {
    pub digest: String,
    pub name: String,
    pub inputs: Option<Vec<String>>,
    pub started: Option<String>,
    pub completed: Option<String>,
    pub cached: bool,
    pub error: Option<String>,
}

/// Progress inside a step (a pull, an export), with `total` when the size is known.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SolveStatusEntry {
    pub id: String,
    pub vertex: String,
    pub name: Option<String>,
    pub current: f64,
    pub total: Option<f64>,
    pub timestamp: Option<String>,
    pub started: Option<String>,
    pub completed: Option<String>,
}

/// A step's output, its base64 `data` decoded as UTF-8 (cut anywhere, not at line ends).
#[derive(Debug, Clone, PartialEq)]
pub struct SolveLog {
    pub vertex: String,
    pub stream: f64,
    pub text: String,
    pub timestamp: Option<String>,
}

/// A build warning, its base64 `short` decoded as `text` and each `detail` entry decoded.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SolveWarning {
    pub vertex: Option<String>,
    pub level: Option<f64>,
    pub text: String,
    pub detail: Vec<String>,
    pub url: Option<String>,
}

/// One decoded line of the `up` of a launch or rebuild.
#[derive(Debug, Clone, PartialEq)]
pub enum BuildEvent {
    ComposeError {
        message: String,
    },
    Solve {
        vertexes: Vec<SolveVertex>,
        statuses: Vec<SolveStatusEntry>,
        logs: Vec<SolveLog>,
        warnings: Vec<SolveWarning>,
    },
    /// Compose's own event; a pull's layer event names its image as `parent` and carries its byte counts.
    Compose {
        id: String,
        status: String,
        text: String,
        parent: Option<String>,
        details: Option<String>,
        current: Option<f64>,
        total: Option<f64>,
        percent: Option<f64>,
    },
    Text {
        stream: OutputStream,
        line: String,
    },
}

/// A JSON number as JavaScript prints one: a whole number as an integer.
fn num_json(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

fn put(m: &mut Map<String, Value>, key: &str, v: &Option<String>) {
    if let Some(s) = v {
        m.insert(key.into(), Value::String(s.clone()));
    }
}

impl BuildEvent {
    /// The event as the JSON the TypeScript's event objects had (the crossing to Node, and the tests' comparison).
    pub fn to_json(&self) -> Value {
        match self {
            BuildEvent::ComposeError { message } => {
                json!({"type": "compose-error", "message": message})
            }
            BuildEvent::Text { stream, line } => {
                json!({"type": "text", "stream": stream.as_str(), "line": line})
            }
            BuildEvent::Compose {
                id,
                status,
                text,
                parent,
                details,
                current,
                total,
                percent,
            } => {
                let mut m = Map::new();
                m.insert("type".into(), "compose".into());
                m.insert("id".into(), id.clone().into());
                m.insert("status".into(), status.clone().into());
                m.insert("text".into(), text.clone().into());
                put(&mut m, "parent", parent);
                put(&mut m, "details", details);
                for (k, v) in [("current", current), ("total", total), ("percent", percent)] {
                    if let Some(n) = v {
                        m.insert(k.into(), num_json(*n));
                    }
                }
                Value::Object(m)
            }
            BuildEvent::Solve {
                vertexes,
                statuses,
                logs,
                warnings,
            } => {
                let vertexes: Vec<Value> = vertexes
                    .iter()
                    .map(|v| {
                        let mut m = Map::new();
                        m.insert("digest".into(), v.digest.clone().into());
                        m.insert("name".into(), v.name.clone().into());
                        if let Some(i) = &v.inputs {
                            m.insert("inputs".into(), json!(i));
                        }
                        put(&mut m, "started", &v.started);
                        put(&mut m, "completed", &v.completed);
                        put(&mut m, "error", &v.error);
                        if v.cached {
                            m.insert("cached".into(), true.into());
                        }
                        Value::Object(m)
                    })
                    .collect();
                let statuses: Vec<Value> = statuses
                    .iter()
                    .map(|s| {
                        let mut m = Map::new();
                        m.insert("id".into(), s.id.clone().into());
                        m.insert("vertex".into(), s.vertex.clone().into());
                        m.insert("current".into(), num_json(s.current));
                        if let Some(t) = s.total {
                            m.insert("total".into(), num_json(t));
                        }
                        put(&mut m, "name", &s.name);
                        put(&mut m, "timestamp", &s.timestamp);
                        put(&mut m, "started", &s.started);
                        put(&mut m, "completed", &s.completed);
                        Value::Object(m)
                    })
                    .collect();
                let logs: Vec<Value> = logs
                    .iter()
                    .map(|l| {
                        let mut m = Map::new();
                        m.insert("vertex".into(), l.vertex.clone().into());
                        m.insert("stream".into(), num_json(l.stream));
                        m.insert("text".into(), l.text.clone().into());
                        put(&mut m, "timestamp", &l.timestamp);
                        Value::Object(m)
                    })
                    .collect();
                let warnings: Vec<Value> = warnings
                    .iter()
                    .map(|w| {
                        let mut m = Map::new();
                        m.insert("text".into(), w.text.clone().into());
                        m.insert("detail".into(), json!(w.detail));
                        if let Some(l) = w.level {
                            m.insert("level".into(), num_json(l));
                        }
                        put(&mut m, "vertex", &w.vertex);
                        put(&mut m, "url", &w.url);
                        Value::Object(m)
                    })
                    .collect();
                json!({"type": "solve", "vertexes": vertexes, "statuses": statuses, "logs": logs, "warnings": warnings})
            }
        }
    }
}

fn str_of(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

fn num_of(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// Node's `Buffer.from(text, "base64").toString("utf8")`: the string is read by UTF-16 code unit, each cut to its low byte; decoding stops at
/// the first `=`; letters of either alphabet are read and any other byte is skipped; a single leftover character carries no byte; and
/// bytes that are not UTF-8 are replaced.
fn base64_text(v: &Value) -> String {
    let Some(s) = v.as_str() else {
        return String::new();
    };
    let mut clean: Vec<u8> = Vec::with_capacity(s.len());
    for unit in s.encode_utf16() {
        match unit as u8 {
            b'=' => break,
            b @ (b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/') => clean.push(b),
            b'-' => clean.push(b'+'),
            b'_' => clean.push(b'/'),
            _ => {}
        }
    }
    if clean.len() % 4 == 1 {
        clean.pop();
    }
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    String::from_utf8_lossy(&engine.decode(&clean).unwrap_or_default()).into_owned()
}

fn objects(v: &Value) -> Vec<&Value> {
    v.as_array()
        .map(|a| a.iter().filter(|e| e.is_object()).collect())
        .unwrap_or_default()
}

fn solve_event(o: &Value) -> BuildEvent {
    let vertexes = objects(&o["vertexes"])
        .into_iter()
        .filter_map(|v| {
            Some(SolveVertex {
                digest: str_of(&v["digest"])?,
                name: str_of(&v["name"]).unwrap_or_default(),
                inputs: v["inputs"]
                    .as_array()
                    .map(|a| a.iter().filter_map(str_of).collect()),
                started: str_of(&v["started"]),
                completed: str_of(&v["completed"]),
                cached: v["cached"] == Value::Bool(true),
                error: str_of(&v["error"]),
            })
        })
        .collect();
    let statuses = objects(&o["statuses"])
        .into_iter()
        .filter_map(|s| {
            Some(SolveStatusEntry {
                id: str_of(&s["id"])?,
                vertex: str_of(&s["vertex"])?,
                name: str_of(&s["name"]),
                current: num_of(&s["current"]).unwrap_or(0.0),
                total: num_of(&s["total"]),
                timestamp: str_of(&s["timestamp"]),
                started: str_of(&s["started"]),
                completed: str_of(&s["completed"]),
            })
        })
        .collect();
    let logs = objects(&o["logs"])
        .into_iter()
        .filter_map(|l| {
            Some(SolveLog {
                vertex: str_of(&l["vertex"])?,
                stream: num_of(&l["stream"]).unwrap_or(1.0),
                text: base64_text(&l["data"]),
                timestamp: str_of(&l["timestamp"]),
            })
        })
        .collect();
    let warnings = objects(&o["warnings"])
        .into_iter()
        .map(|w| SolveWarning {
            vertex: str_of(&w["vertex"]),
            level: num_of(&w["level"]),
            text: base64_text(&w["short"]),
            detail: w["detail"]
                .as_array()
                .map(|a| a.iter().map(base64_text).collect())
                .unwrap_or_default(),
            url: str_of(&w["url"]),
        })
        .collect();
    BuildEvent::Solve {
        vertexes,
        statuses,
        logs,
        warnings,
    }
}

/// Decodes one line of the `up` of a launch or rebuild, parsed as JSON whichever stream it came on; the first matching shape wins, and
/// anything else, a line that is not JSON included, is a text line. An empty text line is `None`. Never panics.
// @spec CTRL-STACK-039
pub fn decode_build_line(line: &str, stream: OutputStream) -> Option<BuildEvent> {
    if let Ok(o @ Value::Object(_)) = serde_json::from_str::<Value>(line) {
        if o["error"] == Value::Bool(true)
            && let Some(message) = o["message"].as_str()
        {
            return Some(BuildEvent::ComposeError {
                message: message.into(),
            });
        }
        if ["vertexes", "statuses", "logs", "warnings"]
            .iter()
            .any(|k| o[*k].is_array())
        {
            return Some(solve_event(&o));
        }
        if let (Some(id), Some(status)) = (o["id"].as_str(), o["status"].as_str()) {
            return Some(BuildEvent::Compose {
                id: id.into(),
                status: status.into(),
                text: str_of(&o["text"]).unwrap_or_default(),
                parent: str_of(&o["parent_id"]),
                details: str_of(&o["details"]),
                current: num_of(&o["current"]),
                total: num_of(&o["total"]),
                percent: num_of(&o["percent"]),
            });
        }
    }
    let text = js_trim_end(line);
    (!text.is_empty()).then(|| BuildEvent::Text {
        stream,
        line: text.to_string(),
    })
}
