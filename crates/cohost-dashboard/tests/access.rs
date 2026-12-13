//! The gate, the session cookie and the unlock routes. Ported from `services/dashboard/test/unlock.test.ts` (DASH-SRV-CTRL-011,
//! DASH-SHELL-UNL-001 to -006, -008, DSRV-LAY-005).
mod common;
use axum::http::{HeaderMap, HeaderValue, Method};
use cohost_dashboard::access::{
    BAD_LINK_PAGE, Gate, SESSION_COOKIE, SessionCell, UnlockLinks, authorize, handle_unlock,
    new_session, nonce_of_link, session_cookie, session_valid, unlock_base, unlock_line,
};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes::{self, App};
use cohost_store::token::BearerResult;
use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use tokio::task::JoinSet;

const KEY: [u8; 32] = [7; 32];

fn url_safe(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// @spec DASH-SHELL-UNL-002
#[test]
fn a_nonce_is_accepted_once_only_within_its_10_minutes_and_at_most_16_unused_are_kept() {
    let now = Arc::new(AtomicI64::new(0));
    let clock = now.clone();
    let links =
        UnlockLinks::with_clock(Arc::new(move || clock.load(Ordering::SeqCst)), 600_000, 16);
    let n = links.issue().unwrap();
    assert_eq!(n.len(), 43, "32 random bytes in base64url");
    assert!(url_safe(&n));
    assert!(links.consume(Some(&n)));
    assert!(!links.consume(Some(&n)), "single use");
    let late = links.issue().unwrap();
    now.fetch_add(10 * 60_000 + 1, Ordering::SeqCst);
    assert!(!links.consume(Some(&late)), "expired");
    let first = links.issue().unwrap();
    for _ in 0..16 {
        links.issue().unwrap();
    }
    assert!(
        !links.consume(Some(&first)),
        "the oldest is dropped past 16"
    );
    assert!(!links.consume(None));
    assert!(!links.consume(Some("")));
    assert!(!links.consume(Some("nope")));
}

// @spec DASH-SHELL-UNL-002
#[test]
fn a_nonce_is_still_good_at_the_last_millisecond_of_its_life() {
    let now = Arc::new(AtomicI64::new(1_000));
    let clock = now.clone();
    let links =
        UnlockLinks::with_clock(Arc::new(move || clock.load(Ordering::SeqCst)), 600_000, 16);
    let n = links.issue().unwrap();
    now.store(1_000 + 600_000, Ordering::SeqCst);
    assert!(links.consume(Some(&n)));
}

// @spec DASH-SHELL-UNL-005
#[test]
fn a_session_is_valid_under_the_key_that_made_it_and_nothing_else() {
    let s = new_session(&KEY).unwrap();
    let (id, mac) = s.split_once('.').unwrap();
    assert_eq!((id.len(), mac.len()), (22, 43), "{s}");
    assert!(url_safe(id) && url_safe(mac));
    assert!(session_valid(Some(&KEY), Some(&s)));
    assert!(!session_valid(Some(&[8; 32]), Some(&s)));
    assert!(!session_valid(None, Some(&s)), "no session key, no session");
    assert!(!session_valid(
        Some(&KEY),
        Some(&format!("{id}.{}", "A".repeat(43)))
    ));
    assert!(!session_valid(Some(&KEY), Some("garbage")));
    assert!(!session_valid(Some(&KEY), Some(".mac")));
    assert!(!session_valid(Some(&KEY), Some("")));
    assert!(!session_valid(Some(&KEY), None));
    assert_ne!(new_session(&KEY).unwrap(), s, "a fresh id each time");
}

// @spec DASH-SHELL-UNL-005
#[test]
fn the_session_cookie_is_read_from_the_cookie_header_text() {
    assert_eq!(
        session_cookie(Some("a=b; cohost_session=xyz; c=d")).as_deref(),
        Some("xyz")
    );
    assert_eq!(
        session_cookie(Some("  cohost_session = v1.v2 ")).as_deref(),
        Some("v1.v2"),
        "names and values are trimmed"
    );
    assert_eq!(session_cookie(Some("=cohost_session=x")), None);
    assert_eq!(session_cookie(Some("other=1")), None);
    assert_eq!(session_cookie(Some("")), None);
    assert_eq!(session_cookie(None), None);
    assert_eq!(
        session_cookie(Some("cohost_session=first; cohost_session=second")).as_deref(),
        Some("first")
    );
}

// @spec DASH-SHELL-UNL-005, STORE-TOK-002, STORE-TOK-004
#[test]
fn setting_the_token_replaces_the_session_key_and_ends_every_session() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path(), Some(TOKEN));
    let key = store.lock().unwrap().session_key().unwrap().unwrap();
    assert_eq!(key.len(), 32);
    let s = new_session(&key).unwrap();
    assert!(session_valid(Some(&key), Some(&s)));
    store
        .lock()
        .unwrap()
        .set_token(cohost_store::token::NewToken::Given(TOKEN))
        .unwrap(); // mise run config:token, even with the same token
    let next = store.lock().unwrap().session_key().unwrap().unwrap();
    assert_ne!(next, key, "a new session key");
    assert!(
        !session_valid(Some(&next), Some(&s)),
        "the old session is over"
    );
}

// @spec DASH-SHELL-UNL-001
#[test]
fn the_terminal_line_names_the_bound_address_127_0_0_1_for_an_unspecified_one_and_an_ipv6_one_in_brackets()
 {
    assert_eq!(
        unlock_line(&unlock_base("127.0.0.1", 3000), "abc"),
        "Unlock this browser: http://127.0.0.1:3000/unlock?n=abc"
    );
    assert_eq!(unlock_base("0.0.0.0", 3000), "http://127.0.0.1:3000");
    assert_eq!(unlock_base("", 3000), "http://127.0.0.1:3000");
    assert_eq!(unlock_base("::", 3000), "http://[::1]:3000");
    assert_eq!(unlock_base("::1", 3000), "http://[::1]:3000");
    assert_eq!(unlock_base("192.168.1.5", 3000), "http://192.168.1.5:3000");
    assert_eq!(unlock_base("streampc", 3000), "http://streampc:3000");
}

// ------------------------------------------------------------------------------------------------ the decision itself

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.append(
            axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    h
}

/// The gate's decision with a verifier that accepts `TOKEN` (or answers `busy`) and a session key of `KEY`; whether it asked the
/// verifier at all comes back with the answer.
async fn decide(method: &str, pairs: &[(&str, &str)], busy: bool) -> (BearerResult, bool) {
    let asked = Arc::new(AtomicBool::new(false));
    let seen = asked.clone();
    let r = authorize::<(), _, _, _, _>(
        &Method::from_bytes(method.as_bytes()).unwrap(),
        &headers(pairs),
        move |t| async move {
            seen.store(true, Ordering::SeqCst);
            Ok(if busy {
                BearerResult::Busy
            } else if t == TOKEN {
                BearerResult::Ok
            } else {
                BearerResult::Bad
            })
        },
        || async { Some(KEY) },
    )
    .await
    .unwrap();
    (r, asked.load(Ordering::SeqCst))
}

// @spec DASH-SRV-CTRL-011
#[tokio::test]
async fn on_a_read_the_cookie_counts_with_no_origin_or_a_same_origin_one_and_on_a_write_only_with_the_same_origin()
 {
    let cookie = format!("{SESSION_COOKIE}={}", new_session(&KEY).unwrap());
    let host = ("host", "127.0.0.1:3000");
    let ck = ("cookie", cookie.as_str());
    let same = ("origin", "http://127.0.0.1:3000");
    let foreign = ("origin", "http://evil.example");
    assert_eq!(decide("GET", &[host, ck], false).await.0, BearerResult::Ok);
    assert_eq!(
        decide("GET", &[host, ck, same], false).await.0,
        BearerResult::Ok
    );
    assert_eq!(
        decide("GET", &[host, ck, foreign], false).await.0,
        BearerResult::Bad
    );
    assert_eq!(decide("HEAD", &[host, ck], false).await.0, BearerResult::Ok);
    assert_eq!(
        decide("OPTIONS", &[host, ck], false).await.0,
        BearerResult::Ok
    );
    assert_eq!(
        decide("OPTIONS", &[host, ck, foreign], false).await.0,
        BearerResult::Bad
    );
    assert_eq!(
        decide("POST", &[host, ck], false).await.0,
        BearerResult::Bad
    );
    assert_eq!(
        decide("POST", &[host, ck, same], false).await.0,
        BearerResult::Ok
    );
    assert_eq!(
        decide("PUT", &[host, ck, foreign], false).await.0,
        BearerResult::Bad
    );
    assert_eq!(
        decide("PATCH", &[host, ck], false).await.0,
        BearerResult::Bad
    );
    assert_eq!(
        decide(
            "POST",
            &[host, ck, ("cookie", "cohost_session=forged.value"), same],
            false
        )
        .await
        .0,
        BearerResult::Ok,
        "the first cookie header's session is the one read, and a later one is no session"
    );
}

// @spec DASH-SRV-CTRL-011
#[tokio::test]
async fn a_request_carrying_authorization_is_judged_by_it_alone() {
    let cookie = format!("{SESSION_COOKIE}={}", new_session(&KEY).unwrap());
    let base = [
        ("host", "127.0.0.1:3000"),
        ("cookie", cookie.as_str()),
        ("origin", "http://127.0.0.1:3000"),
    ];
    let with = |a: &'static str| {
        let mut v = base.to_vec();
        v.push(("authorization", a));
        v
    };
    let bearer: &'static str = Box::leak(format!("Bearer {TOKEN}").into_boxed_str());
    assert_eq!(
        decide("POST", &with("Bearer typo"), false).await,
        (BearerResult::Bad, true)
    );
    assert_eq!(
        decide("POST", &with(bearer), false).await,
        (BearerResult::Ok, true)
    );
    // The checker's busy answer is passed on (STORE-TOK-003).
    assert_eq!(
        decide("POST", &with(bearer), true).await,
        (BearerResult::Busy, true)
    );
    // A header that is not `Bearer <token>` is refused without a check, whatever else the request carries.
    for a in ["Basic abc", "Bearer ", "Bearer    ", "bearer x", ""] {
        let mut pairs = base.to_vec();
        pairs.push(("authorization", a));
        let (r, asked) = decide("POST", &pairs, false).await;
        assert_eq!(r, BearerResult::Bad, "{a:?}");
        assert!(!asked, "{a:?} reached the verifier");
    }
}

// @spec DASH-SRV-CTRL-011
#[tokio::test]
async fn a_loopback_peer_lifts_no_gate_a_request_with_neither_the_token_nor_a_session_is_refused() {
    for pairs in [
        vec![("host", "127.0.0.1:3000")],
        vec![
            ("host", "127.0.0.1:3000"),
            ("origin", "http://127.0.0.1:3000"),
        ],
        vec![("host", "host.docker.internal:3000")],
    ] {
        for m in ["GET", "POST", "PUT", "DELETE"] {
            assert_eq!(
                decide(m, &pairs, false).await,
                (BearerResult::Bad, false),
                "{m} {pairs:?}"
            );
        }
    }
}

// ----------------------------------------------------------------------------------------------------------- over HTTP

struct World {
    _dir: tempfile::TempDir,
    app: Arc<App>,
    listeners: Listeners,
    port: u16,
}

impl World {
    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// A browser unlocked by a fresh link: its `Cookie` header value.
    async fn unlock(&self) -> String {
        let r = get(
            self.port,
            &format!("/unlock?n={}", self.app.links.issue().unwrap()),
        )
        .await;
        assert_eq!(r.status, 303);
        cookie_of(&r)
    }
}

fn cookie_of(r: &Resp) -> String {
    r.header("set-cookie")
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .to_string()
}

async fn world_over(dir: tempfile::TempDir, app: Arc<App>) -> World {
    let listeners = start_listeners(ListenerOptions {
        router: routes::router(app.clone()),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await
    .unwrap();
    let port = listeners.full_addr.port();
    World {
        _dir: dir,
        app,
        listeners,
        port,
    }
}

async fn normal() -> World {
    let dir = tempfile::tempdir().unwrap();
    let app = test_app(dir.path());
    world_over(dir, app).await
}

const BAD_PAGE_TEXT: &str = "<!doctype html>
<html lang=\"en\">
<head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Unlock link not valid</title></head>
<body style=\"font-family: system-ui, sans-serif; max-width: 40rem; margin: 2rem auto; padding: 0 1rem; line-height: 1.5\">
<h1>This unlock link is not valid</h1>
<p>It was already used, it expired (a link lasts 10 minutes), or it is from an earlier start of the dashboard.</p>
<p>Get a new one: run <code>mise run dashboard:unlock</code> in the cohost folder, or restart the dashboard (<code>mise run app</code>): its window opens unlocked, and without a window it prints the link in its terminal.</p>
<p>If this browser is already unlocked, <a href=\"/\">open the dashboard</a>.</p>
</body>
</html>
";

// @spec DASH-SHELL-UNL-003, DASH-SHELL-UNL-004
#[tokio::test]
async fn get_unlock_consumes_the_nonce_and_sets_the_session_cookie_then_redirects_a_used_or_bad_nonce_is_a_static_page_with_no_cookie()
 {
    let w = normal().await;
    let n = w.app.links.issue().unwrap();
    let ok = get(w.port, &format!("/unlock?n={n}")).await;
    assert_eq!(ok.status, 303);
    assert_eq!(
        ok.header("location").as_deref(),
        Some("/"),
        "no nonce in the final address"
    );
    assert_eq!(ok.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(ok.header("referrer-policy").as_deref(), Some("no-referrer"));
    assert!(ok.body.is_empty());
    let cookie = ok.header("set-cookie").unwrap();
    let value = cookie
        .strip_prefix(&format!("{SESSION_COOKIE}="))
        .unwrap()
        .strip_suffix("; HttpOnly; SameSite=Strict; Path=/; Max-Age=7776000")
        .unwrap_or_else(|| panic!("{cookie}"));
    let (id, mac) = value.split_once('.').unwrap();
    assert!(url_safe(id) && url_safe(mac), "{value}");
    assert!(!cookie.contains("Secure"));
    let key = w.app.gate.session_key().await.unwrap();
    assert!(
        session_valid(Some(&key), Some(value)),
        "made under the store's session key"
    );
    assert_eq!(ok.all("set-cookie").len(), 1);

    assert_eq!(
        BAD_LINK_PAGE, BAD_PAGE_TEXT,
        "static: the same bytes for every request"
    );
    for path in [
        format!("/unlock?n={n}"),
        "/unlock?n=made-up".to_string(),
        "/unlock".to_string(),
        "/unlock?n=%3Cscript%3E".to_string(),
        "/unlock?n=".to_string(),
    ] {
        let bad = get(w.port, &path).await;
        assert_eq!(bad.status, 400, "{path}");
        assert_eq!(bad.header("set-cookie"), None);
        assert_eq!(
            bad.header("content-type").as_deref(),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(bad.header("cache-control").as_deref(), Some("no-store"));
        assert_eq!(
            bad.header("referrer-policy").as_deref(),
            Some("no-referrer")
        );
        assert_eq!(
            bad.text(),
            BAD_PAGE_TEXT,
            "nothing from the request: {path}"
        );
    }
    // The first value of a repeated parameter is the one read.
    let m = w.app.links.issue().unwrap();
    let two = get(w.port, &format!("/unlock?n={m}&n=other")).await;
    assert_eq!(two.status, 303);
    // A Host the guard refuses comes first.
    let foreign = raw(
        w.port,
        "GET",
        &format!("/unlock?n={}", w.app.links.issue().unwrap()),
        &[("Host", "evil.example")],
        b"",
    )
    .await;
    assert_eq!(foreign.status, 403, "the Host guard runs first");
    // Only GET reads a link.
    let head = raw(
        w.port,
        "HEAD",
        &format!("/unlock?n={}", w.app.links.issue().unwrap()),
        &[],
        b"",
    )
    .await;
    assert_eq!(head.status, 404);
    // The LAN listener has no unlock routes.
    let lan = w.listeners.lan_addr.port();
    let r = get(lan, &format!("/unlock?n={}", w.app.links.issue().unwrap())).await;
    assert_eq!((r.status, r.text().as_str()), (404, "not found"));
    let r = raw(lan, "POST", "/unlock/forget", &[], b"").await;
    assert_eq!((r.status, r.text().as_str()), (404, "not found"));
    let r = raw(
        lan,
        "POST",
        "/unlock/link",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        b"",
    )
    .await;
    assert_eq!((r.status, r.text().as_str()), (404, "not found"));
}

// @spec DASH-SHELL-UNL-004
#[tokio::test]
async fn the_link_opened_again_in_the_browser_it_unlocked_goes_on_to_the_page_with_no_new_cookie() {
    let w = normal().await;
    let n = w.app.links.issue().unwrap();
    let first = get(w.port, &format!("/unlock?n={n}")).await;
    assert_eq!(first.status, 303);
    let cookie = cookie_of(&first);
    for path in [
        format!("/unlock?n={n}"),
        "/unlock?n=made-up".to_string(),
        "/unlock".to_string(),
    ] {
        let again = raw(w.port, "GET", &path, &[("cookie", &cookie)], b"").await;
        assert_eq!(again.status, 303, "{path}");
        assert_eq!(
            again.header("location").as_deref(),
            Some("/"),
            "no nonce in the final address"
        );
        assert_eq!(again.header("cache-control").as_deref(), Some("no-store"));
        assert_eq!(
            again.header("referrer-policy").as_deref(),
            Some("no-referrer")
        );
        assert_eq!(
            again.header("set-cookie"),
            None,
            "the browser keeps the session it holds"
        );
    }
    let used = get(w.port, &format!("/unlock?n={n}")).await;
    assert_eq!(
        used.status, 400,
        "a used nonce with no cookie is the bad-link page"
    );
    assert_eq!(used.header("set-cookie"), None);
    assert_eq!(used.text(), BAD_PAGE_TEXT);
    let forged = raw(
        w.port,
        "GET",
        &format!("/unlock?n={n}"),
        &[("cookie", &format!("{SESSION_COOKIE}=forged.value"))],
        b"",
    )
    .await;
    assert_eq!(
        forged.status, 400,
        "a cookie that is no valid session does not count"
    );
    let rotated = normal().await;
    let other = raw(
        rotated.port,
        "GET",
        &format!("/unlock?n={n}"),
        &[("cookie", &cookie)],
        b"",
    )
    .await;
    assert_eq!(
        other.status, 400,
        "a session made under another session key does not count"
    );
}

// @spec DASH-SRV-CTRL-011, DASH-SHELL-UNL-005, DASH-SRV-CTRL-004
#[tokio::test]
async fn with_the_session_cookie_and_a_same_origin_a_mutation_passes_without_an_origin_with_a_foreign_one_or_with_neither_cookie_nor_token_it_is_refused()
 {
    let w = normal().await;
    let cookie = w.unlock().await;
    let same = w.origin();
    let post = |h: Vec<(&'static str, String)>| post_link(w.port, h);
    assert_eq!(
        post(vec![("cookie", cookie.clone()), ("origin", same.clone())])
            .await
            .status,
        200
    );
    assert_eq!(
        post(vec![("cookie", cookie.clone())]).await.status,
        401,
        "a cookie without an Origin does not count on a mutation"
    );
    assert_eq!(
        post(vec![
            ("cookie", cookie.clone()),
            ("origin", "http://evil.example".into())
        ])
        .await
        .status,
        403,
        "a foreign Origin is refused by the guard"
    );
    // A program on this machine or a container through host.docker.internal: it sends any Host and no cookie.
    for h in [
        vec![],
        vec![("host", "127.0.0.1".to_string())],
        vec![
            ("host", "127.0.0.1".to_string()),
            ("origin", "http://127.0.0.1".to_string()),
        ],
    ] {
        assert_eq!(post(h.clone()).await.status, 401, "{h:?}");
    }
    assert_eq!(
        post(vec![
            ("cookie", format!("{SESSION_COOKIE}=forged.value")),
            ("origin", same)
        ])
        .await
        .status,
        401
    );
}

// @spec DASH-SRV-CTRL-011
#[tokio::test]
async fn a_request_carrying_authorization_is_judged_by_it_alone_so_a_mistyped_token_is_refused_in_an_unlocked_browser()
 {
    let w = normal().await;
    let cookie = w.unlock().await;
    let same = w.origin();
    let with = |auth: Option<String>| {
        let (port, cookie, same) = (w.port, cookie.clone(), same.clone());
        async move {
            let mut h = vec![("cookie", cookie), ("origin", same)];
            if let Some(a) = auth {
                h.push(("authorization", a));
            }
            let h: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
            raw(port, "POST", "/unlock/link", &h, b"").await.status
        }
    };
    assert_eq!(with(Some("Bearer typo".into())).await, 401);
    assert_eq!(with(Some(format!("Bearer {TOKEN}"))).await, 200);
    assert_eq!(with(None).await, 200, "the cookie alone passes the check");
}

// @spec DASH-SHELL-UNL-006
#[tokio::test]
async fn post_unlock_link_answers_a_fresh_link_through_the_one_gate() {
    let w = normal().await;
    let bearer = format!("Bearer {TOKEN}");
    let r = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[("authorization", &bearer)],
        b"",
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(v["ok"], true);
    let url = v["url"].as_str().unwrap();
    let rest = url
        .strip_prefix(&format!("http://127.0.0.1:{}/unlock?n=", w.port))
        .unwrap_or_else(|| panic!("{url}"));
    assert_eq!(rest.len(), 43);
    assert_eq!(
        r.text(),
        format!("{{\"ok\":true,\"url\":\"{url}\"}}"),
        "compact JSON, ok first"
    );
    let path = url
        .strip_prefix(&format!("http://127.0.0.1:{}", w.port))
        .unwrap();
    assert_eq!(get(w.port, path).await.status, 303, "the link unlocks");

    let cookie = w.unlock().await;
    let minted = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[("cookie", &cookie), ("origin", &w.origin())],
        b"",
    )
    .await;
    assert_eq!(
        minted.status, 200,
        "an unlocked browser may mint a link for another browser"
    );
    let u: serde_json::Value = serde_json::from_slice(&minted.body).unwrap();
    let path = u["url"]
        .as_str()
        .unwrap()
        .strip_prefix(&format!("http://127.0.0.1:{}", w.port))
        .unwrap()
        .to_string();
    assert_eq!(get(w.port, &path).await.status, 303);

    let origin = w.origin();
    for h in [
        vec![],
        vec![("authorization", "Bearer nope")],
        vec![("cookie", cookie.as_str())],
        vec![
            ("cookie", cookie.as_str()),
            ("origin", origin.as_str()),
            ("authorization", "Bearer nope"),
        ],
    ] {
        let refused = raw(w.port, "POST", "/unlock/link", &h, b"").await;
        assert_eq!(refused.status, 401, "{h:?}");
        assert_eq!(
            refused.header("www-authenticate").as_deref(),
            Some("Bearer")
        );
        assert_eq!(
            refused.header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(refused.header("cache-control").as_deref(), Some("no-store"));
        assert_eq!(refused.text(), "{\"ok\":false,\"detail\":\"unauthorized\"}");
    }
}

// @spec DASH-SHELL-UNL-006, DASH-SHELL-UNL-001
#[tokio::test]
async fn post_unlock_link_builds_its_url_from_the_bound_address_and_port_whatever_host_the_request_names()
 {
    let w = normal().await;
    w.app.links.set_base(unlock_base("0.0.0.0", 4321));
    assert_eq!(w.app.links.base().as_deref(), Some("http://127.0.0.1:4321"));
    let r = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[
            ("authorization", &format!("Bearer {TOKEN}")),
            ("host", "localhost:9"),
        ],
        b"",
    )
    .await;
    assert_eq!(r.status, 200);
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    let url = v["url"].as_str().unwrap();
    let n = url
        .strip_prefix("http://127.0.0.1:4321/unlock?n=")
        .unwrap_or_else(|| panic!("{url}"));
    assert_eq!(n.len(), 43);
}

// @spec DASH-SHELL-UNL-008
#[tokio::test]
async fn post_unlock_forget_expires_the_cookie_with_no_token_behind_the_origin_guard() {
    let w = normal().await;
    let r = raw(
        w.port,
        "POST",
        "/unlock/forget",
        &[("origin", &w.origin())],
        b"",
    )
    .await;
    assert_eq!(r.status, 204);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        r.header("set-cookie").as_deref(),
        Some("cohost_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")
    );
    assert!(r.body.is_empty());
    assert_eq!(
        raw(
            w.port,
            "POST",
            "/unlock/forget",
            &[("origin", "http://evil.example")],
            b""
        )
        .await
        .status,
        403,
        "another site cannot send it"
    );
    assert_eq!(
        raw(w.port, "POST", "/unlock/forget", &[], b"").await.status,
        204,
        "a client without an Origin may drop its own cookie"
    );
    // A request body is not read into anything and does not stop the answer.
    assert_eq!(
        raw(w.port, "POST", "/unlock/forget", &[], b"{}")
            .await
            .status,
        204
    );
}

async fn post_link(port: u16, h: Vec<(&'static str, String)>) -> Resp {
    let h: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
    raw(port, "POST", "/unlock/link", &h, b"").await
}

// ------------------------------------------------------------------------------------------------------- DSRV-LAY-005

// @spec DSRV-LAY-005, STORE-TOK-003, STORE-TOK-006
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_wrong_bearers_at_once_are_answered_401_or_429_while_a_cookie_request_and_a_store_read_are_answered_before_the_checks_end()
 {
    let w = normal().await;
    let cookie = w.unlock().await;
    let origin = w.origin();
    let done = Arc::new(AtomicUsize::new(0));
    let mut storm = JoinSet::new();
    for i in 0..10 {
        let (port, done) = (w.port, done.clone());
        storm.spawn(async move {
            let bearer = format!("Bearer wrong-bearer-{i}");
            let r = raw(
                port,
                "POST",
                "/unlock/link",
                &[("authorization", &bearer)],
                b"",
            )
            .await;
            done.fetch_add(1, Ordering::SeqCst);
            r
        });
    }
    // While the checks run: the gate lets a cookie through, and the store answers a read.
    let by_cookie = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[("cookie", &cookie), ("origin", &origin)],
        b"",
    )
    .await;
    assert_eq!(by_cookie.status, 200);
    assert!(w.app.gate.session_key().await.is_some());
    let finished = done.load(Ordering::SeqCst);
    assert!(
        finished < 10,
        "the cookie request and the store read were answered while checks were still waiting or computing ({finished} of 10 done)"
    );
    let mut statuses = Vec::new();
    while let Some(r) = storm.join_next().await {
        let r = r.unwrap();
        match r.status {
            401 => assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer")),
            429 => {
                assert_eq!(r.header("retry-after").as_deref(), Some("1"));
                assert_eq!(r.header("www-authenticate"), None);
                assert_eq!(
                    r.header("content-type").as_deref(),
                    Some("application/json")
                );
                assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
                assert_eq!(
                    r.text(),
                    "{\"ok\":false,\"detail\":\"too many token checks are waiting; try again in a second\"}"
                );
            }
            s => panic!("a wrong bearer was answered {s}"),
        }
        statuses.push(r.status);
    }
    assert!(statuses.contains(&401), "some checks ran: {statuses:?}");
    assert!(
        statuses.contains(&429),
        "one computing and four waiting, the rest refused: {statuses:?}"
    );
    // The right token is still accepted afterwards, from the checker's remembered or computed answer.
    let ok = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        b"",
    )
    .await;
    assert_eq!(ok.status, 200);
}

// @spec DASH-SRV-HTTP-004
#[tokio::test]
async fn a_store_failure_in_the_gate_is_a_500_whose_body_is_the_error_as_node_prints_it() {
    let w = normal().await;
    w.app.gate.stop();
    let r = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        b"",
    )
    .await;
    assert_eq!(r.status, 500);
    assert_eq!(r.text(), "StoreError: the bearer checker is stopped");
}

// ------------------------------------------------------------------------------------------------------------------- DSRV-EMB-023

/// Answers `GET /unlock?n=<query>` the way a mode's gate does, and returns the status.
async fn open_link(gate: &Gate, links: &UnlockLinks, query: &str) -> u16 {
    let target = cohost_dashboard::guards::parse_target(&format!("/unlock?n={query}")).unwrap();
    let answer = handle_unlock(gate, links, &Method::GET, &HeaderMap::new(), &target)
        .await
        .expect("the unlock route answers");
    answer.map_or(500, |r| r.status().as_u16())
}

// @spec DSRV-EMB-023
#[tokio::test]
async fn a_link_is_redeemed_only_once_the_answer_carried_a_session_cookie() {
    let dir = tempfile::tempdir().unwrap();
    let cell = SessionCell::default();
    let gate = Gate::for_recovery(dir.path().to_path_buf(), cell.clone());
    let links = UnlockLinks::new();
    // A cause that allows no session between making the link and loading it: the answer is the bad-link page and the link is not redeemed.
    let n = links.issue().unwrap();
    assert_eq!(open_link(&gate, &links, &n).await, 400);
    assert!(!links.redeemed(&n), "no cookie was set");
    // With a key the same kind of link is answered with the cookie and is redeemed.
    cell.set(Some(KEY));
    let n = links.issue().unwrap();
    assert!(!links.redeemed(&n));
    assert_eq!(open_link(&gate, &links, &n).await, 303);
    assert!(links.redeemed(&n));
}

// @spec DSRV-EMB-023
#[tokio::test]
async fn only_the_most_recent_64_redemptions_are_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let cell = SessionCell::default();
    cell.set(Some(KEY));
    let gate = Gate::for_recovery(dir.path().to_path_buf(), cell);
    let links = UnlockLinks::new();
    let mut all = Vec::new();
    for _ in 0..70 {
        let n = links.issue().unwrap();
        assert_eq!(open_link(&gate, &links, &n).await, 303);
        all.push(n);
    }
    assert!(!links.redeemed(&all[0]), "the oldest fell out");
    assert!(!links.redeemed(&all[5]));
    assert!(links.redeemed(&all[6]), "the 64th most recent stays");
    assert!(links.redeemed(&all[69]));
}

// @spec DSRV-EMB-023, DSRV-EMB-024
#[test]
fn text_that_is_no_exact_link_of_a_nonce_names_nothing_redeemed() {
    let links = UnlockLinks::new();
    let n = links.issue().unwrap();
    let base = "http://127.0.0.1:1";
    let encoded: String = n.bytes().map(|b| format!("%{b:02X}")).collect();
    for bad in [
        format!("{base}/unlock?n={n}&x=1"),
        format!("{base}/unlock?n={n}#frag"),
        format!("{base}/unlock?n={encoded}"),
    ] {
        let named = nonce_of_link(&bad).map(str::to_string);
        assert!(named.as_deref() != Some(n.as_str()), "{bad}");
        assert!(!links.redeemed(named.as_deref().unwrap_or("")));
        if let Some(named) = named {
            links.revoke(&named);
        }
        assert_eq!(links.unused(), 1, "revoke did nothing for {bad}");
    }
    assert_eq!(
        nonce_of_link(&format!("{base}/unlock?n={n}")),
        Some(n.as_str())
    );
}
