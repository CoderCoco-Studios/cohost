//! The stop of the app (DESK-PROC-005, -010, -011, -016): the exit status for each way it ends, the nonce file deleted before the server
//! stops, and the limit on the stop. Signals are named to the library's trigger; no test raises a real one.
mod common;
use cohost_bus::BusError;
use cohost_bus::transport::{EntryFields, EventStream, RawEntry};
use cohost_dashboard::bus::{BoxFut, BusPort, FrameHandler, FrameStop};
use cohost_dashboard::embed::Signal;
use cohost_dashboard::feed::FeedConfig;
use common::rig::Rig;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
enum Way {
    Window,
    Headless,
    Recovery,
}

async fn started(way: Way) -> Rig {
    let mut rig = Rig::new(matches!(way, Way::Recovery));
    if matches!(way, Way::Headless) {
        rig.window
            .set(|b| b.factory_fails = Some("no display".into()));
    }
    rig.start(&[]);
    match way {
        Way::Headless => {
            rig.stdout
                .until(|t| t.contains("Unlock this browser: "))
                .await;
        }
        _ => {
            rig.shown().await;
        }
    }
    rig
}

// @spec DESK-PROC-010, DESK-PROC-005
#[tokio::test(flavor = "multi_thread")]
async fn a_signal_stops_the_server_and_exits_128_plus_its_number_with_or_without_a_window_and_in_either_mode()
 {
    for way in [Way::Window, Way::Headless, Way::Recovery] {
        for (signal, status) in [(Signal::Interrupt, 130), (Signal::Terminate, 143)] {
            let mut rig = started(way).await;
            let file = rig.nonce_file();
            rig.signal(signal);
            assert_eq!(rig.finish().await, status, "{way:?} {signal:?}");
            assert!(!file.exists(), "the nonce file is deleted on stop: {way:?}");
            drop(common::occupy(rig.port));
            assert!(rig.opener.spawned().is_empty(), "no process was started");
        }
    }
}

// @spec DESK-PROC-010
#[tokio::test(flavor = "multi_thread")]
async fn a_signal_that_arrives_before_the_servers_start_has_finished_still_ends_with_its_status() {
    for (signal, status) in [(Signal::Interrupt, 130), (Signal::Terminate, 143)] {
        let mut rig = Rig::new(false);
        rig.signal(signal);
        rig.start(&[]);
        assert_eq!(rig.finish().await, status);
        assert!(!rig.nonce_file().exists());
        assert_eq!(rig.stderr.text(), "");
    }
}

// @spec DESK-PROC-010
#[tokio::test(flavor = "multi_thread")]
async fn a_window_that_goes_away_once_the_stop_has_begun_is_not_a_window_that_ended() {
    let mut rig = started(Way::Window).await;
    rig.signal(Signal::Terminate);
    // The stop has begun once the nonce file is deleted (it is the first thing the stop does).
    let file = rig.nonce_file();
    tokio::time::timeout(Duration::from_secs(30), async {
        while file.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the stop began");
    // The window goes away with the process: its end is not a fallback to running without a window.
    rig.window.events().on_ended();
    assert_eq!(rig.finish().await, 143);
    assert_eq!(rig.stderr.text(), "");
    assert_eq!(rig.stdout.text(), "");
}

// @spec DESK-PROC-005, DESK-WIN-002
#[tokio::test(flavor = "multi_thread")]
async fn closing_the_window_exits_0_and_starts_stops_and_restarts_no_service() {
    let mut rig = started(Way::Window).await;
    assert_eq!(rig.close_and_finish().await, 0);
    assert!(rig.opener.spawned().is_empty());
    assert_eq!(rig.stderr.text(), "");
}

// @spec DESK-PROC-016
#[tokio::test(flavor = "multi_thread")]
async fn the_nonce_file_is_deleted_before_the_server_stops_while_it_still_holds_its_listeners() {
    let mut rig = started(Way::Window).await;
    let file = rig.nonce_file();
    assert!(file.exists());
    let port = rig.port;
    // Watches the file while the port still answers: once the port refuses, the file must already be gone.
    let watcher = tokio::spawn(async move {
        loop {
            let answers = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok();
            let exists = file.exists();
            if !answers {
                return !exists;
            }
            tokio::task::yield_now().await;
        }
    });
    rig.signal(Signal::Interrupt);
    assert!(
        tokio::time::timeout(Duration::from_secs(30), watcher)
            .await
            .unwrap()
            .unwrap(),
        "the port was closed while the nonce file still existed"
    );
    assert_eq!(rig.finish().await, 130);
}

/// A bus whose last phase never ends: the server cannot stop.
struct StuckBus;

impl BusPort for StuckBus {
    fn tail_avatar_frames(&self, _: FrameHandler) -> FrameStop {
        Arc::new(|| {})
    }
    fn recent(&self, _: EventStream, _: usize) -> BoxFut<'_, Result<Vec<RawEntry>, BusError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn read(
        &self,
        _: EventStream,
        _: String,
        _: usize,
        _: u64,
    ) -> BoxFut<'_, Result<Option<Vec<RawEntry>>, BusError>> {
        Box::pin(std::future::pending())
    }
    fn append(&self, _: EventStream, _: EntryFields) -> BoxFut<'_, Result<String, BusError>> {
        Box::pin(async { Ok("1-0".to_string()) })
    }
    fn put_upload(&self, _: String, _: Vec<u8>, _: u64) -> BoxFut<'_, Result<(), BusError>> {
        Box::pin(async { Ok(()) })
    }
    fn close(&self) -> BoxFut<'_, ()> {
        Box::pin(std::future::pending())
    }
}

// @spec DESK-PROC-011
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_has_not_stopped_within_the_limit_gives_exit_1_with_or_without_a_window() {
    for way in [Way::Window, Way::Headless] {
        let mut rig = Rig::with(false, |s| {
            s.stop_limit = Duration::from_millis(300);
            s.feed = Some(FeedConfig {
                bus: Some(Arc::new(StuckBus)),
                ..FeedConfig::default()
            });
        });
        if matches!(way, Way::Headless) {
            rig.window
                .set(|b| b.factory_fails = Some("no display".into()));
        }
        rig.start(&[]);
        match way {
            Way::Headless => {
                rig.stdout
                    .until(|t| t.contains("Unlock this browser: "))
                    .await;
            }
            _ => {
                rig.shown().await;
            }
        }
        rig.signal(Signal::Terminate);
        // A signal's status gives way to 1 when the stop does not finish.
        assert_eq!(rig.finish().await, 1, "{way:?}");
    }
}
