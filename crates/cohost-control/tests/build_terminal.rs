//! The console view of a build (CTRL-STACK-041 to 044, 049 to 052). Ported from `build-terminal.test.ts`.
use cohost_control::build_events::{
    BuildEvent, SolveLog, SolveStatusEntry, SolveVertex, SolveWarning,
};
use cohost_control::build_terminal::{
    BuildTerminal, BuildTerminalOptions, format_duration, plain_output_line, strip_escapes,
};
use cohost_control::exec::OutputStream;
use cohost_control::timestamp::{format_rfc3339_ms, parse_rfc3339_ms};
use std::sync::{Arc, Mutex};

const ESC: &str = "\u{1b}";
/// `Date.UTC(2026, 10, 28, 10)`.
const START: f64 = 1_795_860_000_000.0;

fn t_at(ms: f64) -> String {
    format_rfc3339_ms(START + ms)
}

fn vertex(
    digest: &str,
    name: &str,
    started: Option<f64>,
    completed: Option<f64>,
    cached: bool,
    error: Option<&str>,
) -> SolveVertex {
    SolveVertex {
        digest: digest.into(),
        name: name.into(),
        started: started.map(t_at),
        completed: completed.map(t_at),
        cached,
        error: error.map(String::from),
        ..Default::default()
    }
}

fn solve(
    vertexes: Vec<SolveVertex>,
    statuses: Vec<SolveStatusEntry>,
    logs: Vec<(&str, &str)>,
    warnings: Vec<&str>,
) -> BuildEvent {
    BuildEvent::Solve {
        vertexes,
        statuses,
        logs: logs
            .into_iter()
            .map(|(v, t)| SolveLog {
                vertex: v.into(),
                stream: 1.0,
                text: t.into(),
                timestamp: None,
            })
            .collect(),
        warnings: warnings
            .into_iter()
            .map(|w| SolveWarning {
                text: w.into(),
                ..Default::default()
            })
            .collect(),
    }
}

fn vtx(digest: &str, name: &str, started: Option<f64>) -> BuildEvent {
    solve(
        vec![vertex(digest, name, started, None, false, None)],
        vec![],
        vec![],
        vec![],
    )
}

fn vtx_done(
    digest: &str,
    name: &str,
    started: f64,
    completed: f64,
    cached: bool,
    error: Option<&str>,
) -> BuildEvent {
    solve(
        vec![vertex(
            digest,
            name,
            Some(started),
            Some(completed),
            cached,
            error,
        )],
        vec![],
        vec![],
        vec![],
    )
}

fn out(digest: &str, text: &str) -> BuildEvent {
    solve(vec![], vec![], vec![(digest, text)], vec![])
}

fn status(
    id: &str,
    vertex: &str,
    current: f64,
    total: Option<f64>,
    completed: Option<f64>,
) -> SolveStatusEntry {
    SolveStatusEntry {
        id: id.into(),
        vertex: vertex.into(),
        current,
        total,
        started: Some(t_at(0.0)),
        completed: completed.map(t_at),
        ..Default::default()
    }
}

fn term() -> (BuildTerminal, Arc<Mutex<Vec<String>>>) {
    let plain: Arc<Mutex<Vec<String>>> = Default::default();
    let p = plain.clone();
    let t = BuildTerminal::new(BuildTerminalOptions {
        start: START,
        on_plain: Some(Box::new(move |l| p.lock().unwrap().push(l.to_string()))),
    });
    (t, plain)
}

fn lines(p: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    p.lock().unwrap().clone()
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

// @spec CTRL-STACK-050
#[test]
fn durations_are_seconds_and_tenths_below_a_minute_and_minutes_and_seconds_from_a_minute() {
    for (ms, want) in [
        (0.0, "0.0s"),
        (400.0, "0.4s"),
        (12_340.0, "12.3s"),
        (59_900.0, "59.9s"),
        (60_000.0, "1m00s"),
        (245_000.0, "4m05s"),
        (3_725_000.0, "62m05s"),
        (-5.0, "0.0s"),
    ] {
        assert_eq!(format_duration(ms), want, "{ms}");
    }
}

#[test]
fn timestamps_are_read_as_rfc3339_with_any_fraction_and_either_offset_form() {
    assert_eq!(parse_rfc3339_ms("2026-11-28T10:00:00.000Z"), Some(START));
    assert_eq!(
        parse_rfc3339_ms("2026-11-28T10:00:01.500Z"),
        Some(START + 1500.0)
    );
    assert_eq!(
        parse_rfc3339_ms("2026-11-28T10:00:01.123456789Z"),
        Some(START + 1123.0),
        "BuildKit writes nanoseconds"
    );
    assert_eq!(parse_rfc3339_ms("2026-11-28T12:00:00+02:00"), Some(START));
    assert_eq!(parse_rfc3339_ms("2026-11-28T04:30:00-05:30"), Some(START));
    assert_eq!(parse_rfc3339_ms("2026-11-28T10:00:00Z"), Some(START));
    for bad in ["", "yesterday", "2026-13-01T00:00:00Z", "2026-11-28"] {
        assert_eq!(parse_rfc3339_ms(bad), None, "{bad:?}");
    }
    assert_eq!(
        format_rfc3339_ms(START + 1500.0),
        "2026-11-28T10:00:01.500Z"
    );
}

// @spec CTRL-STACK-041
#[test]
fn step_output_is_numbered_in_first_arrival_order_with_a_header_before_the_first_line_and_after_another_line()
 {
    let (mut t, plain) = term();
    t.push(&vtx("sha256:a", "[1/2] FROM busybox", None));
    t.push(&vtx("sha256:b", "[2/2] RUN make", None));
    t.push(&out("sha256:b", &format!("{ESC}[32mok{ESC}[0m one\n")));
    t.push(&out("sha256:b", "two\n"));
    t.push(&out("sha256:a", "from a\n"));
    t.push(&out("sha256:b", "three\n"));
    let bytes = t.frame(START + 100.0);
    assert_eq!(
        lines(&plain),
        strs(&[
            "#2 [2/2] RUN make",
            "#2 ok one",
            "#2 two",
            "#1 [1/2] FROM busybox",
            "#1 from a",
            "#2 [2/2] RUN make",
            "#2 three"
        ])
    );
    assert!(
        bytes.contains(&format!("{ESC}[90m#2 [2/2] RUN make{ESC}[0m\r\n")),
        "{bytes:?}"
    );
    assert!(
        bytes.contains(&format!(
            "{ESC}[90m#2 {ESC}[0m{ESC}[32mok{ESC}[0m one{ESC}[0m\r\n"
        )),
        "{bytes:?}"
    );
}

// @spec CTRL-STACK-041
#[test]
fn step_output_keeps_the_text_after_the_last_carriage_return_and_removes_other_escapes_and_controls()
 {
    let (mut t, plain) = term();
    t.push(&vtx("sha256:a", "[1/1] RUN x", None));
    t.push(&out("sha256:a", &format!("10%\r50%\r100%{ESC}[K\n")));
    t.push(&out("sha256:a", &format!("{ESC}]0;title{ESC}\\a\tb{ESC}[2J{ESC}[3A\u{7}\u{0}c{ESC}]8;;http://x{ESC}\\link{ESC}]8;;{ESC}\\\n")));
    t.push(&out("sha256:a", &format!("{ESC}[1;38;5;196mred{ESC}[m\n")));
    let bytes = t.frame(START);
    assert_eq!(
        lines(&plain)[1..],
        strs(&["#1 100%", "#1 a\tbclink", "#1 red"])[..]
    );
    assert!(bytes.contains(&format!("{ESC}[1;38;5;196mred{ESC}[m{ESC}[0m\r\n")));
    for bad in [
        format!("{ESC}[2J"),
        format!("{ESC}[3A"),
        format!("{ESC}]"),
        "\u{7}".into(),
        "\u{0}".into(),
    ] {
        assert!(!bytes.contains(&bad), "{bad:?}");
    }
}

// @spec CTRL-STACK-041
#[test]
fn a_line_is_cut_after_4096_visible_characters_sgr_not_counted_never_split_and_any_after_the_cut_dropped()
 {
    let (mut t, plain) = term();
    t.push(&vtx("sha256:a", "[1/1] RUN x", None));
    t.push(&out(
        "sha256:a",
        &format!("{}{ESC}[1m{}{ESC}[0m\n", "a".repeat(4000), "b".repeat(200)),
    ));
    t.push(&out(
        "sha256:a",
        &format!("{}{ESC}[31mtail\n", "c".repeat(4096)),
    ));
    let bytes = t.frame(START);
    assert!(bytes.contains(&format!(
        "{ESC}[0m{}{ESC}[1m{}{ESC}[0m\r\n",
        "a".repeat(4000),
        "b".repeat(96)
    )));
    assert!(bytes.contains(&format!("{ESC}[0m{}{ESC}[0m\r\n", "c".repeat(4096))));
    assert_eq!(
        lines(&plain)[1],
        format!("#1 {}{}", "a".repeat(4000), "b".repeat(96))
    );
    assert_eq!(lines(&plain)[2], format!("#1 {}", "c".repeat(4096)));
}

// @spec CTRL-STACK-041
#[test]
fn text_after_a_steps_last_newline_is_held_until_a_later_newline_the_steps_completion_or_the_finish()
 {
    let (mut t, plain) = term();
    t.push(&vtx("sha256:a", "[1/3] RUN a", Some(0.0)));
    t.push(&vtx("sha256:b", "[2/3] RUN b", Some(0.0)));
    t.push(&vtx("sha256:c", "[3/3] RUN c", Some(0.0)));
    t.push(&out("sha256:a", "one\npar"));
    assert_eq!(
        lines(&plain),
        strs(&["#1 [1/3] RUN a", "#1 one"]),
        "the partial line is held"
    );
    t.push(&out("sha256:a", "tial\n"));
    assert_eq!(
        lines(&plain)[2..],
        strs(&["#1 partial"])[..],
        "a later newline ends it"
    );
    t.push(&out("sha256:b", "held to completion"));
    assert_eq!(lines(&plain).len(), 3);
    t.push(&vtx_done(
        "sha256:b",
        "[2/3] RUN b",
        0.0,
        1000.0,
        false,
        None,
    ));
    assert_eq!(
        lines(&plain)[3..],
        strs(&[
            "#2 [2/3] RUN b",
            "#2 held to completion",
            "=> [2/3] RUN b 1.0s"
        ])[..],
        "written when the step completes, before its completion line"
    );
    t.push(&out("sha256:c", "held to finish"));
    assert_eq!(lines(&plain).len(), 6);
    t.finish(true, START + 2000.0);
    assert_eq!(
        lines(&plain)[6..],
        strs(&["#3 [3/3] RUN c", "#3 held to finish", "FINISHED 2.0s"])[..],
        "written at finish, before FINISHED"
    );
    let bytes = t.frame(START + 2000.0);
    assert!(
        bytes.contains(&format!("#3 {ESC}[0mheld to finish{ESC}[0m\r\n")),
        "{bytes:?}"
    );
}

// @spec CTRL-STACK-041
#[test]
fn a_partial_line_is_held_until_its_end_arrives_and_written_when_the_step_completes() {
    let (mut t, plain) = term();
    t.push(&vtx("sha256:a", "[1/1] RUN x", Some(0.0)));
    t.push(&out("sha256:a", "hel"));
    t.push(&out("sha256:a", "lo\nwor"));
    assert_eq!(lines(&plain), strs(&["#1 [1/1] RUN x", "#1 hello"]));
    t.push(&vtx_done(
        "sha256:a",
        "[1/1] RUN x",
        0.0,
        100.0,
        false,
        None,
    ));
    assert_eq!(
        lines(&plain)[2..],
        strs(&["#1 wor", "=> [1/1] RUN x 0.1s"])[..]
    );
}

// @spec CTRL-STACK-049, CTRL-STACK-044
#[test]
fn completion_lines_are_blue_or_red_with_the_error_text_and_once_per_step() {
    let (mut t, plain) = term();
    t.push(&vtx_done(
        "sha256:a",
        "[1/3] FROM x",
        0.0,
        1500.0,
        false,
        None,
    ));
    t.push(&vtx_done(
        "sha256:a",
        "[1/3] FROM x",
        0.0,
        1500.0,
        true,
        None,
    ));
    t.push(&vtx_done("sha256:b", "[2/3] COPY .", 0.0, 0.0, true, None));
    t.push(&vtx("sha256:c", "[3/3] RUN make", Some(0.0)));
    t.push(&vtx_done(
        "sha256:c",
        "[3/3] RUN make",
        0.0,
        65_000.0,
        false,
        Some("exit code: 2"),
    ));
    let bytes = t.frame(START);
    assert_eq!(
        lines(&plain),
        strs(&[
            "=> [1/3] FROM x 1.5s",
            "=> CACHED [2/3] COPY .",
            "=> ERROR [3/3] RUN make 1m05s",
            "exit code: 2"
        ])
    );
    assert!(bytes.contains(&format!("{ESC}[34m=> [1/3] FROM x 1.5s{ESC}[0m\r\n")));
    assert!(bytes.contains(&format!("{ESC}[34m=> CACHED [2/3] COPY .{ESC}[0m\r\n")));
    assert!(bytes.contains(&format!(
        "{ESC}[31m=> ERROR [3/3] RUN make 1m05s{ESC}[0m\r\n"
    )));
    assert!(bytes.contains(&format!("{ESC}[31mexit code: 2{ESC}[0m\r\n")));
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

// @spec CTRL-STACK-049, CTRL-STACK-044
#[test]
fn warnings_compose_events_errors_and_text_lines_go_to_the_scroll_area_unnumbered() {
    let (mut t, plain) = term();
    t.push(&solve(
        vec![],
        vec![],
        vec![],
        vec!["FromAsCasing: 'as' and 'FROM' keywords' casing do not match"],
    ));
    t.push(&compose("Image cohost-voice", "Working", "Building"));
    t.push(&compose("Network n", "Working", "Creating"));
    t.push(&compose("Network n", "Working", "Creating")); // same text: no line
    t.push(&compose("Network n", "Done", "Created"));
    t.push(&BuildEvent::ComposeError {
        message: "Dockerfile:2\n\n   2 | >>> RUN x\nfailed to solve: y\n".into(),
    });
    t.push(&BuildEvent::Text {
        stream: OutputStream::Stderr,
        line: "a notice in plain text".into(),
    });
    let bytes = t.frame(START);
    assert_eq!(
        lines(&plain),
        strs(&[
            "WARNING: FromAsCasing: 'as' and 'FROM' keywords' casing do not match",
            "Image cohost-voice Building",
            "Network n Creating",
            "Network n Created",
            "Dockerfile:2",
            "",
            "   2 | >>> RUN x",
            "failed to solve: y",
            "a notice in plain text",
        ])
    );
    assert!(bytes.contains(&format!("{ESC}[33mWARNING: FromAsCasing")));
    assert!(bytes.contains(&format!("{ESC}[32mNetwork n Created{ESC}[0m\r\n")));
    assert!(
        bytes.contains(&format!("Network n Creating{ESC}[0m\r\n"))
            && !bytes.contains(&format!("{ESC}[32mNetwork n Creating"))
    );
    assert!(bytes.contains(&format!("{ESC}[31mfailed to solve: y{ESC}[0m\r\n")));
    assert!(bytes.contains(&format!("a notice in plain text{ESC}[0m\r\n")));
    let (mut long, lp) = term();
    long.push(&BuildEvent::Text {
        stream: OutputStream::Stdout,
        line: "z".repeat(5000),
    });
    assert_eq!(
        lines(&lp)[0],
        "z".repeat(4096),
        "every scroll-area line is cut as step output is"
    );
}

// @spec CTRL-STACK-042
#[test]
fn the_live_block_lists_running_steps_oldest_first_with_elapsed_time_bars_and_119_columns() {
    let (mut t, _) = term();
    t.push(&vtx(
        "sha256:late",
        &format!("[2/3] RUN later {}", "n".repeat(200)),
        Some(5000.0),
    ));
    t.push(&vtx("sha256:early", "[1/3] FROM cuda", Some(1000.0)));
    t.push(&vtx("sha256:done", "[0/3] done", Some(0.0)));
    t.push(&vtx_done(
        "sha256:done",
        "[0/3] done",
        0.0,
        500.0,
        false,
        None,
    ));
    t.push(&vtx("sha256:done", "[0/3] done", Some(600.0))); // sent again after completing: not running
    t.push(&solve(
        vec![],
        vec![
            status(
                "extracting sha256:abc",
                "sha256:early",
                25_000_000.0,
                Some(100_000_000.0),
                None,
            ),
            status("resolve docker.io/x", "sha256:early", 0.0, None, None), // no total: no bar
            status("done layer", "sha256:early", 5.0, Some(5.0), Some(2000.0)),
        ],
        vec![],
        vec![],
    ));
    let frame = t.frame(START + 13_000.0);
    let parts: Vec<&str> = frame.split("\r\n").collect();
    let block = &parts[parts.len() - 4..parts.len() - 1];
    assert_eq!(block[0], "=> [1/3] FROM cuda 12.0s");
    let bar = block[1].trim_start();
    assert!(
        bar.starts_with("extracting sha256:abc [") && bar.ends_with("] 25.0MB/100.0MB"),
        "{bar:?}"
    );
    assert!(
        bar.contains("=>"),
        "a partly filled bar ends in an arrow: {bar:?}"
    );
    let want: String = format!("=> [2/3] RUN later {}", "n".repeat(200))
        .chars()
        .take(119)
        .collect();
    assert_eq!(block[2], want);
    assert!(frame.ends_with(&format!("{}\r\n", block[2])));
}

// @spec CTRL-STACK-042
#[test]
fn live_block_lines_are_cut_by_display_width_tabs_one_space_wide_characters_two_never_a_split_pair()
{
    let block = |name: &str| -> String {
        let (mut t, _) = term();
        t.push(&vtx("sha256:a", name, Some(0.0)));
        t.frame(START + 1000.0)
            .replacen(&format!("{ESC}[J"), "", 1)
            .split("\r\n")
            .next()
            .unwrap()
            .to_string()
    };
    assert_eq!(block("RUN\techo hi"), "=> RUN echo hi 1.0s");
    assert_eq!(
        block(&format!("[1/1] RUN\techo {}", "漢".repeat(100))),
        format!("=> [1/1] RUN echo {}", "漢".repeat(50))
    );
    assert_eq!(
        block(&format!("a{}", "😀".repeat(80))),
        format!("=> a{}", "😀".repeat(57))
    );
    assert_eq!(
        block(&"e\u{301}".repeat(130)),
        format!("=> {}", "e\u{301}".repeat(116))
    );
}

// @spec CTRL-STACK-042
#[test]
fn the_live_block_has_at_most_12_lines_and_the_twelfth_counts_the_steps_not_shown() {
    let (mut t, _) = term();
    t.push(&vtx("sha256:s0", "step 0", Some(0.0)));
    t.push(&solve(
        vec![],
        (0..3)
            .map(|i| {
                status(
                    &format!("layer {i}"),
                    "sha256:s0",
                    1000.0,
                    Some(2000.0),
                    None,
                )
            })
            .collect(),
        vec![],
        vec![],
    ));
    for i in 1..14 {
        t.push(&vtx(
            &format!("sha256:s{i}"),
            &format!("step {i}"),
            Some(i as f64),
        ));
    }
    let frame = t.frame(START + 20_000.0);
    let mut ls: Vec<String> = frame
        .split("\r\n")
        .map(|l| l.replacen(&format!("{ESC}[J"), "", 1))
        .collect();
    ls.pop();
    assert_eq!(ls.len(), 12);
    assert_eq!(ls[0], "=> step 0 20.0s");
    assert!(ls[1].trim_start().starts_with("layer 0 ["));
    assert_eq!(ls[4], "=> step 1 20.0s");
    assert_eq!(ls[10], "=> step 7 20.0s");
    assert_eq!(ls[11], "... 6 more running");
}

// @spec CTRL-STACK-051
#[test]
fn frames_move_up_over_the_previous_block_erase_down_write_new_lines_then_the_block_and_are_empty_when_nothing_changed()
 {
    let (mut t, _) = term();
    assert_eq!(t.frame(START), "");
    t.push(&vtx("sha256:a", "[1/2] RUN a", Some(0.0)));
    t.push(&vtx("sha256:b", "[2/2] RUN b", Some(0.0)));
    assert_eq!(
        t.frame(START + 1000.0),
        format!("{ESC}[J=> [1/2] RUN a 1.0s\r\n=> [2/2] RUN b 1.0s\r\n")
    );
    assert_eq!(t.frame(START + 1040.0), "", "the block reads the same");
    t.push(&out("sha256:a", "hello\n"));
    assert_eq!(
        t.frame(START + 1040.0),
        format!(
            "{ESC}[2A\r{ESC}[J{ESC}[90m#1 [1/2] RUN a{ESC}[0m\r\n{ESC}[90m#1 {ESC}[0mhello{ESC}[0m\r\n=> [1/2] RUN a 1.0s\r\n=> [2/2] RUN b 1.0s\r\n"
        )
    );
    t.push(&vtx_done(
        "sha256:a",
        "[1/2] RUN a",
        0.0,
        1200.0,
        false,
        None,
    ));
    t.push(&vtx_done(
        "sha256:b",
        "[2/2] RUN b",
        0.0,
        1300.0,
        false,
        None,
    ));
    assert_eq!(
        t.frame(START + 2000.0),
        format!(
            "{ESC}[2A\r{ESC}[J{ESC}[34m=> [1/2] RUN a 1.2s{ESC}[0m\r\n{ESC}[34m=> [2/2] RUN b 1.3s{ESC}[0m\r\n"
        )
    );
    t.line("waiting");
    assert_eq!(
        t.frame(START + 2100.0),
        format!("{ESC}[Jwaiting{ESC}[0m\r\n"),
        "no block before: no cursor move"
    );
    t.push(&vtx("sha256:c", "[1/1] RUN c", Some(0.0)));
    t.push(&out("sha256:c", &format!("{ESC}[5Aup\n")));
    let f = t.frame(START + 3000.0);
    let cursor_up = f
        .char_indices()
        .filter(|(i, _)| f[*i..].starts_with(&format!("{ESC}[")))
        .filter(|(i, _)| {
            let rest = &f[*i + 2..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            !digits.is_empty() && rest[digits.len()..].starts_with('A')
        });
    assert_eq!(
        cursor_up.count(),
        0,
        "the scroll area never moves the cursor up"
    );
}

// @spec CTRL-STACK-043, CTRL-STACK-044
#[test]
fn finish_erases_the_live_block_and_appends_finished_or_failed_with_the_time_since_the_start() {
    let (mut ok, plain) = term();
    ok.push(&vtx("sha256:a", "[1/1] RUN a", Some(0.0)));
    ok.frame(START + 1000.0);
    ok.finish(true, START + 245_000.0);
    assert_eq!(
        ok.frame(START + 245_000.0),
        format!("{ESC}[1A\r{ESC}[J{ESC}[1;32mFINISHED 4m05s{ESC}[0m\r\n")
    );
    assert_eq!(lines(&plain).last().unwrap(), "FINISHED 4m05s");
    assert_eq!(ok.frame(START + 246_000.0), "");
    let (mut bad, bp) = term();
    bad.finish(false, START + 12_300.0);
    assert_eq!(
        bad.frame(START + 12_300.0),
        format!("{ESC}[J{ESC}[1;31mFAILED 12.3s{ESC}[0m\r\n")
    );
    assert_eq!(lines(&bp), strs(&["FAILED 12.3s"]));
}

// @spec CTRL-STACK-044
#[test]
fn the_renderers_own_escape_sequences_use_only_sgr_0_1_30_to_37_and_90_to_97_never_dim() {
    let (mut t, _) = term();
    t.push(&vtx("sha256:a", "[1/2] FROM x", Some(0.0)));
    t.push(&solve(
        vec![],
        vec![status("pull", "sha256:a", 10.0, Some(20.0), None)],
        vec![],
        vec![],
    ));
    t.frame(START + 500.0);
    t.push(&out("sha256:a", "plain output\n"));
    t.push(&vtx_done(
        "sha256:a",
        "[1/2] FROM x",
        0.0,
        100.0,
        false,
        None,
    ));
    t.push(&vtx_done(
        "sha256:b",
        "[2/2] RUN y",
        0.0,
        100.0,
        false,
        Some("boom"),
    ));
    t.push(&vtx_done("sha256:c", "[0/2] cached", 0.0, 0.0, true, None));
    t.push(&solve(vec![], vec![], vec![], vec!["careful"]));
    t.push(&compose("Image x", "Done", "Built"));
    t.push(&BuildEvent::ComposeError {
        message: "failed".into(),
    });
    t.push(&BuildEvent::Text {
        stream: OutputStream::Stdout,
        line: "text".into(),
    });
    t.line("mine");
    t.finish(false, START + 1000.0);
    let bytes = t.frame(START + 1000.0);
    let mut codes: Vec<String> = Vec::new();
    let mut other = String::new();
    let mut rest = bytes.as_str();
    while let Some(i) = rest.find('\u{1b}') {
        other.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        // `ESC [ <digits;> m`, `ESC [ <digits> A` or `ESC [ J`
        assert!(after.starts_with('['), "{after:?}");
        let body: String = after[1..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == ';')
            .collect();
        let term_char = after[1 + body.len()..].chars().next().unwrap();
        match term_char {
            'm' => codes.extend(body.split(';').map(String::from)),
            'A' | 'J' => {}
            c => panic!("an escape ending in {c}"),
        }
        rest = &after[1 + body.len() + 1..];
    }
    other.push_str(rest);
    let mut allowed: Vec<String> = vec!["0".into(), "1".into()];
    allowed.extend((30..38).chain(90..98).map(|n| n.to_string()));
    for c in &codes {
        assert!(allowed.contains(c), "code {c}");
    }
    assert!(!codes.contains(&"2".to_string()));
    assert!(!other.contains('\u{1b}'));
}

// @spec CTRL-STACK-052
#[test]
fn every_scroll_area_line_is_yielded_as_plain_text_in_order_and_line_is_a_text_line() {
    let (mut t, plain) = term();
    t.push(&vtx("sha256:a", "[voice 2/8] COPY . .", Some(0.0)));
    t.push(&out(
        "sha256:a",
        &format!("{ESC}[1madded{ESC}[0m 412 packages\n"),
    ));
    t.push(&vtx_done(
        "sha256:a",
        "[voice 2/8] COPY . .",
        0.0,
        400.0,
        true,
        None,
    ));
    t.push(&solve(vec![], vec![], vec![], vec!["w"]));
    t.push(&compose("Container cohost-voice-1", "Done", "Started"));
    t.push(&BuildEvent::Text {
        stream: OutputStream::Stderr,
        line: "notice".into(),
    });
    t.line(&format!("waiting for {ESC}[31mreadiness{ESC}[0m\u{7}"));
    t.finish(true, START + 252_000.0);
    assert_eq!(
        lines(&plain),
        strs(&[
            "#1 [voice 2/8] COPY . .",
            "#1 added 412 packages",
            "=> CACHED [voice 2/8] COPY . .",
            "WARNING: w",
            "Container cohost-voice-1 Started",
            "notice",
            "waiting for readiness",
            "FINISHED 4m12s"
        ])
    );
    assert!(t.frame(START + 252_000.0).contains(&format!(
        "waiting for {ESC}[31mreadiness{ESC}[0m{ESC}[0m\r\n"
    )));
}

#[test]
fn the_plain_helpers_remove_escapes_and_controls_and_keep_text_after_the_last_carriage_return() {
    assert_eq!(
        plain_output_line(&format!("10%\r{ESC}[31m100%{ESC}[0m\u{7}x")),
        "100%x"
    );
    assert_eq!(
        strip_escapes(&format!("a{ESC}[1mb{ESC}]0;t\u{7}c\td\u{0}")),
        "abc\td"
    );
    assert_eq!(
        strip_escapes(&format!("a{ESC}")),
        "a",
        "a lone escape at the end is removed"
    );
    assert_eq!(
        strip_escapes(&format!("a{ESC}[12")),
        "a",
        "an unfinished sequence is removed"
    );
    assert_eq!(
        strip_escapes(&format!("a{ESC}(Bb")),
        "ab",
        "a two-byte escape is removed"
    );
}

// @spec CTRL-STACK-042
#[test]
fn sizes_are_rounded_to_one_place_as_javascript_rounds_them() {
    // `(0.15).toFixed(1)` is "0.1" (the double is below the tie) and `(1.25).toFixed(1)` is "1.3" (an exact tie goes up).
    let (mut t, _) = term();
    t.push(&vtx("sha256:a", "step", Some(0.0)));
    t.push(&solve(
        vec![],
        vec![
            status("a", "sha256:a", 150.0, Some(1000.0), None),
            status("b", "sha256:a", 1250.0, Some(2_500_000.0), None),
            status("c", "sha256:a", 999_949.0, Some(3_000_000_000.0), None),
            status("d", "sha256:a", 999_950.0, Some(3_000_000_000.0), None),
        ],
        vec![],
        vec![],
    ));
    let frame = t.frame(START + 1000.0);
    assert!(frame.contains("0.1kB/1.0kB"), "{frame:?}");
    assert!(frame.contains("1.3kB/2.5MB"), "{frame:?}");
    assert!(frame.contains("999.9kB/3.0GB"), "{frame:?}");
    assert!(frame.contains("1000.0kB/3.0GB"), "{frame:?}");
}
