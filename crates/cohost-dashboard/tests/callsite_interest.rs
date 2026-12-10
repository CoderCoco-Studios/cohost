//! The interest of a call site is never cached as `never` by a dispatcher that writes nothing (DSRV-START-020, DSRV-START-021): in a process of its own, so
//! no other test registers a dispatcher and `tracing-core` takes the interest of a call site from the registering thread's default alone.
use cohost_dashboard::logging::{LoggingSettings, Sink, SinkOptions, TerminalOut, silent_dispatch};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Capture(Mutex<String>);

impl TerminalOut for Capture {
    fn write(&self, text: &str) {
        self.0.lock().unwrap().push_str(text);
    }
    fn is_tty(&self) -> bool {
        false
    }
}

/// One call site, hit by every thread of the test.
fn log_here() {
    tracing::warn!("the line of the shared call site");
}

// @spec DSRV-START-020, DSRV-START-021
#[test]
fn a_call_site_first_hit_under_the_silent_log_still_reaches_a_sink_registered_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let out = Arc::new(Capture::default());
    let mut options = SinkOptions::new(
        "dashboard",
        LoggingSettings::from_section(Some(&serde_json::json!({"terminal": "json"}))),
        dir.path().to_path_buf(),
        out.clone(),
    );
    options.file = false;
    let sink = Sink::new(options);
    // The only dispatcher the process registers besides the silent one.
    let capturing = sink.dispatch();
    let (hit_tx, hit) = channel();
    let (go_tx, go) = channel::<()>();
    // The sibling test's thread: the log is off, and it is the first to reach the call site.
    let silent = std::thread::spawn(move || {
        tracing::dispatcher::with_default(&silent_dispatch(), log_here);
        hit_tx.send(()).unwrap();
        go.recv().unwrap();
    });
    hit.recv().unwrap();
    // The capturing thread reaches the same call site afterwards: its line must arrive.
    tracing::dispatcher::with_default(&capturing, log_here);
    go_tx.send(()).unwrap();
    silent.join().unwrap();
    let text = out.0.lock().unwrap().clone();
    assert!(
        text.contains("the line of the shared call site"),
        "the line was dropped: {text:?}"
    );
}
