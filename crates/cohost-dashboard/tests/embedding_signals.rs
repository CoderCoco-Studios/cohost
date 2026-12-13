//! Which signal ended the run (DSRV-EMB-009, DSRV-EMB-015, DSRV-PROC-012, DSRV-START-010), with the process's real SIGINT and SIGTERM: this
//! test binary installs the handlers (`Shutdown::os`) before it raises either, so no signal ends the test process, and the tests run one
//! at a time (a signal is the process's, not a test's). Every location is in one fresh temporary directory per test and is named.
mod common;
mod recovery_site;
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::embed::Signal;
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::logging::{LoggingSettings, Sink, SinkOptions, TerminalOut};
use cohost_dashboard::recovery::NoticeSink;
use cohost_dashboard::start::{Shutdown, StartOptions, Started, start_dashboard};
use cohost_dashboard::{Log, Options};
use common::{TOKEN, free_port, open_store_as};
use recovery_site::{Cause, Paths, broken};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// One signal at a time in this process.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Default)]
struct Watched {
    text: Mutex<String>,
    changed: Notify,
}

impl TerminalOut for Watched {
    fn write(&self, text: &str) {
        self.text.lock().unwrap().push_str(text);
        self.changed.notify_waiters();
    }
    fn is_tty(&self) -> bool {
        false
    }
}

impl Watched {
    fn text(&self) -> String {
        self.text.lock().unwrap().clone()
    }

    async fn until(&self, want: impl Fn(&str) -> bool) {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let n = self.changed.notified();
                tokio::pin!(n);
                n.as_mut().enable();
                if want(&self.text()) {
                    return;
                }
                n.await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out; the text was: {}", self.text()));
    }
}

struct Rig {
    paths: Paths,
    port: u16,
    log: Arc<Watched>,
}

fn rig(damaged: bool) -> Rig {
    let ports = Arc::new(Mutex::new(0u16));
    let p = ports.clone();
    let point = move |s: &mut cohost_store::store::Store| {
        let (port, lan) = (free_port(), free_port());
        for (k, v) in [("dashboard.port", port), ("dashboard.lan_port", lan)] {
            s.set_key(k, &json!(v), &Default::default()).unwrap();
        }
        *p.lock().unwrap() = port;
    };
    let paths = if damaged {
        broken(Cause::Invalid, true, point)
    } else {
        let dir = tempfile::tempdir().unwrap();
        let store = open_store_as(
            dir.path(),
            Some(TOKEN),
            true,
            cohost_store::store::Profile::Dashboard,
        );
        point(&mut store.lock().unwrap());
        drop(store);
        Paths {
            data: dir.path().join("data"),
            key: dir.path().join("key/master.key"),
            dir,
        }
    };
    let port = *ports.lock().unwrap();
    Rig {
        paths,
        port,
        log: Arc::default(),
    }
}

impl Rig {
    fn start_options(&self, shutdown: Shutdown) -> StartOptions {
        let sink = Sink::new(SinkOptions::new(
            "dashboard",
            LoggingSettings::from_section(Some(&json!({"terminal": "json", "level": "trace"}))),
            self.paths.dir.path().to_path_buf(),
            self.log.clone(),
        ));
        StartOptions {
            options: Options {
                flags: DashboardFlags::default(),
                data_dir: Some(self.paths.data.clone()),
                key_file: Some(self.paths.key.clone()),
                root: Some(self.paths.dir.path().join("ws")),
                lan_host: Some("127.0.0.1".into()),
                timeouts: Default::default(),
                log: Log::Dispatch(sink.dispatch()),
                ui_dir: Some(self.paths.dir.path().join("ui")),
                docs_dir: Some(self.paths.dir.path().join("docs")),
                out: Arc::new(Watched::default()),
                feed: FeedConfig {
                    redis_url: Some("redis://127.0.0.1:1".into()),
                    ..FeedConfig::default()
                },
                clock: None,
                stack: None,
                withhold_unlock_line: false,
                app_handler: None,
                helpers: None,
            },
            env: Some(BTreeMap::new()),
            stack: None,
            shutdown: Some(shutdown),
            notice: Some(NoticeSink {
                is_tty: false,
                write: Arc::new(|_| {}),
                warn: Arc::new(|_| {}),
            }),
            on_recovery: None,
        }
    }

    fn port_is_free(&self) -> bool {
        std::net::TcpListener::bind(("127.0.0.1", self.port)).is_ok()
    }
}

/// Raises `signal` in this process; the handlers of `Shutdown::os` were installed first.
fn raise(signal: Signal) {
    // SAFETY: `kill` of the process's own id with a signal number that `Signal::number` names; a handler is installed for it.
    let rc = unsafe { libc::kill(libc::getpid(), signal.number()) };
    assert_eq!(rc, 0);
}

fn kind_of(signal: Signal) -> tokio::signal::unix::SignalKind {
    match signal {
        Signal::Interrupt => tokio::signal::unix::SignalKind::interrupt(),
        Signal::Terminate => tokio::signal::unix::SignalKind::terminate(),
    }
}

const BOTH: [Signal; 2] = [Signal::Interrupt, Signal::Terminate];

// @spec DSRV-EMB-009, DSRV-PROC-012
#[tokio::test]
async fn a_signal_that_arrived_before_the_start_began_ends_it_reporting_which_signal_it_was_with_nothing_opened_or_bound()
 {
    let _one = ONE_AT_A_TIME.lock().await;
    for signal in BOTH {
        for damaged in [false, true] {
            let rig = rig(damaged);
            let shutdown = Shutdown::os().unwrap();
            // A receiver of this test's own: when it has the signal, the runtime has delivered it to every receiver of its kind.
            let mut delivered = tokio::signal::unix::signal(kind_of(signal)).unwrap();
            raise(signal);
            delivered.recv().await;
            match start_dashboard(rig.start_options(shutdown)).await {
                Started::Stopped(got) => assert_eq!(got, Some(signal), "damaged: {damaged}"),
                Started::Failed(f) => panic!("failed: {}", f.message),
                Started::Running(_) => panic!("ran"),
            }
            assert!(rig.port_is_free(), "nothing was bound");
            assert_eq!(rig.log.text(), "", "nothing was logged");
        }
    }
}

// @spec DSRV-EMB-009, DSRV-EMB-015, DSRV-START-010
#[tokio::test]
async fn a_signal_in_recovery_mode_closes_its_listener_and_ends_the_run_reporting_which_signal_it_was()
 {
    let _one = ONE_AT_A_TIME.lock().await;
    for signal in BOTH {
        let rig = rig(true);
        let shutdown = Shutdown::os().unwrap();
        let starting = tokio::spawn(start_dashboard(rig.start_options(shutdown)));
        rig.log.until(|t| t.contains("config recovery mode")).await;
        assert!(!rig.port_is_free(), "recovery mode listens");
        raise(signal);
        match starting.await.unwrap() {
            Started::Stopped(got) => assert_eq!(got, Some(signal)),
            Started::Failed(f) => panic!("failed: {}", f.message),
            Started::Running(_) => panic!("ran"),
        }
        assert!(rig.port_is_free(), "the listener was closed");
    }
}

// @spec DASH-HOST-SETUP-010, DSRV-START-025, DSRV-EMB-009
#[tokio::test]
async fn a_signal_in_setup_mode_closes_its_listener_and_ends_the_run_reporting_which_signal_it_was()
{
    let _one = ONE_AT_A_TIME.lock().await;
    for signal in BOTH {
        let rig = rig(false);
        // A store that can be used and holds no control token: the start runs setup mode.
        let db =
            rusqlite::Connection::open(cohost_store::paths::store_file(&rig.paths.data)).unwrap();
        assert_eq!(
            db.execute("DELETE FROM meta WHERE key = 'token_verifier'", [])
                .unwrap(),
            1
        );
        drop(db);
        let shutdown = Shutdown::os().unwrap();
        let starting = tokio::spawn(start_dashboard(rig.start_options(shutdown)));
        rig.log.until(|t| t.contains("setup mode: ")).await;
        assert!(!rig.port_is_free(), "setup mode listens");
        raise(signal);
        match starting.await.unwrap() {
            Started::Stopped(got) => assert_eq!(got, Some(signal)),
            Started::Failed(f) => panic!("failed: {}", f.message),
            Started::Running(_) => panic!("ran"),
        }
        assert!(rig.port_is_free(), "the listener was closed");
    }
}

// @spec DSRV-EMB-009, DSRV-EMB-015
#[tokio::test]
async fn a_signal_in_normal_mode_ends_the_run_after_the_stop_reporting_which_signal_it_was() {
    let _one = ONE_AT_A_TIME.lock().await;
    for signal in BOTH {
        let rig = rig(false);
        let shutdown = Shutdown::os().unwrap();
        let Started::Running(running) = start_dashboard(rig.start_options(shutdown)).await else {
            panic!("{}", rig.log.text());
        };
        let until = tokio::spawn(running.until_shutdown());
        assert!(!rig.port_is_free(), "listening");
        raise(signal);
        assert_eq!(until.await.unwrap(), Some(signal));
        assert!(rig.port_is_free(), "the listener was closed");
    }
}
