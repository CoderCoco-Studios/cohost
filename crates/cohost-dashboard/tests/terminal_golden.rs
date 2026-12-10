//! The Rust half of the differential test of the build log's terminal (DSRV-TERM-001, DSRV-TERM-006): `golden/terminal-cases.json` holds the
//! frames the TypeScript build terminal rendered and, for each cut, the serialisation this crate's terminal made of them. This test runs the
//! frames through the terminal and fails when a serialisation differs from the recorded one; `COHOST_BLESS_TERMINAL=1` records them instead.
//! `services/dashboard/test/build-terminal-diff.test.ts` replays the recorded serialisations and the Node server's into xterm.js and
//! compares what each shows.
use cohost_dashboard::terminal::BuildScreen;
use serde_json::Value;
use std::path::PathBuf;

fn file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/terminal-cases.json")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("an array")
        .iter()
        .map(|s| s.as_str().expect("a string").to_string())
        .collect()
}

/// Each serialisation of `chunks` at the frame counts in `cuts`.
fn serialisations(chunks: &[String], cuts: &[usize]) -> Vec<String> {
    let mut t = BuildScreen::new();
    let mut out = Vec::new();
    let mut written = 0;
    for &cut in cuts {
        for chunk in &chunks[written..cut] {
            t.write(chunk);
        }
        written = cut;
        out.push(t.serialise());
    }
    out
}

// @spec DSRV-TERM-001, DSRV-TERM-005, DSRV-TERM-006
#[test]
fn the_terminals_serialisations_of_the_recorded_frames_are_the_recorded_ones() {
    let text = std::fs::read_to_string(file()).unwrap();
    let cases: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert!(cases.len() >= 9);
    let bless = std::env::var_os("COHOST_BLESS_TERMINAL").is_some_and(|v| !v.is_empty());
    let mut lines = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let chunks = strings(&case["chunks"]);
        let cuts: Vec<usize> = case["cuts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_u64().unwrap() as usize)
            .collect();
        let made = serialisations(&chunks, &cuts);
        if !bless {
            assert_eq!(
                strings(&case["rust"]),
                made,
                "{name}: the serialisations differ from the recorded ones (COHOST_BLESS_TERMINAL=1 records them)"
            );
        }
        lines.push(format!(
            "{{\"name\":{},\"chunks\":{},\"cuts\":{},\"rust\":{}}}",
            serde_json::to_string(name).unwrap(),
            serde_json::to_string(&chunks).unwrap(),
            serde_json::to_string(&cuts).unwrap(),
            serde_json::to_string(&made).unwrap()
        ));
    }
    if bless {
        std::fs::write(file(), format!("[\n{}\n]\n", lines.join(",\n"))).unwrap();
    }
}
