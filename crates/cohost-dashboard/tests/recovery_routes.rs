//! The routes of `/recovery` in normal mode: `GET /recovery`, `POST /recovery/key-confirmed` and the 409 of every other
//! `POST /recovery/<text>`. Ported from the `GET /recovery` case of `routes.test.ts` (DASH-HOST-RCV-004, DASH-HOST-RCV-010,
//! DASH-HOST-RCV-029, STORE-KEY-010, DSRV-RTE-113 to -116).
mod common;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use cohost_store::paths::store_file;
use cohost_store::store::Store;
use common::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::instrument::WithSubscriber;

struct Site {
    l: Listeners,
    dir: tempfile::TempDir,
    store: Arc<Mutex<Store>>,
    log: Arc<Capture>,
}

async fn site() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_seeded(dir.path(), Some(TOKEN), true);
    let app = Arc::new(build_app(
        store.clone(),
        dir.path().join("ui"),
        dir.path().join("docs"),
    ));
    let (dispatch, log) = logged(dir.path());
    let l = start_listeners(ListenerOptions {
        router: routes::router(app),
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
    Site { l, dir, store, log }
}

impl Site {
    fn port(&self) -> u16 {
        self.l.full_addr.port()
    }

    fn unconfirmed(&self) -> bool {
        self.store
            .lock()
            .unwrap()
            .recovery_key_unconfirmed()
            .unwrap()
    }

    /// Sets the flag as a store whose first key was made without a terminal does (STORE-KEY-002), whatever state this one is in.
    fn flag(&self) {
        let db = rusqlite::Connection::open(store_file(&self.dir.path().join("data"))).unwrap();
        db.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('recovery_key_unconfirmed', '1')",
            (),
        )
        .unwrap();
    }
}

async fn post(port: u16, path: &str, token: bool, body: &[u8]) -> Resp {
    let auth = format!("Bearer {TOKEN}");
    let headers: Vec<(&str, &str)> = if token {
        vec![("Authorization", auth.as_str())]
    } else {
        vec![]
    };
    raw(port, "POST", path, &headers, body).await
}

const CONFLICT: &str = r#"{"ok":false,"detail":"the dashboard is not in config recovery mode: the settings store can be used"}"#;

// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-029, STORE-KEY-010, DSRV-RTE-113
#[tokio::test]
async fn get_recovery_is_active_false_with_the_unconfirmed_flag_while_it_is_set_and_without_the_gate()
 {
    let s = site().await;
    s.flag();
    let r = get(s.port(), "/recovery").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.text(),
        r#"{"active":false,"recoveryKeyUnconfirmed":true}"#
    );
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    // Read afresh on every request.
    s.store.lock().unwrap().confirm_recovery_key().unwrap();
    assert_eq!(
        get(s.port(), "/recovery").await.text(),
        r#"{"active":false}"#
    );
    s.flag();
    assert_eq!(
        get(s.port(), "/recovery").await.text(),
        r#"{"active":false,"recoveryKeyUnconfirmed":true}"#
    );
    // A query string takes no part, and a bearer token changes nothing.
    let r = raw(s.port(), "GET", "/recovery?x=1", &[], b"").await;
    assert_eq!(r.status, 200);
}

// @spec DASH-HOST-RCV-029, STORE-KEY-010, DSRV-RTE-114
#[tokio::test]
async fn key_confirmed_passes_the_gate_clears_the_flag_logs_and_answers_204_with_no_store() {
    let s = site().await;
    s.flag();
    let refused = post(s.port(), "/recovery/key-confirmed", false, b"").await;
    assert_eq!(refused.status, 401, "the confirm passes the one gate");
    assert_eq!(
        refused.header("content-type").as_deref(),
        Some("application/json"),
        "the JSON refusal"
    );
    assert!(s.unconfirmed());
    assert!(
        !s.log
            .entries()
            .iter()
            .any(|e| e["msg"] == "the recovery key is marked as saved")
    );
    // A body that is sent is not read.
    let ok = post(s.port(), "/recovery/key-confirmed", true, b"{\"x\":1}").await;
    assert_eq!(ok.status, 204);
    assert_eq!(ok.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(ok.header("content-type"), None);
    assert!(ok.body.is_empty());
    assert!(!s.unconfirmed());
    let saved: Vec<_> = s
        .log
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "the recovery key is marked as saved")
        .collect();
    assert_eq!(saved.len(), 1, "{}", s.log.text());
    assert_eq!(saved[0]["level"], 30, "info");
    assert_eq!(
        get(s.port(), "/recovery").await.text(),
        r#"{"active":false}"#
    );
    // Confirming a key that is already confirmed is the same answer.
    assert_eq!(
        post(s.port(), "/recovery/key-confirmed", true, b"")
            .await
            .status,
        204
    );
}

// @spec DASH-HOST-RCV-029, DSRV-RTE-042, DSRV-RTE-114
#[tokio::test]
async fn a_confirm_whose_client_has_gone_is_carried_out() {
    let s = site().await;
    s.flag();
    // Another program holds the store file's write lock, so the confirm waits in its write.
    let other = rusqlite::Connection::open(store_file(&s.dir.path().join("data"))).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let auth = format!("Bearer {TOKEN}");
    let client = send_whole(
        s.port(),
        "POST",
        "/recovery/key-confirmed",
        &[("Authorization", &auth)],
        b"",
    )
    .await;
    until_a_write_waits(&s.store).await;
    drop(client);
    other.execute_batch("COMMIT").unwrap();
    let saved = || {
        s.log
            .entries()
            .iter()
            .any(|e| e["msg"] == "the recovery key is marked as saved")
    };
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while s.unconfirmed() || !saved() {
        assert!(std::time::Instant::now() < end, "the confirm never ran");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// @spec DASH-HOST-RCV-010, DSRV-RTE-115
#[tokio::test]
async fn every_other_post_under_recovery_is_a_409_without_the_gate_and_the_flag_is_kept() {
    let s = site().await;
    s.flag();
    for op in [
        "set",
        "reset",
        "reset-all",
        "restore",
        "import",
        "key",
        "discard-credentials",
        "raw",
        "",
        "key-confirmed/",
        "Key-Confirmed",
        "x/y",
        "%6bey-confirmed",
    ] {
        for token in [false, true] {
            let r = post(s.port(), &format!("/recovery/{op}"), token, b"{}").await;
            assert_eq!(r.status, 409, "{op:?} {token}");
            assert_eq!(r.text(), CONFLICT, "{op:?}");
            assert_eq!(
                r.header("content-type").as_deref(),
                Some("application/json")
            );
            assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
        }
    }
    assert!(s.unconfirmed(), "none of them confirmed the key");
}

// @spec DASH-HOST-RCV-004, DASH-HOST-RCV-010, DSRV-RTE-001, DSRV-RTE-115
#[tokio::test]
async fn other_methods_and_the_bare_path_fall_to_the_404() {
    let s = site().await;
    for (method, path) in [
        ("POST", "/recovery"),
        ("PUT", "/recovery"),
        ("HEAD", "/recovery"),
        ("DELETE", "/recovery"),
        ("GET", "/recovery/"),
        ("GET", "/recovery/key-confirmed"),
        ("PUT", "/recovery/key-confirmed"),
        ("GET", "/recovery/set"),
        ("DELETE", "/recovery/set"),
    ] {
        let auth = format!("Bearer {TOKEN}");
        let r = raw(s.port(), method, path, &[("Authorization", &auth)], b"").await;
        assert_eq!(r.status, 404, "{method} {path}");
        if method != "HEAD" {
            assert_eq!(r.text(), "not found", "{method} {path}");
        }
    }
}

// @spec DASH-SRV-HTTP-004, DSRV-RTE-116
#[tokio::test]
async fn a_store_that_cannot_be_read_or_changed_is_a_500_with_the_error_text() {
    let s = site().await;
    s.flag();
    let db = rusqlite::Connection::open(store_file(&s.dir.path().join("data"))).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_delete BEFORE DELETE ON meta BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .unwrap();
    let r = post(
        s.port(),
        "/recovery/key-confirmed?n=SECRET-NONCE",
        true,
        b"",
    )
    .await;
    assert_eq!(r.status, 500);
    assert!(r.text().starts_with("StoreError: "), "{}", r.text());
    assert_eq!(r.header("content-type"), None);
    assert!(s.unconfirmed());
    db.execute_batch("DROP TRIGGER no_delete; DROP TABLE meta")
        .unwrap();
    let r = get(s.port(), "/recovery?n=SECRET-NONCE").await;
    assert_eq!(r.status, 500);
    assert!(r.text().starts_with("StoreError: "), "{}", r.text());
    let failed: Vec<_> = s
        .log
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "request failed")
        .collect();
    assert_eq!(failed.len(), 2, "{}", s.log.text());
    assert_eq!(failed[0]["path"], "/recovery/key-confirmed");
    assert_eq!(failed[1]["path"], "/recovery");
    assert!(!s.log.text().contains("SECRET-NONCE"));
}

// @spec DSRV-HTTP-009, DSRV-RTE-115
#[tokio::test]
async fn the_409_for_a_recovery_post_closes_the_connection_while_the_body_is_still_to_come_and_keeps_it_when_the_body_came_with_the_head()
 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = site().await;
    let head = |length: usize| {
        format!(
            "POST /recovery/restore HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {length}\r\n\r\n",
            s.port()
        )
    };
    // The 409 is written before the body has arrived: it says `connection: close` and the connection ends.
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", s.port()))
        .await
        .unwrap();
    c.write_all(head(1024 * 1024).as_bytes()).await.unwrap();
    let r = read_response(&mut c).await;
    assert_eq!(r.status, 409);
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert_eq!(r.header("keep-alive"), None);
    let _ = c.write_all(&vec![b'z'; 64 * 1024]).await;
    let mut rest = Vec::new();
    let end = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut rest))
        .await
        .expect("the server closed the connection instead of waiting for the body");
    assert!(end.is_ok() && rest.is_empty());
    // The same answer with the body in with its head keeps the connection, twice.
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", s.port()))
        .await
        .unwrap();
    for round in 0..2 {
        c.write_all(head(2).as_bytes()).await.unwrap();
        c.write_all(b"{}").await.unwrap();
        let r = read_response(&mut c).await;
        assert_eq!(r.status, 409, "round {round}");
        assert_eq!(r.header("connection"), None, "round {round}");
        assert_eq!(r.header("keep-alive").as_deref(), Some("timeout=5"));
    }
}
