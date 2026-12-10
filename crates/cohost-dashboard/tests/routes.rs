//! `GET /health`, the catch-all 404 and the route dispatch (DASH-SRV-HTTP-002, DASH-SRV-HTTP-003, DASH-SRV-HTTP-019).
mod common;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use common::*;

async fn serve() -> (Listeners, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let l = start_listeners(ListenerOptions {
        router: routes::router(test_app(dir.path())),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await
    .unwrap();
    (l, dir)
}

// @spec DASH-SRV-HTTP-002, DASH-SRV-HTTP-019
#[tokio::test]
async fn health_is_200_ok_for_any_method_no_earlier_route_handles_on_either_listener() {
    let (l, _dir) = serve().await;
    for port in [l.full_addr.port(), l.lan_addr.port()] {
        for m in ["GET", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"] {
            let r = raw(port, m, "/health", &[], b"").await;
            assert_eq!((r.status, r.text().as_str()), (200, "ok"), "{m}");
            assert_eq!(r.header("content-type"), None);
        }
        let head = raw(port, "HEAD", "/health", &[], b"").await;
        assert_eq!(head.status, 200);
        assert!(head.body.is_empty());
        for p in [
            "/health?x=1",
            "/x/../health",
            "//evil.com/health",
            "/./health",
        ] {
            let r = get(port, p).await;
            assert_eq!((r.status, r.text().as_str()), (200, "ok"), "{p}");
        }
        for p in ["/healthz", "/health/", "/Health"] {
            let r = get(port, p).await;
            assert_eq!(r.status, 404, "{p}");
        }
    }
}

// @spec DASH-SRV-HTTP-003
#[tokio::test]
async fn a_request_that_matches_no_route_is_a_404_not_found_with_no_content_type() {
    let (l, _dir) = serve().await;
    let port = l.full_addr.port();
    for (m, p) in [
        ("GET", "/nope"),
        ("POST", "/"),
        ("DELETE", "/services"),
        ("GET", "/x/../nope"),
    ] {
        let r = raw(port, m, p, &[], b"").await;
        assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{m} {p}");
        assert_eq!(r.header("content-type"), None);
    }
}

// @spec DSRV-RTE-112
#[tokio::test]
async fn a_request_that_matches_no_route_is_answered_the_same_with_the_control_token_and_without_on_both_listeners()
 {
    let (l, _dir) = serve().await;
    let token = format!("Bearer {TOKEN}");
    for port in [l.full_addr.port(), l.lan_addr.port()] {
        for method in ["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"] {
            for path in ["/nope", "/health/", "/Health", "/stack/", "/services/x"] {
                let bare = raw(port, method, path, &[], b"").await;
                let with = raw(
                    port,
                    method,
                    path,
                    &[("Authorization", token.as_str())],
                    b"",
                )
                .await;
                assert_eq!(bare.status, 404, "{port} {method} {path}");
                assert_eq!(
                    (with.status, with.text(), with.header("content-type")),
                    (bare.status, bare.text(), bare.header("content-type")),
                    "{port} {method} {path}"
                );
            }
        }
    }
}
