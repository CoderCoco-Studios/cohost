//! The bus event schemas: the crate's payloads against the zod schemas of `packages/bus/src/events.ts`, over the golden corpora the
//! TypeScript generator `golden/events.mts` records (DSRV-EVT-001, -004 to -011), and stream entries and publishes against the real
//! `Bus.recent` and `Bus.publish`.
use cohost_bus::transport::RawEntry;
use cohost_dashboard::events::{
    EVENT_TYPES, Issue, Json, Refusal, decode, describe, normalise, publish_fields,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn golden(name: &str) -> Value {
    let path = crate_dir().join("tests/golden").join(name);
    serde_json::from_str(
        &std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    )
    .expect("golden file is JSON")
}

/// What the crate makes of a payload text: the normalised JSON text, or None with the dotted path of each issue for a refusal.
fn crate_verdict(event_type: &str, text: &str) -> (Option<String>, Vec<String>) {
    let Some(payload) = Json::parse(text) else {
        return (None, Vec::new());
    };
    match normalise(event_type, payload) {
        Ok(j) => (Some(j.stringify()), Vec::new()),
        Err(Refusal::Invalid(issues)) => (None, issues.iter().map(Issue::path_text).collect()),
        Err(other) => panic!("{event_type}: {other:?}"),
    }
}

fn mismatches(cases: &Value) -> (usize, Vec<String>) {
    let list = cases["cases"].as_array().expect("cases");
    let mut bad = Vec::new();
    for c in list {
        let (event_type, text) = (c[0].as_str().unwrap(), c[1].as_str().unwrap());
        let want = c[2].as_str().map(str::to_owned);
        let want_paths: Vec<String> = c
            .get(3)
            .map(|p| {
                p.as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s.as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let (got, got_paths) = crate_verdict(event_type, text);
        if got != want || got_paths != want_paths {
            bad.push(format!(
                "{event_type} {text}\n    zod:   {want:?} {want_paths:?}\n    crate: {got:?} {got_paths:?}"
            ));
        }
    }
    (list.len(), bad)
}

// @spec DSRV-EVT-005, DSRV-EVT-006, DSRV-EVT-007, DSRV-EVT-018, DSRV-EVT-019
#[test]
fn every_payload_of_the_corpus_gets_the_verdict_the_text_and_the_issue_paths_zod_gave() {
    let cases = golden("events-cases.json");
    let (n, bad) = mismatches(&cases);
    assert!(n > 5000, "the corpus is {n} cases");
    assert!(
        bad.is_empty(),
        "{} of {n} cases differ from zod; the first:\n{}",
        bad.len(),
        bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}

/// A golden number is read as a double whatever it was written as, as the catalog's `describe` writes one; a refinement's hash is `rule`.
fn comparable(v: &Value) -> Value {
    match v {
        Value::Number(n) => serde_json::json!(n.as_f64().unwrap()),
        Value::Array(a) => Value::Array(a.iter().map(comparable).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| {
                    let x = if k == "rules" {
                        Value::Array(vec![Value::from("rule"); x.as_array().unwrap().len()])
                    } else {
                        comparable(x)
                    };
                    (k.clone(), x)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

// @spec DSRV-EVT-016
#[test]
fn the_crates_schema_of_each_type_has_the_structure_the_committed_fingerprint_records() {
    let fingerprints = golden("events-schemas.json");
    let committed = fingerprints.as_object().unwrap();
    assert_eq!(
        committed.keys().map(String::as_str).collect::<Vec<_>>(),
        EVENT_TYPES,
        "the fingerprints are those of the event types, in order"
    );
    let mut bad = Vec::new();
    for t in EVENT_TYPES {
        let want = comparable(&committed[*t]);
        let got = comparable(&describe(t).expect("a type of the list"));
        if want != got {
            bad.push(format!("{t}\n    zod:   {want}\n    crate: {got}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} schemas of the crate differ from the committed fingerprints; the first:\n{}",
        bad.len(),
        bad.iter().take(3).cloned().collect::<Vec<_>>().join("\n")
    );
}

// @spec DSRV-EVT-016
#[test]
fn the_fingerprint_check_has_teeth_it_sees_a_member_a_bound_and_a_rule_that_differ() {
    let committed = golden("events-schemas.json");
    let mut t = committed["brain.status"].clone();
    assert_eq!(
        comparable(&t),
        comparable(&describe("brain.status").unwrap())
    );
    t["fields"].as_array_mut().unwrap().push(
        serde_json::json!({"name": "extra", "absent": "optional", "schema": {"kind": "string"}}),
    );
    assert_ne!(
        comparable(&t),
        comparable(&describe("brain.status").unwrap())
    );
    let mut seq = committed["brain.clause"]["fields"][1]["schema"].clone();
    assert_eq!(seq["kind"], "number");
    seq["checks"][1][1] = serde_json::json!(2);
    assert_ne!(
        comparable(&seq),
        comparable(&describe("brain.clause").unwrap()["fields"][1]["schema"])
    );
    let mut rules = committed["voice.done"].clone();
    rules["rules"] = serde_json::json!([]);
    assert_ne!(
        comparable(&rules),
        comparable(&describe("voice.done").unwrap())
    );
}

// @spec DSRV-EVT-013
#[test]
fn a_type_events_ts_does_not_define_is_refused() {
    for t in [
        "nope",
        "",
        "constructor",
        "__proto__",
        "toString",
        "CHAT.MESSAGE",
        "chat.message ",
    ] {
        assert_eq!(
            normalise(t, Json::parse("{}").unwrap()),
            Err(Refusal::UnknownType),
            "{t:?}"
        );
    }
}

// @spec DSRV-EVT-014
#[test]
fn json_nested_deeper_than_512_levels_is_refused_and_512_is_read() {
    let nested = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    assert!(Json::parse(&nested(512)).is_some(), "512 levels");
    assert!(Json::parse(&nested(513)).is_none(), "513 levels");
    let objects = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
    assert!(Json::parse(&objects(512)).is_some());
    assert!(Json::parse(&objects(513)).is_none());
    // The payload's own object is the first level: an entry whose data is 512 deep in all is read, and one level more is dropped.
    let entry = |levels: usize| RawEntry {
        id: "1-0".into(),
        r#type: Some("tool.request".into()),
        ts: Some("1".into()),
        source: Some("s".into()),
        data: Some(format!(
            r#"{{"id":"a","tool":"t","arguments":{{"a":{}}},"origin":"chat","round":1,"listed":true}}"#,
            nested(levels - 2)
        )),
    };
    assert!(decode(&entry(512)).is_some(), "512 levels in an entry");
    assert!(decode(&entry(513)).is_none(), "513 levels in an entry");
}

// @spec DSRV-EVT-019
#[test]
fn a_string_with_half_of_a_surrogate_pair_is_kept_and_written_as_json_stringify_writes_it() {
    for (text, written) in [
        (r#""\ud800""#, r#""\ud800""#),
        (r#""\uDC00""#, r#""\udc00""#),
        (r#""\ude00\ud83d""#, r#""\ude00\ud83d""#),
        (r#""\ud83d\ude00""#, "\"\u{1F600}\""),
        (r#""a\ud83db""#, r#""a\ud83db""#),
        (r#""\ud83d\ud83d\ude00""#, "\"\\ud83d\u{1F600}\""),
        (r#"{"\ud800":["\udc00"]}"#, r#"{"\ud800":["\udc00"]}"#),
    ] {
        assert_eq!(Json::parse(text).unwrap().stringify(), written, "{text}");
    }
    let lone = Json::parse(r#""\ud800""#).unwrap();
    let Json::Str(t) = &lone else { panic!() };
    assert_eq!(t.utf16_len(), 1);
    assert_eq!(
        Json::parse(r#""\ud83d\ude00""#).unwrap(),
        Json::Str("\u{1F600}".into())
    );
}

// @spec DSRV-EVT-006
#[test]
fn a_member_of_an_object_with_many_members_keeps_javascripts_order_and_last_value() {
    // 200 000 distinct keys, integer-like and not, read in well under a second where a scan for each key would take minutes.
    let n = 200_000;
    let mut text = String::from("{");
    for i in 0..n {
        if i > 0 {
            text.push(',');
        }
        // Every key is new; the integer-like ones come in descending order and come out ascending.
        if i % 2 == 0 {
            text.push_str(&format!("\"{}\":{i}", n - i));
        } else {
            text.push_str(&format!("\"k{i}\":{i}"));
        }
    }
    for i in (0..n).step_by(1000) {
        text.push_str(&format!(",\"k{}\":-1", i + 1));
    }
    text.push('}');
    let start = Instant::now();
    let parsed = Json::parse(&text).expect("an object of 200 000 members");
    let Json::Obj(members) = &parsed else {
        panic!()
    };
    assert_eq!(members.len(), n);
    assert_eq!(members[0].0, "2".into());
    assert_eq!(members[1].0, "4".into());
    let first_other = members.iter().position(|(k, _)| k.is("k1")).unwrap();
    assert_eq!(first_other, n / 2);
    assert_eq!(
        parsed.get("k1"),
        Some(&Json::Num(-1.0)),
        "the later of two equal keys wins"
    );
    assert_eq!(parsed.get("k3"), Some(&Json::Num(3.0)));
    assert_eq!(
        members[first_other + 1].0,
        "k3".into(),
        "the position is the first one's"
    );
    let _ = parsed.stringify();
    let args = Json::parse(&format!(
        r#"{{"id":"a","tool":"t","arguments":{text},"origin":"chat","round":1,"listed":true}}"#
    ))
    .unwrap();
    assert!(normalise("tool.request", args).is_ok());
    assert!(
        start.elapsed().as_secs() < 10,
        "200 000 members took {:?}",
        start.elapsed()
    );
}

/// The keys of `EventPayloads` in events.ts: the lines of its object literal at two spaces of indentation that open a member.
fn events_ts_types() -> BTreeSet<String> {
    let src = std::fs::read_to_string(crate_dir().join("../../packages/bus/src/events.ts"))
        .expect("events.ts");
    let start = src
        .find("export const EventPayloads = {")
        .expect("EventPayloads")
        + 1;
    let body = &src[start
        ..src[start..]
            .find("\n} as const;")
            .map(|i| start + i)
            .expect("end of EventPayloads")];
    body.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("  ")?;
            if rest.starts_with(' ') || rest.starts_with('/') || rest.starts_with('*') {
                return None;
            }
            let key = rest.split(':').next()?;
            let key = key.trim_matches('"');
            (rest.contains(':')
                && !key.is_empty()
                && key.chars().all(|c| c.is_ascii_lowercase() || c == '.'))
            .then(|| key.to_owned())
        })
        .collect()
}

// @spec DSRV-EVT-001
#[test]
fn the_crate_holds_a_payload_type_for_each_event_type_of_events_ts_and_for_no_other() {
    let in_ts = events_ts_types();
    let in_crate: BTreeSet<String> = EVENT_TYPES.iter().map(|t| (*t).to_owned()).collect();
    assert!(in_ts.len() >= 30, "events.ts: {in_ts:?}");
    let missing: Vec<_> = in_ts.difference(&in_crate).collect();
    let extra: Vec<_> = in_crate.difference(&in_ts).collect();
    assert!(
        missing.is_empty(),
        "events.ts defines types the crate does not hold: {missing:?}"
    );
    assert!(
        extra.is_empty(),
        "the crate holds types events.ts does not define: {extra:?}"
    );
    let golden_types: BTreeSet<String> = golden("events-cases.json")["types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        golden_types, in_ts,
        "the golden file's type list is events.ts's"
    );
    for t in EVENT_TYPES {
        assert!(
            normalise(t, Json::Str("not an object".into())).is_err(),
            "{t} refuses a string"
        );
    }
}

// @spec DSRV-EVT-001
#[test]
fn the_check_has_teeth_it_sees_a_type_missing_from_either_side() {
    let in_ts = events_ts_types();
    assert!(
        in_ts.contains("chat.message")
            && in_ts.contains("service.heartbeat")
            && in_ts.contains("control")
    );
    assert!(!in_ts.contains("nope"));
}

// @spec DSRV-EVT-004
#[test]
fn every_event_type_a_unit_names_as_a_test_input_is_held() {
    let kinds = ["text", "image", "audio"];
    let mut named = BTreeSet::new();
    for unit in cohost_control::manifest::service_manifest() {
        for input in unit.test.inputs {
            if !kinds.contains(input) {
                named.insert((*input).to_owned());
            }
        }
    }
    assert!(named.len() >= 7, "the manifest names {named:?}");
    let missing: Vec<_> = named
        .iter()
        .filter(|t| !EVENT_TYPES.contains(&t.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "a unit's test.inputs names types the crate does not hold: {missing:?}"
    );
}

// @spec DSRV-EVT-009, DSRV-EVT-010
#[test]
fn stream_entries_are_read_as_bus_recent_reads_them() {
    let cases = golden("envelope-cases.json");
    let list = cases["decode"].as_array().unwrap();
    assert!(list.len() > 100);
    let mut bad = Vec::new();
    let mut kept = 0;
    for c in list {
        let e = &c[0];
        let field = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_owned);
        let entry = RawEntry {
            id: field("id").unwrap(),
            r#type: field("type"),
            ts: field("ts"),
            source: field("source"),
            data: field("data"),
        };
        let want = c[1].as_str().map(str::to_owned);
        let got = decode(&entry).map(|ev| ev.to_json());
        kept += usize::from(want.is_some());
        if got != want {
            bad.push(format!("{e}\n    bus:   {want:?}\n    crate: {got:?}"));
        }
    }
    assert!(
        kept > 60 && kept < list.len() - 20,
        "the cases both keep and drop entries: {kept} of {}",
        list.len()
    );
    assert!(
        bad.is_empty(),
        "{} of {} entries differ; the first:\n{}",
        bad.len(),
        list.len(),
        bad.iter().take(10).cloned().collect::<Vec<_>>().join("\n")
    );
}

// @spec DSRV-EVT-011, DSRV-EVT-020
#[test]
fn a_publish_writes_the_fields_bus_publish_writes() {
    let cases = golden("envelope-cases.json");
    let now = cases["publishNow"].as_u64().unwrap();
    let list = cases["publish"].as_array().unwrap();
    let mut bad = Vec::new();
    let mut kept = 0;
    for c in list {
        let (event_type, text) = (c[0].as_str().unwrap(), c[1].as_str().unwrap());
        let want = c[2].as_str().map(str::to_owned);
        let got = Json::parse(text)
            .and_then(|p| publish_fields(event_type, p, now).ok())
            .map(|f| {
                Json::Obj(vec![
                    ("type".into(), Json::Str(f.event_type.into())),
                    ("ts".into(), Json::Str(f.ts.into())),
                    ("source".into(), Json::Str(f.source.into())),
                    ("data".into(), Json::Str(f.data.into())),
                ])
                .stringify()
            });
        kept += usize::from(want.is_some());
        if got != want {
            bad.push(format!(
                "{event_type} {text}\n    bus:   {want:?}\n    crate: {got:?}"
            ));
        }
    }
    assert!(
        kept > 20 && kept < list.len(),
        "the cases both publish and refuse: {kept} of {}",
        list.len()
    );
    assert!(
        bad.is_empty(),
        "{} of {} publishes differ; the first:\n{}",
        bad.len(),
        list.len(),
        bad.iter().take(10).cloned().collect::<Vec<_>>().join("\n")
    );
}

// @spec MOD-TEST-003
#[test]
fn a_member_is_in_an_event_only_where_its_schema_is_an_object_that_holds_it() {
    use cohost_dashboard::events::has_member;
    for t in [
        "chat.message",
        "speech.heard",
        "vision.summary",
        "brain.say",
        "attention.focus",
    ] {
        assert!(has_member(t, "injected"), "{t}");
    }
    for t in [
        "affect.state",
        "memory.recall.request",
        "control",
        "no.such",
    ] {
        assert!(!has_member(t, "injected"), "{t}");
    }
    assert!(!has_member("chat.message", "nope"));
}
