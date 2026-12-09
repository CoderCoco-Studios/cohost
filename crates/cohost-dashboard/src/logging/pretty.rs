//! The `pretty` terminal form of a log entry (CFG-LOG-005 to CFG-LOG-010): one line of local time, padded level, logger name
//! and message, the scalar fields as `key=value` on that line, then the message's further lines and every object, array or error
//! field indented below. It reads the JSON line the entry was serialised to, so the file and the terminal start from the same text.
use super::json;
use serde_json::Value;

fn level_name(n: i64) -> Option<&'static str> {
    Some(match n {
        10 => "TRACE",
        20 => "DEBUG",
        30 => "INFO",
        40 => "WARN",
        50 => "ERROR",
        60 => "FATAL",
        _ => return None,
    })
}

/// ANSI foreground colour of each level name (CFG-LOG-009).
fn level_colour(name: &str) -> Option<u8> {
    Some(match name {
        "FATAL" | "ERROR" => 31,
        "WARN" => 33,
        "INFO" => 32,
        "DEBUG" => 34,
        "TRACE" => 90,
        _ => return None,
    })
}

/// Fields the layout already shows (time, level, name, message) or that are noise on one machine (pid, hostname).
const OMITTED: [&str; 6] = ["time", "level", "name", "msg", "pid", "hostname"];

/// Every C0 and C1 control character and DEL except the tab, and the bidirectional overrides and isolates (CFG-LOG-010).
fn unsafe_char(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{a}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `text` with every character a terminal would act on written as a `\u` escape of its code point.
pub fn escape_terminal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if unsafe_char(c) {
            out.push_str(&format!("\\u{:04x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// The characters JavaScript's `\s` matches.
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// A string value that must be quoted: empty, or holding whitespace, `=`, `"` or a control character (CFG-LOG-007).
fn needs_quotes(s: &str) -> bool {
    s.is_empty()
        || s.chars().any(|c| {
            js_space(c)
                || c == '='
                || c == '"'
                || ('\u{0}'..='\u{1f}').contains(&c)
                || ('\u{7f}'..='\u{9f}').contains(&c)
        })
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => {
            if needs_quotes(s) {
                let mut q = String::new();
                json::quote(s, &mut q);
                escape_terminal(&q)
            } else {
                escape_terminal(s)
            }
        }
        Value::Number(n) => json::js_number(n),
        Value::Bool(b) => b.to_string(),
        _ => "null".to_string(),
    }
}

/// The lines below an object, array or error field: its stack and leftover properties, or its indented JSON.
fn block_lines(v: &Value) -> Vec<String> {
    if let Value::Object(m) = v
        && let Some(Value::String(stack)) = m.get("stack")
    {
        let mut lines: Vec<String> = stack.split('\n').map(str::to_string).collect();
        let rest: serde_json::Map<String, Value> = m
            .iter()
            .filter(|(k, _)| !["type", "message", "stack"].contains(&k.as_str()))
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect();
        if !rest.is_empty() {
            lines.push(json::compact(&Value::Object(rest)));
        }
        return lines;
    }
    json::indented(v).split('\n').map(str::to_string).collect()
}

/// The terminal text of one pino JSON line, ending in a line feed. `colour` wraps the level name in its ANSI colour; without it
/// the text holds no escape sequence. A line that is not a JSON object prints escaped, as it came. `clock` writes an epoch time in
/// milliseconds as `HH:MM:SS.mmm`.
// @spec CFG-LOG-005, CFG-LOG-006, CFG-LOG-007, CFG-LOG-008, CFG-LOG-009, CFG-LOG-010
pub fn format_pretty(line: &str, colour: bool, clock: &dyn Fn(i64) -> String) -> String {
    let entry = match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(m)) => m,
        _ => {
            let bare = line.strip_suffix('\n').unwrap_or(line);
            return format!("{}\n", escape_terminal(bare));
        }
    };
    let level = match entry.get("level") {
        Some(Value::Number(n)) => match n.as_i64().and_then(level_name) {
            Some(name) => name.to_string(),
            None => format!("L{}", json::js_number(n)),
        },
        Some(Value::String(s)) => s.to_uppercase(),
        _ => String::new(),
    };
    let label = match level_colour(&level) {
        Some(c) if colour => format!("\u{1b}[{c}m{level}\u{1b}[39m"),
        _ => level.clone(),
    };
    let time = match entry.get("time") {
        Some(Value::Number(n)) => n.as_f64().map_or(0, |f| f as i64),
        _ => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64),
    };
    let name = entry.get("name").and_then(Value::as_str).unwrap_or("");
    let msg = match entry.get("msg") {
        Some(Value::String(s)) => s.clone(),
        None => String::new(),
        Some(other) => json::compact(other),
    };
    let mut parts = msg.split('\n');
    let first = parts.next().unwrap_or("");
    let more: Vec<&str> = parts.collect();

    let pad = 5usize.saturating_sub(level.encode_utf16().count());
    let mut head = format!(
        "{} {label}{} {}: {}",
        clock(time),
        " ".repeat(pad),
        escape_terminal(name),
        escape_terminal(first)
    );
    let mut blocks: Vec<String> = Vec::new();
    for (key, value) in &entry {
        if OMITTED.contains(&key.as_str()) {
            continue;
        }
        match value {
            Value::Null | Value::String(_) | Value::Number(_) | Value::Bool(_) => {
                head.push_str(&format!(" {}={}", escape_terminal(key), scalar(value)));
            }
            _ => {
                blocks.push(format!("    {}:", escape_terminal(key)));
                for l in block_lines(value) {
                    blocks.push(format!("      {}", escape_terminal(&l)));
                }
            }
        }
    }
    let mut lines = vec![head];
    lines.extend(more.iter().map(|l| {
        if l.is_empty() {
            String::new()
        } else {
            format!("    {}", escape_terminal(l))
        }
    }));
    lines.extend(blocks);
    format!("{}\n", lines.join("\n"))
}

/// `HH:MM:SS.mmm` in the process's local time zone.
pub fn local_clock(epoch_ms: i64) -> String {
    let secs = epoch_ms.div_euclid(1000) as libc::time_t;
    let ms = epoch_ms.rem_euclid(1000);
    // SAFETY: `localtime_r` writes only into `tm`, which is ours and zeroed.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    format!(
        "{:02}:{:02}:{:02}.{ms:03}",
        tm.tm_hour, tm.tm_min, tm.tm_sec
    )
}
