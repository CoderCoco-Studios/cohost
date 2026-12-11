//! Running without a window, end to end through `run` (DESK-HEAD-001 to -003, -005 to -010, DESK-UNL-005): the one warning, the unlock line the
//! app writes itself and when, and the listeners answering as they do with a window.
mod common;
use cohost_desktop::shell::no_window_layer;
use common::fake_window::Op;
use common::rig::Rig;
use common::{fix_invalid, raw};

fn line_links(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("Unlock this browser: "))
        .map(String::from)
        .collect()
}

// @spec DESK-HEAD-001, DESK-HEAD-002, DESK-HEAD-008
#[tokio::test(flavor = "multi_thread")]
async fn a_window_that_cannot_open_writes_one_warning_to_both_keeps_the_server_running_and_writes_a_fresh_unlock_line()
 {
    let mut rig = Rig::new(false);
    rig.window
        .set(|b| b.factory_fails = Some("no display".into()));
    rig.start(&[]);
    let out = rig
        .stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    let err = rig.stderr.text();
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("no display"), "{err}");
    assert_eq!(rig.log_lines().len(), 1);
    assert!(rig.log_lines()[0].contains("no display"));
    // The attempt was made: whatever the environment says is not asked.
    assert_eq!(rig.window.ops(), vec![Op::Made]);
    // One line, from a fresh link made after the failure, that a browser can use to get a session.
    let links = line_links(&out);
    assert_eq!(links.len(), 1, "{out}");
    assert!(links[0].starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)));
    let r = raw(
        rig.port,
        "GET",
        links[0]
            .strip_prefix(&format!("http://127.0.0.1:{}", rig.port))
            .unwrap(),
        &[],
    )
    .await;
    assert!(
        r.status == 302 || r.status == 303,
        "{} {}",
        r.status,
        r.head
    );
    assert!(
        r.head.to_ascii_lowercase().contains("set-cookie"),
        "{}",
        r.head
    );
    // The server keeps running.
    assert_eq!(raw(rig.port, "GET", "/health", &[]).await.status, 200);
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-007, DESK-HEAD-001
#[tokio::test(flavor = "multi_thread")]
async fn the_windowless_build_takes_the_headless_path_with_the_cause_that_it_has_no_window_layer() {
    let mut rig = Rig::with(false, |s| s.factory = Some(no_window_layer()));
    rig.start(&[]);
    rig.stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    assert!(
        rig.stderr.text().contains("no window layer"),
        "{}",
        rig.stderr.text()
    );
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-003
#[tokio::test(flavor = "multi_thread")]
async fn both_listeners_answer_as_they_do_with_a_window() {
    async fn answers(rig: &Rig) -> Vec<(u16, String)> {
        let mut out = Vec::new();
        for (port, path) in [
            (rig.port, "/health"),
            (rig.port, "/app/identity"),
            (rig.port, "/no-such-path"),
            (rig.lan_port, "/health"),
            (rig.lan_port, "/no-such-path"),
            (rig.lan_port, "/app/identity"),
        ] {
            let r = raw(port, "GET", path, &[]).await;
            out.push((r.status, r.text()));
        }
        out
    }
    let mut windowed = Rig::new(false);
    windowed.start(&[]);
    windowed.shown().await;
    let with = answers(&windowed).await;
    let mut headless = Rig::new(false);
    headless
        .window
        .set(|b| b.factory_fails = Some("no display".into()));
    headless.start(&[]);
    headless
        .stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    let without = answers(&headless).await;
    assert_eq!(with, without);
    assert_eq!(with[0].0, 200);
    assert_eq!(with[1], (200, r#"{"app":"cohost-desktop"}"#.into()));
    assert_eq!(with[5].0, 404);
    assert_eq!(windowed.close_and_finish().await, 0);
    assert_eq!(headless.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-006
#[tokio::test(flavor = "multi_thread")]
async fn a_window_that_ends_without_being_closed_is_a_window_that_cannot_be_opened() {
    let mut rig = Rig::new(false);
    rig.start(&[]);
    rig.shown().await;
    assert_eq!(rig.stdout.text(), "");
    rig.window.events().on_ended();
    let out = rig
        .stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    assert_eq!(line_links(&out).len(), 1);
    assert_eq!(
        rig.stderr.text().lines().count(),
        1,
        "{}",
        rig.stderr.text()
    );
    assert_eq!(rig.log_lines().len(), 1);
    assert_eq!(raw(rig.port, "GET", "/health", &[]).await.status, 200);
    // A raise with no window is answered 204 and changes nothing (DESK-PROC-007).
    let nonce = std::fs::read_to_string(rig.nonce_file()).unwrap();
    let r = common::raw_body(
        rig.port,
        "POST",
        "/app/raise",
        &[("x-cohost-raise", &nonce)],
        b"",
    )
    .await;
    assert_eq!(r.status, 204);
    assert!(!rig.window.ops().contains(&Op::Raise));
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-009, DESK-HEAD-008
#[tokio::test(flavor = "multi_thread")]
async fn without_a_window_a_fresh_unlock_line_is_written_each_time_normal_mode_starts_after_recovery_mode()
 {
    let mut rig = Rig::new(true);
    rig.window
        .set(|b| b.factory_fails = Some("no display".into()));
    rig.start(&[]);
    let out = rig
        .stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    assert_eq!(line_links(&out).len(), 1);
    fix_invalid(rig.port).await;
    let out = rig
        .stdout
        .until(|t| t.matches("Unlock this browser: ").count() >= 2)
        .await;
    let links = line_links(&out);
    assert_eq!(links.len(), 2, "{out}");
    assert_ne!(links[0], links[1], "a fresh link each time");
    assert_eq!(rig.stderr.text().lines().count(), 1, "one warning only");
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-010
#[tokio::test(flavor = "multi_thread")]
async fn without_a_window_in_a_recovery_mode_that_allows_no_session_no_unlock_line_is_written() {
    let mut rig = Rig::new(true);
    std::fs::remove_file(rig.dir.path().join("key/master.key")).unwrap();
    rig.window
        .set(|b| b.factory_fails = Some("no display".into()));
    rig.start(&[]);
    rig.stderr.until(|t| t.contains("no display")).await;
    // The warning is written when the line would be, so the absence is settled.
    assert_eq!(rig.stdout.text(), "");
    assert_eq!(rig.stop_and_finish().await, 0);
    assert_eq!(rig.stdout.text(), "");
}
