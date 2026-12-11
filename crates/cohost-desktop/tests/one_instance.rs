//! One instance, end to end: a real dashboard server started in-process (normal mode and config recovery mode) with this crate's
//! handler, driven by the probe and the raise client (DESK-PROC-003, -006 to -008, -012, -013, -017, -020; DASH-SRV-CTRL-004). Every
//! location is a named temporary directory and every port one nothing holds.
mod common;
use cohost_dashboard::embed::AppHandler;
use cohost_desktop::instance::{ask_to_raise, probe, probe_port};
use cohost_desktop::lifecycle::{Probe, StartPlan, plan_start};
use cohost_desktop::nonce::{nonce_path, publish};
use cohost_desktop::routes::app_handler;
use common::{Reply, Server, Site, counting, fake, http, raised, raw, site};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

const LIMIT: Duration = Duration::from_secs(2);

/// A site that has published its nonce, the handler holding it, and the raise double's receiver.
fn ready(invalid: bool) -> (Site, String, AppHandler, UnboundedReceiver<()>) {
    let s = site(invalid);
    let held = publish(Ok(s.data.clone()), &|m| panic!("a warning: {m}"));
    let text = std::fs::read_to_string(nonce_path(&s.data)).unwrap();
    let (window, rx) = counting();
    let handler = app_handler(held.nonce().cloned(), window);
    (s, text, handler, rx)
}

async fn launch(s: &Server) -> (i32, String) {
    let mut err = Vec::new();
    let found = probe("127.0.0.1", s.port, LIMIT)
        .await
        .into_app()
        .expect("the server answers as the app");
    let status = ask_to_raise(&found, Ok(s.data.clone()), LIMIT, &mut err).await;
    (status, String::from_utf8(err).unwrap())
}

async fn both_modes(check: impl AsyncFn(bool)) {
    for recovery in [false, true] {
        check(recovery).await;
    }
}

// @spec DESK-PROC-003, DESK-PROC-006, DESK-PROC-007, DESK-PROC-008, DESK-PROC-017, DESK-PROC-019
#[tokio::test]
async fn a_second_launch_finds_the_app_in_either_mode_raises_it_once_and_exits_0() {
    both_modes(async |recovery| {
        let (s, _, handler, mut rx) = ready(recovery);
        // The port a second launch probes is the one the stored dashboard section names, in recovery mode as in normal mode.
        let probed = probe_port(&s.given());
        assert_eq!(probed, s.port);
        let server = s.start(Some(handler), recovery).await;
        assert_eq!(probed, server.port);
        let found = probe("127.0.0.1", server.port, LIMIT)
            .await
            .classification();
        assert_eq!(found, Probe::App, "recovery {recovery}");
        assert_eq!(plan_start(found, Ok(())), StartPlan::Raise);
        let (status, err) = launch(&server).await;
        assert_eq!((status, err.as_str()), (0, ""), "recovery {recovery}");
        assert_eq!(raised(&mut rx), 1, "recovery {recovery}");
        server.stop().await;
    })
    .await;
}

// @spec DESK-PROC-013, DESK-PROC-017
#[tokio::test]
async fn a_second_launch_that_reads_another_nonce_is_refused_with_403_and_exits_1_and_the_window_stays()
 {
    both_modes(async |recovery| {
        let (s, _, handler, mut rx) = ready(recovery);
        let server = s.start(Some(handler), recovery).await;
        std::fs::write(nonce_path(&server.data), "another-nonce").unwrap();
        let (status, err) = launch(&server).await;
        assert_eq!(status, 1, "recovery {recovery}");
        assert!(err.contains("403"), "{err}");
        assert!(!err.contains("another-nonce"), "{err}");
        assert_eq!(raised(&mut rx), 0);
        server.stop().await;
    })
    .await;
}

// @spec DESK-PROC-012, DESK-PROC-013, DESK-PROC-008
#[tokio::test]
async fn over_the_wire_an_origin_a_missing_header_and_a_wrong_nonce_get_403_and_only_the_right_one_204()
 {
    both_modes(async |recovery| {
        let (s, text, handler, mut rx) = ready(recovery);
        let server = s.start(Some(handler), recovery).await;
        let post = |h: Vec<(&'static str, String)>| {
            let port = server.port;
            async move {
                let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
                raw(port, "POST", "/app/raise", &hs).await
            }
        };
        let nonce = ("X-Cohost-Raise", text.clone());
        // An Origin of the dashboard's own page is refused as any other.
        for origin in [
            format!("http://127.0.0.1:{}", server.port),
            "http://evil.example".to_string(),
        ] {
            let r = post(vec![nonce.clone(), ("Origin", origin)]).await;
            assert_eq!(r.status, 403, "recovery {recovery}");
        }
        assert_eq!(post(vec![]).await.status, 403);
        assert_eq!(
            post(vec![("X-Cohost-Raise", "nope".into())]).await.status,
            403
        );
        assert_eq!(raised(&mut rx), 0);
        // No control token and no cookie: the nonce alone decides.
        let r = post(vec![nonce]).await;
        assert_eq!(r.status, 204, "{r:?}");
        assert!(r.body.is_empty());
        assert_eq!(raised(&mut rx), 1);
        server.stop().await;
    })
    .await;
}

// @spec DESK-PROC-020
#[tokio::test]
async fn over_the_wire_every_other_path_or_method_under_app_answers_the_servers_own_404() {
    // The reference: what the server answers when the caller supplies no handler (DSRV-EMB-004).
    let bare = site(false).start(None, false).await;
    let reference = raw(bare.port, "GET", "/app/other", &[]).await;
    assert_eq!(reference.status, 404);
    bare.stop().await;
    both_modes(async |recovery| {
        let (s, text, handler, mut rx) = ready(recovery);
        let server = s.start(Some(handler), recovery).await;
        let with = [("X-Cohost-Raise", text.as_str())];
        for (m, p) in [
            ("GET", "/app/other"),
            ("GET", "/app/"),
            ("POST", "/app/identity"),
            ("GET", "/app/raise"),
            ("DELETE", "/app/raise"),
        ] {
            let r = raw(server.port, m, p, &with).await;
            assert_eq!(r.status, 404, "{m} {p} recovery {recovery}");
            assert_eq!(r.body, reference.body);
            assert_eq!(
                r.head.to_lowercase().contains("content-type"),
                reference.head.to_lowercase().contains("content-type"),
                "{m} {p}: {}",
                r.head
            );
        }
        assert_eq!(raised(&mut rx), 0);
        server.stop().await;
    })
    .await;
}

// @spec DESK-PROC-008
#[tokio::test]
async fn the_lan_listener_answers_404_for_both_routes_even_with_the_right_nonce() {
    let (s, text, handler, mut rx) = ready(false);
    let server = s.start(Some(handler), false).await;
    let identity = raw(server.lan_port, "GET", "/app/identity", &[]).await;
    assert_eq!(identity.status, 404);
    let r = raw(
        server.lan_port,
        "POST",
        "/app/raise",
        &[("X-Cohost-Raise", &text)],
    )
    .await;
    assert_eq!(r.status, 404);
    assert_eq!(raised(&mut rx), 0);
    // The probe of a launch pointed at the LAN port finds no app.
    assert_eq!(
        probe("127.0.0.1", server.lan_port, LIMIT)
            .await
            .classification(),
        Probe::NotApp
    );
    server.stop().await;
}

// @spec DESK-PROC-003, DESK-PROC-006, DESK-PROC-004
#[tokio::test]
async fn a_port_held_by_something_that_is_not_the_app_is_not_the_app() {
    // A listener that answers some other 200.
    let other = fake(Reply::Bytes(http("200 OK", &[], "<html>hello</html>"))).await;
    assert_eq!(
        probe("127.0.0.1", other.port, LIMIT).await.classification(),
        Probe::NotApp
    );
    // A dashboard server that supplied no handler: its answer under /app/ is the 404 of an unknown route.
    let bare = site(false).start(None, false).await;
    assert_eq!(
        probe("127.0.0.1", bare.port, LIMIT).await.classification(),
        Probe::NotApp
    );
    // Not the app, so the plan is to serve (and, if a listener cannot bind, to fail: DESK-PROC-004).
    assert_eq!(plan_start(Probe::NotApp, Ok(())), StartPlan::Serve);
    bare.stop().await;
}

// @spec DASH-SRV-CTRL-004, DESK-PROC-008
#[tokio::test]
async fn the_route_outside_the_gate_still_changes_nothing_without_the_nonce_even_with_the_control_token()
 {
    let (s, _, handler, mut rx) = ready(false);
    let server = s.start(Some(handler), false).await;
    let bearer = format!("Bearer {}", common::TOKEN);
    let r = raw(
        server.port,
        "POST",
        "/app/raise",
        &[("Authorization", &bearer)],
    )
    .await;
    assert_eq!(r.status, 403, "the control token is not the nonce");
    assert_eq!(raised(&mut rx), 0);
    server.stop().await;
}
