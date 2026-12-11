//! The fixtures the instance tests share: a real dashboard server started in-process in normal mode or in config recovery mode with
//! this crate's handler, a raise double, and listeners that answer a canned reply or never answer. Every location is in one fresh
//! named temporary directory, every port is one nothing holds, and an order is made by a channel, never by a sleep.
//! Copied in small from `crates/cohost-dashboard/tests/{common,recovery_site,embedding}`.
#![allow(dead_code)]
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::embed::{AppHandler, RecoveryNotice};
use cohost_dashboard::feed::FeedConfig;
use cohost_dashboard::locations::Given;
use cohost_dashboard::logging::TerminalOut;
use cohost_dashboard::start::{Shutdown, ShutdownTrigger, StartOptions, Started, start_dashboard};
use cohost_dashboard::{Log, Options};
use cohost_desktop::routes::WindowRaiser;
use cohost_store::store::{Notice, Profile, Store, StoreOptions};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// The canary of every test binary that includes this module: no test process is armed (DSRV-LOC-007).
#[test]
fn no_test_process_in_this_binary_is_armed() {
    assert!(!cohost_dashboard::locations::armed());
}

/// A port nothing holds on any address, never handed out before by this test binary.
pub fn free_port() -> u16 {
    static HANDED_OUT: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    let handed = HANDED_OUT.get_or_init(Mutex::default);
    for _ in 0..1000 {
        let l = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = l.local_addr().unwrap().port();
        if handed.lock().unwrap().insert(port) {
            return port;
        }
    }
    panic!("no free port");
}

pub const TOKEN: &str = "test-control-token-0123456789abcdef-0123";

/// A raise double: counts the raises it is asked for on a channel.
pub struct Counting(pub UnboundedSender<()>);

impl WindowRaiser for Counting {
    fn raise(&self) {
        let _ = self.0.send(());
    }
}

pub fn counting() -> (Arc<Counting>, UnboundedReceiver<()>) {
    let (tx, rx) = unbounded_channel();
    (Arc::new(Counting(tx)), rx)
}

/// How many raises were made so far (none waited for).
pub fn raised(rx: &mut UnboundedReceiver<()>) -> usize {
    let mut n = 0;
    while rx.try_recv().is_ok() {
        n += 1;
    }
    n
}

struct Quiet;
impl TerminalOut for Quiet {
    fn write(&self, _text: &str) {}
    fn is_tty(&self) -> bool {
        false
    }
}

fn open_store(dir: &Path) -> Arc<Mutex<Store>> {
    let keys = dir.join("key");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::set_permissions(&keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let mut o = StoreOptions::new(&dir.join("data"));
    o.key_file = Some(keys.join("master.key"));
    o.notice = Some(Notice {
        is_tty: false,
        write: Box::new(|_| {}),
        warn: Box::new(|_| {}),
    });
    o.warn = Some(Box::new(|_| {}));
    o.seed = true;
    o.profile = Profile::Dashboard;
    o.seed_dir = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config"));
    let mut s = Store::open(&o).unwrap();
    s.set_token(TOKEN).unwrap();
    Arc::new(Mutex::new(s))
}

/// A running dashboard server over a store in a temporary directory, on free ports, in either mode.
pub struct Server {
    pub port: u16,
    pub lan_port: u16,
    /// The data directory (named, inside the temporary directory).
    pub data: PathBuf,
    pub dir: tempfile::TempDir,
    end: End,
}

#[allow(clippy::large_enum_variant)]
enum End {
    Normal(cohost_dashboard::start::Running),
    Recovery(ShutdownTrigger, tokio::task::JoinHandle<Started>),
}

/// The temporary directory and store of a server that has not started, with the ports its settings name.
pub struct Site {
    pub dir: tempfile::TempDir,
    pub data: PathBuf,
    pub key: PathBuf,
    pub port: u16,
    pub lan_port: u16,
}

/// A store the start can use. `invalid` breaks it so that the start enters config recovery mode with the cause invalid settings.
pub fn site(invalid: bool) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let (port, lan_port) = (free_port(), free_port());
    let llm = {
        let mut s = store.lock().unwrap();
        for (k, v) in [("dashboard.port", port), ("dashboard.lan_port", lan_port)] {
            s.set_key(k, &json!(v), &Default::default()).unwrap();
        }
        s.sections()
            .unwrap()
            .get("llm")
            .cloned()
            .unwrap_or_else(|| json!({}))
    };
    drop(store);
    let data = dir.path().join("data");
    let key = dir.path().join("key/master.key");
    if invalid {
        let mut doc = llm.as_object().cloned().unwrap_or_default();
        doc.insert("temperature".into(), json!(99));
        doc.insert("retired_key".into(), json!(true));
        let db = rusqlite::Connection::open(cohost_store::paths::store_file(&data)).unwrap();
        db.execute(
            "INSERT INTO sections (path, doc, updated_at) VALUES ('llm', ?, '2000-01-01T00:00:00Z') ON CONFLICT (path) DO UPDATE SET doc = excluded.doc",
            [serde_json::Value::Object(doc).to_string()],
        )
        .unwrap();
        db.execute(
            "UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'",
            [],
        )
        .unwrap();
    }
    Site {
        dir,
        data,
        key,
        port,
        lan_port,
    }
}

impl Site {
    pub fn given(&self) -> Given {
        Given {
            root: Some(self.dir.path().join("ws")),
            data_dir: Some(self.data.clone()),
            key_file: Some(self.key.clone()),
            ui_dir: Some(self.dir.path().join("ui")),
            docs_dir: Some(self.dir.path().join("docs")),
        }
    }

    /// Starts the server with `handler` supplied and, in recovery mode, returns once recovery mode's listener is bound.
    pub async fn start(self, handler: Option<AppHandler>, recovery: bool) -> Server {
        let g = self.given();
        let options = Options {
            flags: DashboardFlags::default(),
            data_dir: g.data_dir,
            key_file: g.key_file,
            root: g.root,
            lan_host: Some("127.0.0.1".into()),
            timeouts: Default::default(),
            log: Log::Off,
            ui_dir: g.ui_dir,
            docs_dir: g.docs_dir,
            out: Arc::new(Quiet),
            open: None,
            feed: FeedConfig {
                redis_url: Some("redis://127.0.0.1:1".into()),
                ..FeedConfig::default()
            },
            clock: None,
            stack: None,
            withhold_unlock_line: true,
            app_handler: handler,
        };
        let (shutdown, trigger) = Shutdown::manual();
        let (tx, mut rx) = unbounded_channel();
        let o = StartOptions {
            options,
            env: Some(BTreeMap::new()),
            stack: None,
            shutdown: Some(shutdown),
            notice: Some(cohost_dashboard::recovery::NoticeSink {
                is_tty: false,
                write: Arc::new(|_| {}),
                warn: Arc::new(|_| {}),
            }),
            on_recovery: Some(Arc::new(move |n: RecoveryNotice| {
                let _ = tx.send(n);
            })),
        };
        let end = if recovery {
            let task = tokio::spawn(start_dashboard(o));
            let n = tokio::time::timeout(Duration::from_secs(30), rx.recv())
                .await
                .expect("a notice within 30 s")
                .expect("a notice");
            assert!(matches!(n, RecoveryNotice::Entered { .. }));
            End::Recovery(trigger, task)
        } else {
            match start_dashboard(o).await {
                Started::Running(r) => End::Normal(r),
                Started::Failed(f) => panic!("the start failed: {}", f.message),
                Started::Stopped(_) => panic!("the start was stopped"),
            }
        };
        Server {
            port: self.port,
            lan_port: self.lan_port,
            data: self.data,
            dir: self.dir,
            end,
        }
    }
}

impl Server {
    pub async fn stop(self) {
        match self.end {
            End::Normal(r) => r.handle.stop().await,
            End::Recovery(trigger, task) => {
                trigger.fire();
                let _ = task.await;
            }
        }
    }
}

/// One response read off a socket.
#[derive(Debug)]
pub struct Resp {
    pub status: u16,
    pub head: String,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub fn parse_response(buf: &[u8]) -> Resp {
    let split = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a response head");
    let head = String::from_utf8_lossy(&buf[..split]).into_owned();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("a status");
    Resp {
        status,
        head,
        body: buf[split + 4..].to_vec(),
    }
}

/// A raw request with `Connection: close`.
pub async fn raw(port: u16, method: &str, path: &str, headers: &[(&str, &str)]) -> Resp {
    let mut t = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    for (k, v) in headers {
        t += &format!("{k}: {v}\r\n");
    }
    if method == "POST" {
        t += "Content-Length: 0\r\n";
    }
    t += "Connection: close\r\n\r\n";
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(t.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut buf)).await;
    parse_response(&buf)
}

/// What a fake listener does with a request.
pub enum Reply {
    /// Writes these bytes and closes.
    Bytes(Vec<u8>),
    /// Reads the request and never answers.
    Silent,
    /// Answers the identity request as the app does, and any other request with these bytes.
    AppThen(Vec<u8>),
    /// Answers the identity request as the app does, and reads any other request and never answers it.
    AppThenSilent,
}

const IDENTITY_REPLY: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 24\r\nConnection: close\r\n\r\n{\"app\":\"cohost-desktop\"}";

/// A listener on a free loopback port that records each request's head and answers as told.
pub struct Fake {
    pub port: u16,
    pub requests: UnboundedReceiver<String>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub async fn fake(reply: Reply) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, requests) = unbounded_channel();
    let reply = Arc::new(reply);
    let task = tokio::spawn(async move {
        let mut held = Vec::new();
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let (tx, reply) = (tx.clone(), reply.clone());
            held.push(tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
                let identity = buf.starts_with(b"GET /app/identity ");
                let bytes: Option<&[u8]> = match &*reply {
                    Reply::Bytes(b) => Some(b),
                    Reply::Silent => None,
                    Reply::AppThen(_) | Reply::AppThenSilent if identity => {
                        Some(IDENTITY_REPLY.as_bytes())
                    }
                    Reply::AppThen(b) => Some(b),
                    Reply::AppThenSilent => None,
                };
                match bytes {
                    Some(b) => {
                        let _ = s.write_all(b).await;
                        let _ = s.shutdown().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            }));
        }
    });
    Fake {
        port,
        requests,
        task,
    }
}

/// An HTTP/1.1 answer as bytes.
pub fn http(status: &str, headers: &[(&str, &str)], body: &str) -> Vec<u8> {
    let mut t = format!("HTTP/1.1 {status}\r\n");
    for (k, v) in headers {
        t += &format!("{k}: {v}\r\n");
    }
    t += &format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    t.into_bytes()
}
