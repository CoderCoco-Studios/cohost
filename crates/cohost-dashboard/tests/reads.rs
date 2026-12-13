//! The read routes of the full surface: `GET /personality`, `GET /services`, `GET /services/manifest`, `GET /services/control` and
//! `GET /egress`. Ported from `routes.test.ts`, `stack-rebuild.test.ts`, `control.test.ts`, `unlock.test.ts` and `egress.test.ts`
//! (DASH-SRV-HTTP-005, DASH-SRV-FEED-006, DASH-SRV-HTTP-014, DASH-SRV-CTRL-007, DASH-HOST-EGR-001 to -004, DSRV-RTE-001, -002, -005).
mod common;
use cohost_config::egress::{ServiceUrls, egress_destinations};
use cohost_control::manifest::unit_descriptors;
use cohost_dashboard::access::{SESSION_COOKIE, new_session};
use cohost_dashboard::js::json_text;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes::{self, App};
use cohost_store::paths::store_file;
use cohost_store::store::{Store, StoreChange, WriteOptions};
use common::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tracing::instrument::WithSubscriber;

struct Site {
    l: Listeners,
    dir: tempfile::TempDir,
    store: Arc<Mutex<Store>>,
    app: Arc<App>,
    log: Arc<Capture>,
}

async fn site_with(change: impl FnOnce(&mut App)) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_seeded(dir.path(), Some(TOKEN), true);
    {
        // The seed holds the example personality; the fixtures start with none.
        let change = StoreChange {
            personality: Some(None),
            ..Default::default()
        };
        store
            .lock()
            .unwrap()
            .write(&change, &WriteOptions::default())
            .unwrap();
    }
    let mut app = build_app(
        store.clone(),
        dir.path().join("ui"),
        dir.path().join("docs"),
    );
    change(&mut app);
    let app = Arc::new(app);
    let (dispatch, log) = logged(dir.path());
    let l = start_listeners(ListenerOptions {
        router: routes::router(app.clone()),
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
        dir,
        store,
        app,
        log,
    }
}

async fn site() -> Site {
    site_with(|_| {}).await
}

impl Site {
    fn port(&self) -> u16 {
        self.l.full_addr.port()
    }

    fn set_personality(&self, text: Option<&str>) {
        let change = StoreChange {
            personality: Some(text.map(str::to_string)),
            ..Default::default()
        };
        let r = self
            .store
            .lock()
            .unwrap()
            .write(&change, &WriteOptions::default())
            .unwrap();
        assert!(
            matches!(r, cohost_store::store::WriteResult::Committed { .. }),
            "{r:?}"
        );
    }

    fn set_key(&self, path: &str, value: Value) {
        let r = self
            .store
            .lock()
            .unwrap()
            .set_key(path, &value, &WriteOptions::default())
            .unwrap();
        assert!(
            matches!(r, cohost_store::store::WriteResult::Committed { .. }),
            "{path}: {r:?}"
        );
    }

    /// Another program writes the section's document as it is, past the store's validation.
    fn raw_section(&self, path: &str, doc: Value) {
        let db = rusqlite::Connection::open(store_file(&self.dir.path().join("data"))).unwrap();
        db.execute(
            "INSERT INTO sections (path, doc, updated_at) VALUES (?1, ?2, 'now') ON CONFLICT (path) DO UPDATE SET doc = excluded.doc",
            (path, doc.to_string()),
        )
        .unwrap();
        db.execute("UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'", ()).unwrap();
    }
}

fn header_names(r: &Resp) -> Vec<String> {
    let mut n: Vec<String> = r
        .names()
        .into_iter()
        .filter(|h| matches!(h.as_str(), "content-type" | "cache-control"))
        .collect();
    n.sort();
    n
}

// @spec DASH-SRV-HTTP-005
#[tokio::test]
async fn personality_is_the_stored_document_as_utf8_text_and_empty_when_none_is_stored() {
    let s = site().await;
    let r = get(s.port(), "/personality").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.text(), "");
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(r.header("cache-control"), None);
    assert_eq!(r.header("content-length").as_deref(), Some("0"));
    s.set_personality(Some("You are Coco.\nCafé ☕ 😀\n"));
    let r = get(s.port(), "/personality").await;
    assert_eq!(
        (r.status, r.body.as_slice()),
        (200, "You are Coco.\nCafé ☕ 😀\n".as_bytes())
    );
    assert_eq!(header_names(&r), ["content-type"], "no cache-control");
    s.set_personality(None);
    assert_eq!(
        get(s.port(), "/personality").await.text(),
        "",
        "read afresh on every request"
    );
}

// @spec DASH-SRV-HTTP-004, DASH-SRV-HTTP-005
#[tokio::test]
async fn a_store_that_cannot_be_read_is_a_500_with_the_error_text_and_a_request_failed_line() {
    let s = site().await;
    let db = rusqlite::Connection::open(store_file(&s.dir.path().join("data"))).unwrap();
    db.execute("DROP TABLE documents", ()).unwrap();
    let r = get(s.port(), "/personality?n=SECRET-NONCE").await;
    assert_eq!(r.status, 500);
    assert!(r.text().starts_with("StoreError: "), "{}", r.text());
    assert_eq!(r.header("content-type"), None);
    let failed: Vec<_> = s
        .log
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "request failed")
        .collect();
    assert_eq!(failed.len(), 1, "{}", s.log.text());
    assert_eq!(failed[0]["path"], "/personality");
    assert!(!s.log.text().contains("SECRET-NONCE"));
}

// @spec DASH-SRV-FEED-006, DSRV-RTE-002, DSRV-RTE-005
#[tokio::test]
async fn services_lists_every_known_service_unknown_in_the_text_json_stringify_writes() {
    let s = site().await;
    let r = get(s.port(), "/services").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let services: Vec<Value> = s.app.feed.services().iter().map(|h| h.to_json()).collect();
    assert_eq!(
        r.text(),
        json_text(&json!({ "services": services })).unwrap()
    );
    let body: Value = serde_json::from_str(&r.text()).unwrap();
    let list = body["services"].as_array().unwrap();
    assert!(!list.is_empty());
    assert!(
        list.iter()
            .all(|e| e["state"] == "unknown" && e["restarts"] == 0),
        "{list:?}"
    );
    assert!(r.text().starts_with(r#"{"services":[{"service":"#));
}

// @spec DASH-SRV-HTTP-014, DSRV-RTE-002, MOD-MAN-007
#[tokio::test]
async fn the_manifest_lists_the_twenty_units_in_manifest_order() {
    let s = site().await;
    let r = get(s.port(), "/services/manifest").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        r.text(),
        json_text(&json!({ "units": unit_descriptors() })).unwrap()
    );
    let body: Value = serde_json::from_str(&r.text()).unwrap();
    let units = body["units"].as_array().unwrap();
    assert_eq!(units.len(), 20);
    for u in units {
        let keys: Vec<&str> = u.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "id",
                "config",
                "uses",
                "requires",
                "pause",
                "test",
                "infra",
                "defaultMode"
            ]
        );
    }
    assert!(units.iter().any(|u| u["id"] == "connector-discord"));
}

// @spec DASH-SRV-CTRL-007
#[tokio::test]
async fn control_reports_compose_advanced_and_whether_the_request_holds_a_session() {
    let s = site().await;
    let r = get(s.port(), "/services/control").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.text(),
        r#"{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}"#
    );
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let key = s.app.gate.session_key().await.expect("a session key");
    let cookie = format!("{SESSION_COOKIE}={}", new_session(&key).unwrap());
    let r = raw(
        s.port(),
        "GET",
        "/services/control",
        &[("Cookie", &cookie)],
        b"",
    )
    .await;
    assert_eq!(
        r.text(),
        r#"{"runtime":"compose","advanced":false,"unlocked":true,"owner":false}"#
    );
    let bad = raw(
        s.port(),
        "GET",
        "/services/control",
        &[("Cookie", &format!("{SESSION_COOKIE}=garbage"))],
        b"",
    )
    .await;
    assert_eq!(
        bad.text(),
        r#"{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}"#
    );
    // A bearer token alone is not a session.
    let r = raw(
        s.port(),
        "GET",
        "/services/control",
        &[("Authorization", &format!("Bearer {TOKEN}"))],
        b"",
    )
    .await;
    assert_eq!(
        r.text(),
        r#"{"runtime":"compose","advanced":false,"unlocked":false,"owner":false}"#
    );
}

// @spec DASH-SRV-CTRL-007
#[tokio::test]
async fn control_reports_advanced_when_the_dashboard_started_with_it() {
    let s = site_with(|a| a.advanced = true).await;
    assert_eq!(
        get(s.port(), "/services/control").await.text(),
        r#"{"runtime":"compose","advanced":true,"unlocked":false,"owner":false}"#
    );
}

// @spec DASH-HOST-EGR-001, DASH-HOST-EGR-003, DSRV-RTE-002
#[tokio::test]
async fn egress_answers_the_destinations_of_the_stored_settings_with_no_cache_control() {
    let s = site().await;
    s.set_key("network.lan", json!(["corp.example.com"]));
    s.set_key("voice.engine", json!("openai"));
    s.set_key(
        "voice.openai.base_url",
        json!("https://user:pw-URL-SECRET@api.example.com/v1"),
    );
    s.set_key("llm.provider", json!("anthropic"));
    let r = get(s.port(), "/egress").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(
        r.header("cache-control"),
        None,
        "the 200 carries no cache-control"
    );
    let config = s.store.lock().unwrap().config().unwrap();
    let want = egress_destinations(&config, &s.app.urls);
    assert_eq!(
        r.text(),
        json_text(&json!({ "destinations": want })).unwrap()
    );
    let body: Value = serde_json::from_str(&r.text()).unwrap();
    let list = body["destinations"].as_array().unwrap();
    assert!(list.contains(&json!({"service": "voice", "data": "text", "engine": "openai", "host": "api.example.com", "offLan": true})), "{list:?}");
    assert!(list.contains(&json!({"service": "cortex", "data": "text", "engine": "anthropic", "hosted": "anthropic", "offLan": true})), "{list:?}");
    assert!(!r.text().contains("pw-URL-SECRET"));
}

// @spec DASH-HOST-EGR-001, DSRV-RTE-003
#[tokio::test]
async fn egress_reads_the_stored_settings_on_every_request_and_the_service_addresses_the_app_holds()
{
    let s = site_with(|a| {
        a.urls = ServiceUrls {
            tts: "http://tts-box:8880".into(),
            stt: "http://127.0.0.1:8000".into(),
            ollama: "http://127.0.0.1:11434".into(),
        };
    })
    .await;
    s.set_key("voice.engine", json!("kokoro"));
    let host = |r: Resp| {
        let b: Value = serde_json::from_str(&r.text()).unwrap();
        b["destinations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["service"] == "voice")
            .unwrap()["host"]
            .clone()
    };
    assert_eq!(host(get(s.port(), "/egress").await), "tts-box");
    s.set_key("voice.engine", json!("openai"));
    s.set_key("voice.openai.base_url", json!("https://two.example.com/v1"));
    assert_eq!(host(get(s.port(), "/egress").await), "two.example.com");
}

// @spec DASH-HOST-EGR-004
#[tokio::test]
async fn egress_of_a_configuration_the_store_refuses_is_a_500_with_every_issue_and_is_never_cached()
{
    let s = site().await;
    s.set_key("voice.engine", json!("openai"));
    let config = s.store.lock().unwrap().config().unwrap();
    let (voice, llm) = (config["voice"].clone(), config["llm"].clone());
    let mut bad = voice.clone();
    bad["engine"] = json!("nonsense");
    s.raw_section("voice", bad);
    let mut hot = llm.clone();
    hot["temperature"] = json!(99);
    s.raw_section("llm", hot);
    let r = get(s.port(), "/egress").await;
    assert_eq!(r.status, 500);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let body: Value = serde_json::from_str(&r.text()).unwrap();
    assert_eq!(body["ok"], false);
    let detail = body["detail"].as_str().unwrap();
    assert!(
        detail.starts_with("the stored settings fail the schema:\n"),
        "{detail}"
    );
    assert!(
        detail.contains("voice.engine") && detail.contains("llm.temperature"),
        "{detail}"
    );
    assert!(
        r.text()
            .starts_with(r#"{"ok":false,"detail":"the stored settings fail the schema:\n"#),
        "{}",
        r.text()
    );
    s.raw_section("voice", voice);
    s.raw_section("llm", llm);
    assert_eq!(
        get(s.port(), "/egress").await.status,
        200,
        "a failure is never cached"
    );
}

const ROUTES: [&str; 5] = [
    "/personality",
    "/services",
    "/services/manifest",
    "/services/control",
    "/egress",
];

// @spec DSRV-RTE-001, DASH-SRV-HTTP-003
#[tokio::test]
async fn only_a_get_of_the_exact_path_is_answered_and_the_query_is_ignored() {
    let s = site().await;
    for path in ROUTES {
        for method in ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"] {
            // `PUT /personality` is the save route, which the gate answers (settings.rs).
            if method == "PUT" && path == "/personality" {
                continue;
            }
            let r = raw(s.port(), method, path, &[], b"").await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (404, "not found"),
                "{method} {path}"
            );
            assert_eq!(r.header("content-type"), None);
        }
        let head = raw(s.port(), "HEAD", path, &[], b"").await;
        assert_eq!(head.status, 404, "HEAD {path}");
        assert!(head.body.is_empty());
        for p in [format!("{path}/"), format!("{path}x"), path.to_uppercase()] {
            let r = get(s.port(), &p).await;
            assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{p}");
        }
        for p in [
            format!("{path}?x=1"),
            format!("{path}?"),
            format!("/x/..{path}"),
            format!("//evil.com{path}"),
        ] {
            assert_eq!(get(s.port(), &p).await.status, 200, "{p}");
        }
    }
}

// @spec DSRV-RTE-001, DASH-HOST-EGR-002, DASH-HOST-002
#[tokio::test]
async fn the_lan_listener_answers_404_for_every_read_route() {
    let s = site().await;
    s.set_personality(Some("x"));
    for path in ROUTES {
        let r = get(s.l.lan_addr.port(), path).await;
        assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{path}");
    }
    assert_eq!(get(s.port(), "/personality").await.status, 200);
}

// Not a spec of its own: the slice's routes leave the others where they were.
#[tokio::test]
async fn the_routes_that_were_there_are_unchanged() {
    let s = site().await;
    assert_eq!(get(s.port(), "/health").await.text(), "ok");
    assert_eq!(get(s.port(), "/nope").await.status, 404);
}
