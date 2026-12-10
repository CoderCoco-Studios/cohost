//! The plain-text log of a progress record, ported from `services/dashboard/test/stack-progress.test.ts` and
//! `stack-log-route.test.ts` (DASH-HOST-STACK-020).
use cohost_dashboard::build_log::{LOG_CAP_BYTES, PlainLog};

// @spec DASH-HOST-STACK-020
#[test]
fn a_log_under_its_cap_keeps_every_line_each_ended_by_a_newline_and_an_empty_one_is_empty() {
    let mut log = PlainLog::with_cap(40);
    assert_eq!(log.text(), "");
    log.add(&"a".repeat(10));
    log.add(&"b".repeat(10));
    assert_eq!(
        log.text(),
        format!("{}\n{}\n", "a".repeat(10), "b".repeat(10))
    );
    assert_eq!(log.count(), 2);
    assert_eq!(log.tail(1), ["b".repeat(10)]);
    assert_eq!(log.tail(5).len(), 2);
}

// @spec DASH-HOST-STACK-020
#[test]
fn a_line_that_alone_passes_the_cap_is_cut_to_fit_keeping_its_start_and_the_marker_and_each_newline_count()
 {
    let mut log = PlainLog::with_cap(40);
    log.add(&"a".repeat(10));
    log.add(&"b".repeat(10));
    log.add(&"c".repeat(30));
    // The marker `[2 earlier lines dropped]` is 25 bytes and its newline one; the line keeps 40 - 26 - 1 = 13 bytes.
    assert_eq!(
        log.text(),
        format!("[2 earlier lines dropped]\n{}\n", "c".repeat(13))
    );
    assert_eq!(log.count(), 3);
    let mut first = PlainLog::with_cap(10);
    first.add(&"é".repeat(10)); // two bytes each: a cut never splits a character
    assert_eq!(first.text(), format!("{}\n", "é".repeat(4)));
}

// @spec DASH-HOST-STACK-020
#[test]
fn the_default_log_keeps_at_most_2_mib_drops_the_oldest_lines_behind_a_marker_and_counts_every_line()
 {
    let mut log = PlainLog::new();
    let n = 3000usize;
    for i in 0..n {
        log.add(&format!("{i:04} {}", "x".repeat(995)));
    }
    let text = log.text();
    assert!(text.len() <= LOG_CAP_BYTES);
    let lines: Vec<&str> = text.lines().collect();
    let dropped: usize = lines[0]
        .strip_prefix('[')
        .and_then(|l| l.strip_suffix(" earlier lines dropped]"))
        .expect("the marker comes first")
        .parse()
        .unwrap();
    assert_eq!(lines.len() - 1 + dropped, n, "kept and dropped add up");
    assert!(lines[1].starts_with(&format!("{dropped:04}")));
    assert!(
        text.len() + 1001 > LOG_CAP_BYTES,
        "no more dropped than needed"
    );
    assert_eq!(log.count(), n as u64);
    assert_eq!(log.tail(2).len(), 2);
    assert!(!log.tail(2).iter().any(|l| l.contains("earlier lines")));
}

// @spec DASH-HOST-STACK-020
#[test]
fn many_short_lines_are_dropped_a_few_at_a_time_and_the_count_marker_follows_every_drop() {
    let mut log = PlainLog::with_cap(100);
    for i in 0..1000 {
        log.add(&format!("line {i}"));
    }
    let text = log.text();
    assert!(text.len() <= 100);
    assert!(text.starts_with('['), "{text}");
    assert!(text.ends_with("line 999\n"));
    assert_eq!(log.count(), 1000);
}
