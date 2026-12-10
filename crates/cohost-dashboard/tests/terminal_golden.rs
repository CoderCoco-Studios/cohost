//! The Rust half of the differential test of the build log's terminal (DSRV-TERM-001, DSRV-TERM-006, DSRV-TERM-012): `golden/terminal-cases.json` holds the
//! frames the TypeScript build terminal rendered and, for each cut, the serialisation this crate's terminal made of them. This test runs the
//! frames through the terminal and fails when a serialisation differs from the recorded one; `COHOST_BLESS_TERMINAL=1` records them instead.
//! `services/dashboard/test/build-terminal-golden.test.ts` replays the recorded serialisations, and the one xterm.js's serialize addon makes
//! of the same frames, into headless xterm.js terminals and compares what each shows.
use cohost_control::build_events::{BuildEvent, decode_build_line};
use cohost_control::build_terminal::{BuildTerminal, BuildTerminalOptions};
use cohost_control::exec::OutputStream;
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
fn serialisations(chunks: &[String], cuts: &[usize], scrollback: usize) -> Vec<String> {
    let mut t = BuildScreen::with_scrollback(scrollback);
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

/// Whether `ci`, the value of the `CI` variable, makes a CI run: set to anything but empty, `0` or `false`.
fn blessing_refused(ci: Option<&std::ffi::OsStr>) -> bool {
    ci.is_some_and(|v| {
        let v = v.to_string_lossy().to_lowercase();
        !["", "0", "false"].contains(&v.as_str())
    })
}

// @spec DSRV-TERM-001
#[test]
fn recording_the_serialisations_is_refused_when_ci_is_set() {
    use std::ffi::OsStr;
    assert!(!blessing_refused(None));
    for v in ["", "0", "false", "FALSE"] {
        assert!(!blessing_refused(Some(OsStr::new(v))), "CI={v}");
    }
    for v in ["true", "1", "yes"] {
        assert!(blessing_refused(Some(OsStr::new(v))), "CI={v}");
    }
}

// @spec DSRV-TERM-001, DSRV-TERM-005, DSRV-TERM-006, DSRV-TERM-007
#[test]
fn the_terminals_serialisations_of_the_recorded_frames_are_the_recorded_ones() {
    let text = std::fs::read_to_string(file()).unwrap();
    let cases: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert!(cases.len() >= 9);
    let bless = std::env::var_os("COHOST_BLESS_TERMINAL").is_some_and(|v| !v.is_empty());
    assert!(
        !(bless && blessing_refused(std::env::var_os("CI").as_deref())),
        "the recorded serialisations are not rewritten when CI is set: record them on a developer's machine and review the diff"
    );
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
        let scrollback = case["scrollback"].as_u64().unwrap() as usize;
        let made = serialisations(&chunks, &cuts, scrollback);
        if !bless {
            assert_eq!(
                strings(&case["rust"]),
                made,
                "{name}: the serialisations differ from the recorded ones (COHOST_BLESS_TERMINAL=1 records them)"
            );
        }
        lines.push(format!(
            "{{\"name\":{},\"scrollback\":{scrollback},\"feed\":{},\"chunks\":{},\"cuts\":{},\"rust\":{}}}",
            serde_json::to_string(name).unwrap(),
            serde_json::to_string(&case["feed"]).unwrap(),
            serde_json::to_string(&chunks).unwrap(),
            serde_json::to_string(&cuts).unwrap(),
            serde_json::to_string(&made).unwrap()
        ));
    }
    if bless {
        std::fs::write(file(), format!("[\n{}\n]\n", lines.join(",\n"))).unwrap();
    }
}

fn stream_of(name: &str) -> OutputStream {
    match name {
        "stdout" => OutputStream::Stdout,
        "stderr" => OutputStream::Stderr,
        other => panic!("unknown stream {other}"),
    }
}

/// The events of one part of a feed: a captured fixture's stream, or lines of Compose output written out in the cases file.
fn part_events(part: &Value) -> Vec<BuildEvent> {
    if let Some(name) = part["fixture"].as_str() {
        let stream = part["stream"].as_str().unwrap();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/control/test/fixtures/compose-json");
        let text = std::fs::read_to_string(dir.join(format!("{name}.{stream}.ndjson"))).unwrap();
        return text
            .split('\n')
            .filter_map(|l| decode_build_line(l, stream_of(stream)))
            .collect();
    }
    part["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .filter_map(|l| {
            decode_build_line(l[1].as_str().unwrap(), stream_of(l[0].as_str().unwrap()))
        })
        .collect()
}

/// `a` and `b` taken `n` at a time, alternately.
fn interleave<T: Clone>(a: &[T], b: &[T], n: usize) -> Vec<T> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < a.len().max(b.len()) {
        out.extend_from_slice(&a[i.min(a.len())..(i + n).min(a.len())]);
        out.extend_from_slice(&b[i.min(b.len())..(i + n).min(b.len())]);
        i += n;
    }
    out
}

/// The frames of the control crate's build terminal fed a case's feed as the generator feeds the TypeScript one.
fn rust_frames(feed: &Value) -> Vec<String> {
    let parts: Vec<Vec<BuildEvent>> = feed["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(part_events)
        .collect();
    let events = if parts.len() == 2 {
        interleave(&parts[0], &parts[1], feed["n"].as_u64().unwrap() as usize)
    } else {
        parts[0].clone()
    };
    let per = feed["per"].as_u64().unwrap() as usize;
    let start = feed["start"].as_f64().unwrap();
    let mut t = BuildTerminal::new(BuildTerminalOptions {
        start,
        on_plain: None,
    });
    let mut out = Vec::new();
    let mut now = start;
    for batch in events.chunks(per) {
        for e in batch {
            t.push(e);
        }
        now += 100.0;
        let f = t.frame(now);
        if !f.is_empty() {
            out.push(f);
        }
    }
    t.finish(feed["ok"].as_bool().unwrap(), now + 100.0);
    let last = t.frame(now + 100.0);
    if !last.is_empty() {
        out.push(last);
    }
    out
}

/// The first place two frame sequences differ, described.
fn first_difference(name: &str, want: &[String], got: &[String]) -> Option<String> {
    for (i, (w, g)) in want.iter().zip(got).enumerate() {
        if w != g {
            let at = w
                .bytes()
                .zip(g.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(w.len().min(g.len()));
            let around = |s: &str| {
                s.bytes()
                    .skip(at.saturating_sub(20))
                    .take(60)
                    .collect::<Vec<u8>>()
            };
            return Some(format!(
                "{name}: frame {i} differs at byte {at}: TypeScript {:?}, Rust {:?}",
                String::from_utf8_lossy(&around(w)),
                String::from_utf8_lossy(&around(g))
            ));
        }
    }
    (want.len() != got.len()).then(|| {
        format!(
            "{name}: {} TypeScript frames, {} Rust frames",
            want.len(),
            got.len()
        )
    })
}

// @spec DSRV-TERM-012
#[test]
fn the_control_crates_build_terminal_renders_the_recorded_frames_byte_for_byte() {
    let text = std::fs::read_to_string(file()).unwrap();
    let cases: Vec<Value> = serde_json::from_str(&text).unwrap();
    let mut differences = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let want = strings(&case["chunks"]);
        let got = rust_frames(&case["feed"]);
        differences.extend(first_difference(name, &want, &got));
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
