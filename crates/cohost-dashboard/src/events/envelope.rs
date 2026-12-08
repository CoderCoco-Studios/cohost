//! The stream entry as `Bus` reads and writes it: `decode` of `packages/bus/src/index.ts` for an entry read, and the fields
//! `Bus.publish` writes (DSRV-EVT-009 to DSRV-EVT-011).

use super::json::{Json, number_text, write_string};
use super::{Refusal, normalise};
use cohost_bus::transport::RawEntry;

/// A stream entry rebuilt as `{id, type, ts, source, data}`.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    pub event_type: String,
    /// `Number(entry.ts)`: not finite for a stamp that is not a number, which `JSON.stringify` writes as `null`.
    pub ts: f64,
    pub source: String,
    pub data: Json,
}

impl Event {
    /// The event as `JSON.stringify` writes it.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        for (name, text) in [("id", &self.id), ("type", &self.event_type)] {
            write_string(name, &mut out);
            out.push(':');
            write_string(text, &mut out);
            out.push(',');
        }
        out.push_str("\"ts\":");
        out.push_str(&ts_text(self.ts));
        out.push_str(",\"source\":");
        write_string(&self.source, &mut out);
        out.push_str(",\"data\":");
        self.data.write(&mut out);
        out.push('}');
        out
    }

    /// The event as a value, which takes the event's members.
    pub fn into_value(self) -> Json {
        Json::Obj(vec![
            ("id".into(), Json::Str(self.id.into())),
            ("type".into(), Json::Str(self.event_type.into())),
            ("ts".into(), Json::Num(self.ts)),
            ("source".into(), Json::Str(self.source.into())),
            ("data".into(), self.data),
        ])
    }
}

/// `decode`: the event an entry stands for, or `None` for one the bus drops: no type, a type no schema holds, `data` that is not
/// JSON, or a payload that fails its schema.
// @spec DSRV-EVT-009, DSRV-EVT-010
pub fn decode(entry: &RawEntry) -> Option<Event> {
    let event_type = entry.r#type.as_deref().filter(|t| !t.is_empty())?;
    super::catalog::schema_of(event_type)?;
    let data = normalise(
        event_type,
        Json::parse(entry.data.as_deref().unwrap_or("{}"))?,
    )
    .ok()?;
    Some(Event {
        id: entry.id.clone(),
        event_type: event_type.to_owned(),
        ts: js_number(entry.ts.as_deref().unwrap_or("0")),
        source: entry.source.clone().unwrap_or_else(|| "?".into()),
        data,
    })
}

/// The fields `Bus.publish` writes to the stream for an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishFields {
    pub event_type: String,
    pub ts: String,
    pub source: String,
    pub data: String,
}

/// The source of every event the dashboard publishes.
pub const SOURCE: &str = "dashboard";

/// What `Bus.publish(type, data)` writes: refused for `service.heartbeat` (which goes on the health stream), for a type no schema holds
/// and for a payload that fails its schema; otherwise the type, `now_ms` as a decimal string, the source `dashboard` and the JSON text of
/// the payload the schema returns.
// @spec DSRV-EVT-011, DSRV-EVT-020
pub fn publish_fields(
    event_type: &str,
    payload: Json,
    now_ms: u64,
) -> Result<PublishFields, Refusal> {
    if event_type == "service.heartbeat" {
        return Err(Refusal::HealthStream);
    }
    let data = normalise(event_type, payload)?;
    Ok(PublishFields {
        event_type: event_type.to_owned(),
        ts: now_ms.to_string(),
        source: SOURCE.to_owned(),
        data: data.stringify(),
    })
}

/// What `JSON.stringify` writes for a number, as the entry's `ts` text is shown to the page.
pub fn ts_text(ts: f64) -> String {
    number_text(ts).unwrap_or_else(|| "null".into())
}

/// JavaScript's whitespace and line terminators, which `Number(text)` trims.
fn is_js_space(c: char) -> bool {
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

/// `Number(text)` (ECMAScript StringToNumber): the empty text is 0, `0x`, `0o` and `0b` read digits in their radix, `Infinity` takes a
/// sign, and a decimal literal takes an optional sign, digits with an optional fraction or a fraction alone, and an optional exponent;
/// anything else is NaN.
pub fn js_number(text: &str) -> f64 {
    let t = text.trim_matches(is_js_space);
    if t.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = t.strip_prefix(prefix) {
            if digits.is_empty() {
                return f64::NAN;
            }
            return radix_value(digits, radix);
        }
    }
    let (sign, body) = match t.as_bytes()[0] {
        b'+' => (1.0, &t[1..]),
        b'-' => (-1.0, &t[1..]),
        _ => (1.0, t),
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    if !is_decimal_literal(body) {
        return f64::NAN;
    }
    body.parse::<f64>().map_or(f64::NAN, |n| sign * n)
}

/// The value of digits in a power-of-two radix, rounded once to the nearest double, ties to even, as `Number` rounds the whole
/// value: NaN for a character that is not a digit of the radix. The digits' bits are read exactly; the 53 leading bits and what the rest
/// does to them (one bit for half, one for anything beyond) decide the rounding, so a long literal rounds as it does in JavaScript where
/// folding digit by digit would round at every step.
fn radix_value(digits: &str, radix: u32) -> f64 {
    let width = radix.trailing_zeros();
    let mut bits: Vec<bool> = Vec::with_capacity(digits.len() * width as usize);
    for c in digits.chars() {
        let Some(d) = c.to_digit(radix) else {
            return f64::NAN;
        };
        for shift in (0..width).rev() {
            bits.push(d >> shift & 1 == 1);
        }
    }
    let Some(lead) = bits.iter().position(|b| *b) else {
        return 0.0;
    };
    let bits = &bits[lead..];
    let mut mantissa: u64 = 0;
    for b in bits.iter().take(53) {
        mantissa = mantissa << 1 | u64::from(*b);
    }
    let kept = bits.len().min(53);
    let dropped = bits.len() - kept;
    if dropped > 0 {
        let half = bits[53];
        let sticky = bits[54..].iter().any(|b| *b);
        if half && (sticky || mantissa & 1 == 1) {
            mantissa += 1;
        }
    }
    // A mantissa of at most 2^53 is exact in a double, and the scale is a power of two (infinity when it is too large).
    mantissa as f64 * 2f64.powi(i32::try_from(dropped).unwrap_or(i32::MAX))
}

/// `UnsignedDecimalLiteral`: `digits [. [digits]] [exp]` or `. digits [exp]`.
fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = digits(0);
    let int_digits = i;
    let mut frac_digits = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        frac_digits = digits(i);
        i += frac_digits;
    }
    if int_digits == 0 && frac_digits == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp = digits(i);
        if exp == 0 {
            return false;
        }
        i += exp;
    }
    i == b.len()
}
