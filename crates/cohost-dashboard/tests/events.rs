//! The bus event schemas: the crate's payloads against the zod schemas of `packages/bus/src/events.ts`, over the golden corpora the
//! TypeScript generator `golden/events.mts` records (DSRV-EVT-001, -004 to -011), and stream entries and publishes against the real
//! `Bus.recent` and `Bus.publish`.
use cohost_bus::transport::RawEntry;
use cohost_dashboard::events::{EVENT_TYPES, Json, decode, normalise, publish_fields};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;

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

/// What the crate makes of a payload text: the normalised JSON text, or None for a refusal.
fn crate_verdict(event_type: &str, text: &str) -> Option<String> {
    let payload = Json::parse(text)?;
    normalise(event_type, &payload).ok().map(|j| j.stringify())
}

fn mismatches(cases: &Value, section: &str) -> (usize, Vec<String>) {
    let list = cases[section].as_array().expect("cases");
    let mut bad = Vec::new();
    for c in list {
        let (event_type, text) = (c[0].as_str().unwrap(), c[1].as_str().unwrap());
        let want = c[2].as_str().map(str::to_owned);
        let got = crate_verdict(event_type, text);
        if got != want {
            bad.push(format!(
                "{event_type} {text}\n    zod:   {want:?}\n    crate: {got:?}"
            ));
        }
    }
    (list.len(), bad)
}

// @spec DSRV-EVT-005, DSRV-EVT-006, DSRV-EVT-007
#[test]
fn every_payload_of_the_corpus_gets_the_verdict_and_the_text_zod_gave() {
    let cases = golden("events-cases.json");
    let (n, bad) = mismatches(&cases, "cases");
    assert!(n > 5000, "the corpus is {n} cases");
    assert!(
        bad.is_empty(),
        "{} of {n} cases differ from zod; the first:\n{}",
        bad.len(),
        bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}

// @spec DSRV-EVT-005
#[test]
#[ignore = "JavaScript keeps a lone surrogate escape (\\ud800) in a string and a Rust string cannot hold one: the crate refuses it where zod accepts (design, event schemas)"]
fn payloads_holding_a_lone_surrogate_get_the_text_zod_gave() {
    let cases = golden("events-cases.json");
    let (n, bad) = mismatches(&cases, "surrogates");
    assert!(n > 0);
    assert!(
        bad.is_empty(),
        "{} of {n} differ:\n{}",
        bad.len(),
        bad.join("\n")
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
            normalise(t, &Json::Str("not an object".into())).is_err(),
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

// @spec DSRV-EVT-011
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
            .and_then(|p| publish_fields(event_type, &p, now).ok())
            .map(|f| {
                Json::Obj(vec![
                    ("type".into(), Json::Str(f.event_type)),
                    ("ts".into(), Json::Str(f.ts)),
                    ("source".into(), Json::Str(f.source)),
                    ("data".into(), Json::Str(f.data)),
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
