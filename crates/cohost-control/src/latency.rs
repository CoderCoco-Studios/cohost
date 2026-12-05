//! The per-stage latency report over bus history (CTRL-LAT-*): one sample per answer line (a `brain.say`), its stages cut from the
//! stamps of its timing and the joined `voice.utterance` / `voice.playing` events, printed as a `speech path` and a `vision path`
//! section.

use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// The speech-path stage rows in report order (CTRL-LAT-004, CTRL-LAT-024). `think` prints after `total` and is not summed.
const SPEECH_STAGES: [&str; 12] = [
    "endpoint", "stt", "salience", "prep", "llm", "tool", "critic", "say", "tts", "sink", "total",
    "think",
];
/// The vision-path stage rows (CTRL-LAT-012): no `tool` or `think` row, so its `llm` keeps any tool wait.
const VISION_STAGES: [&str; 9] = [
    "describe", "salience", "prep", "llm", "critic", "say", "tts", "sink", "total",
];

/// A stamp the report trusts: a non-negative safe integer. Anything else counts as absent (CTRL-LAT-006).
fn stamp(v: Option<&Value>) -> Option<i64> {
    let n = v?.as_f64()?;
    (n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&n)).then_some(n as i64)
}

/// JavaScript truthiness of a JSON member.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `String(v)` for the members the report keys on.
fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => js_number(n.as_f64().unwrap_or(f64::NAN)),
        Some(other) => other.to_string(),
    }
}

fn js_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// The earliest event by envelope `ts`, then by stream order (the slice is oldest first).
fn earliest<'a>(xs: impl IntoIterator<Item = &'a Value>) -> Option<&'a Value> {
    let mut best: Option<&Value> = None;
    for x in xs {
        let ts = x["ts"].as_f64().unwrap_or(f64::NAN);
        if best.is_none_or(|b| ts < b["ts"].as_f64().unwrap_or(f64::NAN)) {
            best = Some(x);
        }
    }
    best
}

/// The value at 1-based rank `ceil(q * n)` of the ascending values.
fn nearest_rank<T: Copy>(sorted: &[T], q: f64) -> T {
    let rank = ((q * sorted.len() as f64).ceil() as usize).max(1);
    sorted[rank - 1]
}

fn pad(stage: &str, n: &str, p50: &str, p95: &str) -> String {
    format!("{stage:<9}{n:>5}{p50:>8}{p95:>8}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Path {
    Speech,
    Vision,
}

impl Path {
    fn name(self) -> &'static str {
        match self {
            Path::Speech => "speech",
            Path::Vision => "vision",
        }
    }
}

struct Sample<'a> {
    say: &'a Value,
    play: Option<&'a Value>,
    utt: Option<&'a Value>,
}

/// The path a `brain.say` belongs to: `audioEndedAt` makes it speech, else `capturedAt` makes it vision (CTRL-LAT-003, CTRL-LAT-011).
fn path_of(say: &Value) -> Option<Path> {
    let t = say["data"]["timing"].as_object()?;
    if t.contains_key("audioEndedAt") {
        return Some(Path::Speech);
    }
    t.contains_key("capturedAt").then_some(Path::Vision)
}

/// `to - from` when both stamps are present (CTRL-LAT-006).
fn span(from: Option<i64>, to: Option<i64>) -> Option<i64> {
    Some(to? - from?)
}

/// The stage durations of one sample (CTRL-LAT-004, CTRL-LAT-012, CTRL-LAT-018 to CTRL-LAT-023, CTRL-LAT-032, CTRL-LAT-033). A prepared reply
/// (one that carries `confirmedAt`) is cut by a single clamp: every boundary from the start of `prep` through the start of `say` is raised
/// to `confirmedAt`, so the stages telescope to `total`. `think` is `focusedAt` to `heldAt`, outside the sum.
// @spec CTRL-LAT-004, CTRL-LAT-012, CTRL-LAT-018, CTRL-LAT-019, CTRL-LAT-020, CTRL-LAT-021, CTRL-LAT-022, CTRL-LAT-023, CTRL-LAT-032, CTRL-LAT-033
fn stages_of(s: &Sample, path: Path) -> Vec<(&'static str, Option<i64>)> {
    let t = &s.say["data"]["timing"];
    let g = |k: &str| stamp(t.get(k));
    let say_ts = stamp(s.say.get("ts"));
    let play_ts = s.play.and_then(|p| stamp(p.get("ts")));
    let utt_ts = s.utt.and_then(|u| stamp(u.get("ts")));
    let confirmed = g("confirmedAt");
    let cut = |v: Option<i64>| match (v, confirmed) {
        (Some(v), Some(c)) => Some(v.max(c)),
        (v, _) => v,
    };
    let focused = g("focusedAt");
    let (llm_start_raw, llm_end_raw, critic_end_raw) =
        (g("llmStartedAt"), g("llmEndedAt"), g("criticEndedAt"));
    let (tool_start_raw, tool_end_raw) = (g("toolStartedAt"), g("toolEndedAt"));
    // A tool wait is its own row only on the speech path, when both stamps are present and it ends by llmEndedAt (CTRL-LAT-004).
    let has_tool = path == Path::Speech
        && matches!((tool_start_raw, tool_end_raw, llm_end_raw), (Some(_), Some(te), Some(le)) if te <= le);
    let (llm_start, llm_end, tool_start, tool_end) = (
        cut(llm_start_raw),
        cut(llm_end_raw),
        cut(tool_start_raw),
        cut(tool_end_raw),
    );
    let critic_end = cut(critic_end_raw);
    let say_start = cut(critic_end_raw.or(llm_end_raw));

    let mut out: Vec<(&'static str, Option<i64>)> = Vec::new();
    if path == Path::Speech {
        let (audio_ended, closed, heard) = (g("audioEndedAt"), g("closedAt"), g("heardAt"));
        out.push(("endpoint", closed.and_then(|_| span(audio_ended, closed))));
        out.push(("stt", span(closed.or(audio_ended), heard)));
        out.push(("salience", span(heard, confirmed.or(focused))));
    } else {
        out.push(("describe", span(g("capturedAt"), g("describedAt"))));
        out.push(("salience", span(g("describedAt"), confirmed.or(focused))));
    }
    // A prepared reply's prep starts at its confirmation, the end of salience (CTRL-LAT-021).
    out.push(("prep", span(confirmed.or(focused), llm_start)));
    if has_tool {
        out.push(("tool", span(tool_start, tool_end)));
        let (before, after) = (span(llm_start, tool_start), span(tool_end, llm_end));
        out.push(("llm", before.zip(after).map(|(b, a)| b + a)));
    } else {
        out.push(("llm", span(llm_start, llm_end)));
    }
    if critic_end_raw.is_some() {
        out.push(("critic", span(llm_end, critic_end)));
    }
    out.push(("say", span(say_start, say_ts)));
    out.push(("tts", span(say_ts, utt_ts)));
    out.push(("sink", span(utt_ts, play_ts)));
    out.push((
        "total",
        span(
            if path == Path::Speech {
                g("audioEndedAt")
            } else {
                g("capturedAt")
            },
            play_ts,
        ),
    ));
    if path == Path::Speech {
        out.push(("think", span(focused, g("heldAt"))));
    }
    out
}

/// One path's table, with the negative-duration line, or its no-sample line.
fn section(samples: &[Sample], path: Path, count: usize) -> Vec<String> {
    if samples.is_empty() {
        return vec![format!(
            "latency: no {}-path samples in the last {count} events",
            path.name()
        )];
    }
    let stages: &[&str] = if path == Path::Speech {
        &SPEECH_STAGES
    } else {
        &VISION_STAGES
    };
    let mut durations: HashMap<&str, Vec<i64>> = stages.iter().map(|s| (*s, Vec::new())).collect();
    let mut omitted: HashMap<&str, usize> = HashMap::new();
    for sample in samples {
        for (stage, value) in stages_of(sample, path) {
            match value {
                None => {}
                Some(v) if v < 0 => *omitted.entry(stage).or_default() += 1,
                Some(v) => durations
                    .get_mut(stage)
                    .expect("a stage of the path")
                    .push(v),
            }
        }
    }
    let mut lines = vec![pad("stage", "n", "p50", "p95")];
    for s in stages {
        let mut sorted = durations.remove(s).unwrap_or_default();
        sorted.sort_unstable();
        lines.push(if sorted.is_empty() {
            pad(s, "0", "-", "-")
        } else {
            pad(
                s,
                &sorted.len().to_string(),
                &nearest_rank(&sorted, 0.5).to_string(),
                &nearest_rank(&sorted, 0.95).to_string(),
            )
        });
    }
    let dropped: Vec<String> = stages
        .iter()
        .filter_map(|s| {
            omitted
                .get(s)
                .filter(|c| **c > 0)
                .map(|c| format!("{s} {c}"))
        })
        .collect();
    if !dropped.is_empty() {
        lines.push(format!(
            "omitted (negative duration): {}",
            dropped.join(", ")
        ));
    }
    lines
}

/// The early-reply lines of the speech section (CTRL-LAT-025 to CTRL-LAT-028): the six counts, each event once, the `early transcripts`
/// line, and the `early stt` row over the distinct `speech.early` events' `sttMs`. Both are absent when there is no early event and every
/// count is zero.
// @spec CTRL-LAT-025, CTRL-LAT-026, CTRL-LAT-027, CTRL-LAT-028
fn early_lines(events: &[Value]) -> Vec<String> {
    // `utteranceId#seq` -> sttMs of the first such event.
    let mut early: HashMap<String, Option<f64>> = HashMap::new();
    let mut retracted = HashSet::new();
    let (mut reused, mut released, mut interjected, mut late) = (
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
    );
    for e in events {
        let d = &e["data"];
        match e["type"].as_str() {
            Some("speech.early") => {
                let key = format!(
                    "{}#{}",
                    js_string(d.get("utteranceId")),
                    js_string(d.get("seq"))
                );
                early
                    .entry(key)
                    .or_insert_with(|| d.get("sttMs").and_then(Value::as_f64));
            }
            Some("speech.retracted") => {
                retracted.insert(format!(
                    "{}#{}",
                    js_string(d.get("utteranceId")),
                    js_string(d.get("seq"))
                ));
            }
            Some("speech.heard") => {
                // Keyed by utteranceId, or by the envelope id when the event carries none (CTRL-LAT-026).
                let key = match d.get("utteranceId") {
                    Some(Value::String(s)) => s.clone(),
                    _ => js_string(e.get("id")),
                };
                if d.get("earlySeq").is_some_and(|v| !v.is_null()) {
                    reused.insert(key.clone());
                }
                if d.get("earlyLate") == Some(&Value::Bool(true)) {
                    late.insert(key);
                }
            }
            Some("brain.say") => {
                // An injected line counts in neither `b` nor `i`; an interjected one counts in `i` only (CTRL-LAT-026).
                if d.get("injected") == Some(&Value::Bool(true)) {
                    continue;
                }
                if d.get("interjected") == Some(&Value::Bool(true)) {
                    interjected.insert(js_string(d.get("id")));
                } else if d["timing"].get("confirmedAt").is_some() {
                    released.insert(js_string(d.get("id")));
                }
            }
            _ => {}
        }
    }
    let counts = [
        early.len(),
        retracted.len(),
        reused.len(),
        released.len(),
        interjected.len(),
        late.len(),
    ];
    if counts.iter().all(|n| *n == 0) {
        return Vec::new();
    }
    let [p, w, r, b, i, l] = counts;
    let mut lines = vec![format!(
        "early transcripts: {p} published, {w} retracted, {r} reused as the final, {b} replies released from a prepared think, {i} interjections spoken, {l} still running at the close"
    )];
    if !early.is_empty() {
        let mut sorted: Vec<f64> = early
            .values()
            .filter_map(|v| v.filter(|f| f.is_finite()))
            .collect();
        sorted.sort_by(f64::total_cmp);
        lines.push(if sorted.is_empty() {
            pad("early stt", &early.len().to_string(), "-", "-")
        } else {
            pad(
                "early stt",
                &early.len().to_string(),
                &js_number(nearest_rank(&sorted, 0.5)),
                &js_number(nearest_rank(&sorted, 0.95)),
            )
        });
    }
    lines
}

/// The per-stage report over bus history, oldest event first, as a `speech path` and a `vision path` section: one sample per answer line
/// (a `brain.say`), its stages from the stamps and the joined `voice.utterance` / `voice.playing`. `count` is the number of events asked
/// for, which the no-sample lines print.
// @spec CTRL-LAT-003, CTRL-LAT-004, CTRL-LAT-005, CTRL-LAT-006, CTRL-LAT-007, CTRL-LAT-008, CTRL-LAT-011, CTRL-LAT-012, CTRL-LAT-013
// @spec CTRL-LAT-014, CTRL-LAT-015, CTRL-LAT-016, CTRL-LAT-024, CTRL-LAT-029
pub fn latency_report(events: &[Value], count: usize) -> Vec<String> {
    let mut utterances: HashMap<&str, Vec<&Value>> = HashMap::new();
    let mut playing: HashMap<&str, Vec<&Value>> = HashMap::new();
    let mut said: Vec<(&str, Vec<&Value>)> = Vec::new();
    let mut said_at: HashMap<&str, usize> = HashMap::new();
    for e in events {
        match e["type"].as_str() {
            Some("brain.say") => {
                let d = &e["data"];
                // An injected line (a dashboard test) and an interjected one (it answers a pause, not the end of speech) are no sample.
                if truthy(d.get("injected")) || truthy(d.get("interjected")) {
                    continue;
                }
                let Some(id) = d["id"].as_str() else { continue };
                let at = *said_at.entry(id).or_insert_with(|| {
                    said.push((id, Vec::new()));
                    said.len() - 1
                });
                said[at].1.push(e);
            }
            Some(kind @ ("voice.utterance" | "voice.playing")) => {
                // A streamed line is one sample measured on clause 0; later clauses' events are ignored (CTRL-LAT-015).
                if e["data"]["seq"].as_f64() != Some(0.0) {
                    continue;
                }
                let Some(id) = e["data"]["id"].as_str() else {
                    continue;
                };
                let m = if kind == "voice.utterance" {
                    &mut utterances
                } else {
                    &mut playing
                };
                m.entry(id).or_default().push(e);
            }
            _ => {}
        }
    }

    // One sample per id: the first speech-path `brain.say` of the id, else its first vision-path one (CTRL-LAT-003, CTRL-LAT-011).
    let (mut speech, mut vision): (Vec<Sample>, Vec<Sample>) = (Vec::new(), Vec::new());
    for (id, says) in &said {
        let (path, say) = match says.iter().find(|s| path_of(s) == Some(Path::Speech)) {
            Some(s) => (Path::Speech, *s),
            None => match says.iter().find(|s| path_of(s) == Some(Path::Vision)) {
                Some(s) => (Path::Vision, *s),
                None => continue,
            },
        };
        let plays: &[&Value] = playing.get(id).map_or(&[], Vec::as_slice);
        let real = plays
            .iter()
            .copied()
            .filter(|p| p["data"]["sink"].as_str() != Some("virtual"));
        let sample = Sample {
            say,
            play: earliest(real).or_else(|| earliest(plays.iter().copied())),
            utt: earliest(
                utterances
                    .get(id)
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .copied(),
            ),
        };
        if path == Path::Speech {
            speech.push(sample)
        } else {
            vision.push(sample)
        }
    }

    let mut out = vec!["speech path".to_string()];
    out.extend(section(&speech, Path::Speech, count));
    out.extend(early_lines(events));
    out.push(String::new());
    out.push("vision path".into());
    out.extend(section(&vision, Path::Vision, count));
    out
}
