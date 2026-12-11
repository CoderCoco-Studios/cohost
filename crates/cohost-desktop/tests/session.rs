//! The window's session as a state machine (DESK-WIN-001, -004, -006; DESK-UNL-001, -003; DESK-HEAD-001, -005, -006, -008, -009, -010): what each
//! mode and each fortune of the window asks of the app, with no server and no window.
use cohost_dashboard::recovery::Cause;
use cohost_desktop::session::{Action, Input, Phase, Session};

const NORMAL: &str = "http://127.0.0.1:4100/";
const RECOVERY: &str = "http://127.0.0.1:3001/";

fn origin(a: &str) -> Action {
    Action::Origin { address: a.into() }
}

fn open(a: &str, with_link: bool) -> Action {
    Action::OpenWindow {
        address: a.into(),
        with_link,
    }
}

fn load(a: &str, with_link: bool, generation: u64) -> Action {
    Action::Load {
        address: a.into(),
        with_link,
        generation,
    }
}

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
    assert_eq!(
        s.step(running(NORMAL)),
        vec![origin(NORMAL), open(NORMAL, true)]
    );
    assert_eq!(s.phase(), Phase::Opening);
    assert_eq!(s.step(Input::Opened), vec![]);
    assert_eq!(s.phase(), Phase::Windowed);
}

// @spec DESK-WIN-001, DESK-UNL-001, DESK-UNL-003
#[test]
fn recovery_mode_ready_tries_the_window_and_makes_a_link_only_where_a_session_can_be_made() {
    for (cause, link) in [
        (Cause::Invalid, true),
        (Cause::Damaged, false),
        (Cause::Newer, false),
        (Cause::MissingKey, false),
    ] {
        let mut s = Session::new();
        assert_eq!(
            s.step(entered(cause, RECOVERY)),
            vec![origin(RECOVERY), open(RECOVERY, link)],
            "{cause:?}"
        );
    }
}

// @spec DESK-WIN-006, DESK-UNL-006
#[test]
fn entering_recovery_mode_or_a_change_of_its_cause_reloads_an_open_window_from_the_servers_address()
{
    let mut s = windowed();
    assert_eq!(
        s.step(entered(Cause::Invalid, RECOVERY)),
        vec![origin(RECOVERY), load(RECOVERY, true, 1)]
    );
    assert_eq!(
        s.step(entered(Cause::Damaged, RECOVERY)),
        vec![origin(RECOVERY), load(RECOVERY, false, 2)]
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
            vec![origin(NORMAL), load(NORMAL, true, 1)],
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
    assert_eq!(s.step(Input::Opened), vec![load(NORMAL, true, 1)]);
}

// @spec DESK-HEAD-001, DESK-HEAD-005, DESK-HEAD-008
#[test]
fn a_window_that_cannot_open_warns_once_and_writes_the_unlock_line_in_normal_mode_and_for_invalid_settings()
 {
    let mut s = Session::new();
    s.step(running(NORMAL));
    assert_eq!(
        s.step(fail("no display")),
        vec![warn("no display"), Action::PrintUnlockLine]
    );
    assert_eq!(s.phase(), Phase::Headless);
    // One warning: a second failure changes nothing.
    assert_eq!(s.step(fail("again")), vec![]);

    let mut s = Session::new();
    s.step(entered(Cause::Invalid, RECOVERY));
    assert_eq!(
        s.step(fail("no display")),
        vec![warn("no display"), Action::PrintUnlockLine]
    );
}

// @spec DESK-HEAD-001, DESK-HEAD-010
#[test]
fn a_window_that_cannot_open_in_a_recovery_mode_that_allows_no_session_warns_and_writes_no_unlock_line()
 {
    for cause in [Cause::Damaged, Cause::Newer, Cause::MissingKey] {
        let mut s = Session::new();
        s.step(entered(cause, RECOVERY));
        assert_eq!(
            s.step(fail("no display")),
            vec![warn("no display")],
            "{cause:?}"
        );
    }
}

// @spec DESK-HEAD-010
#[test]
fn the_mode_that_holds_when_the_attempt_fails_decides_the_line() {
    let mut s = Session::new();
    s.step(entered(Cause::Invalid, RECOVERY));
    s.step(entered(Cause::Damaged, RECOVERY));
    assert_eq!(s.step(fail("x")), vec![warn("x")]);
}

// @spec DESK-HEAD-006
#[test]
fn a_window_that_ends_without_being_closed_is_a_window_that_cannot_be_opened() {
    let mut s = windowed();
    let actions = s.step(Input::WindowEnded);
    assert_eq!(actions.len(), 2, "{actions:?}");
    assert!(matches!(&actions[0], Action::WarnHeadless { .. }));
    assert_eq!(actions[1], Action::PrintUnlockLine);
    assert_eq!(s.phase(), Phase::Headless);
    assert_eq!(s.step(Input::WindowEnded), vec![]);
}

// @spec DESK-HEAD-009
#[test]
fn without_a_window_each_normal_mode_start_and_each_entry_with_invalid_settings_writes_a_fresh_unlock_line()
 {
    let mut s = Session::new();
    s.step(entered(Cause::Damaged, RECOVERY));
    s.step(fail("no display"));
    // A change of the cause to invalid settings: a line.
    assert_eq!(
        s.step(entered(Cause::Invalid, RECOVERY)),
        vec![origin(RECOVERY), Action::PrintUnlockLine]
    );
    // A change to a cause that allows no session: none.
    assert_eq!(
        s.step(entered(Cause::Newer, RECOVERY)),
        vec![origin(RECOVERY)]
    );
    // Normal mode starts after recovery mode: a line, whichever report comes first.
    assert_eq!(s.step(Input::Left), vec![]);
    assert_eq!(
        s.step(running(NORMAL)),
        vec![origin(NORMAL), Action::PrintUnlockLine]
    );
}

// @spec DESK-WIN-004
#[test]
fn the_window_in_recovery_mode_is_asked_for_the_servers_page_and_nothing_of_the_apps_own() {
    let mut s = Session::new();
    // The only page the session ever asks the window for is an address of the server: the opening and each reload carry it.
    assert_eq!(
        s.step(entered(Cause::Invalid, RECOVERY)),
        vec![origin(RECOVERY), open(RECOVERY, true)]
    );
    s.step(Input::Opened);
    assert_eq!(
        s.step(entered(Cause::Damaged, RECOVERY)),
        vec![origin(RECOVERY), load(RECOVERY, false, 1)]
    );
}

// @spec DESK-UNL-006
#[test]
fn a_fresh_link_is_loaded_only_in_the_modes_that_can_make_a_session() {
    let mut s = windowed();
    for (n, (cause, link)) in [
        (Cause::Invalid, true),
        (Cause::Newer, false),
        (Cause::MissingKey, false),
        (Cause::Damaged, false),
        (Cause::Invalid, true),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            s.step(entered(cause, RECOVERY)),
            vec![origin(RECOVERY), load(RECOVERY, link, n as u64 + 1)],
            "{cause:?}"
        );
    }
}

// @spec DESK-UNL-005, DESK-UNL-007
#[test]
fn a_load_whose_link_is_not_redeemed_is_a_window_that_cannot_be_opened() {
    let mut s = windowed();
    s.step(entered(Cause::Invalid, RECOVERY));
    assert_eq!(
        s.step(load_failed(1, true)),
        vec![warn("the load failed"), Action::PrintUnlockLine]
    );
    assert_eq!(s.phase(), Phase::Headless);
}

// @spec DESK-WIN-007
#[test]
fn a_load_of_a_page_address_or_one_whose_link_was_redeemed_that_fails_is_one_warning_and_the_window_stays()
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
        vec![origin(RECOVERY), load(RECOVERY, true, 1)]
    );
    s.step(Input::Left);
    assert_eq!(
        s.step(running(NORMAL)),
        vec![origin(NORMAL), load(NORMAL, true, 2)]
    );
    // The recovery mode's load fails after the normal mode's was issued: the window stays open and unlocked.
    assert_eq!(s.step(load_failed(1, true)), vec![]);
    assert_eq!(s.phase(), Phase::Windowed);
    assert_eq!(s.step(load_failed(1, false)), vec![]);
    // The latest one still counts.
    assert_eq!(
        s.step(load_failed(2, true)),
        vec![warn("the load failed"), Action::PrintUnlockLine]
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
        vec![warn("the load failed"), Action::PrintUnlockLine]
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
    assert_eq!(actions[1], Action::PrintUnlockLine);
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
    assert_eq!(s.step(Input::Opened), vec![load(NORMAL, true, 1)]);
}

// @spec DSRV-LOC-007, DSRV-LOC-011
#[test]
fn this_test_process_is_not_armed() {
    assert!(!cohost_dashboard::locations::armed());
}
