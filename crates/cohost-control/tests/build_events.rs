//! Decoding one line of the `up` of a launch or rebuild into a build event (CTRL-STACK-039). Ported from the `decodeBuildLine` cases of
//! `build-progress.test.ts`, plus every line of the captured Compose 5.6.1 fixtures.
use base64::Engine;
use cohost_control::build_events::{BuildEvent, decode_build_line};
use cohost_control::exec::OutputStream;
use serde_json::json;

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s)
}

const T0: &str = "2026-11-28T10:00:00.000Z";

fn text(stream: OutputStream, line: &str) -> Option<BuildEvent> {
    Some(BuildEvent::Text {
        stream,
        line: line.into(),
    })
}

fn compose(id: &str, status: &str, text: &str) -> BuildEvent {
    BuildEvent::Compose {
        id: id.into(),
        status: status.into(),
        text: text.into(),
        parent: None,
        details: None,
        current: None,
        total: None,
        percent: None,
    }
}

// @spec CTRL-STACK-039
#[test]
fn composes_error_object_is_a_compose_error_whichever_stream_it_came_on() {
    for stream in [OutputStream::Stdout, OutputStream::Stderr] {
        assert_eq!(
            decode_build_line(
                r#"{"error":true,"message":"failed to solve: x","id":"a","status":"b"}"#,
                stream
            ),
            Some(BuildEvent::ComposeError {
                message: "failed to solve: x".into()
            })
        );
    }
    // `error` must be true and `message` a string: otherwise the next shapes are tried.
    assert_eq!(
        decode_build_line(
            r#"{"error":"yes","message":"m","id":"Image x","status":"Working"}"#,
            OutputStream::Stderr
        ),
        Some(compose("Image x", "Working", ""))
    );
}

// @spec CTRL-STACK-039
#[test]
fn a_solve_status_object_is_a_solve_event_with_log_and_warning_text_decoded_as_utf8() {
    let line = json!({
        "vertexes": [{"digest": "sha256:a", "name": "[2/3] RUN x", "started": T0}],
        "logs": [{"vertex": "sha256:a", "stream": 1, "data": b64("héllo\nwörld\n"), "timestamp": T0}],
        "warnings": [{"vertex": "sha256:a", "level": 1, "short": b64("FromAsCasing: mismatch"), "detail": [b64("detail one")], "url": "https://docs"}],
        "id": "Image ignored", "status": "Working",
    })
    .to_string();
    let Some(BuildEvent::Solve {
        vertexes,
        statuses,
        logs,
        warnings,
    }) = decode_build_line(&line, OutputStream::Stdout)
    else {
        panic!("not a solve event")
    };
    assert_eq!(
        (
            vertexes[0].digest.as_str(),
            vertexes[0].name.as_str(),
            vertexes[0].started.as_deref()
        ),
        ("sha256:a", "[2/3] RUN x", Some(T0))
    );
    assert!(statuses.is_empty());
    assert_eq!(logs[0].text, "héllo\nwörld\n");
    assert_eq!(logs[0].vertex, "sha256:a");
    assert_eq!(logs[0].stream, 1.0);
    assert_eq!(warnings[0].text, "FromAsCasing: mismatch");
    assert_eq!(warnings[0].detail, ["detail one"]);
    assert_eq!(
        (
            warnings[0].level,
            warnings[0].url.as_deref(),
            warnings[0].vertex.as_deref()
        ),
        (Some(1.0), Some("https://docs"), Some("sha256:a"))
    );
    // Any one of the four arrays makes it a solve event.
    assert!(matches!(
        decode_build_line(r#"{"statuses":[]}"#, OutputStream::Stderr),
        Some(BuildEvent::Solve { .. })
    ));
    assert!(matches!(
        decode_build_line(r#"{"warnings":[]}"#, OutputStream::Stdout),
        Some(BuildEvent::Solve { .. })
    ));
}

// @spec CTRL-STACK-039
#[test]
fn solve_entries_keep_their_optional_fields_and_default_the_rest() {
    let line = json!({
        "vertexes": [{"digest": "d1", "inputs": ["a", 3, "b"], "cached": true, "completed": T0, "error": "boom"}, {"digest": "d2", "name": "n", "cached": false}],
        "statuses": [{"id": "s", "vertex": "d1", "current": 5, "total": 10, "name": "pull", "timestamp": T0, "started": T0, "completed": T0}, {"id": "t", "vertex": "d1"}],
    })
    .to_string();
    let Some(BuildEvent::Solve {
        vertexes, statuses, ..
    }) = decode_build_line(&line, OutputStream::Stdout)
    else {
        panic!()
    };
    assert_eq!(vertexes[0].name, "", "a missing name is empty");
    assert_eq!(
        vertexes[0].inputs.as_deref(),
        Some(&["a".to_string(), "b".to_string()][..]),
        "inputs keep their strings"
    );
    assert!(vertexes[0].cached);
    assert_eq!(
        (
            vertexes[0].completed.as_deref(),
            vertexes[0].error.as_deref()
        ),
        (Some(T0), Some("boom"))
    );
    assert!(!vertexes[1].cached, "cached only when true");
    assert_eq!(vertexes[1].inputs, None);
    assert_eq!(
        (
            statuses[0].current,
            statuses[0].total,
            statuses[0].name.as_deref()
        ),
        (5.0, Some(10.0), Some("pull"))
    );
    assert_eq!(
        (statuses[1].current, statuses[1].total),
        (0.0, None),
        "a missing current is 0"
    );
}

// @spec CTRL-STACK-039
#[test]
fn an_object_with_string_id_and_status_is_a_compose_event_text_empty_when_it_is_not_a_string() {
    assert_eq!(
        decode_build_line(
            r#"{"id":"Container cohost-redis-1","status":"Done","text":"Started"}"#,
            OutputStream::Stderr
        ),
        Some(compose("Container cohost-redis-1", "Done", "Started"))
    );
    assert_eq!(
        decode_build_line(
            r#"{"id":"Network n","status":"Working","text":3}"#,
            OutputStream::Stderr
        ),
        Some(compose("Network n", "Working", ""))
    );
    assert_eq!(
        decode_build_line(r#"{"id":1,"status":"Working"}"#, OutputStream::Stderr),
        text(OutputStream::Stderr, r#"{"id":1,"status":"Working"}"#)
    );
}

// @spec CTRL-STACK-039
#[test]
fn a_layer_event_carries_its_parent_details_and_numeric_progress() {
    assert_eq!(
        decode_build_line(
            r#"{"id":"17a39c0ba978","parent_id":"Image alpine:3.19","status":"Working","text":"Downloading","details":"3.146MB","current":3145728,"total":3419815,"percent":91}"#,
            OutputStream::Stderr
        ),
        Some(BuildEvent::Compose {
            id: "17a39c0ba978".into(),
            status: "Working".into(),
            text: "Downloading".into(),
            parent: Some("Image alpine:3.19".into()),
            details: Some("3.146MB".into()),
            current: Some(3_145_728.0),
            total: Some(3_419_815.0),
            percent: Some(91.0),
        })
    );
    assert_eq!(
        decode_build_line(
            r#"{"id":"a","parent_id":7,"status":"Working","text":"x","current":"1"}"#,
            OutputStream::Stderr
        ),
        Some(compose("a", "Working", "x"))
    );
}

// @spec CTRL-STACK-039
#[test]
fn a_number_is_the_double_json_parse_reads_correctly_rounded() {
    let progress = |line: &str| match decode_build_line(line, OutputStream::Stderr) {
        Some(BuildEvent::Compose {
            current,
            total,
            percent,
            ..
        }) => (current, total, percent),
        other => panic!("{line}: {other:?}"),
    };
    // Each literal is the double `JSON.parse` gives; a parser that rounds the decimal in steps lands one unit in the last place away.
    assert_eq!(
        progress(r#"{"id":"a","status":"b","percent":3e23}"#),
        (None, None, Some(3e23_f64))
    );
    assert_eq!(
        progress(r#"{"id":"a","status":"b","percent":5e24}"#),
        (None, None, Some(5e24_f64))
    );
    assert_eq!(
        progress(r#"{"id":"a","status":"b","total":4.217276575144975e+299}"#),
        (None, Some(4.217276575144975e299_f64), None)
    );
    assert_eq!(
        progress(r#"{"id":"a","status":"b","percent":7.3133313689908632e-7}"#),
        (None, None, Some(7.313331368990863e-7_f64))
    );
    assert_eq!(
        progress(r#"{"id":"a","status":"b","current":3e23,"total":5e24,"percent":91.5}"#),
        (Some(3e23_f64), Some(5e24_f64), Some(91.5))
    );
}

// @spec CTRL-STACK-039
#[test]
fn anything_else_is_a_text_line_trailing_whitespace_trimmed_and_an_empty_one_is_dropped() {
    assert_eq!(
        decode_build_line("#5 [voice 2/3] RUN make   \t", OutputStream::Stdout),
        text(OutputStream::Stdout, "#5 [voice 2/3] RUN make")
    );
    assert_eq!(
        decode_build_line(r#"{"vertexes": ["#, OutputStream::Stderr),
        text(OutputStream::Stderr, r#"{"vertexes": ["#)
    );
    assert_eq!(
        decode_build_line("42", OutputStream::Stdout),
        text(OutputStream::Stdout, "42")
    );
    assert_eq!(
        decode_build_line("null", OutputStream::Stdout),
        text(OutputStream::Stdout, "null")
    );
    assert_eq!(
        decode_build_line("[1,2]", OutputStream::Stdout),
        text(OutputStream::Stdout, "[1,2]")
    );
    assert_eq!(decode_build_line("", OutputStream::Stdout), None);
    assert_eq!(decode_build_line("   \t ", OutputStream::Stderr), None);
    assert_eq!(
        decode_build_line("\u{FEFF}", OutputStream::Stderr),
        None,
        "JavaScript counts a byte order mark as whitespace"
    );
}

// @spec CTRL-STACK-039
#[test]
fn a_solve_object_with_junk_inside_degrades_and_never_panics() {
    let e = decode_build_line(
        r#"{"vertexes":[null,1,{"digest":2}],"logs":[{"vertex":"a","data":7}]}"#,
        OutputStream::Stdout,
    );
    let Some(BuildEvent::Solve { vertexes, logs, .. }) = e else {
        panic!()
    };
    assert!(
        vertexes.is_empty(),
        "an entry without a string digest is skipped"
    );
    assert_eq!(logs.len(), 1);
    assert_eq!(
        logs[0].text, "",
        "data that is not a string decodes to nothing"
    );
    assert_eq!(logs[0].stream, 1.0, "a missing stream is 1");
}

// @spec CTRL-STACK-039
#[test]
fn base64_is_read_as_node_reads_it_missing_padding_url_safe_letters_and_stray_characters_included()
{
    let one = |data: &str| {
        let line = json!({"logs": [{"vertex": "v", "data": data}]}).to_string();
        let Some(BuildEvent::Solve { logs, .. }) = decode_build_line(&line, OutputStream::Stdout)
        else {
            panic!()
        };
        logs[0].text.clone()
    };
    assert_eq!(one("aGk"), "hi", "no padding");
    assert_eq!(one("aGk="), "hi");
    assert_eq!(one("aG\nk="), "hi", "whitespace inside is ignored");
    assert_eq!(one("4pyT"), "✓");
    assert_eq!(
        one("-_8"),
        "\u{FFFD}\u{FFFD}",
        "url-safe letters are read, and bytes that are not UTF-8 are replaced"
    );
    assert_eq!(one("aGkgdGhlcmU"), "hi there");
    assert_eq!(one("a"), "", "a single leftover character carries no byte");
    assert_eq!(one("QQ==QQ=="), "A", "decoding stops at the first =");
    assert_eq!(one("QUJD=REVG"), "ABC");
    assert_eq!(one("QUJDRE=F"), "ABCD");
    assert_eq!(one("=QUJD"), "");
    assert_eq!(
        one("Q\u{141}JD"),
        "@\u{2}C",
        "a character past ASCII is read as its low byte, as Node reads a string"
    );
    assert_eq!(
        one("QUJ\u{13D}REVG"),
        "AB",
        "and one whose low byte is = ends the data"
    );
}

// @spec CTRL-STACK-039
#[test]
fn every_line_of_the_captured_compose_output_decodes_to_a_structured_event() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/control/test/fixtures/compose-json");
    let mut files = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let stream = if name.ends_with(".stdout.ndjson") {
            OutputStream::Stdout
        } else if name.ends_with(".stderr.ndjson") {
            OutputStream::Stderr
        } else {
            continue;
        };
        files += 1;
        let body = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = body.split('\n').filter(|l| !l.trim().is_empty()).collect();
        assert!(!lines.is_empty(), "{name}");
        for l in &lines {
            let e = decode_build_line(l, stream)
                .unwrap_or_else(|| panic!("{name}: a line dropped: {l}"));
            assert!(
                !matches!(e, BuildEvent::Text { .. }),
                "{name}: a line fell through to text: {l}"
            );
            match stream {
                OutputStream::Stdout => assert!(matches!(e, BuildEvent::Solve { .. }), "{name}"),
                OutputStream::Stderr => assert!(
                    matches!(
                        e,
                        BuildEvent::Compose { .. } | BuildEvent::ComposeError { .. }
                    ),
                    "{name}"
                ),
            }
        }
    }
    assert_eq!(files, 8, "the fixtures this test reads");
}

// @spec CTRL-STACK-039
#[test]
fn an_event_serialises_to_the_json_shape_the_typescript_had() {
    let e = decode_build_line(r#"{"id":"17a39c0ba978","parent_id":"Image alpine:3.19","status":"Working","text":"Downloading","current":1,"total":2,"percent":50}"#, OutputStream::Stderr).unwrap();
    assert_eq!(
        e.to_json(),
        json!({"type": "compose", "id": "17a39c0ba978", "status": "Working", "text": "Downloading", "parent": "Image alpine:3.19", "current": 1, "total": 2, "percent": 50})
    );
    assert_eq!(
        decode_build_line("hi", OutputStream::Stdout)
            .unwrap()
            .to_json(),
        json!({"type": "text", "stream": "stdout", "line": "hi"})
    );
    assert_eq!(
        decode_build_line(r#"{"error":true,"message":"m"}"#, OutputStream::Stderr)
            .unwrap()
            .to_json(),
        json!({"type": "compose-error", "message": "m"})
    );
    let s = decode_build_line(
        &json!({"vertexes": [{"digest": "d", "name": "n", "cached": true}]}).to_string(),
        OutputStream::Stdout,
    )
    .unwrap()
    .to_json();
    assert_eq!(
        s,
        json!({"type": "solve", "vertexes": [{"digest": "d", "name": "n", "cached": true}], "statuses": [], "logs": [], "warnings": []})
    );
}
