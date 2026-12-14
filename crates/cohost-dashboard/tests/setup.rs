//! Setup mode's handler and listener (DASH-HOST-SETUP-002 to -005, -009, DSRV-SETUP-001, DSRV-OWN-004, DSRV-OWN-005): the routes a
//! store with no control token is served through. Every path is under one temporary directory per test; the handler resolves no
//! default location, and every token here is plainly fake.
mod common;
mod recovery_site;
use axum::extract::Request;
use cohost_dashboard::access::{PeerSocket, UnlockLinks, new_owner_session};
use cohost_dashboard::listeners::{
    Listener, RecoveryListener, RecoveryListenerOptions, Timeouts, start_setup_listener,
};
use cohost_dashboard::recovery::Valid;
use cohost_dashboard::setup::{NO_LINK_DETAIL, NOT_IN_SETUP, SETUP_DETAIL, Setup, SetupDeps};
use cohost_store::store::{Profile, Store, StoreOptions};
use cohost_store::token::{BearerChecker, BearerResult};
use common::{Capture, Resp, TOKEN, logged_at, open_store_as, owner_key, raw};
use recovery_site::{db_state, json_of};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tracing::instrument::WithSubscriber;

/// A token the owner types: fake, and long enough.
const OWN: &str = "an-owner-typed-fake-token-0123456789abcdef";

struct Site {
    dir: tempfile::TempDir,
    data: PathBuf,
    key: PathBuf,
    port: u16,
    listener: Option<RecoveryListener>,
    log: Arc<Capture>,
    finished: Valid,
}

#[derive(Default)]
struct Opts {
    /// The store already holds a token (setup was begun and not finished).
    token: bool,
    bound_port: Option<u16>,
    /// The socket addresses the handler is told of instead of the connection's: a peer on another machine.
    remote: Option<&'static str>,
}

impl Site {
    async fn start(o: Opts) -> Site {
        let dir = tempfile::tempdir().unwrap();
        drop(open_store_as(
            dir.path(),
            o.token.then_some(TOKEN),
            true,
            Profile::Dashboard,
        ));
        let (data, key) = (dir.path().join("data"), dir.path().join("key/master.key"));
        let (dispatch, log) = logged_at(dir.path(), Some("trace"));
        let finished = Valid::new();
        let setup = Setup::new(SetupDeps {
            data_dir: data.clone(),
            key_file: key.clone(),
            ui_dir: dir.path().join("no-ui"),
            installed: false,
            advanced: false,
            bound_port: o.bound_port,
            links: Arc::new(UnlockLinks::new()),
            owner: owner_key(),
            on_finish: finished.hook(),
        });
        let mut router = setup.router();
        if let Some(remote) = o.remote {
            router = router.layer(tower::util::MapRequestLayer::new(
                move |mut req: Request| {
                    req.extensions_mut().insert(PeerSocket {
                        remote: Some(format!("{remote}:5555").parse().unwrap()),
                        local: Some("192.168.1.20:3000".parse().unwrap()),
                        lan: false,
                    });
                    req
                },
            ));
        }
        let l = start_setup_listener(
            RecoveryListenerOptions {
                router,
                bind: "127.0.0.1".into(),
                port: 0,
                allowed_hosts: vec![],
                timeouts: Timeouts::default(),
            },
            None,
        )
        .with_subscriber(dispatch)
        .await
        .unwrap();
        Site {
            port: l.addr.port(),
            listener: Some(l),
            dir,
            data,
            key,
            log,
            finished,
        }
    }

    async fn stop(mut self) {
        if let Some(l) = self.listener.take() {
            l.stop().await;
        }
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// A request the owner's page sends: the owner cookie under the handler's key, and the page's own origin.
    async fn owner(&self, method: &str, path: &str, body: &[u8]) -> Resp {
        let cookie = format!("cohost_owner={}", new_owner_session(&owner_key()).unwrap());
        let origin = self.origin();
        raw(
            self.port,
            method,
            path,
            &[
                ("cookie", &cookie),
                ("origin", &origin),
                ("content-type", "application/json"),
            ],
            body,
        )
        .await
    }

    async fn get(&self, path: &str) -> Resp {
        raw(self.port, "GET", path, &[], b"").await
    }

    fn db(&self) -> String {
        db_state(&self.data)
    }

    fn open(&self) -> Store {
        let mut o = StoreOptions::new(&self.data);
        o.key_file = Some(self.key.clone());
        o.seed = false;
        o.warn = Some(Box::new(|_| {}));
        Store::open(&o).unwrap()
    }

    /// Whether the store's verifier accepts `token`.
    fn accepts(&self, token: &str) -> bool {
        let verifier = self.open().verifier_text().unwrap();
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

fn refusal(r: &Resp) -> (u16, Value, Option<String>, Option<String>) {
    (
        r.status,
        json_of(r),
        r.header("cache-control"),
        r.header("www-authenticate"),
    )
}

const OWNER_ONLY: &str = "this is done in the cohost app's window, on the machine cohost runs on";

// @spec DASH-HOST-SETUP-002, DASH-HOST-SETUP-009, DSRV-SETUP-001, DASH-SET-STORE-013
#[tokio::test]
async fn setup_mode_serves_its_own_routes_and_answers_every_other_route_503_with_the_host_and_origin_checks_of_the_full_surface()
 {
    let site = Site::start(Opts::default()).await;
    let before = site.db();
    let health = site.get("/health").await;
    assert_eq!((health.status, health.text().as_str()), (200, "ok"));
    assert_eq!(
        json_of(&site.get("/services/control").await),
        json!({"runtime": "compose", "advanced": false, "unlocked": false, "owner": false})
    );
    let recovery = site.get("/recovery").await;
    assert_eq!(recovery.status, 200);
    assert_eq!(
        json_of(&recovery),
        json!({"active": false, "recoveryKeyUnconfirmed": true}),
        "the flag of a key made at the first open"
    );
    assert_eq!(
        recovery.header("cache-control").as_deref(),
        Some("no-store")
    );
    // No route makes a link: the owner is refused as anyone is.
    let origin = site.origin();
    for r in [
        raw(
            site.port,
            "POST",
            "/unlock/link",
            &[("origin", &origin)],
            b"",
        )
        .await,
        site.owner("POST", "/unlock/link", b"").await,
    ] {
        assert_eq!(
            refusal(&r),
            (
                409,
                json!({"ok": false, "detail": NO_LINK_DETAIL}),
                Some("no-store".into()),
                None
            )
        );
    }
    let forget = raw(
        site.port,
        "POST",
        "/unlock/forget",
        &[("origin", &origin)],
        b"",
    )
    .await;
    assert_eq!(forget.status, 204);
    assert_eq!(forget.all("set-cookie").len(), 2);
    // A link nobody made is the bad-link page, and no session is made in this mode.
    let unlock = site.get("/unlock?n=nothing").await;
    assert_eq!(unlock.status, 400);
    assert!(unlock.all("set-cookie").is_empty());
    // Everything else is the 503, for the owner as for anyone, with or without a bearer.
    let bearer = format!("Bearer {TOKEN}");
    for (method, path) in [
        ("GET", "/services"),
        ("GET", "/config"),
        ("GET", "/stack"),
        ("GET", "/store"),
        ("GET", "/personality"),
        ("POST", "/stack/launch"),
        ("POST", "/stack/stop"),
        ("POST", "/services/voice/restart"),
        ("POST", "/recovery/set"),
        ("POST", "/recovery/key"),
        ("POST", "/store/backups"),
        ("POST", "/store/restore"),
        ("POST", "/store/export"),
        ("POST", "/store/import"),
        ("POST", "/store/reset-credentials"),
        ("POST", "/store/rotate-key"),
        ("GET", "/store/listener-key"),
        ("PUT", "/secrets/access-check"),
        ("PUT", "/config"),
        ("POST", "/setup"),
        ("GET", "/setup/token"),
        ("GET", "/ws"),
        ("GET", "/nope"),
    ] {
        for r in [
            raw(
                site.port,
                method,
                path,
                &[("origin", &origin), ("authorization", &bearer)],
                b"{}",
            )
            .await,
            site.owner(method, path, b"{}").await,
        ] {
            assert_eq!(
                refusal(&r),
                (
                    503,
                    json!({"ok": false, "detail": SETUP_DETAIL}),
                    Some("no-store".into()),
                    None
                ),
                "{method} {path}"
            );
        }
    }
    assert!(SETUP_DETAIL.contains("not set up yet") && SETUP_DETAIL.contains("app's window"));
    // The Host and Origin checks of the full surface come first.
    let foreign = raw(site.port, "GET", "/setup", &[("host", "evil.example")], b"").await;
    assert_eq!(foreign.status, 403);
    let cross = raw(
        site.port,
        "POST",
        "/setup/finish",
        &[("origin", "http://evil.example")],
        b"",
    )
    .await;
    assert_eq!(cross.status, 403);
    assert_eq!(site.db(), before, "nothing was written");
    site.stop().await;
}

// @spec DASH-HOST-SETUP-003, DASH-SHELL-OWN-006
#[tokio::test]
async fn get_setup_says_only_that_setup_is_active_whether_the_asker_is_the_owner_and_whether_a_token_is_set()
 {
    let site = Site::start(Opts::default()).await;
    let anyone = site.get("/setup").await;
    assert_eq!(anyone.status, 200);
    assert_eq!(anyone.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        json_of(&anyone),
        json!({"active": true, "owner": false, "tokenSet": false})
    );
    assert_eq!(
        json_of(&site.owner("GET", "/setup", b"").await),
        json!({"active": true, "owner": true, "tokenSet": false})
    );
    // A forged cookie, or the owner's with a bearer beside it, is not the owner's.
    let origin = site.origin();
    let forged = raw(
        site.port,
        "GET",
        "/setup",
        &[("cookie", "cohost_owner=forged.value"), ("origin", &origin)],
        b"",
    )
    .await;
    assert_eq!(json_of(&forged)["owner"], json!(false));
    assert_eq!(
        json_of(&site.owner("GET", "/services/control", b"").await)["owner"],
        json!(true)
    );
    let set = site
        .owner("POST", "/setup/token", br#"{"generate":true}"#)
        .await;
    assert_eq!(set.status, 200, "{}", set.text());
    let token = json_of(&set)["token"].as_str().unwrap().to_string();
    let after = site.get("/setup").await;
    assert_eq!(
        json_of(&after),
        json!({"active": true, "owner": false, "tokenSet": true})
    );
    assert!(
        !after.text().contains(&token),
        "the answer carries no token"
    );
    site.stop().await;
}

// @spec DASH-HOST-SETUP-004, DSRV-OWN-004, DSRV-OWN-005, STORE-TOK-001
#[tokio::test]
async fn the_owner_sets_a_generated_token_that_one_answer_carries_or_their_own_and_each_request_replaces_the_token()
 {
    let site = Site::start(Opts::default()).await;
    let first = site
        .owner("POST", "/setup/token", br#"{"generate":true}"#)
        .await;
    assert_eq!(first.status, 200, "{}", first.text());
    assert_eq!(first.header("cache-control").as_deref(), Some("no-store"));
    let body = json_of(&first);
    assert_eq!(body["ok"], json!(true));
    let token = body["token"]
        .as_str()
        .expect("the generated token")
        .to_string();
    assert_eq!(token.len(), 43, "32 random bytes in base64url");
    assert!(site.accepts(&token));
    // Again: another token, and the first is refused from then on.
    let second = site
        .owner("POST", "/setup/token", br#"{"generate":true}"#)
        .await;
    let again = json_of(&second)["token"].as_str().unwrap().to_string();
    assert_ne!(again, token);
    assert!(site.accepts(&again) && !site.accepts(&token));
    // The owner's own, trimmed by the store: the answer carries no token.
    let own = site
        .owner(
            "POST",
            "/setup/token",
            json!({"token": format!("  {OWN}\n")})
                .to_string()
                .as_bytes(),
        )
        .await;
    assert_eq!(own.status, 200, "{}", own.text());
    assert_eq!(json_of(&own), json!({"ok": true}));
    assert!(site.accepts(OWN) && !site.accepts(&again));
    // The line is logged at `info` for each, and no token is in any line.
    assert_eq!(
        site.infos()
            .iter()
            .filter(|m| *m == "setup: the control token was set")
            .count(),
        3
    );
    let log = site.log.text();
    for secret in [token.as_str(), again.as_str(), OWN] {
        assert!(!log.contains(secret), "a token is in the log");
    }
    for r in [&first, &second, &own] {
        assert!(!r.head.contains(&token) && !r.head.contains(OWN));
    }
    assert!(!own.text().contains(OWN));
    site.stop().await;
}

// @spec DASH-HOST-SETUP-004
#[tokio::test]
async fn a_token_that_is_too_short_or_no_string_and_any_other_body_is_a_400_that_changes_nothing() {
    let site = Site::start(Opts::default()).await;
    let before = site.db();
    let short = "s".repeat(31);
    let padded = format!("{}{}", " ".repeat(40), "s".repeat(31));
    for body in [
        json!({"token": short}).to_string(),
        json!({"token": padded}).to_string(),
        json!({"token": 12345678}).to_string(),
        json!({"token": null}).to_string(),
        json!({"token": ["x"]}).to_string(),
        json!({"generate": false}).to_string(),
        json!({"generate": "true"}).to_string(),
        json!({"generate": true, "token": OWN}).to_string(),
        json!({"generate": true, "extra": 1}).to_string(),
        json!({}).to_string(),
        json!([{"generate": true}]).to_string(),
        "true".to_string(),
        "not json".to_string(),
        String::new(),
    ] {
        let r = site.owner("POST", "/setup/token", body.as_bytes()).await;
        assert_eq!(r.status, 400, "{body}: {}", r.text());
        let answer = json_of(&r);
        assert_eq!(answer["ok"], json!(false), "{body}");
        assert!(answer["detail"].is_string(), "{body}");
        assert!(!r.text().contains(&short), "the refusal names no token");
        assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    }
    // Over the cap of 64 KiB: the 413 of every route, and nothing read into the store.
    let big = json!({"token": "t".repeat(70_000)}).to_string();
    let r = site.owner("POST", "/setup/token", big.as_bytes()).await;
    assert_eq!(r.status, 413);
    assert_eq!(site.db(), before, "nothing was changed");
    assert!(!site.infos().iter().any(|m| m.contains("token was set")));
    site.stop().await;
}

// @spec DASH-SHELL-OWN-005, DASH-HOST-SETUP-009, DASH-SHELL-OWN-004
#[tokio::test]
async fn the_owner_only_routes_answer_every_request_but_the_owners_403_and_perform_nothing() {
    // A token is already set, so a bearer that the verifier would accept exists: it is refused all the same.
    let site = Site::start(Opts {
        token: true,
        ..Opts::default()
    })
    .await;
    let before = site.db();
    let origin = site.origin();
    let owner = format!("cohost_owner={}", new_owner_session(&owner_key()).unwrap());
    let other_run = format!(
        "cohost_owner={}",
        new_owner_session(&cohost_dashboard::access::OwnerKey::from_bytes([7; 32])).unwrap()
    );
    let bearer = format!("Bearer {TOKEN}");
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("nothing", vec![("origin", &origin)]),
        (
            "the token",
            vec![("origin", &origin), ("authorization", &bearer)],
        ),
        (
            "a forged cookie",
            vec![("origin", &origin), ("cookie", "cohost_owner=forged.value")],
        ),
        (
            "another run's owner session",
            vec![("origin", &origin), ("cookie", &other_run)],
        ),
        (
            "the owner cookie with a bearer beside it",
            vec![
                ("origin", &origin),
                ("cookie", &owner),
                ("authorization", &bearer),
            ],
        ),
    ];
    for (method, path) in [
        ("POST", "/setup/token"),
        ("POST", "/setup/finish"),
        ("GET", "/store/recovery-key"),
    ] {
        for (what, headers) in &cases {
            let r = raw(site.port, method, path, headers, br#"{"generate":true}"#).await;
            assert_eq!(
                refusal(&r),
                (
                    403,
                    json!({"ok": false, "detail": OWNER_ONLY}),
                    Some("no-store".into()),
                    None
                ),
                "{method} {path} with {what}"
            );
        }
        // The owner cookie on a request that changes state with no `Origin` does not count either.
        if method == "POST" {
            let r = raw(site.port, method, path, &[("cookie", &owner)], b"{}").await;
            assert_eq!(r.status, 403, "{path} with no origin");
        }
    }
    // The gate of the confirmation passes nobody else: a bearer is not checked in this mode, and there is no session.
    for (what, headers) in &cases {
        let r = raw(site.port, "POST", "/recovery/key-confirmed", headers, b"").await;
        assert_eq!(r.status, 401, "key-confirmed with {what}");
        assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
    }
    assert_eq!(site.db(), before, "nothing was changed");
    assert_eq!(site.finished.count(), 0, "setup was not finished");
    assert!(site.accepts(TOKEN), "the token was not replaced");
    site.stop().await;

    // The owner's own cookie from a peer that is not local is nothing: the socket's addresses decide, whatever the headers say.
    let site = Site::start(Opts {
        remote: Some("192.168.1.77"),
        ..Opts::default()
    })
    .await;
    let before = site.db();
    for (method, path) in [
        ("POST", "/setup/token"),
        ("POST", "/setup/finish"),
        ("GET", "/store/recovery-key"),
    ] {
        let r = site.owner(method, path, br#"{"generate":true}"#).await;
        assert_eq!(r.status, 403, "{method} {path} from another machine");
    }
    assert_eq!(
        json_of(&site.owner("GET", "/setup", b"").await),
        json!({"active": true, "owner": false, "tokenSet": false})
    );
    assert_eq!(site.db(), before);
    site.stop().await;
}

// @spec DASH-HOST-SETUP-005, DSRV-SETUP-001
#[tokio::test]
async fn finish_is_refused_while_no_token_is_set_and_otherwise_answered_before_the_leave_hook_is_called_once()
 {
    let site = Site::start(Opts::default()).await;
    let early = site.owner("POST", "/setup/finish", b"").await;
    assert_eq!(early.status, 409, "{}", early.text());
    assert_eq!(json_of(&early)["ok"], json!(false));
    assert_eq!(site.finished.count(), 0);
    let set = site
        .owner("POST", "/setup/token", br#"{"generate":true}"#)
        .await;
    let token = json_of(&set)["token"].as_str().unwrap().to_string();
    let done = site.owner("POST", "/setup/finish", b"").await;
    assert_eq!(done.status, 200, "{}", done.text());
    assert_eq!(json_of(&done), json!({"ok": true}));
    assert_eq!(done.header("cache-control").as_deref(), Some("no-store"));
    tokio::time::timeout(Duration::from_secs(10), site.finished.wait())
        .await
        .expect("the leave hook is called once the answer is sent");
    assert!(site.infos().contains(&"setup is finished".to_string()));
    // A second finish is answered and calls nothing; the token is not replaced once setup is finished.
    let again = site.owner("POST", "/setup/finish", b"").await;
    assert_eq!(again.status, 200);
    let late = site
        .owner("POST", "/setup/token", br#"{"generate":true}"#)
        .await;
    assert_eq!(late.status, 409, "{}", late.text());
    assert!(site.accepts(&token));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(site.finished.count(), 1, "the hook is called once");
    site.stop().await;
}

// @spec DASH-HOST-SETUP-005
#[tokio::test]
async fn finish_says_moved_and_the_port_when_the_stored_port_is_not_the_one_the_setup_listener_is_bound_to()
 {
    let site = Site::start(Opts {
        token: true,
        bound_port: Some(1),
        ..Opts::default()
    })
    .await;
    let stored = site.open().sections().unwrap()["dashboard"]["port"].clone();
    let done = site.owner("POST", "/setup/finish", b"").await;
    assert_eq!(
        json_of(&done),
        json!({"ok": true, "moved": true, "port": stored})
    );
    site.stop().await;
}

// @spec DASH-HOST-SETUP-005, DSRV-SETUP-001
#[tokio::test]
async fn the_leave_hook_waits_for_the_answer_of_finish_to_be_sent_or_its_client_to_go() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    drop(open_store_as(
        dir.path(),
        Some(TOKEN),
        true,
        Profile::Dashboard,
    ));
    let finished = Valid::new();
    let setup = Setup::new(SetupDeps {
        data_dir: dir.path().join("data"),
        key_file: dir.path().join("key/master.key"),
        ui_dir: dir.path().join("no-ui"),
        installed: false,
        advanced: false,
        bound_port: None,
        links: Arc::new(UnlockLinks::new()),
        owner: owner_key(),
        on_finish: finished.hook(),
    });
    // The router is driven directly, so the answer is held by the test: the response exists, its body is not yet sent.
    let mut req = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/finish")
        .header("host", "127.0.0.1")
        .header("origin", "http://127.0.0.1")
        .header(
            "cookie",
            format!("cohost_owner={}", new_owner_session(&owner_key()).unwrap()),
        )
        .body(axum::body::Body::empty())
        .unwrap();
    req.extensions_mut().insert(PeerSocket {
        remote: Some("127.0.0.1:5555".parse().unwrap()),
        local: Some("127.0.0.1:3000".parse().unwrap()),
        lan: false,
    });
    let res = setup.router().oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), finished.wait())
            .await
            .is_err(),
        "the answer is not sent yet"
    );
    drop(res); // the client has gone: a dropped page does not strand the server in setup mode
    tokio::time::timeout(Duration::from_secs(10), finished.wait())
        .await
        .unwrap();
    assert_eq!(finished.count(), 1);
}

// @spec DASH-HOST-SETUP-002, DASH-HOST-RCV-029, DASH-SET-STORE-008, DSRV-OWN-005, STORE-KEY-010
#[tokio::test]
async fn the_owner_reads_the_recovery_key_and_confirms_it_and_no_log_line_carries_it() {
    let site = Site::start(Opts::default()).await;
    let shown = site.owner("GET", "/store/recovery-key", b"").await;
    assert_eq!(shown.status, 200, "{}", shown.text());
    assert_eq!(shown.header("cache-control").as_deref(), Some("no-store"));
    let key = json_of(&shown)["recoveryKey"].as_str().unwrap().to_string();
    assert_eq!(json_of(&shown), json!({"ok": true, "recoveryKey": key}));
    assert_eq!(
        key.trim(),
        std::fs::read_to_string(&site.key).unwrap().trim(),
        "the key file's text"
    );
    // It can be read again while setup lasts: the owner may need to copy it twice.
    let again = site.owner("GET", "/store/recovery-key", b"").await;
    assert_eq!(json_of(&again)["recoveryKey"], json!(key));
    assert!(site.open().recovery_key_unconfirmed().unwrap());
    let confirmed = site.owner("POST", "/recovery/key-confirmed", b"").await;
    assert_eq!(confirmed.status, 204, "{}", confirmed.text());
    assert_eq!(
        confirmed.header("cache-control").as_deref(),
        Some("no-store")
    );
    assert!(!site.open().recovery_key_unconfirmed().unwrap());
    assert_eq!(
        json_of(&site.get("/recovery").await),
        json!({"active": false})
    );
    assert!(
        !site.log.text().contains(key.trim()),
        "the key is in the log"
    );
    // A key file that cannot be read is a 409 that carries nothing.
    std::fs::remove_file(&site.key).unwrap();
    let gone = site.owner("GET", "/store/recovery-key", b"").await;
    assert_eq!(gone.status, 409, "{}", gone.text());
    assert_eq!(json_of(&gone)["ok"], json!(false));
    assert!(
        !site.dir.path().join("key/master.key").exists(),
        "no key was made"
    );
    site.stop().await;
}

// @spec DASH-HOST-SETUP-003, DASH-HOST-SETUP-004, DASH-SHELL-OWN-005
#[tokio::test]
async fn outside_setup_mode_get_setup_answers_inactive_and_the_setup_writes_403_or_for_the_owner_409()
 {
    // Normal mode.
    let dir = tempfile::tempdir().unwrap();
    let app = common::test_app(dir.path());
    let l = cohost_dashboard::listeners::start_listeners(
        cohost_dashboard::listeners::ListenerOptions {
            router: cohost_dashboard::routes::router(app),
            bind: "127.0.0.1".into(),
            port: 0,
            lan_port: 0,
            lan_host: Some("127.0.0.1".into()),
            allowed_hosts: vec![],
            timeouts: Timeouts::default(),
        },
    )
    .await
    .unwrap();
    let port = l.full_addr.port();
    outside(port).await;
    // The LAN listener's allow-list holds none of them.
    assert_eq!(common::get(l.lan_addr.port(), "/setup").await.status, 404);

    // Config recovery mode.
    let site = recovery_site::Site::start(
        recovery_site::Cause::Invalid,
        recovery_site::Opts::default(),
    )
    .await;
    outside(site.port).await;
    site.stop().await;
}

async fn outside(port: u16) {
    let origin = format!("http://127.0.0.1:{port}");
    let state = raw(port, "GET", "/setup", &[], b"").await;
    assert_eq!(state.status, 200);
    assert_eq!(state.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(json_of(&state), json!({"active": false}));
    let owner = format!("cohost_owner={}", new_owner_session(&owner_key()).unwrap());
    let bearer = format!("Bearer {TOKEN}");
    for path in ["/setup/token", "/setup/finish"] {
        let refused = raw(
            port,
            "POST",
            path,
            &[("origin", &origin), ("authorization", &bearer)],
            br#"{"generate":true}"#,
        )
        .await;
        assert_eq!(
            refusal(&refused),
            (
                403,
                json!({"ok": false, "detail": OWNER_ONLY}),
                Some("no-store".into()),
                None
            ),
            "{path}"
        );
        let owned = raw(
            port,
            "POST",
            path,
            &[("origin", &origin), ("cookie", &owner)],
            br#"{"generate":true}"#,
        )
        .await;
        assert_eq!(
            refusal(&owned),
            (
                409,
                json!({"ok": false, "detail": NOT_IN_SETUP}),
                Some("no-store".into()),
                None
            ),
            "{path}"
        );
    }
}

// @spec DSRV-START-025
#[test]
fn the_setup_listener_is_named_setup_in_the_line_of_a_port_that_cannot_be_bound() {
    assert_eq!(Listener::Setup.to_string(), "setup");
}
