//! The rig of the recovery tests: a settings store in a fresh temporary directory that a test breaks four ways (as
//! `services/dashboard/test/store-fixture.ts`'s `brokenStore` does), the recovery handler over it, and its listener on loopback.
//!
//! Every path a test touches is under the one temporary directory of its site: the store's data directory, its key file, the backups
//! (inside the data directory), the lifecycle lock's directory and the UI directory. The handler resolves no default location
//! (DSRV-RCV-001), so no test can reach the developer's store, key file, `data/` or `data/control.lock`; the stack is a scripted
//! `StopAll`, so nothing here can run Docker. Every secret is the plainly fake `FAKE`.
#![allow(dead_code)]
use super::common::{Capture, Resp, TOKEN, logged_at, open_store_as, raw};
use axum::extract::Request;
use cohost_control::lock::{LifecycleLock, LockOptions};
use cohost_control::stack::StackResult;
use cohost_dashboard::access::{PeerSocket, UnlockLinks};
use cohost_dashboard::bus::BoxFut;
use cohost_dashboard::listeners::{
    RecoveryListener, RecoveryListenerOptions, Timeouts, start_recovery_listener_with_app,
};
use cohost_dashboard::recovery::{Recovery, RecoveryDeps, StopAll, Valid};
use cohost_store::paths::store_file;
use cohost_store::store::{Profile, Store};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, oneshot};
use tracing::instrument::WithSubscriber;

/// The one fake secret every test submits.
pub const FAKE: &str = "test-value-1";
/// The local address of the socket a test's handler is told of when `Opts::peer` names the remote one.
pub const LAN_ADDRESS: &str = "192.168.1.20";
/// A fake export passphrase.
pub const FAKE_PASSPHRASE: &str = "test-passphrase-1";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cause {
    /// `llm.temperature: 99` and an unknown `llm.retired_key`: two failing keys.
    Invalid,
    /// The database file overwritten.
    Damaged,
    /// `meta.schema_version` raised.
    Newer,
    /// The key file deleted.
    MissingKey,
}

pub fn auth() -> [(&'static str, String); 1] {
    [("authorization", format!("Bearer {TOKEN}"))]
}

/// Writes a stored section document as it is, past the store's checks, and bumps the revision; `doc` null removes the row.
pub fn raw_section(data: &Path, path: &str, doc: &Value) {
    let db = rusqlite::Connection::open(store_file(data)).unwrap();
    if doc.is_null() {
        db.execute("DELETE FROM sections WHERE path = ?", [path])
            .unwrap();
    } else {
        db.execute(
            "INSERT INTO sections (path, doc, updated_at) VALUES (?, ?, ?) ON CONFLICT (path) DO UPDATE SET doc = excluded.doc",
            (path, doc.to_string(), "2000-01-01T00:00:00Z"),
        )
        .unwrap();
    }
    db.execute(
        "UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'",
        [],
    )
    .unwrap();
}

/// What the database under `data` holds, read past the store (no key needed): unchanged text means nothing was written.
pub fn db_state(data: &Path) -> String {
    let db = rusqlite::Connection::open_with_flags(
        store_file(data),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let rows = |sql: &str, cols: usize| -> Vec<Vec<String>> {
        let mut st = db.prepare(sql).unwrap();
        st.query_map([], |r| {
            (0..cols)
                .map(|i| {
                    r.get::<_, rusqlite::types::Value>(i)
                        .map(|v| format!("{v:?}"))
                })
                .collect()
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    json!({
        "meta": rows("SELECT key, value FROM meta ORDER BY key", 2),
        "sections": rows("SELECT path, doc FROM sections ORDER BY path", 2),
        "secrets": rows("SELECT path FROM secrets ORDER BY path", 1),
        "keys": rows("SELECT name FROM keys ORDER BY name", 1),
    })
    .to_string()
}

pub struct Paths {
    pub dir: tempfile::TempDir,
    pub data: PathBuf,
    pub key: PathBuf,
}

/// A store that `check_store` finds a problem with, closed so the handler opens it on its own. `before` runs while it is still usable
/// (a backup, the recovery key, a stored port, a credential).
pub fn broken(cause: Cause, token: bool, before: impl FnOnce(&mut Store)) -> Paths {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_as(dir.path(), token.then_some(TOKEN), true, Profile::Dashboard);
    let llm = {
        let mut s = store.lock().unwrap();
        before(&mut s);
        s.sections()
            .unwrap()
            .get("llm")
            .cloned()
            .unwrap_or_else(|| json!({}))
    };
    drop(store);
    let data = dir.path().join("data");
    let key = dir.path().join("key").join("master.key");
    match cause {
        Cause::Invalid => {
            let mut doc = llm.as_object().cloned().unwrap_or_default();
            doc.insert("temperature".into(), json!(99));
            doc.insert("retired_key".into(), json!(true));
            raw_section(&data, "llm", &Value::Object(doc));
        }
        Cause::Damaged => std::fs::write(store_file(&data), "broken ".repeat(1000)).unwrap(),
        Cause::Newer => {
            let db = rusqlite::Connection::open(store_file(&data)).unwrap();
            db.execute(
                "UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'schema_version'",
                [],
            )
            .unwrap();
        }
        Cause::MissingKey => std::fs::remove_file(&key).unwrap(),
    }
    Paths { dir, data, key }
}

/// The stack of a test: it records its calls and answers what it was told, or waits for the test to let it go, or panics.
pub struct Scripted {
    pub calls: AtomicUsize,
    result: Mutex<StackResult>,
    hold: tokio::sync::Mutex<Option<oneshot::Receiver<()>>>,
    pub entered: Notify,
    panics: Option<&'static str>,
}

impl Scripted {
    pub fn ok() -> Arc<Scripted> {
        Self::make(
            StackResult {
                ok: true,
                ..Default::default()
            },
            None,
            None,
        )
    }

    pub fn failing(detail: &str) -> Arc<Scripted> {
        Self::make(
            StackResult {
                ok: false,
                detail: Some(detail.into()),
                ..Default::default()
            },
            None,
            None,
        )
    }

    pub fn failing_without_detail() -> Arc<Scripted> {
        Self::make(
            StackResult {
                ok: false,
                ..Default::default()
            },
            None,
            None,
        )
    }

    pub fn panicking(message: &'static str) -> Arc<Scripted> {
        Self::make(StackResult::default(), None, Some(message))
    }

    /// A stack that waits in `stop_all` until the returned sender fires.
    pub fn held() -> (Arc<Scripted>, oneshot::Sender<()>) {
        let (tx, rx) = oneshot::channel();
        let s = Self::make(
            StackResult {
                ok: true,
                ..Default::default()
            },
            Some(rx),
            None,
        );
        (s, tx)
    }

    fn make(
        result: StackResult,
        hold: Option<oneshot::Receiver<()>>,
        panics: Option<&'static str>,
    ) -> Arc<Scripted> {
        Arc::new(Scripted {
            calls: AtomicUsize::new(0),
            result: Mutex::new(result),
            hold: tokio::sync::Mutex::new(hold),
            entered: Notify::new(),
            panics,
        })
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl StopAll for Scripted {
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.entered.notify_one();
            if let Some(m) = self.panics {
                panic!("{m}");
            }
            if let Some(rx) = self.hold.lock().await.take() {
                let _ = rx.await;
            }
            self.result.lock().unwrap().clone()
        })
    }
}

pub struct Opts {
    pub token: bool,
    pub stack: Arc<Scripted>,
    pub bound_port: Option<u16>,
    /// The remote address of the socket the handler is told of instead of the connection's; its local address is `LAN_ADDRESS`.
    pub peer: Option<&'static str>,
    pub timeouts: Timeouts,
    pub allowed_hosts: Vec<String>,
    pub lock_alive: bool,
    /// Notified, in the poll that starts the handler, when a request arrives.
    pub arrived: Option<Arc<Notify>>,
    /// The caller's handler for the paths under `/app/` (DSRV-EMB-013).
    pub app: Option<cohost_dashboard::embed::AppHandler>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            token: true,
            stack: Scripted::ok(),
            bound_port: None,
            peer: None,
            timeouts: Timeouts::default(),
            allowed_hosts: vec![],
            lock_alive: false,
            arrived: None,
            app: None,
        }
    }
}

pub struct Site {
    pub paths: Paths,
    pub port: u16,
    pub listener: Option<RecoveryListener>,
    pub rec: Arc<Recovery>,
    pub log: Arc<Capture>,
    pub valid: Valid,
    pub stack: Arc<Scripted>,
    pub lock_dir: PathBuf,
    pub ui_dir: PathBuf,
}

/// The handler's dependencies over `paths`, with everything it needs under the site's temporary directory.
pub fn deps_over(paths: &Paths, o: &Opts, valid: &Valid) -> (RecoveryDeps, PathBuf, PathBuf) {
    let lock_dir = paths.dir.path().join("lock");
    let ui_dir = paths.dir.path().join("no-ui");
    let deps = RecoveryDeps {
        data_dir: paths.data.clone(),
        key_file: paths.key.clone(),
        ui_dir: ui_dir.clone(),
        installed: false,
        advanced: false,
        bound_port: o.bound_port,
        links: Arc::new(UnlockLinks::new()),
        owner: super::common::owner_key(),
        lock: Arc::new(LifecycleLock::new(LockOptions {
            by: "dashboard".into(),
            dir: lock_dir.clone(),
            pid: None,
            alive: None,
            now: None,
        })),
        stack: o.stack.clone(),
        on_valid: valid.hook(),
    };
    (deps, lock_dir, ui_dir)
}

impl Site {
    pub async fn start(cause: Cause, o: Opts) -> Site {
        Self::start_over(broken(cause, o.token, |_| {}), o).await
    }

    pub async fn start_with(cause: Cause, o: Opts, before: impl FnOnce(&mut Store)) -> Site {
        Self::start_over(broken(cause, o.token, before), o).await
    }

    pub async fn start_over(paths: Paths, o: Opts) -> Site {
        // The most verbose level, so the secrecy assertions read every line the server can write.
        let (dispatch, log) = logged_at(paths.dir.path(), Some("trace"));
        let valid = Valid::new();
        let (deps, lock_dir, ui_dir) = deps_over(&paths, &o, &valid);
        let rec = Recovery::new(deps);
        let mut router = rec.router();
        if let Some(addr) = o.peer {
            router = router.layer(tower::util::MapRequestLayer::new(
                move |mut req: Request| {
                    // The socket's two addresses as the listener attaches them (DSRV-OWN-002): the remote one named, the local one
                    // the address the machine has on its LAN.
                    req.extensions_mut().insert(PeerSocket {
                        remote: Some(format!("{addr}:5555").parse().unwrap()),
                        local: Some(format!("{LAN_ADDRESS}:3000").parse().unwrap()),
                        lan: false,
                    });
                    req
                },
            ));
        }
        if let Some(n) = o.arrived.clone() {
            router = router.layer(axum::middleware::from_fn(
                move |req: Request, next: axum::middleware::Next| {
                    let n = n.clone();
                    async move {
                        n.notify_one();
                        next.run(req).await
                    }
                },
            ));
        }
        let l = start_recovery_listener_with_app(
            RecoveryListenerOptions {
                router,
                bind: "127.0.0.1".into(),
                port: 0,
                allowed_hosts: o.allowed_hosts.clone(),
                timeouts: o.timeouts,
            },
            o.app.clone(),
        )
        .with_subscriber(dispatch)
        .await
        .unwrap();
        Site {
            port: l.addr.port(),
            listener: Some(l),
            paths,
            rec,
            log,
            valid,
            stack: o.stack,
            lock_dir,
            ui_dir,
        }
    }

    pub async fn stop(mut self) {
        if let Some(l) = self.listener.take() {
            l.stop().await;
        }
    }

    pub async fn get(&self, path: &str) -> Resp {
        raw(self.port, "GET", path, &[], b"").await
    }

    pub async fn state(&self) -> Value {
        json_of(&self.get("/recovery").await)
    }

    /// `POST /recovery/<op>` as the owner's page sends it: an owner session under the handler's key, the page's own origin, no token.
    pub async fn post_as_owner(&self, op: &str, body: &Value) -> Resp {
        let (cookie, origin) = self.owner();
        self.post_with(
            op,
            body.to_string().as_bytes(),
            &[("cookie", &cookie), ("origin", &origin)],
        )
        .await
    }

    /// The `Cookie` and `Origin` header values of an owner request.
    pub fn owner(&self) -> (String, String) {
        (
            format!(
                "cohost_owner={}",
                cohost_dashboard::access::new_owner_session(&super::common::owner_key()).unwrap()
            ),
            format!("http://127.0.0.1:{}", self.port),
        )
    }

    /// `POST /recovery/<op>` with the control token and a JSON body.
    pub async fn post(&self, op: &str, body: &Value) -> Resp {
        let a = auth();
        self.post_with(
            op,
            body.to_string().as_bytes(),
            &[(a[0].0, a[0].1.as_str())],
        )
        .await
    }

    pub async fn post_with(&self, op: &str, body: &[u8], headers: &[(&str, &str)]) -> Resp {
        let mut h = vec![("content-type", "application/json")];
        h.extend_from_slice(headers);
        raw(self.port, "POST", &format!("/recovery/{op}"), &h, body).await
    }

    pub fn db(&self) -> String {
        db_state(&self.paths.data)
    }

    /// The stored section `path`, read with a store opened as the handler opens it.
    pub fn section(&self, path: &str) -> Value {
        let s = self.open();
        let sections = s.sections().unwrap();
        sections.get(path).cloned().unwrap_or(json!({}))
    }

    pub fn open(&self) -> Store {
        let mut o = cohost_store::store::StoreOptions::new(&self.paths.data);
        o.key_file = Some(self.paths.key.clone());
        o.key_optional = true;
        o.seed = false;
        o.warn = Some(Box::new(|_| {}));
        Store::open(&o).unwrap()
    }

    pub fn logged(&self) -> Vec<(i64, String)> {
        self.log
            .entries()
            .iter()
            .map(|e| {
                (
                    e["level"].as_i64().unwrap_or(0),
                    e["msg"].as_str().unwrap_or("").to_string(),
                )
            })
            .collect()
    }

    /// The messages of the `info` lines.
    pub fn infos(&self) -> Vec<String> {
        self.logged()
            .into_iter()
            .filter(|(l, _)| *l == 30)
            .map(|(_, m)| m)
            .collect()
    }

    /// Asserts that none of `needles` is in any byte the server logged, or in any answer given.
    pub fn assert_absent(&self, needles: &[&str], answers: &[&Resp]) {
        let log = self.log.text();
        for n in needles {
            assert!(!log.contains(n), "{n} is in the log: {log}");
            for a in answers {
                assert!(!a.head.contains(n), "{n} is in a head: {}", a.head);
                assert!(!a.text().contains(n), "{n} is in an answer: {}", a.text());
                let debug = format!("{a:?}");
                assert!(
                    !debug.contains(n),
                    "{n} is in an answer's Debug text: {debug}"
                );
            }
        }
    }
}

pub fn json_of(r: &Resp) -> Value {
    serde_json::from_slice(&r.body).unwrap_or_else(|e| panic!("{e}: {}", r.text()))
}
