//! `PUT /secrets/:path` and `PUT /secrets`. Ported from `services/dashboard/test/secrets.test.ts` and `tools-secrets.test.ts`
//! (DASH-SET-SECRET-001 to -015) with the rules of the crate (DSRV-RTE-065 to -073). Every test builds its site in a fresh temporary
//! directory: the store's data directory, its key file and the projections' root all live inside it, and nothing here names a path of
//! the repository or of the developer's machine. Every value sent is an obviously fake one.
mod common;
use cohost_config::schema::sections::SECRET_PATHS;
use cohost_control::manifest::service_manifest;
use cohost_dashboard::bus::BoxFut;
use cohost_dashboard::config::ConfigHost;
use cohost_dashboard::events::Text;
use cohost_dashboard::feed::{BusReach, Feed, FeedOptions, StackLogBody, StackSource};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use cohost_dashboard::secrets::{PLACEHOLDER, Secret, SecretHooks, refusal, scrub};
use cohost_store::error::{StoreError, StoreIssue};
use cohost_store::store::{Profile, Store, WriteResult};
use common::fake_bus::FakeBus;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tracing::instrument::WithSubscriber;

const OPENAI: &str = "llm.openai.api_key";
const BR_ID: &str = "llm.bedrock.access_key_id";
const BR_SECRET: &str = "llm.bedrock.secret_access_key";
const WEATHER: &str = "tools.servers.weather.token";
const OTHER: &str = "tools.servers.ghost.token";
const UNKNOWN: &str = r#"{"ok":false,"detail":"unknown secret"}"#;

/// A stack that reports the given units running.
struct Running(Vec<String>);

impl StackSource for Running {
    fn snapshot(&self, bus: BusReach) -> Value {
        json!({"state": "up", "docker": {"ok": true}, "bus": bus.as_str(), "action": null, "last": null, "services": []})
    }
    fn progress(&self) -> Option<Value> {
        None
    }
    fn log_snapshot(&self) -> Option<StackLogBody> {
        None
    }
    fn running_units(&self) -> Vec<String> {
        self.0.clone()
    }
}

/// A host that counts the committed saves it is told of.
#[derive(Default)]
struct Counting {
    saved: AtomicUsize,
}

impl ConfigHost for Counting {
    fn saved<'a>(&'a self) -> BoxFut<'a, ()> {
        self.saved.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }
}

/// How many requests have reached each step of the secret write; a test waits on these instead of for a time to pass.
#[derive(Default, Clone, Copy)]
struct Seen {
    /// Requests that took their place in the queue.
    placed: usize,
    /// Requests that passed their own checks and wait for their turn.
    waiting: usize,
    /// Requests that reached a read of the stored `tools` section.
    reads: usize,
    /// Requests that have their turn.
    entered: usize,
}

/// Holds a request at a step of the secret write, makes it panic there, and counts the requests at each step.
struct Hooks {
    seen: tokio::sync::watch::Sender<Seen>,
    /// Whether a read of the stored `tools` section waits, and whether a write that has its turn waits.
    held: Mutex<(bool, bool)>,
    changed: Condvar,
    /// The message of the one panic the next write to have its turn raises, once it is no longer held.
    panic_with: Mutex<Option<String>>,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            seen: tokio::sync::watch::channel(Seen::default()).0,
            held: Mutex::default(),
            changed: Condvar::default(),
            panic_with: Mutex::default(),
        }
    }
}

impl Hooks {
    /// Waits until `count` of the requests are at the step, or fails the test after a bound that only a hang reaches.
    async fn until(&self, what: &str, count: usize, pick: fn(&Seen) -> usize) {
        let mut rx = self.seen.subscribe();
        let reached = tokio::time::timeout(
            Duration::from_secs(30),
            rx.wait_for(|seen| pick(seen) >= count),
        )
        .await;
        assert!(reached.is_ok(), "{count} requests never reached: {what}");
    }

    async fn placed(&self, count: usize) {
        self.until("their place", count, |s| s.placed).await;
    }

    async fn waiting(&self, count: usize) {
        self.until("waiting for their turn", count, |s| s.waiting)
            .await;
    }

    async fn reads(&self, count: usize) {
        self.until("the store read", count, |s| s.reads).await;
    }

    async fn entered(&self, count: usize) {
        self.until("their turn", count, |s| s.entered).await;
    }

    fn hold_reads(&self, on: bool) {
        self.held.lock().unwrap().0 = on;
        self.changed.notify_all();
    }

    fn hold_turns(&self, on: bool) {
        self.held.lock().unwrap().1 = on;
        self.changed.notify_all();
    }

    fn wait_while(&self, pick: fn(&(bool, bool)) -> bool) {
        // Bounded, so a test that fails while a step is held does not leave the runtime waiting on it for good.
        let g = self.held.lock().unwrap();
        let _ = self
            .changed
            .wait_timeout_while(g, Duration::from_secs(20), |h| pick(h))
            .unwrap();
    }
}

impl SecretHooks for Hooks {
    fn before_store_read(&self) {
        self.seen.send_modify(|s| s.reads += 1);
        self.wait_while(|h| h.0);
    }

    fn place_taken(&self) {
        self.seen.send_modify(|s| s.placed += 1);
    }

    fn awaiting_turn(&self) {
        self.seen.send_modify(|s| s.waiting += 1);
    }

    fn in_turn(&self) {
        self.seen.send_modify(|s| s.entered += 1);
        self.wait_while(|h| h.1);
        let message = self.panic_with.lock().unwrap().take();
        if let Some(m) = message {
            panic!("{m}");
        }
    }
}

/// The write queue is one per process and the tests of this file share it: a test that holds a write or a request at a step takes this
/// first, so the others' timing is the one its own requests make.
static QUEUE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Site {
    l: Listeners,
    bus: Arc<FakeBus>,
    store: Arc<Mutex<Store>>,
    host: Arc<Counting>,
    log: Arc<Capture>,
    root: PathBuf,
    dir: tempfile::TempDir,
}

async fn site(running: &[&str]) -> Site {
    site_with(running, cohost_dashboard::secrets::no_hooks()).await
}

async fn site_with(running: &[&str], hooks: Arc<dyn SecretHooks>) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let store = open_store_as(dir.path(), Some(TOKEN), true, Profile::Dashboard);
    let bus = FakeBus::new();
    let host = Arc::new(Counting::default());
    let mut app = build_app_in(
        store.clone(),
        root.clone(),
        dir.path().join("ui"),
        dir.path().join("docs"),
    );
    app.bus = bus.clone();
    let mut fo = FeedOptions::new(bus.clone());
    fo.stack = Arc::new(Running(running.iter().map(|s| s.to_string()).collect()));
    app.feed = Feed::new(fo);
    app.host = host.clone();
    app.secret_hooks = hooks;
    let (dispatch, log) = logged(dir.path());
    let l = start_listeners(ListenerOptions {
        router: routes::router(Arc::new(app)),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .with_subscriber(dispatch)
    .await
    .unwrap();
    Site {
        l,
        bus,
        store,
        host,
        log,
        root,
        dir,
    }
}

/// A site whose stored `tools` section holds the server `weather`.
async fn site_with_weather(running: &[&str]) -> Site {
    let s = site(running).await;
    s.set_servers(json!({"weather": {"url": "https://api.example.com/mcp"}}));
    s
}

impl Site {
    fn port(&self) -> u16 {
        self.l.full_addr.port()
    }

    fn lan(&self) -> u16 {
        self.l.lan_addr.port()
    }

    fn revision(&self) -> i64 {
        self.store.lock().unwrap().revision().unwrap()
    }

    /// The stored credentials, decrypted, by path.
    fn values(&self) -> BTreeMap<String, String> {
        self.store.lock().unwrap().secret_values().unwrap()
    }

    /// The revision, the credentials and the sections: unchanged text means nothing was written.
    fn snapshot(&self) -> String {
        let s = self.store.lock().unwrap();
        format!(
            "{} {:?} {:?}",
            s.revision().unwrap(),
            s.secret_values().unwrap(),
            s.sections().unwrap()
        )
    }

    fn sections_text(&self) -> String {
        format!("{:?}", self.store.lock().unwrap().sections().unwrap())
    }

    fn set_secrets(&self, secrets: &[(&str, &str)]) {
        let change = cohost_store::store::StoreChange {
            secrets: Some(
                secrets
                    .iter()
                    .map(|(k, v)| (k.to_string(), Some(v.to_string())))
                    .collect::<BTreeMap<_, _>>(),
            ),
            ..Default::default()
        };
        let r = self
            .store
            .lock()
            .unwrap()
            .write(&change, &Default::default())
            .unwrap();
        assert!(matches!(r, WriteResult::Committed { .. }));
    }

    fn set_servers(&self, servers: Value) {
        let r = self
            .store
            .lock()
            .unwrap()
            .set_key("tools.servers", &servers, &Default::default())
            .unwrap();
        assert!(matches!(r, WriteResult::Committed { .. }));
    }

    fn tools_section(&self) -> Value {
        self.store
            .lock()
            .unwrap()
            .sections()
            .unwrap()
            .get("tools")
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// Another program's write to the store's file, past the store's validation: the `tools` section as given (`null` removes it)
    /// and the revision raised.
    fn raw_tools(&self, doc: &Value) {
        let c = rusqlite::Connection::open(self.dir.path().join("data/store/cohost.db")).unwrap();
        c.busy_timeout(Duration::from_secs(5)).unwrap();
        raw_tools_on(&c, doc);
    }

    /// A second connection to the store's file, holding the write lock until it is committed, rolled back or dropped.
    fn hold_write_lock(&self) -> rusqlite::Connection {
        let c = rusqlite::Connection::open(self.dir.path().join("data/store/cohost.db")).unwrap();
        c.execute_batch("BEGIN IMMEDIATE").unwrap();
        c
    }

    fn projected(&self) -> bool {
        self.root.join("data").exists() || self.dir.path().join("data/projections").exists()
    }

    async fn request(&self, port: u16, path: &str, auth: Option<&str>, body: &[u8]) -> Resp {
        let bearer = auth.map(|t| format!("Bearer {t}"));
        let headers: Vec<(&str, &str)> = bearer
            .iter()
            .map(|b| ("authorization", b.as_str()))
            .collect();
        raw(port, "PUT", path, &headers, body).await
    }

    /// A `PUT` with the control token.
    async fn put(&self, path: &str, body: &Value) -> Resp {
        self.request(self.port(), path, Some(TOKEN), body.to_string().as_bytes())
            .await
    }

    async fn put_text(&self, path: &str, body: &str) -> Resp {
        self.request(self.port(), path, Some(TOKEN), body.as_bytes())
            .await
    }

    async fn put_as(&self, path: &str, body: &Value, token: Option<&str>) -> Resp {
        self.request(self.port(), path, token, body.to_string().as_bytes())
            .await
    }

    async fn get(&self, path: &str) -> Resp {
        get(self.port(), path).await
    }

    /// Every byte the server produced for a request and logged since the start, to be searched for a value.
    fn nowhere(&self, resps: &[&Resp], value: &str) {
        for r in resps {
            assert!(!r.head.contains(value), "a header leaked: {}", r.head);
            assert!(
                !String::from_utf8_lossy(&r.body).contains(value),
                "a body leaked: {}",
                r.text()
            );
        }
        assert!(
            !self.log.text().contains(value),
            "a log line leaked: {}",
            self.log.text()
        );
        assert!(
            !format!("{:?}", self.bus.appended()).contains(value),
            "an event leaked"
        );
    }
}

fn raw_tools_on(c: &rusqlite::Connection, doc: &Value) {
    if doc.is_null() {
        c.execute("DELETE FROM sections WHERE path = 'tools'", [])
            .unwrap();
    } else {
        c.execute(
            "INSERT INTO sections (path, doc, updated_at) VALUES ('tools', ?1, 'x') ON CONFLICT (path) DO UPDATE SET doc = excluded.doc",
            [doc.to_string()],
        )
        .unwrap();
    }
    c.execute_batch(
        "UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'",
    )
    .unwrap();
}

fn json_body(r: &Resp) -> Value {
    serde_json::from_slice(&r.body).unwrap_or_else(|_| panic!("not JSON: {}", r.text()))
}

fn is_json_no_store(r: &Resp) {
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
}

/// Polls for an effect that happens after the response is gone (a write that outlives its client), where no request is left to wait on.
async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn readers_of(path: &str) -> Vec<&'static str> {
    service_manifest()
        .iter()
        .filter(|u| u.secrets.contains(&path))
        .map(|u| u.id)
        .collect()
}

// ------------------------------------------------------------------------------------------------------------ single writes

// @spec DASH-SET-SECRET-001, DASH-SET-SECRET-008, DASH-SET-SECRET-010, DSRV-RTE-067, DSRV-RTE-070
#[tokio::test]
async fn a_set_stores_the_value_trimmed_encrypted_and_answers_ok_set_restart_changing_no_setting() {
    let s = site(&[]).await;
    let sections = s.sections_text();
    let r = s
        .put(
            &format!("/secrets/{OPENAI}"),
            &json!({"value": "  test-value-1\n"}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    is_json_no_store(&r);
    assert_eq!(r.text(), r#"{"ok":true,"set":true,"restart":[]}"#);
    assert_eq!(
        s.values(),
        BTreeMap::from([(OPENAI.into(), "test-value-1".to_string())])
    );
    for f in ["cohost.db", "cohost.db-wal"] {
        if let Ok(bytes) = std::fs::read(s.dir.path().join("data/store").join(f)) {
            assert!(
                !bytes.windows(12).any(|w| w == b"test-value-1"),
                "the value is stored encrypted in {f}"
            );
        }
    }
    assert_eq!(s.sections_text(), sections, "no setting changed");
    assert!(s.bus.appended().is_empty(), "nothing is published");
    assert!(!s.projected(), "no projection is written");
}

// @spec DASH-SET-SECRET-001
#[tokio::test]
async fn each_of_the_sixteen_wildcard_free_secret_paths_can_be_set_and_cleared() {
    let s = site(&[]).await;
    let free: Vec<&&str> = SECRET_PATHS.iter().filter(|p| !p.contains('*')).collect();
    assert_eq!(free.len(), 16);
    for p in free {
        if *p == BR_ID || *p == BR_SECRET {
            continue;
        }
        let r = s
            .put(
                &format!("/secrets/{p}"),
                &json!({"value": format!("v-{p}")}),
            )
            .await;
        assert_eq!(r.status, 200, "{p}");
        assert_eq!(s.values()[*p], format!("v-{p}"));
        let r = s
            .put(&format!("/secrets/{p}"), &json!({"value": null}))
            .await;
        assert_eq!(r.status, 200, "{p}");
        assert!(!s.values().contains_key(*p));
    }
    let both = s
        .put(
            "/secrets",
            &json!({"values": {BR_ID: "id", BR_SECRET: "sec"}}),
        )
        .await;
    assert_eq!(both.status, 200);
    assert_eq!(
        s.values(),
        BTreeMap::from([
            (BR_ID.into(), "id".to_string()),
            (BR_SECRET.into(), "sec".to_string())
        ])
    );
}

// @spec DASH-SET-SECRET-001
#[tokio::test]
async fn the_engine_secrets_are_secret_paths_of_the_schema_and_each_is_stored_trimmed() {
    let engine = [
        "ears.openai.api_key",
        "ears.nemotron.api_key",
        "ears.kyutai.api_key",
        "voice.openai.api_key",
        "voice.pocket.hf_token",
    ];
    let s = site(&[]).await;
    let schema = s.get("/config/schema").await;
    let schema = json_body(&schema);
    let advertised: Vec<String> = schema["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|x| {
            x["secrets"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| format!("{}.{}", x["path"].as_str().unwrap(), n.as_str().unwrap()))
                .collect::<Vec<_>>()
        })
        .collect();
    let sections = s.sections_text();
    for p in engine {
        assert!(
            advertised.iter().any(|a| a == p),
            "{p} is declared by a schema section"
        );
        let r = s
            .put(
                &format!("/secrets/{p}"),
                &json!({"value": format!("  v-{p}\n")}),
            )
            .await;
        assert_eq!(r.status, 200, "{p}");
        assert_eq!(json_body(&r)["set"], true);
        assert_eq!(s.values()[p], format!("v-{p}"));
    }
    assert_eq!(s.sections_text(), sections);
}

// @spec DASH-SET-SECRET-002, DASH-SET-SECRET-007
#[tokio::test]
async fn a_clear_deletes_the_credential_keeps_every_other_and_every_read_reports_it_not_set() {
    let s = site(&[]).await;
    s.set_secrets(&[(OPENAI, "test-old"), ("llm.claude.api_key", "test-claude")]);
    let r = s
        .put(&format!("/secrets/{OPENAI}"), &json!({"value": null}))
        .await;
    assert_eq!(r.text(), r#"{"ok":true,"set":false,"restart":[]}"#);
    assert_eq!(
        s.values(),
        BTreeMap::from([("llm.claude.api_key".into(), "test-claude".to_string())])
    );
    let keys = json_body(&s.get("/config/llm").await)["keys"].clone();
    assert_eq!(keys["openai.api_key"]["set"], false);
    assert_eq!(keys["claude.api_key"]["set"], true);
}

// @spec DASH-SET-SECRET-003
#[tokio::test]
async fn the_write_passes_the_one_gate_a_missing_or_wrong_token_is_a_json_401_and_nothing_is_written()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    for tok in [None, Some("wrong"), Some("")] {
        let r = s
            .put_as(
                &format!("/secrets/{OPENAI}"),
                &json!({"value": "test-never"}),
                tok,
            )
            .await;
        assert_eq!(r.status, 401, "{tok:?}");
        assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
        is_json_no_store(&r);
        assert_eq!(json_body(&r)["ok"], false);
    }
    let r = s
        .put_as("/secrets", &json!({"values": {OPENAI: "x"}}), None)
        .await;
    assert_eq!(r.status, 401);
    assert_eq!(s.snapshot(), before);
}

// @spec DASH-SET-SECRET-003, DASH-SET-SECRET-005
#[tokio::test]
async fn the_token_is_checked_before_the_path() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let body = json!({"value": null});
    assert_eq!(
        s.put_as("/secrets/access-check", &body, Some("wrong"))
            .await
            .status,
        401
    );
    assert_eq!(
        s.put_as("/secrets/access-check", &body, None).await.status,
        401
    );
    let ok = s.put("/secrets/access-check", &body).await;
    assert_eq!(ok.status, 404);
    is_json_no_store(&ok);
    assert_eq!(ok.text(), UNKNOWN);
    assert_eq!(s.snapshot(), before);
}

// @spec CFG-SEC-020, DASH-SET-SECRET-005
#[tokio::test]
async fn the_derived_ears_http_verifier_is_no_secret_path() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let r = s
        .put(
            "/secrets/ears.http.verifier",
            &json!({"value": "ab".repeat(32)}),
        )
        .await;
    assert_eq!((r.status, r.text().as_str()), (404, UNKNOWN));
    assert_eq!(s.snapshot(), before);
}

// @spec DASH-SET-SECRET-003, DASH-SET-SECRET-006, DSRV-RTE-065
#[tokio::test]
async fn after_the_token_the_refusals_come_in_the_order_size_utf8_path_body() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let huge = json!({"value": "x".repeat(70 * 1024)}).to_string();
    let url = format!("/secrets/{OPENAI}");
    let t = |path: &str, auth: Option<&str>, body: &[u8]| {
        let (s, path, auth, body) = (&s, path.to_string(), auth.map(String::from), body.to_vec());
        async move { s.request(s.port(), &path, auth.as_deref(), &body).await }
    };
    assert_eq!(
        t(&url, Some("wrong"), huge.as_bytes()).await.status,
        401,
        "token before size"
    );
    assert_eq!(t(&url, Some(TOKEN), huge.as_bytes()).await.status, 413);
    assert_eq!(
        t("/secrets/nope", Some(TOKEN), huge.as_bytes())
            .await
            .status,
        413,
        "size before path"
    );
    let not_utf8 = [b'{', b'"', 0xff, b'"', b'}'];
    for path in ["/secrets/nope", url.as_str()] {
        let r = t(path, Some(TOKEN), &not_utf8).await;
        assert_eq!(r.status, 400, "UTF-8 before the path: {path}");
        is_json_no_store(&r);
        assert_eq!(
            r.text(),
            r#"{"ok":false,"issues":[{"path":"","message":"the body is not valid UTF-8"}]}"#
        );
    }
    assert_eq!(
        t("/secrets/nope", Some(TOKEN), b"not json").await.status,
        404,
        "path before body"
    );
    assert_eq!(t(&url, Some(TOKEN), b"not json").await.status, 400);
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-065, DSRV-HTTP-008, DASH-SET-SECRET-006
#[tokio::test]
async fn a_body_over_the_cap_is_a_json_413_with_the_connection_closed_and_writes_nothing() {
    let s = site(&[]).await;
    let before = s.snapshot();
    for (path, body) in [
        (
            format!("/secrets/{OPENAI}"),
            json!({"value": "x".repeat(64 * 1024)}).to_string(),
        ),
        ("/secrets".to_string(), "x".repeat(70 * 1024)),
    ] {
        let r = s
            .request(s.port(), &path, Some(TOKEN), body.as_bytes())
            .await;
        assert_eq!(r.status, 413, "{path}");
        assert_eq!(r.text(), r#"{"ok":false,"detail":"body too large"}"#);
        is_json_no_store(&r);
        assert_eq!(r.header("connection").as_deref(), Some("close"));
    }
    assert_eq!(s.snapshot(), before);
}

// @spec DASH-SET-SECRET-005
#[tokio::test]
async fn a_path_that_is_not_a_secret_path_is_404_unknown_secret_with_bad_escapes_included() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let bad = [
        "llm",
        "llm.openai",
        "llm.openai.base_url",
        "llm.model",
        "voice.speed",
        "dashboard.port",
        "llm.openai.api_key.x",
        "LLM.OPENAI.API_KEY",
        "%20llm.openai.api_key",
        "llm.openai.api_key%20",
        "llm.openai.api_key%0A",
        "",
        "__proto__",
        "constructor",
        "prototype",
        "toString",
        "__proto__.polluted",
        "..%2F..%2Fetc%2Fpasswd",
        "..%2Fsecrets.yaml",
        "llm%2Eopenai%2Eapi_key%00",
        "llm.openai.api_key%",
        "%E0%A4%A",
        "%",
        "llm.openai.api_key%2F..",
    ];
    for p in bad {
        let r = s
            .put(&format!("/secrets/{p}"), &json!({"value": "test-never"}))
            .await;
        assert_eq!(r.status, 404, "{p}");
        is_json_no_store(&r);
        assert_eq!(r.text(), UNKNOWN, "{p}");
    }
    assert_eq!(s.snapshot(), before);
}

// @spec DASH-SET-SECRET-006
#[tokio::test]
async fn a_body_that_is_not_an_object_lacks_value_or_holds_an_unusable_value_is_400_and_nothing_is_written()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    let bodies = [
        "not json",
        "",
        "null",
        "[]",
        "\"x\"",
        "42",
        "{}",
        r#"{"other":"x"}"#,
        r#"{"value":""}"#,
        r#"{"value":"   \n\t "}"#,
        r#"{"value":5}"#,
        r#"{"value":true}"#,
        r#"{"value":["a"]}"#,
        r#"{"value":{"a":1}}"#,
        r#"{"value":"line1\nline2"}"#,
        r#"{"value":"line1\r\nline2"}"#,
        r#"{"value":"a\u0000b"}"#,
        r#"{"value":"\u0000"}"#,
        r#"{"value":"a\tb"}"#,
        r#"{"value":"a\u007fb"}"#,
        r#"{"value":"a\u0007b"}"#,
    ];
    for b in bodies {
        let r = s.put_text(&format!("/secrets/{OPENAI}"), b).await;
        assert_eq!(r.status, 400, "{b}");
        is_json_no_store(&r);
        let j = json_body(&r);
        assert_eq!(j["ok"], false);
        assert!(j["detail"].is_string(), "{b}");
        assert!(
            !r.text().contains("line1"),
            "the detail never carries the value"
        );
    }
    assert_eq!(s.snapshot(), before);
    // The details are Node's.
    let detail = |b: &str| {
        let s = &s;
        let b = b.to_string();
        async move { json_body(&s.put_text(&format!("/secrets/{OPENAI}"), &b).await)["detail"].clone() }
    };
    assert_eq!(
        detail("{}").await,
        "the body must be { value: <string | null> }"
    );
    assert_eq!(
        detail(r#"{"value":5}"#).await,
        "value must be a string, or null to clear the secret"
    );
    assert_eq!(
        detail(r#"{"value":" "}"#).await,
        "value is empty after trimming; to remove a secret, send null"
    );
    assert_eq!(
        detail(r#"{"value":"a\nb"}"#).await,
        "value must be a single line of printable characters"
    );
}

// @spec DASH-SET-SECRET-006
#[tokio::test]
async fn a_value_is_trimmed_by_the_javascript_rules_before_it_is_judged_and_stored() {
    let s = site(&[]).await;
    // U+FEFF and U+00A0 are whitespace to `trim`; U+0085 is not and is no C0 character either.
    let r = s
        .put_text(
            &format!("/secrets/{OPENAI}"),
            "{\"value\":\"\\ufeff\\u00a0 test-value-2 \\u2003\"}",
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(s.values()[OPENAI], "test-value-2");
    let r = s
        .put_text(
            &format!("/secrets/{OPENAI}"),
            "{\"value\":\"\\ufeff\\u00a0\\u3000\"}",
        )
        .await;
    assert_eq!(
        r.status, 400,
        "a value of whitespace only is empty after trimming"
    );
    let r = s
        .put_text(&format!("/secrets/{OPENAI}"), "{\"value\":\"a\\u0085b\"}")
        .await;
    assert_eq!(
        r.status, 200,
        "U+0085 is not a control character of the check"
    );
    assert_eq!(s.values()[OPENAI], "a\u{85}b");
}

// @spec DASH-SET-SECRET-007
#[tokio::test]
async fn a_stored_secret_is_reported_only_as_set_or_not_set() {
    let s = site(&[]).await;
    let before = json_body(&s.get("/config/llm").await);
    assert_eq!(before["keys"]["openai.api_key"]["set"], false);
    s.put(
        &format!("/secrets/{OPENAI}"),
        &json!({"value": "test-SHOWN-NOWHERE"}),
    )
    .await;
    let r = s.get("/config/llm").await;
    assert!(!r.text().contains("test-SHOWN-NOWHERE"));
    assert_eq!(json_body(&r)["keys"]["openai.api_key"]["set"], true);
}

// ------------------------------------------------------------------------------------------------ nothing leaks

const LEAK: &str = "test-LEAK-0123456789-unique";

// @spec DASH-SET-SECRET-007, DSRV-RTE-069
#[tokio::test]
async fn the_value_appears_in_no_response_header_body_log_line_or_event_on_success_or_on_any_refusal()
 {
    let s = site_with_weather(&[]).await;
    let mut seen: Vec<Resp> = Vec::new();
    let url = format!("/secrets/{OPENAI}");
    // The accepted write, the pair check, the unknown path, the per-entry check, a truncated body, the gate, the unknown server,
    // the unknown-path single form, a value of the wrong type that sits in a refused entry and the multi form's own refusals.
    seen.push(s.put(&url, &json!({"value": LEAK})).await);
    seen.push(
        s.put("/secrets", &json!({"values": {OPENAI: LEAK, BR_ID: LEAK}}))
            .await,
    );
    seen.push(
        s.put("/secrets", &json!({"values": {"nope.path": LEAK}}))
            .await,
    );
    seen.push(
        s.put(
            "/secrets",
            &json!({"values": {OPENAI: format!("{LEAK}\n{LEAK}")}}),
        )
        .await,
    );
    seen.push(
        s.put(&url, &json!({"value": format!("{LEAK}\n{LEAK}")}))
            .await,
    );
    seen.push(s.put_text(&url, &format!("{{\"value\": \"{LEAK}\"")).await);
    seen.push(s.put_as(&url, &json!({"value": LEAK}), Some("wrong")).await);
    seen.push(s.put("/secrets/unknown", &json!({"value": LEAK})).await);
    seen.push(
        s.put(&format!("/secrets/{OTHER}"), &json!({"value": LEAK}))
            .await,
    );
    seen.push(
        s.put("/secrets", &json!({"values": {OTHER: LEAK, OPENAI: LEAK}}))
            .await,
    );
    seen.push(
        s.put(&format!("/secrets/{BR_ID}"), &json!({"value": LEAK}))
            .await,
    );
    seen.push(
        s.put_text(
            &format!("/secrets/{OPENAI}"),
            &format!("{{\"value\":\"{LEAK}\",\"x\":{}}}", "[".repeat(600)),
        )
        .await,
    );
    seen.push(
        s.request(
            s.port(),
            &url,
            Some(TOKEN),
            format!("{{\"value\":\"{LEAK}\"}}{}", "x".repeat(70 * 1024)).as_bytes(),
        )
        .await,
    );
    let statuses: Vec<u16> = seen.iter().map(|r| r.status).collect();
    assert_eq!(
        statuses,
        [
            200, 400, 404, 400, 400, 400, 401, 404, 404, 404, 400, 400, 413
        ]
    );
    let refs: Vec<&Resp> = seen.iter().collect();
    s.nowhere(&refs, LEAK);
}

// @spec DASH-SET-SECRET-007, DASH-SET-SECRET-008, DSRV-RTE-068, DSRV-RTE-069
#[tokio::test]
async fn an_error_or_issue_that_carries_the_value_is_scrubbed_from_the_answer_and_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, log) = logged(dir.path());
    let values = secrets(&[LEAK, "test-second"]);
    let answers = tracing::dispatcher::with_default(&dispatch, || {
        let throw = StoreError::new(
            "busy",
            format!("the store refused {LEAK} and {LEAK}, then test-second, for no good reason"),
        );
        let issue = |path: &str, message: String| StoreIssue {
            path: path.into(),
            message,
        };
        vec![
            refusal(false, &values, Err(throw)),
            refusal(
                true,
                &values,
                Ok(WriteResult::Invalid {
                    issues: vec![
                        issue(OPENAI, format!("{LEAK} is not accepted")),
                        issue(BR_ID, "refused test-second".into()),
                    ],
                }),
            ),
            refusal(false, &values, Ok(WriteResult::Conflict { revision: 7 })),
            refusal(false, &values, Ok(WriteResult::Invalid { issues: vec![] })),
            refusal(false, &values, Ok(WriteResult::Committed { revision: 8 })),
        ]
    });
    let mut texts = Vec::new();
    for a in answers.iter().take(4) {
        let r = a.as_ref().expect("a refusal");
        assert_eq!(r.status().as_u16(), 500);
        assert_eq!(r.headers()["content-type"], "application/json");
        assert_eq!(r.headers()["cache-control"], "no-store");
    }
    assert!(answers[4].is_none(), "a commit is no refusal");
    for a in answers.into_iter().flatten() {
        let bytes = axum::body::to_bytes(a.into_body(), usize::MAX)
            .await
            .unwrap();
        texts.push(String::from_utf8(bytes.to_vec()).unwrap());
    }
    assert_eq!(
        texts[0],
        r#"{"ok":false,"detail":"the store refused [redacted] and [redacted], then [redacted], for no good reason"}"#
    );
    assert_eq!(
        texts[1],
        r#"{"ok":false,"detail":"llm.openai.api_key: [redacted] is not accepted; llm.bedrock.access_key_id: refused [redacted]"}"#
    );
    assert_eq!(texts[2], r#"{"ok":false,"detail":"the write failed"}"#);
    assert_eq!(texts[3], r#"{"ok":false,"detail":"the write failed"}"#);
    for t in &texts {
        assert!(!t.contains(LEAK) && !t.contains("test-second"), "{t}");
    }
    let lines = log.entries();
    let failed: Vec<&Value> = lines
        .iter()
        .filter(|l| l["msg"] == "secret write failed")
        .collect();
    assert_eq!(
        failed.len(),
        1,
        "one log line, for the thrown error only: {lines:?}"
    );
    assert_eq!(failed[0]["level"], 50);
    assert_eq!(
        failed[0]["detail"],
        "the store refused [redacted] and [redacted], then [redacted], for no good reason"
    );
    assert!(!log.text().contains(LEAK) && !log.text().contains("test-second"));
}

fn secrets(values: &[&str]) -> Vec<Secret> {
    values.iter().map(|v| Secret::new(Text::from(*v))).collect()
}

fn scrubbed(text: &str, values: &[&str]) -> String {
    scrub(&Text::from(text), &secrets(values))
        .as_str()
        .expect("well formed text")
        .to_string()
}

// @spec DSRV-RTE-069
#[test]
fn the_scrub_replaces_every_occurrence_of_each_value_in_request_order() {
    assert_eq!(
        scrubbed("a test-1 b test-1", &["test-1"]),
        "a [redacted] b [redacted]"
    );
    assert_eq!(
        scrubbed("test-12", &["test-1", "test-12"]),
        "[redacted]2",
        "the first value goes first"
    );
    assert_eq!(scrubbed("nothing here", &["test-1"]), "nothing here");
    assert_eq!(scrubbed("keep", &[]), "keep");
    assert_eq!(
        scrubbed("keep", &[""]),
        "keep",
        "an empty value replaces nothing"
    );
}

// @spec DSRV-RTE-069
#[test]
fn the_scrub_covers_a_value_that_holds_a_lone_surrogate_in_an_error_text_that_carries_it() {
    let lone = Secret::new(Text::from_units(vec![0x74, 0xD800, 0x75]));
    let text = Text::from_units(
        "refused <"
            .encode_utf16()
            .chain([0x74, 0xD800, 0x75])
            .chain("> twice <".encode_utf16())
            .chain([0x74, 0xD800, 0x75])
            .chain(">".encode_utf16())
            .collect(),
    );
    assert!(text.as_str().is_none(), "the text holds a lone surrogate");
    let out = scrub(&text, &[lone]);
    assert_eq!(
        out.as_str(),
        Some("refused <[redacted]> twice <[redacted]>")
    );
    // A value that is half of a surrogate pair is replaced inside a pair, as `replaceAll` over UTF-16 does.
    let half = Secret::new(Text::from_units(vec![0xD83D]));
    let out = scrub(&Text::from("a\u{1F600}b"), &[half]);
    assert!(out.as_str().is_none());
    assert_eq!(
        out,
        Text::from_units("a[redacted]".encode_utf16().chain([0xDE00, 0x62]).collect())
    );
}

// @spec DSRV-RTE-071
#[test]
fn a_secret_prints_a_placeholder_and_never_its_value() {
    let value = "test-value-1";
    let secret = Secret::new(Text::from(value));
    for printed in [
        format!("{secret:?}"),
        format!("{secret:#?}"),
        format!("{:?}", Some(&secret)),
        format!("{:?}", vec![secret.clone()]),
    ] {
        assert!(printed.contains(PLACEHOLDER), "{printed}");
        assert!(!printed.contains(value), "{printed}");
    }
}

/// The source of the secret routes without its unit tests.
fn secret_routes_source() -> String {
    let src =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/secrets.rs")).unwrap();
    src.split("#[cfg(test)]").next().unwrap().to_string()
}

// @spec DSRV-RTE-071
#[test]
fn the_secret_routes_source_formats_nothing_with_debug_and_raises_no_panic_of_its_own() {
    // The lines that may name one of these: the placeholder implementation and a fixed message on a value that is no secret.
    let allowed = [
        "f.write_str(PLACEHOLDER)",
        ".expect(\"an error is refused\")",
        ".expect(\"a place is taken once\")",
    ];
    let bad = [
        "{:?",
        "{:#?",
        "= ?",
        "(?",
        "dbg!",
        "panic!",
        ".unwrap()",
        "unreachable!",
        "todo!",
    ];
    for (n, line) in secret_routes_source().lines().enumerate() {
        let l = line.trim();
        if l.starts_with("//") || allowed.iter().any(|a| l.contains(a)) {
            continue;
        }
        for b in bad {
            assert!(!l.contains(b), "src/secrets.rs:{} holds `{b}`: {l}", n + 1);
        }
    }
}

// @spec DASH-SET-SECRET-008, DSRV-RTE-068, DSRV-RTE-069
#[tokio::test(flavor = "multi_thread")]
async fn a_write_the_store_cannot_make_is_500_with_the_errors_text_never_the_value_and_leaves_the_store_as_it_was()
 {
    let _serial = QUEUE.lock().await;
    let s = site(&[]).await;
    s.set_secrets(&[("llm.claude.api_key", "test-c")]);
    let before = s.snapshot();
    let lock = s.hold_write_lock();
    let r = s
        .put(&format!("/secrets/{OPENAI}"), &json!({"value": LEAK}))
        .await;
    assert_eq!(r.status, 500, "{}", r.text());
    is_json_no_store(&r);
    let j = json_body(&r);
    assert_eq!(j["ok"], false);
    assert!(j["detail"].as_str().unwrap().len() > 3, "{j}");
    s.nowhere(&[&r], LEAK);
    let lines = s.log.entries();
    assert_eq!(
        lines
            .iter()
            .filter(|l| l["msg"] == "secret write failed")
            .count(),
        1,
        "{lines:?}"
    );
    lock.execute_batch("ROLLBACK").unwrap();
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-069
#[tokio::test(flavor = "multi_thread")]
async fn a_one_character_value_blanks_that_character_in_the_text_of_a_store_error_as_the_node_server_does()
 {
    let _serial = QUEUE.lock().await;
    let s = site(&[]).await;
    let lock = s.hold_write_lock();
    let r = s
        .put(&format!("/secrets/{OPENAI}"), &json!({"value": "e"}))
        .await;
    lock.execute_batch("ROLLBACK").unwrap();
    assert_eq!(r.status, 500, "{}", r.text());
    let detail = json_body(&r)["detail"].as_str().unwrap().to_string();
    assert!(detail.contains("[redacted]"), "{detail}");
    assert!(!detail.replace("[redacted]", "").contains('e'), "{detail}");
}

// ------------------------------------------------------------------------------------------------ the queue

// @spec DASH-SET-SECRET-009, DSRV-RTE-066
#[tokio::test(flavor = "multi_thread")]
async fn requests_in_flight_are_applied_one_after_the_other_each_its_own_store_write() {
    let _serial = QUEUE.lock().await;
    let s = Arc::new(site(&[]).await);
    let rev = s.revision();
    let paths: Vec<&str> = SECRET_PATHS
        .iter()
        .copied()
        .filter(|p| *p != BR_ID && *p != BR_SECRET && !p.contains('*'))
        // The gate computes one token check at a time and lets four wait: a fifth at once is as many as it admits (DSRV-LAY-005).
        .take(5)
        .collect();
    let mut tasks = Vec::new();
    for p in &paths {
        let (s, p) = (s.clone(), p.to_string());
        tasks.push(tokio::spawn(async move {
            s.put(
                &format!("/secrets/{p}"),
                &json!({"value": format!("v-{p}")}),
            )
            .await
            .status
        }));
    }
    for t in tasks {
        assert_eq!(t.await.unwrap(), 200);
    }
    let want: BTreeMap<String, String> = paths
        .iter()
        .map(|p| (p.to_string(), format!("v-{p}")))
        .collect();
    assert_eq!(s.values(), want);
    assert_eq!(
        s.revision(),
        rev + paths.len() as i64,
        "one store transaction per request"
    );
}

// @spec DASH-SET-SECRET-009, DASH-SET-SECRET-012, DSRV-RTE-066, DSRV-RTE-067
#[tokio::test(flavor = "multi_thread")]
async fn the_pair_check_of_a_request_reads_the_credentials_the_request_before_it_left() {
    let _serial = QUEUE.lock().await;
    let hooks = Arc::new(Hooks::default());
    let s = Arc::new(site_with(&[], hooks.clone()).await);
    let lock = s.hold_write_lock();
    // The first request waits on the store; the second, judged alone against the empty store, would be half a pair, and after the first
    // it is a rotation. It is sent after the first has its place.
    let first = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(
                "/secrets",
                &json!({"values": {BR_ID: "id", BR_SECRET: "sec"}}),
            )
            .await
        })
    };
    hooks.entered(1).await;
    let second = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(&format!("/secrets/{BR_ID}"), &json!({"value": "id2"}))
                .await
        })
    };
    hooks.placed(2).await;
    lock.execute_batch("ROLLBACK").unwrap();
    let (first, second) = (first.await.unwrap(), second.await.unwrap());
    assert_eq!(
        (first.status, second.status),
        (200, 200),
        "{} {}",
        first.text(),
        second.text()
    );
    assert_eq!(
        s.values(),
        BTreeMap::from([
            (BR_ID.into(), "id2".to_string()),
            (BR_SECRET.into(), "sec".to_string())
        ])
    );
}

// @spec DSRV-RTE-066, DSRV-RTE-042
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_leaves_while_its_write_waits_in_the_queue_keeps_its_place_and_has_its_write_applied()
 {
    let _serial = QUEUE.lock().await;
    let hooks = Arc::new(Hooks::default());
    let s = Arc::new(site_with(&[], hooks.clone()).await);
    let rev = s.revision();
    let lock = s.hold_write_lock();
    let bearer = format!("Bearer {TOKEN}");
    let url = format!("/secrets/{OPENAI}");
    let first = {
        let s = s.clone();
        let url = url.clone();
        tokio::spawn(async move { s.put(&url, &json!({"value": "test-first"})).await })
    };
    hooks.entered(1).await;
    // The second client sends its whole request and goes away while the first write holds the queue.
    let leaver = send_whole(
        s.port(),
        "PUT",
        &url,
        &[("authorization", &bearer)],
        json!({"value": "test-second"}).to_string().as_bytes(),
    )
    .await;
    // The second request has its place once its body is read, so the client goes only after that.
    hooks.placed(2).await;
    drop(leaver);
    let third = {
        let s = s.clone();
        let url = url.clone();
        tokio::spawn(async move { s.put(&url, &json!({"value": "test-third"})).await })
    };
    hooks.placed(3).await;
    lock.execute_batch("ROLLBACK").unwrap();
    assert_eq!(first.await.unwrap().status, 200);
    assert_eq!(third.await.unwrap().status, 200);
    eventually("the second write was not applied", || {
        s.revision() == rev + 3
    })
    .await;
    assert_eq!(
        s.values()[OPENAI],
        "test-third",
        "the writes ran in arrival order"
    );
    assert_eq!(s.host.saved.load(Ordering::SeqCst), 3);
}

// @spec DSRV-RTE-066
#[tokio::test(flavor = "multi_thread")]
async fn a_write_that_fails_does_not_stop_the_writes_behind_it() {
    let _serial = QUEUE.lock().await;
    let hooks = Arc::new(Hooks::default());
    let s = Arc::new(site_with(&[], hooks.clone()).await);
    let lock = s.hold_write_lock();
    let url = format!("/secrets/{OPENAI}");
    let first = {
        let (s, url) = (s.clone(), url.clone());
        // Waits out every retry on the held lock and then fails.
        tokio::spawn(async move { s.put(&url, &json!({"value": "test-first"})).await })
    };
    hooks.entered(1).await;
    let second = {
        let (s, url) = (s.clone(), url.clone());
        tokio::spawn(async move { s.put(&url, &json!({"value": "test-second"})).await })
    };
    hooks.placed(2).await;
    let first = first.await.unwrap();
    assert_eq!(first.status, 500, "{}", first.text());
    lock.execute_batch("ROLLBACK").unwrap();
    assert_eq!(second.await.unwrap().status, 200);
    assert_eq!(s.values()[OPENAI], "test-second");
}

// @spec DSRV-RTE-066
#[tokio::test(flavor = "multi_thread")]
async fn a_request_whose_body_was_read_later_does_not_write_before_one_whose_store_read_is_slow() {
    let _serial = QUEUE.lock().await;
    let hooks = Arc::new(Hooks::default());
    let s = Arc::new(site_with(&[], hooks.clone()).await);
    s.set_servers(json!({"weather": {"url": "https://api.example.com/mcp"}}));
    // The first body is read first; its check of the token's server reads the store, which the hook holds.
    hooks.hold_reads(true);
    let first = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(
                "/secrets",
                &json!({"values": {WEATHER: "test-first", OPENAI: "test-first"}}),
            )
            .await
        })
    };
    hooks.reads(1).await;
    // The second needs no store read and so is ready at once.
    let second = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(
                &format!("/secrets/{OPENAI}"),
                &json!({"value": "test-second"}),
            )
            .await
        })
    };
    // The second has passed its checks and waits for its turn while the first is held in its own.
    hooks.waiting(1).await;
    assert_eq!(
        s.values().get(OPENAI),
        None,
        "nothing is written while the first is held"
    );
    hooks.hold_reads(false);
    let (first, second) = (first.await.unwrap(), second.await.unwrap());
    assert_eq!(
        (first.status, second.status),
        (200, 200),
        "{} {}",
        first.text(),
        second.text()
    );
    assert_eq!(
        s.values()[OPENAI],
        "test-second",
        "the write whose body was read second ran second"
    );
}

// @spec DSRV-RTE-066
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_request_in_the_queue_is_answered_at_once_and_delays_the_next_only_as_far_as_the_one_before_it()
 {
    let _serial = QUEUE.lock().await;
    let hooks = Arc::new(Hooks::default());
    let s = Arc::new(site_with(&[], hooks.clone()).await);
    s.set_servers(json!({"weather": {"url": "https://api.example.com/mcp"}}));
    hooks.hold_reads(true);
    let first = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(
                "/secrets",
                &json!({"values": {WEATHER: "test-first", OPENAI: "test-first"}}),
            )
            .await
        })
    };
    hooks.reads(1).await;
    // Refused by its own checks, with the first still held.
    let refused = s
        .put(&format!("/secrets/{OPENAI}"), &json!({"value": "   "}))
        .await;
    assert_eq!(refused.status, 400, "{}", refused.text());
    let third = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(
                &format!("/secrets/{OPENAI}"),
                &json!({"value": "test-third"}),
            )
            .await
        })
    };
    // The third has passed its checks and waits for its turn; only the first, held in its checks, is not waiting.
    hooks.waiting(1).await;
    assert_eq!(
        s.values().get(OPENAI),
        None,
        "the third waits for the first, not the refusal"
    );
    hooks.hold_reads(false);
    assert_eq!(first.await.unwrap().status, 200);
    assert_eq!(third.await.unwrap().status, 200);
    assert_eq!(s.values()[OPENAI], "test-third");
}

// @spec DSRV-RTE-066, DSRV-RTE-069
#[tokio::test(flavor = "multi_thread")]
async fn a_panic_in_a_turn_is_a_500_without_the_value_and_the_next_queued_request_still_runs() {
    let _serial = QUEUE.lock().await;
    let hooks = Arc::new(Hooks::default());
    let s = Arc::new(site_with(&[], hooks.clone()).await);
    let value = "test-value-1";
    *hooks.panic_with.lock().unwrap() = Some(format!("boom {value}"));
    hooks.hold_turns(true);
    let first = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(&format!("/secrets/{OPENAI}"), &json!({"value": value}))
                .await
        })
    };
    hooks.entered(1).await;
    let second = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(
                "/secrets/llm.claude.api_key",
                &json!({"value": "test-other"}),
            )
            .await
        })
    };
    hooks.waiting(2).await;
    hooks.hold_turns(false);
    let (first, second) = (first.await.unwrap(), second.await.unwrap());
    assert_eq!(first.status, 500, "{}", first.text());
    assert_eq!(first.text(), "boom [redacted]");
    s.nowhere(&[&first], value);
    assert!(
        s.log.entries().iter().any(|l| l["msg"] == "request failed"),
        "the failure is logged"
    );
    assert_eq!(
        second.status,
        200,
        "the next request ran: {}",
        second.text()
    );
    assert_eq!(s.values()["llm.claude.api_key"], "test-other");
}

// ------------------------------------------------------------------------------------------------ restart

// @spec DASH-SET-SECRET-001, MOD-CFG-015, MOD-MAN-015, DSRV-RTE-070
#[tokio::test]
async fn restart_lists_in_manifest_order_the_running_units_whose_secrets_list_declares_the_path() {
    let readers = readers_of(OPENAI);
    assert_eq!(readers, ["salience", "affect", "memory", "cortex", "eyes"]);
    let mut running: Vec<&str> = readers.iter().rev().copied().collect();
    running.push("voice");
    let s = site(&running).await;
    let r = s
        .put(&format!("/secrets/{OPENAI}"), &json!({"value": "test-1"}))
        .await;
    assert_eq!(json_body(&r)["restart"], json!(readers));
    let stopped = site(&[readers[0]]).await;
    let r = stopped
        .put(&format!("/secrets/{OPENAI}"), &json!({"value": "test-1"}))
        .await;
    assert_eq!(
        json_body(&r)["restart"],
        json!([readers[0]]),
        "only the running units"
    );
    let none = site(&[]).await;
    let r = none
        .put(&format!("/secrets/{OPENAI}"), &json!({"value": "test-1"}))
        .await;
    assert_eq!(json_body(&r)["restart"], json!([]));
}

// @spec DASH-SET-SECRET-001, MOD-MAN-015, DSRV-RTE-070
#[tokio::test]
async fn a_unit_that_reads_a_section_but_does_not_declare_the_path_is_not_restarted() {
    let all: Vec<&str> = service_manifest().iter().map(|u| u.id).collect();
    let s = site(&all).await;
    let restart_of = |body: Value, path: &'static str| {
        let s = &s;
        async move { json_body(&s.put(&format!("/secrets/{path}"), &body).await)["restart"].clone() }
    };
    assert_eq!(
        restart_of(json!({"value": "d"}), "connections.discord.token").await,
        json!(["connector-discord"])
    );
    assert_eq!(
        restart_of(json!({"value": "y"}), "chat.youtube.api_key").await,
        json!(["chat", "tools"])
    );
    assert_eq!(
        restart_of(json!({"value": "t"}), "chat.twitch.access_token").await,
        json!(["chat"])
    );
    assert_eq!(
        restart_of(json!({"value": "v"}), "voice.openai.api_key").await,
        json!(["voice"])
    );
    assert_eq!(
        restart_of(json!({"value": "hf"}), "voice.pocket.hf_token").await,
        json!([])
    );
    assert_eq!(
        restart_of(json!({"value": null}), "voice.pocket.hf_token").await,
        json!([])
    );
    let multi = s
        .put(
            "/secrets",
            &json!({"values": {"connections.discord.token": "d", "ears.openai.api_key": "e"}}),
        )
        .await;
    assert_eq!(
        json_body(&multi)["restart"],
        json!(["ears", "connector-discord"]),
        "the union in manifest order"
    );
}

// @spec DSRV-RTE-070, DSRV-RTE-054
#[tokio::test]
async fn the_config_host_is_told_of_each_committed_write_and_of_no_refusal() {
    let s = site(&[]).await;
    s.put(&format!("/secrets/{OPENAI}"), &json!({"value": "test-1"}))
        .await;
    s.put("/secrets", &json!({"values": {OPENAI: null}})).await;
    assert_eq!(s.host.saved.load(Ordering::SeqCst), 2);
    s.put(&format!("/secrets/{OPENAI}"), &json!({"value": ""}))
        .await;
    s.put("/secrets", &json!({"values": {"nope": "x"}})).await;
    s.put_as("/secrets", &json!({"values": {OPENAI: "x"}}), None)
        .await;
    assert_eq!(s.host.saved.load(Ordering::SeqCst), 2);
}

// ------------------------------------------------------------------------------------------------ guards and surfaces

// @spec DASH-SET-SECRET-003, DASH-HOST-004, DASH-HOST-005
#[tokio::test]
async fn host_and_origin_checks_apply_before_the_token() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let bearer = format!("Bearer {TOKEN}");
    let body = json!({"value": "test-never"}).to_string();
    let via = |extra: Vec<(&'static str, &'static str)>| {
        let (s, bearer, body) = (&s, bearer.clone(), body.clone());
        async move {
            let mut h = vec![("authorization", bearer.as_str())];
            h.extend(extra);
            raw(
                s.port(),
                "PUT",
                &format!("/secrets/{OPENAI}"),
                &h,
                body.as_bytes(),
            )
            .await
            .status
        }
    };
    assert_eq!(
        via(vec![
            ("host", "127.0.0.1"),
            ("origin", "http://evil.example")
        ])
        .await,
        403
    );
    assert_eq!(via(vec![("host", "rebind.example")]).await, 403);
    assert_eq!(s.snapshot(), before);
    assert_eq!(via(vec![("host", "127.0.0.1")]).await, 200);
}

// @spec DASH-SET-SECRET-010, DASH-HOST-002, DSRV-RTE-073
#[tokio::test]
async fn the_secret_routes_are_not_served_on_the_lan_listener_and_other_methods_are_the_404() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let body = json!({"value": "test-never"}).to_string();
    let multi = json!({"values": {OPENAI: "x"}}).to_string();
    let r = s
        .request(
            s.lan(),
            &format!("/secrets/{OPENAI}"),
            Some(TOKEN),
            body.as_bytes(),
        )
        .await;
    assert_eq!(r.status, 404);
    let r = s
        .request(s.lan(), "/secrets", Some(TOKEN), multi.as_bytes())
        .await;
    assert_eq!(r.status, 404);
    assert_eq!(s.snapshot(), before);
    let bearer = format!("Bearer {TOKEN}");
    for method in ["GET", "POST", "DELETE", "PATCH"] {
        for path in ["/secrets", "/secrets/", &format!("/secrets/{OPENAI}")] {
            let r = raw(s.port(), method, path, &[("authorization", &bearer)], b"{}").await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (404, "not found"),
                "{method} {path}"
            );
            assert_eq!(r.header("content-type"), None);
        }
    }
    assert_eq!(s.snapshot(), before);
}

// ------------------------------------------------------------------------------------------------ PUT /secrets

// @spec DASH-SET-SECRET-011
#[tokio::test]
async fn put_secrets_sets_and_clears_several_paths_in_one_store_write() {
    let s = site(&[]).await;
    s.set_secrets(&[("llm.claude.api_key", "test-c")]);
    let rev = s.revision();
    let r = s
        .put(
            "/secrets",
            &json!({"values": {OPENAI: " test-o ", "llm.claude.api_key": null, "vision.obs.password": "pw"}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    is_json_no_store(&r);
    assert_eq!(
        r.text(),
        r#"{"ok":true,"set":{"llm.openai.api_key":true,"llm.claude.api_key":false,"vision.obs.password":true},"restart":[]}"#
    );
    assert_eq!(
        s.values(),
        BTreeMap::from([
            (OPENAI.into(), "test-o".to_string()),
            ("vision.obs.password".into(), "pw".to_string())
        ])
    );
    assert_eq!(s.revision(), rev + 1, "one write");
}

// @spec DASH-SET-SECRET-011, DASH-SET-SECRET-003
#[tokio::test]
async fn put_secrets_is_gated_before_the_body_is_judged() {
    let s = site(&[]).await;
    let before = s.snapshot();
    assert_eq!(
        s.request(s.port(), "/secrets", Some("wrong"), b"not json")
            .await
            .status,
        401
    );
    assert_eq!(
        s.put_as("/secrets", &json!({"values": {OPENAI: "x"}}), None)
            .await
            .status,
        401
    );
    assert_eq!(s.put_text("/secrets", "not json").await.status, 400);
    assert_eq!(s.snapshot(), before);
}

// @spec DASH-SET-SECRET-011, DASH-SET-SECRET-006, DSRV-RTE-072
#[tokio::test]
async fn put_secrets_refuses_a_bad_body_an_unknown_path_or_an_unusable_value_with_nothing_written()
{
    let s = site(&[]).await;
    let before = s.snapshot();
    let deep = format!(
        "{{\"values\":{{\"{OPENAI}\":{}{}}}}}",
        "[".repeat(600),
        "]".repeat(600)
    );
    let bad: Vec<(String, u16)> = vec![
        ("not json".into(), 400),
        ("{}".into(), 400),
        (r#"{"values":null}"#.into(), 400),
        (r#"{"values":[]}"#.into(), 400),
        (r#"{"values":{}}"#.into(), 400),
        (r#"{"values":"x"}"#.into(), 400),
        (r#"{"value":"x"}"#.into(), 400),
        (r#"{"values":{"llm.openai.api_key":""}}"#.into(), 400),
        (r#"{"values":{"llm.openai.api_key":5}}"#.into(), 400),
        (r#"{"values":{"llm.openai.api_key":"a\nb"}}"#.into(), 400),
        (
            r#"{"values":{"llm.openai.api_key":"ok","llm.openai.base_url":"x"}}"#.into(),
            404,
        ),
        (
            r#"{"values":{"llm.openai.api_key":"ok","nope":"x"}}"#.into(),
            404,
        ),
        (r#"{"values":{"__proto__":"x"}}"#.into(), 404),
        (r#"{"values":{"constructor":"x"}}"#.into(), 404),
        (deep, 400),
    ];
    for (b, status) in &bad {
        let r = s.put_text("/secrets", b).await;
        assert_eq!(r.status, *status, "{}", &b[..b.len().min(80)]);
        is_json_no_store(&r);
        assert_eq!(json_body(&r)["ok"], false);
    }
    assert_eq!(s.snapshot(), before);
    // The answers' members are Node's.
    let r = s
        .put_text(
            "/secrets",
            r#"{"values":{"a":"x","llm.openai.api_key":"ok","5":"y","b":null}}"#,
        )
        .await;
    assert_eq!(
        r.text(),
        r#"{"ok":false,"detail":"unknown secret","paths":["5","a","b"]}"#,
        "integer-like keys first, as JavaScript orders them"
    );
    let r = s.put_text("/secrets", r#"{"values":{"llm.openai.api_key":"ok","llm.claude.api_key":"a\nb","vision.obs.password":""}}"#).await;
    assert_eq!(
        r.text(),
        r#"{"ok":false,"detail":"llm.claude.api_key: value must be a single line of printable characters","paths":["llm.claude.api_key"]}"#
    );
    let r = s.put_text("/secrets", "{}").await;
    assert_eq!(
        json_body(&r)["detail"],
        "the body must be { values: { <secret path>: <string | null>, ... } } with at least one path"
    );
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-072
#[tokio::test]
async fn a_single_write_nested_past_the_readers_depth_is_answered_as_a_body_that_is_not_an_object()
{
    let s = site(&[]).await;
    let deep = format!("{{\"value\":{}{}}}", "[".repeat(600), "]".repeat(600));
    let r = s.put_text(&format!("/secrets/{OPENAI}"), &deep).await;
    assert_eq!(r.status, 400);
    assert_eq!(
        json_body(&r)["detail"],
        "the body must be { value: <string | null> }"
    );
}

// ------------------------------------------------------------------------------------------------ the Bedrock pair

// @spec DASH-SET-SECRET-012, DSRV-RTE-067
#[tokio::test]
async fn a_request_that_would_leave_exactly_one_bedrock_credential_set_is_400_naming_both_paths() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let cases: Vec<(&str, String, Value)> = vec![
        (
            "single: the key id alone",
            format!("/secrets/{BR_ID}"),
            json!({"value": "id"}),
        ),
        (
            "single: the secret key alone",
            format!("/secrets/{BR_SECRET}"),
            json!({"value": "sec"}),
        ),
        (
            "multi: only one",
            "/secrets".into(),
            json!({"values": {BR_ID: "id", OPENAI: "k"}}),
        ),
        (
            "multi: one set, one cleared",
            "/secrets".into(),
            json!({"values": {BR_ID: "id", BR_SECRET: null}}),
        ),
    ];
    for (name, path, body) in cases {
        let r = s.put(&path, &body).await;
        assert_eq!(r.status, 400, "{name}");
        is_json_no_store(&r);
        let j = json_body(&r);
        assert_eq!(j["ok"], false);
        assert_eq!(j["paths"], json!([BR_ID, BR_SECRET]), "{name}");
        let detail = j["detail"].as_str().unwrap();
        assert!(
            detail.contains(BR_ID) && detail.contains(BR_SECRET),
            "{name}"
        );
        assert_eq!(
            detail,
            format!(
                "{BR_ID} and {BR_SECRET} must be set or cleared together: with only one of them set the services that build the model client refuse to start"
            )
        );
    }
    assert_eq!(s.snapshot(), before);
}

// @spec DASH-SET-SECRET-012
#[tokio::test]
async fn the_pair_is_judged_on_the_state_the_request_would_leave() {
    let s = site(&[]).await;
    assert_eq!(
        s.put(
            "/secrets",
            &json!({"values": {BR_ID: "id", BR_SECRET: "sec"}})
        )
        .await
        .status,
        200
    );
    assert_eq!(
        s.put(&format!("/secrets/{BR_ID}"), &json!({"value": "id2"}))
            .await
            .status,
        200,
        "rotate one while the other is set"
    );
    assert_eq!(
        s.values(),
        BTreeMap::from([
            (BR_ID.into(), "id2".to_string()),
            (BR_SECRET.into(), "sec".to_string())
        ])
    );
    assert_eq!(
        s.put(&format!("/secrets/{BR_SECRET}"), &json!({"value": null}))
            .await
            .status,
        400
    );
    assert_eq!(s.values().len(), 2);
    assert_eq!(
        s.put(
            "/secrets",
            &json!({"values": {BR_ID: null, BR_SECRET: null}})
        )
        .await
        .status,
        200
    );
    assert!(s.values().is_empty());
    assert_eq!(
        s.put(&format!("/secrets/{BR_ID}"), &json!({"value": null}))
            .await
            .status,
        200,
        "clearing a credential whose partner is empty leaves neither set"
    );
}

// @spec DASH-SET-SECRET-012
#[tokio::test]
async fn a_request_that_names_neither_credential_is_not_refused_for_a_half_set_pair_in_the_store() {
    let s = site(&[]).await;
    s.set_secrets(&[(BR_ID, "id")]);
    assert_eq!(
        s.put(&format!("/secrets/{OPENAI}"), &json!({"value": "test-1"}))
            .await
            .status,
        200
    );
}

// ------------------------------------------------------------------------------------------------ tools.servers.<name>.token

// @spec DASH-SET-SECRET-013
#[tokio::test]
async fn a_token_for_a_held_server_is_set_trimmed_and_cleared_and_restart_lists_the_tools_unit() {
    let readers = readers_of("tools.servers.*.token");
    assert_eq!(readers, ["tools"]);
    let sections: Vec<&str> = service_manifest()
        .iter()
        .filter(|u| u.config.contains(&"tools"))
        .map(|u| u.id)
        .collect();
    let mut running = sections.clone();
    running.reverse();
    running.push("voice");
    let s = site_with_weather(&running).await;
    let set = s
        .put(
            &format!("/secrets/{WEATHER}"),
            &json!({"value": "  test-mcp-1 "}),
        )
        .await;
    assert_eq!(set.status, 200, "{}", set.text());
    assert_eq!(set.text(), r#"{"ok":true,"set":true,"restart":["tools"]}"#);
    assert_eq!(
        s.values(),
        BTreeMap::from([(WEATHER.into(), "test-mcp-1".to_string())])
    );
    let clear = s
        .put(&format!("/secrets/{WEATHER}"), &json!({"value": null}))
        .await;
    assert_eq!(
        clear.text(),
        r#"{"ok":true,"set":false,"restart":["tools"]}"#
    );
    assert!(s.values().is_empty());
}

// @spec DASH-SET-SECRET-013
#[tokio::test]
async fn put_secrets_sets_a_held_servers_token_with_other_secrets_in_one_write() {
    let s = site_with_weather(&["tools"]).await;
    let rev = s.revision();
    let r = s
        .put(
            "/secrets",
            &json!({"values": {WEATHER: "test-mcp-2", OPENAI: "test-1"}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = json_body(&r);
    assert_eq!(j["set"], json!({WEATHER: true, OPENAI: true}));
    assert!(
        j["restart"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == "tools")
    );
    assert_eq!(s.revision(), rev + 1);
}

// @spec DASH-SET-SECRET-014
#[tokio::test]
async fn a_set_for_a_server_the_tools_section_does_not_hold_is_404_unknown_secret_and_writes_nothing()
 {
    let s = site_with_weather(&[]).await;
    let before = s.snapshot();
    let r = s
        .put(
            &format!("/secrets/{OTHER}"),
            &json!({"value": "test-mcp-3"}),
        )
        .await;
    assert_eq!((r.status, r.text().as_str()), (404, UNKNOWN));
    is_json_no_store(&r);
    assert_eq!(s.snapshot(), before);
    s.nowhere(&[&r], "test-mcp-3");
}

// @spec DASH-SET-SECRET-014, CFG-SEC-018
#[tokio::test]
async fn a_clear_for_a_server_the_section_does_not_hold_works_and_keeps_every_other_secret() {
    let s = site(&[]).await;
    s.set_secrets(&[(OPENAI, "test-keep")]);
    let r = s
        .put(&format!("/secrets/{OTHER}"), &json!({"value": null}))
        .await;
    assert_eq!(r.text(), r#"{"ok":true,"set":false,"restart":[]}"#);
    assert_eq!(
        s.values(),
        BTreeMap::from([(OPENAI.into(), "test-keep".to_string())])
    );
    // And with no tools section stored at all.
    s.raw_tools(&Value::Null);
    assert_eq!(
        s.put(&format!("/secrets/{OTHER}"), &json!({"value": null}))
            .await
            .status,
        200
    );
}

// @spec DASH-SET-SECRET-014, DASH-SET-SECRET-015
#[tokio::test]
async fn put_secrets_lets_a_clear_for_an_unknown_server_through_but_refuses_a_set_naming_the_path_and_applies_none()
 {
    let s = site_with_weather(&[]).await;
    let cleared = s
        .put(
            "/secrets",
            &json!({"values": {OTHER: null, WEATHER: "test-mcp-4"}}),
        )
        .await;
    assert_eq!(cleared.status, 200, "{}", cleared.text());
    assert_eq!(
        json_body(&cleared)["set"],
        json!({OTHER: false, WEATHER: true})
    );
    let before = s.snapshot();
    let refused = s
        .put(
            "/secrets",
            &json!({"values": {OTHER: "test-mcp-5", WEATHER: "test-mcp-6", OPENAI: null}}),
        )
        .await;
    assert_eq!(refused.status, 404);
    assert_eq!(
        refused.text(),
        format!(r#"{{"ok":false,"detail":"unknown secret","paths":["{OTHER}"]}}"#)
    );
    assert_eq!(
        s.snapshot(),
        before,
        "none of it applied, the clear included"
    );
}

// @spec DASH-SET-SECRET-013, DASH-SET-SECRET-014
#[tokio::test]
async fn the_stored_section_is_read_at_the_request_not_cached() {
    let s = site(&[]).await;
    s.raw_tools(&{
        let mut t = s.tools_section();
        t.as_object_mut().unwrap().remove("servers");
        t
    });
    let url = format!("/secrets/{WEATHER}");
    assert_eq!(
        s.put(&url, &json!({"value": "early"})).await.status,
        404,
        "not saved yet"
    );
    s.set_servers(json!({"weather": {"url": "https://api.example.com/mcp"}}));
    assert_eq!(s.put(&url, &json!({"value": "now"})).await.status, 200);
    s.set_servers(json!({}));
    assert!(
        s.values().is_empty(),
        "removing the server took its token with it"
    );
    assert_eq!(s.put(&url, &json!({"value": "again"})).await.status, 404);
    assert_eq!(s.put(&url, &json!({"value": null})).await.status, 200);
}

// @spec DASH-SET-SECRET-013, DASH-SET-SECRET-014
#[tokio::test]
async fn a_name_that_is_not_a_server_name_of_the_stored_section_is_never_a_set() {
    let s = site_with_weather(&[]).await;
    let long = "a".repeat(40);
    for name in [
        "Weather",
        "we_ather",
        "wea.ther",
        "constructor",
        "__proto__",
        long.as_str(),
        "",
    ] {
        let path = format!("tools.servers.{name}.token");
        let enc: String = path.bytes().map(|b| format!("%{b:02X}")).collect();
        let r = s
            .put(
                &format!("/secrets/{enc}"),
                &json!({"value": "test-x-secret"}),
            )
            .await;
        assert_eq!(r.status, 404, "{path}");
    }
    assert!(s.values().is_empty());
    for name in ["constructor", "__proto__", "toString"] {
        let r = s
            .put(
                &format!("/secrets/tools.servers.{name}.token"),
                &json!({"value": null}),
            )
            .await;
        assert!(r.status == 200 || r.status == 404, "{name}: {}", r.status);
    }
}

// @spec DASH-SET-SECRET-013, DASH-SET-SECRET-014
#[tokio::test]
async fn a_token_write_is_gated_before_the_stored_section_is_looked_at() {
    let s = site_with_weather(&[]).await;
    assert_eq!(
        s.put_as(
            &format!("/secrets/{WEATHER}"),
            &json!({"value": "x"}),
            Some("")
        )
        .await
        .status,
        401
    );
    assert_eq!(
        s.put_as(
            &format!("/secrets/{OTHER}"),
            &json!({"value": null}),
            Some("wrong")
        )
        .await
        .status,
        401
    );
    assert!(s.values().is_empty());
}

// @spec DASH-SET-SECRET-013, MOD-CFG-005
#[tokio::test]
async fn the_tools_section_reports_the_token_only_as_set_or_not_set() {
    let s = site_with_weather(&[]).await;
    assert_eq!(
        s.put(
            &format!("/secrets/{WEATHER}"),
            &json!({"value": "test-mcp-hidden-9"})
        )
        .await
        .status,
        200
    );
    let r = s.get("/config/tools").await;
    assert_eq!(r.status, 200);
    assert!(!r.text().contains("test-mcp-hidden-9"));
    let keys = json_body(&r)["keys"].clone();
    assert_eq!(keys["servers.weather.token"]["set"], true);
    assert!(keys["servers.weather.token"].get("value").is_none());
    assert!(keys.get("servers.*.token").is_none());
}

// @spec DASH-SET-SECRET-013, DASH-SET-SECRET-014
#[tokio::test]
async fn a_set_is_404_while_the_store_holds_no_tools_section_or_one_with_no_servers() {
    let none = site(&[]).await;
    none.raw_tools(&{
        let mut t = none.tools_section();
        t.as_object_mut().unwrap().remove("servers");
        t
    });
    assert_eq!(
        none.put(&format!("/secrets/{WEATHER}"), &json!({"value": "x-1"}))
            .await
            .status,
        404,
        "no servers"
    );
    let no_section = site(&[]).await;
    no_section.raw_tools(&Value::Null);
    assert_eq!(
        no_section
            .put(&format!("/secrets/{WEATHER}"), &json!({"value": "x-2"}))
            .await
            .status,
        404,
        "no tools section"
    );
    for s in [&none, &no_section] {
        let r = s
            .put(
                "/secrets",
                &json!({"values": {WEATHER: "x-4", OPENAI: "test-4"}}),
            )
            .await;
        assert_eq!(r.status, 404);
        assert_eq!(json_body(&r)["paths"], json!([WEATHER]));
        assert!(s.values().is_empty(), "nothing written");
    }
}

// @spec DASH-SET-SECRET-013, DSRV-RTE-068
#[tokio::test(flavor = "multi_thread")]
async fn a_server_removed_between_the_check_and_the_write_is_refused_by_the_store_as_an_unknown_secret()
 {
    let _serial = QUEUE.lock().await;
    for multi in [false, true] {
        let hooks = Arc::new(Hooks::default());
        let s = Arc::new(site_with(&[], hooks.clone()).await);
        s.set_servers(json!({"weather": {"url": "https://api.example.com/mcp"}}));
        let mut without = s.tools_section();
        without.as_object_mut().unwrap().remove("servers");
        let lock = s.hold_write_lock();
        let request = {
            let s = s.clone();
            tokio::spawn(async move {
                if multi {
                    s.put(
                        "/secrets",
                        &json!({"values": {WEATHER: "test-mcp-7", OPENAI: "test-7"}}),
                    )
                    .await
                } else {
                    s.put(
                        &format!("/secrets/{WEATHER}"),
                        &json!({"value": "test-mcp-7"}),
                    )
                    .await
                }
            })
        };
        // The request has passed the pre-check and waits on the store's lock; the lock's holder removes the servers and lets go.
        hooks.entered(1).await;
        raw_tools_on(&lock, &without);
        lock.execute_batch("COMMIT").unwrap();
        let r = request.await.unwrap();
        assert_eq!(r.status, 404, "{}", r.text());
        is_json_no_store(&r);
        let want = if multi {
            format!(r#"{{"ok":false,"detail":"unknown secret","paths":["{WEATHER}"]}}"#)
        } else {
            UNKNOWN.to_string()
        };
        assert_eq!(r.text(), want, "multi={multi}");
        assert!(
            s.values().is_empty(),
            "nothing was written, the other credential included"
        );
        s.nowhere(&[&r], "test-mcp-7");
    }
}

// ------------------------------------------------------------------------------------------------ run to the end

// @spec DSRV-RTE-042, DSRV-RTE-067
#[tokio::test(flavor = "multi_thread")]
async fn a_write_whose_client_goes_away_while_the_store_is_busy_still_commits() {
    let _serial = QUEUE.lock().await;
    let hooks = Arc::new(Hooks::default());
    let s = site_with(&["cortex"], hooks.clone()).await;
    let lock = s.hold_write_lock();
    let bearer = format!("Bearer {TOKEN}");
    let client = send_whole(
        s.port(),
        "PUT",
        &format!("/secrets/{OPENAI}"),
        &[("authorization", &bearer)],
        json!({"value": "test-1"}).to_string().as_bytes(),
    )
    .await;
    hooks.entered(1).await;
    drop(client);
    // Gives the server time to notice the client is gone; the write commits either way.
    tokio::time::sleep(Duration::from_millis(100)).await;
    lock.execute_batch("ROLLBACK").unwrap();
    eventually("the write was not committed", || {
        s.values().get(OPENAI).map(String::as_str) == Some("test-1")
    })
    .await;
    eventually("the host was not told", || {
        s.host.saved.load(Ordering::SeqCst) == 1
    })
    .await;
    assert!(!s.projected());
    assert!(s.bus.appended().is_empty());
}
