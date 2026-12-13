//! `GET /config/schema`, `GET /config/:section` and `PUT /config/:section`. Ported from `services/dashboard/test/settings.test.ts`
//! (MOD-CFG-001 to -022, DASH-SRV-CTRL-004, DASH-SET-031, -033, -035) with the rules of the crate (DSRV-RTE-044 to -057). Every test builds
//! its site in a fresh temporary directory: the store's data directory, the projections' root and the key all live inside it, and nothing
//! here names a path of the repository or of the developer's machine.
mod common;
use axum::response::Response;
use cohost_control::manifest::service_manifest;
use cohost_dashboard::avatar::{AvatarHost, AvatarModels};
use cohost_dashboard::bus::BoxFut;
use cohost_dashboard::config::{ConfigHost, Framing, Loadable, RendererSave};
use cohost_dashboard::feed::{BusReach, Feed, FeedOptions, StackLogBody, StackSource};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::models::ModelLimits;
use cohost_dashboard::routes;
use cohost_dashboard::routes::Fail;
use cohost_store::store::{Profile, Store, StoreChange};
use common::fake_bus::FakeBus;
use common::*;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::instrument::WithSubscriber;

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

/// One container of the stack status the host reads: its unit, whether it runs and the overrides it was started with.
struct Container {
    unit: &'static str,
    running: bool,
    overrides: Option<Vec<(&'static str, &'static str)>>,
}

/// A semaphore that starts with no permit.
struct Permits(tokio::sync::Semaphore);

impl Default for Permits {
    fn default() -> Self {
        Self(tokio::sync::Semaphore::new(0))
    }
}

/// A host with a list of loadable models and a stack status, which holds a lock over each `renderer` save as the applied view does and
/// records what follows a committed save.
#[derive(Default)]
struct TestHost {
    models: Vec<Loadable>,
    docker_ok: bool,
    containers: Vec<Container>,
    applied: Mutex<Vec<(Framing, Vec<Loadable>)>>,
    saved: AtomicUsize,
    /// The applied view's lock.
    lock: tokio::sync::Mutex<()>,
    /// How many times the models were listed.
    listings: AtomicUsize,
    /// While set, the next committed `renderer` save signals `reached` after its follow-up and waits for `release` before it lets go of the
    /// lock.
    gate_next: std::sync::atomic::AtomicBool,
    reached: Permits,
    release: Permits,
    /// Run once when the overrides of a section are asked for, which is after the revision check and before the write.
    between: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl ConfigHost for TestHost {
    fn running_overrides(&self, section: &str) -> Map<String, Value> {
        if let Some(step) = self.between.lock().unwrap().take() {
            step();
        }
        let mut out: Map<String, Value> = Map::new();
        if !self.docker_ok {
            return out;
        }
        for unit in service_manifest()
            .iter()
            .filter(|u| u.config.contains(&section))
        {
            let Some(c) = self
                .containers
                .iter()
                .find(|c| c.unit == unit.id && c.running)
            else {
                continue;
            };
            for (name, _) in c.overrides.iter().flatten() {
                let list = out.entry(name.to_string()).or_insert_with(|| json!([]));
                list.as_array_mut().unwrap().push(json!(unit.id));
            }
        }
        out
    }
    fn renderer_save<'a>(&'a self, save: RendererSave<'a>) -> BoxFut<'a, Result<Response, Fail>> {
        Box::pin(async move {
            let _lock = self.lock.lock().await;
            let models = self.models.clone();
            self.listings.fetch_add(1, Ordering::SeqCst);
            let models = tokio::task::spawn_blocking(move || models).await.unwrap();
            let outcome = save(models.clone()).await?;
            if let Some(committed) = outcome.committed {
                if let Some(framing) = committed.framing {
                    self.applied.lock().unwrap().push((framing, models));
                }
                self.saved.fetch_add(1, Ordering::SeqCst);
                if self.gate_next.swap(false, Ordering::SeqCst) {
                    self.reached.0.add_permits(1);
                    self.release.0.acquire().await.unwrap().forget();
                }
            }
            Ok(outcome.response)
        })
    }
    fn saved<'a>(&'a self) -> BoxFut<'a, ()> {
        self.saved.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }
}

struct Site {
    l: Listeners,
    bus: Arc<FakeBus>,
    store: Arc<Mutex<Store>>,
    root: PathBuf,
    dir: tempfile::TempDir,
    waits: Arc<BusyWaits>,
}

async fn site(running: &[&str]) -> Site {
    site_with(running, Profile::Other, None).await
}

/// A site over a store seeded from the examples, with the workspace root at `<temp>/ws`, which is not the store's data directory.
async fn site_with(running: &[&str], profile: Profile, host: Option<Arc<dyn ConfigHost>>) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let store = open_store_as(dir.path(), Some(TOKEN), true, profile);
    let bus = FakeBus::new();
    let mut app = build_app_in(
        store.clone(),
        root.clone(),
        dir.path().join("ui"),
        dir.path().join("docs"),
    );
    app.bus = bus.clone();
    let waits = BusyWaits::new();
    app.busy_wait = waits.hook();
    let mut fo = FeedOptions::new(bus.clone());
    fo.stack = Arc::new(Running(running.iter().map(|s| s.to_string()).collect()));
    app.feed = Feed::new(fo);
    if let Some(h) = host {
        app.host = h;
    }
    let (dispatch, _log) = logged(dir.path());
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
        root,
        dir,
        waits,
    }
}

const NOT_JSON: &str = r#"{"ok":false,"issues":[{"path":"","message":"the body is not JSON"}]}"#;
const SHAPE: &str = r#"{"ok":false,"issues":[{"path":"","message":"the body must be { etag: string, values: object, remove?: string[] }"}]}"#;
const UNKNOWN: &str = r#"{"ok":false,"detail":"unknown section"}"#;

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

    fn etag(&self) -> String {
        self.revision().to_string()
    }

    /// Everything a refused request must leave as it was: the revision, the sections, the credentials and the documents.
    fn snapshot(&self) -> String {
        let s = self.store.lock().unwrap();
        format!(
            "{} {:?} {:?} {:?} {:?}",
            s.revision().unwrap(),
            s.sections().unwrap(),
            s.secret_paths().unwrap(),
            s.expressions_raw().unwrap(),
            s.personality().unwrap()
        )
    }

    /// The stored document of a section, `null` when none is stored.
    fn section(&self, path: &str) -> Value {
        self.store
            .lock()
            .unwrap()
            .sections()
            .unwrap()
            .get(path)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// Another program's write to the store's file, past the store's validation (the way a hand-edited store comes about): the document
    /// of a section as given (`null` removes it) and the revision raised.
    fn raw_section(&self, path: &str, doc: &Value) {
        let c = rusqlite::Connection::open(self.dir.path().join("data/store/cohost.db")).unwrap();
        c.busy_timeout(Duration::from_secs(5)).unwrap();
        if doc.is_null() {
            c.execute("DELETE FROM sections WHERE path = ?1", [path])
                .unwrap();
        } else {
            c.execute(
                "INSERT INTO sections (path, doc, updated_at) VALUES (?1, ?2, 'x') ON CONFLICT (path) DO UPDATE SET doc = excluded.doc",
                (path, doc.to_string()),
            )
            .unwrap();
        }
        c.execute_batch(
            "UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'",
        )
        .unwrap();
    }

    fn set_secrets(&self, secrets: &[(&str, &str)]) {
        let change = StoreChange {
            secrets: Some(
                secrets
                    .iter()
                    .map(|(k, v)| (k.to_string(), Some(v.to_string())))
                    .collect::<BTreeMap<_, _>>(),
            ),
            ..StoreChange::default()
        };
        let r = self
            .store
            .lock()
            .unwrap()
            .write(&change, &Default::default())
            .unwrap();
        assert!(matches!(
            r,
            cohost_store::store::WriteResult::Committed { .. }
        ));
    }

    fn set_key(&self, path: &str, value: Value) {
        let r = self
            .store
            .lock()
            .unwrap()
            .set_key(path, &value, &Default::default())
            .unwrap();
        assert!(matches!(
            r,
            cohost_store::store::WriteResult::Committed { .. }
        ));
    }

    fn projected(&self) -> bool {
        self.root.join("data").exists() || self.dir.path().join("data/projections").exists()
    }

    async fn request(&self, method: &str, path: &str, auth: bool, body: &[u8]) -> Resp {
        let bearer = format!("Bearer {TOKEN}");
        let headers: Vec<(&str, &str)> = if auth {
            vec![("authorization", &bearer)]
        } else {
            vec![]
        };
        raw(self.port(), method, path, &headers, body).await
    }

    async fn get(&self, path: &str) -> Resp {
        get(self.port(), path).await
    }

    async fn get_json(&self, path: &str) -> Value {
        let r = self.get(path).await;
        assert_eq!(r.status, 200, "{path}: {}", r.text());
        json_body(&r)
    }

    /// A `PUT` with the control token.
    async fn put(&self, path: &str, body: &Value) -> Resp {
        self.request("PUT", path, true, body.to_string().as_bytes())
            .await
    }

    async fn put_text(&self, path: &str, body: &str) -> Resp {
        self.request("PUT", path, true, body.as_bytes()).await
    }

    fn entries(&self) -> usize {
        self.bus.appended().len()
    }

    /// A second connection to the store's file, holding the write lock until it is dropped or rolled back.
    fn hold_write_lock(&self) -> rusqlite::Connection {
        let c = rusqlite::Connection::open(self.dir.path().join("data/store/cohost.db")).unwrap();
        c.execute_batch("BEGIN IMMEDIATE").unwrap();
        c
    }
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

fn paths(issues: &Value) -> Vec<String> {
    let mut p: Vec<String> = issues
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["path"].as_str().unwrap().to_string())
        .collect();
    p.sort();
    p
}

fn declared() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in service_manifest() {
        for c in s.config {
            if !out.iter().any(|o| o == c) {
                out.push(c.to_string());
            }
        }
    }
    out.extend(["dashboard", "renderer", "stack", "desktop_audio"].map(String::from));
    out
}

fn readers(section: &str) -> Vec<&'static str> {
    service_manifest()
        .iter()
        .filter(|u| u.config.contains(&section))
        .map(|u| u.id)
        .collect()
}

async fn etag_of(s: &Site, section: &str) -> String {
    s.get_json(&format!("/config/{section}")).await["etag"]
        .as_str()
        .unwrap()
        .to_string()
}

// ---------------------------------------------------------------------------------------------------------- GET /config/schema

// @spec DSRV-RTE-045, DSRV-RTE-058, DSRV-RTE-059, MOD-CFG-001
#[tokio::test]
async fn the_schema_lists_every_declared_section_with_its_readers_schema_and_secrets_ungated_and_never_cached()
 {
    let s = site(&[]).await;
    let r = s.get("/config/schema").await;
    assert_eq!(r.status, 200);
    is_json_no_store(&r);
    let body = json_body(&r);
    assert_eq!(
        body.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["groups", "sections"]
    );
    let sections = body["sections"].as_array().unwrap();
    assert_eq!(
        sections
            .iter()
            .map(|x| x["path"].as_str().unwrap().to_string())
            .collect::<Vec<_>>(),
        declared()
    );
    for x in sections {
        let keys: Vec<&String> = x.as_object().unwrap().keys().collect();
        assert_eq!(keys[0], "path");
        assert_eq!(keys[keys.len() - 3..], ["services", "schema", "secrets"]);
    }
    let by = |p: &str| sections.iter().find(|x| x["path"] == p).unwrap();
    assert_eq!(by("stack")["services"], json!([]));
    assert_eq!(by("stack")["secrets"], json!([]));
    let mut props: Vec<&String> = by("stack")["schema"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    props.sort();
    assert_eq!(props, ["docker_bin", "gpu", "images"]);
    assert_eq!(by("renderer")["services"], json!([]));
    assert_eq!(by("dashboard")["services"], json!([]));
    // The section the app alone reads on the host (CFG-SCH-122): no unit, so a save of it restarts nothing.
    assert_eq!(by("desktop_audio")["services"], json!([]));
    assert_eq!(by("desktop_audio")["secrets"], json!([]));
    assert_eq!(by("llm")["services"], json!(readers("llm")));
    let mut llm: Vec<String> = by("llm")["secrets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().into())
        .collect();
    llm.sort();
    assert_eq!(
        llm,
        [
            "bedrock.access_key_id",
            "bedrock.secret_access_key",
            "claude.api_key",
            "openai.api_key"
        ]
    );
    assert!(
        by("llm")["schema"]["properties"]["provider"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("mock"))
    );
    assert!(r.text().starts_with(
        r#"{"groups":["Identity","Brain","Senses","Voice and body","System"],"sections":[{"path":"#
    ));
}

// @spec DSRV-RTE-058, MOD-CFG-001, MOD-CFG-019, MOD-CFG-020, MOD-CFG-021, MOD-CFG-022
#[tokio::test]
async fn the_schema_carries_the_groups_and_each_sections_presentation_with_the_help_as_the_schema_description()
 {
    let s = site(&[]).await;
    let body = s.get_json("/config/schema").await;
    let groups: Vec<&str> = body["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g.as_str().unwrap())
        .collect();
    assert_eq!(
        groups,
        ["Identity", "Brain", "Senses", "Voice and body", "System"]
    );
    let sections = body["sections"].as_array().unwrap();
    for x in sections {
        let p = x["path"].as_str().unwrap();
        assert!(
            x["title"].as_str().is_some_and(|t| !t.is_empty()),
            "{p}: title"
        );
        assert!(
            x["about"].as_str().is_some_and(|t| !t.is_empty()),
            "{p}: about"
        );
        assert!(groups.contains(&x["group"].as_str().unwrap()), "{p}: group");
        for (k, key) in x["keys"].as_object().unwrap() {
            assert!(
                key["help"].as_str().is_some_and(|h| !h.is_empty()),
                "{p}.{k}: help"
            );
        }
        assert_eq!(x.get("live").is_some(), p == "renderer", "{p}: live");
    }
    let by = |p: &str| sections.iter().find(|x| x["path"] == p).unwrap();
    assert_eq!(by("brain.working_memory_events")["page"], "brain.memory");
    assert!(by("llm").get("page").is_none());
    let llm = by("llm");
    assert_eq!(
        llm["keys"]["model"]["widget"],
        json!({"type": "model", "kind": "chat"})
    );
    assert_eq!(llm["keys"]["openai.base_url"]["sensitive"], true);
    assert_eq!(
        llm["schema"]["properties"]["model"]["description"],
        llm["keys"]["model"]["help"]
    );
    assert_eq!(
        llm["schema"]["properties"]["openai"]["properties"]["base_url"]["x-sensitive"],
        true
    );
    assert_eq!(
        by("voice")["keys"]["lang_code"]["widget"]["type"],
        "options"
    );
    assert_eq!(
        by("ears")["keys"]["sources"]["widget"],
        json!({"type": "sources"})
    );
    let reflexes = &by("brain.salience")["keys"]["reflexes"];
    let mut items: Vec<&String> = reflexes["items"].as_object().unwrap().keys().collect();
    items.sort();
    assert_eq!(
        items,
        ["cooldown_ms", "emotion", "gesture", "match", "on", "say"]
    );
    assert_eq!(
        by("brain.salience")["schema"]["properties"]["reflexes"]["items"]["properties"]["match"]["description"],
        reflexes["items"]["match"]["help"]
    );
    let renderer = by("renderer");
    assert_eq!(renderer["live"], true);
    assert_eq!(
        renderer["keys"]["model"]["widget"],
        json!({"type": "avatar-model"})
    );
    assert_eq!(
        renderer["keys"]["turn"]["widget"],
        json!({"type": "slider", "step": 1})
    );
}

// ---------------------------------------------------------------------------------------------------------- GET /config/:section

// @spec DSRV-RTE-045, DSRV-RTE-059, MOD-CFG-003
#[tokio::test]
async fn a_section_read_answers_the_revision_as_the_etag_keys_and_unknown_ungated_and_404_for_any_other_name()
 {
    let s = site(&[]).await;
    let r = s.get("/config/voice").await;
    assert_eq!(r.status, 200);
    is_json_no_store(&r);
    let j = json_body(&r);
    assert_eq!(
        j.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["section", "etag", "keys", "unknown"]
    );
    assert_eq!(j["section"], "voice");
    assert_eq!(j["etag"], s.etag());
    assert_eq!(j["keys"]["engine"]["source"], "literal");
    assert_eq!(j["keys"]["engine"]["value"], s.section("voice")["engine"]);
    assert_eq!(j["unknown"], json!([]));
    assert!(r.text().starts_with(&format!(
        r#"{{"section":"voice","etag":"{}","keys":{{"#,
        s.etag()
    )));
    assert_eq!(s.get("/config/brain.salience").await.status, 200);
    assert_eq!(s.get("/config/dashboard").await.status, 200);
    for name in [
        "/config/brain",
        "/config/nope",
        "/config/",
        "/config/schema/x",
    ] {
        let r = s.get(name).await;
        assert_eq!((r.status, r.text().as_str()), (404, UNKNOWN), "{name}");
        is_json_no_store(&r);
    }
}

// @spec MOD-CFG-004
#[tokio::test]
async fn a_key_the_stored_section_does_not_hold_is_a_default_and_one_it_holds_is_literal_with_its_raw_text()
 {
    let s = site(&[]).await;
    let mut voice = s.section("voice");
    voice["speed"] = json!(1.3);
    voice.as_object_mut().unwrap().remove("sample_rate");
    s.raw_section("voice", &voice);
    let keys = s.get_json("/config/voice").await["keys"].clone();
    assert_eq!(keys["speed"]["source"], "literal");
    assert_eq!(keys["speed"]["value"], 1.3);
    assert_eq!(keys["speed"]["raw"].as_str().unwrap().trim(), "1.3");
    assert_eq!(keys["sample_rate"]["source"], "default");
    assert!(keys["sample_rate"]["value"].is_number());
    assert_eq!(keys["sample_rate"]["editable"], true);
}

// @spec MOD-CFG-005
#[tokio::test]
async fn a_secret_key_never_appears_in_a_sections_answer_only_secret_and_set() {
    let s = site(&[]).await;
    s.set_secrets(&[("llm.openai.api_key", "sk-live-secret")]);
    let r = s.get("/config/llm").await;
    assert!(!r.text().contains("sk-live-secret"));
    let keys = json_body(&r)["keys"].clone();
    assert_eq!(keys["openai.api_key"]["set"], true);
    assert_eq!(keys["openai.api_key"]["secret"], true);
    assert_eq!(keys["claude.api_key"]["set"], false);
    assert_eq!(keys["openai.api_key"]["editable"], false);
    assert!(keys["openai.api_key"].get("value").is_none());
}

// @spec MOD-CFG-005
#[tokio::test]
async fn a_server_token_is_reported_once_per_server_the_stored_tools_section_holds() {
    let s = site(&[]).await;
    s.set_key(
        "tools.servers",
        json!({"home": {"url": "https://h.example/mcp"}, "work": {"url": "https://w.example/mcp"}}),
    );
    s.set_secrets(&[("tools.servers.home.token", "tok-home-SECRET")]);
    let r = s.get("/config/tools").await;
    assert!(!r.text().contains("tok-home-SECRET"));
    let keys = json_body(&r)["keys"].clone();
    assert_eq!(
        keys["servers.home.token"],
        json!({"secret": true, "editable": false, "set": true})
    );
    assert_eq!(
        keys["servers.work.token"],
        json!({"secret": true, "editable": false, "set": false})
    );
    assert!(keys.get("servers.ghost.token").is_none());
}

// @spec MOD-CFG-006
#[tokio::test]
async fn unknown_lists_the_dotted_paths_the_stored_section_holds_that_the_schema_does_not_define() {
    let s = site(&[]).await;
    let mut voice = s.section("voice");
    voice["legacy_key"] = json!(1);
    voice["openai"]["retired"] = json!(true);
    s.raw_section("voice", &voice);
    let mut unknown: Vec<String> = s.get_json("/config/voice").await["unknown"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().into())
        .collect();
    unknown.sort();
    assert_eq!(unknown, ["voice.legacy_key", "voice.openai.retired"]);
}

// ----------------------------------------------------------------------------------------------- the name and the method (044-046)

// @spec DSRV-RTE-044, DSRV-RTE-045
#[tokio::test]
async fn the_name_is_decoded_first_for_any_method_and_a_malformed_escape_is_the_unknown_section_404_before_everything()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    for method in ["GET", "PUT", "POST", "DELETE", "PATCH", "OPTIONS"] {
        for path in [
            "/config/%",
            "/config/voice%zz",
            "/config/%E0%A4%A",
            "/config/%FF",
        ] {
            let r = s.request(method, path, false, b"{nope").await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (404, UNKNOWN),
                "{method} {path}"
            );
            is_json_no_store(&r);
        }
    }
    // A well-formed escape is decoded: `%76oice` names voice.
    let r = s.get("/config/%76oice").await;
    assert_eq!(r.status, 200);
    assert_eq!(json_body(&r)["section"], "voice");
    assert_eq!(s.get("/config/voice%2Fx").await.status, 404);
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-045, DSRV-RTE-046
#[tokio::test]
async fn an_undeclared_name_is_the_404_before_the_gate_for_get_and_put_alike_and_schema_is_no_section_to_write()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    for path in [
        "/config/schema",
        "/config/nope",
        "/config/",
        "/config/brain",
        "/config/%73chema",
    ] {
        let r = s
            .request("PUT", path, false, br#"{"etag":"1","values":{}}"#)
            .await;
        assert_eq!((r.status, r.text().as_str()), (404, UNKNOWN), "PUT {path}");
        is_json_no_store(&r);
        assert!(r.header("www-authenticate").is_none());
        let r = s.put(path, &json!({"etag": s.etag(), "values": {}})).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (404, UNKNOWN),
            "authorized PUT {path}"
        );
    }
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-046
#[tokio::test]
async fn a_method_other_than_get_and_put_falls_to_the_plain_404_and_head_of_the_schema_with_it() {
    let s = site(&[]).await;
    for (method, path) in [
        ("POST", "/config/voice"),
        ("DELETE", "/config/voice"),
        ("PATCH", "/config/voice"),
        ("OPTIONS", "/config/voice"),
        ("POST", "/config/schema"),
        ("HEAD", "/config/schema"),
        ("POST", "/config/nope"),
        ("POST", "/config/"),
    ] {
        let r = s.request(method, path, true, b"").await;
        assert_eq!(r.status, 404, "{method} {path}");
        if method != "HEAD" {
            assert_eq!(r.text(), "not found", "{method} {path}");
        }
        assert!(r.header("content-type").is_none(), "{method} {path}");
    }
    // `/config` without a slash is no config route either.
    assert_eq!(s.get("/config").await.text(), "not found");
}

// @spec DSRV-RTE-057
#[tokio::test]
async fn no_config_route_is_served_on_the_lan_listener() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    let body = json!({"etag": s.etag(), "values": {"speed": 1.2}}).to_string();
    for (method, path, b) in [
        ("GET", "/config/schema", ""),
        ("GET", "/config/voice", ""),
        ("PUT", "/config/voice", body.as_str()),
        ("PUT", "/config/voice?dryRun=1", body.as_str()),
        ("GET", "/config/nope", ""),
        ("GET", "/config/%", ""),
    ] {
        let r = raw(s.lan(), method, path, &auth, b.as_bytes()).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (404, "not found"),
            "{method} {path}"
        );
    }
    assert_eq!(s.snapshot(), before);
}

// ----------------------------------------------------------------------------------------------------------- PUT: the checks

// @spec DSRV-RTE-048, MOD-CFG-007
#[tokio::test]
async fn a_put_is_gated_and_capped_at_64_kib_and_writes_nothing_otherwise() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let body = json!({"etag": s.etag(), "values": {"speed": 1.2}}).to_string();
    let r = s
        .request("PUT", "/config/voice", false, body.as_bytes())
        .await;
    assert_eq!((r.status, r.text().as_str()), (401, "unauthorized"));
    assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
    let r = raw(
        s.port(),
        "PUT",
        "/config/voice",
        &[("authorization", "Bearer wrong")],
        body.as_bytes(),
    )
    .await;
    assert_eq!(r.status, 401);
    assert_eq!(s.snapshot(), before);
    let big = json!({"etag": s.etag(), "values": {"fallback.lines": ["x".repeat(70 * 1024)]}})
        .to_string();
    let r = s.put_text("/config/voice", &big).await;
    assert_eq!((r.status, r.text().as_str()), (413, "body too large"));
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert_eq!(s.snapshot(), before);
    assert_eq!(
        s.put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.2}})
        )
        .await
        .status,
        200
    );
    assert_eq!(s.section("voice")["speed"], 1.2);
}

// @spec DSRV-RTE-048
#[tokio::test]
async fn the_checks_come_in_order_the_gate_the_size_utf8_json_then_the_shape_and_nothing_is_written()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    let big = "x".repeat(70 * 1024);
    // The gate before the size.
    assert_eq!(
        s.request("PUT", "/config/voice", false, big.as_bytes())
            .await
            .status,
        401
    );
    // The size before the body's text.
    assert_eq!(s.put_text("/config/voice", &big).await.status, 413);
    let r = s
        .request("PUT", "/config/voice", true, &[0xff, 0xfe, b'{'])
        .await;
    assert_eq!(r.status, 400);
    assert_eq!(
        r.text(),
        r#"{"ok":false,"issues":[{"path":"","message":"the body is not valid UTF-8"}]}"#
    );
    for body in ["not json", "", "{", "nul"] {
        let r = s.put_text("/config/voice", body).await;
        assert_eq!((r.status, r.text().as_str()), (400, NOT_JSON), "{body:?}");
        is_json_no_store(&r);
    }
    // A body nested past the depth the crate reads is not JSON (DSRV-EVT-014).
    let deep = format!("{}{}", "[".repeat(600), "]".repeat(600));
    assert_eq!(s.put_text("/config/voice", &deep).await.text(), NOT_JSON);
    let etag = s.etag();
    let shapes = [
        "null".to_string(),
        "[]".to_string(),
        "12".to_string(),
        r#""text""#.to_string(),
        json!({"values": {}}).to_string(),
        json!({"etag": 3, "values": {}}).to_string(),
        json!({"etag": etag}).to_string(),
        json!({"etag": etag, "values": []}).to_string(),
        json!({"etag": etag, "values": null}).to_string(),
        json!({"etag": etag, "values": "speed"}).to_string(),
        json!({"etag": etag, "values": {}, "remove": "speed"}).to_string(),
        json!({"etag": etag, "values": {}, "remove": null}).to_string(),
        json!({"etag": etag, "values": {}, "remove": [1]}).to_string(),
        json!({"etag": etag, "values": {}, "remove": ["a", null]}).to_string(),
    ];
    for body in shapes {
        let r = s.put_text("/config/voice", &body).await;
        assert_eq!((r.status, r.text().as_str()), (400, SHAPE), "{body}");
        is_json_no_store(&r);
    }
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-048, DASH-SRV-CTRL-004, MOD-CFG-007
#[tokio::test]
async fn a_save_that_changes_a_sensitive_key_is_gated_like_any_other_and_only_a_dry_run_is_not() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let values = json!({"openai.base_url": "https://example.invalid/v1"});
    let body = json!({"etag": s.etag(), "values": values}).to_string();
    let r = s
        .request("PUT", "/config/llm", false, body.as_bytes())
        .await;
    assert_eq!(r.status, 401);
    assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
    assert_eq!(s.snapshot(), before);
    let r = s
        .request("PUT", "/config/llm?dryRun=1", false, body.as_bytes())
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(s.snapshot(), before, "a dry run writes nothing");
    let r = s
        .put("/config/llm", &json!({"etag": s.etag(), "values": values}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        s.section("llm")["openai"]["base_url"],
        "https://example.invalid/v1"
    );
}

// @spec DSRV-RTE-048
#[tokio::test]
async fn only_a_first_dry_run_parameter_that_is_exactly_1_lifts_the_gate() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let body = json!({"etag": s.etag(), "values": {"speed": 1.2}}).to_string();
    for (query, gated) in [
        ("?dryRun=1", false),
        ("?dryRun=1&dryRun=0", false),
        ("?x=2&dryRun=1", false),
        ("?dryRun=%31", false),
        ("?dryRun=0&dryRun=1", true),
        ("?dryRun=true", true),
        ("?dryRun=", true),
        ("?dryRun", true),
        ("?dryrun=1", true),
        ("?dryRun=01", true),
        ("?dryRun=1%20", true),
        ("", true),
    ] {
        let r = s
            .request(
                "PUT",
                &format!("/config/voice{query}"),
                false,
                body.as_bytes(),
            )
            .await;
        if gated {
            assert_eq!(
                (r.status, r.text().as_str()),
                (401, "unauthorized"),
                "{query}"
            );
        } else {
            assert_eq!(r.status, 200, "{query}: {}", r.text());
            assert_eq!(json_body(&r)["dryRun"], true, "{query}");
        }
    }
    assert_eq!(s.snapshot(), before, "no dry run and no refusal wrote");
    // A dry-run parameter that is not 1 is a real save and so is gated, and with the token it writes.
    let r = s
        .put(
            "/config/voice?dryRun=true",
            &json!({"etag": s.etag(), "values": {"speed": 1.2}}),
        )
        .await;
    assert_eq!(r.status, 200);
    assert_eq!(json_body(&r)["ok"], true);
    assert!(json_body(&r).get("dryRun").is_none());
    assert_eq!(s.section("voice")["speed"], 1.2);
}

// @spec DSRV-RTE-049, MOD-CFG-008
#[tokio::test]
async fn a_stale_etag_is_a_409_carrying_the_current_revision_and_nothing_is_written() {
    let s = site(&[]).await;
    let stale = s.etag();
    s.set_key("cohost.timezone", json!("Asia/Tokyo"));
    let before = s.snapshot();
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": stale, "values": {"speed": 1.2}}),
        )
        .await;
    assert_eq!(r.status, 409);
    is_json_no_store(&r);
    assert_eq!(r.text(), format!(r#"{{"ok":false,"etag":"{}"}}"#, s.etag()));
    for etag in [
        "not-a-revision",
        "",
        "-1",
        "1e3",
        " 1",
        "٣",
        &format!("{}x", s.etag()),
    ] {
        let r = s
            .put(
                "/config/voice",
                &json!({"etag": etag, "values": {"speed": 1.2}}),
            )
            .await;
        assert_eq!(r.status, 409, "{etag:?}");
    }
    assert_eq!(s.snapshot(), before);
    // A zero-padded etag is the revision it spells.
    let padded = format!("000{}", s.etag());
    assert_eq!(
        s.put(
            "/config/voice",
            &json!({"etag": padded, "values": {"speed": 1.2}})
        )
        .await
        .status,
        200
    );
}

// @spec DSRV-RTE-049, DSRV-RTE-050
#[tokio::test]
async fn the_revision_is_checked_before_the_edit_and_a_stale_etag_with_a_bad_key_is_a_409() {
    let s = site(&[]).await;
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": "0", "values": {"nope": 1}}),
        )
        .await;
    assert_eq!(r.status, 409);
    let r = s
        .put(
            "/config/voice?dryRun=1",
            &json!({"etag": "stale", "values": {"speed": 1}}),
        )
        .await;
    assert_eq!(r.status, 409);
}

// @spec DSRV-RTE-049, DSRV-RTE-052, MOD-CFG-003, MOD-CFG-008, DASH-SET-031
#[tokio::test]
async fn the_etag_belongs_to_the_store_every_read_answers_the_same_one_and_a_write_to_any_section_replaces_it_for_all()
 {
    let s = site(&[]).await;
    let first = etag_of(&s, "voice").await;
    assert_eq!(etag_of(&s, "dashboard").await, first);
    let w = s
        .put(
            "/config/voice",
            &json!({"etag": first, "values": {"speed": 1.2}}),
        )
        .await;
    assert_eq!(w.status, 200);
    let next = json_body(&w)["etag"].as_str().unwrap().to_string();
    assert_ne!(next, first);
    assert_eq!(next, s.etag());
    assert_eq!(etag_of(&s, "dashboard").await, next);
    assert_eq!(
        s.put(
            "/config/dashboard",
            &json!({"etag": first, "values": {"port": 3010}})
        )
        .await
        .status,
        409
    );
    let second = s
        .put(
            "/config/dashboard",
            &json!({"etag": next, "values": {"port": 3010}}),
        )
        .await;
    assert_eq!(second.status, 200, "{}", second.text());
    let reread = s.get_json("/config/voice").await;
    assert_eq!(reread["etag"], json_body(&second)["etag"]);
    assert_eq!(reread["keys"]["speed"]["value"], 1.2);
}

// @spec DSRV-RTE-050, MOD-CFG-009
#[tokio::test]
async fn a_key_outside_the_schema_or_not_editable_is_a_400_naming_each_and_nothing_is_written() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let r = s
        .put(
            "/config/llm",
            &json!({"etag": s.etag(), "values": {"nope": 1, "openai.api_key": "x"}}),
        )
        .await;
    assert_eq!(r.status, 400);
    is_json_no_store(&r);
    let j = json_body(&r);
    assert_eq!(j["ok"], false);
    assert_eq!(paths(&j["issues"]), ["nope", "openai.api_key"]);
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-050, DSRV-RTE-063, MOD-CFG-009
#[tokio::test]
async fn remove_deletes_each_named_stored_key_an_unknown_key_included_so_the_default_applies_or_the_key_goes()
 {
    let s = site(&[]).await;
    let mut voice = s.section("voice");
    voice["speed"] = json!(1.4);
    voice["legacy_key"] = json!(1);
    s.raw_section("voice", &voice);
    let before = s.get_json("/config/voice").await;
    assert_eq!(before["unknown"], json!(["voice.legacy_key"]));
    assert_eq!(before["keys"]["speed"]["source"], "literal");
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {}, "remove": ["voice.legacy_key", "voice.speed"]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let after = s.section("voice");
    assert!(after.get("legacy_key").is_none() && after.get("speed").is_none());
    assert!(
        after.get("engine").is_some(),
        "every other stored key is kept"
    );
    let again = s.get_json("/config/voice").await;
    assert_eq!(again["unknown"], json!([]));
    assert_eq!(again["keys"]["speed"]["source"], "default");
}

// @spec DSRV-RTE-050, DSRV-RTE-063, MOD-CFG-012
#[tokio::test]
async fn an_edit_that_makes_the_settings_invalid_is_a_400_with_the_stores_issues_and_nothing_is_written()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": -1}}),
        )
        .await;
    assert_eq!(r.status, 400);
    is_json_no_store(&r);
    let j = json_body(&r);
    assert_eq!(j["ok"], false);
    assert_eq!(paths(&j["issues"]), ["voice.speed"]);
    assert!(j["issues"][0]["message"].is_string());
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-063, MOD-CFG-012
#[tokio::test]
async fn a_value_holding_a_name_placeholder_is_refused_never_substituted() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"voice": "${VOICE_NAME}"}}),
        )
        .await;
    assert_eq!(r.status, 400);
    assert!(
        json_body(&r)["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["path"].as_str().unwrap().starts_with("voice"))
    );
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-052, MOD-CFG-013
#[tokio::test]
async fn a_dry_run_runs_every_check_writes_nothing_and_answers_200_with_the_warnings() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let etag = s.etag();
    let r = s
        .put(
            "/config/dashboard?dryRun=1",
            &json!({"etag": etag, "values": {"port": 3010}}),
        )
        .await;
    assert_eq!(r.status, 200);
    is_json_no_store(&r);
    let j = json_body(&r);
    assert_eq!(
        j.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["ok", "dryRun", "warnings"]
    );
    assert_eq!(j["ok"], true);
    assert_eq!(j["dryRun"], true);
    let warnings = j["warnings"].as_array().unwrap();
    assert_eq!(
        warnings.len(),
        2,
        "the next-start notice and the new page address"
    );
    assert!(warnings[0].as_str().unwrap().contains("next start"));
    assert_eq!(s.snapshot(), before);
    assert_eq!(
        s.put(
            "/config/voice?dryRun=1",
            &json!({"etag": etag, "values": {"speed": -1}})
        )
        .await
        .status,
        400
    );
    assert_eq!(
        s.put(
            "/config/voice?dryRun=1",
            &json!({"etag": "stale", "values": {"speed": 1}})
        )
        .await
        .status,
        409
    );
    assert_eq!(s.snapshot(), before);
    assert_eq!(s.entries(), 0);
}

// @spec DSRV-RTE-060, DSRV-RTE-052, DSRV-RTE-053, MOD-CFG-010, MOD-CFG-014, MOD-CFG-015, MOD-CFG-016
#[tokio::test]
async fn a_valid_save_commits_through_the_stores_one_write_and_answers_the_new_etag_the_running_readers_and_the_warnings()
 {
    let s = site(&["voice", "salience"]).await;
    let others: Vec<(String, Value)> = s
        .store
        .lock()
        .unwrap()
        .sections()
        .unwrap()
        .into_iter()
        .filter(|(p, _)| p != "voice")
        .collect();
    let voice_before = s.section("voice");
    let rev = s.revision();
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.25, "voice": "bf_emma"}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    is_json_no_store(&r);
    assert_eq!(
        r.text(),
        format!(
            r#"{{"ok":true,"etag":"{}","restart":["voice"],"warnings":[]}}"#,
            rev + 1
        )
    );
    let mut expected = voice_before;
    expected["speed"] = json!(1.25);
    expected["voice"] = json!("bf_emma");
    assert_eq!(
        s.section("voice"),
        expected,
        "every other key of the section kept"
    );
    let after: Vec<(String, Value)> = s
        .store
        .lock()
        .unwrap()
        .sections()
        .unwrap()
        .into_iter()
        .filter(|(p, _)| p != "voice")
        .collect();
    assert_eq!(after, others, "every other section kept");
    assert_eq!(s.entries(), 0, "nothing is published");
    assert!(!s.projected(), "no projection is written");
    assert_eq!(
        s.store.lock().unwrap().secret_paths().unwrap(),
        Vec::<String>::new()
    );
    assert!(!s.root.join(".env").exists());
}

// @spec DSRV-RTE-060, MOD-CFG-010
#[tokio::test]
async fn a_save_of_a_section_the_store_does_not_hold_adds_it() {
    let s = site(&[]).await;
    s.raw_section("logging", &Value::Null);
    assert!(s.section("logging").is_null());
    let r = s
        .put(
            "/config/logging",
            &json!({"etag": s.etag(), "values": {"level": "debug"}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(s.section("logging"), json!({"level": "debug"}));
}

// @spec DSRV-RTE-052, MOD-CFG-015
#[tokio::test]
async fn restart_lists_the_running_units_that_read_the_section_in_manifest_order_and_none_when_nothing_runs()
 {
    let s = site(&["cortex", "salience", "memory", "affect", "voice"]).await;
    let r = s
        .put(
            "/config/llm",
            &json!({"etag": s.etag(), "values": {"temperature": 0.5}}),
        )
        .await;
    assert_eq!(
        json_body(&r)["restart"],
        json!(["salience", "affect", "memory", "cortex"])
    );
    let off = site(&[]).await;
    let r = off
        .put(
            "/config/llm",
            &json!({"etag": off.etag(), "values": {"temperature": 0.5}}),
        )
        .await;
    assert_eq!(json_body(&r)["restart"], json!([]));
}

// @spec DSRV-RTE-052, MOD-CFG-015
#[tokio::test]
async fn a_saved_tools_cohost_or_logging_section_restarts_exactly_the_running_units_that_read_it() {
    let s = site(&["tools", "cortex", "salience", "memory", "affect", "voice"]).await;
    let r = s
        .put(
            "/config/tools",
            &json!({"etag": s.etag(), "values": {"timeout_ms": 20000}}),
        )
        .await;
    assert_eq!(
        json_body(&r)["restart"],
        json!(["salience", "cortex", "tools"])
    );
    let s = site(&["chat", "cortex", "tools", "voice", "avatar"]).await;
    let r = s
        .put(
            "/config/cohost",
            &json!({"etag": s.etag(), "values": {"timezone": "America/New_York"}}),
        )
        .await;
    assert_eq!(json_body(&r)["restart"], json!(["chat", "cortex", "tools"]));
    let units = [
        "chat",
        "salience",
        "affect",
        "memory",
        "cortex",
        "tools",
        "voice",
        "avatar",
        "eyes",
        "ears",
        "mouth",
        "connector-discord",
    ];
    let mut running = units.to_vec();
    running.extend(["redis", "ollama"]);
    let s = site(&running).await;
    let r = s
        .put(
            "/config/logging",
            &json!({"etag": s.etag(), "values": {"level": "debug"}}),
        )
        .await;
    assert_eq!(json_body(&r)["restart"], json!(units));
}

// @spec DSRV-RTE-052, MOD-CFG-015
#[tokio::test]
async fn a_dashboard_save_says_it_applies_at_the_next_start_a_logging_save_offers_its_running_units_and_another_section_warns_of_nothing()
 {
    let s = site(&["cortex"]).await;
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"sample_rate": 24000}}),
        )
        .await;
    assert_eq!(json_body(&r)["warnings"], json!([]));
    let d = json_body(
        &s.put(
            "/config/dashboard",
            &json!({"etag": s.etag(), "values": {"port": 3010}}),
        )
        .await,
    );
    assert_eq!(d["restart"], json!([]));
    assert!(d["warnings"].as_array().unwrap().iter().any(|w| {
        let w = w.as_str().unwrap();
        w.contains("dashboard") && w.contains("next start")
    }));
    let l = json_body(
        &s.put(
            "/config/logging",
            &json!({"etag": s.etag(), "values": {"level": "debug"}}),
        )
        .await,
    );
    assert_eq!(l["restart"], json!(["cortex"]));
    assert_eq!(l["warnings"].as_array().unwrap().len(), 1);
    assert!(l["warnings"][0].as_str().unwrap().contains("next start"));
}

fn isolated_host(containers: Vec<Container>, docker_ok: bool) -> Arc<TestHost> {
    Arc::new(TestHost {
        docker_ok,
        containers,
        ..TestHost::default()
    })
}

fn container(
    unit: &'static str,
    overrides: Option<Vec<(&'static str, &'static str)>>,
    running: bool,
) -> Container {
    Container {
        unit,
        running,
        overrides,
    }
}

// @spec DSRV-RTE-054, MOD-CFG-018
#[tokio::test]
async fn a_running_unit_that_declares_the_section_and_was_started_with_an_override_is_listed_in_the_isolation_of_its_key()
 {
    let host = isolated_host(
        vec![
            container("avatar", Some(vec![("AVATAR_DRIVER", "null")]), true),
            container("cortex", Some(vec![("LLM_PROVIDER", "mock")]), true),
            container("voice", Some(vec![]), true),
            container("salience", None, true),
        ],
        true,
    );
    let s = site_with(&[], Profile::Other, Some(host)).await;
    let avatar = s.get_json("/config/avatar").await;
    assert_eq!(
        avatar["keys"]["driver"]["isolation"],
        json!({"name": "AVATAR_DRIVER", "overriddenBy": ["avatar"]})
    );
    let llm = s.get_json("/config/llm").await;
    assert_eq!(
        llm["keys"]["provider"]["isolation"],
        json!({"name": "LLM_PROVIDER", "overriddenBy": ["cortex"]})
    );
    let voice = s.get_json("/config/voice").await;
    let iso = &voice["keys"]["engine"]["isolation"];
    assert!(
        iso.is_null() || iso["overriddenBy"] == json!([]),
        "an empty overrides object overrides nothing"
    );
}

// @spec DSRV-RTE-054, MOD-CFG-018
#[tokio::test]
async fn a_unit_that_does_not_declare_the_section_is_not_running_or_runs_while_docker_is_unavailable_is_never_listed()
 {
    let listed = |containers: Vec<Container>, docker_ok: bool| async move {
        let s = site_with(
            &[],
            Profile::Other,
            Some(isolated_host(containers, docker_ok)),
        )
        .await;
        let j = s.get_json("/config/avatar").await;
        j["keys"]["driver"]["isolation"]["overriddenBy"].clone()
    };
    let none = |v: Value| v.is_null() || v == json!([]);
    assert!(
        none(
            listed(
                vec![container(
                    "cortex",
                    Some(vec![("AVATAR_DRIVER", "null")]),
                    true
                )],
                true
            )
            .await
        ),
        "cortex does not declare avatar"
    );
    assert!(
        none(
            listed(
                vec![container(
                    "avatar",
                    Some(vec![("AVATAR_DRIVER", "null")]),
                    false
                )],
                true
            )
            .await
        ),
        "not running"
    );
    assert!(
        none(
            listed(
                vec![container(
                    "avatar",
                    Some(vec![("AVATAR_DRIVER", "null")]),
                    true
                )],
                false
            )
            .await
        ),
        "Docker unavailable"
    );
    assert!(
        none(listed(vec![container("avatar", None, true)], true).await),
        "overrides unread"
    );
}

// @spec DSRV-RTE-050, DSRV-RTE-052, MOD-CFG-015
#[tokio::test]
async fn a_save_of_a_key_an_isolated_running_unit_overrides_warns_naming_the_key_the_unit_and_the_start_without_isolation()
 {
    let host = isolated_host(
        vec![container(
            "avatar",
            Some(vec![("AVATAR_DRIVER", "null")]),
            true,
        )],
        true,
    );
    let s = site_with(&["avatar"], Profile::Other, Some(host)).await;
    let dry = json_body(
        &s.put(
            "/config/avatar?dryRun=1",
            &json!({"etag": s.etag(), "values": {"driver": "vmc"}}),
        )
        .await,
    );
    let warnings = dry["warnings"].as_array().unwrap().clone();
    assert_eq!(warnings.len(), 1);
    let w = warnings[0].as_str().unwrap();
    assert!(
        w.contains("avatar.driver") && w.contains("avatar is running isolated with AVATAR_DRIVER"),
        "{w}"
    );
    let real = s
        .put(
            "/config/avatar",
            &json!({"etag": s.etag(), "values": {"driver": "vmc"}}),
        )
        .await;
    assert_eq!(real.status, 200, "{}", real.text());
    assert_eq!(json_body(&real)["warnings"], json!(warnings));
}

// @spec DSRV-RTE-058, DSRV-RTE-059, DSRV-RTE-052, MOD-CFG-017
#[tokio::test]
async fn no_config_response_an_error_or_an_issue_message_included_holds_a_secret_value() {
    let s = site(&[]).await;
    s.set_secrets(&[("llm.openai.api_key", "sk-live-secret")]);
    let mut seen = String::new();
    seen += &s.get("/config/schema").await.text();
    seen += &s.get("/config/llm").await.text();
    seen += &s.get("/config/nope").await.text();
    seen += &s
        .put(
            "/config/llm",
            &json!({"etag": s.etag(), "values": {"openai.api_key": "sk-live-secret"}}),
        )
        .await
        .text();
    seen += &s
        .put(
            "/config/llm",
            &json!({"etag": "stale", "values": {"temperature": 0.5}}),
        )
        .await
        .text();
    seen += &s
        .put(
            "/config/llm",
            &json!({"etag": s.etag(), "values": {"temperature": -1}}),
        )
        .await
        .text();
    seen += &s
        .put(
            "/config/llm?dryRun=1",
            &json!({"etag": s.etag(), "values": {"temperature": 0.5}}),
        )
        .await
        .text();
    assert!(!seen.contains("sk-live-secret"));
}

// @spec DSRV-RTE-050, DSRV-RTE-053, MOD-CFG-016
#[tokio::test]
async fn the_routes_never_write_a_credential_and_never_touch_the_env_file() {
    let s = site(&["voice"]).await;
    s.set_secrets(&[("llm.openai.api_key", "sk-secret")]);
    assert_eq!(
        s.put(
            "/config/llm",
            &json!({"etag": s.etag(), "values": {"openai.api_key": "pasted"}})
        )
        .await
        .status,
        400,
        "a secret key in a PUT is refused"
    );
    assert_eq!(
        s.put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.1}})
        )
        .await
        .status,
        200
    );
    assert_eq!(
        s.store
            .lock()
            .unwrap()
            .secret("llm.openai.api_key")
            .unwrap()
            .as_deref(),
        Some("sk-secret")
    );
    assert_eq!(
        s.store.lock().unwrap().secret_paths().unwrap(),
        ["llm.openai.api_key"]
    );
    assert!(!s.root.join(".env").exists());
    assert!(!s.dir.path().join(".env").exists());
}

// @spec DSRV-RTE-060, DSRV-RTE-061, MOD-CFG-014
#[tokio::test]
async fn a_failed_write_is_a_500_with_the_error_text_and_a_dry_run_is_one_attempt() {
    let s = site_with(&[], Profile::Dashboard, None).await;
    let before = s.snapshot();
    s.waits.instant();
    let lock = s.hold_write_lock();
    let r = s
        .put(
            "/config/voice?dryRun=1",
            &json!({"etag": s.etag(), "values": {"speed": 1.5}}),
        )
        .await;
    assert_eq!(
        s.waits.recorded(),
        Vec::<u64>::new(),
        "a dry run does not retry"
    );
    assert_eq!(r.status, 500);
    is_json_no_store(&r);
    let j = json_body(&r);
    assert_eq!(j["ok"], false);
    assert!(
        j["detail"]
            .as_str()
            .unwrap()
            .contains("another program is writing"),
        "{j}"
    );
    // A real save waits out the busy store with the waits of DSRV-RTE-026 and fails the same way.
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.5}}),
        )
        .await;
    assert_eq!(
        s.waits.recorded(),
        [50, 100, 200, 400, 800],
        "the waits of 50 to 800 ms were asked for"
    );
    assert_eq!(r.status, 500);
    assert!(
        json_body(&r)["detail"]
            .as_str()
            .unwrap()
            .contains("another program is writing")
    );
    lock.execute_batch("ROLLBACK").unwrap();
    assert_eq!(s.snapshot(), before);
}

// @spec DSRV-RTE-063, MOD-CFG-009, MOD-CFG-010, MOD-CFG-012
#[tokio::test]
async fn while_the_stored_section_holds_an_unknown_key_a_save_that_does_not_remove_it_is_refused_naming_it_and_one_that_removes_it_is_written()
 {
    let s = site(&[]).await;
    let mut voice = s.section("voice");
    voice["legacy_key"] = json!(1);
    s.raw_section("voice", &voice);
    let before = s.snapshot();
    let dashboard = s.section("dashboard");
    let refused = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.1}}),
        )
        .await;
    assert_eq!(refused.status, 400);
    assert_eq!(paths(&json_body(&refused)["issues"]), ["voice.legacy_key"]);
    assert_eq!(s.snapshot(), before);
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.1}, "remove": ["voice.legacy_key"]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(s.section("voice").get("legacy_key").is_none());
    assert_eq!(s.section("voice")["speed"], 1.1);
    assert_eq!(s.section("dashboard"), dashboard, "another section is kept");
}

// @spec DSRV-RTE-052, DASH-SET-035, MOD-CFG-001
#[tokio::test]
async fn the_stack_section_is_read_checked_and_saved_like_any_other_and_a_save_of_it_lists_no_unit_to_restart()
 {
    let s = site(&["voice", "tts"]).await;
    let r = s.get_json("/config/stack").await;
    assert!(r["keys"].get("gpu").is_some() && r["keys"].get("docker_bin").is_some());
    assert_eq!(
        s.put(
            "/config/stack",
            &json!({"etag": s.etag(), "values": {"docker_bin": "/usr/bin/evil"}})
        )
        .await
        .status,
        400
    );
    let saved = s
        .put(
            "/config/stack",
            &json!({"etag": s.etag(), "values": {"gpu": "off"}}),
        )
        .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(json_body(&saved)["restart"], json!([]));
    assert_eq!(s.section("stack")["gpu"], "off");
}

// ------------------------------------------------------------------------------------------------ the renderer section (054, 055)

fn lookup_host(models: &[(&str, &str)]) -> Arc<TestHost> {
    Arc::new(TestHost {
        models: models
            .iter()
            .map(|(n, v)| Loadable {
                name: n.to_string(),
                version: v.to_string(),
            })
            .collect(),
        docker_ok: true,
        ..TestHost::default()
    })
}

const MODEL_REFUSED: &str = r#"{"ok":false,"issues":[{"path":"renderer.model","message":"renderer.model must be empty or the name of a stored model that loads; Hana is not one"}]}"#;

// @spec DSRV-RTE-054, DSRV-RTE-055
#[tokio::test]
async fn with_no_model_that_loads_a_renderer_save_naming_one_is_refused_a_dry_run_included_and_a_blank_model_is_written()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    for path in ["/config/renderer", "/config/renderer?dryRun=1"] {
        let r = s
            .put(
                path,
                &json!({"etag": s.etag(), "values": {"model": "Hana"}}),
            )
            .await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (400, MODEL_REFUSED),
            "{path}"
        );
        is_json_no_store(&r);
    }
    assert_eq!(s.snapshot(), before);
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"model": "", "zoom": 1.5}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(s.section("renderer")["zoom"], 1.5);
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"turn": 5}}),
        )
        .await;
    assert_eq!(
        r.status,
        200,
        "a section that leaves the model blank is written: {}",
        r.text()
    );
}

// @spec DSRV-RTE-055
#[tokio::test]
async fn the_model_check_follows_the_etag_and_the_edit_and_precedes_any_write_and_the_edited_section_decides()
 {
    let s = site(&[]).await;
    // The etag first.
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": "stale", "values": {"model": "Hana"}}),
        )
        .await;
    assert_eq!(r.status, 409);
    // The edit's own issues first.
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"model": "Hana", "nope": 1}}),
        )
        .await;
    assert_eq!(
        (r.status, paths(&json_body(&r)["issues"])),
        (400, vec!["nope".to_string()])
    );
    // A stored model the request does not send still decides: the section as the save would leave it.
    s.set_key("renderer.model", json!("Stored.vrm"));
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"zoom": 1.2}}),
        )
        .await;
    assert_eq!(r.status, 400);
    assert!(
        json_body(&r)["issues"][0]["message"]
            .as_str()
            .unwrap()
            .ends_with("; Stored.vrm is not one")
    );
    // Removing the model leaves it blank.
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"zoom": 1.2}, "remove": ["renderer.model"]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

// @spec DSRV-RTE-054, DSRV-RTE-055
#[tokio::test]
async fn a_model_the_host_lists_is_accepted_without_regard_to_ascii_case_and_the_host_hears_of_a_committed_save_only()
 {
    let host = lookup_host(&[("Hana.vrm", "v1")]);
    let s = site_with(&[], Profile::Other, Some(host.clone())).await;
    let r = s
        .put(
            "/config/renderer?dryRun=1",
            &json!({"etag": s.etag(), "values": {"model": "hANA.vrm"}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(host.applied.lock().unwrap().is_empty());
    assert_eq!(
        host.saved.load(Ordering::SeqCst),
        0,
        "a dry run is heard of by no one"
    );
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"model": "hANA.vrm", "zoom": 1.5}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(host.saved.load(Ordering::SeqCst), 1);
    {
        let applied = host.applied.lock().unwrap();
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].0.model, "hANA.vrm");
        assert_eq!(applied[0].0.zoom, 1.5);
        assert_eq!(
            applied[0].1,
            [Loadable {
                name: "Hana.vrm".into(),
                version: "v1".into()
            }]
        );
    }
    // A refused save and another section's save: the view is set by a `renderer` save alone, the re-derivation follows any.
    assert_eq!(
        s.put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"model": "Other"}})
        )
        .await
        .status,
        400
    );
    assert_eq!(
        s.put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.2}})
        )
        .await
        .status,
        200
    );
    assert_eq!(host.saved.load(Ordering::SeqCst), 2);
    assert_eq!(host.applied.lock().unwrap().len(), 1);
}

// ------------------------------------------------------------------------------------------------ a client that goes away

/// Waits up to ten seconds for `done`, which a request's work that outlives its client makes true.
async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// @spec DSRV-RTE-042
#[tokio::test(flavor = "multi_thread")]
async fn a_save_whose_client_goes_away_while_its_write_waits_still_commits() {
    let host = lookup_host(&[]);
    let s = site_with(&["voice"], Profile::Dashboard, Some(host.clone())).await;
    let lock = s.hold_write_lock();
    let body = json!({"etag": s.etag(), "values": {"speed": 1.25}}).to_string();
    let bearer = format!("Bearer {TOKEN}");
    let client = send_whole(
        s.port(),
        "PUT",
        "/config/voice",
        &[("authorization", &bearer)],
        body.as_bytes(),
    )
    .await;
    // The body is read and the write is waiting on the lock: the client goes away.
    until_a_write_waits(&s.store).await;
    drop(client);
    tokio::time::sleep(Duration::from_millis(100)).await;
    lock.execute_batch("ROLLBACK").unwrap();
    eventually("the save was not committed", || {
        s.section("voice")["speed"] == 1.25
    })
    .await;
    eventually("the host was not told", || {
        host.saved.load(Ordering::SeqCst) == 1
    })
    .await;
}

// ------------------------------------------------------------------------------------------------ the host's lock and the store's conflict

// @spec DSRV-RTE-054, DSRV-RTE-056, DSRV-RTE-064
#[tokio::test(flavor = "multi_thread")]
async fn a_renderer_save_runs_inside_the_hosts_lock_to_its_after_save_step_and_another_sections_save_does_not_wait()
 {
    let host = lookup_host(&[("Hana.vrm", "v1")]);
    let s = Arc::new(site_with(&[], Profile::Other, Some(host.clone())).await);
    host.gate_next.store(true, Ordering::SeqCst);
    let first = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(
                "/config/renderer",
                &json!({"etag": s.etag(), "values": {"zoom": 1.5}}),
            )
            .await
        })
    };
    // The first save has committed and sits in its after-save step, holding the lock.
    host.reached.0.acquire().await.unwrap().forget();
    assert_eq!(host.listings.load(Ordering::SeqCst), 1);
    // A save of another section does not take the lock; it is answered while the first is held.
    let other = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.2}}),
        )
        .await;
    assert_eq!(other.status, 200, "{}", other.text());
    assert_eq!(host.listings.load(Ordering::SeqCst), 1, "it lists no model");
    // A second `renderer` save waits for the first's after-save step: it has not listed the models while the lock is held.
    let second = {
        let s = s.clone();
        tokio::spawn(async move {
            s.put(
                "/config/renderer",
                &json!({"etag": s.etag(), "values": {"zoom": 1.25}}),
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!second.is_finished(), "the second save waited for the lock");
    assert!(
        !first.is_finished(),
        "the first save is still in its after-save step"
    );
    assert_eq!(host.listings.load(Ordering::SeqCst), 1);
    host.release.0.add_permits(1);
    let (first, second) = (first.await.unwrap(), second.await.unwrap());
    assert_eq!(first.status, 200, "{}", first.text());
    assert_eq!(second.status, 200, "{}", second.text());
    assert_eq!(host.listings.load(Ordering::SeqCst), 2);
    assert_eq!(host.applied.lock().unwrap().len(), 2);
}

// @spec DSRV-RTE-062, MOD-CFG-008
#[tokio::test]
async fn a_revision_the_store_advances_between_the_check_and_the_write_is_a_409_with_the_new_etag()
{
    let host = lookup_host(&[]);
    let s = site_with(&[], Profile::Other, Some(host.clone())).await;
    let store = s.store.clone();
    *host.between.lock().unwrap() = Some(Box::new(move || {
        let r = store
            .lock()
            .unwrap()
            .set_key("cohost.timezone", &json!("Asia/Tokyo"), &Default::default())
            .unwrap();
        assert!(matches!(
            r,
            cohost_store::store::WriteResult::Committed { .. }
        ));
    }));
    let stale = s.etag();
    let r = s
        .put(
            "/config/voice",
            &json!({"etag": stale, "values": {"speed": 1.2}}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    is_json_no_store(&r);
    assert_eq!(r.text(), format!(r#"{{"ok":false,"etag":"{}"}}"#, s.etag()));
    assert_ne!(s.etag(), stale, "the step advanced the revision");
    assert!(
        s.section("voice").get("speed") != Some(&json!(1.2)),
        "the refused save wrote nothing"
    );
    assert_eq!(host.saved.load(Ordering::SeqCst), 0);
}

// @spec DSRV-RTE-049, DSRV-RTE-055, DASH-AV-AVR-024
#[tokio::test]
async fn the_framing_the_host_hears_is_numbers_and_a_value_of_another_type_is_refused_before_it() {
    let host = lookup_host(&[]);
    let s = site_with(&[], Profile::Other, Some(host.clone())).await;
    for bad in [
        json!("1.5"),
        json!(true),
        json!(null),
        json!([1.5]),
        json!({}),
    ] {
        let r = s
            .put(
                "/config/renderer",
                &json!({"etag": s.etag(), "values": {"zoom": bad}}),
            )
            .await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
    assert!(host.applied.lock().unwrap().is_empty());
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"zoom": 1.5, "offset_y": 0.25, "turn": -0.5}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let applied = host.applied.lock().unwrap();
    assert_eq!(
        (applied[0].0.zoom, applied[0].0.offset_y, applied[0].0.turn),
        (1.5, 0.25, -0.5)
    );
}

// ------------------------------------------------------------------------------------------------ the avatar host (DSRV-RTE-056)

/// A glTF binary holding a VRM 1.0 head, with `json` as the JSON chunk's text.
fn vrm_bytes(json: &str) -> Vec<u8> {
    let mut body = json.as_bytes().to_vec();
    while !body.len().is_multiple_of(4) {
        body.push(b' ');
    }
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((20 + body.len()) as u32).to_le_bytes());
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(0x4e4f534au32.to_le_bytes());
    out.extend(body);
    out
}

const VRM_OK: &str =
    r#"{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{"meta":{"name":"x"}}}}"#;

/// A site whose host is the avatar host over a model folder in a temporary data directory holding `files`.
async fn avatar_site(
    running: &[&str],
    files: &[(&str, Vec<u8>)],
) -> (Site, Arc<AvatarModels>, tempfile::TempDir) {
    let data = tempfile::tempdir().unwrap();
    let dir = cohost_dashboard::models::models_dir(data.path());
    std::fs::create_dir_all(&dir).unwrap();
    for (n, b) in files {
        std::fs::write(dir.join(n), b).unwrap();
    }
    let models = Arc::new(AvatarModels::new(data.path(), ModelLimits::default()));
    models
        .start(&Framing {
            model: String::new(),
            zoom: 1.0,
            offset_y: 0.0,
            turn: 0.0,
        })
        .await
        .unwrap();
    let host: Arc<dyn ConfigHost> = Arc::new(AvatarHost::new(models.clone()));
    (
        site_with(running, Profile::Other, Some(host)).await,
        models,
        data,
    )
}

// @spec DSRV-RTE-056, DASH-AV-MDL-037, DASH-AV-AVR-024
#[tokio::test]
async fn a_renderer_save_naming_a_stored_model_that_loads_is_written_and_applied_before_the_answer_and_restarts_nothing()
 {
    let (s, models, data) =
        avatar_site(&["avatar", "voice"], &[("Hana.vrm", vrm_bytes(VRM_OK))]).await;
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"model": "hANA.vrm", "zoom": 1.5, "offset_y": 0.25, "turn": 10}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    is_json_no_store(&r);
    let body = json_body(&r);
    assert_eq!(
        (body["ok"].clone(), body["restart"].clone()),
        (json!(true), json!([])),
        "no unit is restarted"
    );
    assert_eq!(s.section("renderer")["model"], "hANA.vrm");
    let view = models.applied.get();
    let file = data.path().join("dashboard/avatar-models/Hana.vrm");
    let size = std::fs::metadata(&file).unwrap().len();
    let ms = {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(&file).unwrap();
        m.mtime() * 1000 + m.mtime_nsec() / 1_000_000
    };
    let applied = view
        .model
        .expect("the model is applied by the time the answer is made");
    assert_eq!(applied.name, "Hana.vrm");
    assert_eq!(applied.version, format!("{size:x}-{ms:x}"));
    assert_eq!(
        (
            view.configured_model.as_str(),
            view.zoom,
            view.offset_y,
            view.turn
        ),
        ("hANA.vrm", 1.5, 0.25, 10.0)
    );
    // A blank model applies none.
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"model": ""}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(models.applied.get().model, None);
}

// @spec DSRV-RTE-055, DSRV-RTE-056, DASH-AV-MDL-037, DASH-AV-MDL-014
#[tokio::test]
async fn a_renderer_save_naming_a_model_that_is_missing_or_fails_its_head_check_is_refused_a_dry_run_included_and_writes_nothing()
 {
    let (s, models, _data) = avatar_site(
        &[],
        &[
            ("Hana.vrm", vrm_bytes(VRM_OK)),
            ("Broken.vrm", b"not a glTF binary at all, only some bytes".to_vec()),
            ("Needs.vrm", vrm_bytes(r#"{"extensionsUsed":["VRMC_vrm"],"extensions":{"VRMC_vrm":{}},"extensionsRequired":["Foo"]}"#)),
        ],
    )
    .await;
    let before = s.snapshot();
    for model in ["Ghost.vrm", "Broken.vrm", "Needs.vrm"] {
        for path in ["/config/renderer", "/config/renderer?dryRun=1"] {
            let r = s
                .put(path, &json!({"etag": s.etag(), "values": {"model": model}}))
                .await;
            assert_eq!(r.status, 400, "{model} {path}: {}", r.text());
            is_json_no_store(&r);
            assert_eq!(
                r.text(),
                format!(
                    r#"{{"ok":false,"issues":[{{"path":"renderer.model","message":"renderer.model must be empty or the name of a stored model that loads; {model} is not one"}}]}}"#
                )
            );
        }
    }
    assert_eq!(s.snapshot(), before, "nothing was written");
    assert_eq!(models.applied.get().model, None);
}

// @spec DSRV-RTE-056, DASH-AV-MDL-037
#[tokio::test]
async fn the_check_follows_the_etag_and_judges_the_section_as_the_store_would_hold_it() {
    let (s, models, data) = avatar_site(&[], &[("Hana.vrm", vrm_bytes(VRM_OK))]).await;
    // The etag comes first: a stale etag with a bad model is a 409.
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": "stale", "values": {"model": "Ghost.vrm"}}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    // A stored model that no longer loads fails a save that does not send `model`.
    s.set_key("renderer.model", json!("Hana.vrm"));
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"zoom": 1.2}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    std::fs::write(
        data.path().join("dashboard/avatar-models/Hana.vrm"),
        b"the file was replaced by something that is not a model",
    )
    .unwrap();
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"zoom": 1.3}}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(
        json_body(&r)["issues"][0]["message"]
            .as_str()
            .unwrap()
            .ends_with("; Hana.vrm is not one")
    );
    assert_eq!(
        models.applied.get().zoom,
        1.2,
        "the refused save left the view as it was"
    );
}

// @spec DSRV-RTE-056, DASH-AV-AVR-024, DASH-AV-AVR-029
#[tokio::test]
async fn a_dry_run_changes_neither_the_view_nor_the_store_and_a_value_set_outside_goes_live_with_the_next_save()
 {
    let (s, models, _data) = avatar_site(&[], &[("Hana.vrm", vrm_bytes(VRM_OK))]).await;
    let pages_told = Arc::new(AtomicUsize::new(0));
    let told = pages_told.clone();
    models.applied.on_change(move |_| {
        told.fetch_add(1, Ordering::SeqCst);
    });
    let before = s.snapshot();
    let r = s
        .put(
            "/config/renderer?dryRun=1",
            &json!({"etag": s.etag(), "values": {"model": "Hana.vrm", "zoom": 2.0}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json_body(&r)["dryRun"], json!(true));
    assert_eq!(
        (models.applied.get().model, models.applied.get().zoom),
        (None, 1.0)
    );
    assert_eq!(s.snapshot(), before, "a dry run writes nothing");
    assert_eq!(
        pages_told.load(Ordering::SeqCst),
        0,
        "a dry run pushes the view to no open page"
    );
    s.set_key("renderer.zoom", json!(2.5));
    assert_eq!(
        models.applied.get().zoom,
        1.0,
        "the view reads the settings at start and at a save, never the store alone"
    );
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"turn": 5}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let a = models.applied.get();
    assert_eq!(
        (a.zoom, a.turn),
        (2.5, 5.0),
        "the section as the store holds it after the edit"
    );
}

// @spec DSRV-RTE-056
#[tokio::test]
async fn a_save_of_another_section_is_answered_while_the_applied_views_lock_is_held() {
    let (s, models, _data) = avatar_site(&[], &[("Hana.vrm", vrm_bytes(VRM_OK))]).await;
    let guard = models.applied.lock().await;
    let other = s
        .put(
            "/config/voice",
            &json!({"etag": s.etag(), "values": {"speed": 1.2}}),
        )
        .await;
    assert_eq!(other.status, 200, "{}", other.text());
    drop(guard);
    let r = s
        .put(
            "/config/renderer",
            &json!({"etag": s.etag(), "values": {"model": "Hana.vrm"}}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}
