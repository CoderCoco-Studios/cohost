//! The host helpers: the desktop audio helper's state, its start and stop routes, its `helpers` feed message, its start with the
//! server and its stop with it (DASH-HOST-HELPER-001 to -011, DSRV-HLP-001 to -006, DSRV-RTE-119).
//!
//! No test here runs a program. The helper is driven through a scripted runner (`HelpersConfig::with_runner`), whose process is a pair
//! of channels; the program it names is an empty file in a temporary directory that nothing executes. The real runner is built only by
//! the app's binary, whose tests start it over a fake helper script (`crates/cohost-desktop/tests/binary.rs`).
mod common;
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::bus::BusPort;
use cohost_dashboard::feed::{Feed, FeedConfig, FeedOptions};
use cohost_dashboard::helpers::{
    ALREADY_RUNNING, HelperExit, HelperRunner, HelperSignal, Helpers, HelpersConfig, HelpersSetup,
    KILLED, NO_LISTENER_KEY, NOT_CONFIGURED, NOT_RUNNING, Start, Stop, TAIL_BYTES, TAIL_LINES,
    Tail, read_lines, runner_refusal,
};
use cohost_dashboard::locations::{
    HELPER_PROGRAM, Layout, Surroundings, helper_program, helper_program_from_env,
};
use cohost_dashboard::{Handle, Log, Options, StartError, start};
use cohost_store::store::{Profile, Store};
use common::fake_bus::FakeBus;
use common::fake_helper::{FakeRunner, Runner};
use common::{Capture, Resp, TOKEN, free_port, open_store_as, raw};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

// ------------------------------------------------------------------------------------------------------------------ fixtures

const REDIS: &str = "redis://10.9.8.7:6390";

struct Site {
    handle: Option<Handle>,
    port: u16,
    lan: u16,
    runner: Arc<FakeRunner>,
    program: PathBuf,
    root: PathBuf,
    store: Arc<Mutex<Store>>,
    log: Arc<Capture>,
    bus: Arc<FakeBus>,
    _dir: tempfile::TempDir,
}

/// What a test does to the store before the server opens.
type Before = Box<dyn FnOnce(&mut Store)>;

#[derive(Default)]
struct Setup {
    /// No helpers part in the options.
    none: bool,
    /// The program's file is not written.
    unbuilt: bool,
    /// Runs on the store before the server opens it.
    before: Option<Before>,
    stop_wait: Option<Duration>,
    /// The runner, when the test scripts it before the server starts.
    runner: Option<Arc<FakeRunner>>,
}

async fn site(setup: Setup) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let (port, lan) = (free_port(), free_port());
    {
        let store = open_store_as(dir.path(), Some(TOKEN), true, Profile::Dashboard);
        let mut s = store.lock().unwrap();
        for (k, v) in [("dashboard.port", port), ("dashboard.lan_port", lan)] {
            s.set_key(k, &json!(v), &Default::default()).unwrap();
        }
        if let Some(before) = setup.before {
            before(&mut s);
        }
    }
    let root = dir.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let program = dir.path().join("bin/cohost-desktop-audio");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    if !setup.unbuilt {
        std::fs::write(&program, "never executed").unwrap();
    }
    let runner = match setup.runner {
        Some(runner) => runner,
        None => FakeRunner::new(),
    };
    let (dispatch, log) = common::logged(dir.path());
    let bus = FakeBus::new();
    let helpers = (!setup.none).then(|| {
        let mut c =
            HelpersConfig::with_runner(Arc::new(Runner(runner.clone()))).at(Some(program.clone()));
        c.stop_wait = setup.stop_wait;
        c
    });
    let options = Options {
        flags: DashboardFlags::default(),
        data_dir: Some(dir.path().join("data")),
        key_file: Some(dir.path().join("key/master.key")),
        root: Some(root.clone()),
        lan_host: Some("127.0.0.1".into()),
        timeouts: Default::default(),
        log: Log::Dispatch(dispatch),
        ui_dir: Some(dir.path().join("ui")),
        docs_dir: Some(dir.path().join("docs")),
        out: Arc::new(Capture::default()),
        feed: FeedConfig {
            bus: Some(bus.clone() as Arc<dyn BusPort>),
            redis_url: Some(REDIS.into()),
            ..FeedConfig::default()
        },
        clock: None,
        stack: None,
        withhold_unlock_line: false,
        app_handler: None,
        helpers,
    };
    let handle = start(options).await.unwrap_or_else(|e| panic!("{e}"));
    // A second handle on the same files, for what a test reads or changes behind the server.
    let store = open_store_as(dir.path(), None, false, Profile::Other);
    Site {
        handle: Some(handle),
        port,
        lan,
        runner,
        program,
        root,
        store,
        log,
        bus,
        _dir: dir,
    }
}

impl Site {
    fn helpers(&self) -> &Arc<Helpers> {
        self.handle.as_ref().unwrap().helpers()
    }

    async fn post(&self, path: &str, token: bool, body: &str) -> Resp {
        let bearer = format!("Bearer {TOKEN}");
        let headers: Vec<(&str, &str)> = if token {
            vec![("Authorization", bearer.as_str())]
        } else {
            vec![]
        };
        raw(self.port, "POST", path, &headers, body.as_bytes()).await
    }

    async fn start(&self) -> Resp {
        self.post("/helpers/desktop-audio/start", true, "").await
    }

    async fn stop(&self) -> Resp {
        self.post("/helpers/desktop-audio/stop", true, "").await
    }

    async fn entry(&self) -> Value {
        let r = raw(self.port, "GET", "/helpers", &[], b"").await;
        assert_eq!(r.status, 200, "{}", r.text());
        let body = json_of(&r);
        assert_eq!(body["helpers"].as_array().unwrap().len(), 1);
        body["helpers"][0].clone()
    }

    async fn until_state(&self, state: &str) -> Value {
        for _ in 0..1500 {
            let e = self.entry().await;
            if e["state"] == state {
                return e;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the helper never became {state}");
    }

    fn key(&self) -> String {
        self.store
            .lock()
            .unwrap()
            .ears_listener_key()
            .unwrap()
            .expect("a store with a token holds a listener key")
    }

    fn lines(&self, level: u64) -> Vec<Value> {
        self.log
            .entries()
            .into_iter()
            .filter(|e| e["level"] == level)
            .collect()
    }

    async fn ws(&self) -> Ws {
        let (ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{}/ws", self.port))
            .await
            .unwrap();
        ws
    }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn next(ws: &mut Ws) -> Value {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("a message within 10 s");
        match m {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(t.as_str()).unwrap(),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            other => panic!("the socket ended: {other:?}"),
        }
    }
}

/// The next `helpers` message whose entry satisfies `pred`.
async fn next_helpers(ws: &mut Ws, pred: impl Fn(&Value) -> bool) -> Value {
    loop {
        let m = next(ws).await;
        if m["type"] == "helpers" && pred(&m["helpers"][0]) {
            return m["helpers"][0].clone();
        }
    }
}

fn json_of(r: &Resp) -> Value {
    serde_json::from_str(&r.text()).unwrap_or_else(|_| panic!("not JSON: {}", r.text()))
}

fn code(n: i32) -> HelperExit {
    HelperExit {
        code: Some(n),
        signal: None,
    }
}

/// The helpers alone, over a store and a feed that no server runs: what a test of the state machine drives directly.
fn alone(
    token: bool,
    stop_wait: Duration,
) -> (Arc<Helpers>, Arc<FakeRunner>, tempfile::TempDir, Feed) {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_as(dir.path(), token.then_some(TOKEN), true, Profile::Dashboard);
    let program = dir.path().join("cohost-desktop-audio");
    std::fs::write(&program, "never executed").unwrap();
    let runner = FakeRunner::new();
    let feed = Feed::new(FeedOptions::new(FakeBus::new()));
    let helpers = Helpers::new(HelpersSetup {
        configured: Some((
            program,
            Arc::new(Runner(runner.clone())) as Arc<dyn HelperRunner>,
        )),
        store,
        cwd: dir.path().to_path_buf(),
        redis_url: REDIS.into(),
        prefix: "cohost".into(),
        feed: feed.clone(),
        dispatch: cohost_dashboard::logging::silent_dispatch(),
        device: String::new(),
        autostart: false,
        stop_wait,
    });
    (helpers, runner, dir, feed)
}

async fn until_stopped(h: &Arc<Helpers>) -> Value {
    for _ in 0..3000 {
        let e = h.list()[0].clone();
        if e["state"] == "stopped" {
            return e;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the helper never stopped");
}

// ------------------------------------------------------------------------------------------------------------------ the state

// @spec DSRV-HLP-001, DASH-HOST-HELPER-001, DASH-HOST-HELPER-002
#[tokio::test]
async fn a_server_given_no_helpers_reports_the_helper_unavailable_ungated_and_starts_nothing() {
    let s = site(Setup {
        none: true,
        ..Setup::default()
    })
    .await;
    let r = raw(s.port, "GET", "/helpers", &[], b"").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        json_of(&r),
        json!({"helpers": [{"id": "desktop-audio", "state": "unavailable", "detail": NOT_CONFIGURED, "device": "", "storedDevice": "", "autostart": false}]})
    );
    let started = s.start().await;
    assert_eq!(started.status, 503);
    assert_eq!(
        json_of(&started),
        json!({"ok": false, "detail": NOT_CONFIGURED})
    );
    assert_eq!(s.runner.starts(), 0);
}

// @spec DSRV-HLP-002, DASH-HOST-HELPER-001, DASH-HOST-HELPER-003
#[tokio::test]
async fn a_program_that_is_not_a_file_is_unavailable_with_its_path_judged_at_each_read_and_each_start()
 {
    let s = site(Setup {
        unbuilt: true,
        ..Setup::default()
    })
    .await;
    let detail = format!(
        "the desktop audio helper is not built: {}",
        s.program.display()
    );
    let e = s.entry().await;
    assert_eq!(
        (e["state"].as_str(), e["detail"].as_str()),
        (Some("unavailable"), Some(detail.as_str()))
    );
    let r = s.start().await;
    assert_eq!(
        (r.status, json_of(&r)),
        (503, json!({"ok": false, "detail": detail}))
    );
    // A directory at the place is not the program either.
    std::fs::create_dir(&s.program).unwrap();
    assert_eq!(s.entry().await["state"], "unavailable");
    std::fs::remove_dir(&s.program).unwrap();
    // Built since: the next read and the next start find it.
    std::fs::write(&s.program, "never executed").unwrap();
    let e = s.entry().await;
    assert_eq!(e["state"], "stopped");
    assert!(e.get("detail").is_none() && e.get("pid").is_none() && e.get("last").is_none());
    assert_eq!(s.start().await.status, 200);
    assert_eq!(s.runner.starts(), 1);
}

// @spec DASH-HOST-HELPER-003, DASH-HOST-HELPER-004, DASH-HOST-HELPER-002, DSRV-HLP-005
#[tokio::test]
async fn an_authorized_start_runs_the_program_with_the_fixed_arguments_the_key_on_standard_input_and_answers_running()
 {
    let s = site(Setup::default()).await;
    // Nothing of the request reaches the arguments: a body and a query are ignored.
    let r = s
        .post(
            "/helpers/desktop-audio/start?device=evil&--url=http://elsewhere",
            true,
            &json!({"device": "evil", "args": ["--allow-remote"]}).to_string(),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    let body = json_of(&r);
    let pid = body["pid"].as_u64().expect("a pid");
    assert_eq!(body, json!({"ok": true, "state": "running", "pid": pid}));
    let seen = s.runner.last();
    assert_eq!(seen.program, s.program);
    assert_eq!(
        seen.cwd,
        s.root.parent().unwrap().join("data"),
        "the data directory is the working directory"
    );
    assert_eq!(
        seen.args,
        [
            "--key-stdin",
            "--redis-url",
            REDIS,
            "--prefix",
            "cohost",
            "--url",
            "http://127.0.0.1:8765/audio?source=desktop",
        ]
    );
    let key = s.key();
    assert_eq!(key.len(), 64);
    assert_eq!(
        seen.stdin,
        format!("{key}\n").as_bytes(),
        "the key and one newline"
    );
    assert!(
        seen.args.iter().all(|a| !a.contains(&key)),
        "the key is in no argument"
    );
    let e = s.entry().await;
    assert_eq!(e["state"], "running");
    assert_eq!(e["pid"], pid);
    assert!(e["startedAt"].as_u64().unwrap() > 1_600_000_000_000);
    assert_eq!(
        (e["device"].as_str(), e["autostart"].as_bool()),
        (Some(""), Some(false))
    );
    // The start is logged at info with the program and the device, and the key is nowhere in the log or in an answer.
    let line = s
        .lines(30)
        .into_iter()
        .find(|e| e["msg"] == "the desktop audio helper started")
        .expect("the start is logged at info");
    assert_eq!(line["program"], s.program.to_str().unwrap());
    assert_eq!(line["device"], "the default output");
    assert!(!s.log.text().contains(&key));
    assert!(!r.text().contains(&key) && !e.to_string().contains(&key));
}

// @spec DASH-HOST-HELPER-004, DASH-HOST-HELPER-008, DSRV-HLP-005, CFG-SCH-122
#[tokio::test]
async fn the_device_and_the_ears_port_are_read_from_the_store_at_each_start_and_a_stored_device_is_the_device_argument()
 {
    let s = site(Setup::default()).await;
    assert_eq!(s.start().await.status, 200);
    assert_eq!(s.stop().await.status, 200);
    // Changed behind the server, with no save through it: the next start reads them.
    {
        let mut st = s.store.lock().unwrap();
        st.set_key(
            "desktop_audio.device",
            &json!("alsa_output.usb.monitor"),
            &Default::default(),
        )
        .unwrap();
        st.set_key("ears.http.port", &json!(9911), &Default::default())
            .unwrap();
    }
    assert_eq!(
        s.runner.starts(),
        1,
        "a change of the settings starts nothing"
    );
    assert_eq!(s.start().await.status, 200);
    let seen = s.runner.last();
    assert_eq!(
        seen.args[5..],
        [
            "--url",
            "http://127.0.0.1:9911/audio?source=desktop",
            "--device",
            "alsa_output.usb.monitor",
        ]
    );
    let e = s.entry().await;
    assert_eq!(e["device"], "alsa_output.usb.monitor");
    let line = s
        .lines(30)
        .into_iter()
        .rfind(|e| e["msg"] == "the desktop audio helper started")
        .unwrap();
    assert_eq!(line["device"], "alsa_output.usb.monitor");
}

// @spec DASH-HOST-HELPER-003, DASH-HOST-HELPER-011, DSRV-RTE-119
#[tokio::test]
async fn the_posts_need_the_bearer_token_an_unknown_helper_is_404_after_the_gate_and_the_lan_listener_serves_none()
 {
    let s = site(Setup::default()).await;
    for path in [
        "/helpers/desktop-audio/start",
        "/helpers/desktop-audio/stop",
        "/helpers/nope/start",
    ] {
        let r = s.post(path, false, "").await;
        assert_eq!(r.status, 401, "{path}");
        assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
        let wrong = raw(
            s.port,
            "POST",
            path,
            &[("Authorization", "Bearer wrong")],
            b"",
        )
        .await;
        assert_eq!(wrong.status, 401, "{path}");
    }
    assert_eq!(
        s.post(
            &format!("/helpers/desktop-audio/start?token={TOKEN}"),
            false,
            ""
        )
        .await
        .status,
        401,
        "a token in the query does not count"
    );
    assert_eq!(s.runner.starts(), 0);
    for path in [
        "/helpers/nope/start",
        "/helpers/nope/stop",
        "/helpers/desktop%2Daudio/start",
    ] {
        let r = s.post(path, true, "").await;
        assert_eq!(
            (r.status, json_of(&r)),
            (404, json!({"ok": false, "detail": "unknown helper"})),
            "{path}"
        );
    }
    assert_eq!(s.runner.starts(), 0);
    // What is not a helper route is the server's plain 404.
    for (method, path) in [
        ("POST", "/helpers"),
        ("GET", "/helpers/desktop-audio"),
        ("GET", "/helpers/desktop-audio/start"),
        ("POST", "/helpers/desktop-audio/restart"),
        ("POST", "/helpers/a/b/start"),
    ] {
        let auth = format!("Bearer {TOKEN}");
        let r = raw(
            s.port,
            method,
            path,
            &[("Authorization", auth.as_str())],
            b"",
        )
        .await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (404, "not found"),
            "{method} {path}"
        );
    }
    // The LAN listener answers every one as a path outside its allow-list, with or without the token.
    let auth = format!("Bearer {TOKEN}");
    for (method, path) in [
        ("GET", "/helpers"),
        ("POST", "/helpers/desktop-audio/start"),
        ("POST", "/helpers/desktop-audio/stop"),
        ("POST", "/helpers/nope/start"),
    ] {
        for headers in [vec![], vec![("Authorization", auth.as_str())]] {
            let r = raw(s.lan, method, path, &headers, b"").await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (404, "not found"),
                "{method} {path}"
            );
        }
    }
    assert_eq!(s.runner.starts(), 0);
}

// @spec DASH-HOST-HELPER-003, DASH-HOST-HELPER-001
#[tokio::test]
async fn a_start_while_the_helper_runs_or_stops_is_refused_409_and_one_process_runs() {
    let s = site(Setup::default()).await;
    assert_eq!(s.start().await.status, 200);
    let again = s.start().await;
    assert_eq!(
        (again.status, json_of(&again)),
        (409, json!({"ok": false, "detail": ALREADY_RUNNING}))
    );
    assert_eq!(s.runner.starts(), 1);
    // Two starts at once: one process.
    assert_eq!(s.stop().await.status, 200);
    let (a, b) = tokio::join!(s.start(), s.start());
    let mut statuses = [a.status, b.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    assert_eq!(s.runner.starts(), 2);
}

// @spec DASH-HOST-HELPER-003
#[tokio::test]
async fn a_start_with_no_stored_listener_key_is_refused_409_and_starts_nothing() {
    let (h, runner, _dir, _feed) = alone(false, Duration::from_secs(30));
    assert_eq!(
        h.start().await,
        Start::Refused {
            status: 409,
            detail: NO_LISTENER_KEY.into()
        }
    );
    assert!(NO_LISTENER_KEY.contains("settings store holds no ears listener key"));
    assert_eq!(runner.starts(), 0);
    let e = h.list()[0].clone();
    assert_eq!(e["state"], "stopped");
    assert!(e.get("last").is_none(), "a refused request records no last");
    // The reservation of the refused start is free again: with a key the next start runs.
}

// @spec DASH-HOST-HELPER-003, DASH-HOST-HELPER-002
#[tokio::test]
async fn a_program_that_cannot_be_started_answers_502_with_the_reason_and_records_it_as_last() {
    let s = site(Setup::default()).await;
    *s.runner.fail.lock().unwrap() = Some("Permission denied (os error 13)".into());
    let r = s.start().await;
    assert_eq!(
        (r.status, json_of(&r)),
        (
            502,
            json!({"ok": false, "detail": "Permission denied (os error 13)"})
        )
    );
    let e = s.entry().await;
    assert_eq!(e["state"], "stopped");
    let last = &e["last"];
    assert_eq!(
        (last["ok"].as_bool(), last["detail"].as_str()),
        (Some(false), Some("Permission denied (os error 13)"))
    );
    assert!(last["finishedAt"].as_u64().unwrap() > 1_600_000_000_000);
    assert!(last.get("exitCode").is_none() && last.get("signal").is_none());
    // The helper can be started once the cause is gone.
    *s.runner.fail.lock().unwrap() = None;
    assert_eq!(s.start().await.status, 200);
}

// @spec DASH-HOST-HELPER-005, DASH-HOST-HELPER-006
#[tokio::test]
async fn a_stop_is_409_unless_the_helper_runs_and_otherwise_sends_sigterm_and_answers_once_the_process_ended()
 {
    let s = site(Setup::default()).await;
    let r = s.stop().await;
    assert_eq!(
        (r.status, json_of(&r)),
        (409, json!({"ok": false, "detail": NOT_RUNNING}))
    );
    assert_eq!(s.start().await.status, 200);
    let r = s
        .post("/helpers/desktop-audio/stop", true, "{\"force\":true}")
        .await;
    assert_eq!(
        (r.status, json_of(&r)),
        (200, json!({"ok": true, "state": "stopped"}))
    );
    assert_eq!(s.runner.signalled(), [HelperSignal::Term]);
    let e = s.entry().await;
    assert_eq!(e["state"], "stopped");
    assert!(e.get("pid").is_none() && e.get("startedAt").is_none());
    assert_eq!(
        (e["last"]["ok"].as_bool(), e["last"]["exitCode"].as_i64()),
        (Some(true), Some(0))
    );
    assert!(e["last"].get("signal").is_none());
    assert_eq!(s.stop().await.status, 409);
    // The end of a helper that was asked to stop is an info line, not a warning.
    assert!(
        s.lines(30)
            .iter()
            .any(|e| e["msg"] == "the desktop audio helper exited with code 0")
    );
    assert!(s.lines(40).is_empty(), "{:?}", s.lines(40));
}

// @spec DASH-HOST-HELPER-005, DASH-HOST-HELPER-002
#[tokio::test]
async fn a_helper_that_ignores_sigterm_is_stopping_meanwhile_and_is_killed_when_the_wait_is_over() {
    let s = site(Setup {
        stop_wait: Some(Duration::from_millis(400)),
        ..Setup::default()
    })
    .await;
    s.runner
        .ignore_term
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let pid = json_of(&s.start().await)["pid"].clone();
    let (stopped, meanwhile) = tokio::join!(s.stop(), async {
        let e = s.until_state("stopping").await;
        let (start, stop) = tokio::join!(s.start(), s.stop());
        (e, start, stop)
    });
    let (e, start, stop) = meanwhile;
    assert_eq!(e["pid"], pid, "a stopping helper still has its pid");
    assert!(e["startedAt"].is_u64());
    assert_eq!(start.status, 409, "no start while it stops");
    assert_eq!(json_of(&start)["detail"], ALREADY_RUNNING);
    assert_eq!(
        (stop.status, json_of(&stop)["detail"].as_str()),
        (409, Some(NOT_RUNNING))
    );
    assert_eq!(
        (stopped.status, json_of(&stopped)),
        (
            200,
            json!({"ok": true, "state": "stopped", "detail": KILLED})
        )
    );
    assert_eq!(KILLED, "the helper did not stop within 30 s and was killed");
    assert_eq!(
        s.runner.signalled(),
        [HelperSignal::Term, HelperSignal::Kill]
    );
    let last = s.entry().await["last"].clone();
    assert_eq!(
        (last["ok"].as_bool(), last["signal"].as_str()),
        (Some(false), Some("SIGKILL"))
    );
    assert!(last.get("exitCode").is_none());
}

// @spec DASH-HOST-HELPER-005
#[tokio::test(start_paused = true)]
async fn a_stop_waits_30_seconds_for_the_helper_before_it_kills_it() {
    let (h, runner, _dir, _feed) = alone(true, cohost_dashboard::helpers::STOP_WAIT);
    runner
        .ignore_term
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(matches!(h.start().await, Start::Started { .. }));
    let began = tokio::time::Instant::now();
    assert_eq!(h.stop().await, Stop::Stopped { killed: true });
    let waited = began.elapsed();
    assert!(
        waited >= Duration::from_secs(30) && waited < Duration::from_secs(33),
        "{waited:?}"
    );
    assert_eq!(runner.signalled(), [HelperSignal::Term, HelperSignal::Kill]);
}

// @spec DASH-HOST-HELPER-006, DASH-HOST-HELPER-007
#[tokio::test]
async fn a_helper_that_ends_by_itself_is_stopped_with_its_exit_and_last_lines_logged_and_never_started_again()
 {
    let s = site(Setup::default()).await;
    assert_eq!(s.start().await.status, 200);
    for i in 0..25 {
        s.runner.line(&format!("line {i}")).await;
    }
    s.runner.line("capture device not found: nope").await;
    s.runner.exit(code(3));
    let e = s.until_state("stopped").await;
    let last = &e["last"];
    assert_eq!(
        (last["ok"].as_bool(), last["exitCode"].as_i64()),
        (Some(false), Some(3))
    );
    assert!(last.get("signal").is_none());
    let detail = last["detail"].as_str().unwrap();
    let kept: Vec<&str> = detail.lines().collect();
    assert_eq!(kept.len(), TAIL_LINES, "the last 20 lines");
    assert_eq!(kept[0], "line 6");
    assert_eq!(kept[19], "capture device not found: nope");
    // Every line went through the dashboard's logger at info, in order.
    let logged: Vec<String> = s
        .lines(30)
        .iter()
        .filter_map(|e| e["msg"].as_str())
        .filter(|m| m.starts_with("desktop-audio | "))
        .map(str::to_string)
        .collect();
    assert_eq!(logged.len(), 26);
    assert_eq!(logged[0], "desktop-audio | line 0");
    assert_eq!(logged[25], "desktop-audio | capture device not found: nope");
    // The end is a warning with the detail.
    let warned = s.lines(40);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert_eq!(
        warned[0]["msg"],
        "the desktop audio helper exited with code 3"
    );
    assert_eq!(warned[0]["detail"], detail);
    // Nothing starts it again.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(s.runner.starts(), 1);
    assert_eq!(s.entry().await["state"], "stopped");
    // A helper ended by a signal names it.
    assert_eq!(s.start().await.status, 200);
    s.runner.exit(HelperExit {
        code: None,
        signal: Some("SIGSEGV".into()),
    });
    let e = s.until_state("stopped").await;
    assert_eq!(
        (e["last"]["ok"].as_bool(), e["last"]["signal"].as_str()),
        (Some(false), Some("SIGSEGV"))
    );
    assert!(
        e["last"].get("detail").is_none(),
        "a process that wrote nothing has no detail"
    );
}

// @spec DASH-HOST-HELPER-007
#[test]
fn the_kept_output_is_the_last_20_lines_and_at_most_4096_bytes_oldest_dropped_first() {
    let mut t = Tail::default();
    assert_eq!(t.text(), None);
    for i in 0..30 {
        t.push(&format!("l{i}"));
    }
    let text = t.text().unwrap();
    assert_eq!(text.lines().count(), 20);
    assert!(text.starts_with("l10\n") && text.ends_with("\nl29"));
    // Long lines: the bytes bound drops the oldest, and the whole never passes 4,096 bytes.
    let mut t = Tail::default();
    for c in ['a', 'b', 'c', 'd', 'e'] {
        t.push(&c.to_string().repeat(1000));
    }
    let text = t.text().unwrap();
    assert!(text.len() <= TAIL_BYTES, "{}", text.len());
    assert_eq!(text.lines().count(), 4);
    assert!(text.starts_with('b') && text.ends_with('e'));
    // One line longer than the bound is cut at a character boundary.
    let mut t = Tail::default();
    t.push(&"é".repeat(3000));
    let text = t.text().unwrap();
    assert!(text.len() <= TAIL_BYTES && text.chars().all(|c| c == 'é'));
}

// @spec DSRV-HLP-004
#[tokio::test]
async fn the_output_reader_reads_to_the_end_line_by_line_lossily_and_cuts_a_long_line() {
    let mut input: Vec<u8> = b"first\r\nsecond \xff\xfe bytes\n".to_vec();
    input.extend(std::iter::repeat_n(b'x', 5000));
    input.extend(b"\nlast without a newline");
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let reader = tokio::task::spawn_blocking(move || read_lines(&input[..], &tx));
    let mut lines = Vec::new();
    while let Some(l) = rx.recv().await {
        lines.push(l);
    }
    reader.await.unwrap();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0], "first");
    assert_eq!(lines[1], "second \u{fffd}\u{fffd} bytes");
    assert_eq!(lines[2], "x".repeat(4096));
    assert_eq!(lines[3], "last without a newline");
    // With nobody taking the lines it still reads to the end, so the child never blocks on a full pipe.
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    drop(rx);
    tokio::task::spawn_blocking(move || read_lines(&b"a\nb\nc\n"[..], &tx))
        .await
        .unwrap();
}

// ------------------------------------------------------------------------------------------------------------------ the feed

// @spec DASH-HOST-HELPER-009
#[tokio::test]
async fn a_connecting_client_is_sent_the_helpers_after_the_stack_and_every_change_is_pushed() {
    let s = site(Setup::default()).await;
    let mut ws = s.ws().await;
    let mut kinds = Vec::new();
    let first = loop {
        let m = next(&mut ws).await;
        kinds.push(m["type"].as_str().unwrap().to_string());
        if m["type"] == "helpers" {
            break m;
        }
    };
    assert_eq!(kinds, ["services", "stack", "helpers"]);
    assert_eq!(first["helpers"], json!([s.entry().await]));
    assert_eq!(first["helpers"][0]["state"], "stopped");
    // A start, a line-less exit and a stop each change the entry and are pushed.
    let pid = json_of(&s.start().await)["pid"].clone();
    let e = next_helpers(&mut ws, |e| e["state"] == "running").await;
    assert_eq!(e["pid"], pid);
    s.runner.exit(code(1));
    let e = next_helpers(&mut ws, |e| e["state"] == "stopped").await;
    assert_eq!(e["last"]["exitCode"], 1);
    assert_eq!(s.start().await.status, 200);
    next_helpers(&mut ws, |e| e["state"] == "running").await;
    s.runner
        .ignore_term
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let stop = tokio::spawn({
        let helpers = s.helpers().clone();
        async move { helpers.stop().await }
    });
    next_helpers(&mut ws, |e| e["state"] == "stopping").await;
    s.runner.exit(code(0));
    next_helpers(&mut ws, |e| {
        e["state"] == "stopped" && e["last"]["ok"] == true
    })
    .await;
    assert_eq!(stop.await.unwrap(), Stop::Stopped { killed: false });
    // A client that connects now is sent the latest.
    let mut late = s.ws().await;
    let e = next_helpers(&mut late, |_| true).await;
    assert_eq!(e, s.entry().await);
}

// @spec DASH-HOST-HELPER-009
#[tokio::test]
async fn a_redacted_socket_is_sent_no_helpers_message_at_its_connect_or_on_a_change() {
    use cohost_dashboard::feed::{Outbox, QUEUE_CAP};
    let s = site(Setup::default()).await;
    let feed = s.handle.as_ref().unwrap().feed();
    let kinds = |texts: Vec<String>| -> Vec<String> {
        texts
            .iter()
            .map(|t| {
                let v: Value = serde_json::from_str(t).unwrap();
                v["type"].as_str().unwrap().to_string()
            })
            .collect()
    };
    // A socket of the LAN listener or of a full surface bound beyond loopback is one the feed redacts.
    let redacted = Outbox::new(QUEUE_CAP);
    feed.connect(true, redacted.clone()).expect("the feed runs");
    let plain = Outbox::new(QUEUE_CAP);
    feed.connect(false, plain.clone()).expect("the feed runs");
    assert_eq!(kinds(redacted.drain()), ["services", "stack"]);
    assert_eq!(kinds(plain.drain()), ["services", "stack", "helpers"]);
    assert_eq!(s.start().await.status, 200);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if kinds(plain.drain()).iter().any(|k| k == "helpers") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the change is pushed to the socket that is not redacted");
    assert!(
        !kinds(redacted.drain()).iter().any(|k| k == "helpers"),
        "the change is not pushed to the redacted socket"
    );
    // The LAN listener's own socket: the snapshots, and the next message is not the helpers.
    let (mut lan, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{}/ws", s.lan))
        .await
        .unwrap();
    assert_eq!(next(&mut lan).await["type"], "services");
    assert_eq!(next(&mut lan).await["type"], "stack");
    s.runner.exit(code(0));
    let mut full = s.ws().await;
    next_helpers(&mut full, |e| e["state"] == "stopped").await;
    s.bus.event(
        "chat.message",
        r#"{"user":"a","text":"hi","platform":"twitch"}"#,
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let m = next(&mut lan).await;
            assert_ne!(m["type"], "helpers", "the LAN socket is sent no helpers");
            if m["type"] == "chat.message" {
                break;
            }
        }
    })
    .await
    .expect("the later event reaches the LAN socket");
}

// @spec DASH-HOST-HELPER-002, DASH-HOST-HELPER-009, DASH-HOST-HELPER-008, DSRV-RTE-045
#[tokio::test]
async fn a_save_of_the_desktop_audio_section_is_pushed_and_starts_stops_and_restarts_nothing() {
    let s = site(Setup::default()).await;
    assert_eq!(s.start().await.status, 200);
    let mut ws = s.ws().await;
    next_helpers(&mut ws, |e| e["state"] == "running").await;
    let auth = format!("Bearer {TOKEN}");
    let got = raw(
        s.port,
        "GET",
        "/config/desktop_audio",
        &[("Authorization", auth.as_str())],
        b"",
    )
    .await;
    assert_eq!(got.status, 200, "{}", got.text());
    let etag = json_of(&got)["etag"].clone();
    let body = json!({"etag": etag, "values": {"autostart": true, "device": "headset.monitor"}})
        .to_string();
    let put = raw(
        s.port,
        "PUT",
        "/config/desktop_audio",
        &[
            ("Authorization", auth.as_str()),
            ("content-type", "application/json"),
        ],
        body.as_bytes(),
    )
    .await;
    assert_eq!(put.status, 200, "{}", put.text());
    assert_eq!(
        json_of(&put)["restart"],
        json!([]),
        "no unit reads the section"
    );
    // The running helper keeps the device it was started with; autostart is the stored one.
    let e = next_helpers(&mut ws, |e| e["autostart"] == true).await;
    assert_eq!(
        (e["state"].as_str(), e["device"].as_str()),
        (Some("running"), Some(""))
    );
    // The stored device is carried beside it while the helper runs (DASH-HOST-HELPER-002).
    assert_eq!(e["storedDevice"], "headset.monitor");
    assert_eq!(s.runner.starts(), 1);
    assert_eq!(s.runner.signalled(), []);
    // Once it has stopped the entry shows the stored device, which the next start captures.
    assert_eq!(s.stop().await.status, 200);
    let e = next_helpers(&mut ws, |e| e["state"] == "stopped").await;
    assert_eq!(e["device"], "headset.monitor");
    assert_eq!(e["storedDevice"], "headset.monitor");
    assert_eq!(s.start().await.status, 200);
    assert_eq!(s.runner.last().args[7..], ["--device", "headset.monitor"]);
    // A save of the device alone while the helper runs changes `storedDevice` only, and is pushed.
    let got = raw(
        s.port,
        "GET",
        "/config/desktop_audio",
        &[("Authorization", auth.as_str())],
        b"",
    )
    .await;
    let etag = json_of(&got)["etag"].clone();
    let body = json!({"etag": etag, "values": {"device": "speakers.monitor"}}).to_string();
    let put = raw(
        s.port,
        "PUT",
        "/config/desktop_audio",
        &[
            ("Authorization", auth.as_str()),
            ("content-type", "application/json"),
        ],
        body.as_bytes(),
    )
    .await;
    assert_eq!(put.status, 200, "{}", put.text());
    let e = next_helpers(&mut ws, |e| e["storedDevice"] == "speakers.monitor").await;
    assert_eq!(
        (e["state"].as_str(), e["device"].as_str()),
        (Some("running"), Some("headset.monitor"))
    );
}

// ------------------------------------------------------------------------------------------------------------------ with the server

// @spec DASH-HOST-HELPER-008, DSRV-HLP-005
#[tokio::test]
async fn a_stored_autostart_starts_the_helper_once_the_server_listens_and_a_default_store_starts_none()
 {
    let s = site(Setup::default()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(s.runner.starts(), 0, "autostart is off by default");
    assert_eq!(s.entry().await["autostart"], false);

    let s = site(Setup {
        before: Some(Box::new(|st| {
            st.set_key("desktop_audio.autostart", &json!(true), &Default::default())
                .unwrap();
            st.set_key("desktop_audio.device", &json!("mon"), &Default::default())
                .unwrap();
        })),
        ..Setup::default()
    })
    .await;
    let e = s.until_state("running").await;
    assert_eq!(
        (e["autostart"].as_bool(), e["device"].as_str()),
        (Some(true), Some("mon"))
    );
    let seen = s.runner.last();
    assert_eq!(seen.args[0], "--key-stdin");
    assert_eq!(seen.args[7..], ["--device", "mon"]);
    assert_eq!(seen.stdin, format!("{}\n", s.key()).as_bytes());
    // It is not started again once it has ended.
    s.runner.exit(code(2));
    s.until_state("stopped").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(s.runner.starts(), 1);
}

// @spec DASH-HOST-HELPER-008
#[tokio::test]
async fn an_autostart_that_fails_or_is_refused_is_a_warning_and_a_last_and_the_server_starts_all_the_same()
 {
    let autostart: fn(&mut Store) = |st| {
        st.set_key("desktop_audio.autostart", &json!(true), &Default::default())
            .unwrap();
    };
    // The program cannot be started.
    let runner = FakeRunner::new();
    *runner.fail.lock().unwrap() = Some("Exec format error (os error 8)".into());
    let s = site(Setup {
        before: Some(Box::new(autostart)),
        runner: Some(runner),
        ..Setup::default()
    })
    .await;
    let mut e = s.entry().await;
    for _ in 0..500 {
        if e.get("last").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        e = s.entry().await;
    }
    assert_eq!(e["state"], "stopped");
    assert_eq!(
        (e["last"]["ok"].as_bool(), e["last"]["detail"].as_str()),
        (Some(false), Some("Exec format error (os error 8)"))
    );
    assert!(
        s.lines(40)
            .iter()
            .any(|l| l["detail"] == "Exec format error (os error 8)")
    );
    assert_eq!(raw(s.port, "GET", "/health", &[], b"").await.status, 200);

    // The program is not built: a refusal, recorded and warned of.
    let s = site(Setup {
        before: Some(Box::new(autostart)),
        unbuilt: true,
        ..Setup::default()
    })
    .await;
    let detail = format!(
        "the desktop audio helper is not built: {}",
        s.program.display()
    );
    let mut e = s.entry().await;
    for _ in 0..500 {
        if e.get("last").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        e = s.entry().await;
    }
    assert_eq!(e["state"], "unavailable");
    assert_eq!(
        (e["last"]["ok"].as_bool(), e["last"]["detail"].as_str()),
        (Some(false), Some(detail.as_str()))
    );
    let warned = s.lines(40);
    assert!(
        warned.iter().any(
            |l| l["msg"] == "the desktop audio helper was not started with the app"
                && l["detail"] == detail.as_str()
        ),
        "{warned:?}"
    );
    assert_eq!(s.runner.starts(), 0);
    assert_eq!(raw(s.port, "GET", "/health", &[], b"").await.status, 200);
}

// @spec DASH-HOST-HELPER-010, DSRV-HLP-006
#[tokio::test]
async fn stopping_the_server_stops_a_running_helper_before_the_bus_and_answers_only_once_it_was_reaped()
 {
    let mut s = site(Setup::default()).await;
    assert_eq!(s.start().await.status, 200);
    let handle = s.handle.take().unwrap();
    let helpers = handle.helpers().clone();
    handle.stop_hooks().await;
    handle.stop_teardown().await;
    assert_eq!(s.runner.signalled(), [HelperSignal::Term]);
    let e = helpers.list()[0].clone();
    assert_eq!(
        (e["state"].as_str(), e["last"]["exitCode"].as_i64()),
        (Some("stopped"), Some(0))
    );
    assert!(
        !s.bus.is_closed(),
        "the helper has ended before the bus is stopped"
    );
    handle.stop_bus().await;
    assert!(s.bus.is_closed());
    // No helper starts in a server that has stopped.
    assert!(matches!(
        helpers.start().await,
        Start::Refused { status: 503, .. }
    ));
    assert_eq!(s.runner.starts(), 1);
}

// @spec DASH-HOST-HELPER-010, DSRV-HLP-006
#[tokio::test(start_paused = true)]
async fn a_helper_that_ignores_sigterm_at_the_servers_stop_is_killed_after_5_seconds_and_waited_for()
 {
    let (h, runner, _dir, _feed) = alone(true, cohost_dashboard::helpers::STOP_WAIT);
    runner
        .ignore_term
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(matches!(h.start().await, Start::Started { .. }));
    let began = tokio::time::Instant::now();
    h.shutdown().await;
    let waited = began.elapsed();
    assert!(
        waited >= Duration::from_secs(5) && waited < Duration::from_secs(8),
        "{waited:?}"
    );
    assert_eq!(runner.signalled(), [HelperSignal::Term, HelperSignal::Kill]);
    let e = until_stopped(&h).await;
    assert_eq!(e["last"]["signal"], "SIGKILL");
    // With no helper running the stop has nothing to wait for.
    let began = tokio::time::Instant::now();
    h.shutdown().await;
    assert!(began.elapsed() < Duration::from_secs(1));
}

// @spec DSRV-HLP-006
#[tokio::test]
async fn a_handle_dropped_without_a_stop_kills_the_helper() {
    let mut s = site(Setup::default()).await;
    assert_eq!(s.start().await.status, 200);
    drop(s.handle.take());
    assert_eq!(s.runner.signalled(), [HelperSignal::Kill]);
}

// @spec DASH-SHELL-ACC-013
#[tokio::test]
async fn a_replaced_control_token_answers_helper_true_while_the_helper_runs_and_false_otherwise() {
    let s = site(Setup::default()).await;
    let generate = |token: String| {
        let port = s.port;
        async move {
            let auth = format!("Bearer {token}");
            let r = raw(
                port,
                "POST",
                "/access/token",
                &[
                    ("Authorization", auth.as_str()),
                    ("content-type", "application/json"),
                ],
                json!({"generate": true}).to_string().as_bytes(),
            )
            .await;
            assert_eq!(r.status, 200, "{}", r.text());
            json_of(&r)
        }
    };
    let first = generate(TOKEN.to_string()).await;
    assert_eq!(first["helper"], false);
    let token = first["token"].as_str().unwrap().to_string();
    let auth = format!("Bearer {token}");
    let started = raw(
        s.port,
        "POST",
        "/helpers/desktop-audio/start",
        &[("Authorization", auth.as_str())],
        b"",
    )
    .await;
    assert_eq!(started.status, 200, "{}", started.text());
    let second = generate(token).await;
    assert_eq!(second["helper"], true);
    // The running helper holds the replaced key: the next start is handed the new one.
    let old = String::from_utf8(s.runner.last().stdin).unwrap();
    assert_ne!(old.trim(), s.key());
}

// ------------------------------------------------------------------------------------------------------------------ the guards

fn around() -> Surroundings {
    Surroundings::of_process()
}

// @spec DSRV-HLP-002
#[test]
fn the_helpers_program_is_the_layouts_outside_a_test_run_and_only_a_named_one_under_the_temporary_directory_in_one()
 {
    let temp = std::env::temp_dir();
    let checkout = Path::new("/srv/cohost");
    let root = &Layout::Checkout {
        root: checkout.to_path_buf(),
    };
    // Outside a test run: the layout's helper, or the one named.
    assert_eq!(HELPER_PROGRAM, "target/release/cohost-desktop-audio");
    assert_eq!(
        helper_program(None, false, root, &temp, &around()).unwrap(),
        Some(checkout.join("target/release/cohost-desktop-audio"))
    );
    let installed = Layout::Installed {
        resources: PathBuf::from("/opt/cohost/usr/lib/cohost"),
        bin_dir: PathBuf::from("/opt/cohost/usr/bin"),
    };
    assert_eq!(
        helper_program(None, false, &installed, &temp, &around()).unwrap(),
        Some(PathBuf::from("/opt/cohost/usr/bin/cohost-desktop-audio"))
    );
    assert_eq!(
        helper_program(
            Some(Path::new("/opt/x/helper")),
            false,
            root,
            &temp,
            &around()
        )
        .unwrap(),
        Some(PathBuf::from("/opt/x/helper"))
    );
    // In a test run: no default, and a named program only under the temporary directory, built or not.
    assert_eq!(
        helper_program(None, true, root, &temp, &around()).unwrap(),
        None
    );
    let dir = tempfile::tempdir().unwrap();
    let named = dir.path().join("target/release/cohost-desktop-audio");
    assert_eq!(
        helper_program(Some(&named), true, root, &temp, &around()).unwrap(),
        Some(named.clone())
    );
    let checkout = around().checkout.expect("the checkout");
    for outside in [
        checkout.join(HELPER_PROGRAM),
        PathBuf::from("/usr/bin/true"),
        PathBuf::from("relative/helper"),
        dir.path().join("a/../../../usr/bin/true"),
    ] {
        let why = helper_program(Some(&outside), true, root, &temp, &around()).unwrap_err();
        assert!(why.contains("refused in a test run"), "{why}");
    }
    // A link under the temporary directory that leads out of it is followed.
    let link = dir.path().join("link");
    std::os::unix::fs::symlink("/usr/bin", &link).unwrap();
    assert!(helper_program(Some(&link.join("true")), true, root, &temp, &around()).is_err());
    // The binary names the program under its test root, and nothing outside a test run.
    assert_eq!(
        helper_program_from_env(Some("1".into()), Some("/tmp/r".into())),
        Some(PathBuf::from("/tmp/r/target/release/cohost-desktop-audio"))
    );
    assert_eq!(helper_program_from_env(None, Some("/tmp/r".into())), None);
    assert_eq!(
        helper_program_from_env(Some("".into()), Some("/tmp/r".into())),
        None
    );
    assert_eq!(helper_program_from_env(Some("1".into()), None), None);
}

// @spec DSRV-HLP-003
#[test]
fn the_real_runner_is_refused_unarmed_in_a_test_harness_and_in_a_test_run_for_a_program_outside_the_temporary_directory()
 {
    let temp = std::env::temp_dir();
    let dir = tempfile::tempdir().unwrap();
    let inside = dir.path().join("cohost-desktop-audio");
    let binary = Path::new("/work/target/release/cohost");
    let set: std::ffi::OsString = "1".into();
    let why = runner_refusal(false, binary, None, Some(&inside), &temp, &around()).unwrap_err();
    assert!(why.contains("not armed"), "{why}");
    for harness in [
        "/work/target/debug/deps/helpers-0123456789abcdef",
        "/work/target/debug/deps/cohost",
        "/elsewhere/out/helpers-0123456789abcdef",
    ] {
        let why = runner_refusal(
            true,
            Path::new(harness),
            None,
            Some(&inside),
            &temp,
            &around(),
        )
        .unwrap_err();
        assert!(
            why.contains("Rust test harness") && why.contains(harness),
            "{why}"
        );
    }
    // Armed, the real binary, no test environment: nothing is judged.
    assert_eq!(
        runner_refusal(
            true,
            binary,
            None,
            Some(Path::new("/srv/helper")),
            &temp,
            &around()
        ),
        Ok(None)
    );
    let empty: std::ffi::OsString = "".into();
    assert_eq!(
        runner_refusal(
            true,
            binary,
            Some(&empty),
            Some(Path::new("/srv/helper")),
            &temp,
            &around()
        ),
        Ok(None)
    );
    // In the test environment the program resolves under the temporary directory, links followed.
    let under = runner_refusal(true, binary, Some(&set), Some(&inside), &temp, &around()).unwrap();
    assert_eq!(under, Some(std::fs::canonicalize(&temp).unwrap()));
    let why = runner_refusal(
        true,
        binary,
        Some(&set),
        Some(Path::new("/usr/bin/true")),
        &temp,
        &around(),
    )
    .unwrap_err();
    assert!(
        why.contains("COHOST_TEST_ENV is set") && why.contains("/usr/bin/true"),
        "{why}"
    );
    let link = dir.path().join("out");
    std::os::unix::fs::symlink("/usr/bin", &link).unwrap();
    assert!(
        runner_refusal(
            true,
            binary,
            Some(&set),
            Some(&link.join("true")),
            &temp,
            &around()
        )
        .is_err()
    );
}

// @spec DSRV-HLP-003, DSRV-HLP-002
#[tokio::test]
async fn a_test_process_never_gets_the_real_runner_and_a_program_named_outside_the_temporary_directory_fails_the_start()
 {
    let options = |helpers: HelpersConfig| {
        let dir = tempfile::tempdir().unwrap();
        let (port, lan) = (free_port(), free_port());
        {
            let store = open_store_as(dir.path(), Some(TOKEN), true, Profile::Dashboard);
            let mut s = store.lock().unwrap();
            for (k, v) in [("dashboard.port", port), ("dashboard.lan_port", lan)] {
                s.set_key(k, &json!(v), &Default::default()).unwrap();
            }
        }
        let o = Options {
            flags: DashboardFlags::default(),
            data_dir: Some(dir.path().join("data")),
            key_file: Some(dir.path().join("key/master.key")),
            root: Some(dir.path().join("ws")),
            lan_host: Some("127.0.0.1".into()),
            timeouts: Default::default(),
            log: Log::Off,
            ui_dir: Some(dir.path().join("ui")),
            docs_dir: Some(dir.path().join("docs")),
            out: Arc::new(Capture::default()),
            feed: FeedConfig {
                bus: Some(FakeBus::new() as Arc<dyn BusPort>),
                ..FeedConfig::default()
            },
            clock: None,
            stack: None,
            withhold_unlock_line: false,
            app_handler: None,
            helpers: Some(helpers),
        };
        (o, dir, port)
    };
    // The real runner in this process, which nothing armed.
    let (o, dir, port) = options(HelpersConfig::process());
    let Err(StartError::Helpers(why)) = start(o).await else {
        panic!("the real runner was built in a test process");
    };
    assert!(why.contains("not armed"), "{why}");
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "nothing was bound"
    );
    drop(dir);
    // A scripted runner over a program outside the temporary directory.
    let runner = FakeRunner::new();
    let (o, _dir, _) = options(
        HelpersConfig::with_runner(Arc::new(Runner(runner.clone())))
            .at(Some(PathBuf::from("/usr/bin/true"))),
    );
    let Err(StartError::Helpers(why)) = start(o).await else {
        panic!("a program outside the temporary directory was accepted");
    };
    assert!(
        why.contains("/usr/bin/true") && why.contains("refused in a test run"),
        "{why}"
    );
    // A scripted runner with no program named: a test run resolves no default, and the helper is not configured.
    let (o, _dir, port) = options(HelpersConfig::with_runner(Arc::new(Runner(runner.clone()))));
    let handle = start(o).await.unwrap_or_else(|e| panic!("{e}"));
    let e = json_of(&raw(port, "GET", "/helpers", &[], b"").await)["helpers"][0].clone();
    assert_eq!(
        (e["state"].as_str(), e["detail"].as_str()),
        (Some("unavailable"), Some(NOT_CONFIGURED))
    );
    handle.stop().await;
}
