//! The window, end to end through `run` with a fake window (DESK-WIN-001 to -006, DESK-UNL-001 to -005, DESK-WV-001, -004, -005, -006,
//! DESK-PROC-007): the address it opens on, the unlock link consumed before the first page, the close rule and its dialog, the navigation
//! policy, and the reload when the mode changes.
mod common;
use cohost_desktop::lifecycle::{DIALOG_DEFAULT, DialogAnswer};
use cohost_desktop::shell::{CloseAnswer, NavigationAnswer, NewWindowAnswer};
use common::fake_window::{Op, next_op};
use common::rig::{FakeOpener, Rig};
use common::{drop_token, finish_setup, fix_invalid, raw, raw_body};
use std::time::Duration;

// @spec DESK-WIN-001, DESK-UNL-001, DESK-LAY-007
#[tokio::test(flavor = "multi_thread")]
async fn the_window_is_opened_once_on_a_fresh_unlock_link_that_the_server_reports_redeemed_and_no_blank_page_is_loaded()
 {
    let mut rig = Rig::new(false);
    rig.start(&[]);
    let first = rig.shown().await;
    assert!(
        first.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{first}"
    );
    assert_eq!(rig.close_and_finish().await, 0);
    let ops = rig.window.ops();
    assert_eq!(ops[..2], [Op::Made, Op::Open(first.clone())], "{ops:?}");
    assert!(
        !ops.iter().any(|o| matches!(o, Op::Load(_))),
        "no other page is loaded: {ops:?}"
    );
}

// @spec DESK-WIN-001
#[tokio::test(flavor = "multi_thread")]
async fn an_unspecified_host_address_is_shown_as_loopback() {
    let mut rig = Rig::new(false);
    rig.start(&["--host", "0.0.0.0"]);
    let first = rig.shown().await;
    assert!(
        first.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{first}"
    );
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-WIN-001
#[tokio::test(flavor = "multi_thread")]
async fn a_host_address_that_is_neither_unspecified_nor_default_is_shown_as_it_is() {
    let mut rig = Rig::new(false);
    rig.start(&["--host", "127.0.0.3"]);
    let first = rig.shown().await;
    assert!(
        first.starts_with(&format!("http://127.0.0.3:{}/unlock?n=", rig.port)),
        "{first}"
    );
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-WIN-001, DESK-WIN-004, DESK-UNL-001
#[tokio::test(flavor = "multi_thread")]
async fn in_recovery_mode_with_invalid_settings_the_window_opens_on_the_recovery_listener_and_consumes_a_link()
 {
    let mut rig = Rig::new(true);
    rig.start(&[]);
    let shown = rig.shown().await;
    assert!(
        shown.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{shown}"
    );
    // The page the window shows is the one the server serves there, and the app has none of its own.
    assert_eq!(rig.window.ops(), vec![Op::Made, Op::Open(shown)]);
    assert_eq!(raw(rig.port, "GET", "/recovery", &[]).await.status, 200);
    assert_eq!(raw(rig.port, "GET", "/no-such-path", &[]).await.status, 503);
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-UNL-001, DESK-UNL-003, DESK-WIN-004
#[tokio::test(flavor = "multi_thread")]
async fn in_recovery_mode_with_no_session_to_make_the_window_still_opens_on_an_app_link_that_the_owner_cookie_alone_redeems()
 {
    let mut rig = Rig::new(true);
    // The key file is gone: the cause is `missing-key`, which can make no session cookie.
    std::fs::remove_file(rig.dir.path().join("key/master.key")).unwrap();
    rig.start(&[]);
    let shown = rig.shown().await;
    assert!(
        shown.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "an app link, not the bare page address: {shown}"
    );
    assert_eq!(rig.window.ops(), vec![Op::Made, Op::Open(shown.clone())]);
    // The link was used up by the window, which the server answered with the owner cookie alone: it counts as the redemption, so
    // the window stays and the app does not fall back to running without one.
    rig.owner().await;
    let again = raw(
        rig.port,
        "GET",
        shown
            .strip_prefix(&format!("http://127.0.0.1:{}", rig.port))
            .unwrap(),
        &[],
    )
    .await;
    assert_eq!(again.status, 400, "the window consumed the link");
    assert_eq!(raw(rig.port, "GET", "/recovery", &[]).await.status, 200);
    assert_eq!(rig.stderr.text(), "", "no warning: the window is open");
    assert_eq!(
        rig.stdout.text(),
        "",
        "no line: nothing is printed for a window"
    );
    assert!(!rig.window.ops().contains(&Op::Close));
    let nonce = shown.rsplit("n=").next().unwrap().to_string();
    assert!(
        !rig.everything().contains(&nonce),
        "the link is in no stream and no log"
    );
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-UNL-006, DESK-UNL-008
#[tokio::test(flavor = "multi_thread")]
async fn a_cause_that_can_make_no_session_reported_while_the_window_is_open_loads_a_fresh_app_link_never_the_bare_page()
 {
    let mut rig = Rig::new(true);
    rig.start(&[]);
    let first = rig.shown().await;
    // The key file goes while recovery mode holds with invalid settings: the next check finds the cause `missing-key`.
    std::fs::remove_file(rig.dir.path().join("key/master.key")).unwrap();
    assert_eq!(raw(rig.port, "GET", "/recovery", &[]).await.status, 200);
    let next = rig.loaded().await;
    assert!(
        next.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "a fresh app link, never the bare page address: {next}"
    );
    assert_ne!(next, first);
    // The owner cookie alone redeemed it: the window stays, and nothing is printed.
    assert_eq!(raw(rig.port, "GET", "/health", &[]).await.status, 200);
    assert_eq!(rig.stderr.text(), "");
    assert_eq!(rig.stdout.text(), "");
    assert!(!rig.window.ops().contains(&Op::Close));
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-UNL-002, DESK-UNL-004
#[tokio::test(flavor = "multi_thread")]
async fn the_link_the_window_consumes_is_in_no_stream_and_no_log_and_the_server_prints_no_unlock_line()
 {
    let mut rig = Rig::new(false);
    rig.start(&[]);
    rig.shown().await;
    let link = rig.consumed_link().expect("a link was consumed");
    let nonce = link.rsplit("n=").next().unwrap().to_string();
    assert!(nonce.len() > 8);
    let all = rig.everything();
    assert!(!all.contains(&link) && !all.contains(&nonce), "{all}");
    assert!(
        !rig.stdout.text().contains("Unlock this browser"),
        "{}",
        rig.stdout.text()
    );
    assert_eq!(rig.stdout.text(), "");
    assert_eq!(rig.stderr.text(), "");
    assert_eq!(rig.close_and_finish().await, 0);

    // The same holds in recovery mode with invalid settings.
    let mut rig = Rig::new(true);
    rig.start(&[]);
    rig.shown().await;
    let link = rig.consumed_link().expect("a link was consumed");
    assert!(!rig.everything().contains(&link));
    assert!(!rig.stdout.text().contains("Unlock this browser"));
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-UNL-005, DESK-HEAD-001, DESK-HEAD-005
#[tokio::test(flavor = "multi_thread")]
async fn a_link_the_server_does_not_report_redeemed_is_a_window_that_cannot_be_opened_the_link_is_revoked_and_the_warning_names_no_link()
 {
    for how in [
        "not redeemed",
        "open fails",
        "open fails and quotes the url",
    ] {
        let mut rig = Rig::new(false);
        rig.window.set(|b| match how {
            "not redeemed" => b.redeem = false,
            "open fails" => b.open_fails = Some("the webview died".into()),
            _ => {
                b.open_fails = Some("the webview died".into());
                b.echo_url = true;
            }
        });
        rig.start(&[]);
        let line = rig
            .stdout
            .until(|t| t.contains("Unlock this browser: "))
            .await;
        let link = rig.consumed_link().expect("a link was loaded first");
        let nonce = link.rsplit("n=").next().unwrap().to_string();
        // One warning, to standard error and to the log, naming the cause and not the link.
        let err = rig.stderr.text();
        assert_eq!(err.lines().count(), 1, "{how}: {err}");
        assert_eq!(rig.log_lines().len(), 1, "{how}");
        assert!(
            !err.contains(&nonce) && !rig.log_lines()[0].contains(&nonce),
            "{how}: {err}"
        );
        // The window is destroyed, the unredeemed link is revoked (the server refuses it now), and the one unlock line comes from a fresh link.
        // The close runs on the blocking pool and may land after the line is printed: wait (bounded) for it.
        next_op(&mut rig.ops, |o| *o == Op::Close).await;
        assert_eq!(rig.window.ops().last(), Some(&Op::Close), "{how}");
        let revoked = raw(
            rig.port,
            "GET",
            link.strip_prefix(&format!("http://127.0.0.1:{}", rig.port))
                .unwrap(),
            &[],
        )
        .await;
        assert!(
            revoked
                .head
                .to_ascii_lowercase()
                .find("set-cookie")
                .is_none(),
            "{how}: {}",
            revoked.head
        );
        assert_eq!(line.matches("Unlock this browser: ").count(), 1, "{how}");
        assert!(!line.contains(&nonce), "{how}: {line}");
        assert!(line.ends_with('\n'));
        assert_eq!(rig.stop_and_finish().await, 0);
    }
}

// @spec DESK-WIN-002
#[tokio::test(flavor = "multi_thread")]
async fn closing_the_window_with_no_lan_page_stops_the_server_and_exits_0() {
    let mut rig = Rig::new(false);
    rig.start(&[]);
    rig.shown().await;
    let events = rig.window.events();
    assert_eq!(events.on_close_requested(), CloseAnswer::Allow);
    assert_eq!(rig.finish().await, 0);
    assert!(
        !rig.window.ops().iter().any(|o| matches!(o, Op::Dialog(_))),
        "no dialog"
    );
    // The listeners are released.
    drop(common::occupy(rig.port));
    drop(common::occupy(rig.lan_port));
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A page connected through the LAN listener, until the server has counted it.
async fn lan_page(port: u16) -> Ws {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/avatar/ws"))
        .await
        .expect("the LAN listener admits the page");
    ws.send(Message::Ping(Vec::new().into())).await.unwrap();
    loop {
        let m = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("the pong")
            .expect("open")
            .expect("no error");
        if matches!(m, Message::Pong(_)) {
            return ws;
        }
    }
}

// @spec DESK-WIN-003, DESK-WIN-005
#[tokio::test(flavor = "multi_thread")]
async fn closing_the_window_with_a_lan_page_cancels_the_close_and_asks_and_declining_keeps_everything_running()
 {
    for decline in [
        DialogAnswer::Decline,
        DialogAnswer::Escape,
        DialogAnswer::Closed,
    ] {
        let mut rig = Rig::new(false);
        rig.start(&[]);
        rig.shown().await;
        let page = lan_page(rig.lan_port).await;
        let events = rig.window.events();
        // The answer comes back at once, before anyone answers the dialog.
        assert_eq!(events.on_close_requested(), CloseAnswer::Cancel);
        let Op::Dialog(d) = next_op(&mut rig.ops, |o| matches!(o, Op::Dialog(_))).await else {
            unreachable!()
        };
        assert_eq!(d.default, DIALOG_DEFAULT);
        assert_eq!(d.default, DialogAnswer::Decline);
        rig.window.answer_dialog(decline);
        // The window stays open and the server keeps running: a request is still answered and the page is still connected.
        assert_eq!(
            raw(rig.port, "GET", "/health", &[]).await.status,
            200,
            "{decline:?}"
        );
        assert!(
            rig.task.as_ref().is_some_and(|t| !t.is_finished()),
            "{decline:?}"
        );
        drop(page);
        // Confirming stops it.
        let page = lan_page(rig.lan_port).await;
        // The run loop reopens the question once it has handled the answer to the first dialog: ask again until it is shown.
        loop {
            assert_eq!(events.on_close_requested(), CloseAnswer::Cancel);
            let shown = tokio::time::timeout(
                Duration::from_millis(500),
                next_op(&mut rig.ops, |o| matches!(o, Op::Dialog(_))),
            )
            .await;
            if shown.is_ok() {
                break;
            }
        }
        rig.window.answer_dialog(DialogAnswer::Confirm);
        assert_eq!(rig.finish().await, 0, "{decline:?}");
        drop(page);
    }
}

// @spec DESK-WV-001, DESK-WV-004, DESK-WV-006
#[tokio::test(flavor = "multi_thread")]
async fn navigation_stays_on_the_servers_origin_and_other_addresses_go_to_the_owners_browser_or_are_dropped()
 {
    let opener = FakeOpener::with(&["wslview", "xdg-open"], false);
    let mut rig = Rig::with(false, |s| s.opener = opener.clone());
    rig.start(&[]);
    rig.shown().await;
    let events = rig.window.events();
    let own = format!("http://127.0.0.1:{}", rig.port);
    assert_eq!(
        events.on_navigation(&format!("{own}/settings")),
        NavigationAnswer::Allow
    );
    assert_eq!(
        events.on_navigation("https://example.com/docs"),
        NavigationAnswer::Deny
    );
    let spawned = opener.until_spawned(1).await;
    assert_eq!(
        spawned,
        vec![(
            "wslview".to_string(),
            "https://example.com/docs".to_string()
        )]
    );
    for dropped in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "ftp://example.com/",
        "not an address",
        "custom://x",
    ] {
        assert_eq!(
            events.on_navigation(dropped),
            NavigationAnswer::Deny,
            "{dropped}"
        );
    }
    // A new-window request is a navigation of the one window, or what a navigation to that address would be.
    assert_eq!(
        events.on_new_window(&format!("{own}/x")),
        NewWindowAnswer::NavigateHere(format!("{own}/x"))
    );
    assert_eq!(
        events.on_new_window("https://example.org/"),
        NewWindowAnswer::Deny
    );
    assert_eq!(
        events.on_new_window("javascript:void(0)"),
        NewWindowAnswer::Deny
    );
    let spawned = opener.until_spawned(2).await;
    assert_eq!(spawned.len(), 2, "{spawned:?}");
    assert_eq!(spawned[1].1, "https://example.org/");
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-WV-005
#[tokio::test(flavor = "multi_thread")]
async fn an_opener_that_does_not_exist_or_fails_writes_one_warning_to_the_log_only_and_the_window_stays()
 {
    for opener in [
        FakeOpener::with(&[], false),
        FakeOpener::with(&["xdg-open"], true),
    ] {
        let mut rig = Rig::with(false, |s| s.opener = opener.clone());
        rig.start(&[]);
        rig.shown().await;
        let events = rig.window.events();
        assert_eq!(
            events.on_navigation("https://example.com/secret?x=1"),
            NavigationAnswer::Deny
        );
        // The warning comes from the run loop, on its own time: wait for it.
        tokio::time::timeout(Duration::from_secs(30), async {
            while rig.log_lines().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("a warning");
        let log = rig.log_lines();
        assert_eq!(log.len(), 1, "{log:?}");
        assert!(log[0].contains("https://example.com"), "{}", log[0]);
        assert!(!log[0].contains("secret"), "{}", log[0]);
        assert_eq!(rig.stderr.text(), "");
        assert_eq!(rig.close_and_finish().await, 0);
    }
}

// @spec DESK-PROC-007
#[tokio::test(flavor = "multi_thread")]
async fn a_raise_that_is_not_refused_brings_the_window_to_the_front_and_answers_204() {
    let mut rig = Rig::new(false);
    rig.start(&[]);
    rig.shown().await;
    let nonce = std::fs::read_to_string(rig.nonce_file()).unwrap();
    // The window is known to the handler once the run loop has handled the open: a raise before that changes nothing (204 all the same).
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let r = raw_body(
                rig.port,
                "POST",
                "/app/raise",
                &[("x-cohost-raise", &nonce)],
                b"",
            )
            .await;
            assert_eq!(r.status, 204);
            if rig.window.ops().contains(&Op::Raise) {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the window was raised");
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-WIN-006, DESK-UNL-006
#[tokio::test(flavor = "multi_thread")]
async fn leaving_recovery_mode_has_the_open_window_load_a_fresh_redeemed_link_of_normal_mode() {
    let mut rig = Rig::new(true);
    rig.start(&[]);
    let first = rig.shown().await;
    assert!(
        first.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{first}"
    );
    fix_invalid(rig.port).await;
    let next = rig.loaded().await;
    assert!(
        next.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{next}"
    );
    assert_ne!(next, first);
    assert_eq!(raw(rig.lan_port, "GET", "/health", &[]).await.status, 200);
    // Redeemed, so the window stays: nothing was printed and it was not closed.
    assert_eq!(rig.stdout.text(), "");
    assert_eq!(rig.stderr.text(), "");
    assert!(!rig.window.ops().contains(&Op::Close));
    assert_eq!(
        rig.window
            .ops()
            .iter()
            .filter(|o| matches!(o, Op::Load(_)))
            .count(),
        1
    );
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-UNL-006, DESK-UNL-005
#[tokio::test(flavor = "multi_thread")]
async fn a_link_a_later_load_does_not_redeem_closes_the_window_and_takes_the_headless_path() {
    let mut rig = Rig::new(true);
    rig.start(&[]);
    rig.shown().await;
    rig.window.set(|b| b.redeem = false);
    fix_invalid(rig.port).await;
    let out = rig
        .stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    assert_eq!(out.matches("Unlock this browser: ").count(), 1);
    let loaded = rig.loaded().await;
    let nonce = loaded.rsplit("n=").next().unwrap().to_string();
    assert!(!out.contains(&nonce));
    // The close runs on the blocking pool and may land after the line is printed: wait (bounded) for it.
    next_op(&mut rig.ops, |o| *o == Op::Close).await;
    assert_eq!(rig.window.ops().last(), Some(&Op::Close));
    assert_eq!(rig.stderr.text().lines().count(), 1);
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-UNL-007, DESK-HEAD-006
#[tokio::test(flavor = "multi_thread")]
async fn a_load_still_in_flight_when_the_window_ends_leaves_one_close_one_line_and_no_call_after_the_close()
 {
    let mut rig = Rig::new(true);
    rig.start(&[]);
    rig.shown().await;
    rig.window.set(|b| {
        b.redeem = false;
        b.load_gate = true;
    });
    fix_invalid(rig.port).await;
    // The load of normal mode's link is in the window and held there.
    rig.loaded().await;
    rig.window.events().on_ended();
    let out = rig
        .stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    next_op(&mut rig.ops, |o| *o == Op::Close).await;
    // The held load returns unredeemed after the window was closed: its outcome is of no account.
    rig.window.release_load();
    assert_eq!(rig.stop_and_finish().await, 0);
    assert_eq!(out.matches("Unlock this browser: ").count(), 1);
    assert_eq!(
        rig.stdout.text().matches("Unlock this browser: ").count(),
        1
    );
    let ops = rig.window.ops();
    assert_eq!(
        ops.iter().filter(|o| **o == Op::Close).count(),
        1,
        "{ops:?}"
    );
    assert_eq!(ops.last(), Some(&Op::Close), "{ops:?}");
    assert_eq!(rig.stderr.text().lines().count(), 1);
}

// @spec DESK-HEAD-006
#[tokio::test(flavor = "multi_thread")]
async fn a_window_that_ends_inside_open_is_not_forgotten() {
    let mut rig = Rig::new(false);
    rig.window.set(|b| b.end_in_open = true);
    rig.start(&[]);
    rig.stdout
        .until(|t| t.contains("Unlock this browser: "))
        .await;
    assert_eq!(
        rig.stderr.text().lines().count(),
        1,
        "{}",
        rig.stderr.text()
    );
    // The close runs on the blocking pool and may land after the line is printed: wait (bounded) for it.
    next_op(&mut rig.ops, |o| *o == Op::Close).await;
    assert_eq!(rig.window.ops().last(), Some(&Op::Close));
    assert_eq!(raw(rig.port, "GET", "/health", &[]).await.status, 200);
    assert_eq!(rig.stop_and_finish().await, 0);
}

// @spec DESK-HEAD-001, DESK-PROC-010
#[tokio::test(flavor = "multi_thread")]
async fn a_signal_while_the_window_is_opening_ignores_the_outcome_prints_nothing_and_only_closes_the_window()
 {
    use cohost_dashboard::embed::Signal;
    let mut rig = Rig::new(false);
    rig.window.set(|b| {
        b.gate = true;
        b.redeem = false;
    });
    rig.start(&[]);
    rig.shown().await;
    rig.signal(Signal::Interrupt);
    let file = rig.nonce_file();
    tokio::time::timeout(Duration::from_secs(30), async {
        while file.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the stop began");
    // The attempt ends now, as a failure that would otherwise be a fallback to running without a window.
    rig.window.release();
    assert_eq!(rig.finish().await, 130);
    assert_eq!(rig.stdout.text(), "");
    assert_eq!(rig.stderr.text(), "");
    let ops = rig.window.ops();
    assert_eq!(ops.first(), Some(&Op::Made));
    assert!(
        ops.iter()
            .all(|o| matches!(o, Op::Made | Op::Open(_) | Op::Close)),
        "{ops:?}"
    );
}

// @spec DESK-WIN-003
#[tokio::test(flavor = "multi_thread")]
async fn a_close_request_with_a_lan_page_that_arrives_while_the_window_opens_is_asked_once_it_is_open()
 {
    let mut rig = Rig::new(false);
    rig.window.set(|b| b.gate = true);
    rig.start(&[]);
    rig.shown().await;
    let page = lan_page(rig.lan_port).await;
    assert_eq!(
        rig.window.events().on_close_requested(),
        CloseAnswer::Cancel
    );
    assert!(!rig.window.ops().iter().any(|o| matches!(o, Op::Dialog(_))));
    rig.window.release();
    next_op(&mut rig.ops, |o| matches!(o, Op::Dialog(_))).await;
    rig.window.answer_dialog(DialogAnswer::Confirm);
    assert_eq!(rig.finish().await, 0);
    drop(page);
}

// @spec DESK-PROC-011, DESK-WIN-005, DESK-LAY-005
#[tokio::test(flavor = "multi_thread")]
async fn a_close_dialog_that_never_returns_does_not_keep_the_run_from_ending_on_a_signal() {
    use cohost_dashboard::embed::Signal;
    let mut rig = Rig::new(false);
    rig.start(&[]);
    rig.shown().await;
    let page = lan_page(rig.lan_port).await;
    assert_eq!(
        rig.window.events().on_close_requested(),
        CloseAnswer::Cancel
    );
    next_op(&mut rig.ops, |o| matches!(o, Op::Dialog(_))).await;
    // The dialog is still open and nobody answers it.
    rig.signal(Signal::Terminate);
    assert_eq!(rig.finish().await, 143);
    assert!(rig.stderr.text().is_empty() && rig.stdout.text().is_empty());
    // Closing the window ended the dialog, which returned a decline (DESK-WIN-005), with nobody answering it.
    tokio::time::timeout(
        Duration::from_secs(5),
        next_op(&mut rig.ops, |o| {
            matches!(o, Op::DialogAnswered(DialogAnswer::Closed))
        }),
    )
    .await
    .expect("the close of the window ended the dialog");
    assert!(rig.stderr.text().is_empty() && rig.stdout.text().is_empty());
    drop(page);
}

// @spec DESK-WIN-001, DESK-UNL-001, DESK-UNL-006
#[tokio::test(flavor = "multi_thread")]
async fn an_attempt_planned_for_recovery_mode_that_ended_before_open_uses_the_link_of_the_mode_that_holds()
 {
    let mut rig = Rig::new(true);
    rig.window.set(|b| b.factory_gate = true);
    rig.start(&[]);
    next_op(&mut rig.ops, |o| matches!(o, Op::Made)).await;
    // Recovery mode ends while the window is being made.
    fix_invalid(rig.port).await;
    // Normal mode's LAN listener is bound once recovery mode ended.
    tokio::time::timeout(Duration::from_secs(30), async {
        while tokio::net::TcpStream::connect(("127.0.0.1", rig.lan_port))
            .await
            .is_err()
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("normal mode bound the LAN listener");
    rig.window.release_factory();
    let first = rig.shown().await;
    assert!(
        first.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{first}"
    );
    assert!(!rig.window.ops().contains(&Op::Close));
    assert_eq!(rig.stderr.text(), "");
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-WV-007
#[tokio::test(flavor = "multi_thread")]
async fn the_factory_is_handed_the_webview_directory_below_the_resolved_data_directory_on_every_attempt()
 {
    let mut rig = Rig::new(false);
    rig.start(&[]);
    rig.shown().await;
    let expected = std::fs::canonicalize(&rig.data)
        .unwrap()
        .join("app")
        .join("webview");
    let dirs = rig.window.webview_dirs();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    assert_eq!(
        std::fs::canonicalize(dirs[0].parent().unwrap().parent().unwrap())
            .unwrap()
            .join("app")
            .join("webview"),
        expected
    );
    assert!(dirs[0].ends_with("app/webview"), "{dirs:?}");
    assert!(
        dirs[0].starts_with(rig.dir.path())
            || dirs[0].starts_with(std::fs::canonicalize(rig.dir.path()).unwrap()),
        "a test run's webview directory lies under its temporary directory: {dirs:?}"
    );
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-WIN-008, DESK-UNL-001, DESK-UNL-003, DESK-UNL-006
#[tokio::test(flavor = "multi_thread")]
async fn in_setup_mode_the_window_opens_on_an_app_link_of_the_setup_listener_and_loads_normal_mode_when_setup_is_finished()
 {
    let mut rig = Rig::new(false);
    drop_token(&rig.data);
    rig.start(&[]);
    let shown = rig.shown().await;
    assert!(
        shown.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "an app link of the setup listener, not a page of the app's own: {shown}"
    );
    assert_eq!(rig.window.ops(), vec![Op::Made, Op::Open(shown.clone())]);
    // The server answered the window's link with the owner cookie alone, which counts as the redemption: the window stays.
    let owner = rig.owner().await;
    let again = raw(
        rig.port,
        "GET",
        shown
            .strip_prefix(&format!("http://127.0.0.1:{}", rig.port))
            .unwrap(),
        &[],
    )
    .await;
    assert_eq!(again.status, 400, "the window consumed the link");
    let state = raw(rig.port, "GET", "/setup", &[("cookie", &owner)]).await;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&common::body_of(&state)).unwrap(),
        serde_json::json!({"active": true, "owner": true, "tokenSet": false}),
        "the window reaches the setup screen with its controls working"
    );
    // The `/app/` handler answers in setup mode as in the other modes.
    assert_eq!(raw(rig.port, "GET", "/app/identity", &[]).await.status, 200);
    assert_eq!(rig.stderr.text(), "", "no warning: the window is open");
    assert_eq!(rig.stdout.text(), "", "nothing is printed for a window");

    finish_setup(rig.port, &owner).await;
    let next = rig.loaded().await;
    assert!(
        next.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{next}"
    );
    assert_ne!(next, shown);
    assert_eq!(raw(rig.lan_port, "GET", "/health", &[]).await.status, 200);
    assert_eq!(rig.stdout.text(), "");
    assert_eq!(rig.stderr.text(), "");
    assert!(!rig.window.ops().contains(&Op::Close));
    for link in [&shown, &next] {
        let nonce = link.rsplit("n=").next().unwrap().to_string();
        assert!(
            !rig.everything().contains(&nonce),
            "the link is in no stream and no log"
        );
    }
    assert!(!rig.everything().contains(common::TOKEN));
    assert_eq!(rig.close_and_finish().await, 0);
}

// @spec DESK-WIN-008, DESK-PROC-004
#[tokio::test(flavor = "multi_thread")]
async fn a_setup_listener_that_cannot_bind_ends_the_app_with_status_1_and_no_window() {
    let mut rig = Rig::new(false);
    drop_token(&rig.data);
    let _held = common::occupy(rig.port);
    rig.start(&[]);
    assert_eq!(rig.finish().await, 1);
    assert!(!rig.window.ops().iter().any(|o| matches!(o, Op::Open(_))));
    assert_eq!(rig.stdout.text(), "", "no unlock line");
}
