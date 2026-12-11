//! Starting, closing and stopping (DESK-PROC-003 to DESK-PROC-011, DESK-WIN-002, DESK-WIN-003, DESK-WIN-005).
use cohost_desktop::lifecycle::*;

// @spec DESK-PROC-006
#[test]
fn only_the_exact_identity_answer_within_two_seconds_counts_as_the_app() {
    let ok = r#"{"app":"cohost-desktop"}"#;
    assert_eq!(classify_probe(Some(200), ok, 10), Probe::App);
    assert_eq!(
        classify_probe(Some(200), " {\"app\": \"cohost-desktop\"}\n", 1999),
        Probe::App,
        "whitespace and spacing are not part of the answer"
    );
    assert_eq!(classify_probe(Some(200), ok, 2000), Probe::App);
    assert_eq!(
        classify_probe(Some(200), ok, 2001),
        Probe::NotApp,
        "too slow"
    );
    assert_eq!(classify_probe(None, "", 5), Probe::NotApp, "no answer");
    for (status, body) in [
        (404, ok),
        (200, r#"{"app":"other"}"#),
        (200, r#"{"app":"cohost-desktop","x":1}"#),
        (200, "<html>"),
        (200, ""),
        (500, ok),
        (301, ok),
    ] {
        assert_eq!(
            classify_probe(Some(status), body, 5),
            Probe::NotApp,
            "{status} {body}"
        );
    }
}

// @spec DESK-PROC-003, DESK-PROC-004
#[test]
fn a_running_app_is_raised_and_a_bind_failure_only_matters_when_none_answered() {
    assert_eq!(plan_start(Probe::App, Ok(())), StartPlan::Raise);
    assert_eq!(
        plan_start(Probe::App, Err(vec![])),
        StartPlan::Raise,
        "the probe comes first: nothing is bound when an app answers"
    );
    assert_eq!(plan_start(Probe::NotApp, Ok(())), StartPlan::Serve);
}

// @spec DESK-PROC-004
#[test]
fn a_bind_failure_reports_every_listener_that_failed_and_exits_one() {
    let failures = vec![
        BindFailure {
            port: 4100,
            cause: "address in use".into(),
        },
        BindFailure {
            port: 3001,
            cause: "permission denied".into(),
        },
    ];
    let StartPlan::Fail { lines, status } = plan_start(Probe::NotApp, Err(failures)) else {
        panic!("expected a failure")
    };
    assert_eq!(status, 1);
    assert_eq!(
        lines,
        ["port 4100: address in use", "port 3001: permission denied"]
    );
}

// @spec DESK-PROC-003
#[test]
fn raising_an_app_exits_zero() {
    assert_eq!(RAISE_STATUS, 0);
}

// @spec DESK-WIN-002, DESK-WIN-003
#[test]
fn closing_the_window_asks_only_when_a_lan_page_is_connected() {
    assert_eq!(on_close(0), CloseAction::Stop);
    assert_eq!(on_close(1), CloseAction::AskFirst);
    assert_eq!(on_close(12), CloseAction::AskFirst);
}

// @spec DESK-WIN-003, DESK-WIN-005
#[test]
fn only_confirming_the_dialog_stops_and_the_default_escape_and_close_box_decline() {
    assert_eq!(on_dialog(DialogAnswer::Confirm), DialogOutcome::Stop);
    for a in [
        DialogAnswer::Decline,
        DialogAnswer::Escape,
        DialogAnswer::Closed,
    ] {
        assert_eq!(on_dialog(a), DialogOutcome::KeepOpen, "{a:?}");
    }
    assert_eq!(DIALOG_DEFAULT, DialogAnswer::Decline);
}

// @spec DESK-PROC-010, DESK-PROC-011, DESK-WIN-002
#[test]
fn the_exit_status_follows_how_the_app_stopped() {
    assert_eq!(exit_status(Stop::WindowClosed, true), 0);
    assert_eq!(exit_status(Stop::Signal(2), true), 130);
    assert_eq!(exit_status(Stop::Signal(15), true), 143);
    for stop in [Stop::WindowClosed, Stop::Signal(2), Stop::Signal(15)] {
        assert_eq!(
            exit_status(stop, false),
            1,
            "{stop:?}: the server did not stop cleanly"
        );
    }
    assert_eq!(STOP_TIMEOUT_SECS, 10);
}

// @spec DESK-PROC-005
#[test]
fn the_apps_stop_runs_no_compose_command() {
    assert!(
        STOP_STEPS.iter().all(|s| !s.contains("compose")),
        "{STOP_STEPS:?}"
    );
    assert_eq!(STOP_STEPS, ["stop the server"]);
}

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}

// @spec DESK-WIN-003, DESK-WIN-005
#[test]
fn a_toolkit_dialog_that_reports_only_confirmation_answers_decline_for_every_other_ending() {
    use cohost_desktop::lifecycle::{DialogAnswer, DialogOutcome, on_dialog};
    assert_eq!(DialogAnswer::of_confirmed(true), DialogAnswer::Confirm);
    assert_eq!(DialogAnswer::of_confirmed(false), DialogAnswer::Decline);
    assert_eq!(
        on_dialog(DialogAnswer::of_confirmed(true)),
        DialogOutcome::Stop
    );
    assert_eq!(
        on_dialog(DialogAnswer::of_confirmed(false)),
        DialogOutcome::KeepOpen
    );
}
