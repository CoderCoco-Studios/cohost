//! The probe and the second launch's raise request (DESK-PROC-003, -006, -009, -017, -019), against listeners that answer a canned reply
//! or never answer. A real server is the end-to-end tests' (`one_instance.rs`).
mod common;
use cohost_config::schema::parse_section;
use cohost_dashboard::embed::{LocationRefused, StoredPortError};
use cohost_dashboard::locations::Given;
use cohost_dashboard::recovery::recovery_address;
use cohost_desktop::instance::{
    FoundApp, ask_to_raise, port_or_default, probe, probe_port, schema_default_port,
};
use cohost_desktop::lifecycle::{Probe, StartPlan, plan_start};
use cohost_desktop::nonce::{nonce_path, publish};
use cohost_desktop::window::shown_address;
use common::{Reply, fake, free_port, http, site};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_millis(150);
const IDENTITY: &str = r#"{"app":"cohost-desktop"}"#;

fn identity() -> Reply {
    Reply::Bytes(http(
        "200 OK",
        &[("Content-Type", "application/json")],
        IDENTITY,
    ))
}

/// The app the probe found at `port` of a double that answers as the app.
async fn found_at(port: u16) -> FoundApp {
    probe("127.0.0.1", port, LIMIT)
        .await
        .into_app()
        .expect("the double answers the identity request as the app")
}

/// A data directory holding a nonce file; the text of the nonce.
fn with_nonce() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    publish(Ok(dir.path().to_path_buf()), &|_| {});
    let text = std::fs::read_to_string(nonce_path(dir.path())).unwrap();
    (dir, text)
}

/// A second launch at `port`: it asks only an address the probe found to be the app, so the double that stands for the app answers the
/// identity first and the request under test goes to the same listener.
async fn raise(data: Result<PathBuf, LocationRefused>, port: u16) -> (i32, String, Duration) {
    let mut err = Vec::new();
    let started = Instant::now();
    let found = found_at(port).await;
    let status = ask_to_raise(&found, data, LIMIT, &mut err).await;
    (status, String::from_utf8(err).unwrap(), started.elapsed())
}

// @spec DESK-PROC-009
#[test]
fn the_probe_address_follows_host_with_the_wildcards_mapped() {
    assert_eq!(shown_address(None), "127.0.0.1");
    assert_eq!(shown_address(Some("0.0.0.0")), "127.0.0.1");
    assert_eq!(shown_address(Some("::")), "[::1]");
    assert_eq!(shown_address(Some("::1")), "[::1]");
    assert_eq!(shown_address(Some("192.168.1.5")), "192.168.1.5");
    assert_eq!(shown_address(Some("streampc.local")), "streampc.local");
}

// @spec DESK-PROC-009
#[test]
fn the_port_is_the_stored_one_and_the_default_is_the_schemas_which_the_server_shares() {
    // The schema's own default, parsed from an empty `dashboard` section, is the port the server's recovery mode binds when nothing is
    // stored, so a second launch that cannot read the store probes where the server listens.
    let schema = parse_section("dashboard", Some(&serde_json::json!({})))
        .unwrap()
        .value
        .unwrap();
    let default = u16::try_from(schema["port"].as_u64().unwrap()).unwrap();
    assert_eq!(schema_default_port(), default);
    assert_eq!(recovery_address(None).port, schema_default_port());
    assert_eq!(port_or_default(Ok(4242)), 4242);
    assert_eq!(
        port_or_default(Err(StoredPortError::Unreadable("x".into()))),
        default
    );
    assert_eq!(
        port_or_default(Err(StoredPortError::Location("x".into()))),
        default
    );
}

// @spec DESK-PROC-009, DESK-PROC-019
#[test]
fn the_port_is_read_from_the_store_at_the_named_location_and_never_from_a_default_one() {
    let s = site(false);
    assert_eq!(probe_port(&s.given()), s.port);
    // An empty named directory holds no store: the default, and the read creates nothing.
    let empty = tempfile::tempdir().unwrap();
    let given = Given {
        data_dir: Some(empty.path().join("data")),
        ..Given::default()
    };
    assert_eq!(probe_port(&given), schema_default_port());
    assert!(!empty.path().join("data").exists());
    // A test run with no data directory named resolves none: the default, with no read of the checkout's store.
    assert_eq!(probe_port(&Given::default()), schema_default_port());
}

// @spec DESK-PROC-006
#[tokio::test]
async fn the_probe_counts_only_status_200_with_the_identity_body_as_the_app() {
    let mut app = fake(identity()).await;
    assert_eq!(
        probe("127.0.0.1", app.port, LIMIT).await.classification(),
        Probe::App
    );
    let head = app.requests.recv().await.unwrap();
    assert!(head.starts_with("GET /app/identity HTTP/1.1\r\n"), "{head}");
    assert!(
        head.contains(&format!("host: 127.0.0.1:{}", app.port)),
        "{head}"
    );

    for (what, reply) in [
        ("other body", http("200 OK", &[], r#"{"app":"other"}"#)),
        ("not json", http("200 OK", &[], "hello")),
        ("404", http("404 Not Found", &[], "not found")),
        ("403", http("403 Forbidden", &[], IDENTITY)),
        ("no content", http("204 No Content", &[], "")),
    ] {
        let f = fake(Reply::Bytes(reply)).await;
        assert_eq!(
            probe("127.0.0.1", f.port, LIMIT).await.classification(),
            Probe::NotApp,
            "{what}"
        );
    }
}

// @spec DESK-PROC-006, DESK-PROC-003
#[tokio::test]
async fn the_probe_finds_no_app_in_a_refused_connection_a_garbled_answer_or_a_listener_that_never_answers()
 {
    // Nothing listens: the port was free a moment ago.
    assert_eq!(
        probe("127.0.0.1", free_port(), LIMIT)
            .await
            .classification(),
        Probe::NotApp
    );
    let garbled = fake(Reply::Bytes(b"not http at all\r\n\r\n".to_vec())).await;
    assert_eq!(
        probe("127.0.0.1", garbled.port, LIMIT)
            .await
            .classification(),
        Probe::NotApp
    );
    let silent = fake(Reply::Silent).await;
    let started = Instant::now();
    assert_eq!(
        probe("127.0.0.1", silent.port, LIMIT)
            .await
            .classification(),
        Probe::NotApp
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "bounded by the limit"
    );
}

// @spec DESK-PROC-006
#[tokio::test]
async fn the_probe_does_not_follow_a_redirect() {
    let mut target = fake(identity()).await;
    let redirect = fake(Reply::Bytes(http(
        "302 Found",
        &[(
            "Location",
            &format!("http://127.0.0.1:{}/app/identity", target.port),
        )],
        "",
    )))
    .await;
    assert_eq!(
        probe("127.0.0.1", redirect.port, LIMIT)
            .await
            .classification(),
        Probe::NotApp
    );
    assert!(
        target.requests.try_recv().is_err(),
        "the redirect target was never asked"
    );
}

// @spec DESK-PROC-003
#[tokio::test]
async fn a_probe_that_found_the_app_plans_a_raise_and_one_that_did_not_plans_to_serve() {
    let app = fake(identity()).await;
    let found = probe("127.0.0.1", app.port, LIMIT).await.classification();
    assert_eq!(plan_start(found, Ok(())), StartPlan::Raise);
    let none = probe("127.0.0.1", free_port(), LIMIT)
        .await
        .classification();
    assert_eq!(plan_start(none, Ok(())), StartPlan::Serve);
}

/// The first POST the double received (the identity GET comes first).
async fn post_head(f: &mut common::Fake) -> String {
    loop {
        let head = f.requests.recv().await.unwrap();
        if head.starts_with("POST ") {
            return head;
        }
    }
}

/// Every POST received so far.
fn posts(f: &mut common::Fake) -> Vec<String> {
    let mut found = Vec::new();
    while let Ok(h) = f.requests.try_recv() {
        if h.starts_with("POST ") {
            found.push(h);
        }
    }
    found
}

// @spec DESK-PROC-017, DESK-PROC-003
#[tokio::test]
async fn a_raise_sends_the_files_content_as_the_header_and_no_origin_and_exits_0_on_204() {
    let (dir, text) = with_nonce();
    let mut app = fake(Reply::AppThen(http("204 No Content", &[], ""))).await;
    let (status, err, _) = raise(Ok(dir.path().to_path_buf()), app.port).await;
    assert_eq!((status, err.as_str()), (0, ""));
    let head = post_head(&mut app).await;
    assert!(head.starts_with("POST /app/raise HTTP/1.1\r\n"), "{head}");
    assert!(
        head.contains(&format!("x-cohost-raise: {text}\r\n")),
        "{head}"
    );
    assert!(!head.to_lowercase().contains("\r\norigin:"), "{head}");
    assert_eq!(cohost_desktop::lifecycle::RAISE_STATUS, 0);
}

// @spec DESK-PROC-017
#[tokio::test]
async fn a_nonce_file_that_is_missing_empty_unreadable_or_not_named_exits_1_naming_the_cause_and_starts_no_request()
 {
    let mut app = fake(Reply::AppThen(http("204 No Content", &[], ""))).await;
    let empty = tempfile::tempdir().unwrap();
    let blank = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(blank.path().join("app")).unwrap();
    std::fs::write(nonce_path(blank.path()), "").unwrap();
    let unreadable = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(nonce_path(unreadable.path())).unwrap();
    let long = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(long.path().join("app")).unwrap();
    std::fs::write(nonce_path(long.path()), "x".repeat(65)).unwrap();
    let cases: Vec<(&str, Result<PathBuf, LocationRefused>, &str)> = vec![
        (
            "longer than 64 bytes",
            Ok(long.path().to_path_buf()),
            "longer",
        ),
        ("missing", Ok(empty.path().to_path_buf()), "raise-nonce"),
        ("empty", Ok(blank.path().to_path_buf()), "empty"),
        (
            "unreadable",
            Ok(unreadable.path().to_path_buf()),
            "raise-nonce",
        ),
        (
            "no data directory",
            Err(LocationRefused("none named".into())),
            "none named",
        ),
    ];
    for (what, data, says) in cases {
        let (status, err, _) = raise(data, app.port).await;
        assert_eq!(status, 1, "{what}");
        assert!(err.contains(says), "{what}: {err}");
        assert!(
            err.ends_with('\n') && err.lines().count() == 1,
            "{what}: {err}"
        );
    }
    assert!(posts(&mut app).is_empty(), "no raise request was sent");
}

// @spec DESK-PROC-017
#[tokio::test]
async fn a_refusal_a_missing_answer_or_no_listener_exits_1_and_the_error_does_not_contain_the_nonce()
 {
    let (dir, text) = with_nonce();
    let f403 = fake(Reply::AppThen(http("403 Forbidden", &[], "no"))).await;
    let f404 = fake(Reply::AppThen(http("404 Not Found", &[], "not found"))).await;
    let f200 = fake(Reply::AppThen(http("200 OK", &[], "x"))).await;
    let garbled = fake(Reply::AppThen(b"junk\r\n\r\n".to_vec())).await;
    let silent = fake(Reply::AppThenSilent).await;
    let cases: Vec<(&str, u16, &str)> = vec![
        ("403", f403.port, "403"),
        ("404", f404.port, "404"),
        ("200", f200.port, "200"),
        ("garbled", garbled.port, ""),
        ("silent", silent.port, "did not answer"),
    ];
    for (what, port, says) in cases {
        let (status, err, took) = raise(Ok(dir.path().to_path_buf()), port).await;
        assert_eq!(status, 1, "{what}");
        assert!(err.contains(says), "{what}: {err}");
        assert!(!err.contains(&text), "{what}: {err}");
        assert!(took < Duration::from_secs(5), "{what}");
    }
    // The app was found and then went away: nothing listens when the request is made.
    let gone = fake(Reply::AppThen(http("204 No Content", &[], ""))).await;
    let found = found_at(gone.port).await;
    drop(gone);
    let mut err = Vec::new();
    let status = ask_to_raise(&found, Ok(dir.path().to_path_buf()), LIMIT, &mut err).await;
    let err = String::from_utf8(err).unwrap();
    assert_eq!(status, 1);
    assert!(!err.contains(&text), "{err}");
}

// @spec DESK-PROC-017
#[tokio::test]
async fn the_raise_does_not_follow_a_redirect_and_sends_the_nonce_to_the_probed_address_only() {
    let (dir, _) = with_nonce();
    let mut target = fake(Reply::AppThen(http("204 No Content", &[], ""))).await;
    let redirect = fake(Reply::AppThen(http(
        "307 Temporary Redirect",
        &[(
            "Location",
            &format!("http://127.0.0.1:{}/app/raise", target.port),
        )],
        "",
    )))
    .await;
    let (status, _, _) = raise(Ok(dir.path().to_path_buf()), redirect.port).await;
    assert_eq!(status, 1);
    assert!(posts(&mut target).is_empty());
}
