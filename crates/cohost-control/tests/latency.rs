//! The latency report over bus history (CTRL-LAT-*), ported from the TypeScript tests.

use cohost_control::latency::latency_report;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

static N: AtomicU64 = AtomicU64::new(0);
const T: i64 = 1_000_000;

fn ev(kind: &str, ts: i64, data: Value) -> Value {
    json!({"id": format!("{ts}-{}", N.fetch_add(1, Ordering::SeqCst)), "type": kind, "ts": ts, "source": "t", "data": data})
}

/// `base` with each override applied; a `null` override removes the key (JavaScript's `undefined`).
fn with(base: &Value, over: Value) -> Value {
    let mut m = base.as_object().unwrap().clone();
    for (k, v) in over.as_object().unwrap() {
        if v.is_null() {
            m.remove(k);
        } else {
            m.insert(k.clone(), v.clone());
        }
    }
    Value::Object(m)
}

fn full() -> Value {
    json!({"audioEndedAt": T, "heardAt": T + 400, "focusedAt": T + 1000, "llmStartedAt": T + 1100, "llmEndedAt": T + 2100, "criticEndedAt": T + 2400})
}

#[derive(Default)]
struct Line {
    timing: Option<Value>,
    say: Option<Value>,
    utt: Option<Option<i64>>,
    playing: Option<Vec<(i64, &'static str)>>,
}

fn line(id: &str, o: Line) -> Vec<Value> {
    let timing = with(&full(), o.timing.unwrap_or(json!({})));
    let mut say = json!({"id": id, "text": "hi", "emotion": "happy", "timing": timing});
    say = with(&say, o.say.unwrap_or(json!({})));
    let mut out = vec![ev("brain.say", T + 2450, say)];
    match o.utt {
        None => out.push(ev("voice.utterance", T + 2950, json!({"id": id, "seq": 0}))),
        Some(Some(t)) => out.push(ev("voice.utterance", T + t, json!({"id": id, "seq": 0}))),
        Some(None) => {}
    }
    for (ts, sink) in o.playing.unwrap_or(vec![(T + 3000, "discord")]) {
        out.push(ev(
            "voice.playing",
            ts,
            json!({"id": id, "seq": 0, "sink": sink}),
        ));
    }
    out
}

fn speech(out: &[String]) -> Vec<String> {
    assert_eq!(out[0], "speech path");
    let end = out.iter().position(|l| l.is_empty()).unwrap();
    out[1..end].to_vec()
}

fn vision(out: &[String]) -> Vec<String> {
    let i = out
        .iter()
        .position(|l| l == "vision path")
        .expect("vision section");
    out[i + 1..].to_vec()
}

/// `(n, p50, p95)` of the row of `stage` among `rows`.
fn row(rows: &[String], stage: &str) -> (String, String, String) {
    let r = rows
        .iter()
        .find(|l| l.len() >= 9 && l[..9].trim() == stage)
        .unwrap_or_else(|| panic!("no row {stage} in {rows:?}"));
    let parts: Vec<&str> = r[9..].split_whitespace().collect();
    (parts[0].into(), parts[1].into(), parts[2].into())
}
fn p50(rows: &[String], stage: &str) -> i64 {
    row(rows, stage).1.parse().unwrap()
}
fn n(rows: &[String], stage: &str) -> String {
    row(rows, stage).0
}
fn report(events: &[Value]) -> Vec<String> {
    latency_report(events, 5000)
}
fn cat(parts: Vec<Vec<Value>>) -> Vec<Value> {
    parts.into_iter().flatten().collect()
}

const SUM: [&str; 10] = [
    "endpoint", "stt", "salience", "prep", "llm", "tool", "critic", "say", "tts", "sink",
];
fn sum(rows: &[String]) -> i64 {
    SUM.iter()
        .map(|s| if n(rows, s) == "0" { 0 } else { p50(rows, s) })
        .sum()
}

// @spec CTRL-LAT-003, CTRL-LAT-004, CTRL-LAT-005
#[test]
fn a_fully_stamped_line_has_nine_stages_in_the_documented_layout() {
    let out = report(&line("a", Line::default()));
    assert_eq!(
        out[..14],
        [
            "speech path",
            "stage        n     p50     p95",
            "endpoint     0       -       -",
            "stt          1     400     400",
            "salience     1     600     600",
            "prep         1     100     100",
            "llm          1    1000    1000",
            "tool         0       -       -",
            "critic       1     300     300",
            "say          1      50      50",
            "tts          1     500     500",
            "sink         1      50      50",
            "total        1    3000    3000",
            "think        0       -       -",
        ]
    );
    assert_eq!(out[14], "");
    assert_eq!(out[15], "vision path");
}

// @spec CTRL-LAT-004
#[test]
fn with_no_critic_stamp_say_starts_at_llm_end() {
    let timing = with(&full(), json!({"criticEndedAt": null}));
    let events = vec![
        ev(
            "brain.say",
            T + 2450,
            json!({"id": "a", "text": "hi", "emotion": "happy", "timing": timing}),
        ),
        ev("voice.utterance", T + 2950, json!({"id": "a", "seq": 0})),
        ev(
            "voice.playing",
            T + 3000,
            json!({"id": "a", "seq": 0, "sink": "discord"}),
        ),
    ];
    let rows = speech(&report(&events));
    assert_eq!(row(&rows, "critic"), ("0".into(), "-".into(), "-".into()));
    assert_eq!(p50(&rows, "say"), 350);
    assert_eq!(p50(&rows, "total"), 3000);
}

// @spec CTRL-LAT-004
#[test]
fn lines_in_flight_count_for_the_stages_they_completed() {
    let events = cat(vec![
        line(
            "noutt",
            Line {
                utt: Some(None),
                playing: Some(vec![]),
                ..Default::default()
            },
        ),
        line(
            "flight",
            Line {
                playing: Some(vec![]),
                ..Default::default()
            },
        ),
    ]);
    let rows = speech(&report(&events));
    assert_eq!(n(&rows, "stt"), "2");
    assert_eq!(n(&rows, "say"), "2");
    assert_eq!(n(&rows, "tts"), "1");
    assert_eq!(n(&rows, "sink"), "0");
    assert_eq!(n(&rows, "total"), "0");
}

// @spec CTRL-LAT-003, CTRL-LAT-029
#[test]
fn injected_interjected_and_stampless_lines_are_not_speech_samples() {
    let events = cat(vec![
        line(
            "chat",
            Line {
                timing: Some(json!({"audioEndedAt": null})),
                ..Default::default()
            },
        ),
        line(
            "inj",
            Line {
                say: Some(json!({"injected": true})),
                ..Default::default()
            },
        ),
        line(
            "ij",
            Line {
                say: Some(json!({"interjected": true})),
                ..Default::default()
            },
        ),
        line("real", Line::default()),
    ]);
    assert_eq!(n(&speech(&report(&events)), "total"), "1");
}

// @spec CTRL-LAT-003
#[test]
fn duplicates_use_the_first_say_and_the_earliest_events() {
    let mut events = line(
        "a",
        Line {
            playing: Some(vec![(T + 3000, "discord"), (T + 9000, "discord")]),
            ..Default::default()
        },
    );
    events.push(ev(
        "brain.say",
        T + 8000,
        json!({"id": "a", "text": "hi", "emotion": "happy", "timing": full()}),
    ));
    events.push(ev(
        "voice.utterance",
        T + 8500,
        json!({"id": "a", "seq": 0}),
    ));
    let rows = speech(&report(&events));
    assert_eq!(n(&rows, "total"), "1");
    assert_eq!(p50(&rows, "total"), 3000);
    assert_eq!(p50(&rows, "tts"), 500);
}

// @spec CTRL-LAT-003, CTRL-LAT-015
#[test]
fn the_real_sink_wins_over_virtual() {
    let both = line(
        "a",
        Line {
            playing: Some(vec![(T + 2960, "virtual"), (T + 3000, "discord")]),
            ..Default::default()
        },
    );
    let rows = speech(&report(&both));
    assert_eq!(p50(&rows, "total"), 3000);
    assert_eq!(p50(&rows, "sink"), 50);
    let virt = line(
        "b",
        Line {
            playing: Some(vec![(T + 3100, "virtual"), (T + 2960, "virtual")]),
            ..Default::default()
        },
    );
    assert_eq!(p50(&speech(&report(&virt)), "total"), 2960);
}

// @spec CTRL-LAT-005
#[test]
fn percentiles_are_nearest_rank() {
    let events: Vec<Value> = (1..=20)
        .flat_map(|i| {
            line(
                &format!("l{i}"),
                Line {
                    timing: Some(json!({"heardAt": T + i * 10})),
                    ..Default::default()
                },
            )
        })
        .collect();
    let rows = speech(&report(&events));
    assert_eq!(row(&rows, "stt"), ("20".into(), "100".into(), "190".into()));
    assert_eq!(
        row(&speech(&report(&line("x", Line::default()))), "stt").2,
        "400"
    );
}

// @spec CTRL-LAT-006
#[test]
fn bad_stamps_drop_only_the_stages_that_use_them() {
    let events = cat(vec![
        line(
            "frac",
            Line {
                timing: Some(json!({"heardAt": T as f64 + 400.5})),
                ..Default::default()
            },
        ),
        line(
            "neg",
            Line {
                timing: Some(json!({"llmStartedAt": -5})),
                ..Default::default()
            },
        ),
        line(
            "str",
            Line {
                timing: Some(json!({"focusedAt": "x"})),
                ..Default::default()
            },
        ),
        line(
            "missing",
            Line {
                timing: Some(json!({"llmEndedAt": null})),
                ..Default::default()
            },
        ),
    ]);
    let rows = speech(&report(&events));
    assert_eq!(n(&rows, "stt"), "3");
    assert_eq!(n(&rows, "salience"), "2");
    assert_eq!(n(&rows, "total"), "4");
}

// @spec CTRL-LAT-007
#[test]
fn negative_durations_are_left_out_and_counted() {
    let bad = cat(vec![
        line("a", Line::default()),
        line(
            "b",
            Line {
                timing: Some(json!({"heardAt": T - 50})),
                ..Default::default()
            },
        ),
    ]);
    let rows = speech(&report(&bad));
    assert_eq!(row(&rows, "stt"), ("1".into(), "400".into(), "400".into()));
    assert_eq!(rows.len(), 14);
    assert_eq!(rows[13], "omitted (negative duration): stt 1");
    let two = cat(vec![
        line("a", Line::default()),
        line(
            "b",
            Line {
                timing: Some(json!({"heardAt": T - 50, "llmStartedAt": T + 3000})),
                ..Default::default()
            },
        ),
    ]);
    assert_eq!(
        speech(&report(&two))[13],
        "omitted (negative duration): stt 1, llm 1"
    );
    assert!(
        !speech(&report(&line("a", Line::default())))
            .iter()
            .any(|l| l.contains("omitted"))
    );
}

// @spec CTRL-LAT-008, CTRL-LAT-013, CTRL-LAT-014
#[test]
fn no_samples_print_a_titled_line_per_section() {
    let out = latency_report(&[], 7);
    assert_eq!(
        out,
        [
            "speech path",
            "latency: no speech-path samples in the last 7 events",
            "",
            "vision path",
            "latency: no vision-path samples in the last 7 events"
        ]
    );
    let none = line(
        "x",
        Line {
            timing: Some(json!({"audioEndedAt": null})),
            ..Default::default()
        },
    );
    assert!(
        report(&none)
            .join("\n")
            .contains("no speech-path samples in the last 5000 events")
    );
}

fn vtiming() -> Value {
    json!({"capturedAt": T, "describedAt": T + 800, "focusedAt": T + 1000, "llmStartedAt": T + 1100, "llmEndedAt": T + 2100, "criticEndedAt": T + 2400})
}
fn vline(id: &str, timing: Value, say: Value) -> Vec<Value> {
    let s = with(
        &json!({"id": id, "text": "hi", "emotion": "happy", "timing": with(&vtiming(), timing)}),
        say,
    );
    vec![
        ev("brain.say", T + 2450, s),
        ev("voice.utterance", T + 2950, json!({"id": id, "seq": 0})),
        ev(
            "voice.playing",
            T + 3000,
            json!({"id": id, "seq": 0, "sink": "discord"}),
        ),
    ]
}

// @spec CTRL-LAT-011, CTRL-LAT-012, CTRL-LAT-013
#[test]
fn a_vision_line_is_measured_from_capture() {
    let out = report(&vline("v", json!({}), json!({})));
    assert_eq!(
        speech(&out),
        ["latency: no speech-path samples in the last 5000 events"]
    );
    assert_eq!(
        vision(&out),
        [
            "stage        n     p50     p95",
            "describe     1     800     800",
            "salience     1     200     200",
            "prep         1     100     100",
            "llm          1    1000    1000",
            "critic       1     300     300",
            "say          1      50      50",
            "tts          1     500     500",
            "sink         1      50      50",
            "total        1    3000    3000",
        ]
    );
}

// @spec CTRL-LAT-011
#[test]
fn paths_are_chosen_by_the_stamps() {
    let events = cat(vec![
        line("speech", Line::default()),
        vline("vis", json!({}), json!({})),
        vline("both", json!({"audioEndedAt": T}), json!({})),
        vline("inj", json!({}), json!({"injected": true})),
        vline("none", json!({"capturedAt": null}), json!({})),
    ]);
    let out = report(&events);
    assert_eq!(n(&speech(&out), "total"), "2");
    assert_eq!(n(&vision(&out), "total"), "1");
}

// @spec CTRL-LAT-012
#[test]
fn vision_stages_skip_what_is_missing_and_count_negative_ones() {
    let timing = with(&vtiming(), json!({"criticEndedAt": null}));
    let only = vec![ev(
        "brain.say",
        T + 2450,
        json!({"id": "a", "text": "hi", "emotion": "happy", "timing": timing}),
    )];
    let v = vision(&report(&only));
    assert_eq!(row(&v, "critic"), ("0".into(), "-".into(), "-".into()));
    assert_eq!(p50(&v, "say"), 350);
    assert_eq!(n(&v, "tts"), "0");

    let events = cat(vec![
        vline("ok", json!({}), json!({})),
        vline("frac", json!({"describedAt": T as f64 + 800.5}), json!({})),
        vline("neg", json!({"describedAt": T - 50}), json!({})),
    ]);
    let out = report(&events);
    let v = vision(&out);
    assert_eq!(
        row(&v, "describe"),
        ("1".into(), "800".into(), "800".into())
    );
    assert_eq!(n(&v, "salience"), "2");
    assert_eq!(n(&v, "total"), "3");
    assert_eq!(v.last().unwrap(), "omitted (negative duration): describe 1");
    assert!(!speech(&out).join("\n").contains("omitted"));
}

/// A clause: its `seq`, its utterance time and its playing events.
type Clause<'a> = (i64, i64, Vec<(i64, &'a str)>);

fn streamed(id: &str, clauses: &[Clause]) -> Vec<Value> {
    let mut out = vec![ev(
        "brain.say",
        T + 2450,
        json!({"id": id, "text": "first", "more": true, "emotion": "happy", "timing": full()}),
    )];
    for (seq, utt, playing) in clauses {
        out.push(ev("voice.utterance", *utt, json!({"id": id, "seq": seq})));
        for (ts, sink) in playing {
            out.push(ev(
                "voice.playing",
                *ts,
                json!({"id": id, "seq": seq, "sink": sink}),
            ));
        }
    }
    out.push(ev(
        "brain.clause",
        T + 3400,
        json!({"id": id, "seq": 1, "text": "second"}),
    ));
    out
}

// @spec CTRL-LAT-015, CTRL-LAT-016
#[test]
fn a_streamed_line_is_one_sample_measured_on_clause_zero() {
    let clauses = [
        (0, T + 2950, vec![(T + 3000, "discord")]),
        (1, T + 3500, vec![(T + 5000, "discord")]),
        (2, T + 4000, vec![(T + 7000, "discord")]),
    ];
    let rows = speech(&report(&streamed("s", &clauses)));
    for s in [
        "stt", "salience", "prep", "llm", "critic", "say", "tts", "sink", "total",
    ] {
        assert_eq!(n(&rows, s), "1", "{s}");
    }
    assert_eq!(p50(&rows, "total"), 3000);
    assert_eq!(p50(&rows, "llm"), 1000);

    let real = [
        (1, T + 2900, vec![(T + 2900, "discord")]),
        (
            0,
            T + 2950,
            vec![
                (T + 2960, "virtual"),
                (T + 3100, "discord"),
                (T + 3050, "dashboard"),
            ],
        ),
    ];
    assert_eq!(p50(&speech(&report(&streamed("a", &real))), "total"), 3050);
    let virt = [
        (
            0,
            T + 2950,
            vec![(T + 3100, "virtual"), (T + 2960, "virtual")],
        ),
        (1, T + 3000, vec![(T + 3010, "discord")]),
    ];
    assert_eq!(p50(&speech(&report(&streamed("b", &virt))), "total"), 2960);

    let unplayed = [
        (0, T + 2950, vec![]),
        (1, T + 3000, vec![(T + 3100, "discord")]),
    ];
    let rows = speech(&report(&streamed("c", &unplayed)));
    assert_eq!(n(&rows, "tts"), "1");
    assert_eq!(n(&rows, "sink"), "0");
    assert_eq!(n(&rows, "total"), "0");

    let slow = [
        (0, T + 3300, vec![(T + 3900, "discord")]),
        (1, T + 3400, vec![(T + 4000, "discord")]),
    ];
    let rows = speech(&report(&streamed("e", &slow)));
    assert_eq!(p50(&rows, "tts"), 850);
    assert_eq!(p50(&rows, "sink"), 600);
}

// @spec CTRL-LAT-017
#[test]
fn a_tool_start_without_an_end_gives_no_tool_stage() {
    let rows = speech(&report(&line(
        "t",
        Line {
            timing: Some(json!({"toolStartedAt": T + 1500})),
            ..Default::default()
        },
    )));
    assert_eq!(n(&rows, "tool"), "0");
    assert_eq!(p50(&rows, "llm"), 1000);
}

fn spec_sample(
    id: &str,
    timing: Value,
    say_ts: i64,
    utt_ts: i64,
    play_ts: i64,
    say: Value,
) -> Vec<Value> {
    let s = with(
        &json!({"id": id, "text": "hi", "emotion": "happy", "timing": with(&json!({"audioEndedAt": T}), timing)}),
        say,
    );
    vec![
        ev("brain.say", say_ts, s),
        ev("voice.utterance", utt_ts, json!({"id": id, "seq": 0})),
        ev(
            "voice.playing",
            play_ts,
            json!({"id": id, "seq": 0, "sink": "discord"}),
        ),
    ]
}
fn ordinary_timing() -> Value {
    json!({"closedAt": T + 300, "heardAt": T + 400, "focusedAt": T + 1000, "llmStartedAt": T + 1100, "llmEndedAt": T + 2100, "criticEndedAt": T + 2400})
}
fn ordinary(extra: Value, id: &str) -> Vec<Value> {
    spec_sample(
        id,
        with(&ordinary_timing(), extra),
        T + 2450,
        T + 2950,
        T + 3000,
        json!({}),
    )
}

// @spec CTRL-LAT-018, CTRL-LAT-019, CTRL-LAT-022, CTRL-LAT-032, CTRL-LAT-033
#[test]
fn endpoint_and_stt_follow_closed_at() {
    let rows = speech(&report(&ordinary(json!({}), "a")));
    assert_eq!(p50(&rows, "endpoint"), 300);
    assert_eq!(p50(&rows, "stt"), 100);
    assert_eq!(sum(&rows), 3000);
    let rows = speech(&report(&ordinary(json!({"closedAt": null}), "a")));
    assert_eq!(row(&rows, "endpoint"), ("0".into(), "-".into(), "-".into()));
    assert_eq!(p50(&rows, "stt"), 400);
    assert_eq!(sum(&rows), 3000);
}

// @spec CTRL-LAT-004, CTRL-LAT-022
#[test]
fn a_tool_wait_is_its_own_stage_and_llm_excludes_it() {
    let rows = speech(&report(&ordinary(
        json!({"toolStartedAt": T + 1300, "toolEndedAt": T + 1800}),
        "a",
    )));
    assert_eq!(p50(&rows, "tool"), 500);
    assert_eq!(p50(&rows, "llm"), 500);
    assert_eq!(sum(&rows), 3000);
}

fn prepared(timing: Value, say_ts: i64, utt_ts: i64, play_ts: i64) -> Vec<String> {
    speech(&report(&spec_sample(
        "a",
        timing,
        say_ts,
        utt_ts,
        play_ts,
        json!({}),
    )))
}

// @spec CTRL-LAT-020, CTRL-LAT-021, CTRL-LAT-022, CTRL-LAT-023, CTRL-LAT-024
#[test]
fn a_prepared_reply_is_cut_at_its_confirmation() {
    let t = json!({"closedAt": T + 300, "heardAt": T + 400, "focusedAt": T + 100, "llmStartedAt": T + 150, "llmEndedAt": T + 800, "criticEndedAt": T + 900, "heldAt": T + 850, "confirmedAt": T + 1000});
    let rows = prepared(t.clone(), T + 1050, T + 1550, T + 1600);
    assert_eq!(p50(&rows, "endpoint"), 300);
    assert_eq!(p50(&rows, "salience"), 600);
    for s in ["prep", "llm", "critic"] {
        assert_eq!(p50(&rows, s), 0, "{s}");
    }
    assert_eq!(p50(&rows, "say"), 50);
    assert_eq!(sum(&rows), 1600);
    assert_eq!(p50(&rows, "think"), 750);
    let at = |s: &str| rows.iter().position(|l| l[..9].trim() == s).unwrap();
    assert!(at("think") > at("total"));
    let rows = prepared(
        with(&t, json!({"heldAt": null})),
        T + 1050,
        T + 1550,
        T + 1600,
    );
    assert_eq!(row(&rows, "think"), ("0".into(), "-".into(), "-".into()));

    let across = json!({"closedAt": T + 300, "heardAt": T + 400, "focusedAt": T + 100, "llmStartedAt": T + 150, "llmEndedAt": T + 1400, "criticEndedAt": T + 1600, "confirmedAt": T + 1000});
    let rows = prepared(across, T + 1650, T + 2150, T + 2200);
    assert_eq!(
        (p50(&rows, "llm"), p50(&rows, "critic"), sum(&rows)),
        (400, 200, 2200)
    );

    let no_critic = json!({"closedAt": T + 300, "heardAt": T + 400, "focusedAt": T + 100, "llmStartedAt": T + 150, "llmEndedAt": T + 1500, "confirmedAt": T + 1000});
    let rows = prepared(no_critic, T + 1550, T + 2050, T + 2100);
    assert_eq!(
        (
            n(&rows, "critic"),
            p50(&rows, "llm"),
            p50(&rows, "say"),
            sum(&rows)
        ),
        ("0".to_string(), 500, 50, 2100)
    );

    let tool = json!({"closedAt": T + 300, "heardAt": T + 400, "focusedAt": T + 100, "llmStartedAt": T + 150, "toolStartedAt": T + 500, "toolEndedAt": T + 1200, "llmEndedAt": T + 1500, "confirmedAt": T + 1000});
    let rows = prepared(tool, T + 1550, T + 2050, T + 2100);
    assert_eq!(
        (
            p50(&rows, "prep"),
            p50(&rows, "tool"),
            p50(&rows, "llm"),
            sum(&rows)
        ),
        (0, 200, 300, 2100)
    );

    let tool_early = json!({"closedAt": T + 300, "heardAt": T + 400, "focusedAt": T + 100, "llmStartedAt": T + 150, "toolStartedAt": T + 300, "toolEndedAt": T + 700, "llmEndedAt": T + 1200, "confirmedAt": T + 1000});
    let rows = prepared(tool_early, T + 1250, T + 1750, T + 1800);
    assert_eq!(
        (p50(&rows, "tool"), p50(&rows, "llm"), sum(&rows)),
        (0, 200, 1800)
    );

    let late_focus = json!({"closedAt": T + 300, "heardAt": T + 400, "focusedAt": T + 1200, "llmStartedAt": T + 1300, "llmEndedAt": T + 1500, "confirmedAt": T + 1000});
    let rows = prepared(late_focus, T + 1550, T + 2050, T + 2100);
    assert_eq!(
        (
            p50(&rows, "salience"),
            p50(&rows, "prep"),
            p50(&rows, "llm"),
            sum(&rows)
        ),
        (600, 300, 200, 2100)
    );
}

// @spec CTRL-LAT-003
#[test]
fn the_sample_is_the_first_say_of_an_id_that_has_audio_ended_at() {
    let mut events = vec![ev(
        "brain.say",
        T + 100,
        json!({"id": "d", "text": "x", "emotion": "happy", "timing": {"capturedAt": T}}),
    )];
    events.extend(ordinary(json!({}), "d"));
    let rows = speech(&report(&events));
    assert_eq!(
        (n(&rows, "total"), p50(&rows, "total")),
        ("1".to_string(), 3000)
    );
}

fn early(utterance: &str, seq: i64, stt: i64) -> Value {
    ev(
        "speech.early",
        T + seq,
        json!({"speaker": "s", "source": "perf", "text": "t", "utteranceId": utterance, "seq": seq, "sttMs": stt}),
    )
}
fn heard(extra: Value) -> Value {
    ev(
        "speech.heard",
        T + 5,
        with(&json!({"speaker": "s", "text": "t"}), extra),
    )
}
fn retracted(u: &str, seq: i64) -> Value {
    ev(
        "speech.retracted",
        T + 10,
        json!({"speaker": "s", "source": "perf", "utteranceId": u, "seq": seq}),
    )
}
fn early_line(rows: &[String]) -> Option<&String> {
    rows.iter().find(|l| l.starts_with("early transcripts:"))
}

// @spec CTRL-LAT-025, CTRL-LAT-026, CTRL-LAT-029
#[test]
fn the_early_line_carries_six_counts_each_event_once() {
    let mut events = vec![
        early("u1", 0, 100),
        early("u1", 0, 100),
        early("u1", 1, 100),
        early("u2", 0, 100),
        retracted("u1", 0),
        heard(json!({"utteranceId": "u1", "earlySeq": 1})),
        heard(json!({"utteranceId": "u3", "earlySeq": 0})),
        heard(json!({"utteranceId": "u4", "earlyLate": true})),
    ];
    events.extend(ordinary(json!({"confirmedAt": T + 2400}), "b1"));
    events.extend(ordinary(json!({"confirmedAt": T + 2400}), "b1"));
    for _ in 0..2 {
        events.extend(spec_sample(
            "i1",
            ordinary_timing(),
            T + 2450,
            T + 2950,
            T + 3000,
            json!({"interjected": true}),
        ));
    }
    events.extend(spec_sample(
        "j1",
        with(&ordinary_timing(), json!({"confirmedAt": T + 2400})),
        T + 2450,
        T + 2950,
        T + 3000,
        json!({"injected": true}),
    ));
    let rows = speech(&report(&events));
    assert_eq!(
        early_line(&rows).unwrap(),
        "early transcripts: 3 published, 1 retracted, 2 reused as the final, 1 replies released from a prepared think, 1 interjections spoken, 1 still running at the close"
    );
}

// @spec CTRL-LAT-025, CTRL-LAT-027, CTRL-LAT-028
#[test]
fn the_early_line_follows_the_omitted_line_and_early_stt_follows_it() {
    let mut events = ordinary(json!({"closedAt": T + 500}), "a");
    events.push(retracted("u", 0));
    let rows = speech(&report(&events));
    let omitted = rows
        .iter()
        .position(|l| l.starts_with("omitted (negative duration):"))
        .unwrap();
    let line = rows
        .iter()
        .position(|l| l.starts_with("early transcripts:"))
        .unwrap();
    assert!(line > omitted);
    assert!(rows[line].starts_with("early transcripts: 0 published, 1 retracted, 0 reused"));
    assert!(
        !rows.iter().any(|l| l.starts_with("early stt")),
        "no speech.early: no early stt row"
    );

    let clean = speech(&report(&ordinary(json!({}), "a")));
    assert!(early_line(&clean).is_none());
    assert!(!clean.iter().any(|l| l.starts_with("early stt")));

    let mut events = ordinary(json!({}), "a");
    events.extend(
        [100, 200, 300, 400]
            .iter()
            .enumerate()
            .map(|(i, s)| early(&format!("u{i}"), 0, *s)),
    );
    let rows = speech(&report(&events));
    let line = rows
        .iter()
        .position(|l| l.starts_with("early transcripts:"))
        .unwrap();
    assert_eq!(
        rows[line + 1],
        format!("{:<9}{:>5}{:>8}{:>8}", "early stt", "4", "200", "400")
    );
}

// @spec CTRL-LAT-008, CTRL-LAT-025
#[test]
fn with_no_sample_the_early_lines_follow_the_no_sample_line() {
    let out = report(&[retracted("u", 0)]);
    assert_eq!(
        out[1],
        "latency: no speech-path samples in the last 5000 events"
    );
    assert_eq!(
        out[2],
        "early transcripts: 0 published, 1 retracted, 0 reused as the final, 0 replies released from a prepared think, 0 interjections spoken, 0 still running at the close"
    );
}

// @spec CTRL-LAT-026
#[test]
fn reused_and_late_fall_back_to_the_envelope_id() {
    let events = vec![
        heard(json!({"earlySeq": 0})),
        heard(json!({"earlyLate": true})),
    ];
    let rows = speech(&report(&events));
    assert_eq!(
        early_line(&rows).unwrap(),
        "early transcripts: 0 published, 0 retracted, 1 reused as the final, 0 replies released from a prepared think, 0 interjections spoken, 1 still running at the close"
    );
}
