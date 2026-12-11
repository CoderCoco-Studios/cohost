//! The window trait and the opener (DESK-LAY-004, -005, -007, -008; DESK-HEAD-007; DESK-WV-001, -005), against fakes with no display.
mod common;
use cohost_desktop::lifecycle::{DIALOG_DEFAULT, DialogAnswer};
use cohost_desktop::opener::{open_in_browser, origin_of};
use cohost_desktop::shell::{
    CloseAnswer, CloseDialog, NO_WINDOW_LAYER, NavigationAnswer, NewWindowAnswer, Window,
    WindowEvents, no_window_layer,
};
use common::fake_window::{Op, fake_window};
use common::rig::FakeOpener;
use std::sync::{Arc, Mutex};

// @spec DESK-LAY-005, DESK-LAY-008, DESK-LAY-007
#[test]
fn the_trait_is_object_safe_has_the_five_operations_and_the_four_events_and_a_fake_implements_it() {
    struct Silent;
    impl WindowEvents for Silent {
        fn on_close_requested(&self) -> CloseAnswer {
            CloseAnswer::Cancel
        }
        fn on_navigation(&self, _: &str) -> NavigationAnswer {
            NavigationAnswer::Deny
        }
        fn on_new_window(&self, _: &str) -> NewWindowAnswer {
            NewWindowAnswer::Deny
        }
        fn on_ended(&self) {}
    }
    let (fake, _rx) = fake_window();
    let window: Arc<dyn Window> = Arc::new(fake.clone());
    window
        .open("http://127.0.0.1:4100/", Arc::new(Silent))
        .unwrap();
    window.load("http://127.0.0.1:4100/settings").unwrap();
    window.raise();
    fake.script_dialog(&[DialogAnswer::Decline]);
    let dialog = CloseDialog {
        message: "m".into(),
        default: DIALOG_DEFAULT,
    };
    assert_eq!(window.show_close_dialog(&dialog), DialogAnswer::Decline);
    window.close();
    assert_eq!(
        fake.ops(),
        vec![
            Op::Open("http://127.0.0.1:4100/".into()),
            Op::Load("http://127.0.0.1:4100/settings".into()),
            Op::Raise,
            Op::Dialog(dialog.clone()),
            Op::DialogAnswered(DialogAnswer::Decline),
            Op::Close,
        ]
    );
    // The events are answered through the trait.
    let events: Arc<dyn WindowEvents> = Arc::new(Silent);
    assert_eq!(events.on_close_requested(), CloseAnswer::Cancel);
    assert_eq!(events.on_navigation("x"), NavigationAnswer::Deny);
    assert_eq!(events.on_new_window("x"), NewWindowAnswer::Deny);
    events.on_ended();
}

// @spec DESK-HEAD-007
#[test]
fn the_windowless_build_fails_every_attempt_with_the_cause_that_it_has_no_window_layer() {
    let factory = no_window_layer();
    for _ in 0..3 {
        let e = factory(std::path::Path::new("/webview"))
            .err()
            .expect("it fails");
        assert_eq!(e.0, NO_WINDOW_LAYER);
        assert!(e.0.contains("no window layer"));
    }
}

fn warnings() -> (Arc<Mutex<Vec<String>>>, impl Fn(&str)) {
    let w: Arc<Mutex<Vec<String>>> = Arc::default();
    let w2 = w.clone();
    (w, move |m: &str| w2.lock().unwrap().push(m.to_string()))
}

// @spec DESK-WV-001
#[test]
fn an_outside_address_is_opened_with_wslview_when_it_exists_and_otherwise_xdg_open() {
    let (w, warn) = warnings();
    let both = FakeOpener::with(&["wslview", "xdg-open"], false);
    open_in_browser(&*both, "https://example.com/a?b=1", &warn);
    assert_eq!(
        both.spawned(),
        vec![("wslview".into(), "https://example.com/a?b=1".into())]
    );
    let only = FakeOpener::with(&["xdg-open"], false);
    open_in_browser(&*only, "http://example.org/", &warn);
    assert_eq!(
        only.spawned(),
        vec![("xdg-open".into(), "http://example.org/".into())]
    );
    assert!(w.lock().unwrap().is_empty());
}

// @spec DESK-WV-005
#[test]
fn no_opener_or_a_failing_one_writes_one_warning_naming_the_cause_and_the_origin_and_changes_nothing_else()
 {
    let address = "https://example.com:8443/secret/path?token=abc";
    let (w, warn) = warnings();
    let none = FakeOpener::with(&[], false);
    open_in_browser(&*none, address, &warn);
    assert!(none.spawned().is_empty());
    let failing = FakeOpener::with(&["xdg-open"], true);
    open_in_browser(&*failing, address, &warn);
    let w = w.lock().unwrap().clone();
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(
        w[0].contains("neither wslview nor xdg-open exists"),
        "{}",
        w[0]
    );
    assert!(
        w[1].contains("xdg-open") && w[1].contains("would not start"),
        "{}",
        w[1]
    );
    for line in &w {
        assert!(line.contains("https://example.com:8443"), "{line}");
        assert!(
            !line.contains("secret") && !line.contains("token"),
            "{line}"
        );
    }
}

#[test]
fn the_origin_of_an_address_is_its_scheme_host_and_port() {
    assert_eq!(
        origin_of("https://example.com:8443/a?b#c"),
        "https://example.com:8443"
    );
    assert_eq!(origin_of("not an address"), "an address that is not valid");
}

// @spec DESK-LAY-005, DESK-WIN-005
#[test]
fn closing_the_window_ends_an_open_dialog_with_a_decline() {
    let (fake, mut rx) = fake_window();
    let window: Arc<dyn Window> = Arc::new(fake.clone());
    let dialog = CloseDialog {
        message: "m".into(),
        default: DIALOG_DEFAULT,
    };
    let shown = {
        let window = window.clone();
        std::thread::spawn(move || window.show_close_dialog(&dialog))
    };
    // The dialog is open once it was recorded; nobody answers it.
    loop {
        if matches!(rx.blocking_recv(), Some(Op::Dialog(_))) {
            break;
        }
    }
    window.close();
    assert_eq!(shown.join().unwrap(), DialogAnswer::Closed);
}

// @spec DESK-LAY-005, DESK-LAY-008
#[test]
fn closing_the_window_is_followed_by_one_end_event() {
    struct Count(Mutex<u32>);
    impl WindowEvents for Count {
        fn on_close_requested(&self) -> CloseAnswer {
            CloseAnswer::Allow
        }
        fn on_navigation(&self, _: &str) -> NavigationAnswer {
            NavigationAnswer::Allow
        }
        fn on_new_window(&self, _: &str) -> NewWindowAnswer {
            NewWindowAnswer::Deny
        }
        fn on_ended(&self) {
            *self.0.lock().unwrap() += 1;
        }
    }
    let (fake, _rx) = fake_window();
    let events = Arc::new(Count(Mutex::new(0)));
    let window: Arc<dyn Window> = Arc::new(fake);
    window
        .open("http://127.0.0.1:4100/", events.clone())
        .unwrap();
    window.close();
    window.close();
    assert_eq!(*events.0.lock().unwrap(), 1);
}

// @spec DESK-HEAD-007, DESK-LAY-002
#[test]
fn the_windowless_build_runs_the_work_on_the_calling_thread_with_the_factory_that_always_fails() {
    let caller = std::thread::current().id();
    let status = cohost_desktop::run_with_window_layer(move |factory| {
        assert_eq!(std::thread::current().id(), caller);
        match factory(std::path::Path::new("/webview")) {
            Err(e) => {
                assert_eq!(e.0, NO_WINDOW_LAYER);
                7
            }
            Ok(_) => 0,
        }
    });
    assert_eq!(status, 7);
}
