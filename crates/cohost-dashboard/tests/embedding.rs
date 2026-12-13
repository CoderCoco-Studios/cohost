//! What the library offers the app that embeds it, first half (DSRV-EMB-001, -002, -006 to -010, -014 to -018, DSRV-PROC-004,
//! DSRV-PROC-012, DSRV-START-006, DSRV-START-010): the unlock line withheld, a fresh link asked for, every listener that cannot bind
//! reported, the notices of entering and leaving recovery mode, the end of a run with no exit status, and the reads of the stored port
//! and the data directory. Every location is in one fresh temporary directory per test and is named; a shutdown is a `ShutdownTrigger`
//! (the real signals are `embedding_signals.rs`'s); every secret is fake.
mod common;
mod recovery_site;
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::embed::{
    RecoveryNotice, StoredPortError, UnlockRefused, Unlocker, resolve_data_dir, stored_port,
};
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::listeners::Listener;
use cohost_dashboard::locations::Given;
use cohost_dashboard::logging::{LoggingSettings, Sink, SinkOptions, TerminalOut};
use cohost_dashboard::recovery::{Cause as Rc, NoticeSink};
use cohost_dashboard::start::{
    Shutdown, ShutdownTrigger, StartFailure, StartOptions, Started, start_dashboard,
};
use cohost_dashboard::{Log, Options};
use cohost_store::store::{Profile, Store};
use common::{TOKEN, free_port, open_store_as, raw};
use recovery_site::{Cause, Paths, broken, raw_section};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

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

    fn fatals(&self) -> Vec<String> {
        self.entries()
            .iter()
            .filter(|e| e["level"] == 60)
            .map(|e| e["msg"].as_str().unwrap_or("").to_string())
            .collect()
    }
}

struct Rig {
    paths: Paths,
    port: u16,
    lan_port: u16,
    root: PathBuf,
    log: Arc<Watched>,
    out: Arc<Watched>,
}

fn point_at_free_ports(s: &mut Store) -> (u16, u16) {
    let (port, lan) = (free_port(), free_port());
    for (k, v) in [("dashboard.port", port), ("dashboard.lan_port", lan)] {
        s.set_key(k, &json!(v), &Default::default()).unwrap();
    }
    (port, lan)
}

fn rig_over(paths: Paths, ports: (u16, u16)) -> Rig {
    let root = paths.dir.path().join("ws");
    Rig {
        paths,
        port: ports.0,
        lan_port: ports.1,
        root,
        log: Arc::default(),
        out: Arc::default(),
    }
}

/// A store the start can use, with a token and free ports.
fn usable() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_as(dir.path(), Some(TOKEN), true, Profile::Dashboard);
    let ports = point_at_free_ports(&mut store.lock().unwrap());
    drop(store);
    rig_over(
        Paths {
            data: dir.path().join("data"),
            key: dir.path().join("key/master.key"),
            dir,
        },
        ports,
    )
}

/// A store the start can use that holds no control token, on free ports: the start runs setup mode over it.
fn untokened() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_as(dir.path(), None, true, Profile::Dashboard);
    let ports = point_at_free_ports(&mut store.lock().unwrap());
    drop(store);
    rig_over(
        Paths {
            data: dir.path().join("data"),
            key: dir.path().join("key/master.key"),
            dir,
        },
        ports,
    )
}

/// A store that `check_store` finds a problem with, on free ports.
fn damaged(cause: Cause) -> Rig {
    let ports = Arc::new(Mutex::new((0u16, 0u16)));
    let p = ports.clone();
    let paths = broken(cause, true, move |s| {
        *p.lock().unwrap() = point_at_free_ports(s);
    });
    let ports = *ports.lock().unwrap();
    rig_over(paths, ports)
}

fn quiet_notice() -> NoticeSink {
    NoticeSink {
        is_tty: false,
        write: Arc::new(|_| {}),
        warn: Arc::new(|_| {}),
    }
}

/// What a notice found when it was told: whether the address it names accepted a connection.
#[derive(Debug)]
struct Told {
    notice: RecoveryNotice,
    reachable: bool,
}

struct Notices {
    rx: UnboundedReceiver<Told>,
}

impl Notices {
    async fn next(&mut self) -> Told {
        tokio::time::timeout(Duration::from_secs(30), self.rx.recv())
            .await
            .expect("a notice within 30 s")
            .expect("the notices' sender lives with the start")
    }

    /// Every notice told so far, none waited for.
    fn told(&mut self) -> Vec<Told> {
        let mut found = Vec::new();
        while let Ok(t) = self.rx.try_recv() {
            found.push(t);
        }
        found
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

    /// The options of a start whose notices a test reads, and the trigger that ends it.
    fn start_options(&self) -> (StartOptions, ShutdownTrigger, Notices) {
        let (shutdown, trigger) = Shutdown::manual();
        let (tx, rx) = unbounded_channel();
        let port = self.port;
        let o = StartOptions {
            options: self.options(),
            env: Some(BTreeMap::new()),
            stack: None,
            shutdown: Some(shutdown),
            notice: Some(quiet_notice()),
            on_recovery: Some(Arc::new(move |notice| {
                // Whether the address that a notice names accepts a connection at the moment the caller is told: the listener is bound.
                let address = match &notice {
                    RecoveryNotice::Entered { address, .. }
                    | RecoveryNotice::Setup { address, .. } => *address,
                    RecoveryNotice::Left => SocketAddr::from(([127, 0, 0, 1], port)),
                    RecoveryNotice::Restarted { address, .. } => *address,
                };
                let reachable = std::net::TcpStream::connect(address).is_ok();
                let _ = tx.send(Told { notice, reachable });
            })),
        };
        (o, trigger, Notices { rx })
    }

    fn given(&self) -> Given {
        let o = self.options();
        Given {
            root: o.root,
            data_dir: o.data_dir,
            key_file: o.key_file,
            ui_dir: o.ui_dir,
            docs_dir: o.docs_dir,
        }
    }

    fn port_is_free(&self) -> bool {
        std::net::TcpListener::bind(("127.0.0.1", self.port)).is_ok()
    }

    fn lan_port_is_free(&self) -> bool {
        std::net::TcpListener::bind(("127.0.0.1", self.lan_port)).is_ok()
    }

    fn db(&self) -> String {
        recovery_site::db_state(&self.paths.data)
    }
}

fn failed(s: Started) -> StartFailure {
    match s {
        Started::Failed(f) => f,
        Started::Stopped(signal) => panic!("the start was stopped (signal {signal:?})"),
        Started::Running(_) => panic!("the start ran normal operation"),
    }
}

fn stopped(s: Started) -> Option<cohost_dashboard::embed::Signal> {
    match s {
        Started::Stopped(signal) => signal,
        Started::Failed(f) => panic!("the start failed: {}", f.message),
        Started::Running(_) => panic!("the start ran normal operation"),
    }
}

async fn get(port: u16, path: &str) -> common::Resp {
    raw(port, "GET", path, &[], b"").await
}

fn path_of(link: &str) -> String {
    let (_, rest) = link.split_once("://").expect("a URL");
    format!("/{}", rest.split_once('/').expect("a path").1)
}

fn nonce_of(link: &str) -> String {
    link.rsplit("n=").next().unwrap().to_string()
}

/// Every file and directory under `dir`, recursively, with its size and modification time.
fn snapshot(dir: &Path) -> Vec<(String, u64, std::time::SystemTime)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, u64, std::time::SystemTime)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let m = e.metadata().unwrap();
            let name = e.path().strip_prefix(base).unwrap().display().to_string();
            out.push((name, m.len(), m.modified().unwrap()));
            if m.is_dir() {
                walk(base, &e.path(), out);
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-001

// @spec DSRV-EMB-001, DSRV-START-008
#[tokio::test]
async fn the_unlock_line_is_withheld_in_normal_mode_and_in_recovery_mode_and_written_without_the_option()
 {
    // Without the option the line is written (the control).
    let rig = usable();
    let (o, _t, _n) = rig.start_options();
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    assert_eq!(rig.out.text().lines().count(), 1, "{}", rig.out.text());
    running.handle.stop().await;

    // Normal mode with the option: nothing on standard output, nothing in the log.
    let rig = usable();
    let (mut o, _t, _n) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    assert_eq!(rig.out.text(), "");
    assert!(!rig.log.text().contains("/unlock?n="), "{}", rig.log.text());
    running.handle.stop().await;

    // Recovery mode with the option, in the one cause that writes a line without it.
    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, trigger, mut notices) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let running = tokio::spawn(start_dashboard(o));
    assert!(matches!(
        notices.next().await.notice,
        RecoveryNotice::Entered { .. }
    ));
    trigger.fire();
    stopped(running.await.unwrap());
    // Asserted once the mode has ended, so no line can still be on its way.
    assert_eq!(rig.out.text(), "");
    assert!(!rig.log.text().contains("/unlock?n="), "{}", rig.log.text());
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-023, -024

// @spec DSRV-EMB-023, DSRV-EMB-024
#[tokio::test]
async fn a_link_is_reported_redeemed_once_the_server_accepted_it_and_a_revoked_link_is_unusable_in_both_modes()
 {
    let rig = usable();
    let (mut o, _t, _n) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    let unlocker = running.handle.unlocker();
    let (used, revoked, untouched) = (
        unlocker.link().unwrap(),
        unlocker.link().unwrap(),
        unlocker.link().unwrap(),
    );
    assert!(!unlocker.redeemed(&used) && !unlocker.redeemed(&revoked));
    assert_eq!(get(rig.port, &path_of(&used)).await.status, 303);
    assert!(unlocker.redeemed(&used));
    assert!(!unlocker.redeemed(&untouched));
    assert!(!unlocker.redeemed("not a link"));
    unlocker.revoke(&revoked);
    assert!(!unlocker.redeemed(&revoked));
    let r = get(rig.port, &path_of(&revoked)).await;
    assert_ne!(r.status, 303);
    assert!(r.header("set-cookie").is_none());
    assert!(!unlocker.redeemed(&revoked));
    // A link already redeemed stays redeemed after a revoke; one never made here is not redeemed.
    unlocker.revoke(&used);
    assert!(unlocker.redeemed(&used));
    assert_eq!(get(rig.port, &path_of(&untouched)).await.status, 303);
    running.handle.stop().await;

    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, trigger, mut notices) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let running = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered { unlocker, .. } = notices.next().await.notice else {
        panic!("not an entry");
    };
    let (used, revoked) = (unlocker.link().unwrap(), unlocker.link().unwrap());
    assert_eq!(get(rig.port, &path_of(&used)).await.status, 303);
    assert!(unlocker.redeemed(&used));
    unlocker.revoke(&revoked);
    assert_ne!(get(rig.port, &path_of(&revoked)).await.status, 303);
    assert!(!unlocker.redeemed(&revoked));
    trigger.fire();
    let _ = running.await;
}

// @spec DSRV-EMB-023, DSRV-EMB-024
#[tokio::test]
async fn one_modes_unlocker_neither_reports_nor_revokes_the_other_modes_link() {
    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, _t, mut notices) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let starting = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered {
        unlocker: recovery, ..
    } = notices.next().await.notice
    else {
        panic!("not an entry");
    };
    let recovery_link = recovery.link().unwrap();
    fix_invalid(rig.port).await;
    let Started::Running(running) = starting.await.unwrap() else {
        panic!("{}", rig.log.text());
    };
    let normal = running.handle.unlocker();
    let normal_link = normal.link().unwrap();
    assert!(!normal.redeemed(&recovery_link) && !recovery.redeemed(&normal_link));
    // The other mode's revoke does nothing: the link still opens and is then reported by its own mode only.
    recovery.revoke(&normal_link);
    assert_eq!(get(rig.port, &path_of(&normal_link)).await.status, 303);
    assert!(normal.redeemed(&normal_link));
    assert!(!recovery.redeemed(&normal_link));
    running.handle.stop().await;
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-002

// @spec DSRV-EMB-002
#[tokio::test]
async fn a_fresh_unlock_link_is_made_on_request_in_both_modes_and_follows_the_nonce_rules() {
    let rig = usable();
    let (mut o, _t, _n) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    let first = running.handle.unlock_link().unwrap();
    let second = running.handle.unlock_link().unwrap();
    let prefix = format!("http://127.0.0.1:{}/unlock?n=", rig.port);
    assert!(first.starts_with(&prefix), "{first}");
    assert!(second.starts_with(&prefix), "{second}");
    assert_ne!(nonce_of(&first), nonce_of(&second), "a nonce each");
    // Consumed once: the link sets a session cookie and redirects; the same link again is the static page with no cookie.
    let used = get(rig.port, &path_of(&first)).await;
    assert_eq!(used.status, 303, "{}", used.text());
    assert!(used.header("set-cookie").is_some());
    let again = get(rig.port, &path_of(&first)).await;
    assert_ne!(again.status, 303);
    assert!(again.header("set-cookie").is_none());
    // The other link is still good, and the handle's `Unlocker` makes the same.
    let other = get(rig.port, &path_of(&second)).await;
    assert_eq!(other.status, 303);
    let unlocker: Unlocker = running.handle.unlocker();
    let third = unlocker.link().unwrap();
    assert!(third.starts_with(&prefix));
    assert_eq!(get(rig.port, &path_of(&third)).await.status, 303);
    running.handle.stop().await;

    // Recovery mode, while the session key can be read.
    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, trigger, mut notices) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let running = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered { unlocker, .. } = notices.next().await.notice else {
        panic!("not an entry");
    };
    let link = unlocker.link().unwrap();
    assert!(
        link.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{link}"
    );
    let used = get(rig.port, &path_of(&link)).await;
    assert_eq!(used.status, 303, "{}", used.text());
    assert!(used.header("set-cookie").is_some());
    assert_ne!(
        get(rig.port, &path_of(&link)).await.status,
        303,
        "once only"
    );
    assert_eq!(rig.out.text(), "", "nothing was printed");
    trigger.fire();
    stopped(running.await.unwrap());
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-014, -007

// @spec DSRV-EMB-014, DSRV-EMB-007
#[tokio::test]
async fn a_link_is_refused_and_none_made_while_no_session_can_be_made_and_the_notice_names_the_cause_and_address()
 {
    for (cause, named) in [
        // Not a damaged store: its stored port cannot be read, so recovery mode would listen on the default port, 3000, which is the
        // developer's own dashboard's.
        (Cause::Newer, Rc::Newer),
        (Cause::MissingKey, Rc::MissingKey),
    ] {
        let rig = Arc::new(damaged(cause));
        let (o, trigger, mut notices) = rig.start_options();
        let running = tokio::spawn(start_dashboard(o));
        let told = notices.next().await;
        assert!(
            told.reachable,
            "the listener was bound when the caller was told"
        );
        let RecoveryNotice::Entered {
            cause: got,
            address,
            unlocker,
        } = told.notice
        else {
            panic!("not an entry");
        };
        assert_eq!(got, named);
        assert_eq!(address, SocketAddr::from(([127, 0, 0, 1], rig.port)));
        match unlocker.link() {
            Err(UnlockRefused::NoSession(c)) => assert_eq!(c, named),
            other => panic!("{cause:?}: {other:?}"),
        }
        assert_eq!(rig.out.text(), "", "no line either");
        trigger.fire();
        stopped(running.await.unwrap());
    }
    // The cause the notice carries has the name the recovery page gives it.
    assert_eq!(Rc::Damaged.name(), "damaged-store");
    assert_eq!(Rc::Invalid.name(), "invalid-settings");
}

// @spec DSRV-EMB-007, DSRV-EMB-014
#[tokio::test]
async fn a_change_of_cause_while_in_recovery_mode_is_told_as_an_entry_and_the_same_unlocker_then_makes_links()
 {
    let rig = Arc::new(damaged(Cause::Invalid));
    // The settings are invalid and the key is gone: the first cause that applies is the key's.
    let key = std::fs::read(&rig.paths.key).unwrap();
    std::fs::remove_file(&rig.paths.key).unwrap();
    let (o, trigger, mut notices) = rig.start_options();
    let running = tokio::spawn(start_dashboard(o));
    let first = notices.next().await;
    let RecoveryNotice::Entered {
        cause, unlocker, ..
    } = first.notice
    else {
        panic!("not an entry");
    };
    assert_eq!(cause, Rc::MissingKey);
    assert!(matches!(unlocker.link(), Err(UnlockRefused::NoSession(_))));
    // A request while nothing changed tells nothing.
    assert_eq!(get(rig.port, "/recovery").await.status, 200);
    assert!(notices.told().is_empty());
    // The key comes back: the next look at the store finds the other cause.
    std::fs::write(&rig.paths.key, key).unwrap();
    std::fs::set_permissions(
        &rig.paths.key,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    let state = get(rig.port, "/recovery").await;
    assert_eq!(state.status, 200, "{}", state.text());
    let second = notices.next().await;
    assert!(second.reachable);
    let RecoveryNotice::Entered { cause, address, .. } = second.notice else {
        panic!("not an entry");
    };
    assert_eq!(cause, Rc::Invalid);
    assert_eq!(address, SocketAddr::from(([127, 0, 0, 1], rig.port)));
    // The link is refused only while no session can be made: the earlier unlocker follows the cause that holds now.
    let link = unlocker.link().unwrap();
    assert_eq!(get(rig.port, &path_of(&link)).await.status, 303);
    trigger.fire();
    stopped(running.await.unwrap());
}

// @spec DSRV-EMB-007, DSRV-EMB-002, DSRV-EMB-014
#[tokio::test]
async fn a_hook_that_asks_for_a_link_while_it_is_told_does_not_deadlock_and_sees_the_cause_that_holds()
 {
    let rig = Arc::new(damaged(Cause::Invalid));
    let key = std::fs::read(&rig.paths.key).unwrap();
    std::fs::remove_file(&rig.paths.key).unwrap();
    let (mut o, trigger, _n) = rig.start_options();
    let (tx, mut rx) = unbounded_channel();
    // The hook asks for a link inside the notice, for the first entry and for the one a change of cause makes.
    o.on_recovery = Some(Arc::new(move |notice| {
        if let RecoveryNotice::Entered {
            cause, unlocker, ..
        } = notice
        {
            let _ = tx.send((cause, unlocker.link()));
        }
    }));
    let running = tokio::spawn(start_dashboard(o));
    let (cause, link) = next_linked(&mut rx).await;
    assert_eq!(cause, Rc::MissingKey);
    assert!(matches!(link, Err(UnlockRefused::NoSession(_))), "{link:?}");
    std::fs::write(&rig.paths.key, key).unwrap();
    std::fs::set_permissions(
        &rig.paths.key,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(get(rig.port, "/recovery").await.status, 200);
    let (cause, link) = next_linked(&mut rx).await;
    assert_eq!(cause, Rc::Invalid);
    let link = link.expect("a link while the session key can be read");
    assert_eq!(get(rig.port, &path_of(&link)).await.status, 303);
    trigger.fire();
    stopped(running.await.unwrap());
}

async fn next_linked(
    rx: &mut UnboundedReceiver<(Rc, Result<String, UnlockRefused>)>,
) -> (Rc, Result<String, UnlockRefused>) {
    tokio::time::timeout(Duration::from_secs(30), rx.recv())
        .await
        .expect("the hook returned (no deadlock)")
        .unwrap()
}

/// Sends when it is dropped: the last copy of the hook it travels in is gone.
struct DropSignal(tokio::sync::mpsc::UnboundedSender<()>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// Wraps the notice hook of `o` so that a test can wait for every copy of it to be gone. The notice queue's own thread drops its copy
/// after the start returns, so the test waits on the signal instead of reading the state at once.
fn watch_the_hook(o: &mut StartOptions) -> UnboundedReceiver<()> {
    let (tx, rx) = unbounded_channel();
    let guard = DropSignal(tx);
    let inner = o.on_recovery.take().unwrap();
    o.on_recovery = Some(Arc::new(move |n| {
        let _alive = &guard;
        inner(n);
    }));
    rx
}

async fn hook_dropped(rx: &mut UnboundedReceiver<()>) {
    tokio::time::timeout(Duration::from_secs(30), rx.recv())
        .await
        .expect("the mode's state, and the hook it held, were dropped")
        .expect("the guard sent before it went");
}

// @spec DSRV-EMB-002, DSRV-EMB-014
#[tokio::test]
async fn a_link_asked_for_after_recovery_mode_was_left_or_stopped_is_refused_and_the_state_of_the_mode_is_dropped()
 {
    // Left: normal mode started.
    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, _t, mut notices) = rig.start_options();
    let mut dropped = watch_the_hook(&mut o);
    let starting = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered { unlocker, .. } = notices.next().await.notice else {
        panic!("not an entry");
    };
    assert!(unlocker.link().is_ok());
    fix_invalid(rig.port).await;
    {
        let Started::Running(running) = starting.await.unwrap() else {
            panic!("{}", rig.log.text());
        };
        assert_eq!(unlocker.link(), Err(UnlockRefused::Ended));
        running.handle.stop().await;
    }
    // Normal operation keeps the hook, to tell its caller of a start run again (DSRV-START-024); it goes with the run, and the mode
    // that was left holds no copy.
    hook_dropped(&mut dropped).await;

    // Stopped by a shutdown in recovery mode.
    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, trigger, mut notices) = rig.start_options();
    let mut dropped = watch_the_hook(&mut o);
    let starting = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered { unlocker, .. } = notices.next().await.notice else {
        panic!("not an entry");
    };
    trigger.fire();
    stopped(starting.await.unwrap());
    assert_eq!(unlocker.link(), Err(UnlockRefused::Ended));
    hook_dropped(&mut dropped).await;
}

// @spec DSRV-EMB-002
#[tokio::test]
async fn a_link_asked_for_after_normal_mode_stopped_is_refused() {
    let rig = usable();
    let (o, _t, _n) = rig.start_options();
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    let unlocker = running.handle.unlocker();
    assert!(unlocker.link().is_ok());
    running.handle.stop().await;
    assert_eq!(unlocker.link(), Err(UnlockRefused::Ended));
}

// @spec DSRV-EMB-001
#[tokio::test]
async fn no_nonce_is_issued_for_a_line_that_is_withheld_when_nothing_opens_it() {
    // Normal mode.
    let rig = usable();
    let (mut o, _t, _n) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    assert_eq!(running.handle.unlocker().unused_nonces(), 0);
    running.handle.unlock_link().unwrap();
    assert_eq!(running.handle.unlocker().unused_nonces(), 1);
    running.handle.stop().await;
    let rig = usable();
    let (o, _t, _n) = rig.start_options();
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    assert_eq!(
        running.handle.unlocker().unused_nonces(),
        1,
        "the line's own"
    );
    running.handle.stop().await;

    // Recovery mode.
    for (withhold, unused) in [(true, 0), (false, 1)] {
        let rig = Arc::new(damaged(Cause::Invalid));
        let (mut o, trigger, mut notices) = rig.start_options();
        o.options.withhold_unlock_line = withhold;
        let starting = tokio::spawn(start_dashboard(o));
        let RecoveryNotice::Entered { unlocker, .. } = notices.next().await.notice else {
            panic!("not an entry");
        };
        // The line is written after the notice, and the nonce with it: wait for the line when there is one.
        if !withhold {
            rig.out.until(|t| t.contains("/unlock?n=")).await;
        }
        assert_eq!(unlocker.unused_nonces(), unused, "withheld: {withhold}");
        trigger.fire();
        stopped(starting.await.unwrap());
    }
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-008

/// Fixes the two invalid keys of `Cause::Invalid` through recovery mode's listener.
async fn fix_invalid(port: u16) {
    let a = recovery_site::auth();
    for path in ["llm.retired_key", "llm.temperature"] {
        let state = recovery_site::json_of(&get(port, "/recovery").await);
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

// @spec DSRV-EMB-008, DSRV-EMB-007
#[tokio::test]
async fn the_caller_is_told_that_normal_mode_started_after_recovery_mode_once_its_listeners_are_bound_and_at_no_other_time()
 {
    // No recovery mode, no notice.
    let rig = usable();
    let (o, _t, mut notices) = rig.start_options();
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    assert!(notices.told().is_empty());
    running.handle.stop().await;

    // Entered, then left: the notice comes with the listeners bound.
    let rig = Arc::new(damaged(Cause::Invalid));
    let (o, _t, mut notices) = rig.start_options();
    let starting = tokio::spawn(start_dashboard(o));
    assert!(matches!(
        notices.next().await.notice,
        RecoveryNotice::Entered { .. }
    ));
    fix_invalid(rig.port).await;
    let Started::Running(running) = starting.await.unwrap() else {
        panic!("{}", rig.log.text());
    };
    // The notice is delivered from the library's own thread and may land after the start returns: wait for it.
    let left = notices.next().await;
    assert!(notices.told().is_empty(), "one notice and no more");
    assert!(left.reachable, "normal mode's listener was bound");
    assert!(matches!(left.notice, RecoveryNotice::Left), "{left:?}");
    running.handle.stop().await;

    // A normal mode that cannot bind after recovery mode is not left: the caller is told nothing more.
    let rig = Arc::new(damaged(Cause::Invalid));
    let (o, _t, mut notices) = rig.start_options();
    let squatter = std::net::TcpListener::bind(("127.0.0.1", rig.lan_port)).unwrap();
    let starting = tokio::spawn(start_dashboard(o));
    assert!(matches!(
        notices.next().await.notice,
        RecoveryNotice::Entered { .. }
    ));
    fix_invalid(rig.port).await;
    let f = failed(starting.await.unwrap());
    assert_eq!(f.listeners.len(), 1);
    assert!(notices.told().is_empty(), "no leave was told");
    drop(squatter);

    // A start stopped in recovery mode is not a leave either.
    let rig = Arc::new(damaged(Cause::Invalid));
    let (o, trigger, mut notices) = rig.start_options();
    let starting = tokio::spawn(start_dashboard(o));
    assert!(matches!(
        notices.next().await.notice,
        RecoveryNotice::Entered { .. }
    ));
    trigger.fire();
    stopped(starting.await.unwrap());
    assert!(notices.told().is_empty());
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-006, -016, -017

// @spec DSRV-EMB-006, DSRV-EMB-016, DSRV-EMB-017, DSRV-PROC-004
#[tokio::test]
async fn every_listener_that_cannot_bind_is_reported_with_its_port_and_cause_and_the_one_that_bound_is_released()
 {
    // The full surface alone.
    let rig = usable();
    let squatter = std::net::TcpListener::bind(("127.0.0.1", rig.port)).unwrap();
    let (o, _t, _n) = rig.start_options();
    let f = failed(start_dashboard(o).await);
    assert_eq!(f.listeners.len(), 1, "{f:?}");
    assert_eq!(f.listeners[0].port, rig.port);
    assert_eq!(f.listeners[0].label, Listener::FullSurface);
    assert!(!f.listeners[0].message.is_empty());
    assert!(
        rig.lan_port_is_free(),
        "the LAN listener that bound was released"
    );
    assert_eq!(rig.log.fatals().len(), 1, "{:?}", rig.log.fatals());
    assert!(
        rig.log.fatals()[0].starts_with(&format!(
            "dashboard cannot listen on 127.0.0.1:{} (full surface): ",
            rig.port
        )),
        "{:?}",
        rig.log.fatals()
    );
    assert_eq!(
        rig.out.text(),
        "",
        "no unlock line for a server that is not there"
    );
    drop(squatter);

    // The LAN listener alone: the full surface, which bound, is released.
    let rig = usable();
    let squatter = std::net::TcpListener::bind(("127.0.0.1", rig.lan_port)).unwrap();
    let (o, _t, _n) = rig.start_options();
    let f = failed(start_dashboard(o).await);
    assert_eq!(f.listeners.len(), 1, "{f:?}");
    assert_eq!(f.listeners[0].port, rig.lan_port);
    assert_eq!(f.listeners[0].label, Listener::Lan);
    assert!(
        rig.port_is_free(),
        "the full-surface listener that bound was released"
    );
    drop(squatter);

    // Both: the second is attempted whatever the first did, and each is reported.
    let rig = usable();
    let a = std::net::TcpListener::bind(("127.0.0.1", rig.port)).unwrap();
    let b = std::net::TcpListener::bind(("127.0.0.1", rig.lan_port)).unwrap();
    let (o, _t, _n) = rig.start_options();
    let f = failed(start_dashboard(o).await);
    let reported: Vec<(Listener, u16)> = f.listeners.iter().map(|l| (l.label, l.port)).collect();
    assert_eq!(
        reported,
        [
            (Listener::FullSurface, rig.port),
            (Listener::Lan, rig.lan_port)
        ],
        "{f:?}"
    );
    assert!(f.listeners.iter().all(|l| !l.message.is_empty()));
    assert_eq!(rig.log.fatals().len(), 2, "{:?}", rig.log.fatals());
    drop((a, b));
    assert!(rig.port_is_free() && rig.lan_port_is_free());
}

// @spec DSRV-EMB-006, DSRV-START-006, DSRV-PROC-004
#[tokio::test]
async fn the_listener_of_recovery_mode_that_cannot_bind_is_reported_with_its_port_and_cause() {
    let rig = damaged(Cause::Invalid);
    let squatter = std::net::TcpListener::bind(("127.0.0.1", rig.port)).unwrap();
    let (o, _t, mut notices) = rig.start_options();
    let f = failed(start_dashboard(o).await);
    assert_eq!(f.listeners.len(), 1, "{f:?}");
    assert_eq!(f.listeners[0].port, rig.port);
    assert_eq!(f.listeners[0].label, Listener::ConfigRecovery);
    assert!(!f.listeners[0].message.is_empty());
    assert_eq!(rig.log.fatals().len(), 1, "{:?}", rig.log.fatals());
    assert!(
        rig.log.fatals()[0].starts_with(&format!(
            "dashboard cannot listen on 127.0.0.1:{} (config recovery): ",
            rig.port
        )),
        "{:?}",
        rig.log.fatals()
    );
    assert!(notices.told().is_empty(), "recovery mode was not entered");
    drop(squatter);
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-009 (trigger), -015, DSRV-PROC-012, DSRV-START-010

// @spec DSRV-EMB-015, DSRV-PROC-012
#[tokio::test]
async fn a_shutdown_asked_for_before_the_start_began_ends_it_reporting_no_signal_and_decides_no_status()
 {
    for rig in [usable(), damaged(Cause::Invalid)] {
        let before = rig.db();
        let (o, trigger, mut notices) = rig.start_options();
        trigger.fire();
        assert_eq!(
            stopped(start_dashboard(o).await),
            None,
            "{}",
            rig.log.text()
        );
        assert!(
            rig.port_is_free() && rig.lan_port_is_free(),
            "nothing was bound"
        );
        assert_eq!(rig.out.text(), "");
        assert_eq!(rig.log.text(), "", "nothing was logged");
        assert_eq!(rig.db(), before, "the store was not touched");
        assert!(notices.told().is_empty());
    }
}

// @spec DSRV-EMB-015, DSRV-START-010
#[tokio::test]
async fn the_trigger_ends_recovery_mode_closing_its_listener_with_no_signal_and_no_status() {
    let rig = Arc::new(damaged(Cause::Invalid));
    let (o, trigger, mut notices) = rig.start_options();
    let starting = tokio::spawn(start_dashboard(o));
    assert!(matches!(
        notices.next().await.notice,
        RecoveryNotice::Entered { .. }
    ));
    trigger.fire();
    assert_eq!(stopped(starting.await.unwrap()), None);
    assert!(rig.port_is_free(), "the listener was closed");
}

// @spec DSRV-EMB-015
#[tokio::test]
async fn the_trigger_ends_normal_operation_reporting_no_signal_and_no_status() {
    let rig = usable();
    let (o, trigger, _n) = rig.start_options();
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    let until = tokio::spawn(running.until_shutdown());
    assert!(!rig.port_is_free(), "listening");
    trigger.fire();
    assert_eq!(until.await.unwrap(), None);
    assert!(rig.port_is_free(), "the listener is closed");
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-010, -018

// @spec DSRV-EMB-010
#[test]
fn the_stored_port_is_read_through_a_read_only_open_that_creates_and_changes_no_file() {
    // The snapshot is taken before anything has opened the store in this test: the store was built and every handle closed, so
    // no `-wal` or `-shm` file exists, and the read must not make one, not even for a moment (the directory's own time would show it).
    let rig = usable();
    let before = snapshot(&rig.paths.dir.path().join("data"));
    assert!(
        !before
            .iter()
            .any(|(n, ..)| n.ends_with("-wal") || n.ends_with("-shm")),
        "a cleanly closed store has no side file: {before:?}"
    );
    assert_eq!(stored_port(&rig.given()).unwrap(), rig.port);
    assert_eq!(stored_port(&rig.given()).unwrap(), rig.port);
    assert_eq!(
        snapshot(&rig.paths.dir.path().join("data")),
        before,
        "nothing was created or changed"
    );
    // A store that cannot be used otherwise (invalid settings) still has its stored port read.
    let rig = damaged(Cause::Invalid);
    let before = snapshot(&rig.paths.data);
    assert_eq!(stored_port(&rig.given()).unwrap(), rig.port);
    assert_eq!(snapshot(&rig.paths.data), before);
}

// @spec DSRV-EMB-010
#[test]
fn a_store_that_another_connection_holds_open_is_read_and_nothing_is_added() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_as(dir.path(), Some(TOKEN), true, Profile::Dashboard);
    let port = point_at_free_ports(&mut store.lock().unwrap()).0;
    // The writer stays open: its `-wal` and `-shm` files exist and hold the latest writes.
    let rig = rig_over(
        Paths {
            data: dir.path().join("data"),
            key: dir.path().join("key/master.key"),
            dir,
        },
        (port, 0),
    );
    let data = rig.paths.data.clone();
    let before = snapshot(&data);
    assert!(
        before.iter().any(|(n, ..)| n.ends_with("-wal")),
        "the open connection has a -wal file: {before:?}"
    );
    assert_eq!(stored_port(&rig.given()).unwrap(), port);
    let after = snapshot(&data);
    // The names and sizes are the same, and so is every time but the shared-memory file's, which SQLite's readers update in place.
    let names = |s: &[(String, u64, std::time::SystemTime)]| {
        s.iter()
            .map(|(n, l, _)| (n.clone(), *l))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&after), names(&before), "nothing was added");
    let stable = |s: Vec<(String, u64, std::time::SystemTime)>| {
        s.into_iter()
            .filter(|(n, ..)| !n.ends_with("-shm"))
            .collect::<Vec<_>>()
    };
    assert_eq!(stable(after), stable(before), "nothing was changed");
    drop(store);
}

// @spec DSRV-EMB-010
#[test]
fn a_store_that_cannot_be_read_is_reported_and_no_default_port_is_decided() {
    // No store at all.
    let rig = usable();
    std::fs::remove_dir_all(&rig.paths.data).unwrap();
    match stored_port(&rig.given()) {
        Err(StoredPortError::Unreadable(why)) => assert!(!why.is_empty()),
        other => panic!("{other:?}"),
    }
    assert!(!rig.paths.data.exists(), "nothing was created");
    // A damaged store.
    let rig = damaged(Cause::Damaged);
    assert!(matches!(
        stored_port(&rig.given()),
        Err(StoredPortError::Unreadable(_))
    ));
    // A store with no stored port, and one whose port is not a port.
    let rig = usable();
    raw_section(&rig.paths.data, "dashboard", &Value::Null);
    assert!(matches!(
        stored_port(&rig.given()),
        Err(StoredPortError::Unreadable(_))
    ));
    raw_section(&rig.paths.data, "dashboard", &json!({"port": "not a port"}));
    assert!(matches!(
        stored_port(&rig.given()),
        Err(StoredPortError::Unreadable(_))
    ));
    raw_section(&rig.paths.data, "dashboard", &json!({"port": 70000}));
    assert!(matches!(
        stored_port(&rig.given()),
        Err(StoredPortError::Unreadable(_))
    ));
}

// @spec DSRV-EMB-010
#[test]
fn the_stored_port_is_the_one_the_start_would_bind_so_an_invalid_dashboard_section_has_none() {
    let rig = usable();
    // A valid section: its port is the one both modes bind.
    raw_section(&rig.paths.data, "dashboard", &json!({"port": 4321}));
    assert_eq!(stored_port(&rig.given()).unwrap(), 4321);
    // The same port in a section that fails the schema (a scheme in an allowed host name): recovery mode listens on the schema default,
    // so the stored port is not the one the start binds and is reported as unreadable.
    raw_section(
        &rig.paths.data,
        "dashboard",
        &json!({"port": 4321, "allowed_hosts": ["http://bad"]}),
    );
    assert!(matches!(
        stored_port(&rig.given()),
        Err(StoredPortError::Unreadable(_))
    ));
    // The port and the LAN port may not be one port (the schema's rule), which is also a section that fails.
    raw_section(
        &rig.paths.data,
        "dashboard",
        &json!({"port": 4321, "lan_port": 4321}),
    );
    assert!(matches!(
        stored_port(&rig.given()),
        Err(StoredPortError::Unreadable(_))
    ));
}

// @spec DSRV-EMB-010, DSRV-EMB-018
#[test]
fn the_locations_are_resolved_as_the_start_resolves_them() {
    let rig = usable();
    // Outside the temporary directory, in a test run: refused, whatever the store.
    let mut given = rig.given();
    given.data_dir = Some(PathBuf::from(
        "/usr/share/cohost-embedding-test-never-made/data",
    ));
    match stored_port(&given) {
        Err(StoredPortError::Location(why)) => {
            assert!(why.contains("temporary directory"), "{why}")
        }
        other => panic!("{other:?}"),
    }
    match resolve_data_dir(&given) {
        Err(why) => assert!(why.0.contains("temporary directory"), "{}", why.0),
        Ok(d) => panic!("{}", d.display()),
    }
    assert!(!Path::new("/usr/share/cohost-embedding-test-never-made").exists());
}

// @spec DSRV-EMB-018
#[test]
fn the_data_directory_the_start_resolves_is_offered_and_an_unnamed_one_in_a_test_run_resolves_none()
{
    let rig = usable();
    assert_eq!(resolve_data_dir(&rig.given()).unwrap(), rig.paths.data);
    let mut given = rig.given();
    given.data_dir = None;
    let refused = resolve_data_dir(&given).unwrap_err();
    assert!(
        refused.0.contains("data directory") && refused.0.contains("not named"),
        "{}",
        refused.0
    );
    assert!(matches!(
        stored_port(&given),
        Err(StoredPortError::Location(_))
    ));
}

// @spec DSRV-EMB-007, DSRV-EMB-008
#[tokio::test(flavor = "current_thread")]
async fn a_hook_that_waits_for_a_request_to_the_recovery_listener_does_not_deadlock() {
    use std::io::{Read, Write};
    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, trigger, _n) = rig.start_options();
    let (tx, mut rx) = unbounded_channel();
    let port = rig.port;
    // The hook blocks its thread on an answer of the listener it was told of, and keeps the caller waiting for it.
    o.on_recovery = Some(Arc::new(move |notice| {
        let told = match notice {
            RecoveryNotice::Entered { .. } => {
                let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
                c.write_all(
                    b"GET /recovery HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
                let mut answer = String::new();
                c.read_to_string(&mut answer).unwrap();
                answer.lines().next().unwrap_or("").to_string()
            }
            RecoveryNotice::Setup { .. } => "setup".into(),
            RecoveryNotice::Left => "left".into(),
            RecoveryNotice::Restarted { .. } => "restarted".into(),
        };
        let _ = tx.send(told);
    }));
    let running = tokio::spawn(start_dashboard(o));
    let status = tokio::time::timeout(Duration::from_secs(30), rx.recv())
        .await
        .expect("the hook was answered")
        .unwrap();
    assert!(status.contains("200"), "{status}");
    // The recovery listener answers other requests meanwhile and the mode ends as usual.
    assert_eq!(get(rig.port, "/recovery").await.status, 200);
    trigger.fire();
    stopped(running.await.unwrap());
}

// @spec DSRV-START-008
#[tokio::test]
async fn invalid_settings_together_with_a_second_cause_and_a_damaged_store_write_no_unlock_line() {
    // Invalid settings and a missing key: the key is the first cause that applies, and no line is written.
    let rig = Arc::new(damaged(Cause::Invalid));
    std::fs::remove_file(&rig.paths.key).unwrap();
    let (o, trigger, mut notices) = rig.start_options();
    let running = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered { cause, .. } = notices.next().await.notice else {
        panic!("not an entry");
    };
    assert_eq!(cause, Rc::MissingKey);
    trigger.fire();
    stopped(running.await.unwrap());
    assert_eq!(rig.out.text(), "");
    assert!(!rig.log.text().contains("?n="), "{}", rig.log.text());

    // A damaged store: a store with no id, so the store is damaged while its address can still be read (the stored
    // port is the test's own, not the default one).
    let rig = Arc::new(damaged(Cause::Invalid));
    let db = rusqlite::Connection::open(cohost_store::paths::store_file(&rig.paths.data)).unwrap();
    db.execute("DELETE FROM meta WHERE key = 'store_id'", [])
        .unwrap();
    drop(db);
    let (o, trigger, mut notices) = rig.start_options();
    let running = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered { cause, address, .. } = notices.next().await.notice else {
        panic!("not an entry");
    };
    assert_eq!(cause, Rc::Damaged);
    assert_eq!(address.port(), rig.port, "the port is the stored one");
    trigger.fire();
    stopped(running.await.unwrap());
    assert_eq!(rig.out.text(), "");
    assert!(!rig.log.text().contains("?n="), "{}", rig.log.text());
}

// @spec DSRV-EMB-001
#[tokio::test]
async fn the_locked_line_of_the_log_does_not_point_at_a_link_in_the_terminal_when_the_line_is_withheld()
 {
    let say = |t: &str| t.contains("the dashboard is locked");
    let rig = usable();
    let (mut o, _t, _n) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    let withheld: Vec<String> = rig
        .log
        .entries()
        .iter()
        .filter_map(|e| e["msg"].as_str().map(String::from))
        .filter(|m| say(m))
        .collect();
    assert_eq!(withheld.len(), 1, "{withheld:?}");
    assert!(
        !withheld[0].contains("printed in this terminal"),
        "{withheld:?}"
    );
    running.handle.stop().await;
    // The line, when it is written, is the one that has always been.
    let rig = usable();
    let (o, _t, _n) = rig.start_options();
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    assert!(rig.log.text().contains(
        "the dashboard is locked: open the unlock link printed in this terminal, or paste the control token from your password manager when the page asks"
    ));
    running.handle.stop().await;
}

/// A handler that answers every request 200 with the path it was given.
fn echo_path() -> cohost_dashboard::embed::AppHandler {
    Arc::new(|req| {
        Box::pin(async move {
            cohost_dashboard::embed::AppResponse {
                status: axum::http::StatusCode::OK,
                headers: Default::default(),
                body: req.path.into_bytes(),
            }
        })
    })
}

// @spec DSRV-EMB-003, DSRV-EMB-004, DSRV-EMB-005
#[tokio::test]
async fn a_handler_in_the_options_is_given_the_paths_under_app_on_the_full_surface_only_and_no_handler_is_404()
 {
    for handler in [Some(echo_path()), None] {
        let rig = usable();
        let (mut o, _t, _n) = rig.start_options();
        o.options.app_handler = handler.clone();
        let Started::Running(running) = start_dashboard(o).await else {
            panic!("{}", rig.log.text());
        };
        let r = get(rig.port, "/app/identity").await;
        match handler {
            Some(_) => assert_eq!((r.status, r.text().as_str()), (200, "/app/identity")),
            None => assert_eq!(r.status, 404),
        }
        assert_eq!(get(rig.lan_port, "/app/identity").await.status, 404);
        running.handle.stop().await;
    }
}

// @spec DSRV-EMB-013, DSRV-RTE-117
#[tokio::test]
async fn a_handler_in_the_options_is_given_the_paths_under_app_in_recovery_mode_too() {
    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, trigger, mut notices) = rig.start_options();
    o.options.app_handler = Some(echo_path());
    let starting = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered { .. } = notices.next().await.notice else {
        panic!("not an entry");
    };
    let r = get(rig.port, "/app/identity").await;
    assert_eq!((r.status, r.text().as_str()), (200, "/app/identity"));
    assert_eq!(get(rig.port, "/anything").await.status, 503);
    trigger.fire();
    stopped(starting.await.unwrap());
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-025, DSRV-OWN-001

/// The owner cookie among the cookies an answer sets, as a `Cookie` header value.
fn owner_of(r: &common::Resp) -> Option<String> {
    r.all("set-cookie")
        .iter()
        .find(|c| c.starts_with("cohost_owner="))
        .map(|c| c.split(';').next().unwrap().to_string())
}

/// Whether `GET /services/control` says the request that carries `cookie` is the owner's.
async fn is_owner(port: u16, cookie: &str) -> bool {
    let r = raw(port, "GET", "/services/control", &[("cookie", cookie)], b"").await;
    assert_eq!(r.status, 200, "{}", r.text());
    recovery_site::json_of(&r)["owner"] == json!(true)
}

// @spec DSRV-EMB-025, DSRV-EMB-023, DSRV-EMB-024, DASH-SHELL-OWN-002
#[tokio::test]
async fn an_app_link_is_made_on_request_in_normal_mode_and_is_redeemed_by_the_owner_cookie() {
    let rig = usable();
    let (mut o, _t, _n) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let Started::Running(running) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    let unlocker = running.handle.unlocker();
    let link = running.handle.app_link().unwrap();
    let nonce = link
        .strip_prefix(&format!("http://127.0.0.1:{}/unlock?n=", rig.port))
        .unwrap_or_else(|| panic!("{link}"));
    assert_eq!(
        nonce.len(),
        43,
        "the URL of an unlock link, over a nonce of its own"
    );
    assert_eq!(unlocker.unused_nonces(), 1);
    assert!(!unlocker.redeemed(&link));
    let opened = get(rig.port, &path_of(&link)).await;
    assert_eq!(opened.status, 303);
    let cookies = opened.all("set-cookie");
    assert_eq!(
        cookies.len(),
        2,
        "the owner cookie and the session cookie: {cookies:?}"
    );
    let owner = owner_of(&opened).expect("the owner cookie");
    assert!(unlocker.redeemed(&link));
    assert!(is_owner(rig.port, &owner).await);
    // An ordinary link the caller asks for gives no owner cookie.
    let ordinary = unlocker.link().unwrap();
    let r = get(rig.port, &path_of(&ordinary)).await;
    assert_eq!(r.status, 303);
    assert!(owner_of(&r).is_none(), "{:?}", r.all("set-cookie"));
    // A revoked app link is refused, and reported not redeemed.
    let revoked = unlocker.app_link().unwrap();
    unlocker.revoke(&revoked);
    assert_eq!(get(rig.port, &path_of(&revoked)).await.status, 400);
    assert!(!unlocker.redeemed(&revoked));
    assert!(unlocker.redeemed(&link), "a redeemed link is unchanged");
    assert!(
        !rig.out.text().contains("/unlock?n="),
        "nothing printed a link"
    );
    assert!(
        !rig.log.text().contains(nonce),
        "the nonce is in no log line"
    );
    running.handle.stop().await;
    assert_eq!(
        unlocker.app_link(),
        Err(UnlockRefused::Ended),
        "no app link once the mode has ended"
    );
}

// @spec DSRV-EMB-025, DSRV-EMB-023, DSRV-EMB-014, DASH-SHELL-OWN-003
#[tokio::test]
async fn an_app_link_is_made_in_every_cause_of_recovery_mode_and_the_owner_cookie_alone_redeems_it_where_no_session_can_be_made()
 {
    for (cause, sessions) in [
        (Cause::Invalid, true),
        // Not a damaged store: its stored port cannot be read, so recovery mode would listen on the default port, 3000.
        (Cause::Newer, false),
        (Cause::MissingKey, false),
    ] {
        let rig = Arc::new(damaged(cause));
        let (mut o, trigger, mut notices) = rig.start_options();
        o.options.withhold_unlock_line = true;
        let running = tokio::spawn(start_dashboard(o));
        let RecoveryNotice::Entered { unlocker, .. } = notices.next().await.notice else {
            panic!("not an entry");
        };
        assert_eq!(
            unlocker.link().is_ok(),
            sessions,
            "{cause:?}: an ordinary link only where a session can be made"
        );
        let link = unlocker
            .app_link()
            .unwrap_or_else(|e| panic!("{cause:?}: {e}"));
        assert!(
            link.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
            "{link}"
        );
        assert!(!unlocker.redeemed(&link));
        let opened = get(rig.port, &path_of(&link)).await;
        assert_eq!(opened.status, 303, "{cause:?}");
        let cookies = opened.all("set-cookie");
        assert_eq!(
            cookies.len(),
            if sessions { 2 } else { 1 },
            "{cause:?}: {cookies:?}"
        );
        let owner = owner_of(&opened).expect("the owner cookie");
        assert!(unlocker.redeemed(&link), "{cause:?}");
        assert!(is_owner(rig.port, &owner).await, "{cause:?}");
        let revoked = unlocker.app_link().unwrap();
        unlocker.revoke(&revoked);
        assert_eq!(get(rig.port, &path_of(&revoked)).await.status, 400);
        assert!(!unlocker.redeemed(&revoked));
        assert_eq!(rig.out.text(), "", "nothing printed a link");
        trigger.fire();
        stopped(running.await.unwrap());
        assert_eq!(unlocker.app_link(), Err(UnlockRefused::Ended), "{cause:?}");
    }
}

// @spec DSRV-OWN-001, DASH-SHELL-OWN-001, DASH-SHELL-OWN-004
#[tokio::test]
async fn an_owner_session_made_in_recovery_mode_is_valid_in_the_normal_mode_that_follows_and_in_no_other_run()
 {
    let rig = Arc::new(damaged(Cause::Invalid));
    let (mut o, _t, mut notices) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let starting = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Entered { unlocker, .. } = notices.next().await.notice else {
        panic!("not an entry");
    };
    let opened = get(rig.port, &path_of(&unlocker.app_link().unwrap())).await;
    let owner = owner_of(&opened).expect("the owner cookie");
    assert!(is_owner(rig.port, &owner).await);
    // The owner session alone, with no token and no browser session, repairs the store through recovery mode's gate.
    let origin = format!("http://127.0.0.1:{}", rig.port);
    for path in ["llm.retired_key", "llm.temperature"] {
        let state = recovery_site::json_of(&get(rig.port, "/recovery").await);
        let r = raw(
            rig.port,
            "POST",
            "/recovery/reset",
            &[
                ("content-type", "application/json"),
                ("cookie", &owner),
                ("origin", &origin),
            ],
            json!({"etag": state["etag"], "path": path})
                .to_string()
                .as_bytes(),
        )
        .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }
    let Started::Running(running) = starting.await.unwrap() else {
        panic!("{}", rig.log.text());
    };
    // Normal mode's handler was given the same key: the session made in recovery mode is still the owner's.
    assert!(
        is_owner(rig.port, &owner).await,
        "one key serves the whole run"
    );
    let minted = raw(
        rig.port,
        "POST",
        "/unlock/link",
        &[("cookie", &owner), ("origin", &origin)],
        b"",
    )
    .await;
    assert_eq!(minted.status, 200, "{}", minted.text());
    running.handle.stop().await;

    // Another start is another run with a key of its own: no owner session outlives the run that made it.
    let (mut o, _t, _n) = rig.start_options();
    o.options.withhold_unlock_line = true;
    let Started::Running(again) = start_dashboard(o).await else {
        panic!("{}", rig.log.text());
    };
    assert!(!is_owner(rig.port, &owner).await);
    again.handle.stop().await;
    // The key is in no line of the log or the output, and neither is an owner session.
    let value = owner.strip_prefix("cohost_owner=").unwrap();
    assert!(!rig.log.text().contains(value) && !rig.out.text().contains(value));
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-026

// @spec DSRV-EMB-026, DSRV-EMB-025, DSRV-EMB-023, DSRV-OWN-001, DASH-SHELL-OWN-001, DASH-SHELL-OWN-002, DASH-HOST-SETUP-001
#[tokio::test]
async fn the_caller_is_told_of_setup_mode_with_its_address_gets_app_links_alone_and_is_told_when_it_is_left()
 {
    let rig = Arc::new(untokened());
    let (mut o, _t, mut notices) = rig.start_options();
    o.options.app_handler = Some(echo_path());
    let starting = tokio::spawn(start_dashboard(o));
    let told = notices.next().await;
    let RecoveryNotice::Setup { address, unlocker } = told.notice else {
        panic!("not setup mode: {:?}", told.notice);
    };
    assert_eq!(
        address,
        format!("127.0.0.1:{}", rig.port).parse().unwrap(),
        "the bound address"
    );
    assert!(told.reachable, "told once the listener is bound");
    assert!(rig.lan_port_is_free(), "no LAN listener");
    // Setup mode can make no session, so no ordinary link; an app link gives the owner cookie alone.
    assert_eq!(unlocker.link(), Err(UnlockRefused::Setup));
    assert_eq!(unlocker.unused_nonces(), 0, "a refusal makes no nonce");
    let link = unlocker.app_link().unwrap();
    assert!(
        link.starts_with(&format!("http://127.0.0.1:{}/unlock?n=", rig.port)),
        "{link}"
    );
    let opened = get(rig.port, &path_of(&link)).await;
    assert_eq!(opened.status, 303);
    let cookies = opened.all("set-cookie");
    assert_eq!(cookies.len(), 1, "{cookies:?}");
    let owner = owner_of(&opened).expect("the owner cookie");
    assert!(unlocker.redeemed(&link));
    assert!(is_owner(rig.port, &owner).await);
    let revoked = unlocker.app_link().unwrap();
    unlocker.revoke(&revoked);
    assert_eq!(get(rig.port, &path_of(&revoked)).await.status, 400);
    // The caller's handler has the paths under /app/ in setup mode too.
    let r = get(rig.port, "/app/identity").await;
    assert_eq!((r.status, r.text().as_str()), (200, "/app/identity"));
    assert_eq!(get(rig.port, "/anything").await.status, 503);
    assert_eq!(
        rig.out.text(),
        "",
        "the library prints nothing in setup mode"
    );

    let origin = format!("http://127.0.0.1:{}", rig.port);
    for (path, body) in [
        ("/setup/token", json!({"token": TOKEN})),
        ("/setup/finish", json!({})),
    ] {
        let r = raw(
            rig.port,
            "POST",
            path,
            &[
                ("content-type", "application/json"),
                ("cookie", &owner),
                ("origin", &origin),
            ],
            body.to_string().as_bytes(),
        )
        .await;
        assert_eq!(r.status, 200, "{path}: {}", r.text());
    }
    let left = notices.next().await;
    assert!(
        matches!(left.notice, RecoveryNotice::Left),
        "{:?}",
        left.notice
    );
    let Started::Running(running) = starting.await.unwrap() else {
        panic!("{}", rig.log.text());
    };
    assert_eq!(unlocker.app_link(), Err(UnlockRefused::Ended));
    // One owner key serves the run: the session made in setup mode is the owner's in normal mode.
    assert!(is_owner(rig.port, &owner).await);
    assert!(!rig.log.text().contains(TOKEN) && !rig.out.text().contains(TOKEN));
    running.handle.stop().await;
}

// @spec DSRV-EMB-026, DASH-HOST-SETUP-005
#[tokio::test]
async fn a_store_that_fails_its_check_after_setup_is_told_as_recovery_mode_entered_in_place_of_left()
 {
    let rig = Arc::new(untokened());
    let (o, trigger, mut notices) = rig.start_options();
    let starting = tokio::spawn(start_dashboard(o));
    let RecoveryNotice::Setup { unlocker, .. } = notices.next().await.notice else {
        panic!("not setup mode");
    };
    let owner = owner_of(&get(rig.port, &path_of(&unlocker.app_link().unwrap())).await).unwrap();
    let origin = format!("http://127.0.0.1:{}", rig.port);
    let post = |path: &'static str, body: Value| {
        let (owner, origin, port) = (owner.clone(), origin.clone(), rig.port);
        async move {
            raw(
                port,
                "POST",
                path,
                &[
                    ("content-type", "application/json"),
                    ("cookie", &owner),
                    ("origin", &origin),
                ],
                body.to_string().as_bytes(),
            )
            .await
        }
    };
    assert_eq!(
        post("/setup/token", json!({"token": TOKEN})).await.status,
        200
    );
    raw_section(&rig.paths.data, "llm", &json!({"temperature": 99}));
    assert_eq!(post("/setup/finish", json!({})).await.status, 200);
    let next = notices.next().await;
    let RecoveryNotice::Entered { cause, address, .. } = next.notice else {
        panic!("not an entry: {:?}", next.notice);
    };
    assert_eq!(cause, Rc::Invalid);
    assert_eq!(address.port(), rig.port);
    assert!(next.reachable);
    assert_eq!(unlocker.app_link(), Err(UnlockRefused::Ended));
    trigger.fire();
    stopped(starting.await.unwrap());
}
