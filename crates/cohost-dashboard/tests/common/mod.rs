//! The Host spellings of `services/dashboard/test/host-spellings.ts`, shared by the guard and listener tests, and the fixtures the
//! route tests share: a settings store with a control token, the app over it, a raw HTTP client and a captured log.
#![allow(dead_code)]
pub mod fake_bus;
pub mod fake_clock;
pub mod fake_helper;
pub mod fake_upstream;

/// The canary of every test binary that includes this module: no test process is armed, so none resolves a default location or builds
/// the real Docker executor, whatever the build layout and the environment (DSRV-LOC-007).
// @spec DSRV-LOC-011
#[test]
fn no_test_process_in_this_binary_is_armed() {
    assert!(
        !cohost_dashboard::locations::armed(),
        "a test process was armed: the start path would resolve the developer's own locations"
    );
}

use cohost_config::egress::ServiceUrls;
use cohost_dashboard::access::{Gate, OwnerKey, UnlockLinks};
use cohost_dashboard::feed::{Feed, FeedOptions};
use cohost_dashboard::logging::{LoggingSettings, Sink, SinkOptions, TerminalOut};
use cohost_dashboard::routes::App;
use cohost_store::store::{Profile, Store, StoreOptions};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::Dispatch;

/// A port nothing holds on any address, never handed out before by this test binary: the settings store cannot hold port 0 (a port is 1 to
/// 65535), so a test names its server's ports before it starts it. A port is read from a listener bound to every address, so it is free on
/// the loopback address and on the LAN listener's alike, and the listener is dropped only after the port is recorded as handed out: two calls
/// never return one port, and tests running in parallel never share one, whatever the kernel's next ephemeral port is.
pub fn free_port() -> u16 {
    use std::collections::HashSet;
    use std::sync::OnceLock;
    static HANDED_OUT: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    let handed = HANDED_OUT.get_or_init(Mutex::default);
    for _ in 0..1000 {
        let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        if handed.lock().unwrap().insert(port) {
            return port;
        }
    }
    panic!("no port that this test binary has not handed out in a thousand tries");
}

/// The control token the fixtures' store verifies (32 or more characters, as STORE-TOK-002 asks).
pub const TOKEN: &str = "test-control-token-0123456789abcdef-0123";

/// The bytes of the owner key every fixture's handler is built with (DSRV-OWN-001): a test that makes an owner session names them.
pub const OWNER_KEY: [u8; 32] = [0x4f; 32];

/// The fixtures' owner key.
pub fn owner_key() -> OwnerKey {
    OwnerKey::from_bytes(OWNER_KEY)
}

/// A settings store in `dir` holding no sections, with `token` set when given.
pub fn open_store(dir: &Path, token: Option<&str>) -> Arc<Mutex<Store>> {
    open_store_seeded(dir, token, false)
}

/// A settings store in `dir` seeded from the repository's `config/` examples (STORE-IO-005) when `seed` is true, with `token` set when
/// given.
pub fn open_store_seeded(dir: &Path, token: Option<&str>, seed: bool) -> Arc<Mutex<Store>> {
    open_store_as(dir, token, seed, Profile::Other)
}

/// `open_store_seeded` with the profile the program opens the store as: the dashboard's has the 250 ms busy timeout (STORE-DB-003).
pub fn open_store_as(
    dir: &Path,
    token: Option<&str>,
    seed: bool,
    profile: Profile,
) -> Arc<Mutex<Store>> {
    let keys = dir.join("key");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::set_permissions(&keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let mut o = StoreOptions::new(&dir.join("data"));
    o.key_file = Some(keys.join("master.key"));
    o.warn = Some(Box::new(|_| {}));
    o.seed = seed;
    o.profile = profile;
    o.seed_dir = Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config"));
    let mut s = Store::open(&o).unwrap();
    if let Some(t) = token {
        s.set_token(cohost_store::token::NewToken::Given(t))
            .unwrap();
    }
    Arc::new(Mutex::new(s))
}

/// The app over a store in `dir` with `TOKEN` set, a UI at `dir/ui` and docs at `dir/docs` (neither built until a test writes them).
pub fn test_app(dir: &Path) -> Arc<App> {
    app_over(
        open_store(dir, Some(TOKEN)),
        dir.join("ui"),
        dir.join("docs"),
    )
}

pub fn app_over(
    store: Arc<Mutex<Store>>,
    ui_dir: std::path::PathBuf,
    docs_dir: std::path::PathBuf,
) -> Arc<App> {
    Arc::new(build_app(store, ui_dir, docs_dir))
}

/// The service addresses of the fixtures: the defaults of an environment that sets none.
pub fn default_urls() -> ServiceUrls {
    ServiceUrls {
        tts: "http://127.0.0.1:8880".into(),
        stt: "http://127.0.0.1:8000".into(),
        ollama: "http://127.0.0.1:11434".into(),
    }
}

/// The waits a save makes on a busy store (DSRV-RTE-026): each is recorded in milliseconds, and it is made with the runtime's timer
/// unless the test has called `instant`, after which it returns at once. A test asserts the waits that were asked for, never a time.
#[derive(Default)]
pub struct BusyWaits {
    made: Mutex<Vec<u64>>,
    instant: std::sync::atomic::AtomicBool,
}

impl BusyWaits {
    pub fn new() -> Arc<BusyWaits> {
        Arc::default()
    }

    /// From here on a wait is recorded and returns at once.
    pub fn instant(&self) {
        self.instant
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// The seam `App::busy_wait` takes.
    pub fn hook(self: &Arc<Self>) -> cohost_dashboard::storewrite::BusyWait {
        let me = self.clone();
        Arc::new(move |d: Duration| {
            me.made
                .lock()
                .unwrap()
                .push(u64::try_from(d.as_millis()).unwrap());
            let at_once = me.instant.load(std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                if !at_once {
                    tokio::time::sleep(d).await;
                }
            })
        })
    }

    /// The waits asked for so far, in milliseconds, in order.
    pub fn recorded(&self) -> Vec<u64> {
        self.made.lock().unwrap().clone()
    }
}

/// The app over `store`, which a test may change before it shares it: a feed over an empty fake bus that was never started, started
/// without `--advanced`, and the default service addresses.
pub fn build_app(
    store: Arc<Mutex<Store>>,
    ui_dir: std::path::PathBuf,
    docs_dir: std::path::PathBuf,
) -> App {
    // The root the projections are written under is the directory that holds the fixture's UI directory, which is always a fresh
    // temporary directory: a path anywhere else is refused here, so no test can write into the repository (DSRV-RTE-029).
    let root = ui_dir
        .parent()
        .expect("a UI directory has a parent")
        .to_path_buf();
    build_app_in(store, root, ui_dir, docs_dir)
}

/// Whether `root` is inside `tmp` once symbolic links are followed. The nearest ancestor of `root` that exists is canonicalised and
/// the part below it, which names nothing yet, is added; a `..` in that part is refused, as it would climb out of what was checked.
pub fn check_temp_root(root: &Path, tmp: &Path) -> Result<(), String> {
    use std::path::Component;
    let tmp = std::fs::canonicalize(tmp).map_err(|e| format!("the temporary directory: {e}"))?;
    let mut base = root;
    while !base.exists() {
        base = base
            .parent()
            .ok_or_else(|| format!("{} has no existing ancestor", root.display()))?;
    }
    let rest = root.strip_prefix(base).unwrap_or(Path::new(""));
    if rest.components().any(|c| c == Component::ParentDir) {
        return Err(format!("{} climbs out with ..", root.display()));
    }
    let real = std::fs::canonicalize(base).map_err(|e| format!("{}: {e}", base.display()))?;
    if real.starts_with(&tmp) {
        Ok(())
    } else {
        Err(format!("{} is not under {}", root.display(), tmp.display()))
    }
}

/// Returns once the server is waiting in a write of the store: the store's mutex, which a write attempt holds for as long as it waits on
/// the file's lock, is held at five polls running (the reads the server makes before it hold it for a moment only). A test that holds
/// the file's write lock calls this after it sends the request, so that what it does next happens with the body read and the write
/// waiting, on a machine as slow as it is. The thirty seconds bound only ends a test that never gets there.
pub async fn until_a_write_waits(store: &Mutex<Store>) {
    let start = std::time::Instant::now();
    let mut held = 0;
    while held < 5 {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the server never waited in a write"
        );
        if matches!(store.try_lock(), Err(std::sync::TryLockError::WouldBlock)) {
            held += 1;
        } else {
            held = 0;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// One request that is sent whole on its own connection, which is returned open with no answer read: the test closes it by dropping it.
pub async fn send_whole(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> TcpStream {
    let mut t = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    for (k, v) in headers {
        t += &format!("{k}: {v}\r\n");
    }
    t += &format!("Content-Length: {}\r\n\r\n", body.len());
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(t.as_bytes()).await.unwrap();
    s.write_all(body).await.unwrap();
    s.flush().await.unwrap();
    s
}

/// `build_app` with the checkout root named, which must be inside the system's temporary directory.
pub fn build_app_in(
    store: Arc<Mutex<Store>>,
    root: std::path::PathBuf,
    ui_dir: std::path::PathBuf,
    docs_dir: std::path::PathBuf,
) -> App {
    if let Err(why) = check_temp_root(&root, &std::env::temp_dir()) {
        panic!("a test's root must be a temporary directory: {why}");
    }
    let bus = fake_bus::FakeBus::new();
    let models = std::sync::Arc::new(cohost_dashboard::avatar::AvatarModels::new(
        &root.join("model-data"),
        cohost_dashboard::models::ModelLimits::default(),
    ));
    let feed = Feed::new(FeedOptions::new(bus.clone()));
    App {
        data_dir: root.join("data"),
        helpers: cohost_dashboard::helpers::Helpers::none(store.clone(), feed.clone()),
        gate: Gate::new(store.clone(), owner_key()),
        links: UnlockLinks::new(),
        ui_dir,
        installed: false,
        docs_dir,
        cohost_name: "Coco".into(),
        store,
        advanced: false,
        urls: default_urls(),
        feed,
        voice_url: "http://127.0.0.1:8700".into(),
        upstream: Default::default(),
        uploads: Default::default(),
        viewers: cohost_dashboard::viewers::Viewers::new(
            bus.clone(),
            cohost_dashboard::viewers::REPLY_TIMEOUT,
        ),
        bus,
        host: cohost_dashboard::config::no_host(),
        secret_hooks: cohost_dashboard::secrets::no_hooks(),
        models,
        stack: None,
        busy_wait: cohost_dashboard::storewrite::timer_wait(),
        again: cohost_dashboard::routes::RunAgain::new(),
    }
}

/// A captured terminal: what the server wrote to standard output.
#[derive(Default)]
pub struct Capture(pub Mutex<String>);

impl TerminalOut for Capture {
    fn write(&self, text: &str) {
        self.0.lock().unwrap().push_str(text);
    }
    fn is_tty(&self) -> bool {
        false
    }
}

impl Capture {
    pub fn text(&self) -> String {
        self.0.lock().unwrap().clone()
    }

    /// The JSON log lines written so far.
    pub fn entries(&self) -> Vec<Value> {
        self.text()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
}

/// A log dispatcher writing JSON lines to the returned capture; its log file goes under `dir`.
pub fn logged(dir: &Path) -> (Dispatch, Arc<Capture>) {
    logged_at(dir, None)
}

/// `logged` at the level `level` (`trace` is the most verbose), the default level when `None`.
pub fn logged_at(dir: &Path, level: Option<&str>) -> (Dispatch, Arc<Capture>) {
    let out = Arc::new(Capture::default());
    let sink = Sink::new(SinkOptions::new(
        "dashboard",
        LoggingSettings::from_section(Some(&json!({"terminal": "json", "level": level}))),
        dir.to_path_buf(),
        out.clone(),
    ));
    (sink.dispatch(), out)
}

/// One response read off a socket.
#[derive(Debug)]
pub struct Resp {
    pub status: u16,
    pub head: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    pub fn all(&self, name: &str) -> Vec<String> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .collect()
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The header names in the order they arrived, lower-cased.
    pub fn names(&self) -> Vec<String> {
        self.headers.iter().map(|(k, _)| k.to_lowercase()).collect()
    }
}

fn dechunk(mut raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = raw.windows(2).position(|w| w == b"\r\n") {
        let size =
            usize::from_str_radix(String::from_utf8_lossy(&raw[..i]).trim(), 16).unwrap_or(0);
        raw = &raw[i + 2..];
        if size == 0 || raw.len() < size {
            break;
        }
        out.extend_from_slice(&raw[..size]);
        raw = raw.get(size + 2..).unwrap_or_default();
    }
    out
}

/// Parses a response read to the end of the connection.
pub fn parse_response(raw: &[u8]) -> Resp {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(raw.len(), |i| i + 4);
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head
        .strip_prefix("HTTP/1.")
        .and_then(|r| r.get(2..5))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let headers: Vec<(String, String)> = head
        .lines()
        .skip(1)
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect();
    let rest = &raw[split..];
    let chunked = headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.contains("chunked"));
    let body = if chunked {
        dechunk(rest)
    } else {
        rest.to_vec()
    };
    Resp {
        status,
        head,
        headers,
        body,
    }
}

/// One request on its own connection, `Connection: close`: the path goes out exactly as given. `Host` is the loopback address and
/// port of the server unless `headers` names one.
pub async fn raw(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Resp {
    let mut t = format!("{method} {path} HTTP/1.1\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        t += &format!("Host: 127.0.0.1:{port}\r\n");
    }
    for (k, v) in headers {
        t += &format!("{k}: {v}\r\n");
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT") {
        t += &format!("Content-Length: {}\r\n", body.len());
    }
    t += "Connection: close\r\n\r\n";
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(t.as_bytes()).await.unwrap();
    s.write_all(body).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut buf)).await;
    parse_response(&buf)
}

pub async fn get(port: u16, path: &str) -> Resp {
    raw(port, "GET", path, &[], b"").await
}

/// What a browser sends for the supported ways of opening the dashboard.
pub const LOOPBACK_BROWSER: &[&str] = &[
    "localhost:3000",
    "127.0.0.1:3000",
    "[::1]:3000",
    "localhost",
    "127.0.0.1",
    "[::1]",
];

/// Other values that name a loopback host as `is_loopback` writes it.
pub const LOOPBACK_OTHER_ALLOWED: &[&str] = &[
    "127.9.9.9:1",
    "127.255.255.255:65535",
    "127.0.0.2",
    "LOCALHOST:3000",
    "LocalHost",
    "localhost:65535",
    "localhost:0",
];

/// Refused although a URL parser would read each as a loopback host: the check judges the header's own text.
pub const LOOPBACK_OTHER_SPELLINGS: &[&str] = &[
    "127.1",
    "127.1:3000",
    "127.0.0",
    "0x7f.1",
    "0x7f.0.0.1:3000",
    "2130706433",
    "2130706433:3000",
    "0177.0.0.1",
    "0177.0.0.1:3000",
    "127.0.0.1.",
    "127.0.0.1.:3000",
    "[0:0:0:0:0:0:0:1]",
    "[0:0:0:0:0:0:0:1]:3000",
    "[::0001]:3000",
    "user@localhost",
    "user:pw@127.0.0.1:3000",
    "localhost/x",
    "localhost:3000/x",
    "localhost?x",
    "localhost#x",
    "localhost:",
    "[::1]:",
    "lo\tcalhost",
    "%6cocalhost",
    "１２７.0.0.1",
    "127。0。0。1",
];

/// Refused, and never a loopback host under any reading.
pub const LOOPBACK_REFUSED: &[&str] = &[
    "evil.example",
    "evil.example:3000",
    "rebind.evil.example:3000",
    "localhost.evil.example",
    "127.evil.example",
    "127.0.0.1.evil.example",
    "128.0.0.1",
    "10.0.0.5:3000",
    "192.168.1.5:3000",
    "0.0.0.0",
    "[::2]:3000",
    "[::]:3000",
    "[::ffff:127.0.0.1]",
    "streampc:3000",
    "localhost.",
    "localhost.:3000",
    "LOCALHOST.",
    "[127.0.0.1]",
    "[localhost]",
    "::1",
    "::1:3000",
    "[::1",
    "::1]",
    "[::1]x",
    "[::1%lo]",
    "localhost:abc",
    "localhost:3000x",
    "localhost:123456",
    "localhost:65536",
    "localhost:99999",
    "[::1]:99999",
    "localhost:-1",
    "localhost:3000:1",
    "127.0.0.256",
    "127.0.0.1.1",
    "local host",
    "localhost :3000",
    "a b",
];

/// The Host rule of every listener other machines can reach: a host header, whether it is accepted (with `streampc` allowed).
pub const HOSTS: &[(Option<&str>, bool)] = &[
    (Some("192.168.1.5:3001"), true),
    (Some("10.0.0.2"), true),
    (Some("[fe80::1]:3001"), true),
    (Some("[::1]:3001"), true),
    (Some("127.0.0.1:3001"), true),
    (Some("localhost:3001"), true),
    (Some("LOCALHOST:3001"), true),
    (Some("localhost.:3001"), true),
    (Some("streampc:3001"), true),
    (Some("streampc"), true),
    (Some("STREAMPC:3001"), true),
    (Some("streampc.:3001"), true),
    (Some("StreamPC.:9999"), true),
    (Some("otherpc:3001"), false),
    (Some("evil.example:3001"), false),
    (Some("1.2.3.4.evil.example:3001"), false),
    (Some("192.168.1.5.evil.example"), false),
    (Some("streampc.evil.example:3001"), false),
    (Some("evilstreampc:3001"), false),
    (Some("999.1.1.1"), false),
    (Some("256.0.0.1:3001"), false),
    (Some("010.1.1.1"), false),
    (Some("0x7f.1"), false),
    (Some("2130706433"), false),
    (Some("1.2.3"), false),
    (Some("1.2.3.4."), false),
    (Some("[not-an-ip]"), false),
    (Some("evil.example@192.168.1.5"), false),
    (Some("192.168.1.5:3001:1"), false),
    (Some("a b"), false),
    (Some(""), false),
    (None, false),
];

/// Reads one response off a connection that stays open: the head, then exactly as many body bytes as its `content-length` says, so
/// the next response is left unread.
pub async fn read_response(s: &mut TcpStream) -> Resp {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let n = tokio::time::timeout(Duration::from_secs(10), s.read(&mut byte))
            .await
            .expect("a response in time")
            .unwrap();
        assert!(n > 0, "the connection closed before a whole response");
        head.push(byte[0]);
    }
    let r = parse_response(&head);
    let len: usize = r
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    tokio::time::timeout(Duration::from_secs(10), s.read_exact(&mut body))
        .await
        .expect("a whole body in time")
        .unwrap();
    Resp { body, ..r }
}

/// Stub Compose and container files of a checkout at `root`, so the stack can write its runtime copy (CTRL-STACK-062) when a test
/// drives the real controller over a scripted executor. Written once; a second call keeps them.
pub fn checkout_files(root: &Path) {
    for (rel, text) in [
        ("docker-compose.yml", "name: cohost\nservices: {}\n"),
        ("docker-compose.gpu.yml", "services: {}\n"),
        ("docker-compose.build.yml", "services: {}\n"),
        (
            "docker/tts-pocket/entrypoint.sh",
            "#!/bin/sh\nexec \"$@\"\n",
        ),
        ("docker/stt-nemotron/Dockerfile", "FROM scratch\n"),
        ("docker/stt-kyutai/Dockerfile", "FROM scratch\n"),
    ] {
        let path = root.join(rel);
        if !path.exists() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
    }
}
