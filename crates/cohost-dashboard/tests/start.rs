//! The library's start path (DSRV-START-001 to -012, DSRV-PROC-002 to -004, DSRV-LOC-001, -002), ported from
//! `services/dashboard/test/recovery-start.test.ts`. Every location is in one fresh temporary directory per test and is named: this
//! test binary is a Rust test harness, so the start refuses every default location (DSRV-LOC-001). No test names the real stack: the
//! stack is none or the one whose refusal is tested, a signal is a `ShutdownTrigger`, and every secret is fake.
mod common;
mod recovery_site;
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::embed::RecoveryNotice;
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::logging::{LoggingSettings, Sink, SinkOptions, TerminalOut};
use cohost_dashboard::recovery::NoticeSink;
use cohost_dashboard::stack::StackConfig;
use cohost_dashboard::start::{
    Shutdown, ShutdownBounds, ShutdownTrigger, StartFailure, StartOptions, Started,
    shutdown_sequence, start_dashboard,
};
use cohost_dashboard::{Log, Options};
use cohost_store::recovery::list_backups;
use cohost_store::store::{Profile, Store};
use common::{TOKEN, free_port, open_store_as, raw};
use recovery_site::{Cause, Paths, auth, broken, json_of, raw_section};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedReceiver;

/// A terminal that wakes a waiter on every write: a test waits for a line instead of sleeping.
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

    /// The text once `want` holds of it; a test that never gets there fails after 30 s.
    async fn until(&self, want: impl Fn(&str) -> bool) -> String {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let n = self.changed.notified();
                tokio::pin!(n);
                n.as_mut().enable();
                let t = self.text();
                if want(&t) {
                    return t;
                }
                n.await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out; the text was: {}", self.text()))
    }

    fn entries(&self) -> Vec<Value> {
        self.text()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn messages(&self) -> Vec<String> {
        self.entries()
            .iter()
            .map(|e| e["msg"].as_str().unwrap_or("").to_string())
            .collect()
    }
}

struct Rig {
    paths: Paths,
    port: u16,
    root: PathBuf,
    /// The log, at the most verbose level, so a secrecy assertion reads every line the start can write.
    log: Arc<Watched>,
    /// Standard output as the start sees it: the unlock lines.
    out: Arc<Watched>,
}

/// The ports the rigs name are never one port twice, in one test or between tests running in parallel (the start was flaky when the kernel
/// handed out a port a dropped listener had just held).
// @spec DSRV-START-001
#[test]
fn the_ports_a_rig_names_are_never_handed_out_twice() {
    let ports: Vec<u16> = (0..400).map(|_| free_port()).collect();
    let distinct: std::collections::HashSet<u16> = ports.iter().copied().collect();
    assert_eq!(distinct.len(), ports.len(), "a port was handed out twice");
    assert!(!ports.contains(&0));
}

fn point_at_free_ports(s: &mut Store) -> u16 {
    let (port, lan) = (free_port(), free_port());
    for (k, v) in [("dashboard.port", port), ("dashboard.lan_port", lan)] {
        s.set_key(k, &json!(v), &Default::default()).unwrap();
    }
    port
}

fn rig_over(paths: Paths, port: u16) -> Rig {
    let root = paths.dir.path().join("ws");
    Rig {
        paths,
        port,
        root,
        log: Arc::default(),
        out: Arc::default(),
    }
}

/// A store the start can use, with a token and free ports.
fn usable() -> Rig {
    usable_with(true, |_| {})
}

fn usable_with(token: bool, before: impl FnOnce(&mut Store)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_as(dir.path(), token.then_some(TOKEN), true, Profile::Dashboard);
    let port = {
        let mut s = store.lock().unwrap();
        let port = point_at_free_ports(&mut s);
        before(&mut s);
        port
    };
    drop(store);
    rig_over(
        Paths {
            data: dir.path().join("data"),
            key: dir.path().join("key/master.key"),
            dir,
        },
        port,
    )
}

/// A store that `check_store` finds a problem with, on free ports.
fn damaged(cause: Cause, token: bool) -> Rig {
    let port = Arc::new(Mutex::new(0u16));
    let p = port.clone();
    let paths = broken(cause, token, move |s| {
        *p.lock().unwrap() = point_at_free_ports(s);
    });
    let port = *port.lock().unwrap();
    rig_over(paths, port)
}

fn quiet_notice() -> NoticeSink {
    NoticeSink {
        is_tty: false,
        write: Arc::new(|_| {}),
        warn: Arc::new(|_| {}),
    }
}

impl Rig {
    fn options(&self) -> Options {
        let sink = Sink::new(SinkOptions::new(
            "dashboard",
            LoggingSettings::from_section(Some(&json!({"terminal": "json", "level": "trace"}))),
            self.paths.dir.path().to_path_buf(),
            self.log.clone(),
        ));
        Options {
            flags: DashboardFlags::default(),
            data_dir: Some(self.paths.data.clone()),
            key_file: Some(self.paths.key.clone()),
            root: Some(self.root.clone()),
            lan_host: Some("127.0.0.1".into()),
            timeouts: Default::default(),
            log: Log::Dispatch(sink.dispatch()),
            ui_dir: Some(self.paths.dir.path().join("ui")),
            docs_dir: Some(self.paths.dir.path().join("docs")),
            out: self.out.clone(),
            // A port nothing listens on: no test here reaches a Redis.
            feed: FeedConfig {
                redis_url: Some("redis://127.0.0.1:1".into()),
                ..FeedConfig::default()
            },
            clock: None,
            stack: None,
            withhold_unlock_line: false,
            app_handler: None,
            helpers: None,
        }
    }

    fn start_options(&self) -> (StartOptions, ShutdownTrigger) {
        let (shutdown, trigger) = Shutdown::manual();
        (
            StartOptions {
                options: self.options(),
                env: Some(BTreeMap::new()),
                stack: None,
                shutdown: Some(shutdown),
                notice: Some(quiet_notice()),
                on_recovery: None,
            },
            trigger,
        )
    }

    /// The options of a start whose mode notices a test reads.
    fn start_told(
        &self,
    ) -> (
        StartOptions,
        ShutdownTrigger,
        UnboundedReceiver<RecoveryNotice>,
    ) {
        let (mut o, trigger) = self.start_options();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        o.on_recovery = Some(Arc::new(move |notice| {
            let _ = tx.send(notice);
        }));
        (o, trigger, rx)
    }

    async fn start(&self) -> Started {
        start_dashboard(self.start_options().0).await
    }

    fn db(&self) -> String {
        recovery_site::db_state(&self.paths.data)
    }

    fn fatals(&self) -> Vec<String> {
        self.log
            .entries()
            .iter()
            .filter(|e| e["level"] == 60)
            .map(|e| e["msg"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// Whether a listener can be bound on the stored port: nothing of the start is left holding it.
    fn port_is_free(&self) -> bool {
        std::net::TcpListener::bind(("127.0.0.1", self.port)).is_ok()
    }
}

type Set = fn(&mut Options, PathBuf);

/// The failure a start reported to its caller; the library names no exit status (DSRV-EMB-015), so a test asserts the report.
fn failed(s: Started) -> StartFailure {
    match s {
        Started::Failed(f) => f,
        Started::Stopped(signal) => panic!("the start was stopped (signal {signal:?})"),
        Started::Running(_) => panic!("the start ran normal operation"),
    }
}

/// The signal that ended a start that a shutdown stopped; none for a trigger.
fn stopped(s: Started) -> Option<cohost_dashboard::embed::Signal> {
    match s {
        Started::Stopped(signal) => signal,
        Started::Failed(f) => panic!("the start failed: {}", f.message),
        Started::Running(_) => panic!("the start ran normal operation"),
    }
}

// @spec DASH-SRV-HTTP-016, DSRV-START-001, DASH-SHELL-UNL-001
#[tokio::test]
async fn a_usable_store_starts_normal_operation_with_the_unlock_line_on_standard_output_and_not_in_the_log()
 {
    let rig = usable();
    let Started::Running(running) = rig.start().await else {
        panic!("the start ended: {}", rig.log.text());
    };
    assert_eq!(running.handle.full_addr().port(), rig.port);
    let out = rig.out.text();
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(
        out.starts_with("Unlock this browser: http://127.0.0.1:"),
        "{out}"
    );
    let nonce = out.trim().rsplit("?n=").next().unwrap_or("").to_string();
    assert!(!nonce.is_empty());
    assert!(!rig.log.text().contains(&nonce), "the link is in the log");
    assert!(
        rig.log
            .messages()
            .iter()
            .any(|m| m.starts_with("dashboard online: "))
    );
    running.handle.stop().await;
    assert!(rig.port_is_free());
}

// @spec DSRV-LOC-014
#[tokio::test]
async fn a_test_run_that_names_no_bus_and_no_redis_url_is_refused_before_anything_is_bound_by_the_library_and_by_the_start()
 {
    // The library's `start`.
    let rig = usable();
    let mut options = rig.options();
    options.feed = FeedConfig::default();
    match cohost_dashboard::start(options).await {
        Err(cohost_dashboard::StartError::Root(why)) => {
            assert!(why.contains("bus") && why.contains("not named"), "{why}");
        }
        Err(other) => panic!("another error: {other}"),
        Ok(handle) => {
            handle.stop().await;
            panic!("the server started with the default Redis address");
        }
    }
    assert!(rig.port_is_free(), "nothing was bound");
    // The start: a fatal line and status 1, before the store is touched.
    let rig = usable();
    let (mut o, _t) = rig.start_options();
    o.options.feed = FeedConfig::default();
    failed(start_dashboard(o).await);
    let fatals = rig.fatals();
    assert_eq!(fatals.len(), 1, "{fatals:?}");
    assert!(
        fatals[0].contains("bus") && fatals[0].contains("not named"),
        "{fatals:?}"
    );
    assert!(rig.port_is_free(), "nothing was bound");
    // A named Redis URL, or a named bus, is accepted: the other tests of this file start with the unreachable address.
}

// @spec DASH-SRV-CTRL-002, STORE-TOK-005, DSRV-START-002
#[tokio::test]
async fn a_control_token_in_the_environment_is_refused_with_nothing_bound_and_a_dot_env_file_is_ignored()
 {
    let rig = usable();
    let value = "s3cret-token-in-the-env-0123456789abcdef";
    let (mut o, _t) = rig.start_options();
    o.env = Some(BTreeMap::from([(
        "CONTROL_TOKEN".to_string(),
        value.to_string(),
    )]));
    failed(start_dashboard(o).await);
    let fatals = rig.fatals();
    assert_eq!(
        fatals,
        vec!["the dashboard cannot start: CONTROL_TOKEN is set in the environment: the control token belongs in your password manager and is set in the app; the settings store keeps only its verifier; unset it once the token is in your password manager".to_string()]
    );
    assert!(!rig.log.text().contains("s3cret"), "{}", rig.log.text());
    assert!(!rig.out.text().contains("s3cret"));
    assert!(rig.port_is_free(), "nothing was bound");

    // The same with the store damaged: refused before recovery mode binds.
    let rig = damaged(Cause::Invalid, true);
    let (mut o, _t) = rig.start_options();
    o.env = Some(BTreeMap::from([(
        "CONTROL_TOKEN".to_string(),
        value.to_string(),
    )]));
    failed(start_dashboard(o).await);
    assert!(rig.fatals()[0].contains("CONTROL_TOKEN is set in the environment"));
    assert!(
        !rig.log
            .messages()
            .iter()
            .any(|m| m.starts_with("config recovery mode"))
    );
    assert!(rig.port_is_free());
    assert_eq!(rig.out.text(), "", "no unlock line");

    // The same with a store that holds no verifier: refused before setup mode binds.
    let rig = usable_with(false, |_| {});
    let (mut o, _t) = rig.start_options();
    o.env = Some(BTreeMap::from([(
        "CONTROL_TOKEN".to_string(),
        value.to_string(),
    )]));
    failed(start_dashboard(o).await);
    assert!(rig.fatals()[0].contains("CONTROL_TOKEN is set in the environment"));
    assert!(!rig.log.messages().iter().any(|m| m == SETUP_MODE));
    assert!(rig.port_is_free());

    // A `.env` in the workspace root that defines one is read by nobody.
    let rig = usable();
    std::fs::create_dir_all(&rig.root).unwrap();
    std::fs::write(rig.root.join(".env"), format!("CONTROL_TOKEN={value}\n")).unwrap();
    let Started::Running(running) = rig.start().await else {
        panic!("{}", rig.log.text());
    };
    assert!(!rig.log.text().contains(value));
    running.handle.stop().await;
}

/// The warning setup mode logs when it starts (DASH-HOST-SETUP-001).
const SETUP_MODE: &str = "setup mode: no control token is set; finish setup in the app's window";

/// The owner's session of a start in setup mode or recovery mode: the cookie an app link of the mode's notice gives, and the
/// `Origin` its writes carry.
struct Owner {
    port: u16,
    cookie: String,
    origin: String,
}

impl Owner {
    /// Waits for the next notice of a mode and opens an app link of it.
    async fn of(rig: &Rig, told: &mut UnboundedReceiver<RecoveryNotice>) -> Owner {
        let notice = tokio::time::timeout(Duration::from_secs(30), told.recv())
            .await
            .expect("a notice within 30 s")
            .expect("the sender lives with the start");
        let unlocker = match notice {
            RecoveryNotice::Setup { unlocker, .. } | RecoveryNotice::Entered { unlocker, .. } => {
                unlocker
            }
            RecoveryNotice::Left | RecoveryNotice::Restarted { .. } => panic!("the mode was left"),
        };
        let link = unlocker.app_link().unwrap();
        let path = &link[link.find("/unlock").unwrap()..];
        let opened = raw(rig.port, "GET", path, &[], b"").await;
        assert_eq!(opened.status, 303, "{}", opened.text());
        let cookie = opened
            .all("set-cookie")
            .iter()
            .find(|c| c.starts_with("cohost_owner="))
            .map(|c| c.split(';').next().unwrap().to_string())
            .expect("the owner cookie");
        Owner {
            port: rig.port,
            cookie,
            origin: format!("http://127.0.0.1:{}", rig.port),
        }
    }

    async fn post(&self, path: &str, body: &Value) -> common::Resp {
        raw(
            self.port,
            "POST",
            path,
            &[
                ("content-type", "application/json"),
                ("cookie", &self.cookie),
                ("origin", &self.origin),
            ],
            body.to_string().as_bytes(),
        )
        .await
    }
}

/// Whether the control token passes the gate of the normal dashboard on `port`.
async fn token_unlocks(port: u16) -> bool {
    let a = auth();
    let r = raw(
        port,
        "POST",
        "/unlock/link",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert!(r.status == 200 || r.status == 401, "{}", r.text());
    r.status == 200
}

// @spec DASH-HOST-SETUP-001, DASH-HOST-SETUP-005, DASH-SRV-CTRL-002, DSRV-START-003, STORE-APP-002
#[tokio::test]
async fn a_usable_store_that_holds_no_token_verifier_starts_setup_mode_and_finishing_it_goes_on_to_normal_operation()
 {
    let rig = Arc::new(usable_with(false, |_| {}));
    let (start, _t, mut told) = rig.start_told();
    let running = tokio::spawn(start_dashboard(start));
    let owner = Owner::of(&rig, &mut told).await;
    assert_eq!(rig.fatals(), Vec::<String>::new(), "no refusal");
    let warned: Vec<Value> = warnings(&rig)
        .into_iter()
        .filter(|e| e["msg"] == SETUP_MODE)
        .collect();
    assert_eq!(warned.len(), 1, "{}", rig.log.text());
    assert_eq!(
        warned[0]["url"],
        json!(format!("http://127.0.0.1:{}", rig.port))
    );
    assert_eq!(rig.out.text(), "", "nothing is printed");
    let messages = rig.log.messages();
    assert!(
        !messages
            .iter()
            .any(|m| m.starts_with("dashboard online: ") || m.starts_with("config recovery mode")),
        "{messages:?}"
    );
    // The mode is not left before a token is set.
    assert_eq!(owner.post("/setup/finish", &json!({})).await.status, 409);
    assert!(!running.is_finished());
    let set = owner.post("/setup/token", &json!({"token": TOKEN})).await;
    assert_eq!(set.status, 200, "{}", set.text());
    let done = owner.post("/setup/finish", &json!({})).await;
    assert_eq!(done.status, 200, "{}", done.text());
    assert_eq!(json_of(&done), json!({"ok": true}));
    let Started::Running(running) = running.await.unwrap() else {
        panic!("{}", rig.log.text());
    };
    assert_eq!(
        running.handle.full_addr().port(),
        rig.port,
        "normal operation listens where setup mode did"
    );
    let messages = rig.log.messages();
    let finished = messages.iter().position(|m| m == "setup is finished");
    let online = messages
        .iter()
        .position(|m| m.starts_with("dashboard online: "));
    assert!(
        finished.is_some() && online.is_some() && finished < online,
        "{messages:?}"
    );
    assert!(token_unlocks(rig.port).await, "the token set in setup mode");
    assert!(!rig.log.text().contains(TOKEN) && !rig.out.text().contains(TOKEN));
    running.handle.stop().await;
}

// @spec STORE-APP-002, DASH-HOST-SETUP-001, DSRV-START-003
#[tokio::test]
async fn a_start_with_no_store_creates_and_seeds_one_and_runs_setup_mode_setting_no_token_of_its_own()
 {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let paths = Paths {
        data: dir.path().join("data"),
        key: dir.path().join("key/master.key"),
        dir,
    };
    let rig = Arc::new(rig_over(paths, port));
    // The seed examples of the repository, with the dashboard's ports moved off the defaults.
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config");
    let seed = rig.root.join("config");
    std::fs::create_dir_all(&seed).unwrap();
    for entry in std::fs::read_dir(&examples).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), seed.join(entry.file_name())).unwrap();
        }
    }
    let example = std::fs::read_to_string(seed.join("config.example.yaml")).unwrap();
    assert!(example.contains("\n  port: 3000 ") && example.contains("\n  lan_port: 3001 "));
    std::fs::write(
        seed.join("config.example.yaml"),
        example
            .replace("\n  port: 3000 ", &format!("\n  port: {port} "))
            .replace(
                "\n  lan_port: 3001 ",
                &format!("\n  lan_port: {} ", free_port()),
            ),
    )
    .unwrap();
    assert!(!rig.paths.data.exists() && !rig.paths.key.exists());

    let (start, trigger, mut told) = rig.start_told();
    let running = tokio::spawn(start_dashboard(start));
    let owner = Owner::of(&rig, &mut told).await;
    assert_eq!(rig.fatals(), Vec::<String>::new(), "{}", rig.log.text());
    assert!(rig.log.messages().iter().any(|m| m == SETUP_MODE));
    assert!(rig.paths.key.exists(), "the key file was made");
    let state = json_of(&raw(port, "GET", "/setup", &[("cookie", &owner.cookie)], b"").await);
    assert_eq!(
        state,
        json!({"active": true, "owner": true, "tokenSet": false}),
        "the start set no token of its own"
    );
    // Seeded: the stored port is the example's.
    let stored = json_of(&raw(port, "GET", "/recovery", &[], b"").await);
    assert_eq!(stored["active"], json!(false));
    assert_eq!(owner.post("/setup/finish", &json!({})).await.status, 409);
    trigger.fire();
    assert_eq!(stopped(running.await.unwrap()), None);
    let store = Store::open(&{
        let mut o = cohost_store::store::StoreOptions::new(&rig.paths.data);
        o.key_file = Some(rig.paths.key.clone());
        o.seed = false;
        o.create_key = false;
        o
    })
    .unwrap();
    assert!(!store.has_verifier().unwrap());
    assert_eq!(
        store.sections().unwrap()["dashboard"]["port"],
        json!(port),
        "the store was seeded from the examples"
    );
}

// @spec DASH-SRV-CTRL-002, DASH-HOST-RCV-028, DSRV-START-003, DSRV-START-004
#[tokio::test]
async fn a_broken_store_with_no_verifier_starts_recovery_mode_where_the_owner_alone_repairs_it_and_setup_mode_follows()
 {
    let rig = Arc::new(damaged(Cause::Invalid, false));
    let (start, trigger, mut told) = rig.start_told();
    let running = tokio::spawn(start_dashboard(start));
    let owner = Owner::of(&rig, &mut told).await;
    assert_eq!(rig.fatals(), Vec::<String>::new(), "no refusal");
    assert!(
        rig.log
            .messages()
            .iter()
            .any(|m| m.starts_with("config recovery mode"))
    );
    let state = json_of(&raw(rig.port, "GET", "/recovery", &[], b"").await);
    assert_eq!(state["gated"], json!(false));
    // No bearer can be checked, so none passes; the owner session does.
    let a = auth();
    let refused = raw(
        rig.port,
        "POST",
        "/recovery/reset-all",
        &[
            ("content-type", "application/json"),
            (a[0].0, a[0].1.as_str()),
        ],
        json!({"etag": state["etag"]}).to_string().as_bytes(),
    )
    .await;
    assert_eq!(refused.status, 409, "{}", refused.text());
    assert_eq!(
        json_of(&refused)["detail"],
        json!(cohost_dashboard::recovery::UNGATED_DETAIL)
    );
    let fixed = owner
        .post("/recovery/reset-all", &json!({"etag": state["etag"]}))
        .await;
    assert_eq!(fixed.status, 200, "{}", fixed.text());
    // The store can be used and still holds no verifier: setup mode, on the same port, with the same owner session.
    let _ = Owner::of(&rig, &mut told).await;
    assert!(rig.log.messages().iter().any(|m| m == SETUP_MODE));
    let state = json_of(&raw(rig.port, "GET", "/setup", &[("cookie", &owner.cookie)], b"").await);
    assert_eq!(
        state,
        json!({"active": true, "owner": true, "tokenSet": false})
    );
    assert_eq!(rig.fatals(), Vec::<String>::new());
    trigger.fire();
    assert_eq!(stopped(running.await.unwrap()), None);
    assert!(rig.port_is_free());
}

// @spec DASH-SRV-CTRL-002, DSRV-START-003, DSRV-START-004, DSRV-START-009
#[tokio::test]
async fn a_store_left_with_no_verifier_by_a_restore_of_an_older_backup_runs_setup_mode_when_recovery_mode_leaves()
 {
    let backup = Arc::new(Mutex::new(String::new()));
    let b = backup.clone();
    let port = Arc::new(Mutex::new(0u16));
    let p = port.clone();
    // A backup taken before the token was set, then the token and the ports.
    let paths = broken(Cause::Invalid, false, move |s| {
        let ports = point_at_free_ports(s);
        *p.lock().unwrap() = ports;
        *b.lock().unwrap() = s
            .backup(None)
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        s.set_token(cohost_store::token::NewToken::Given(TOKEN))
            .unwrap();
    });
    let port = *port.lock().unwrap();
    let rig = Arc::new(rig_over(paths, port));
    let (start, _t, mut told) = rig.start_told();
    let running = tokio::spawn(start_dashboard(start));
    let _ = Owner::of(&rig, &mut told).await;
    let name = backup.lock().unwrap().clone();
    let a = auth();
    let restored = raw(
        port,
        "POST",
        "/recovery/restore",
        &[
            ("content-type", "application/json"),
            (a[0].0, a[0].1.as_str()),
        ],
        json!({"backup": name}).to_string().as_bytes(),
    )
    .await;
    assert_eq!(restored.status, 200, "{}", restored.text());
    let owner = Owner::of(&rig, &mut told).await;
    assert_eq!(rig.fatals(), Vec::<String>::new(), "no refusal");
    assert!(rig.log.messages().iter().any(|m| m == SETUP_MODE));
    // The token of the store that was replaced opens nothing: setup mode checks no bearer.
    assert_eq!(
        raw(
            port,
            "POST",
            "/setup/finish",
            &[(a[0].0, a[0].1.as_str())],
            b"{}"
        )
        .await
        .status,
        403
    );
    let set = owner.post("/setup/token", &json!({"generate": true})).await;
    assert_eq!(set.status, 200, "{}", set.text());
    assert_eq!(owner.post("/setup/finish", &json!({})).await.status, 200);
    let Started::Running(running) = running.await.unwrap() else {
        panic!("{}", rig.log.text());
    };
    assert!(
        !token_unlocks(port).await,
        "the old token is not the one setup made"
    );
    let made = json_of(&set)["token"].as_str().unwrap().to_string();
    assert!(!rig.log.text().contains(&made) && !rig.out.text().contains(&made));
    running.handle.stop().await;
}

// @spec DASH-HOST-SETUP-010, DSRV-START-025, DSRV-START-010
#[tokio::test]
async fn a_shutdown_during_setup_mode_closes_the_listener_and_a_token_already_set_makes_the_next_start_a_normal_one()
 {
    let rig = Arc::new(usable_with(false, |_| {}));
    let (start, trigger, mut told) = rig.start_told();
    let running = tokio::spawn(start_dashboard(start));
    let owner = Owner::of(&rig, &mut told).await;
    let set = owner.post("/setup/token", &json!({"token": TOKEN})).await;
    assert_eq!(set.status, 200, "{}", set.text());
    // A connection held open is closed with the listener.
    let held = tokio::net::TcpStream::connect(("127.0.0.1", rig.port))
        .await
        .unwrap();
    trigger.fire();
    assert_eq!(stopped(running.await.unwrap()), None);
    drop(held);
    assert!(rig.port_is_free(), "the listener is closed");
    assert_eq!(rig.fatals(), Vec::<String>::new());

    let Started::Running(running) = rig.start().await else {
        panic!("{}", rig.log.text());
    };
    assert!(token_unlocks(rig.port).await);
    assert_eq!(
        rig.log
            .messages()
            .iter()
            .filter(|m| *m == SETUP_MODE)
            .count(),
        1,
        "the second start is a normal one"
    );
    running.handle.stop().await;
}

// @spec DSRV-START-025, DASH-HOST-SETUP-001
#[tokio::test]
async fn a_port_setup_mode_cannot_bind_is_a_fatal_line_that_reads_setup_and_a_failed_start() {
    let rig = usable_with(false, |_| {});
    let squatter = std::net::TcpListener::bind(("127.0.0.1", rig.port)).unwrap();
    let f = failed(rig.start().await);
    let fatals = rig.fatals();
    assert_eq!(fatals.len(), 1, "{fatals:?}");
    assert!(
        fatals[0].starts_with(&format!(
            "dashboard cannot listen on 127.0.0.1:{} (setup): ",
            rig.port
        )),
        "{}",
        fatals[0]
    );
    assert_eq!(f.message, fatals[0]);
    assert!(!fatals[0].contains("default port"));
    assert!(!rig.log.messages().iter().any(|m| m == SETUP_MODE));
    drop(squatter);
}

// @spec DASH-HOST-SETUP-005, DSRV-START-003, DSRV-START-004
#[tokio::test]
async fn a_store_that_fails_its_check_once_setup_is_finished_starts_recovery_mode_instead_of_normal_operation()
 {
    let rig = Arc::new(usable_with(false, |_| {}));
    let (start, trigger, mut told) = rig.start_told();
    let running = tokio::spawn(start_dashboard(start));
    let owner = Owner::of(&rig, &mut told).await;
    let set = owner.post("/setup/token", &json!({"token": TOKEN})).await;
    assert_eq!(set.status, 200, "{}", set.text());
    raw_section(&rig.paths.data, "llm", &json!({"temperature": 99}));
    let done = owner.post("/setup/finish", &json!({})).await;
    assert_eq!(done.status, 200, "{}", done.text());
    let _ = Owner::of(&rig, &mut told).await;
    let messages = rig.log.messages();
    let finished = messages.iter().position(|m| m == "setup is finished");
    let recovery = messages
        .iter()
        .position(|m| m.starts_with("config recovery mode"));
    assert!(
        finished.is_some() && recovery.is_some() && finished < recovery,
        "{messages:?}"
    );
    assert!(!messages.iter().any(|m| m.starts_with("dashboard online: ")));
    let state = json_of(&raw(rig.port, "GET", "/recovery", &[], b"").await);
    assert_eq!(state["active"], json!(true));
    assert_eq!(state["gated"], json!(true), "the token set in setup mode");
    trigger.fire();
    assert_eq!(stopped(running.await.unwrap()), None);
}

// @spec STORE-OUT-002, STORE-PROJ-006, DSRV-START-005, DSRV-START-018
#[tokio::test]
async fn a_reflection_outbox_present_at_start_is_applied_and_the_personality_projections_rewritten()
{
    let rig = usable();
    let current = {
        let s = open_store_as(rig.paths.dir.path(), None, false, Profile::Dashboard);
        s.lock().unwrap().personality().unwrap().unwrap_or_default()
    };
    let new = format!("{current}\n## Learned\n- likes tea\n");
    cohost_config::outbox::write_personality_outbox(&current, &new, &rig.paths.data).unwrap();
    let Started::Running(running) = rig.start().await else {
        panic!("{}", rig.log.text());
    };
    assert!(
        rig.log
            .messages()
            .contains(&"applied the reflection pass's personality block".to_string()),
        "{:?}",
        rig.log.messages()
    );
    running.handle.stop().await;
    let s = open_store_as(rig.paths.dir.path(), None, false, Profile::Dashboard);
    assert!(
        s.lock()
            .unwrap()
            .personality()
            .unwrap()
            .unwrap_or_default()
            .contains("likes tea")
    );
    assert!(
        !cohost_config::outbox::outbox_path(&rig.paths.data).exists(),
        "the outbox is gone"
    );
    let projections = rig.root.join("data/projections");
    let found: Vec<_> = std::fs::read_dir(&projections)
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!found.is_empty());
    for d in found {
        let text = std::fs::read_to_string(d.path().join("settings.json")).unwrap();
        assert!(text.contains("likes tea"), "{}", d.path().display());
    }

    // An outbox written against another personality is kept, with its message at `warn`.
    let rig = usable();
    cohost_config::outbox::write_personality_outbox(
        "not what is stored",
        "new text",
        &rig.paths.data,
    )
    .unwrap();
    let Started::Running(running) = rig.start().await else {
        panic!("{}", rig.log.text());
    };
    let warns: Vec<Value> = rig
        .log
        .entries()
        .into_iter()
        .filter(|e| e["level"] == 40)
        .collect();
    assert_eq!(warns.len(), 1, "{warns:?}");
    assert!(
        !rig.log
            .messages()
            .contains(&"applied the reflection pass's personality block".to_string())
    );
    running.handle.stop().await;
}

// @spec STORE-DB-008, DSRV-START-019
#[tokio::test]
async fn the_days_first_start_takes_a_backup_of_the_store_and_a_second_start_that_day_takes_none() {
    let rig = usable();
    assert!(list_backups(&rig.paths.data).is_empty());
    let Started::Running(first) = rig.start().await else {
        panic!("{}", rig.log.text());
    };
    first.handle.stop().await;
    let taken = list_backups(&rig.paths.data);
    assert_eq!(taken.len(), 1);
    let Started::Running(second) = rig.start().await else {
        panic!("{}", rig.log.text());
    };
    second.handle.stop().await;
    assert_eq!(list_backups(&rig.paths.data).len(), 1);
    assert_eq!(list_backups(&rig.paths.data)[0].name, taken[0].name);
}

// @spec DSRV-START-006, DSRV-START-007, DSRV-START-008, DSRV-START-010, DASH-SHELL-UNL-001, DASH-HOST-RCV-028
#[tokio::test]
async fn recovery_mode_writes_the_unlock_line_only_while_the_session_key_can_be_read_and_a_shutdown_leaves_it_with_status_0()
 {
    for (cause, lines) in [
        (Cause::Invalid, 1),
        (Cause::Newer, 0),
        (Cause::MissingKey, 0),
    ] {
        let rig = damaged(cause, true);
        let (o, trigger) = rig.start_options();
        let running = tokio::spawn(start_dashboard(o));
        let log = rig.log.until(|t| t.contains("config recovery mode")).await;
        let entries = rig.log.entries();
        let line = entries
            .iter()
            .find(|e| {
                e["msg"]
                    .as_str()
                    .is_some_and(|m| m.starts_with("config recovery mode"))
            })
            .unwrap();
        let url = format!("http://127.0.0.1:{}", rig.port);
        assert_eq!(line["level"], 50, "{log}");
        assert_eq!(line["url"], url);
        let msg = line["msg"].as_str().unwrap();
        let n = if cause == Cause::Invalid { 2 } else { 1 };
        let (text, plural) = match cause {
            Cause::Invalid => ("invalid settings", "s"),
            Cause::Newer => ("newer store", ""),
            _ => ("missing key", ""),
        };
        assert_eq!(
            msg,
            format!("config recovery mode: {text}, {n} problem{plural}; fix them at {url}")
        );
        assert_eq!(
            rig.out.text().lines().count(),
            lines,
            "{cause:?}: {}",
            rig.out.text()
        );
        if lines == 1 {
            assert!(
                rig.out
                    .text()
                    .starts_with("Unlock this browser: http://127.0.0.1:")
            );
            let nonce = rig
                .out
                .text()
                .trim()
                .rsplit("?n=")
                .next()
                .unwrap()
                .to_string();
            assert!(!rig.log.text().contains(&nonce), "the link is in the log");
        }
        // Every problem is logged first: `<cause>: <path: >message`.
        assert!(
            rig.log
                .messages()
                .iter()
                .any(|m| m.starts_with("settings: llm.")
                    || m.starts_with("newer: ")
                    || m.starts_with("key: ")),
            "{:?}",
            rig.log.messages()
        );
        trigger.fire();
        assert_eq!(stopped(running.await.unwrap()), None);
        assert!(
            rig.port_is_free(),
            "{cause:?}: the listener and its connections are closed"
        );
    }
}

/// Resets the two invalid keys of `Cause::Invalid` through recovery mode's listener, one request at a time.
async fn fix_invalid(port: u16) {
    let a = auth();
    for path in ["llm.retired_key", "llm.temperature"] {
        let state = json_of(&raw(port, "GET", "/recovery", &[], b"").await);
        let r = raw(
            port,
            "POST",
            "/recovery/reset",
            &[
                ("content-type", "application/json"),
                (a[0].0, a[0].1.as_str()),
            ],
            json!({"etag": state["etag"], "path": path})
                .to_string()
                .as_bytes(),
        )
        .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }
}

// @spec DSRV-START-004, DSRV-START-008, DSRV-START-009, DASH-HOST-RCV-001, DASH-HOST-RCV-011
#[tokio::test]
async fn invalid_settings_are_fixed_in_recovery_mode_and_the_start_goes_on_in_normal_operation() {
    let rig = Arc::new(damaged(Cause::Invalid, true));
    let (start, _t) = rig.start_options();
    let running = tokio::spawn(start_dashboard(start));
    rig.log.until(|t| t.contains("config recovery mode")).await;
    fix_invalid(rig.port).await;
    let Started::Running(running) = running.await.unwrap() else {
        panic!("{}", rig.log.text());
    };
    assert_eq!(
        rig.out.text().lines().count(),
        2,
        "one unlock line per mode: {}",
        rig.out.text()
    );
    let messages = rig.log.messages();
    let left = messages
        .iter()
        .position(|m| m.starts_with("config recovery: the settings store can be used"));
    let online = messages
        .iter()
        .position(|m| m.starts_with("dashboard online: "));
    assert!(
        left.is_some() && online.is_some() && left < online,
        "{messages:?}"
    );
    assert_eq!(
        running.handle.full_addr().port(),
        rig.port,
        "normal operation listens where recovery mode did"
    );
    running.handle.stop().await;
}

// @spec DSRV-START-006
#[tokio::test]
async fn a_port_recovery_mode_cannot_bind_is_a_fatal_line_and_status_1() {
    let rig = damaged(Cause::Invalid, true);
    let squatter = std::net::TcpListener::bind(("127.0.0.1", rig.port)).unwrap();
    failed(rig.start().await);
    let fatals = rig.fatals();
    assert_eq!(fatals.len(), 1, "{fatals:?}");
    assert!(
        fatals[0].starts_with(&format!(
            "dashboard cannot listen on 127.0.0.1:{} (config recovery): ",
            rig.port
        )),
        "{}",
        fatals[0]
    );
    assert!(
        !fatals[0].contains("default port"),
        "the port is the stored one"
    );
    assert_eq!(
        rig.out.text(),
        "",
        "no link for a listener that is not there"
    );
    drop(squatter);

    // A stored dashboard section that cannot be used leaves the default port, and the line says so. The default port is held here
    // while the start runs, so nothing of this test listens on it; when another program holds it the line is the same.
    let rig = damaged(Cause::Invalid, true);
    raw_section(&rig.paths.data, "dashboard", &json!({"port": "not a port"}));
    let _held = std::net::TcpListener::bind(("127.0.0.1", 3000));
    failed(rig.start().await);
    let fatals = rig.fatals();
    assert!(
        fatals[0].starts_with("dashboard cannot listen on 127.0.0.1:3000 (config recovery): ")
            && fatals[0].ends_with("; the stored dashboard section could not be used, so the default port 3000 was used: free that port"),
        "{}",
        fatals[0]
    );
}

// @spec DSRV-START-011, DSRV-STK-006
#[tokio::test]
async fn recovery_mode_builds_its_stop_from_the_named_stack_whose_refusals_apply_and_with_none_the_stop_fails()
 {
    // The real executor is refused in a process that is not armed, whatever the environment: the start ends before it binds.
    let rig = damaged(Cause::Invalid, true);
    let (mut o, _t) = rig.start_options();
    o.stack = Some(Arc::new(StackConfig::process));
    failed(start_dashboard(o).await);
    let fatals = rig.fatals();
    assert!(
        fatals[0].starts_with("the dashboard cannot start: ") && fatals[0].contains("not armed"),
        "{fatals:?}"
    );
    assert!(rig.port_is_free());
    assert_eq!(rig.out.text(), "");

    // With no stack named, the Stop fails with its detail, and no process runs.
    let rig = Arc::new(damaged(Cause::Invalid, true));
    let (o, trigger) = rig.start_options();
    let running = tokio::spawn(start_dashboard(o));
    rig.log.until(|t| t.contains("config recovery mode")).await;
    let a = auth();
    let stop = raw(
        rig.port,
        "POST",
        "/stack/stop",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert!(
        stop.text().contains("no stack is configured"),
        "{} {}",
        stop.status,
        stop.text()
    );
    trigger.fire();
    assert_eq!(stopped(running.await.unwrap()), None);
}

// @spec DSRV-PROC-004, DSRV-STK-006
#[tokio::test]
async fn a_start_that_fails_after_the_store_opened_is_logged_through_the_server_log_and_ends_with_status_1()
 {
    // A stack an unarmed process refuses ends normal operation's start: an error line `fatal` with the reason, nothing bound.
    let rig = usable();
    let (mut o, _t) = rig.start_options();
    o.stack = Some(Arc::new(StackConfig::process));
    failed(start_dashboard(o).await);
    let entries = rig.log.entries();
    let fatal = entries
        .iter()
        .find(|e| e["msg"] == "fatal")
        .expect("a `fatal` line");
    assert_eq!(fatal["level"], 50);
    assert!(
        fatal["err"].as_str().unwrap().contains("not armed"),
        "{fatal}"
    );
    assert!(rig.port_is_free());

    // A bind failure is a `fatal` line.
    let rig = usable();
    let squatter = std::net::TcpListener::bind(("127.0.0.1", rig.port)).unwrap();
    failed(rig.start().await);
    let fatals = rig.fatals();
    assert_eq!(fatals.len(), 1, "{fatals:?}");
    assert!(
        fatals[0].starts_with("dashboard cannot listen on "),
        "{}",
        fatals[0]
    );
    drop(squatter);
}

// @spec DSRV-PROC-002, DASH-SRV-HTTP-010
#[tokio::test]
async fn a_shutdown_after_a_normal_start_stops_the_server_and_answers_status_0() {
    let rig = usable();
    let (o, trigger) = rig.start_options();
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    let until = tokio::spawn(running.until_shutdown());
    assert!(!rig.port_is_free(), "listening");
    trigger.fire();
    assert_eq!(until.await.unwrap(), None);
    assert!(rig.port_is_free(), "the listener is closed");
}

// @spec DSRV-LOC-002, DSRV-LOC-019, DSRV-LOC-020
#[tokio::test]
async fn a_location_that_is_not_named_or_not_under_the_temporary_directory_ends_the_start_before_anything_is_touched()
 {
    let rig = usable();
    let before = rig.db();
    // Not named: the root.
    let (mut o, _t) = rig.start_options();
    o.options.root = None;
    failed(start_dashboard(o).await);
    let fatals = rig.fatals();
    assert!(
        fatals[0].contains("workspace root was not named")
            && fatals[0].contains("no default location"),
        "{fatals:?}"
    );
    // Named outside the temporary directory: the data directory and the key file, each on its own.
    for (what, set) in [
        (
            "data directory",
            (|o: &mut Options, p: PathBuf| o.data_dir = Some(p)) as Set,
        ),
        ("key file", |o, p| o.key_file = Some(p)),
        ("UI directory", |o, p| o.ui_dir = Some(p)),
    ] {
        let outside =
            PathBuf::from("/usr/share/cohost-start-test-never-made").join(what.replace(' ', "-"));
        let rig = usable();
        let (mut o, _t) = rig.start_options();
        set(&mut o.options, outside.clone());
        failed(start_dashboard(o).await);
        let fatals = rig.fatals();
        assert!(
            fatals[0].contains(what) && fatals[0].contains("temporary directory"),
            "{what}: {fatals:?}"
        );
        assert!(!outside.exists());
        assert!(rig.port_is_free());
        assert_eq!(rig.out.text(), "");
    }
    assert_eq!(rig.db(), before);
    assert!(!Path::new("/usr/share/cohost-start-test-never-made").exists());
    // Written on a sink that writes no file, when the process's own log is asked for: the refusal names no data directory to put one in.
    let rig = usable();
    let (mut o, _t) = rig.start_options();
    o.options.log = Log::Process;
    o.options.root = None;
    failed(start_dashboard(o).await);
    let line = rig.out.text();
    assert!(
        line.contains("the dashboard cannot start: ") && line.contains("workspace root"),
        "{line}"
    );
    assert!(!rig.paths.dir.path().join("logs").exists());
    assert!(!Path::new("/logs").exists());
}

/// A phase that counts its starts and never ends.
fn hung(count: &Arc<std::sync::atomic::AtomicUsize>) -> cohost_dashboard::bus::BoxFut<'static, ()> {
    let count = count.clone();
    Box::pin(async move {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::future::pending::<()>().await;
    })
}

/// A phase that ends at once, counting its start.
fn quick(
    count: &Arc<std::sync::atomic::AtomicUsize>,
) -> cohost_dashboard::bus::BoxFut<'static, ()> {
    let count = count.clone();
    Box::pin(async move {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    })
}

// @spec DSRV-PROC-005, DSRV-PROC-006, DSRV-PROC-007, DSRV-PROC-014
#[tokio::test(start_paused = true)]
async fn each_shutdown_phase_has_node_s_own_bound_so_a_hung_phase_takes_nothing_from_the_next() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (hooks, teardown, bus) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
    );
    let (shutdown, trigger) = Shutdown::manual();
    let mut shutdown = Some(shutdown);
    trigger.fire();
    let began = tokio::time::Instant::now();
    let code = shutdown_sequence(
        &mut shutdown,
        ShutdownBounds::node(),
        hung(&hooks),
        hung(&teardown),
        hung(&bus),
    )
    .await;
    assert_eq!(code, None);
    // 2 s for the hooks, 5 s for the teardown, 2 s for the bus: every phase ran, each to its own bound.
    assert_eq!(began.elapsed(), Duration::from_secs(9));
    assert_eq!(
        [&hooks, &teardown, &bus].map(|c| c.load(Ordering::SeqCst)),
        [1, 1, 1]
    );
    assert_eq!(ShutdownBounds::node().hooks, Duration::from_secs(2));
    assert_eq!(ShutdownBounds::node().teardown, Duration::from_secs(5));
    assert_eq!(ShutdownBounds::node().bus, Duration::from_secs(2));

    // A phase that ends early does not wait for its bound; the others still get all of theirs.
    let (hooks, teardown, bus) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
    );
    let (shutdown, trigger) = Shutdown::manual();
    let mut shutdown = Some(shutdown);
    trigger.fire();
    let began = tokio::time::Instant::now();
    shutdown_sequence(
        &mut shutdown,
        ShutdownBounds::node(),
        quick(&hooks),
        hung(&teardown),
        quick(&bus),
    )
    .await;
    assert_eq!(began.elapsed(), Duration::from_secs(5));
}

// @spec DSRV-PROC-008
#[tokio::test(start_paused = true)]
async fn a_second_signal_while_the_shutdown_runs_changes_nothing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (hooks, teardown, bus) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
    );
    let (shutdown, trigger) = Shutdown::manual();
    let mut shutdown = Some(shutdown);
    trigger.fire();
    let began = tokio::time::Instant::now();
    let signals = async {
        // Signals at 1 s, in the teardown at 3 s and during the bus at 8 s: none of them restarts, shortens or repeats a phase.
        for at in [1u64, 3, 8] {
            tokio::time::sleep_until(began + Duration::from_secs(at)).await;
            trigger.fire();
        }
    };
    let ended = shutdown_sequence(
        &mut shutdown,
        ShutdownBounds::node(),
        hung(&hooks),
        hung(&teardown),
        hung(&bus),
    );
    let (code, ()) = tokio::join!(ended, signals);
    assert_eq!(code, None);
    assert_eq!(began.elapsed(), Duration::from_secs(9));
    assert_eq!(
        [&hooks, &teardown, &bus].map(|c| c.load(Ordering::SeqCst)),
        [1, 1, 1]
    );
}

/// An executor whose `docker compose up` never ends and tells a test when it begins and when its future is dropped; every other command
/// answers at once with what a probe reads.
#[derive(Clone)]
struct Blocking {
    entered: Arc<Notify>,
    dropped: Arc<Mutex<std::sync::mpsc::Sender<()>>>,
}

struct Cut(Arc<Mutex<std::sync::mpsc::Sender<()>>>);

impl Drop for Cut {
    fn drop(&mut self) {
        let _ = self.0.lock().unwrap().send(());
    }
}

impl cohost_control::exec::Exec for Blocking {
    async fn exec(
        &self,
        _file: &str,
        args: &[String],
        _opts: &cohost_control::exec::ExecOptions,
    ) -> Result<cohost_control::exec::ExecOutput, cohost_control::exec::ExecError> {
        let has = |s: &str| args.iter().any(|a| a == s);
        let out = |s: &str| {
            Ok(cohost_control::exec::ExecOutput {
                stdout: s.to_string(),
                stderr: String::new(),
            })
        };
        if has("up") {
            let _cut = Cut(self.dropped.clone());
            self.entered.notify_one();
            std::future::pending::<()>().await;
        }
        if has("ps") {
            return out("[]");
        }
        out("")
    }
}

// @spec DSRV-PROC-003, DSRV-PROC-009
#[test]
fn a_lifecycle_action_still_running_at_shutdown_is_not_waited_for_and_the_shutdown_cuts_nothing() {
    let rig = usable();
    let (entered, (tx, dropped)) = (Arc::new(Notify::new()), std::sync::mpsc::channel());
    let script = Blocking {
        entered: entered.clone(),
        dropped: Arc::new(Mutex::new(tx)),
    };
    // The PATH holds one temporary directory with an inert `docker`: the scripted executor answers, nothing is run.
    let bin = rig.paths.dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let docker = bin.join("docker");
    std::fs::write(&docker, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&docker, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = bin.to_str().unwrap().to_string();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (mut o, trigger) = rig.start_options();
        o.stack = Some(Arc::new(move || {
            let mut c = StackConfig::with_exec(script.clone());
            c.env = Some([("PATH".to_string(), path.clone())].into());
            c
        }));
        let Started::Running(running) = start_dashboard(o).await else {
            panic!("{}", rig.log.text());
        };
        running.handle.stack().expect("a stack").probe().await;
        let port = rig.port;
        let headers = [
            ("Authorization", format!("Bearer {TOKEN}")),
            ("Content-Type", "application/json".to_string()),
        ];
        let request = tokio::spawn(async move {
            let h: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            raw(port, "POST", "/services/cortex/start", &h, br#"{"mode":"resume"}"#).await
        });
        let mut request = request;
        tokio::select! {
            () = entered.notified() => {}
            answered = &mut request => {
                let r = answered.unwrap();
                panic!("the request ended before its command began: {} {}", r.status, r.text());
            }
            () = tokio::time::sleep(Duration::from_secs(30)) => panic!("the lifecycle action never reached its command"),
        }
        trigger.fire();
        let began = std::time::Instant::now();
        let code = tokio::time::timeout(Duration::from_secs(30), running.until_shutdown())
            .await
            .expect("the shutdown waited for the running action");
        assert_eq!(code, None);
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "the shutdown took {:?}",
            began.elapsed()
        );
        // The listeners were closed, so the client is gone; the action is the server's own task and is not cancelled by that.
        drop(request);
        assert!(
            dropped.try_recv().is_err(),
            "nothing cut the command before the runtime ended"
        );
    });
    // The binary ends the process without dropping the runtime, so what still runs is not cut by the server's exit
    // (`start_binary.rs` runs that); here the runtime ends without waiting.
    runtime.shutdown_background();
}

// @spec DSRV-PROC-012
#[tokio::test]
async fn a_shutdown_asked_for_before_the_start_began_ends_it_with_status_0_before_anything_is_opened_written_or_bound()
 {
    for rig in [usable(), damaged(Cause::Invalid, true)] {
        let before = rig.db();
        let (o, trigger) = rig.start_options();
        trigger.fire();
        assert_eq!(stopped(start_dashboard(o).await), None);
        assert!(rig.port_is_free(), "nothing was bound");
        assert_eq!(rig.out.text(), "", "no unlock line");
        assert_eq!(rig.log.text(), "", "nothing was logged");
        assert_eq!(rig.db(), before, "the store was not touched");
        assert!(list_backups(&rig.paths.data).is_empty(), "no backup");
    }
}

// @spec DSRV-PROC-011
#[test]
fn a_panic_that_reaches_the_process_entry_ends_it_with_status_1_and_anything_else_keeps_its_status()
{
    use cohost_dashboard::start::run_to_status;
    assert_eq!(run_to_status(|| 0), 0);
    assert_eq!(run_to_status(|| 7), 7);
    assert_eq!(run_to_status(|| panic!("the panic of a test")), 1);
}

// @spec DSRV-PROC-013
#[tokio::test]
async fn a_store_that_cannot_be_checked_is_logged_at_error_as_fatal_with_the_error_and_ends_with_status_1()
 {
    let rig = usable();
    // The data directory is a file: nothing can be read from it.
    std::fs::remove_dir_all(&rig.paths.data).unwrap();
    std::fs::write(&rig.paths.data, "not a directory").unwrap();
    failed(rig.start().await);
    let entries = rig.log.entries();
    let fatal = entries
        .iter()
        .find(|e| e["msg"] == "fatal")
        .unwrap_or_else(|| panic!("a `fatal` line; the log was: {}", rig.log.text()));
    assert_eq!(fatal["level"], 50);
    assert!(
        fatal["err"].as_str().is_some_and(|e| !e.is_empty()),
        "{fatal}"
    );
    assert!(rig.port_is_free());
}

fn warnings(rig: &Rig) -> Vec<Value> {
    rig.log
        .entries()
        .into_iter()
        .filter(|e| e["level"] == 40)
        .collect()
}

// @spec DSRV-START-016
#[tokio::test]
async fn personality_projections_that_cannot_be_rewritten_are_a_warning_with_the_error_and_the_start_goes_on()
 {
    let rig = usable();
    let current = {
        let s = open_store_as(rig.paths.dir.path(), None, false, Profile::Dashboard);
        s.lock().unwrap().personality().unwrap().unwrap_or_default()
    };
    cohost_config::outbox::write_personality_outbox(
        &current,
        &format!("{current}\n## Learned\n- likes tea\n"),
        &rig.paths.data,
    )
    .unwrap();
    // A file where the workspace root's `data` directory belongs: the projections cannot be made under it.
    std::fs::create_dir_all(&rig.root).unwrap();
    std::fs::write(rig.root.join("data"), "not a directory").unwrap();
    let Started::Running(running) = rig.start().await else {
        panic!("{}", rig.log.text());
    };
    let warns = warnings(&rig);
    assert_eq!(warns.len(), 1, "{warns:?}");
    assert_eq!(
        warns[0]["msg"],
        "the personality projections could not be rewritten"
    );
    assert!(
        warns[0]["err"].as_str().is_some_and(|e| !e.is_empty()),
        "{}",
        warns[0]
    );
    assert!(
        rig.log
            .messages()
            .contains(&"applied the reflection pass's personality block".to_string())
    );
    running.handle.stop().await;
}

// @spec DSRV-START-017
#[tokio::test]
async fn a_backup_that_cannot_be_taken_is_a_warning_with_the_error_and_the_start_goes_on() {
    let rig = usable();
    // A file where the backups directory belongs.
    std::fs::write(rig.paths.data.join("store/backups"), "not a directory").unwrap();
    let Started::Running(running) = rig.start().await else {
        panic!("{}", rig.log.text());
    };
    let warns = warnings(&rig);
    assert_eq!(warns.len(), 1, "{warns:?}");
    assert_eq!(
        warns[0]["msg"],
        "the day's backup of the settings store could not be taken"
    );
    assert!(
        warns[0]["err"].as_str().is_some_and(|e| !e.is_empty()),
        "{}",
        warns[0]
    );
    running.handle.stop().await;
}

/// An executor whose `docker compose stop` waits until the test lets it go, and tells when it began.
#[derive(Clone)]
struct Holding {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

impl cohost_control::exec::Exec for Holding {
    async fn exec(
        &self,
        _file: &str,
        args: &[String],
        _opts: &cohost_control::exec::ExecOptions,
    ) -> Result<cohost_control::exec::ExecOutput, cohost_control::exec::ExecError> {
        if args.iter().any(|a| a == "stop") {
            self.entered.notify_one();
            self.release.notified().await;
        }
        Ok(cohost_control::exec::ExecOutput {
            stdout: String::new(),
            stderr: String::new(),
        })
    }
}

// @spec DSRV-START-012
#[tokio::test]
async fn recovery_modes_stop_holds_the_lifecycle_lock_in_data_under_the_workspace_root_while_it_runs_and_releases_it()
 {
    let rig = Arc::new(damaged(Cause::Invalid, true));
    let held = Holding {
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
    };
    let bin = rig.paths.dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let docker = bin.join("docker");
    std::fs::write(&docker, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&docker, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = bin.to_str().unwrap().to_string();
    let (mut o, trigger) = rig.start_options();
    let h = held.clone();
    o.stack = Some(Arc::new(move || {
        let mut c = StackConfig::with_exec(h.clone());
        c.env = Some([("PATH".to_string(), path.clone())].into());
        c
    }));
    let running = tokio::spawn(start_dashboard(o));
    rig.log.until(|t| t.contains("config recovery mode")).await;
    let lock = rig.root.join("data/control.lock");
    assert!(!lock.exists(), "no lock before the Stop");
    let a = auth();
    let port = rig.port;
    let stop = tokio::spawn(async move {
        raw(
            port,
            "POST",
            "/stack/stop",
            &[(a[0].0, a[0].1.as_str())],
            b"",
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(30), held.entered.notified())
        .await
        .expect("the Stop never ran its command");
    assert!(lock.exists(), "the Stop holds {}", lock.display());
    held.release.notify_one();
    let answered = stop.await.unwrap();
    assert_eq!(answered.status, 200, "{}", answered.text());
    assert!(!lock.exists(), "the lock is released when the Stop ends");
    trigger.fire();
    assert_eq!(stopped(running.await.unwrap()), None);
}

// @spec DSRV-LOC-006
#[tokio::test]
async fn the_server_in_a_process_that_is_not_armed_refuses_a_root_a_data_directory_or_a_key_file_that_is_not_named()
 {
    for (what, drop) in [
        (
            "workspace root",
            (|o: &mut Options| o.root = None) as fn(&mut Options),
        ),
        ("data directory", |o| o.data_dir = None),
        ("key file", |o| o.key_file = None),
    ] {
        let rig = usable();
        let mut options = rig.options();
        drop(&mut options);
        match cohost_dashboard::start(options).await {
            Err(cohost_dashboard::StartError::Root(why)) => {
                assert!(
                    why.contains(what) && why.contains("not named"),
                    "{what}: {why}"
                );
            }
            Err(other) => panic!("{what}: another error: {other}"),
            Ok(handle) => {
                handle.stop().await;
                panic!("{what}: the server started with a default location");
            }
        }
        assert!(rig.port_is_free(), "{what}: nothing was bound");
    }
}

/// The log entries whose message is one of the control setup's start lines.
fn control_lines(log: &Watched) -> Vec<Value> {
    log.entries()
        .into_iter()
        .filter(|e| {
            let m = e["msg"].as_str().unwrap_or("");
            m.starts_with("the dashboard is bound to a non-loopback address")
                || m.starts_with("--advanced: ")
                || m == "service control ready"
        })
        .collect()
}

const CLEARTEXT: &str = "the dashboard is bound to a non-loopback address: the control token and the session cookie travel in cleartext over plain HTTP; use it on a network you trust, or reach it through an SSH tunnel";

// @spec DASH-SRV-CTRL-003, DASH-SRV-CTRL-008
#[tokio::test]
async fn a_loopback_start_logs_only_the_service_control_ready_line_with_its_runtime_and_bind() {
    let rig = usable();
    let Started::Running(running) = rig.start().await else {
        panic!("the start ended: {}", rig.log.text());
    };
    let lines = control_lines(&rig.log);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["level"], 30);
    assert_eq!(lines[0]["runtime"], "compose");
    assert_eq!(lines[0]["bind"], "127.0.0.1");
    let keys: Vec<&str> = lines[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let at = |k: &str| keys.iter().position(|x| *x == k).unwrap();
    assert!(at("runtime") < at("bind"), "{keys:?}");
    // It comes before the line that says where the dashboard listens.
    let messages = rig.log.messages();
    let ready = messages.iter().position(|m| m == "service control ready");
    let online = messages
        .iter()
        .position(|m| m.starts_with("dashboard online: "));
    assert!(ready < online, "{messages:?}");
    running.handle.stop().await;
}

// @spec DASH-SRV-CTRL-003
#[tokio::test]
async fn a_non_loopback_host_logs_the_cleartext_warning_with_the_bind_before_the_ready_line() {
    let rig = usable();
    let (mut start, _t) = rig.start_options();
    start.options.flags.host = Some("0.0.0.0".into());
    let Started::Running(running) = start_dashboard(start).await else {
        panic!("the start ended: {}", rig.log.text());
    };
    let lines = control_lines(&rig.log);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["level"], 40);
    assert_eq!(lines[0]["msg"], CLEARTEXT);
    assert_eq!(lines[0]["bind"], "0.0.0.0");
    assert_eq!(lines[1]["msg"], "service control ready");
    assert_eq!(lines[1]["bind"], "0.0.0.0");
    running.handle.stop().await;
}

// @spec DASH-SRV-CTRL-008
#[tokio::test]
async fn the_advanced_flag_logs_its_warning_after_any_cleartext_warning_and_before_the_ready_line()
{
    let rig = usable();
    let (mut start, _t) = rig.start_options();
    start.options.flags.advanced = true;
    let Started::Running(running) = start_dashboard(start).await else {
        panic!("the start ended: {}", rig.log.text());
    };
    let lines = control_lines(&rig.log);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["level"], 40);
    assert_eq!(
        lines[0]["msg"],
        "--advanced: redis/postgres can be stopped from the dashboard"
    );
    assert!(lines[0].get("bind").is_none(), "{:?}", lines[0]);
    assert_eq!(lines[1]["msg"], "service control ready");
    running.handle.stop().await;

    let rig = usable();
    let (mut start, _t) = rig.start_options();
    start.options.flags.advanced = true;
    start.options.flags.host = Some("0.0.0.0".into());
    let Started::Running(running) = start_dashboard(start).await else {
        panic!("the start ended: {}", rig.log.text());
    };
    let msgs: Vec<Value> = control_lines(&rig.log)
        .iter()
        .map(|e| e["msg"].clone())
        .collect();
    assert_eq!(
        msgs,
        vec![
            json!(CLEARTEXT),
            json!("--advanced: redis/postgres can be stopped from the dashboard"),
            json!("service control ready"),
        ]
    );
    running.handle.stop().await;
}

// @spec DASH-SRV-CTRL-003, DASH-SRV-CTRL-008
#[tokio::test]
async fn config_recovery_mode_logs_none_of_the_control_setup_lines_and_normal_operation_logs_them_once()
 {
    let rig = Arc::new(damaged(Cause::Invalid, true));
    let (mut start, _t) = rig.start_options();
    start.options.flags.advanced = true;
    start.options.flags.host = Some("0.0.0.0".into());
    let running = tokio::spawn(start_dashboard(start));
    rig.log.until(|t| t.contains("config recovery mode")).await;
    assert_eq!(control_lines(&rig.log), Vec::<Value>::new());
    fix_invalid(rig.port).await;
    let Started::Running(running) = running.await.unwrap() else {
        panic!("{}", rig.log.text());
    };
    assert_eq!(control_lines(&rig.log).len(), 3);
    running.handle.stop().await;
}

/// The next notice of a start, within 30 s.
async fn next_notice(told: &mut UnboundedReceiver<RecoveryNotice>) -> RecoveryNotice {
    tokio::time::timeout(Duration::from_secs(30), told.recv())
        .await
        .expect("a notice within 30 s")
        .expect("the sender lives with the start")
}

// @spec DSRV-START-024, DSRV-EMB-026, DASH-SET-STORE-003, DSRV-OWN-001
#[tokio::test]
async fn a_restore_that_leaves_no_token_stops_normal_operation_and_runs_the_start_again_into_setup_mode_with_the_same_owner_key()
 {
    let rig = Arc::new(usable_with(false, |s| {
        // A backup older than the token.
        s.backup(None).unwrap();
        s.set_token(cohost_store::token::NewToken::Given(TOKEN))
            .unwrap();
    }));
    let (start, trigger, mut told) = rig.start_told();
    let Started::Running(running) = start_dashboard(start).await else {
        panic!("{}", rig.log.text());
    };
    // The owner session of the first normal mode, which the modes that follow must still accept.
    let link = running.handle.unlocker().app_link().unwrap();
    let opened = raw(
        rig.port,
        "GET",
        &link[link.find("/unlock").unwrap()..],
        &[],
        b"",
    )
    .await;
    let owner_cookie = opened
        .all("set-cookie")
        .iter()
        .find(|c| c.starts_with("cohost_owner="))
        .map(|c| c.split(';').next().unwrap().to_string())
        .expect("the owner cookie");
    let run = tokio::spawn(running.until_shutdown());
    let listed = json_of(&raw(rig.port, "GET", "/store", &[], b"").await);
    let name = listed["backups"]
        .as_array()
        .unwrap()
        .last()
        .expect("the backup taken before the token")["name"]
        .clone();
    let a = auth();
    let restored = raw(
        rig.port,
        "POST",
        "/store/restore",
        &[(a[0].0, a[0].1.as_str())],
        json!({"backup": name}).to_string().as_bytes(),
    )
    .await;
    assert_eq!(restored.status, 200, "{}", restored.text());
    assert_eq!(json_of(&restored)["again"], json!(true));
    // The caller is told of setup mode, as at a first start, on the same port.
    let RecoveryNotice::Setup { address, .. } = next_notice(&mut told).await else {
        panic!("setup mode was not told: {}", rig.log.text());
    };
    assert_eq!(address.port(), rig.port);
    let state = raw(rig.port, "GET", "/setup", &[("cookie", &owner_cookie)], b"").await;
    assert_eq!(
        json_of(&state),
        json!({"active": true, "owner": true, "tokenSet": false}),
        "the owner session of the first normal mode is the owner's in setup mode"
    );
    let messages = rig.log.messages();
    assert_eq!(
        messages
            .iter()
            .filter(|m| m.starts_with("dashboard online: "))
            .count(),
        1,
        "{messages:?}"
    );
    assert!(!run.is_finished(), "the run goes on in the same process");
    let origin = format!("http://127.0.0.1:{}", rig.port);
    let post = |path: &'static str, body: Value| {
        let (cookie, origin) = (owner_cookie.clone(), origin.clone());
        let port = rig.port;
        async move {
            raw(
                port,
                "POST",
                path,
                &[
                    ("content-type", "application/json"),
                    ("cookie", &cookie),
                    ("origin", &origin),
                ],
                body.to_string().as_bytes(),
            )
            .await
        }
    };
    let set = post("/setup/token", json!({"token": TOKEN})).await;
    assert_eq!(set.status, 200, "{}", set.text());
    let done = post("/setup/finish", json!({})).await;
    assert_eq!(done.status, 200, "{}", done.text());
    // Normal mode starts again: `Left`, then what the first start's handle gave.
    assert!(matches!(next_notice(&mut told).await, RecoveryNotice::Left));
    let RecoveryNotice::Restarted {
        address, unlocker, ..
    } = next_notice(&mut told).await
    else {
        panic!("the new normal mode was not told");
    };
    assert_eq!(address.port(), rig.port);
    assert!(token_unlocks(rig.port).await);
    assert!(unlocker.link().is_ok(), "the unlocker is the new server's");
    let control = raw(
        rig.port,
        "GET",
        "/services/control",
        &[("cookie", &owner_cookie)],
        b"",
    )
    .await;
    assert_eq!(
        json_of(&control)["owner"],
        json!(true),
        "the same owner key"
    );
    assert_eq!(rig.fatals(), Vec::<String>::new());
    trigger.fire();
    let ended = tokio::time::timeout(Duration::from_secs(30), run)
        .await
        .expect("the shutdown ends the run")
        .unwrap();
    assert_eq!(ended, None);
    assert!(rig.port_is_free());
}

// ------------------------------------------------------------------------------------------------------------------ the host helpers

/// The helpers of a start: a scripted runner over an empty file under the rig's temporary directory, which nothing executes.
fn scripted_helpers(
    rig: &Rig,
) -> (
    cohost_dashboard::helpers::HelpersConfig,
    Arc<common::fake_helper::FakeRunner>,
) {
    let runner = common::fake_helper::FakeRunner::new();
    let program = rig.paths.dir.path().join("cohost-desktop-audio");
    std::fs::write(&program, "never executed").unwrap();
    let config = cohost_dashboard::helpers::HelpersConfig::with_runner(Arc::new(
        common::fake_helper::Runner(runner.clone()),
    ))
    .at(Some(program));
    (config, runner)
}

// @spec DSRV-RTE-119, DASH-HOST-HELPER-008, DASH-HOST-HELPER-011
#[tokio::test]
async fn config_recovery_mode_serves_no_helper_route_and_starts_no_helper_even_with_autostart_stored()
 {
    let rig = damaged(Cause::Invalid, true);
    raw_section(
        &rig.paths.data,
        "desktop_audio",
        &json!({"autostart": true, "device": ""}),
    );
    let (mut o, trigger) = rig.start_options();
    let (helpers, runner) = scripted_helpers(&rig);
    o.options.helpers = Some(helpers);
    let running = tokio::spawn(start_dashboard(o));
    rig.log.until(|t| t.contains("config recovery mode")).await;
    let a = auth();
    let headers = [(a[0].0, a[0].1.as_str())];
    // What the recovery handler answers a request it does not serve.
    let unserved = raw(rig.port, "GET", "/no-such-route", &headers, b"").await;
    let unserved_post = raw(rig.port, "POST", "/no-such-route/start", &headers, b"").await;
    for (method, path) in [
        ("GET", "/helpers"),
        ("POST", "/helpers/desktop-audio/start"),
        ("POST", "/helpers/desktop-audio/stop"),
    ] {
        let r = raw(rig.port, method, path, &headers, b"").await;
        let like = if method == "GET" {
            &unserved
        } else {
            &unserved_post
        };
        assert_eq!(
            (r.status, r.text()),
            (like.status, like.text()),
            "{method} {path}"
        );
        assert_ne!(r.status, 200, "{method} {path}");
    }
    assert_eq!(runner.starts(), 0);
    trigger.fire();
    assert_eq!(stopped(running.await.unwrap()), None);
    assert_eq!(runner.starts(), 0);
}

// @spec DSRV-START-024, DSRV-HLP-006, DASH-HOST-HELPER-010
#[tokio::test]
async fn a_start_run_again_stops_a_running_helper_through_the_stop_phases_before_it_enters_the_next_mode()
 {
    let rig = Arc::new(usable_with(false, |s| {
        // A backup older than the token.
        s.backup(None).unwrap();
        s.set_token(cohost_store::token::NewToken::Given(TOKEN))
            .unwrap();
    }));
    let (mut start, trigger, mut told) = rig.start_told();
    let (helpers, runner) = scripted_helpers(&rig);
    start.options.helpers = Some(helpers);
    let Started::Running(running) = start_dashboard(start).await else {
        panic!("{}", rig.log.text());
    };
    let run = tokio::spawn(running.until_shutdown());
    let a = auth();
    let headers = [(a[0].0, a[0].1.as_str())];
    let started = raw(
        rig.port,
        "POST",
        "/helpers/desktop-audio/start",
        &headers,
        b"",
    )
    .await;
    assert_eq!(started.status, 200, "{}", started.text());
    let listed = json_of(&raw(rig.port, "GET", "/store", &[], b"").await);
    let name = listed["backups"].as_array().unwrap().last().unwrap()["name"].clone();
    let restored = raw(
        rig.port,
        "POST",
        "/store/restore",
        &headers,
        json!({"backup": name}).to_string().as_bytes(),
    )
    .await;
    assert_eq!(restored.status, 200, "{}", restored.text());
    assert_eq!(json_of(&restored)["again"], json!(true));
    // Setup mode is entered only after normal operation has stopped, and the helper with it.
    let RecoveryNotice::Setup { .. } = next_notice(&mut told).await else {
        panic!("setup mode was not told: {}", rig.log.text());
    };
    assert_eq!(
        runner.signalled(),
        [cohost_dashboard::helpers::HelperSignal::Term],
        "the helper was asked to stop as at any stop of the server"
    );
    assert!(
        rig.log
            .messages()
            .iter()
            .any(|m| m == "the desktop audio helper exited with code 0"),
        "{:?}",
        rig.log.messages()
    );
    // Setup mode serves no helper route and starts no helper.
    let r = raw(rig.port, "GET", "/helpers", &[], b"").await;
    assert_ne!(r.status, 200, "{}", r.text());
    assert_eq!(runner.starts(), 1);
    trigger.fire();
    let ended = tokio::time::timeout(Duration::from_secs(30), run)
        .await
        .expect("the shutdown ends the run")
        .unwrap();
    assert_eq!(ended, None);
    assert_eq!(runner.starts(), 1);
}

// @spec DSRV-HLP-002, DSRV-LOC-002
#[tokio::test]
async fn a_helper_program_named_outside_the_temporary_directory_ends_the_start_before_anything_is_touched()
 {
    let rig = usable();
    let before = rig.db();
    let (mut o, _trigger) = rig.start_options();
    let (helpers, runner) = scripted_helpers(&rig);
    o.options.helpers = Some(helpers.at(Some(PathBuf::from("/usr/bin/true"))));
    let failure = failed(start_dashboard(o).await);
    assert!(
        failure.message.contains("/usr/bin/true")
            && failure.message.contains("refused in a test run"),
        "{}",
        failure.message
    );
    assert_eq!(rig.fatals().len(), 1, "{:?}", rig.fatals());
    assert_eq!(rig.db(), before, "the store was not touched");
    assert!(rig.port_is_free());
    assert_eq!(runner.starts(), 0);
}
