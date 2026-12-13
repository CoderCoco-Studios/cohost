//! `GET /store` and the `/store/*` routes of the Store screen (DASH-SET-STORE-001 to -013; DSRV-OWN-004, DSRV-OWN-005; settings-store
//! STORE-APP-003) in normal mode and in config recovery mode: which tier guards each route, what each answer carries, and what a
//! restore, an import, a rotation and a credential reset change and end.
//!
//! Every store here is in a fresh temporary directory and every token, credential and passphrase is plainly fake.
mod common;
mod recovery_site;
use cohost_control::manifest::service_manifest;
use cohost_dashboard::access::new_owner_session;
use cohost_dashboard::feed::{BusReach, Feed, FeedOptions, StackLogBody, StackSource};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes::{self, App};
use cohost_store::store::{Store, StoreChange};
use common::*;
use recovery_site::{Cause, Opts, Site, db_state, json_of};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use tracing::instrument::WithSubscriber;

/// A fake credential, and the path it is stored under.
const FAKE: &str = "sk-fake-credential-value-0123456789";
const SECRET_PATH: &str = "llm.openai.api_key";
/// A fake passphrase, long enough.
const PASSPHRASE: &str = "a fake passphrase of an export";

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

/// The normal dashboard over a seeded store with `TOKEN` and one credential set, on loopback, with its log captured.
struct World {
    dir: tempfile::TempDir,
    app: Arc<App>,
    listeners: Listeners,
    port: u16,
    log: Arc<Capture>,
}

fn set_secret(s: &mut Store) {
    let mut secrets = BTreeMap::new();
    secrets.insert(SECRET_PATH.to_string(), Some(FAKE.to_string()));
    let change = StoreChange {
        secrets: Some(secrets),
        ..Default::default()
    };
    s.write(&change, &Default::default()).unwrap();
}

impl World {
    async fn start(running: &[&str]) -> World {
        Self::start_with(running, |s| {
            s.set_token(cohost_store::token::NewToken::Given(TOKEN))
                .unwrap();
            set_secret(s);
        })
        .await
    }

    /// The dashboard over a store `before` prepared, which sets the token itself.
    async fn start_with(running: &[&str], before: impl FnOnce(&mut Store)) -> World {
        let dir = tempfile::tempdir().unwrap();
        let store = open_store_seeded(dir.path(), None, true);
        before(&mut store.lock().unwrap());
        let mut app = build_app(store, dir.path().join("ui"), dir.path().join("docs"));
        let mut options = FeedOptions::new(fake_bus::FakeBus::new());
        options.stack = Arc::new(Running(running.iter().map(|u| u.to_string()).collect()));
        app.feed = Feed::new(options);
        let app = Arc::new(app);
        let (dispatch, log) = logged_at(dir.path(), Some("trace"));
        let listeners = start_listeners(ListenerOptions {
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
        World {
            port: listeners.full_addr.port(),
            dir,
            app,
            listeners,
            log,
        }
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn data(&self) -> std::path::PathBuf {
        self.dir.path().join("data")
    }

    fn db(&self) -> String {
        db_state(&self.data())
    }

    fn key_file_text(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("key/master.key"))
            .unwrap()
            .trim()
            .to_string()
    }

    /// The `Cookie` header of a browser a fresh unlock link unlocked.
    async fn session(&self) -> String {
        let r = get(
            self.port,
            &format!("/unlock?n={}", self.app.links.issue().unwrap()),
        )
        .await;
        assert_eq!(r.status, 303);
        r.header("set-cookie")
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    async fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Resp {
        let mut h = vec![("content-type", "application/json")];
        h.extend_from_slice(headers);
        raw(self.port, method, path, &h, body).await
    }

    async fn bearer(&self, method: &str, path: &str, body: &Value) -> Resp {
        self.send(
            method,
            path,
            &[("authorization", &format!("Bearer {TOKEN}"))],
            body.to_string().as_bytes(),
        )
        .await
    }

    async fn owner(&self, method: &str, path: &str, body: &Value) -> Resp {
        let cookie = owner_cookie();
        let origin = self.origin();
        self.send(
            method,
            path,
            &[("cookie", &cookie), ("origin", &origin)],
            body.to_string().as_bytes(),
        )
        .await
    }

    async fn state(&self) -> Value {
        let r = get(self.port, "/store").await;
        assert_eq!(r.status, 200, "{}", r.text());
        json_of(&r)
    }

    /// The status of a gated request that writes nothing, carrying `headers`.
    async fn gated(&self, headers: &[(&str, &str)]) -> u16 {
        raw(self.port, "POST", "/unlock/link", headers, b"")
            .await
            .status
    }

    fn infos(&self) -> Vec<String> {
        self.log
            .entries()
            .iter()
            .filter(|e| e["level"] == 30)
            .map(|e| e["msg"].as_str().unwrap_or("").to_string())
            .collect()
    }

    fn with_store<T>(&self, f: impl FnOnce(&mut Store) -> T) -> T {
        f(&mut self.app.store.lock().unwrap())
    }
}

fn owner_cookie() -> String {
    format!("cohost_owner={}", new_owner_session(&owner_key()).unwrap())
}

/// Every file under `dir` but the server's own log, by its path: an export or a key written anywhere would add one.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n != "logs") {
                    stack.push(p);
                }
            } else {
                out.push(p.to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    out
}

fn no_store(r: &Resp) {
    assert_eq!(
        r.header("cache-control").as_deref(),
        Some("no-store"),
        "{}",
        r.text()
    );
}

// @spec DASH-SET-STORE-001, STORE-APP-003, DSRV-OWN-005
#[tokio::test]
async fn get_store_answers_the_check_the_backups_and_the_flags_to_anyone_and_carries_no_value() {
    let w = World::start(&[]).await;
    let r = get(w.port, "/store").await;
    assert_eq!(r.status, 200, "{}", r.text());
    no_store(&r);
    let body = json_of(&r);
    let revision = w.with_store(|s| s.revision().unwrap()).to_string();
    assert_eq!(
        body,
        json!({
            "revision": revision,
            "problems": [],
            "backups": [],
            "recoveryKeyUnconfirmed": true,
            "listenerKeySet": true,
            "secretsSet": 1,
        })
    );
    let listener = w
        .with_store(|s| s.ears_listener_key().unwrap())
        .expect("a token sets the listener key");
    let key = w.key_file_text();
    for value in [FAKE, TOKEN, listener.as_str(), key.as_str()] {
        assert!(!r.text().contains(value) && !r.head.contains(value));
    }
    // The backups are listed newest first, each with the time its name states.
    let first = w.with_store(|s| s.backup(None).unwrap());
    let second = w.with_store(|s| s.backup(None).unwrap());
    let names: Vec<String> = [&second, &first]
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    let listed = w.state().await["backups"].clone();
    assert_eq!(listed.as_array().unwrap().len(), 2);
    for (i, name) in names.iter().enumerate() {
        assert_eq!(listed[i]["name"], json!(name));
        let m = &name[7..23];
        assert_eq!(
            listed[i]["time"],
            json!(format!(
                "{}-{}-{}T{}:{}:{}Z",
                &m[0..4],
                &m[4..6],
                &m[6..8],
                &m[9..11],
                &m[11..13],
                &m[13..15]
            ))
        );
    }
    // The LAN listener serves none of the store routes.
    let lan = w.listeners.lan_addr.port();
    let host = format!("127.0.0.1:{lan}");
    let bearer = format!("Bearer {TOKEN}");
    for (method, path) in [
        ("GET", "/store"),
        ("GET", "/store/listener-key"),
        ("GET", "/store/recovery-key"),
        ("POST", "/store/backups"),
    ] {
        let r = raw(
            lan,
            method,
            path,
            &[("host", &host), ("authorization", &bearer)],
            b"",
        )
        .await;
        assert_eq!(r.status, 404, "{method} {path}");
    }
    w.listeners.stop().await;
}

// @spec DASH-SRV-CTRL-004, DASH-SRV-CTRL-011, DASH-SHELL-OWN-005, DASH-SET-STORE-008, DASH-SET-STORE-010, DASH-SET-STORE-012, DSRV-OWN-005
#[tokio::test]
async fn the_gated_store_routes_refuse_a_request_with_no_credential_and_the_owner_only_ones_everything_but_the_owner()
 {
    let w = World::start(&[]).await;
    let before = w.db();
    let files_before = files(w.dir.path());
    let gated = [
        ("POST", "/store/backups", json!({})),
        ("POST", "/store/restore", json!({"backup": "x"})),
        ("POST", "/store/export", json!({"secrets": false})),
        (
            "POST",
            "/store/import",
            json!({"text": "cohost_export: 1\n", "dryRun": true}),
        ),
        (
            "POST",
            "/store/reset-credentials",
            json!({"confirm": "delete credentials"}),
        ),
        ("GET", "/store/listener-key", json!(null)),
    ];
    let wrong = format!("Bearer {}", "w".repeat(40));
    for (method, path, body) in &gated {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        for headers in [vec![], vec![("authorization", wrong.as_str())]] {
            let r = w.send(method, path, &headers, body.as_bytes()).await;
            assert_eq!(r.status, 401, "{method} {path}: {}", r.text());
            assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
            no_store(&r);
            assert_eq!(json_of(&r), json!({"ok": false, "detail": "unauthorized"}));
        }
    }
    // The owner-only routes: the token, a browser session and nothing at all are answered the same 403, with no challenge.
    let session = w.session().await;
    let origin = w.origin();
    let bearer = format!("Bearer {TOKEN}");
    let owner = owner_cookie();
    let rotate = json!({"confirm": "rotate key"}).to_string();
    for (method, path, body) in [
        ("GET", "/store/recovery-key", ""),
        ("POST", "/store/rotate-key", rotate.as_str()),
    ] {
        for (what, headers) in [
            ("nothing", vec![]),
            ("the token", vec![("authorization", bearer.as_str())]),
            (
                "a browser session",
                vec![("cookie", session.as_str()), ("origin", origin.as_str())],
            ),
            (
                "the owner cookie beside a bearer",
                vec![
                    ("authorization", bearer.as_str()),
                    ("cookie", owner.as_str()),
                    ("origin", origin.as_str()),
                ],
            ),
        ] {
            let r = w.send(method, path, &headers, body.as_bytes()).await;
            assert_eq!(r.status, 403, "{method} {path} with {what}: {}", r.text());
            assert_eq!(r.header("www-authenticate"), None);
            no_store(&r);
            assert_eq!(json_of(&r)["ok"], json!(false));
            assert!(!r.text().contains("recoveryKey"));
        }
    }
    assert_eq!(w.db(), before, "nothing was written");
    assert_eq!(files(w.dir.path()), files_before, "no file was made");
    // A browser session passes the gated routes, as it passes every other gated route.
    let r = w
        .send(
            "POST",
            "/store/backups",
            &[("cookie", &session), ("origin", &origin)],
            b"{}",
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = w
        .send("GET", "/store/listener-key", &[("cookie", &session)], b"")
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-002
#[tokio::test]
async fn a_backup_is_taken_and_answered_with_its_name_and_the_list() {
    let w = World::start(&[]).await;
    let r = w.bearer("POST", "/store/backups", &json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    no_store(&r);
    let body = json_of(&r);
    let name = body["name"].as_str().unwrap().to_string();
    assert!(w.data().join("store/backups").join(&name).is_file());
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["backups"], w.state().await["backups"]);
    assert_eq!(body["backups"][0]["name"], json!(name));
    assert!(
        w.infos()
            .contains(&"a backup of the settings store was taken".to_string())
    );
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-003, DSRV-OWN-004, DSRV-OWN-006
#[tokio::test]
async fn a_restore_brings_back_the_backup_names_the_running_units_and_refuses_a_name_that_is_not_listed_or_a_file_that_is_no_backup()
 {
    let w = World::start(&["voice", "ears"]).await;
    let backup = w.with_store(|s| s.backup(None).unwrap());
    let name = backup.file_name().unwrap().to_string_lossy().into_owned();
    w.with_store(|s| {
        s.set_key("cohost.timezone", &json!("Asia/Tokyo"), &Default::default())
            .unwrap()
    });
    let changed = w.db();
    // Not a listed backup: a name outside the list, a path, and no name at all.
    for body in [
        json!({"backup": "cohost-20000101T000000Z.db"}),
        json!({"backup": "../cohost.db"}),
        json!({"backup": 3}),
        json!({}),
    ] {
        let r = w.bearer("POST", "/store/restore", &body).await;
        assert_eq!(r.status, 404, "{body}: {}", r.text());
        no_store(&r);
        assert_eq!(json_of(&r)["ok"], json!(false));
    }
    // A listed file that is no store: the store's checks refuse it, and nothing is written.
    let junk = "cohost-20010101T000000Z.db";
    std::fs::write(
        w.data().join("store/backups").join(junk),
        "junk ".repeat(500),
    )
    .unwrap();
    let r = w
        .bearer("POST", "/store/restore", &json!({"backup": junk}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(json_of(&r)["ok"], json!(false));
    assert!(json_of(&r)["detail"].is_string());
    assert_eq!(w.db(), changed, "nothing was written");
    assert!(!w.app.again.asked());
    // The backup comes back; the running units hold the settings they started with.
    let session = w.session().await;
    let origin = w.origin();
    let r = w
        .bearer("POST", "/store/restore", &json!({"backup": name}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    no_store(&r);
    assert_eq!(
        json_of(&r),
        json!({"ok": true, "restart": ["voice", "ears"], "again": false})
    );
    assert_ne!(
        w.with_store(|s| s.sections().unwrap()["cohost"]["timezone"].clone()),
        json!("Asia/Tokyo")
    );
    assert!(!w.app.again.asked(), "the store can run a normal dashboard");
    // The token and the sessions are the backup's: this backup holds the same token and session key, so both still pass.
    assert_eq!(
        w.gated(&[("authorization", &format!("Bearer {TOKEN}"))])
            .await,
        200
    );
    assert_eq!(
        w.gated(&[("cookie", &session), ("origin", &origin)]).await,
        200
    );
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-003, DSRV-START-024, DSRV-OWN-006
#[tokio::test]
async fn a_restore_that_leaves_no_token_verifier_says_again_and_asks_for_the_start_to_run_again_once_answered()
 {
    let w = World::start_with(&["voice"], |s| {
        // A backup older than the token.
        s.backup(None).unwrap();
        s.set_token(cohost_store::token::NewToken::Given(TOKEN))
            .unwrap();
    })
    .await;
    let name = w.state().await["backups"][0]["name"]
        .as_str()
        .unwrap()
        .to_string();
    let session = w.session().await;
    let origin = w.origin();
    let r = w
        .bearer("POST", "/store/restore", &json!({"backup": name}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        json_of(&r),
        json!({"ok": true, "restart": ["voice"], "again": true})
    );
    tokio::time::timeout(std::time::Duration::from_secs(10), w.app.again.wait())
        .await
        .expect("the start is asked to run again once the answer is sent");
    assert!(!w.with_store(|s| s.has_verifier().unwrap()));
    // The token and the session are the backup's, which holds none: neither passes any more.
    assert_eq!(
        w.gated(&[("authorization", &format!("Bearer {TOKEN}"))])
            .await,
        401
    );
    assert_eq!(
        w.gated(&[("cookie", &session), ("origin", &origin)]).await,
        401
    );
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-003, DASH-SET-STORE-008, DSRV-OWN-004
#[tokio::test]
async fn a_restore_of_a_backup_under_a_rotated_away_key_leaves_the_open_store_reading_under_the_key_that_came_back()
 {
    let w = World::start(&[]).await;
    let old_key = w.key_file_text();
    let backup = w.with_store(|s| s.backup(None).unwrap());
    let name = backup.file_name().unwrap().to_string_lossy().into_owned();
    let listener = w.with_store(|s| s.ears_listener_key().unwrap()).unwrap();
    let rotated = w
        .owner(
            "POST",
            "/store/rotate-key",
            &json!({"confirm": "rotate key"}),
        )
        .await;
    assert_eq!(rotated.status, 200, "{}", rotated.text());
    assert_ne!(w.key_file_text(), old_key);
    let r = w
        .bearer("POST", "/store/restore", &json!({"backup": name}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json_of(&r)["again"], json!(false), "{}", r.text());
    assert_eq!(w.key_file_text(), old_key, "the kept key is the key file");
    // The server's one store reads under the key file as it now is: the key it shows, and a row it decrypts.
    let shown = w.owner("GET", "/store/recovery-key", &json!(null)).await;
    assert_eq!(shown.status, 200, "{}", shown.text());
    assert_eq!(json_of(&shown)["recoveryKey"], json!(old_key));
    let key = w.bearer("GET", "/store/listener-key", &json!(null)).await;
    assert_eq!(key.status, 200, "{}", key.text());
    assert_eq!(json_of(&key)["listenerKey"], json!(listener));
    assert_eq!(
        w.with_store(|s| s.secret(SECRET_PATH).unwrap()).as_deref(),
        Some(FAKE)
    );
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-004, STORE-APP-003, DSRV-OWN-005
#[tokio::test]
async fn an_export_is_answered_as_text_written_to_no_file_with_credentials_only_under_a_passphrase_of_twelve_characters()
 {
    let w = World::start(&[]).await;
    let files_before = files(w.dir.path());
    let before = w.db();
    let plain = w
        .bearer("POST", "/store/export", &json!({"secrets": false}))
        .await;
    assert_eq!(plain.status, 200, "{}", plain.text());
    no_store(&plain);
    let text = json_of(&plain)["text"].as_str().unwrap().to_string();
    assert!(text.contains("cohost_export: 1"), "{text}");
    assert!(!text.contains(FAKE) && !text.contains("enc1:"));
    for body in [
        json!({"secrets": true, "passphrase": "eleven char"}),
        json!({"secrets": true, "passphrase": 123456789012u64}),
        json!({"secrets": true}),
        json!({"secrets": "yes"}),
        json!({}),
        json!([]),
    ] {
        let r = w.bearer("POST", "/store/export", &body).await;
        assert_eq!(r.status, 400, "{body}: {}", r.text());
        no_store(&r);
        let answer = json_of(&r);
        assert_eq!(answer["ok"], json!(false));
        assert!(answer["detail"].is_string() && answer.get("text").is_none());
        assert!(!r.text().contains("eleven char"));
    }
    let sealed = w
        .bearer(
            "POST",
            "/store/export",
            &json!({"secrets": true, "passphrase": PASSPHRASE}),
        )
        .await;
    assert_eq!(sealed.status, 200, "{}", sealed.text());
    let sealed_text = json_of(&sealed)["text"].as_str().unwrap().to_string();
    assert!(
        sealed_text.contains(SECRET_PATH) && sealed_text.contains("enc1:"),
        "{sealed_text}"
    );
    assert!(!sealed_text.contains(FAKE) && !sealed.text().contains(PASSPHRASE));
    assert_eq!(files(w.dir.path()), files_before, "no file was written");
    assert_eq!(w.db(), before);
    let log = w.log.text();
    let line = sealed_text
        .lines()
        .find(|l| l.contains("enc1:"))
        .unwrap()
        .trim();
    for hidden in [PASSPHRASE, FAKE, line, "eleven char", "cohost_export"] {
        assert!(!log.contains(hidden), "the log holds {hidden}");
    }
    // Over the 64 KiB cap: the 413 of every route.
    let big = json!({"secrets": true, "passphrase": "p".repeat(70_000)});
    let r = w.bearer("POST", "/store/export", &big).await;
    assert_eq!(r.status, 413);
    w.listeners.stop().await;
}

/// The export of a store like the world's, with the timezone changed and, when `secrets`, a credential under `PASSPHRASE`.
fn an_export(secrets: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_seeded(dir.path(), None, true);
    let mut s = store.lock().unwrap();
    s.set_key("cohost.timezone", &json!("Asia/Tokyo"), &Default::default())
        .unwrap();
    if secrets {
        set_secret(&mut s);
    }
    cohost_store::codec::export_store(&s, secrets.then_some(PASSPHRASE)).unwrap()
}

// @spec DASH-SET-STORE-005, DSRV-OWN-005
#[tokio::test]
async fn an_import_is_planned_by_a_dry_run_that_writes_nothing_and_made_only_with_the_revision_the_plan_was_made_at()
 {
    let w = World::start(&["brain"]).await;
    let text = an_export(false);
    let before = w.db();
    let dry = w
        .bearer(
            "POST",
            "/store/import",
            &json!({"text": text, "dryRun": true}),
        )
        .await;
    assert_eq!(dry.status, 200, "{}", dry.text());
    no_store(&dry);
    let plan = json_of(&dry);
    let etag = w.with_store(|s| s.revision().unwrap()).to_string();
    assert_eq!(plan["ok"], json!(true));
    assert_eq!(plan["etag"], json!(etag));
    assert_eq!(
        plan["plan"]["sections"],
        json!({"added": [], "changed": ["cohost"], "removed": []})
    );
    assert_eq!(
        plan["plan"]["documents"]["added"],
        json!([]),
        "{}",
        dry.text()
    );
    assert_eq!(plan["plan"]["secrets"], json!([]));
    assert!(plan["plan"]["notes"].is_array());
    assert!(!dry.text().contains("Asia/Tokyo"), "a plan holds no value");
    assert_eq!(w.db(), before, "a dry run writes nothing");
    // Another revision than the store's: 409 with the store's, and nothing written.
    for stale in ["0", "not a revision"] {
        let r = w
            .bearer(
                "POST",
                "/store/import",
                &json!({"text": text, "dryRun": false, "etag": stale}),
            )
            .await;
        assert_eq!(r.status, 409, "{}", r.text());
        no_store(&r);
        assert_eq!(json_of(&r), json!({"ok": false, "etag": etag}));
    }
    // A body that is not the route's, a file that does not parse and one that does not validate: 400 with issues.
    for body in [
        json!({"text": text}),
        json!({"text": text, "dryRun": false}),
        json!({"text": 1, "dryRun": true}),
        json!({"text": text, "dryRun": true, "passphrase": 4}),
        json!({"text": "{ not: yaml: at: all", "dryRun": true}),
        json!({"text": "cohost_export: 1\nsettings:\n  llm:\n    temperature: 99\n", "dryRun": true}),
        json!({"text": "cohost_export: 1\nsettings:\n  llm:\n    temperature: 99\n", "dryRun": false, "etag": etag}),
    ] {
        let r = w.bearer("POST", "/store/import", &body).await;
        assert_eq!(r.status, 400, "{body}: {}", r.text());
        no_store(&r);
        let answer = json_of(&r);
        assert_eq!(answer["ok"], json!(false));
        assert!(
            answer["issues"].as_array().is_some_and(|i| !i.is_empty()),
            "{}",
            r.text()
        );
    }
    assert_eq!(w.db(), before, "nothing was written");
    let done = w
        .bearer(
            "POST",
            "/store/import",
            &json!({"text": text, "dryRun": false, "etag": etag}),
        )
        .await;
    assert_eq!(done.status, 200, "{}", done.text());
    no_store(&done);
    assert_eq!(
        json_of(&done),
        json!({"ok": true, "restart": ["brain"], "again": false})
    );
    assert_eq!(
        w.with_store(|s| s.sections().unwrap()["cohost"]["timezone"].clone()),
        json!("Asia/Tokyo")
    );
    assert!(!w.app.again.asked());
    assert!(
        !w.log.text().contains("Asia/Tokyo"),
        "no text of the import"
    );
    // Over the 1 MiB cap: the 413 of every route.
    let big = json!({"text": "#".repeat(1024 * 1024 + 1), "dryRun": true});
    let r = w.bearer("POST", "/store/import", &big).await;
    assert_eq!(r.status, 413);
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-005, STORE-APP-003, DSRV-OWN-005
#[tokio::test]
async fn an_import_with_credentials_lists_their_paths_and_sets_them_only_with_the_files_passphrase()
{
    let w = World::start_with(&[], |s| {
        s.set_token(cohost_store::token::NewToken::Given(TOKEN))
            .unwrap();
    })
    .await;
    let text = an_export(true);
    let before = w.db();
    // The dry run without the passphrase lists the paths the file would set, so the screen can ask for it.
    let dry = w
        .bearer(
            "POST",
            "/store/import",
            &json!({"text": text, "dryRun": true}),
        )
        .await;
    assert_eq!(dry.status, 200, "{}", dry.text());
    let etag = json_of(&dry)["etag"].as_str().unwrap().to_string();
    assert_eq!(json_of(&dry)["plan"]["secrets"], json!([SECRET_PATH]));
    let wrong = "a wrong passphrase, long enough";
    for (body, what) in [
        (
            json!({"text": text, "dryRun": false, "etag": etag}),
            "no passphrase",
        ),
        (
            json!({"text": text, "dryRun": false, "etag": etag, "passphrase": ""}),
            "an empty passphrase",
        ),
        (
            json!({"text": text, "dryRun": false, "etag": etag, "passphrase": wrong}),
            "a wrong passphrase",
        ),
        (
            json!({"text": text, "dryRun": true, "passphrase": wrong}),
            "a wrong passphrase on the dry run",
        ),
    ] {
        let r = w.bearer("POST", "/store/import", &body).await;
        assert_eq!(r.status, 400, "{what}: {}", r.text());
        assert!(
            json_of(&r)["issues"]
                .as_array()
                .is_some_and(|i| !i.is_empty())
        );
        assert!(!r.text().contains(wrong));
    }
    assert_eq!(w.db(), before, "nothing was written");
    let dry = w
        .bearer(
            "POST",
            "/store/import",
            &json!({"text": text, "dryRun": true, "passphrase": PASSPHRASE}),
        )
        .await;
    assert_eq!(dry.status, 200, "{}", dry.text());
    assert_eq!(json_of(&dry)["plan"]["secrets"], json!([SECRET_PATH]));
    assert_eq!(w.db(), before, "a dry run writes nothing");
    let done = w
        .bearer(
            "POST",
            "/store/import",
            &json!({"text": text, "dryRun": false, "etag": etag, "passphrase": PASSPHRASE}),
        )
        .await;
    assert_eq!(done.status, 200, "{}", done.text());
    assert_eq!(
        w.with_store(|s| s.secret(SECRET_PATH).unwrap()).as_deref(),
        Some(FAKE)
    );
    let log = w.log.text();
    for (r, what) in [(&dry, "the dry run"), (&done, "the import")] {
        for hidden in [PASSPHRASE, FAKE, "enc1:"] {
            assert!(
                !r.text().contains(hidden) && !r.head.contains(hidden),
                "{what}"
            );
        }
    }
    for hidden in [PASSPHRASE, wrong, FAKE, "enc1:", "Asia/Tokyo"] {
        assert!(!log.contains(hidden), "the log holds {hidden}");
    }
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-008, DASH-SET-STORE-010, DASH-SHELL-OWN-005, STORE-APP-003, DSRV-OWN-005
#[tokio::test]
async fn the_owner_alone_reads_the_recovery_key_and_rotates_the_master_key_behind_the_typed_confirmation()
 {
    let w = World::start(&["brain"]).await;
    let key = w.key_file_text();
    let shown = w.owner("GET", "/store/recovery-key", &json!(null)).await;
    assert_eq!(shown.status, 200, "{}", shown.text());
    no_store(&shown);
    assert_eq!(json_of(&shown), json!({"ok": true, "recoveryKey": key}));
    w.with_store(|s| s.confirm_recovery_key().unwrap());
    let before = w.db();
    for body in [
        json!({"confirm": "rotate"}),
        json!({"confirm": "rotate key", "extra": true}),
        json!({"confirm": true}),
        json!({}),
        json!("rotate key"),
    ] {
        let r = w.owner("POST", "/store/rotate-key", &body).await;
        assert_eq!(r.status, 400, "{body}: {}", r.text());
        no_store(&r);
        assert_eq!(json_of(&r)["ok"], json!(false));
    }
    assert_eq!((w.db(), w.key_file_text()), (before, key.clone()));
    let session = w.session().await;
    let origin = w.origin();
    let r = w
        .owner(
            "POST",
            "/store/rotate-key",
            &json!({"confirm": "rotate key"}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    no_store(&r);
    assert_eq!(
        json_of(&r),
        json!({"ok": true}),
        "the answer carries no key"
    );
    let fresh = w.key_file_text();
    assert_ne!(fresh, key);
    assert_eq!(w.state().await["recoveryKeyUnconfirmed"], json!(true));
    let shown = w.owner("GET", "/store/recovery-key", &json!(null)).await;
    assert_eq!(json_of(&shown)["recoveryKey"], json!(fresh));
    // No credential's value changed and no session ended.
    assert_eq!(
        w.with_store(|s| s.secret(SECRET_PATH).unwrap()).as_deref(),
        Some(FAKE)
    );
    assert_eq!(
        w.gated(&[("cookie", &session), ("origin", &origin)]).await,
        200
    );
    // The key file that cannot be read: 409, with a detail and no key.
    std::fs::remove_file(w.dir.path().join("key/master.key")).unwrap();
    w.with_store(|s| {
        let mut o = cohost_store::store::StoreOptions::new(s.data_dir());
        o.key_file = Some(s.key_file().to_path_buf());
        o.key_optional = true;
        o.create_key = false;
        o.warn = Some(Box::new(|_| {}));
        *s = Store::open(&o).unwrap();
    });
    let gone = w.owner("GET", "/store/recovery-key", &json!(null)).await;
    assert_eq!(gone.status, 409, "{}", gone.text());
    no_store(&gone);
    assert_eq!(json_of(&gone)["ok"], json!(false));
    let log = w.log.text();
    for hidden in [key.as_str(), fresh.as_str()] {
        assert!(!log.contains(hidden), "a key is in the log");
        assert!(!r.text().contains(hidden) && !gone.text().contains(hidden));
    }
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-011, DASH-SET-STORE-012, DSRV-OWN-006, STORE-APP-003
#[tokio::test]
async fn deleting_every_credential_needs_the_typed_confirmation_ends_the_sessions_and_names_the_running_units_that_declare_one()
 {
    let declaring: Vec<&str> = service_manifest()
        .iter()
        .filter(|u| !u.secrets.is_empty())
        .map(|u| u.id)
        .collect();
    let bare = service_manifest()
        .iter()
        .find(|u| u.secrets.is_empty())
        .map(|u| u.id)
        .expect("a unit that declares no credential");
    let running = [declaring[0], bare];
    let w = World::start(&running).await;
    let listener = w.with_store(|s| s.ears_listener_key().unwrap()).unwrap();
    let shown = w.bearer("GET", "/store/listener-key", &json!(null)).await;
    assert_eq!(shown.status, 200, "{}", shown.text());
    no_store(&shown);
    assert_eq!(
        json_of(&shown),
        json!({"ok": true, "listenerKey": listener})
    );
    let before = (w.db(), w.key_file_text());
    for body in [
        json!({"confirm": "delete"}),
        json!({"confirm": "delete credentials", "extra": 1}),
        json!({}),
        json!(null),
    ] {
        let r = w.bearer("POST", "/store/reset-credentials", &body).await;
        assert_eq!(r.status, 400, "{body}: {}", r.text());
        no_store(&r);
    }
    assert_eq!((w.db(), w.key_file_text()), before, "nothing was written");
    let session = w.session().await;
    let origin = w.origin();
    let r = w
        .send(
            "POST",
            "/store/reset-credentials",
            &[("cookie", &session), ("origin", &origin)],
            json!({"confirm": "delete credentials"})
                .to_string()
                .as_bytes(),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    no_store(&r);
    assert_eq!(json_of(&r), json!({"ok": true, "restart": [declaring[0]]}));
    assert_ne!(w.key_file_text(), before.1, "a new key was made");
    assert!(!r.text().contains(&w.key_file_text()));
    // A backup was taken first; the store holds no credential and no listener key; every browser session is over; the token stays.
    assert_eq!(
        w.with_store(|s| s.secret_paths().unwrap()),
        Vec::<String>::new()
    );
    assert_eq!(
        w.gated(&[("cookie", &session), ("origin", &origin)]).await,
        401
    );
    let state = w.state().await;
    assert_eq!(state["backups"].as_array().unwrap().len(), 1);
    assert_eq!(state["secretsSet"], json!(0));
    assert_eq!(state["listenerKeySet"], json!(false));
    assert_eq!(state["recoveryKeyUnconfirmed"], json!(true));
    // While the store holds no listener key the read is a 409 for a request that passes the gate; the owner's passes without a token.
    let none = w.owner("GET", "/store/listener-key", &json!(null)).await;
    assert_eq!(none.status, 409, "{}", none.text());
    no_store(&none);
    assert_eq!(json_of(&none)["ok"], json!(false));
    assert_eq!(
        w.gated(&[("authorization", &format!("Bearer {TOKEN}"))])
            .await,
        200,
        "the token stays"
    );
    let log = w.log.text();
    for hidden in [listener.as_str(), FAKE, before.1.as_str()] {
        assert!(!log.contains(hidden), "a value is in the log");
    }
    w.listeners.stop().await;
}

// @spec DASH-SET-STORE-008, DASH-SET-STORE-013, DASH-SHELL-OWN-005
#[tokio::test]
async fn config_recovery_mode_shows_the_recovery_key_to_the_owner_while_only_the_settings_are_invalid_and_answers_the_other_store_routes_503()
 {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let key = std::fs::read_to_string(&site.paths.key)
        .unwrap()
        .trim()
        .to_string();
    let (cookie, origin) = site.owner();
    let shown = raw(
        site.port,
        "GET",
        "/store/recovery-key",
        &[("cookie", &cookie)],
        b"",
    )
    .await;
    assert_eq!(shown.status, 200, "{}", shown.text());
    no_store(&shown);
    assert_eq!(json_of(&shown), json!({"ok": true, "recoveryKey": key}));
    let a = recovery_site::auth();
    let with_token = raw(
        site.port,
        "GET",
        "/store/recovery-key",
        &[(a[0].0, a[0].1.as_str())],
        b"",
    )
    .await;
    assert_eq!(with_token.status, 403, "{}", with_token.text());
    assert_eq!(with_token.header("www-authenticate"), None);
    let before = site.db();
    for (method, path) in [
        ("GET", "/store"),
        ("GET", "/store/listener-key"),
        ("POST", "/store/backups"),
        ("POST", "/store/restore"),
        ("POST", "/store/export"),
        ("POST", "/store/import"),
        ("POST", "/store/rotate-key"),
        ("POST", "/store/reset-credentials"),
    ] {
        for headers in [
            vec![(a[0].0, a[0].1.as_str())],
            vec![("cookie", cookie.as_str()), ("origin", origin.as_str())],
        ] {
            let r = raw(site.port, method, path, &headers, b"{}").await;
            assert_eq!(r.status, 503, "{method} {path}: {}", r.text());
            no_store(&r);
            assert_eq!(json_of(&r)["ok"], json!(false));
        }
    }
    assert_eq!(site.db(), before);
    site.assert_absent(&[&key], &[&with_token]);
    site.stop().await;
    // Under another cause the owner is answered the mode's 503, and anyone else the 403.
    let site = Site::start(Cause::Damaged, Opts::default()).await;
    let (cookie, _) = site.owner();
    let r = raw(
        site.port,
        "GET",
        "/store/recovery-key",
        &[("cookie", &cookie)],
        b"",
    )
    .await;
    assert_eq!(r.status, 503, "{}", r.text());
    assert!(!r.text().contains("recoveryKey"));
    let r = raw(site.port, "GET", "/store/recovery-key", &[], b"").await;
    assert_eq!(r.status, 403, "{}", r.text());
    site.stop().await;
}
