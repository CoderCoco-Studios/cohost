//! Running without a window, end to end through `run` (DESK-HEAD-001 to -003, -005 to -010, DESK-UNL-005): the one warning, the unlock line the
//! app writes itself from an app link and when, the line under it, and the listeners answering as they do with a window.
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

/// The cookies the server sets for `link`, opened from this machine.
async fn cookies_of(rig: &Rig, link: &str) -> Vec<String> {
    let r = raw(
        rig.port,
        "GET",
        link.strip_prefix(&format!("http://127.0.0.1:{}", rig.port))
            .unwrap(),
        &[],
    )
    .await;
    assert_eq!(r.status, 303, "{}", r.head);
    r.head
        .lines()
        .filter_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.eq_ignore_ascii_case("set-cookie").then(|| {
                value
                    .trim()
                    .split('=')
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
        })
        .collect()
}

// @spec DESK-HEAD-008, DESK-UNL-001
#[tokio::test(flavor = "multi_thread")]
async fn the_line_the_app_writes_is_from_an_app_link_which_gives_the_owner_session_on_this_machine()
{
    let mut rig = Rig::new(false);
    rig.window
        .set(|b| b.factory_fails = Some("no display".into()));
    rig.start(&[]);
    let out = rig
        .stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    assert_eq!(
        out.lines().count(),
        1,
        "normal mode: the unlock line and no line under it: {out}"
    );
    let links = line_links(&out);
    assert_eq!(
        cookies_of(&rig, &links[0]).await,
        vec!["cohost_owner".to_string(), "cohost_session".to_string()],
        "the terminal stands in for the window"
    );
    // The line is on standard output alone: not in the app's log, and not on standard error.
    let nonce = links[0].rsplit("n=").next().unwrap().to_string();
    assert!(!rig.stderr.text().contains(&nonce));
    assert!(rig.log_lines().iter().all(|l| !l.contains(&nonce)));
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-008, DESK-HEAD-010
#[tokio::test(flavor = "multi_thread")]
async fn without_a_window_in_a_recovery_mode_that_allows_no_session_the_line_is_written_with_the_line_under_it()
 {
    let mut rig = Rig::new(true);
    std::fs::remove_file(rig.dir.path().join("key/master.key")).unwrap();
    rig.window
        .set(|b| b.factory_fails = Some("no display".into()));
    rig.start(&[]);
    let out = rig.stdout.until(|t| t.contains("recovery screen")).await;
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(
        lines[0].starts_with(&format!(
            "Unlock this browser: http://127.0.0.1:{}/unlock?n=",
            rig.port
        )),
        "{out}"
    );
    assert_eq!(
        lines[1],
        "This link works only in a browser on this machine: it opens the recovery screen."
    );
    // On this machine the link gives the owner session, and no browser session, which this cause cannot make.
    let links = line_links(&out);
    assert_eq!(
        cookies_of(&rig, &links[0]).await,
        vec!["cohost_owner".to_string()]
    );
    // Neither line is in the app's log or on standard error, which hold the one warning.
    assert_eq!(
        rig.stderr.text().lines().count(),
        1,
        "{}",
        rig.stderr.text()
    );
    assert!(!rig.stderr.text().contains("only in a browser"));
    assert!(
        rig.log_lines()
            .iter()
            .all(|l| !l.contains("only in a browser") && !l.contains("unlock?n=")),
        "{:?}",
        rig.log_lines()
    );
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-009, DESK-HEAD-010
#[tokio::test(flavor = "multi_thread")]
async fn without_a_window_a_change_of_the_cause_writes_a_fresh_line_of_that_mode() {
    let mut rig = Rig::new(true);
    rig.window
        .set(|b| b.factory_fails = Some("no display".into()));
    rig.start(&[]);
    let out = rig
        .stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    assert_eq!(
        out.lines().count(),
        1,
        "invalid settings: no line under it: {out}"
    );
    // The key file goes: the next check reports the cause `missing-key`, and the app writes a line of that mode.
    std::fs::remove_file(rig.dir.path().join("key/master.key")).unwrap();
    assert_eq!(raw(rig.port, "GET", "/recovery", &[]).await.status, 200);
    let out = rig.stdout.until(|t| t.contains("recovery screen")).await;
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    let links = line_links(&out);
    assert_eq!(links.len(), 2);
    assert_ne!(links[0], links[1], "a fresh link each time");
    assert!(lines[2].starts_with("This link works only in a browser on this machine"));
    assert_eq!(rig.stderr.text().lines().count(), 1, "one warning only");
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-008, DESK-HEAD-009, DESK-HEAD-010, DESK-WIN-008
#[tokio::test(flavor = "multi_thread")]
async fn without_a_window_in_setup_mode_the_line_is_written_with_the_setup_note_and_a_fresh_one_when_normal_mode_starts()
 {
    let mut rig = Rig::new(false);
    common::drop_token(&rig.data);
    rig.window
        .set(|b| b.factory_fails = Some("no display".into()));
    rig.start(&[]);
    let out = rig.stdout.until(|t| t.contains("setup screen")).await;
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(
        lines[0].starts_with(&format!(
            "Unlock this browser: http://127.0.0.1:{}/unlock?n=",
            rig.port
        )),
        "{out}"
    );
    assert_eq!(
        lines[1],
        "This link works only in a browser on this machine: it opens the setup screen."
    );
    assert_eq!(
        rig.stderr.text().lines().count(),
        1,
        "the one warning: {}",
        rig.stderr.text()
    );
    assert!(
        rig.log_lines()
            .iter()
            .all(|l| !l.contains("only in a browser") && !l.contains("unlock?n=")),
        "{:?}",
        rig.log_lines()
    );
    // On this machine the link gives the owner session and nothing else: setup mode makes no browser session.
    let links = line_links(&out);
    let opened = raw(
        rig.port,
        "GET",
        links[0]
            .strip_prefix(&format!("http://127.0.0.1:{}", rig.port))
            .unwrap(),
        &[],
    )
    .await;
    assert_eq!(opened.status, 303, "{}", opened.head);
    let cookies: Vec<String> = opened
        .head
        .lines()
        .filter_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.eq_ignore_ascii_case("set-cookie").then(|| {
                value
                    .trim()
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
        })
        .collect();
    assert_eq!(cookies.len(), 1, "{cookies:?}");
    assert!(cookies[0].starts_with("cohost_owner="), "{cookies:?}");

    // Setup is finished with that session: normal mode starts and a fresh line is written, with no note under it.
    common::finish_setup(rig.port, &cookies[0]).await;
    let out = rig.stdout.until(|t| t.lines().count() >= 3).await;
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(
        lines[2].starts_with(&format!(
            "Unlock this browser: http://127.0.0.1:{}/unlock?n=",
            rig.port
        )),
        "{out}"
    );
    assert_ne!(lines[2], lines[0]);
    assert!(!rig.everything().contains(common::TOKEN));
    assert_eq!(rig.stop_and_finish().await, 0);
}
