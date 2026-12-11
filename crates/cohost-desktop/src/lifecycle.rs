//! Starting, closing and stopping: the decisions of DESK-PROC-003 to DESK-PROC-011 and DESK-WIN-002, DESK-WIN-003, DESK-WIN-005.

use serde_json::Value;

/// The most a second launch waits for the port's answer to the identity request.
pub const PROBE_TIMEOUT_MS: u64 = 2000;
/// The most the app waits for the server to stop before it gives up and exits 1.
pub const STOP_TIMEOUT_SECS: u64 = 10;
/// The exit status of a second launch once the first app has answered its raise request with 204.
pub const RAISE_STATUS: i32 = 0;
/// What the app does when it stops, in order; it starts, stops or restarts no Compose service (DESK-PROC-005).
pub const STOP_STEPS: [&str; 1] = ["stop the server"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    App,
    NotApp,
}

/// Whether the port answered as a running instance of the app: status 200 with the body `{"app":"cohost-desktop"}` (as JSON, whitespace
/// and key spacing free) within two seconds. A refused connection, a late answer or any other body is not the app.
// @spec DESK-PROC-006
pub fn classify_probe(status: Option<u16>, body: &str, elapsed_ms: u64) -> Probe {
    if status != Some(200) || elapsed_ms > PROBE_TIMEOUT_MS {
        return Probe::NotApp;
    }
    match serde_json::from_str::<Value>(body.trim()) {
        Ok(v) if v == serde_json::json!({"app": "cohost-desktop"}) => Probe::App,
        _ => Probe::NotApp,
    }
}

/// A listener that did not bind: its port and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindFailure {
    pub port: u16,
    pub cause: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StartPlan {
    /// A running app answered: ask it to raise its window and start no server; the exit is 0 once it has answered 204.
    Raise,
    /// Run the server, and open the window.
    Serve,
    /// Open no window, write the lines to standard error and exit with the status; never run headless.
    Fail { lines: Vec<String>, status: i32 },
}

/// The probe comes before any bind: a running app is raised whatever a bind would have said, and a bind failure counts only when no
/// app answered, naming every listener that did not bind.
// @spec DESK-PROC-003, DESK-PROC-004
pub fn plan_start(probe: Probe, bind: Result<(), Vec<BindFailure>>) -> StartPlan {
    if probe == Probe::App {
        return StartPlan::Raise;
    }
    match bind {
        Ok(()) => StartPlan::Serve,
        Err(failures) => StartPlan::Fail {
            lines: failures
                .iter()
                .map(|f| format!("port {}: {}", f.port, f.cause))
                .collect(),
            status: 1,
        },
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CloseAction {
    Stop,
    AskFirst,
}

/// The user closed the window: stop at once when no LAN page is connected, else ask first.
// @spec DESK-WIN-002, DESK-WIN-003
pub fn on_close(lan_pages: usize) -> CloseAction {
    if lan_pages == 0 {
        CloseAction::Stop
    } else {
        CloseAction::AskFirst
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogAnswer {
    Confirm,
    Decline,
    Escape,
    Closed,
}

impl DialogAnswer {
    /// The answer of a toolkit dialog that reports only whether the confirming button was pressed: any other way of ending it (the decline
    /// button, Escape, closing it) is a decline (DESK-WIN-005).
    // @spec DESK-WIN-003, DESK-WIN-005
    pub fn of_confirmed(confirmed: bool) -> Self {
        if confirmed {
            DialogAnswer::Confirm
        } else {
            DialogAnswer::Decline
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum DialogOutcome {
    Stop,
    /// The close is cancelled: the window stays open and the server keeps running.
    KeepOpen,
}

/// The dialog's default button is the decline.
// @spec DESK-WIN-005
pub const DIALOG_DEFAULT: DialogAnswer = DialogAnswer::Decline;

/// Only confirming stops; declining, Escape and closing the dialog keep the window.
// @spec DESK-WIN-003, DESK-WIN-005
pub fn on_dialog(answer: DialogAnswer) -> DialogOutcome {
    if answer == DialogAnswer::Confirm {
        DialogOutcome::Stop
    } else {
        DialogOutcome::KeepOpen
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    WindowClosed,
    /// `SIGINT` (2) or `SIGTERM` (15), with or without a window.
    Signal(i32),
}

/// The exit status: 0 after a window close, 128 plus the signal number after a signal (130, 143), whatever the window, and 1 when the
/// server did not stop cleanly within the limit.
// @spec DESK-PROC-010, DESK-PROC-011, DESK-WIN-002
pub fn exit_status(stop: Stop, server_stopped_cleanly: bool) -> i32 {
    if !server_stopped_cleanly {
        return 1;
    }
    match stop {
        Stop::WindowClosed => 0,
        Stop::Signal(n) => 128 + n,
    }
}
