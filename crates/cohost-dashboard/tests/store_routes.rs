//! `POST /access/token` (DASH-SHELL-ACC-013, DASH-SHELL-ACC-016; DSRV-OWN-004 to -006) in normal mode, in config recovery mode and in
//! setup mode: who may replace the control token, what the one answer carries and what replacing ends.
//!
//! Every store here is in a fresh temporary directory and every token is plainly fake.
mod common;
mod recovery_site;
use cohost_dashboard::access::{UnlockLinks, new_owner_session};
use cohost_dashboard::feed::{BusReach, Feed, FeedOptions, StackLogBody, StackSource};
use cohost_dashboard::listeners::{
    ListenerOptions, Listeners, RecoveryListenerOptions, Timeouts, start_listeners,
    start_setup_listener,
};
use cohost_dashboard::recovery::Valid;
use cohost_dashboard::routes::{self, App};
use cohost_dashboard::setup::{Setup, SetupDeps};
use cohost_store::store::Profile;
use cohost_store::token::{BearerChecker, BearerResult};
use common::*;
use recovery_site::{Cause, Opts, Site, db_state, json_of};
use serde_json::{Value, json};
use std::sync::Arc;
use tracing::instrument::WithSubscriber;

/// A token the owner types: fake, and long enough.
const OWN: &str = "an-owner-typed-fake-token-0123456789abcdef";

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

/// The normal dashboard over a store with `TOKEN` set, on loopback, with its log captured.
struct World {
    dir: tempfile::TempDir,
    app: Arc<App>,
    listeners: Listeners,
    port: u16,
    log: Arc<Capture>,
}

impl World {
    async fn start(running: &[&str]) -> World {
        let dir = tempfile::tempdir().unwrap();
        let store = open_store(dir.path(), Some(TOKEN));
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

    fn db(&self) -> String {
        db_state(&self.dir.path().join("data"))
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

    async fn post(&self, headers: &[(&str, &str)], body: &[u8]) -> Resp {
        let mut h = vec![("content-type", "application/json")];
        h.extend_from_slice(headers);
        raw(self.port, "POST", "/access/token", &h, body).await
    }

    async fn bearer(&self, token: &str, body: &[u8]) -> Resp {
        self.post(&[("authorization", &format!("Bearer {token}"))], body)
            .await
    }

    async fn owner(&self, body: &[u8]) -> Resp {
        let cookie = owner_cookie();
        let origin = self.origin();
        self.post(&[("cookie", &cookie), ("origin", &origin)], body)
            .await
    }

    /// The status of a gated request that writes nothing, carrying `headers`.
    async fn gated(&self, headers: &[(&str, &str)]) -> u16 {
        raw(self.port, "POST", "/unlock/link", headers, b"")
            .await
            .status
    }

    async fn gated_with(&self, token: &str) -> u16 {
        self.gated(&[("authorization", &format!("Bearer {token}"))])
            .await
    }

    /// Whether the store's verifier accepts `token`.
    fn accepts(&self, token: &str) -> bool {
        let verifier = self.app.store.lock().unwrap().verifier_text().unwrap();
        BearerChecker::new().check(verifier.as_deref(), token) == BearerResult::Ok
    }

    fn infos(&self) -> Vec<String> {
        self.log
            .entries()
            .iter()
            .filter(|e| e["level"] == 30)
            .map(|e| e["msg"].as_str().unwrap_or("").to_string())
            .collect()
    }
}

fn owner_cookie() -> String {
    format!("cohost_owner={}", new_owner_session(&owner_key()).unwrap())
}

const REPLACED: &str = "the control token was replaced";

// @spec DASH-SHELL-ACC-013, DASH-SRV-CTRL-004, DASH-SRV-CTRL-011, DSRV-OWN-004, DSRV-OWN-005, DSRV-OWN-006
#[tokio::test]
async fn the_current_token_as_a_bearer_replaces_the_token_and_the_one_answer_carries_a_generated_one()
 {
    let w = World::start(&["voice", "ears"]).await;
    let session = w.session().await;
    let origin = w.origin();
    let with_session = [("cookie", session.as_str()), ("origin", origin.as_str())];
    assert_eq!(w.gated(&with_session).await, 200);
    let r = w.bearer(TOKEN, br#"{"generate":true}"#).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let body = json_of(&r);
    let token = body["token"]
        .as_str()
        .expect("the generated token")
        .to_string();
    assert_eq!(token.len(), 43, "32 random bytes in base64url");
    assert_eq!(
        body,
        json!({"ok": true, "token": token, "restart": ["ears"], "helper": false}),
        "ears alone holds the replaced listener key"
    );
    // The request that follows is judged against the new verifier and the new session key (DSRV-OWN-006): the bearer that was
    // accepted a moment ago is refused, the browser session is over, and the new token passes.
    assert_eq!(w.gated_with(TOKEN).await, 401);
    assert_eq!(w.gated(&with_session).await, 401);
    assert_eq!(w.gated_with(&token).await, 200);
    assert!(w.accepts(&token) && !w.accepts(TOKEN));
    // The owner's own token, trimmed by the store: the answer carries no token.
    let own = w
        .bearer(
            &token,
            json!({"token": format!("  {OWN}\n")})
                .to_string()
                .as_bytes(),
        )
        .await;
    assert_eq!(own.status, 200, "{}", own.text());
    assert_eq!(
        json_of(&own),
        json!({"ok": true, "restart": ["ears"], "helper": false})
    );
    assert!(w.accepts(OWN) && !w.accepts(&token));
    // The line is logged at `info` for each, and no token is in any line or in a header.
    assert_eq!(w.infos().iter().filter(|m| *m == REPLACED).count(), 2);
    let log = w.log.text();
    for secret in [token.as_str(), OWN, TOKEN] {
        assert!(!log.contains(secret), "a token is in the log");
    }
    for answer in [&r, &own] {
        assert!(!answer.head.contains(&token) && !answer.head.contains(OWN));
    }
    assert!(!own.text().contains(OWN));
    w.listeners.stop().await;
}

// @spec DASH-SHELL-ACC-013, DASH-SRV-CTRL-011, DSRV-OWN-006
#[tokio::test]
async fn the_owner_session_replaces_the_token_with_none_and_stays_the_owner() {
    let w = World::start(&["voice"]).await;
    let r = w.owner(br#"{"generate":true}"#).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let body = json_of(&r);
    let token = body["token"].as_str().unwrap().to_string();
    assert_eq!(
        body,
        json!({"ok": true, "token": token, "restart": [], "helper": false}),
        "ears is not running, so nothing holds the replaced listener key"
    );
    assert_eq!(w.gated_with(TOKEN).await, 401);
    assert_eq!(w.gated_with(&token).await, 200);
    // The owner session's key is the process's, not the store's: the window that replaced the token stays unlocked.
    let (cookie, origin) = (owner_cookie(), w.origin());
    assert_eq!(
        w.gated(&[("cookie", &cookie), ("origin", &origin)]).await,
        200
    );
    w.listeners.stop().await;
}

// @spec DASH-SHELL-ACC-013, DASH-SRV-CTRL-004, DASH-SRV-CTRL-011
#[tokio::test]
async fn a_session_cookie_alone_a_wrong_bearer_and_no_credential_are_refused_401_and_change_nothing()
 {
    let w = World::start(&[]).await;
    let session = w.session().await;
    let origin = w.origin();
    let before = w.db();
    let body = br#"{"generate":true}"#;
    let wrong = format!("Bearer {OWN}");
    let owner = owner_cookie();
    for (what, headers) in [
        (
            "a session cookie alone, which passes every other gated route",
            vec![("cookie", session.as_str()), ("origin", origin.as_str())],
        ),
        ("no credential", vec![]),
        ("a wrong bearer", vec![("authorization", wrong.as_str())]),
        (
            "a wrong bearer beside the owner cookie: the header alone is judged",
            vec![
                ("authorization", wrong.as_str()),
                ("cookie", owner.as_str()),
                ("origin", origin.as_str()),
            ],
        ),
        (
            "the owner cookie with no Origin on a write",
            vec![("cookie", owner.as_str())],
        ),
    ] {
        let r = w.post(&headers, body).await;
        assert_eq!(r.status, 401, "{what}: {}", r.text());
        assert_eq!(
            r.header("www-authenticate").as_deref(),
            Some("Bearer"),
            "{what}"
        );
        assert!(!r.text().contains("token\":"), "{what}");
    }
    assert_eq!(w.db(), before, "nothing was written");
    assert_eq!(
        w.gated(&[("cookie", &session), ("origin", &origin)]).await,
        200,
        "the session is still good"
    );
    assert!(!w.infos().iter().any(|m| m == REPLACED));
    // The LAN listener serves no such route.
    let lan = w.listeners.lan_addr.port();
    let host = format!("127.0.0.1:{lan}");
    let bearer = format!("Bearer {TOKEN}");
    let r = raw(
        lan,
        "POST",
        "/access/token",
        &[("host", &host), ("authorization", &bearer)],
        body,
    )
    .await;
    assert_eq!(r.status, 404);
    assert_eq!(w.db(), before);
    w.listeners.stop().await;
}

// @spec DASH-SHELL-ACC-013, DSRV-OWN-005
#[tokio::test]
async fn a_token_that_is_too_short_or_no_string_and_any_other_body_is_a_400_that_changes_nothing() {
    let w = World::start(&[]).await;
    let before = w.db();
    let short = "s".repeat(31);
    let padded = format!("{}{}", " ".repeat(40), "s".repeat(31));
    let bodies = [
        json!({"token": short}).to_string(),
        json!({"token": padded}).to_string(),
        json!({"token": 12}).to_string(),
        json!({"token": null}).to_string(),
        json!({"generate": false}).to_string(),
        json!({"generate": true, "token": OWN}).to_string(),
        json!({"generate": true, "extra": 1}).to_string(),
        json!({}).to_string(),
        json!([{"generate": true}]).to_string(),
        "not json".to_string(),
        String::new(),
    ];
    for body in &bodies {
        for r in [
            w.bearer(TOKEN, body.as_bytes()).await,
            w.owner(body.as_bytes()).await,
        ] {
            assert_eq!(r.status, 400, "{body}: {}", r.text());
            assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
            let answer = json_of(&r);
            assert_eq!(answer["ok"], json!(false), "{body}");
            let detail = answer["detail"].as_str().unwrap();
            assert!(!detail.is_empty());
            assert!(
                !detail.contains(&short) && !detail.contains(OWN),
                "the refusal names no token"
            );
        }
    }
    // A body over 64 KiB is refused by its size.
    let big = json!({"token": "t".repeat(64 * 1024)}).to_string();
    assert_eq!(w.bearer(TOKEN, big.as_bytes()).await.status, 413);
    assert_eq!(w.db(), before, "nothing was written");
    assert_eq!(w.gated_with(TOKEN).await, 200, "the token still stands");
    assert!(!w.infos().iter().any(|m| m == REPLACED));
    w.listeners.stop().await;
}

// @spec DASH-SHELL-ACC-013, DSRV-OWN-004
#[tokio::test]
async fn a_replacement_whose_client_has_gone_is_still_made() {
    let w = World::start(&[]).await;
    // Another program holds the store file's write lock, so the replacement waits in its write.
    let other =
        rusqlite::Connection::open(cohost_store::paths::store_file(&w.dir.path().join("data")))
            .unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let bearer = format!("Bearer {TOKEN}");
    let sent = send_whole(
        w.port,
        "POST",
        "/access/token",
        &[
            ("authorization", &bearer),
            ("content-type", "application/json"),
        ],
        json!({"token": OWN}).to_string().as_bytes(),
    )
    .await;
    until_a_write_waits(&w.app.store).await;
    drop(sent);
    other.execute_batch("COMMIT").unwrap();
    let start = std::time::Instant::now();
    while !w.accepts(OWN) || !w.infos().iter().any(|m| m == REPLACED) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "the token was never replaced"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(w.gated_with(OWN).await, 200);
    w.listeners.stop().await;
}

// @spec DASH-SHELL-ACC-013, DASH-SHELL-ACC-016, DSRV-OWN-004, DSRV-OWN-006
#[tokio::test]
async fn in_recovery_mode_the_token_is_replaced_while_the_stored_settings_alone_are_invalid() {
    let site = Site::start(Cause::Invalid, Opts::default()).await;
    let origin = format!("http://127.0.0.1:{}", site.port);
    let post = async |headers: &[(&str, &str)], body: &[u8]| {
        let mut h = vec![("content-type", "application/json")];
        h.extend_from_slice(headers);
        raw(site.port, "POST", "/access/token", &h, body).await
    };
    // A browser session of this mode: refused, as in normal mode.
    let bearer = format!("Bearer {TOKEN}");
    let link = raw(
        site.port,
        "POST",
        "/unlock/link",
        &[("authorization", &bearer)],
        b"",
    )
    .await;
    let url = json_of(&link)["url"].as_str().unwrap().to_string();
    let opened = site.get(url.strip_prefix(&origin).unwrap()).await;
    assert_eq!(opened.status, 303);
    let session = opened
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let before = site.db();
    let refused = post(
        &[("cookie", &session), ("origin", &origin)],
        br#"{"generate":true}"#,
    )
    .await;
    assert_eq!(refused.status, 401, "{}", refused.text());
    assert_eq!(
        refused.header("www-authenticate").as_deref(),
        Some("Bearer")
    );
    assert_eq!(site.db(), before);
    // The current token as a bearer.
    let r = post(&[("authorization", &bearer)], br#"{"generate":true}"#).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let body = json_of(&r);
    let token = body["token"].as_str().unwrap().to_string();
    assert_eq!(
        body,
        json!({"ok": true, "token": token, "restart": [], "helper": false})
    );
    // The next request is judged against the new verifier and the new session key.
    let check = async |headers: &[(&str, &str)]| {
        raw(site.port, "PUT", "/secrets/access-check", headers, b"{}")
            .await
            .status
    };
    assert_eq!(check(&[("authorization", &bearer)]).await, 401);
    assert_eq!(
        check(&[("cookie", &session), ("origin", &origin)]).await,
        401
    );
    let new_bearer = format!("Bearer {token}");
    assert_eq!(check(&[("authorization", &new_bearer)]).await, 404);
    // The owner session, with its own token; a bad body is a 400.
    let (cookie, _) = site.owner();
    let own = post(
        &[("cookie", &cookie), ("origin", &origin)],
        json!({"token": OWN}).to_string().as_bytes(),
    )
    .await;
    assert_eq!(own.status, 200, "{}", own.text());
    assert_eq!(
        json_of(&own),
        json!({"ok": true, "restart": [], "helper": false})
    );
    let bad = post(
        &[("cookie", &cookie), ("origin", &origin)],
        br#"{"token":"short"}"#,
    )
    .await;
    assert_eq!(bad.status, 400);
    assert_eq!(json_of(&bad)["ok"], json!(false));
    assert_eq!(site.infos().iter().filter(|m| *m == REPLACED).count(), 2);
    let log = site.log.text();
    for secret in [token.as_str(), OWN, TOKEN] {
        assert!(!log.contains(secret), "a token is in the log");
    }
    assert_eq!(site.state().await["active"], json!(true), "still recovery");
    site.stop().await;
}

// @spec DASH-SHELL-ACC-016
#[tokio::test]
async fn while_the_store_cannot_be_used_the_route_answers_409_and_changes_nothing() {
    for cause in [Cause::Damaged, Cause::Newer, Cause::MissingKey] {
        let site = Site::start(cause, Opts::default()).await;
        let file = cohost_store::paths::store_file(&site.paths.data);
        let before = std::fs::read(&file).unwrap();
        let origin = format!("http://127.0.0.1:{}", site.port);
        let (cookie, _) = site.owner();
        let bearer = format!("Bearer {TOKEN}");
        for headers in [
            vec![("authorization", bearer.as_str())],
            vec![("cookie", cookie.as_str()), ("origin", origin.as_str())],
            vec![],
        ] {
            let r = raw(
                site.port,
                "POST",
                "/access/token",
                &headers,
                br#"{"generate":true}"#,
            )
            .await;
            assert_eq!(r.status, 409, "{cause:?}: {}", r.text());
            assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
            let body = json_of(&r);
            assert_eq!(body["ok"], json!(false));
            assert!(
                body["detail"]
                    .as_str()
                    .unwrap()
                    .contains("once the settings store can be used"),
                "{body}"
            );
            assert!(body.get("token").is_none());
        }
        assert_eq!(std::fs::read(&file).unwrap(), before, "{cause:?}");
        site.stop().await;
    }
}

// @spec DASH-SHELL-ACC-016
#[tokio::test]
async fn in_setup_mode_the_route_answers_409_naming_the_setup_screen_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    drop(open_store_as(dir.path(), None, true, Profile::Dashboard));
    let data = dir.path().join("data");
    let setup = Setup::new(SetupDeps {
        data_dir: data.clone(),
        key_file: dir.path().join("key/master.key"),
        ui_dir: dir.path().join("no-ui"),
        installed: false,
        advanced: false,
        bound_port: None,
        links: Arc::new(UnlockLinks::new()),
        owner: owner_key(),
        on_finish: Valid::new().hook(),
    });
    let l = start_setup_listener(
        RecoveryListenerOptions {
            router: setup.router(),
            bind: "127.0.0.1".into(),
            port: 0,
            allowed_hosts: vec![],
            timeouts: Timeouts::default(),
        },
        None,
    )
    .await
    .unwrap();
    let port = l.addr.port();
    let before = db_state(&data);
    let (cookie, origin) = (owner_cookie(), format!("http://127.0.0.1:{port}"));
    for headers in [
        vec![("cookie", cookie.as_str()), ("origin", origin.as_str())],
        vec![],
    ] {
        let r = raw(
            port,
            "POST",
            "/access/token",
            &headers,
            br#"{"generate":true}"#,
        )
        .await;
        assert_eq!(r.status, 409, "{}", r.text());
        assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
        let body = json_of(&r);
        assert_eq!(body["ok"], json!(false));
        assert!(
            body["detail"].as_str().unwrap().contains("setup screen"),
            "{body}"
        );
    }
    assert_eq!(db_state(&data), before);
    l.stop().await;
}
