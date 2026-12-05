//! Splitting a stream's chunks into lines (CTRL-STACK-038). Ported from the line cases of `build-progress.test.ts`.
use cohost_control::lines::{LINE_MAX_CHARS, LineSplitter, SplitLine};

fn line(s: &str) -> SplitLine {
    SplitLine::Line(s.to_string())
}

// @spec CTRL-STACK-038
#[test]
fn lines_end_at_a_newline_and_lose_one_trailing_carriage_return() {
    let mut s = LineSplitter::default();
    assert_eq!(
        s.push("a\nb\r\nc\r\r\n"),
        [line("a"), line("b"), line("c\r")]
    );
    assert_eq!(s.end(), []);
}

// @spec CTRL-STACK-038
#[test]
fn a_partial_line_is_held_until_its_end_arrives_or_the_stream_ends() {
    let mut s = LineSplitter::default();
    assert_eq!(s.push("par"), []);
    assert_eq!(s.push("tial\nrest"), [line("partial")]);
    assert_eq!(s.end(), [line("rest")]);
    assert_eq!(s.end(), [], "ending twice yields nothing more");
}

// @spec CTRL-STACK-038
#[test]
fn an_empty_line_is_a_line() {
    let mut s = LineSplitter::default();
    assert_eq!(s.push("\n\nx\n"), [line(""), line(""), line("x")]);
}

// @spec CTRL-STACK-038
#[test]
fn a_line_over_the_limit_is_dropped_as_it_arrives_and_stands_as_its_length() {
    assert_eq!(LINE_MAX_CHARS, 1_048_576);
    let big = LINE_MAX_CHARS + 10;
    let mut s = LineSplitter::default();
    assert_eq!(s.push(&"x".repeat(600_000)), []);
    assert_eq!(
        s.push(&format!("{}\nnext\n", "x".repeat(big - 600_000))),
        [SplitLine::Dropped(big), line("next")]
    );
    let mut e = LineSplitter::default();
    assert_eq!(e.push(&"y".repeat(LINE_MAX_CHARS)), []);
    assert_eq!(e.push("yy"), []);
    assert_eq!(e.end(), [SplitLine::Dropped(LINE_MAX_CHARS + 2)]);
}

// @spec CTRL-STACK-038
#[test]
fn a_line_of_exactly_the_limit_is_kept() {
    let mut s = LineSplitter::default();
    let got = s.push(&format!("{}\n", "z".repeat(LINE_MAX_CHARS)));
    assert_eq!(got.len(), 1);
    let SplitLine::Line(l) = &got[0] else {
        panic!("dropped")
    };
    assert_eq!(l.len(), LINE_MAX_CHARS);
}

// @spec CTRL-STACK-038
#[test]
fn the_limit_counts_utf16_units_as_javascript_counts_a_string() {
    let mut s = LineSplitter::default();
    // Each emoji is two UTF-16 units: half the limit's worth of them is exactly the limit.
    let exact = "😀".repeat(LINE_MAX_CHARS / 2);
    assert!(matches!(
        s.push(&format!("{exact}\n"))[0],
        SplitLine::Line(_)
    ));
    let over = "😀".repeat(LINE_MAX_CHARS / 2 + 1);
    assert_eq!(
        s.push(&format!("{over}\n")),
        [SplitLine::Dropped(LINE_MAX_CHARS + 2)]
    );
}
