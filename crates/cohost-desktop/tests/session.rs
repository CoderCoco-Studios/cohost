//! The window's session as a state machine (DESK-WIN-001, -004, -006; DESK-UNL-001, -003, -006, -008; DESK-HEAD-001, -005, -006, -008, -009, -010): what each
//! mode and each fortune of the window asks of the app, with no server and no window.
use cohost_dashboard::recovery::Cause;
use cohost_desktop::session::{Action, Input, Mode, Phase, Screen, Session};

const NORMAL: &str = "http://127.0.0.1:4100/";
const RECOVERY: &str = "http://127.0.0.1:3001/";

fn origin(a: &str) -> Action {
    Action::Origin { address: a.into() }
}

fn open(a: &str) -> Action {
    Action::OpenWindow { address: a.into() }
}

fn load(a: &str, generation: u64) -> Action {
    Action::Load {
        address: a.into(),
        generation,
    }
}

/// The unlock line of a mode whose link gives a browser on another machine a session.
const LINE: Action = Action::PrintUnlockLine { only_here: None };
/// The unlock line of a recovery cause that can make no session, with the line under it.
const LINE_HERE: Action = Action::PrintUnlockLine {
    only_here: Some(Screen::Recovery),
};

/// The failure of the load of `generation`: the server did not redeem its link, or the load failed in some other way.
fn load_failed(generation: u64, unredeemed: bool) -> Input {
    Input::LoadFailed {
        generation,
        cause: "the load failed".into(),
        unredeemed,
    }
}

fn warn(c: &str) -> Action {
    Action::WarnHeadless { cause: c.into() }
}

fn entered(cause: Cause, a: &str) -> Input {
    Input::Entered {
        cause,
        address: a.into(),
    }
}

fn running(a: &str) -> Input {
    Input::Running { address: a.into() }
}

fn fail(c: &str) -> Input {
    Input::CouldNotOpen { cause: c.into() }
}

/// A session whose window opened in normal mode.
fn windowed() -> Session {
    let mut s = Session::new();
    s.step(running(NORMAL));
    s.step(Input::Opened);
    assert_eq!(s.phase(), Phase::Windowed);
    s
}

// @spec DESK-WIN-001, DESK-UNL-001
#[test]
fn normal_mode_ready_tries_the_window_once_on_its_address_with_a_link_to_consume() {
    let mut s = Session::new();
    assert_eq!(s.step(running(NORMAL)), vec![origin(NORMAL), open(NORMAL)]);
    assert_eq!(s.phase(), Phase::Opening);
    assert_eq!(s.step(Input::Opened), vec![]);
    assert_eq!(s.phase(), Phase::Windowed);
}

// @spec DESK-WIN-001, DESK-UNL-001, DESK-UNL-003
#[test]
fn recovery_mode_ready_tries_the_window_on_an_app_link_whatever_the_cause() {
    for cause in [
        Cause::Invalid,
        Cause::Damaged,
        Cause::Newer,
        Cause::MissingKey,
    ] {
        let mut s = Session::new();
        assert_eq!(
            s.step(entered(cause, RECOVERY)),
            vec![origin(RECOVERY), open(RECOVERY)],
            "{cause:?}"
        );
        assert_eq!(s.phase(), Phase::Opening);
    }
}

// @spec DESK-WIN-006, DESK-UNL-006
#[test]
fn entering_recovery_mode_or_a_change_of_its_cause_reloads_an_open_window_from_the_servers_address()
{
    let mut s = windowed();
    assert_eq!(
        s.step(entered(Cause::Invalid, RECOVERY)),
        vec![origin(RECOVERY), load(RECOVERY, 1)]
    );
    assert_eq!(
        s.step(entered(Cause::Damaged, RECOVERY)),
        vec![origin(RECOVERY), load(RECOVERY, 2)]
    );
}

// @spec DESK-WIN-006, DESK-UNL-006
#[test]
fn leaving_recovery_mode_reloads_an_open_window_once_whichever_of_the_two_reports_comes_first() {
    for left_first in [true, false] {
        let mut s = Session::new();
        s.step(entered(Cause::Invalid, RECOVERY));
        s.step(Input::Opened);
        let (first, second) = if left_first {
            (Input::Left, running(NORMAL))
        } else {
            (running(NORMAL), Input::Left)
        };
        let mut actions = s.step(first);
        actions.extend(s.step(second));
        assert_eq!(
            actions,
            vec![origin(NORMAL), load(NORMAL, 1)],
            "left first: {left_first}"
        );
        // A later report of the same kind is a new leave only after another entry.
        assert_eq!(s.step(Input::Left), vec![]);
    }
}

// @spec DESK-WIN-006
#[test]
fn a_mode_change_while_the_window_is_still_opening_reloads_the_page_when_it_has_opened() {
    let mut s = Session::new();
    s.step(entered(Cause::Invalid, RECOVERY));
    assert_eq!(s.step(Input::Left), vec![]);
    assert_eq!(s.step(running(NORMAL)), vec![origin(NORMAL)]);
    assert_eq!(s.step(Input::Opened), vec![load(NORMAL, 1)]);
}

// @spec DESK-HEAD-001, DESK-HEAD-005, DESK-HEAD-008
#[test]
fn a_window_that_cannot_open_warns_once_and_writes_the_unlock_line_in_normal_mode_and_for_invalid_settings()
 {
    let mut s = Session::new();
    s.step(running(NORMAL));
    assert_eq!(s.step(fail("no display")), vec![warn("no display"), LINE]);
    assert_eq!(s.phase(), Phase::Headless);
    // One warning: a second failure changes nothing.
    assert_eq!(s.step(fail("again")), vec![]);

    let mut s = Session::new();
    s.step(entered(Cause::Invalid, RECOVERY));
    assert_eq!(s.step(fail("no display")), vec![warn("no display"), LINE]);
}

// @spec DESK-HEAD-001, DESK-HEAD-008, DESK-HEAD-010
#[test]
fn a_window_that_cannot_open_in_a_recovery_mode_that_allows_no_session_warns_and_writes_the_line_with_the_note_under_it()
 {
    for cause in [Cause::Damaged, Cause::Newer, Cause::MissingKey] {
        let mut s = Session::new();
        s.step(entered(cause, RECOVERY));
        assert_eq!(
            s.step(fail("no display")),
            vec![warn("no display"), LINE_HERE],
            "{cause:?}"
        );
        assert_eq!(s.phase(), Phase::Headless);
    }
}

// @spec DESK-HEAD-010
#[test]
fn the_mode_that_holds_when_the_attempt_fails_decides_the_line() {
    let mut s = Session::new();
    s.step(entered(Cause::Invalid, RECOVERY));
    s.step(entered(Cause::Damaged, RECOVERY));
    assert_eq!(s.step(fail("x")), vec![warn("x"), LINE_HERE]);
    let mut s = Session::new();
    s.step(entered(Cause::Damaged, RECOVERY));
    s.step(entered(Cause::Invalid, RECOVERY));
    assert_eq!(s.step(fail("x")), vec![warn("x"), LINE]);
}

// @spec DESK-HEAD-010
#[test]
fn the_line_under_the_unlock_line_says_the_link_works_only_on_this_machine_and_what_it_opens() {
    assert_eq!(Mode::Normal.only_here(), None);
    assert_eq!(Mode::Recovery(Cause::Invalid).only_here(), None);
    for cause in [Cause::Damaged, Cause::Newer, Cause::MissingKey] {
        assert_eq!(
            Mode::Recovery(cause).only_here(),
            Some(Screen::Recovery),
            "{cause:?}"
        );
    }
    let line = Screen::Recovery.line();
    assert_eq!(
        line,
        "This link works only in a browser on this machine: it opens the recovery screen."
    );
    assert!(!line.contains('\n'), "one line");
}

// @spec DESK-HEAD-006
#[test]
fn a_window_that_ends_without_being_closed_is_a_window_that_cannot_be_opened() {
    let mut s = windowed();
    let actions = s.step(Input::WindowEnded);
    assert_eq!(actions.len(), 2, "{actions:?}");
    assert!(matches!(&actions[0], Action::WarnHeadless { .. }));
    assert_eq!(actions[1], LINE);
    assert_eq!(s.phase(), Phase::Headless);
    assert_eq!(s.step(Input::WindowEnded), vec![]);
}

// @spec DESK-HEAD-009, DESK-HEAD-010
#[test]
fn without_a_window_each_mode_the_server_reports_writes_a_fresh_unlock_line() {
    let mut s = Session::new();
    s.step(entered(Cause::Damaged, RECOVERY));
    s.step(fail("no display"));
    // A change of the cause to invalid settings: a line, and no note, since the link gives another machine a session.
    assert_eq!(
        s.step(entered(Cause::Invalid, RECOVERY)),
        vec![origin(RECOVERY), LINE]
    );
    // A change to a cause that allows no session: a line with the note under it.
    for cause in [Cause::Newer, Cause::MissingKey, Cause::Damaged] {
        assert_eq!(
            s.step(entered(cause, RECOVERY)),
            vec![origin(RECOVERY), LINE_HERE],
            "{cause:?}"
        );
    }
    // Normal mode starts after recovery mode: a line, once both reports are in.
    assert_eq!(s.step(Input::Left), vec![]);
    assert_eq!(s.step(running(NORMAL)), vec![origin(NORMAL), LINE]);
}

// @spec DESK-HEAD-009
#[test]
fn no_unlock_line_is_written_before_the_window_was_tried_or_while_it_is_open() {
    // Running without a window begins only after an attempt to open it failed or the webview ended: no report writes a line before.
    let mut s = Session::new();
    for input in [
        entered(Cause::Damaged, RECOVERY),
        entered(Cause::Invalid, RECOVERY),
        Input::Left,
        running(NORMAL),
        Input::Opened,
        entered(Cause::Newer, RECOVERY),
        Input::Left,
        running(NORMAL),
    ] {
        let actions = s.step(input.clone());
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, Action::PrintUnlockLine { .. })),
            "{input:?}: {actions:?}"
        );
    }
    assert_eq!(s.phase(), Phase::Windowed);
}

// @spec DESK-WIN-004
#[test]
fn the_window_in_recovery_mode_is_asked_for_the_servers_page_and_nothing_of_the_apps_own() {
    let mut s = Session::new();
    // The only page the session ever asks the window for is an address of the server: the opening and each reload carry it.
    assert_eq!(
        s.step(entered(Cause::Invalid, RECOVERY)),
        vec![origin(RECOVERY), open(RECOVERY)]
    );
    s.step(Input::Opened);
    assert_eq!(
        s.step(entered(Cause::Damaged, RECOVERY)),
        vec![origin(RECOVERY), load(RECOVERY, 1)]
    );
}

// @spec DESK-UNL-006, DESK-UNL-008
#[test]
fn a_fresh_app_link_is_loaded_on_each_mode_the_server_reports_whatever_the_cause() {
    let mut s = windowed();
    for (n, cause) in [
        Cause::Invalid,
        Cause::Newer,
        Cause::MissingKey,
        Cause::Damaged,
        Cause::Invalid,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            s.step(entered(cause, RECOVERY)),
            vec![origin(RECOVERY), load(RECOVERY, n as u64 + 1)],
            "{cause:?}"
        );
    }
    // Normal mode started: a fresh link of it.
    s.step(Input::Left);
    assert_eq!(
        s.step(running(NORMAL)),
        vec![origin(NORMAL), load(NORMAL, 6)]
    );
}

// @spec DESK-UNL-005, DESK-UNL-007
#[test]
fn a_load_whose_link_is_not_redeemed_is_a_window_that_cannot_be_opened() {
    let mut s = windowed();
    s.step(entered(Cause::Invalid, RECOVERY));
    assert_eq!(
        s.step(load_failed(1, true)),
        vec![warn("the load failed"), LINE]
    );
    assert_eq!(s.phase(), Phase::Headless);
}

// @spec DESK-WIN-007
#[test]
fn a_load_whose_link_was_redeemed_or_that_carried_none_that_fails_is_one_warning_and_the_window_stays()
 {
    let mut s = windowed();
    s.step(entered(Cause::Damaged, RECOVERY));
    assert_eq!(
        s.step(load_failed(1, false)),
        vec![Action::WarnLoad {
            cause: "the load failed".into()
        }]
    );
    assert_eq!(s.phase(), Phase::Windowed);
    s.step(entered(Cause::Invalid, RECOVERY));
    assert_eq!(
        s.step(load_failed(2, false)),
        vec![Action::WarnLoad {
            cause: "the load failed".into()
        }]
    );
    assert_eq!(s.phase(), Phase::Windowed);
}

// @spec DESK-WIN-006
#[test]
fn the_outcome_of_a_load_that_is_no_longer_the_latest_is_ignored() {
    let mut s = windowed();
    assert_eq!(
        s.step(entered(Cause::Invalid, RECOVERY)),
        vec![origin(RECOVERY), load(RECOVERY, 1)]
    );
    s.step(Input::Left);
    assert_eq!(
        s.step(running(NORMAL)),
        vec![origin(NORMAL), load(NORMAL, 2)]
    );
    // The recovery mode's load fails after the normal mode's was issued: the window stays open and unlocked.
    assert_eq!(s.step(load_failed(1, true)), vec![]);
    assert_eq!(s.phase(), Phase::Windowed);
    assert_eq!(s.step(load_failed(1, false)), vec![]);
    // The latest one still counts.
    assert_eq!(
        s.step(load_failed(2, true)),
        vec![warn("the load failed"), LINE]
    );
}

// @spec DESK-WIN-006
#[test]
fn modes_that_flap_end_with_the_window_on_the_last_mode_whatever_order_the_loads_resolve_in() {
    let mut s = windowed();
    let mut issued = Vec::new();
    for _ in 0..2 {
        for input in [
            entered(Cause::Invalid, RECOVERY),
            Input::Left,
            running(NORMAL),
        ] {
            for a in s.step(input) {
                if let Action::Load { generation, .. } = a {
                    issued.push(generation);
                }
            }
        }
    }
    assert_eq!(issued, vec![1, 2, 3, 4]);
    for g in [3, 1, 2] {
        assert_eq!(s.step(load_failed(g, true)), vec![], "load {g}");
        assert_eq!(s.phase(), Phase::Windowed);
    }
    assert_eq!(
        s.step(load_failed(4, true)),
        vec![warn("the load failed"), LINE]
    );
}

// @spec DESK-HEAD-006
#[test]
fn an_end_that_arrives_before_the_attempt_is_handled_is_acted_on_when_it_is() {
    let mut s = Session::new();
    s.step(running(NORMAL));
    assert_eq!(s.step(Input::WindowEnded), vec![]);
    let actions = s.step(Input::Opened);
    assert_eq!(actions.len(), 2, "{actions:?}");
    assert!(matches!(&actions[0], Action::WarnHeadless { .. }));
    assert_eq!(actions[1], LINE);
    assert_eq!(s.phase(), Phase::Headless);
}

// @spec DESK-UNL-006, DESK-WIN-006
#[test]
fn recovery_mode_that_ends_while_the_window_is_opening_gives_the_window_a_link_of_the_mode_that_holds()
 {
    let mut s = Session::new();
    s.step(entered(Cause::Invalid, RECOVERY));
    s.step(Input::Left);
    s.step(running(NORMAL));
    assert_eq!(s.step(Input::Opened), vec![load(NORMAL, 1)]);
}

const SETUP: &str = "http://127.0.0.1:3002/";

fn setup(a: &str) -> Input {
    Input::SetupEntered { address: a.into() }
}

// @spec DESK-WIN-008, DESK-UNL-001, DESK-UNL-003
#[test]
fn setup_mode_ready_tries_the_window_once_on_its_address_with_an_app_link() {
    let mut s = Session::new();
    assert_eq!(s.step(setup(SETUP)), vec![origin(SETUP), open(SETUP)]);
    assert_eq!(s.phase(), Phase::Opening);
    assert_eq!(s.step(Input::Opened), vec![]);
    assert_eq!(s.phase(), Phase::Windowed);
}

// @spec DESK-WIN-008, DESK-WIN-006, DESK-UNL-006
#[test]
fn the_mode_that_follows_setup_mode_reloads_an_open_window_on_a_fresh_link_of_that_mode() {
    // Setup is finished and normal mode starts: one load, whichever of the two reports comes first.
    for left_first in [true, false] {
        let mut s = Session::new();
        s.step(setup(SETUP));
        s.step(Input::Opened);
        let (first, second) = if left_first {
            (Input::Left, running(NORMAL))
        } else {
            (running(NORMAL), Input::Left)
        };
        let mut actions = s.step(first);
        actions.extend(s.step(second));
        assert_eq!(
            actions,
            vec![origin(NORMAL), load(NORMAL, 1)],
            "left first: {left_first}"
        );
    }
    // The store fails its check once setup is finished: recovery mode is entered in place of normal mode.
    let mut s = Session::new();
    s.step(setup(SETUP));
    s.step(Input::Opened);
    assert_eq!(
        s.step(entered(Cause::Invalid, RECOVERY)),
        vec![origin(RECOVERY), load(RECOVERY, 1)]
    );
    // Recovery mode made the store usable and it holds no token: setup mode is entered from recovery mode.
    assert_eq!(s.step(setup(SETUP)), vec![origin(SETUP), load(SETUP, 2)]);
    assert_eq!(s.step(Input::Left), vec![]);
    assert_eq!(
        s.step(running(NORMAL)),
        vec![origin(NORMAL), load(NORMAL, 3)]
    );
}

// @spec DESK-WIN-008, DESK-WIN-006
#[test]
fn setup_mode_entered_while_the_window_is_still_opening_is_loaded_when_it_has_opened() {
    let mut s = Session::new();
    s.step(entered(Cause::Invalid, RECOVERY));
    assert_eq!(s.step(setup(SETUP)), vec![origin(SETUP)]);
    assert_eq!(s.step(Input::Opened), vec![load(SETUP, 1)]);
}

// @spec DESK-HEAD-008, DESK-HEAD-009, DESK-HEAD-010
#[test]
fn without_a_window_setup_mode_writes_the_unlock_line_with_the_note_that_it_opens_the_setup_screen()
{
    const LINE_SETUP: Action = Action::PrintUnlockLine {
        only_here: Some(Screen::Setup),
    };
    // The window cannot open in setup mode.
    let mut s = Session::new();
    s.step(setup(SETUP));
    assert_eq!(
        s.step(fail("no display")),
        vec![warn("no display"), LINE_SETUP]
    );
    assert_eq!(s.phase(), Phase::Headless);
    // Normal mode after setup: a line with no note.
    assert_eq!(s.step(Input::Left), vec![]);
    assert_eq!(s.step(running(NORMAL)), vec![origin(NORMAL), LINE]);
    // Setup mode reported while the app already runs without a window: a fresh line with the note.
    let mut s = Session::new();
    s.step(entered(Cause::Invalid, RECOVERY));
    s.step(fail("no display"));
    assert_eq!(s.step(setup(SETUP)), vec![origin(SETUP), LINE_SETUP]);

    assert_eq!(Mode::Setup.only_here(), Some(Screen::Setup));
    let line = Screen::Setup.line();
    assert_eq!(
        line,
        "This link works only in a browser on this machine: it opens the setup screen."
    );
    assert!(!line.contains('\n'), "one line");
}

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}
