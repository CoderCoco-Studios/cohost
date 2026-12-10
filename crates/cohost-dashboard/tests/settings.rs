//! `GET` and `PUT /avatar/expressions`, `PUT /personality` and the settings-write plumbing under them. Ported from `expressions.test.ts` and the
//! personality cases of `routes.test.ts` (DASH-SET-EXP-001 to -005, DASH-SRV-HTTP-006, STORE-PROJ-006, STORE-PROJ-007) with the rules of the
//! crate (DSRV-RTE-026 to -043, DSRV-FEED-004). Every test builds its site in a fresh temporary directory: the store's data directory, the
//! projections' root and the key all live inside it, and nothing here names a path of the repository or of the developer's machine.
mod common;
use cohost_control::manifest::service_manifest;
use cohost_dashboard::events::Json;
use cohost_dashboard::feed::{BusReach, Feed, FeedOptions, StackLogBody, StackSource};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use cohost_dashboard::server::{StartError, resolve_root, root_from_env};
use cohost_dashboard::settings::{expected_revision, refused_write, warning_header};
use cohost_dashboard::storewrite::{boundary_text, from_boundary, timer_wait, write_with_retry};
use cohost_store::error::StoreIssue;
use cohost_store::projection::{expressions_units, personality_units};
use cohost_store::store::{
    ExpectedRevision, Profile, Store, StoreChange, WriteOptions, WriteResult,
};
use common::fake_bus::FakeBus;
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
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

struct Site {
    l: Listeners,
    bus: Arc<FakeBus>,
    log: Arc<Capture>,
    store: Arc<Mutex<Store>>,
    root: PathBuf,
    dir: tempfile::TempDir,
    waits: Arc<BusyWaits>,
}

async fn site(running: &[&str]) -> Site {
    site_as(running, Profile::Other).await
}

/// A site over a store seeded from the examples, with the workspace root at `<temp>/ws`, which is not the store's data directory.
async fn site_as(running: &[&str], profile: Profile) -> Site {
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
        log,
        store,
        root,
        dir,
        waits,
    }
}

const SHAPE: &str = r#"{"ok":false,"issues":[{"path":"","message":"the body must be { etag: string, expressions: object }"}]}"#;
const NOT_JSON: &str = r#"{"ok":false,"issues":[{"path":"","message":"the body is not JSON"}]}"#;

fn map() -> Value {
    json!({
        "vtube-studio": {"happy": "Expr Happy", "sad": "Expr Sad", "gestures": {"wave": "Anim Wave"}},
        "browser": {"happy": "joy", "think": "", "gestures": {}},
    })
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

    fn etag(&self) -> String {
        self.revision().to_string()
    }

    /// Everything a refused request must leave as it was: the revision, the sections, the documents.
    fn snapshot(&self) -> String {
        let s = self.store.lock().unwrap();
        format!(
            "{} {:?} {:?} {:?}",
            s.revision().unwrap(),
            s.sections().unwrap(),
            s.expressions_raw().unwrap(),
            s.personality().unwrap()
        )
    }

    fn projections(&self) -> PathBuf {
        self.root.join("data").join("projections")
    }

    /// The names of the directories under the projections, sorted; empty when none exist.
    fn projected(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.projections())
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn projection(&self, compose: &str) -> Value {
        let file = self.projections().join(compose).join("settings.json");
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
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

    async fn put(&self, body: &Value) -> Resp {
        self.request(
            "PUT",
            "/avatar/expressions",
            true,
            body.to_string().as_bytes(),
        )
        .await
    }

    async fn put_text(&self, body: &str) -> Resp {
        self.request("PUT", "/avatar/expressions", true, body.as_bytes())
            .await
    }

    async fn personality(&self, body: &[u8]) -> Resp {
        self.request("PUT", "/personality", true, body).await
    }

    fn entries(&self) -> Vec<(String, String)> {
        self.bus
            .appended()
            .into_iter()
            .map(|(_, f)| (f.r#type, f.data))
            .collect()
    }

    fn lines(&self, msg_part: &str) -> Vec<Value> {
        self.log
            .entries()
            .into_iter()
            .filter(|e| e["msg"].as_str().is_some_and(|m| m.contains(msg_part)))
            .collect()
    }

    /// Makes the projections unwritable: `<root>/data` becomes a symbolic link, which the projections refuse (STORE-PROJ-002).
    fn break_projections(&self) {
        let elsewhere = self.dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let _ = std::fs::remove_dir_all(self.root.join("data"));
        std::os::unix::fs::symlink(&elsewhere, self.root.join("data")).unwrap();
    }

    /// Another program's write to the store's file, past the store's validation: the document of a section as given, the revision raised.
    fn raw_section(&self, path: &str, edit: impl FnOnce(&mut Value)) {
        let c = rusqlite::Connection::open(self.dir.path().join("data/store/cohost.db")).unwrap();
        c.busy_timeout(Duration::from_secs(5)).unwrap();
        let text: String = c
            .query_row("SELECT doc FROM sections WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .unwrap();
        let mut doc: Value = serde_json::from_str(&text).unwrap();
        edit(&mut doc);
        c.execute(
            "UPDATE sections SET doc = ?2 WHERE path = ?1",
            (path, doc.to_string()),
        )
        .unwrap();
        c.execute_batch(
            "UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'",
        )
        .unwrap();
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

// -------------------------------------------------------------------------------------------------------- GET /avatar/expressions

// @spec DSRV-RTE-028, DASH-SET-EXP-001
#[tokio::test]
async fn get_answers_the_stored_document_as_written_and_the_revision_as_the_etag_ungated_and_never_cached()
 {
    let s = site(&[]).await;
    let r = get(s.port(), "/avatar/expressions").await;
    assert_eq!(r.status, 200);
    is_json_no_store(&r);
    let stored = s.store.lock().unwrap().expressions_raw().unwrap().unwrap();
    assert!(stored["browser"].is_object() && stored["vtube-studio"].is_object());
    assert_eq!(
        r.text(),
        format!(
            r#"{{"etag":"{}","expressions":{}}}"#,
            s.etag(),
            from_boundary(&stored).unwrap().stringify()
        )
    );
    // No document: an empty object.
    let change = StoreChange {
        expressions: Some(None),
        ..StoreChange::default()
    };
    s.store
        .lock()
        .unwrap()
        .write(&change, &WriteOptions::default())
        .unwrap();
    let r = get(s.port(), "/avatar/expressions").await;
    assert_eq!(
        r.text(),
        format!(r#"{{"etag":"{}","expressions":{{}}}}"#, s.etag())
    );
}

// ------------------------------------------------------------------------------------------------------- PUT /avatar/expressions

// @spec DSRV-RTE-033, DSRV-RTE-034, DSRV-RTE-029, DASH-SET-EXP-002, STORE-PROJ-007
#[tokio::test]
async fn a_save_stores_the_whole_document_rewrites_the_projections_of_the_units_that_declare_it_and_answers_the_new_etag()
 {
    let s = site(&["cortex", "avatar"]).await;
    let before = s.etag();
    let sections = format!("{:?}", s.store.lock().unwrap().sections().unwrap());
    let r = s.put(&json!({"etag": before, "expressions": map()})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    is_json_no_store(&r);
    assert_eq!(
        r.text(),
        format!(
            r#"{{"ok":true,"etag":"{}","restart":["avatar"],"warnings":[]}}"#,
            s.etag()
        )
    );
    assert_ne!(s.etag(), before);
    assert_eq!(
        s.store.lock().unwrap().expressions_raw().unwrap(),
        Some(map())
    );
    assert_eq!(
        format!("{:?}", s.store.lock().unwrap().sections().unwrap()),
        sections,
        "no setting changed"
    );
    let units = expressions_units();
    assert_eq!(
        units.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(),
        ["avatar"]
    );
    let mut names: Vec<String> = units.iter().map(|u| u.compose_name.clone()).collect();
    names.sort();
    assert_eq!(
        s.projected(),
        names,
        "only the units that declare the document"
    );
    for u in &units {
        let p = s.projection(&u.compose_name);
        assert_eq!(p["documents"]["expressions"], map());
        assert_eq!(p["revision"], s.revision());
    }
    assert!(s.entries().is_empty(), "nothing is published");
    assert!(
        !s.dir.path().join("data/projections").exists(),
        "the projections went under the root, not under the store's data directory"
    );
}

// @spec DASH-SET-EXP-002
#[tokio::test]
async fn the_restart_list_names_the_running_units_that_declare_the_document_in_manifest_order_and_none_when_nothing_runs()
 {
    let declared: Vec<String> = service_manifest()
        .iter()
        .filter(|u| u.documents.contains(&"expressions"))
        .map(|u| u.id.to_string())
        .collect();
    assert_eq!(declared, ["avatar"]);
    let all: Vec<String> = service_manifest()
        .iter()
        .rev()
        .map(|u| u.id.to_string())
        .collect();
    for (running, want) in [
        (
            all.iter().map(String::as_str).collect::<Vec<_>>(),
            declared.clone(),
        ),
        (vec!["cortex"], vec![]),
        (vec![], vec![]),
    ] {
        let s = site(&running).await;
        let r = s
            .put(&json!({"etag": s.etag(), "expressions": map()}))
            .await;
        assert_eq!(json_body(&r)["restart"], json!(want), "{running:?}");
    }
}

// @spec DSRV-RTE-032, DASH-SET-EXP-003
#[tokio::test]
async fn the_write_passes_the_gate_without_the_token_or_with_a_wrong_one_it_is_401_and_writes_nothing()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    let body = json!({"etag": s.etag(), "expressions": map()}).to_string();
    let r = s
        .request("PUT", "/avatar/expressions", false, body.as_bytes())
        .await;
    assert_eq!(r.status, 401);
    assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
    assert_eq!(r.text(), "unauthorized");
    let r = raw(
        s.port(),
        "PUT",
        "/avatar/expressions",
        &[(
            "authorization",
            "Bearer wrong-token-wrong-token-wrong-token-00",
        )],
        body.as_bytes(),
    )
    .await;
    assert_eq!(r.status, 401);
    assert_eq!(s.snapshot(), before);
    assert_eq!(
        get(s.port(), "/avatar/expressions").await.status,
        200,
        "the read is ungated"
    );
}

// @spec DSRV-RTE-032, DASH-SET-EXP-003, DASH-HOST-004, DASH-HOST-005
#[tokio::test]
async fn refusals_come_in_order_origin_then_the_gate_then_the_size_then_utf8_then_json_and_nothing_is_written()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    let big =
        json!({"etag": s.etag(), "expressions": {"browser": {"happy": "x".repeat(70 * 1024)}}})
            .to_string();
    let bearer = format!("Bearer {TOKEN}");
    let r = raw(
        s.port(),
        "PUT",
        "/avatar/expressions",
        &[
            ("origin", "http://evil.example"),
            ("authorization", &bearer),
        ],
        big.as_bytes(),
    )
    .await;
    assert_eq!(r.status, 403, "Origin before the gate");
    assert_eq!(
        s.request("PUT", "/avatar/expressions", false, big.as_bytes())
            .await
            .status,
        401,
        "the gate before the size"
    );
    let r = s.put_text(&big).await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (413, "body too large"),
        "the size before the body"
    );
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    let r = s
        .request("PUT", "/avatar/expressions", true, &[0xff, 0xfe, b'{'])
        .await;
    assert_eq!(r.status, 400);
    assert_eq!(
        r.text(),
        r#"{"ok":false,"issues":[{"path":"","message":"the body is not valid UTF-8"}]}"#
    );
    let r = s.put_text("nope").await;
    assert_eq!((r.status, r.text().as_str()), (400, NOT_JSON));
    is_json_no_store(&r);
    assert_eq!(s.snapshot(), before);
    assert!(s.projected().is_empty());
}

// @spec DSRV-RTE-032, DSRV-EVT-014, DASH-SET-EXP-004
#[tokio::test]
async fn a_body_that_is_not_json_or_not_etag_string_and_expressions_object_is_400_with_one_issue_and_nothing_is_written()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    let etag = s.etag();
    let deep = format!("{}{}", "[".repeat(513), "]".repeat(513));
    for (body, want) in [
        ("not json".to_string(), NOT_JSON),
        (deep, NOT_JSON),
        ("".to_string(), NOT_JSON),
        ("null".to_string(), SHAPE),
        ("[]".to_string(), SHAPE),
        ("12".to_string(), SHAPE),
        (json!({"expressions": map()}).to_string(), SHAPE),
        (json!({"etag": 3, "expressions": map()}).to_string(), SHAPE),
        (json!({"etag": etag}).to_string(), SHAPE),
        (json!({"etag": etag, "expressions": []}).to_string(), SHAPE),
        (
            json!({"etag": etag, "expressions": "browser"}).to_string(),
            SHAPE,
        ),
        (
            json!({"etag": etag, "expressions": null}).to_string(),
            SHAPE,
        ),
    ] {
        let r = s.put_text(&body).await;
        assert_eq!(r.status, 400, "{body}");
        assert_eq!(r.text(), want, "{body}");
        is_json_no_store(&r);
    }
    assert_eq!(s.snapshot(), before);
    assert!(s.projected().is_empty(), "no projection is written");
}

// @spec DSRV-RTE-033, DASH-SET-EXP-004
#[tokio::test]
async fn a_document_the_schema_refuses_is_400_with_each_issue_under_expressions_and_nothing_is_written()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    let r = s
        .put(&json!({"etag": s.etag(), "expressions": {
            "browser": {"happy": "x".repeat(65), "sad": 3},
            "vmc": {"gestures": {"wave": 1}},
            "vtube-studio": "not a block"}}))
        .await;
    assert_eq!(r.status, 400);
    is_json_no_store(&r);
    let body = json_body(&r);
    assert_eq!(body["ok"], false);
    let paths: Vec<&str> = body["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["path"].as_str().unwrap())
        .collect();
    for p in [
        "expressions.browser.sad",
        "expressions.vmc.gestures.wave",
        "expressions.vtube-studio",
    ] {
        assert!(paths.contains(&p), "{p} in {paths:?}");
    }
    assert!(paths.iter().all(|p| p.starts_with("expressions.")));
    assert_eq!(s.snapshot(), before);
    assert!(s.projected().is_empty());
    let long = s
        .put(&json!({"etag": s.etag(), "expressions": {"browser": {"happy": "x".repeat(65)}}}))
        .await;
    let issues = json_body(&long)["issues"].clone();
    assert_eq!(issues[0]["path"], "expressions.browser.happy");
    assert!(
        issues[0]["message"]
            .as_str()
            .unwrap()
            .contains("64 characters")
    );
}

// @spec DSRV-RTE-033, DASH-SET-EXP-004
#[tokio::test]
async fn an_issue_the_stores_write_finds_in_the_stored_settings_comes_with_the_answer_at_that_settings_own_path_and_nothing_is_written()
 {
    let s = site(&[]).await;
    s.raw_section("llm", |doc| doc["temperature"] = json!(99));
    let before = s.snapshot();
    let r = s
        .put(&json!({"etag": s.etag(), "expressions": map()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let body = json_body(&r);
    assert_eq!(body["ok"], false);
    let paths: Vec<&str> = body["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["path"].as_str().unwrap())
        .collect();
    assert!(paths.contains(&"llm.temperature"), "{paths:?}");
    assert!(
        paths.iter().all(|p| !p.starts_with("expressions.")),
        "the document itself is valid"
    );
    assert_eq!(s.snapshot(), before);
    assert!(s.projected().is_empty());
}

// @spec DSRV-RTE-033, DSRV-RTE-027, DASH-SET-EXP-004
#[tokio::test]
async fn a_stale_etag_is_409_with_the_current_revision_and_an_etag_is_a_revision_only_as_ascii_digits()
 {
    let s = site(&[]).await;
    let stale = s.etag();
    s.store
        .lock()
        .unwrap()
        .set_key("avatar.driver", &json!("vmc"), &WriteOptions::default())
        .unwrap();
    let before = s.snapshot();
    s.waits.instant();
    let r = s.put(&json!({"etag": stale, "expressions": map()})).await;
    assert_eq!(r.status, 409);
    is_json_no_store(&r);
    assert_eq!(r.text(), format!(r#"{{"ok":false,"etag":"{}"}}"#, s.etag()));
    assert_eq!(
        s.waits.recorded(),
        Vec::<u64>::new(),
        "a conflict is not retried"
    );
    for e in ["not-a-number", "-1", "1e3", "", " 5", "٣"] {
        let r = s.put(&json!({"etag": e, "expressions": map()})).await;
        assert_eq!(r.status, 409, "{e:?}");
    }
    assert_eq!(s.snapshot(), before);
    // `007` is revision 7: zeros in front of the current revision still name it.
    let padded = format!("00{}", s.etag());
    let r = s.put(&json!({"etag": padded, "expressions": map()})).await;
    assert_eq!(r.status, 200, "{}", r.text());
}

// @spec DSRV-RTE-033, DASH-SET-EXP-004
#[test]
fn the_expected_revision_is_the_number_the_digits_make_and_minus_one_for_any_other_text() {
    assert_eq!(expected_revision("007"), 7.0);
    assert_eq!(expected_revision("0"), 0.0);
    assert_eq!(expected_revision("12"), 12.0);
    assert_eq!(expected_revision("99999999999999999999"), 1e20);
    for e in [
        "", "-1", "1e3", "7\n", " 7", "٣", "1.5", "+4", "0x10", "abc",
    ] {
        assert_eq!(expected_revision(e), -1.0, "{e:?}");
    }
}

// @spec DSRV-RTE-033, DSRV-RTE-026, DASH-SET-EXP-005
#[tokio::test]
async fn a_failed_store_write_is_500_with_the_error_text_and_leaves_the_store_unchanged() {
    let s = site_as(&[], Profile::Dashboard).await;
    let before = s.snapshot();
    s.waits.instant();
    let lock = s.hold_write_lock();
    let r = s
        .put(&json!({"etag": s.etag(), "expressions": map()}))
        .await;
    assert_eq!(
        s.waits.recorded(),
        [50, 100, 200, 400, 800],
        "the waits of 50 to 800 ms were asked for"
    );
    assert_eq!(r.status, 500);
    is_json_no_store(&r);
    let body = json_body(&r);
    assert_eq!(body["ok"], false);
    assert!(
        body["detail"]
            .as_str()
            .unwrap()
            .contains("another program is writing"),
        "{body}"
    );
    lock.execute_batch("ROLLBACK").unwrap();
    assert_eq!(s.snapshot(), before);
    assert!(s.projected().is_empty());
}

// @spec DSRV-RTE-043, DASH-SET-EXP-005
#[tokio::test]
async fn a_save_whose_projections_cannot_be_rewritten_is_still_saved_with_a_warning_and_a_log_line()
{
    let s = site(&["avatar"]).await;
    s.break_projections();
    let r = s
        .put(&json!({"etag": s.etag(), "expressions": map()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let body = json_body(&r);
    assert_eq!(
        (body["ok"].clone(), body["etag"].clone()),
        (json!(true), json!(s.etag()))
    );
    assert_eq!(body["restart"], json!(["avatar"]));
    let warnings = body["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    let w = warnings[0].as_str().unwrap();
    assert!(
        w.starts_with("the emotion map is saved, but its projections could not be rewritten: ")
            && w.ends_with("; a unit started now reads the map its start projects"),
        "{w}"
    );
    assert_eq!(
        s.store.lock().unwrap().expressions_raw().unwrap(),
        Some(map())
    );
    let logged = s.lines("projections could not be rewritten");
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0]["level"], 40, "warn");
}

// @spec DSRV-RTE-027, DSRV-RTE-028
#[tokio::test]
async fn keys_are_stored_and_answered_in_the_order_a_javascript_round_trip_gives_and_a_lone_surrogate_is_refused_at_its_key()
 {
    let s = site(&[]).await;
    let body = format!(
        r#"{{"etag":"{}","expressions":{{"vtube-studio":{{"happy":"h","gestures":{{"b":"x","10":"y","2":"z","a":"w"}}}}}}}}"#,
        s.etag()
    );
    let r = s.put_text(&body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let stored = s.store.lock().unwrap().expressions_raw().unwrap().unwrap();
    let keys: Vec<&String> = stored["vtube-studio"]["gestures"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(
        keys,
        ["2", "10", "b", "a"],
        "integer-like keys first, ascending"
    );
    let got = get(s.port(), "/avatar/expressions").await.text();
    assert!(
        got.contains(r#""gestures":{"2":"z","10":"y","b":"x","a":"w"}"#),
        "{got}"
    );
    // An unpaired surrogate in a name reaches the schema, which refuses it at that key; the body is JSON.
    let lone = format!(
        r#"{{"etag":"{}","expressions":{{"vtube-studio":{{"gestures":{{"a":"\ud83d"}}}}}}}}"#,
        s.etag()
    );
    let r = s.put_text(&lone).await;
    assert_eq!(r.status, 400);
    let issues = json_body(&r)["issues"].clone();
    assert_eq!(issues.as_array().unwrap().len(), 1, "{issues}");
    assert_eq!(issues[0]["path"], "expressions.vtube-studio.gestures.a");
}

// @spec DSRV-RTE-027
#[test]
fn a_value_reaches_the_store_as_the_text_json_stringify_writes_with_the_markers_of_the_numbers_it_cannot()
 {
    let v = Json::parse(r#"{"b":1,"2":1e999,"a":"\ud83d","c":-1e999,"d":[1.0,1e21,0.5]}"#).unwrap();
    assert_eq!(
        boundary_text(&v),
        r#"{"2":"\u0000number:Infinity","b":1,"a":"\ud83d","c":"\u0000number:-Infinity","d":[1,1e+21,0.5]}"#
    );
    assert_eq!(boundary_text(&Json::Num(f64::NAN)), r#""\u0000number:NaN""#);
}

// @spec DSRV-RTE-028
#[test]
fn a_value_read_from_the_store_has_its_number_and_surrogate_markers_replaced_in_values_and_keys() {
    let v = json!({
        "inf": "\u{0}number:Infinity",
        "nan": "\u{0}number:NaN",
        "s": "\u{0}surrogate:d83d x",
        "\u{0}surrogate:dc00": 1,
        "10": true, "2": null,
    });
    let j = from_boundary(&v).unwrap();
    assert_eq!(j.get("inf"), Some(&Json::Num(f64::INFINITY)));
    assert!(matches!(j.get("nan"), Some(Json::Num(n)) if n.is_nan()));
    assert_eq!(
        j.stringify(),
        r#"{"2":null,"10":true,"inf":null,"nan":null,"s":"\ud83d x","\udc00":1}"#
    );
}

// ------------------------------------------------------------------------------------------------------------- the retry

// @spec DSRV-RTE-026
#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_write_is_retried_with_the_lock_released_between_attempts() {
    let s = site_as(&[], Profile::Dashboard).await;
    let lock = s.hold_write_lock();
    let store = s.store.clone();
    let change = StoreChange {
        personality: Some(Some("held".into())),
        ..StoreChange::default()
    };
    let waits = BusyWaits::new();
    let wait = waits.hook();
    let t = Instant::now();
    let write = tokio::spawn(async move {
        write_with_retry(&store, &wait, change, WriteOptions::default()).await
    });
    let mut free = 0;
    while t.elapsed() < Duration::from_millis(1200) {
        if s.store.try_lock().is_ok() {
            free += 1;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        free >= 20,
        "the store was free in only {free} samples while the write waited"
    );
    let err = write.await.unwrap().unwrap_err();
    assert_eq!(err.kind, "busy");
    assert_eq!(
        waits.recorded(),
        [50, 100, 200, 400, 800],
        "50 + 100 + 200 + 400 + 800 ms were waited"
    );
    lock.execute_batch("ROLLBACK").unwrap();
}

// @spec DSRV-RTE-026
#[tokio::test(flavor = "multi_thread")]
async fn a_write_whose_blocker_leaves_during_the_retries_commits_and_a_conflict_is_not_retried() {
    let s = site_as(&[], Profile::Dashboard).await;
    let lock = s.hold_write_lock();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        lock.execute_batch("ROLLBACK").unwrap();
    });
    let change = StoreChange {
        personality: Some(Some("after the wait".into())),
        ..StoreChange::default()
    };
    let r = write_with_retry(
        &s.store,
        &timer_wait(),
        change.clone(),
        WriteOptions::default(),
    )
    .await
    .unwrap();
    assert!(matches!(r, WriteResult::Committed { .. }), "{r:?}");
    releaser.join().unwrap();
    let stale = WriteOptions {
        expected_revision: Some(ExpectedRevision::Is(s.revision() + 5)),
        ..WriteOptions::default()
    };
    let waits = BusyWaits::new();
    waits.instant();
    let r = write_with_retry(&s.store, &waits.hook(), change, stale)
        .await
        .unwrap();
    assert!(matches!(r, WriteResult::Conflict { .. }), "{r:?}");
    assert_eq!(
        waits.recorded(),
        Vec::<u64>::new(),
        "a conflict is not retried"
    );
}

// ----------------------------------------------------------------------------------------------------------- the root

// @spec DSRV-RTE-030, DSRV-RTE-039
#[test]
fn the_root_is_the_explicit_one_else_the_nearest_workspace_root_and_never_a_guess_in_the_test_environment()
 {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("a");
    let deep = ws.join("b/c");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(ws.join("pnpm-workspace.yaml"), "packages: []\n").unwrap();
    let explicit = dir.path().join("named");
    for test_env in [false, true] {
        assert_eq!(
            resolve_root(Some(explicit.clone()), test_env, &deep).unwrap(),
            explicit
        );
    }
    assert_eq!(resolve_root(None, false, &deep).unwrap(), ws);
    let bare = dir.path().join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    assert_eq!(
        resolve_root(None, false, &bare).unwrap(),
        bare,
        "no workspace above: the directory itself"
    );
    match resolve_root(None, true, &deep) {
        Err(StartError::Root(m)) => {
            assert!(m.contains("COHOST_TEST_ENV") && m.contains("root"), "{m}");
        }
        other => panic!("{other:?}"),
    }
}

// @spec DSRV-RTE-040, DSRV-RTE-041
#[test]
fn the_binary_reads_the_test_root_in_a_test_run_and_ignores_it_outside_one() {
    use std::ffi::OsString;
    let root = || Some(OsString::from("/tmp/named-root"));
    let on = || Some(OsString::from("1"));
    assert_eq!(
        root_from_env(on(), root()),
        Some(PathBuf::from("/tmp/named-root")),
        "a test run takes the named root"
    );
    assert_eq!(root_from_env(on(), None), None);
    assert_eq!(root_from_env(on(), Some(OsString::new())), None);
    assert_eq!(
        root_from_env(None, root()),
        None,
        "outside a test run the variable is ignored"
    );
    assert_eq!(root_from_env(Some(OsString::new()), root()), None);
}

// @spec DSRV-RTE-039, DSRV-RTE-040, DSRV-LOC-001, DSRV-PROC-001
#[test]
fn the_binary_in_the_test_environment_without_a_root_refuses_before_it_opens_the_store() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pnpm-workspace.yaml"), "packages: []\n").unwrap();
    let data = dir.path().join("data");
    for named in [None, Some("")] {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_cohost-dashboard"));
        cmd.current_dir(dir.path())
            .env_clear()
            .env("COHOST_TEST_ENV", "1")
            .env("COHOST_DATA_DIR", &data)
            .env("COHOST_KEY_FILE", dir.path().join("master.key"));
        if let Some(root) = named {
            cmd.env("COHOST_TEST_ROOT", root);
        }
        let out = cmd.output().unwrap();
        // The refusal is a `fatal` line of the server's log, on standard output; standard error stays empty (DSRV-PROC-001).
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(1), "{stdout}");
        assert!(
            stdout.contains("COHOST_TEST_ENV") && stdout.contains("COHOST_TEST_ROOT"),
            "{stdout}"
        );
        assert!(out.stderr.is_empty());
        assert!(!data.exists(), "the settings store was not opened");
    }
}

// ------------------------------------------------------------------------------------------ the temporary-directory fixture check

#[test]
fn the_fixture_root_check_follows_links_and_dots_and_refuses_a_path_that_is_not_below_the_temporary_directory()
 {
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();
    assert!(
        check_temp_root(&t.join("fresh/ws"), t).is_ok(),
        "a root that does not exist yet"
    );
    assert!(check_temp_root(t, t).is_ok());
    assert!(check_temp_root(Path::new("/"), t).is_err());
    assert!(
        check_temp_root(&t.join("../outside/ws"), t).is_err(),
        "a dot-dot that names a directory that does not exist"
    );
    assert!(
        check_temp_root(&t.join("missing/../../outside"), t).is_err(),
        "a dot-dot below a missing directory"
    );
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    assert!(
        check_temp_root(&home.join("never-made-here/x"), t).is_err(),
        "an absolute path elsewhere"
    );
    let link = t.join("link");
    std::os::unix::fs::symlink("/usr", &link).unwrap();
    assert!(
        check_temp_root(&link.join("deep/ws"), t).is_err(),
        "a link that leaves the directory, with a root below it that does not exist"
    );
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

// @spec DSRV-RTE-042, DSRV-RTE-035
#[tokio::test(flavor = "multi_thread")]
async fn a_personality_save_whose_client_goes_away_after_its_body_still_projects_and_publishes_the_reload()
 {
    let s = site(&[]).await;
    s.bus.set_step_delay(Duration::from_millis(400));
    let bearer = format!("Bearer {TOKEN}");
    let client = send_whole(
        s.port(),
        "PUT",
        "/personality",
        &[("authorization", &bearer)],
        b"# gone\n",
    )
    .await;
    let mut names: Vec<String> = personality_units()
        .iter()
        .map(|u| u.compose_name.clone())
        .collect();
    names.sort();
    eventually("the projections were not written", || {
        s.projected() == names
    })
    .await;
    // The body was read and the save is under way: the client goes away while the publish is in flight.
    drop(client);
    assert!(
        s.entries().is_empty(),
        "the publish is still in flight when the client has gone"
    );
    eventually("the reload was not published", || !s.entries().is_empty()).await;
    assert_eq!(
        s.entries(),
        [(
            "control".to_string(),
            r#"{"cmd":"reload_personality"}"#.to_string()
        )]
    );
    assert_eq!(
        s.store.lock().unwrap().personality().unwrap().as_deref(),
        Some("# gone\n")
    );
}

// @spec DSRV-RTE-042
#[tokio::test(flavor = "multi_thread")]
async fn an_expressions_save_whose_client_goes_away_while_its_write_waits_still_commits_and_projects()
 {
    let s = site_as(&[], Profile::Dashboard).await;
    let lock = s.hold_write_lock();
    let body = json!({"etag": s.etag(), "expressions": map()}).to_string();
    let bearer = format!("Bearer {TOKEN}");
    let client = send_whole(
        s.port(),
        "PUT",
        "/avatar/expressions",
        &[("authorization", &bearer)],
        body.as_bytes(),
    )
    .await;
    // The body is read and the write is waiting on the lock: the client goes away.
    until_a_write_waits(&s.store).await;
    drop(client);
    tokio::time::sleep(Duration::from_millis(100)).await;
    lock.execute_batch("ROLLBACK").unwrap();
    let mut names: Vec<String> = expressions_units()
        .iter()
        .map(|u| u.compose_name.clone())
        .collect();
    names.sort();
    eventually("the projections were not written", || {
        s.projected() == names
    })
    .await;
    assert_eq!(
        s.store.lock().unwrap().expressions_raw().unwrap(),
        Some(map())
    );
}

// ---------------------------------------------------------------------------------------------------------- PUT /personality

// @spec DSRV-RTE-035, DASH-SRV-HTTP-006, STORE-PROJ-006
#[tokio::test]
async fn a_personality_save_rewrites_the_projection_of_every_unit_that_declares_it_before_the_reload_is_published()
 {
    let s = site(&[]).await;
    s.bus.set_hang_append(true);
    let port = s.port();
    let req = tokio::spawn(async move {
        let bearer = format!("Bearer {TOKEN}");
        raw(
            port,
            "PUT",
            "/personality",
            &[("authorization", &bearer)],
            b"# Coco v3\n",
        )
        .await
    });
    let units = personality_units();
    assert!(!units.is_empty());
    let mut names: Vec<String> = units.iter().map(|u| u.compose_name.clone()).collect();
    names.sort();
    let t = Instant::now();
    while s.projected() != names {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the projections were not written before the publish: {:?}",
            s.projected()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(s.entries().is_empty(), "the publish is still waiting");
    for u in &units {
        let p = s.projection(&u.compose_name);
        assert_eq!(p["documents"]["personality"], "# Coco v3\n", "{}", u.id);
        assert_eq!(p["revision"], s.revision());
    }
    req.abort();
    s.bus.set_hang_append(false);
}

// @spec DSRV-RTE-035, DASH-SRV-HTTP-006
#[tokio::test]
async fn a_personality_save_publishes_the_reload_and_answers_204_with_no_body_and_no_extra_header()
{
    let s = site(&[]).await;
    let r = s.personality(b"# Coco v2\n").await;
    assert_eq!(r.status, 204, "{}", r.text());
    assert!(r.body.is_empty());
    let names = r.names();
    assert!(
        !names.contains(&"x-cohost-warning".to_string())
            && !names.contains(&"content-type".to_string()),
        "{names:?}"
    );
    assert_eq!(
        s.store.lock().unwrap().personality().unwrap().as_deref(),
        Some("# Coco v2\n")
    );
    assert_eq!(
        s.entries(),
        [(
            "control".to_string(),
            r#"{"cmd":"reload_personality"}"#.to_string()
        )]
    );
    assert_eq!(get(s.port(), "/personality").await.text(), "# Coco v2\n");
}

// @spec DSRV-RTE-035, DASH-SRV-HTTP-006
#[tokio::test]
async fn a_personality_save_without_the_token_is_401_and_nothing_is_written_projected_or_published()
{
    let s = site(&[]).await;
    let before = s.snapshot();
    let r = s
        .request("PUT", "/personality", false, b"# not mine\n")
        .await;
    assert_eq!(r.status, 401);
    assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
    assert_eq!(s.snapshot(), before);
    assert!(s.projected().is_empty() && s.entries().is_empty());
}

// @spec DSRV-RTE-035, DASH-SRV-HTTP-011, DASH-SRV-HTTP-018
#[tokio::test]
async fn a_personality_body_over_64_kib_is_413_text_one_that_is_not_utf8_is_400_and_64_kib_exactly_is_saved()
 {
    let s = site(&[]).await;
    let before = s.snapshot();
    let r = s.personality("x".repeat(64 * 1024 + 1).as_bytes()).await;
    assert_eq!((r.status, r.text().as_str()), (413, "body too large"));
    assert_eq!(r.header("content-type"), None);
    let r = s.personality(&[0xc3, 0x28]).await;
    assert_eq!(r.status, 400);
    assert_eq!(
        r.text(),
        r#"{"ok":false,"issues":[{"path":"","message":"the body is not valid UTF-8"}]}"#
    );
    assert_eq!(s.snapshot(), before);
    assert!(s.entries().is_empty());
    let r = s.personality("y".repeat(64 * 1024).as_bytes()).await;
    assert_eq!(r.status, 204);
    assert_eq!(
        s.store
            .lock()
            .unwrap()
            .personality()
            .unwrap()
            .unwrap()
            .len(),
        64 * 1024
    );
}

// @spec DSRV-RTE-036, DASH-SRV-HTTP-006
#[tokio::test]
async fn a_personality_save_whose_projections_cannot_be_written_is_still_saved_and_published_with_a_warning_header_and_a_log_line()
 {
    let s = site(&[]).await;
    s.break_projections();
    let r = s.personality(b"# Coco v4\n").await;
    assert_eq!(r.status, 204);
    let w = r.header("x-cohost-warning").expect("the warning header");
    assert!(
        w.starts_with("the personality is saved, but its projections could not be rewritten: "),
        "{w}"
    );
    assert!(
        w.len() <= 500 && w.bytes().all(|b| (0x20..=0x7e).contains(&b)),
        "{w}"
    );
    assert_eq!(
        s.store.lock().unwrap().personality().unwrap().as_deref(),
        Some("# Coco v4\n")
    );
    assert_eq!(s.entries().len(), 1, "the reload is still published");
    let logged = s.lines("the personality is saved, but its projections could not be rewritten");
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0]["level"], 40);
}

// @spec DSRV-RTE-036
#[test]
fn the_warning_header_writes_each_utf_16_unit_outside_printable_ascii_as_a_question_mark_and_cuts_at_500()
 {
    assert_eq!(warning_header("plain text ~ !"), "plain text ~ !");
    assert_eq!(warning_header("a\nb\tc\u{7f}d\u{e9}e"), "a?b?c?d?e");
    assert_eq!(
        warning_header("x\u{1f600}y"),
        "x??y",
        "an astral character is two units"
    );
    let long = "a".repeat(600);
    assert_eq!(warning_header(&long), "a".repeat(500));
    let wide = "\u{1f600}".repeat(300);
    assert_eq!(warning_header(&wide), "?".repeat(500));
}

// @spec DSRV-RTE-037
#[tokio::test]
async fn a_reload_that_cannot_be_published_after_the_save_is_a_500_and_the_save_and_projections_stay()
 {
    let s = site(&[]).await;
    s.bus.set_fail_append(true);
    let r = s.personality(b"# Coco v5\n").await;
    assert_eq!(r.status, 500);
    assert!(r.text().starts_with("Error: "), "{}", r.text());
    assert_eq!(r.header("content-type"), None);
    assert_eq!(
        s.store.lock().unwrap().personality().unwrap().as_deref(),
        Some("# Coco v5\n")
    );
    assert!(!s.projected().is_empty());
    assert_eq!(s.lines("request failed").len(), 1);
}

// @spec DSRV-RTE-035, DSRV-RTE-026
#[tokio::test]
async fn a_personality_write_that_fails_is_the_500_of_the_one_error_rule_naming_the_store() {
    let s = site_as(&[], Profile::Dashboard).await;
    let before = s.snapshot();
    let lock = s.hold_write_lock();
    let r = s.personality(b"# never\n").await;
    lock.execute_batch("ROLLBACK").unwrap();
    assert_eq!(r.status, 500);
    assert!(
        r.text().starts_with("StoreError: ") && r.text().contains("another program is writing"),
        "{}",
        r.text()
    );
    assert_eq!(s.snapshot(), before);
    assert!(s.entries().is_empty());
}

// @spec DSRV-RTE-035
#[test]
fn a_write_the_store_did_not_commit_is_answered_409_with_the_revision_or_400_with_the_issues_as_json_never_cached()
 {
    assert!(refused_write(&WriteResult::Committed { revision: 3 }).is_none());
    let conflict = refused_write(&WriteResult::Conflict { revision: 7 }).unwrap();
    let invalid = refused_write(&WriteResult::Invalid {
        issues: vec![StoreIssue {
            path: "personality".into(),
            message: "is longer than 65536 bytes".into(),
        }],
    })
    .unwrap();
    for (r, status, body) in [
        (conflict, 409, r#"{"ok":false,"etag":"7"}"#),
        (
            invalid,
            400,
            r#"{"ok":false,"issues":[{"path":"personality","message":"is longer than 65536 bytes"}]}"#,
        ),
    ] {
        assert_eq!(r.status().as_u16(), status);
        assert_eq!(r.headers()["content-type"], "application/json");
        assert_eq!(r.headers()["cache-control"], "no-store");
        let bytes =
            futures_util::FutureExt::now_or_never(axum::body::to_bytes(r.into_body(), 1 << 20))
                .unwrap()
                .unwrap();
        assert_eq!(String::from_utf8_lossy(&bytes), body);
    }
}

// ----------------------------------------------------------------------------------------------------------- the LAN listener

// @spec DSRV-RTE-038, DASH-SET-EXP-003, DASH-HOST-002
#[tokio::test]
async fn none_of_the_three_routes_is_served_on_the_lan_listener() {
    let s = site(&[]).await;
    let before = s.snapshot();
    let body = json!({"etag": s.etag(), "expressions": map()}).to_string();
    let bearer = format!("Bearer {TOKEN}");
    let auth = [("authorization", bearer.as_str())];
    for (method, path, b) in [
        ("GET", "/avatar/expressions", ""),
        ("PUT", "/avatar/expressions", body.as_str()),
        ("PUT", "/personality", "# lan\n"),
    ] {
        let r = raw(s.lan(), method, path, &auth, b.as_bytes()).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (404, "not found"),
            "{method} {path}"
        );
    }
    assert_eq!(s.snapshot(), before);
    assert!(s.entries().is_empty());
}
