//! The gate, the session cookie, the owner session and the unlock routes (DASH-SRV-CTRL-011, DASH-SHELL-UNL-001 to -006, -008,
//! DASH-SHELL-OWN-001 to -006, DSRV-LAY-005, DSRV-OWN-001 to -003).
mod common;
use axum::http::{HeaderMap, HeaderValue, Method};
use cohost_dashboard::access::{
    Asked, BAD_LINK_PAGE, Caller, Gate, Judged, LinkKind, OWNER_COOKIE, OWNER_ONLY_DETAIL,
    OwnerKey, PeerSocket, SESSION_COOKIE, SessionCell, Tier, UnlockLinks, admits, classify,
    handle_unlock, local_peer, new_owner_session, new_session, nonce_of_link, owner_cookie,
    owner_session_valid, pass_tier, session_cookie, session_valid, unlock_base, unlock_line,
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

/// What the gate says a request is, with a verifier that accepts `TOKEN` (or answers `busy`), a session key of `KEY` and the
/// fixtures' owner key; `local` is whether the request came from a local peer. Whether it asked the verifier at all comes back too.
async fn judge(method: &str, pairs: &[(&str, &str)], local: bool, busy: bool) -> (Judged, bool) {
    let asked = Arc::new(AtomicBool::new(false));
    let seen = asked.clone();
    let (method, headers) = (
        Method::from_bytes(method.as_bytes()).unwrap(),
        headers(pairs),
    );
    let r = classify::<(), _, _, _, _>(
        &Asked {
            method: &method,
            headers: &headers,
            local,
        },
        &owner_key(),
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

/// The gate's decision for a request that is not from a local peer, as the bearer check words it.
async fn decide(method: &str, pairs: &[(&str, &str)], busy: bool) -> (BearerResult, bool) {
    let (judged, asked) = judge(method, pairs, false, busy).await;
    let r = match judged {
        Judged::Busy => BearerResult::Busy,
        Judged::Is(caller) if admits(Tier::Gate, caller) => BearerResult::Ok,
        Judged::Is(_) => BearerResult::Bad,
    };
    (r, asked)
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
<p>Get a new one: in the cohost app's window, or in a browser that is already unlocked, open Access and choose \"Unlock another browser\". If the app runs without a window, start it again (<code>mise run app</code>): it prints a new link in its terminal.</p>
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
    let expires = v["expiresAt"].as_i64().unwrap();
    assert_eq!(
        r.text(),
        format!("{{\"ok\":true,\"url\":\"{url}\",\"expiresAt\":{expires}}}"),
        "compact JSON: ok, url, expiresAt"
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
        r.all("set-cookie"),
        vec![
            "cohost_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0".to_string(),
            "cohost_owner=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0".to_string(),
        ],
        "the session cookie and the owner cookie are both expired"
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
    open_from(gate, links, query, false).await.0
}

/// Answers `GET /unlock?n=<query>` for a peer that is local or not, and returns the status and the cookies the answer sets.
async fn open_from(
    gate: &Gate,
    links: &UnlockLinks,
    query: &str,
    local: bool,
) -> (u16, Vec<String>) {
    let target = cohost_dashboard::guards::parse_target(&format!("/unlock?n={query}")).unwrap();
    let asked = Asked {
        method: &Method::GET,
        headers: &HeaderMap::new(),
        local,
    };
    let answer = handle_unlock(gate, links, &asked, &target)
        .await
        .expect("the unlock route answers")
        .expect("the unlock route does not fail");
    let cookies = answer
        .headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    (answer.status().as_u16(), cookies)
}

// @spec DSRV-EMB-023
#[tokio::test]
async fn a_link_is_redeemed_only_once_the_answer_carried_a_session_cookie() {
    let dir = tempfile::tempdir().unwrap();
    let cell = SessionCell::default();
    let gate = Gate::for_recovery(dir.path().to_path_buf(), cell.clone(), owner_key());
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
    let gate = Gate::for_recovery(dir.path().to_path_buf(), cell, owner_key());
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

// ------------------------------------------------------------------------------------------------------ the owner session

const SESSION_ATTRS: &str = "; HttpOnly; SameSite=Strict; Path=/; Max-Age=7776000";
const OWNER_ATTRS: &str = "; HttpOnly; SameSite=Strict; Path=/";

/// The value of the cookie `name` among `cookies`, which must carry exactly `attrs` after it.
fn value_of(cookies: &[String], name: &str, attrs: &str) -> Option<String> {
    let c = cookies
        .iter()
        .find(|c| c.starts_with(&format!("{name}=")))?;
    let value = c
        .strip_prefix(&format!("{name}="))
        .and_then(|v| v.strip_suffix(attrs))
        .unwrap_or_else(|| panic!("{c} does not end with exactly {attrs:?}"));
    assert!(!value.contains(';'), "{c}");
    Some(value.to_string())
}

/// A `Cookie` header value holding an owner session made under the fixtures' owner key.
fn owner_header() -> String {
    format!(
        "{OWNER_COOKIE}={}",
        new_owner_session(&owner_key()).unwrap()
    )
}

// @spec DASH-SHELL-OWN-001
#[test]
fn an_owner_session_is_an_id_and_its_mac_under_the_owner_key_and_is_valid_under_that_key_alone() {
    let key = owner_key();
    let s = new_owner_session(&key).unwrap();
    let (id, mac) = s.split_once('.').unwrap();
    assert_eq!(
        (id.len(), mac.len()),
        (22, 43),
        "16 random bytes and an HMAC-SHA256, both in base64url: {s}"
    );
    assert!(url_safe(id) && url_safe(mac));
    assert!(owner_session_valid(&key, Some(&s)));
    assert_ne!(new_owner_session(&key).unwrap(), s, "a fresh id each time");
    // The MAC is HMAC-SHA256 of the id under the key's 32 bytes: the same construction as a session under those bytes.
    assert!(session_valid(Some(&OWNER_KEY), Some(&s)));
    assert!(!owner_session_valid(
        &OwnerKey::from_bytes([0x50; 32]),
        Some(&s)
    ));
    assert!(!owner_session_valid(
        &key,
        Some(&format!("{id}.{}", "A".repeat(43)))
    ));
    for bad in [Some("garbage"), Some(".mac"), Some(""), None] {
        assert!(!owner_session_valid(&key, bad), "{bad:?}");
    }
    // A session made under the store's session key is no owner session, and the other way round.
    assert!(!owner_session_valid(
        &key,
        Some(&new_session(&KEY).unwrap())
    ));
    assert!(!session_valid(Some(&KEY), Some(&s)));
}

// @spec DASH-SHELL-OWN-001
#[test]
fn each_owner_key_made_is_32_fresh_random_bytes_and_shows_nothing_of_itself() {
    let (a, b) = (OwnerKey::generate().unwrap(), OwnerKey::generate().unwrap());
    let s = new_owner_session(&a).unwrap();
    assert!(owner_session_valid(&a, Some(&s)));
    assert!(
        !owner_session_valid(&b, Some(&s)),
        "another process's key accepts no session of this one"
    );
    assert_eq!(
        format!("{a:?}"),
        "OwnerKey",
        "the key's bytes are never printed"
    );
    assert_eq!(
        format!("{:?}", OwnerKey::from_bytes([0x41; 32])),
        "OwnerKey"
    );
}

// @spec DASH-SHELL-OWN-001
#[test]
fn the_owner_cookie_is_read_by_its_own_name() {
    assert_eq!(
        owner_cookie(Some("cohost_session=s; cohost_owner=o")).as_deref(),
        Some("o")
    );
    assert_eq!(owner_cookie(Some("cohost_session=s")), None);
    assert_eq!(session_cookie(Some("cohost_owner=o")), None);
}

// @spec DASH-SHELL-OWN-003, DSRV-OWN-002
#[test]
fn a_local_peer_is_a_loopback_remote_address_or_one_equal_to_the_sockets_own_address() {
    let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
    for (remote, local, expect) in [
        ("127.0.0.1", "127.0.0.1", true),
        ("127.8.9.10", "127.0.0.1", true),
        ("::1", "::1", true),
        ("192.168.1.5", "192.168.1.5", true),
        ("fe80::1", "fe80::1", true),
        ("192.168.1.9", "192.168.1.5", false),
        ("192.168.1.9", "127.0.0.1", false),
        ("10.0.0.2", "0.0.0.0", false),
        ("172.17.0.2", "172.17.0.1", false),
        ("2001:db8::2", "2001:db8::1", false),
        // An IPv4-mapped IPv6 address is read as its IPv4 address.
        ("::ffff:127.0.0.1", "::ffff:192.168.1.5", true),
        ("::ffff:192.168.1.5", "192.168.1.5", true),
        ("192.168.1.5", "::ffff:192.168.1.5", true),
        ("::ffff:192.168.1.9", "::ffff:192.168.1.5", false),
        ("::ffff:192.168.1.9", "::1", false),
    ] {
        assert_eq!(
            local_peer(ip(remote), ip(local)),
            expect,
            "{remote} to {local}"
        );
    }
    assert!(
        !local_peer(ip("0.0.0.0"), ip("0.0.0.0")),
        "an unspecified address is no machine's own"
    );
    let at = |s: &str| Some(s.parse::<std::net::SocketAddr>().unwrap());
    let socket = |remote, local, lan| PeerSocket { remote, local, lan };
    assert!(socket(at("127.0.0.1:5000"), at("127.0.0.1:3000"), false).is_local());
    assert!(
        !socket(at("127.0.0.1:5000"), at("127.0.0.1:3001"), true).is_local(),
        "no request on the LAN listener is the owner's"
    );
    assert!(!socket(None, at("127.0.0.1:3000"), false).is_local());
    assert!(!socket(at("192.168.1.5:5000"), None, false).is_local());
}

// @spec DASH-SHELL-OWN-004, DASH-SRV-CTRL-011, DSRV-OWN-003
#[tokio::test]
async fn an_owner_request_is_a_local_peer_with_a_valid_owner_cookie_no_authorization_and_the_cookies_origin_rule()
 {
    let owner = owner_header();
    let host = ("host", "127.0.0.1:3000");
    let ck = ("cookie", owner.as_str());
    let same = ("origin", "http://127.0.0.1:3000");
    let foreign = ("origin", "http://evil.example");
    let is = |c| (Judged::Is(c), false);
    assert_eq!(
        judge("GET", &[host, ck], true, false).await,
        is(Caller::Owner)
    );
    assert_eq!(
        judge("GET", &[host, ck, same], true, false).await,
        is(Caller::Owner)
    );
    assert_eq!(
        judge("POST", &[host, ck, same], true, false).await,
        is(Caller::Owner)
    );
    assert_eq!(
        judge("POST", &[host, ck], true, false).await,
        is(Caller::Nothing),
        "a write with no Origin: the cookie does not count"
    );
    for m in ["GET", "POST", "PUT", "DELETE"] {
        assert_eq!(
            judge(m, &[host, ck, foreign], true, false).await,
            is(Caller::Nothing),
            "{m} with a foreign Origin"
        );
        assert_eq!(
            judge(m, &[host, ck, same], false, false).await,
            is(Caller::Nothing),
            "{m} from a peer that is not local: the owner cookie is nothing there"
        );
    }
    // A request that carries Authorization is judged by that header alone, whatever cookie comes with it.
    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(
        judge(
            "POST",
            &[host, ck, same, ("authorization", bearer.as_str())],
            true,
            false
        )
        .await,
        (Judged::Is(Caller::Bearer), true)
    );
    assert_eq!(
        judge(
            "POST",
            &[host, ck, same, ("authorization", "Bearer typo")],
            true,
            false
        )
        .await,
        (Judged::Is(Caller::Nothing), true)
    );
    assert_eq!(
        judge(
            "POST",
            &[host, ck, same, ("authorization", "Basic abc")],
            true,
            false
        )
        .await,
        is(Caller::Nothing)
    );
    assert_eq!(
        judge(
            "POST",
            &[host, ck, same, ("authorization", bearer.as_str())],
            true,
            true
        )
        .await,
        (Judged::Busy, true)
    );
    // A cookie that is no owner session of this process: forged, made under another key, or a browser session under the owner's name.
    let other = format!(
        "{OWNER_COOKIE}={}",
        new_owner_session(&OwnerKey::from_bytes([1; 32])).unwrap()
    );
    let session_as_owner = format!("{OWNER_COOKIE}={}", new_session(&KEY).unwrap());
    for bad in [
        "cohost_owner=forged.value",
        other.as_str(),
        session_as_owner.as_str(),
    ] {
        assert_eq!(
            judge("POST", &[host, ("cookie", bad), same], true, false).await,
            is(Caller::Nothing),
            "{bad}"
        );
    }
    // A local peer with no owner cookie is whatever else it carries: a session, or nothing.
    let session = format!("{SESSION_COOKIE}={}", new_session(&KEY).unwrap());
    assert_eq!(
        judge(
            "POST",
            &[host, ("cookie", session.as_str()), same],
            true,
            false
        )
        .await,
        is(Caller::Session)
    );
    assert_eq!(
        judge("POST", &[host, same], true, false).await,
        is(Caller::Nothing),
        "a loopback peer alone lifts no gate"
    );
    // Both cookies, as the app's window holds them: the owner.
    let both = format!("{session}; {owner}");
    assert_eq!(
        judge(
            "POST",
            &[host, ("cookie", both.as_str()), same],
            true,
            false
        )
        .await,
        is(Caller::Owner)
    );
    assert_eq!(
        judge(
            "POST",
            &[host, ("cookie", both.as_str()), same],
            false,
            false
        )
        .await,
        is(Caller::Session),
        "from another machine the same cookies are a session"
    );
}

// @spec DASH-SRV-CTRL-011, DSRV-OWN-003
#[test]
fn every_tier_is_one_comparison_on_what_the_request_is() {
    use Caller::{Bearer, Nothing, Owner, Session};
    for (tier, caller, expect) in [
        (Tier::Gate, Nothing, false),
        (Tier::Gate, Session, true),
        (Tier::Gate, Bearer, true),
        (Tier::Gate, Owner, true),
        (Tier::Token, Nothing, false),
        (Tier::Token, Session, false),
        (Tier::Token, Bearer, true),
        (Tier::Token, Owner, true),
        (Tier::Owner, Nothing, false),
        (Tier::Owner, Session, false),
        (Tier::Owner, Bearer, false),
        (Tier::Owner, Owner, true),
    ] {
        assert_eq!(admits(tier, caller), expect, "{tier:?} {caller:?}");
    }
}

/// The answer of a route of `tier` to a request, over the app's gate: `None` when it may go on, else the refusal's status, its
/// `www-authenticate`, its `cache-control` and its body.
async fn tier_answer(
    app: &App,
    tier: Tier,
    pairs: &[(&str, &str)],
    local: bool,
) -> Option<(u16, Option<String>, Option<String>, String)> {
    let (method, headers) = (Method::POST, headers(pairs));
    let asked = Asked {
        method: &method,
        headers: &headers,
        local,
    };
    let refusal = pass_tier(&app.gate, &asked, tier, true).await.unwrap()?;
    let text = |name: &str| {
        refusal
            .headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_string())
    };
    let (status, challenge, cache) = (
        refusal.status().as_u16(),
        text("www-authenticate"),
        text("cache-control"),
    );
    let body = axum::body::to_bytes(refusal.into_body(), 1 << 16)
        .await
        .unwrap();
    Some((
        status,
        challenge,
        cache,
        String::from_utf8(body.to_vec()).unwrap(),
    ))
}

// @spec DASH-SRV-CTRL-011, DASH-SHELL-OWN-004, DASH-SHELL-OWN-005, DSRV-OWN-003
#[tokio::test]
async fn the_stricter_tiers_refuse_a_session_alone_and_the_owner_tier_everything_but_an_owner_request()
 {
    let dir = tempfile::tempdir().unwrap();
    let app = test_app(dir.path());
    let key = app.gate.session_key().await.unwrap();
    let session = format!("{SESSION_COOKIE}={}", new_session(&key).unwrap());
    let owner = owner_header();
    let bearer = format!("Bearer {TOKEN}");
    let host = ("host", "127.0.0.1:3000");
    let same = ("origin", "http://127.0.0.1:3000");
    let by_session = [host, same, ("cookie", session.as_str())];
    let by_owner = [host, same, ("cookie", owner.as_str())];
    let by_bearer = [host, ("authorization", bearer.as_str())];
    let unauthorized = Some((
        401,
        Some("Bearer".to_string()),
        Some("no-store".to_string()),
        "{\"ok\":false,\"detail\":\"unauthorized\"}".to_string(),
    ));
    let owner_only = Some((
        403,
        None,
        Some("no-store".to_string()),
        format!("{{\"ok\":false,\"detail\":\"{OWNER_ONLY_DETAIL}\"}}"),
    ));
    assert_eq!(
        OWNER_ONLY_DETAIL,
        "this is done in the cohost app's window, on the machine cohost runs on"
    );

    // The gate: a session, a bearer or the owner session.
    assert_eq!(
        tier_answer(&app, Tier::Gate, &by_session, false).await,
        None
    );
    assert_eq!(tier_answer(&app, Tier::Gate, &by_bearer, false).await, None);
    assert_eq!(tier_answer(&app, Tier::Gate, &by_owner, true).await, None);
    assert_eq!(
        tier_answer(&app, Tier::Gate, &by_owner, false).await,
        unauthorized,
        "the owner cookie from a peer that is not local"
    );
    assert_eq!(
        tier_answer(&app, Tier::Gate, &[host, same], true).await,
        unauthorized
    );

    // `POST /access/token`'s tier: never a session cookie alone.
    assert_eq!(
        tier_answer(&app, Tier::Token, &by_session, true).await,
        unauthorized
    );
    assert_eq!(
        tier_answer(&app, Tier::Token, &by_bearer, false).await,
        None
    );
    assert_eq!(tier_answer(&app, Tier::Token, &by_owner, true).await, None);

    // The owner-only tier: an owner request alone, and 403 with no challenge for anything else, whatever it carries.
    assert_eq!(tier_answer(&app, Tier::Owner, &by_owner, true).await, None);
    let with_token = [
        host,
        same,
        ("cookie", owner.as_str()),
        ("authorization", bearer.as_str()),
    ];
    for (pairs, local) in [
        (&by_session[..], true),
        (&by_bearer[..], true),
        (&by_owner[..], false),
        (&with_token[..], true),
        (&[host, same][..], true),
        (&[host, ("authorization", "Bearer typo")][..], true),
    ] {
        assert_eq!(
            tier_answer(&app, Tier::Owner, pairs, local).await,
            owner_only,
            "{pairs:?} local={local}"
        );
    }
    // No bearer is checked for an owner-only route: a stopped checker, which fails every check, changes nothing there.
    app.gate.stop();
    assert_eq!(
        tier_answer(&app, Tier::Owner, &by_bearer, true).await,
        owner_only
    );
}

// @spec DASH-SHELL-OWN-002
#[test]
fn only_the_call_for_an_app_link_marks_a_nonce() {
    let links = UnlockLinks::new();
    let ordinary = links.issue().unwrap();
    let (timed, _) = links.issue_until().unwrap();
    let app = links.issue_app().unwrap();
    assert_eq!(app.len(), 43, "32 random bytes in base64url");
    assert!(url_safe(&app));
    assert_eq!(links.unused(), 3, "one table holds both kinds");
    assert_eq!(
        links.consume_if(Some(&ordinary), |_| true),
        Some(LinkKind::Ordinary)
    );
    assert_eq!(
        links.consume_if(Some(&timed), |_| true),
        Some(LinkKind::Ordinary)
    );
    // A refusal of the kind leaves a good nonce where it is; taking it uses it up.
    assert_eq!(links.consume_if(Some(&app), |k| k != LinkKind::App), None);
    assert_eq!(links.unused(), 1);
    assert_eq!(links.consume_if(Some(&app), |_| true), Some(LinkKind::App));
    assert_eq!(links.consume_if(Some(&app), |_| true), None, "single use");
}

// @spec DASH-SHELL-OWN-002
#[test]
fn an_app_links_nonce_follows_the_rules_of_every_nonce() {
    let now = Arc::new(AtomicI64::new(0));
    let clock = now.clone();
    let links =
        UnlockLinks::with_clock(Arc::new(move || clock.load(Ordering::SeqCst)), 600_000, 16);
    let late = links.issue_app().unwrap();
    now.store(600_001, Ordering::SeqCst);
    assert_eq!(links.consume_if(Some(&late), |_| true), None, "expired");
    assert_eq!(
        links.unused(),
        0,
        "an expired nonce is gone once it was tried"
    );
    let kept = links.issue_app().unwrap();
    now.fetch_add(600_000, Ordering::SeqCst);
    assert_eq!(
        links.consume_if(Some(&kept), |_| true),
        Some(LinkKind::App),
        "good at the last millisecond"
    );
    let first = links.issue_app().unwrap();
    for _ in 0..16 {
        links.issue().unwrap();
    }
    assert_eq!(
        links.consume_if(Some(&first), |_| true),
        None,
        "the oldest is dropped past 16, whatever its kind"
    );
    let revoked = links.issue_app().unwrap();
    links.revoke(&revoked);
    assert_eq!(links.consume_if(Some(&revoked), |_| true), None);
}

// @spec DASH-SHELL-OWN-003, DSRV-EMB-023
#[tokio::test]
async fn an_app_link_opened_from_the_machine_itself_sets_the_owner_cookie_and_the_session_cookie_as_well()
 {
    let w = normal().await;
    let n = w.app.links.issue_app().unwrap();
    let ok = get(w.port, &format!("/unlock?n={n}")).await;
    assert_eq!(ok.status, 303);
    assert_eq!(ok.header("location").as_deref(), Some("/"));
    assert_eq!(ok.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(ok.header("referrer-policy").as_deref(), Some("no-referrer"));
    assert!(ok.body.is_empty());
    let cookies = ok.all("set-cookie");
    assert_eq!(cookies.len(), 2, "{cookies:?}");
    let owner = value_of(&cookies, OWNER_COOKIE, OWNER_ATTRS).expect("the owner cookie");
    assert!(
        owner_session_valid(&owner_key(), Some(&owner)),
        "an owner session under the key the handler was built with"
    );
    let session = value_of(&cookies, SESSION_COOKIE, SESSION_ATTRS).expect("the session cookie");
    let key = w.app.gate.session_key().await.unwrap();
    assert!(session_valid(Some(&key), Some(&session)));
    for c in &cookies {
        assert!(!c.contains("Secure"), "{c}");
    }
    assert!(w.app.links.redeemed(&n));
    // Single use, like any link.
    let again = get(w.port, &format!("/unlock?n={n}")).await;
    assert_eq!(again.status, 400);
    assert_eq!(again.all("set-cookie"), Vec::<String>::new());
    // An ordinary link opened from the machine itself gives the session and never the owner cookie.
    let ordinary = w.app.links.issue().unwrap();
    let r = get(w.port, &format!("/unlock?n={ordinary}")).await;
    let cookies = r.all("set-cookie");
    assert_eq!(cookies.len(), 1, "{cookies:?}");
    assert!(cookies[0].starts_with("cohost_session="), "{cookies:?}");
}

// @spec DASH-SHELL-OWN-003, DSRV-EMB-023
#[tokio::test]
async fn an_app_link_gives_the_owner_cookie_alone_where_no_session_can_be_made_and_nothing_to_a_peer_that_is_not_local()
 {
    let dir = tempfile::tempdir().unwrap();
    let cell = SessionCell::default();
    let gate = Gate::for_recovery(dir.path().to_path_buf(), cell.clone(), owner_key());
    let links = UnlockLinks::new();

    // No session key (setup mode, or a recovery cause that cannot read it). A peer that is not local is answered the bad-link page
    // and the nonce is not consumed: the link still works on the machine itself.
    let n = links.issue_app().unwrap();
    let (status, cookies) = open_from(&gate, &links, &n, false).await;
    assert_eq!((status, cookies.len()), (400, 0));
    assert!(!links.redeemed(&n), "refused a cookie");
    assert_eq!(links.unused(), 1, "the nonce is not consumed");
    let (status, cookies) = open_from(&gate, &links, &n, true).await;
    assert_eq!(status, 303);
    assert_eq!(cookies.len(), 1, "the owner cookie alone: {cookies:?}");
    let owner = value_of(&cookies, OWNER_COOKIE, OWNER_ATTRS).unwrap();
    assert!(owner_session_valid(&owner_key(), Some(&owner)));
    assert!(links.redeemed(&n), "the owner cookie alone counts");
    assert_eq!(links.unused(), 0);

    // A mode that can make a session. A peer that is not local is answered as for an ordinary link: the session cookie, no owner
    // cookie, and the nonce is consumed.
    cell.set(Some(KEY));
    let n = links.issue_app().unwrap();
    let (status, cookies) = open_from(&gate, &links, &n, false).await;
    assert_eq!(status, 303);
    assert_eq!(cookies.len(), 1, "{cookies:?}");
    let session = value_of(&cookies, SESSION_COOKIE, SESSION_ATTRS).unwrap();
    assert!(session_valid(Some(&KEY), Some(&session)));
    assert!(links.redeemed(&n));
    assert_eq!(open_from(&gate, &links, &n, true).await.0, 400, "used");

    // An ordinary link gives no owner cookie to anyone, and where no session can be made it is used up and gives nothing.
    let n = links.issue().unwrap();
    let (_, cookies) = open_from(&gate, &links, &n, true).await;
    assert_eq!(cookies.len(), 1);
    assert!(cookies[0].starts_with("cohost_session="));
    cell.set(None);
    let n = links.issue().unwrap();
    assert_eq!(open_from(&gate, &links, &n, true).await, (400, vec![]));
    assert!(!links.redeemed(&n));
    assert_eq!(links.unused(), 0);
}

/// The cookies an app link opened over loopback leaves, as one `Cookie` header value, and the owner cookie alone.
async fn open_app_link(w: &World) -> (String, String) {
    let n = w.app.links.issue_app().unwrap();
    let r = get(w.port, &format!("/unlock?n={n}")).await;
    assert_eq!(r.status, 303);
    let pairs: Vec<String> = r
        .all("set-cookie")
        .iter()
        .map(|c| c.split(';').next().unwrap().to_string())
        .collect();
    let owner = pairs
        .iter()
        .find(|c| c.starts_with("cohost_owner="))
        .unwrap()
        .clone();
    (pairs.join("; "), owner)
}

// @spec DASH-SHELL-OWN-004, DASH-SRV-CTRL-011, DASH-SHELL-OWN-002, DASH-SHELL-UNL-006
#[tokio::test]
async fn an_owner_request_passes_the_gate_and_the_link_it_asks_the_route_for_is_an_ordinary_one() {
    let w = normal().await;
    let (_, owner) = open_app_link(&w).await;
    let origin = w.origin();
    // The owner cookie alone, with no session cookie and no token, passes the gate from this machine.
    let minted = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[("cookie", &owner), ("origin", &origin)],
        b"",
    )
    .await;
    assert_eq!(minted.status, 200, "{}", minted.text());
    assert_eq!(
        raw(w.port, "POST", "/unlock/link", &[("cookie", &owner)], b"")
            .await
            .status,
        401,
        "the owner cookie without an Origin does not count on a mutation"
    );
    assert_eq!(
        raw(
            w.port,
            "POST",
            "/unlock/link",
            &[
                ("cookie", &owner),
                ("origin", &origin),
                ("authorization", "Bearer typo")
            ],
            b"",
        )
        .await
        .status,
        401,
        "judged by the Authorization header alone"
    );
    assert_eq!(
        raw(
            w.port,
            "POST",
            "/unlock/link",
            &[("cookie", "cohost_owner=forged.value"), ("origin", &origin)],
            b"",
        )
        .await
        .status,
        401
    );
    // No route makes an app link: the link the owner asked for gives a session and no owner cookie, even opened from this machine.
    let v: serde_json::Value = serde_json::from_slice(&minted.body).unwrap();
    let path = v["url"]
        .as_str()
        .unwrap()
        .strip_prefix(&format!("http://127.0.0.1:{}", w.port))
        .unwrap()
        .to_string();
    let opened = get(w.port, &path).await;
    assert_eq!(opened.status, 303);
    let cookies = opened.all("set-cookie");
    assert_eq!(cookies.len(), 1, "{cookies:?}");
    assert!(cookies[0].starts_with("cohost_session="), "{cookies:?}");
    // Nothing a request carries makes one either: a header, a query parameter or a body.
    let bearer = format!("Bearer {TOKEN}");
    for (path, extra, body) in [
        ("/unlock/link?app=1", ("x-cohost-app", "1"), &b""[..]),
        (
            "/unlock/link?kind=app",
            ("x-app-link", "true"),
            b"{\"app\":true}",
        ),
    ] {
        let r = raw(
            w.port,
            "POST",
            path,
            &[("authorization", &bearer), extra],
            body,
        )
        .await;
        assert_eq!(r.status, 200);
        let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
        let p = v["url"]
            .as_str()
            .unwrap()
            .strip_prefix(&format!("http://127.0.0.1:{}", w.port))
            .unwrap()
            .to_string();
        let cookies = get(w.port, &p).await.all("set-cookie");
        assert_eq!(cookies.len(), 1, "{path}: {cookies:?}");
        assert!(cookies[0].starts_with("cohost_session="));
    }
}

// @spec DASH-SHELL-OWN-004
#[tokio::test]
async fn the_owner_cookie_is_nothing_on_the_lan_listener() {
    let w = normal().await;
    let (cookies, _) = open_app_link(&w).await;
    let lan = w.listeners.lan_addr.port();
    let host = format!("127.0.0.1:{lan}");
    // The one read both listeners serve that says who the request is: the full surface says the owner, the LAN listener does not.
    let full = raw(
        w.port,
        "GET",
        "/services/control",
        &[("cookie", &cookies)],
        b"",
    )
    .await;
    assert_eq!(
        full.text(),
        "{\"runtime\":\"compose\",\"advanced\":false,\"unlocked\":true,\"owner\":true}"
    );
    let r = raw(
        lan,
        "GET",
        "/services/control",
        &[("cookie", &cookies), ("host", &host)],
        b"",
    )
    .await;
    assert!(
        !r.text().contains("\"owner\":true"),
        "the LAN listener answered {} {}",
        r.status,
        r.text()
    );
}

// @spec DASH-SHELL-OWN-006
#[tokio::test]
async fn get_services_control_says_owner_true_for_an_owner_request_and_false_otherwise() {
    let w = normal().await;
    let (both, owner) = open_app_link(&w).await;
    let origin = w.origin();
    let control = |h: Vec<(&'static str, String)>| {
        let port = w.port;
        async move {
            let h: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let r = raw(port, "GET", "/services/control", &h, b"").await;
            assert_eq!(r.status, 200);
            assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
            r.text()
        }
    };
    let answer = |unlocked: bool, owner: bool| {
        format!(
            "{{\"runtime\":\"compose\",\"advanced\":false,\"unlocked\":{unlocked},\"owner\":{owner}}}"
        )
    };
    assert_eq!(control(vec![]).await, answer(false, false));
    assert_eq!(
        control(vec![("cookie", both.clone())]).await,
        answer(true, true)
    );
    assert_eq!(
        control(vec![("cookie", owner.clone())]).await,
        answer(false, true),
        "the owner session without a browser session"
    );
    assert_eq!(
        control(vec![("cookie", owner.clone()), ("origin", origin)]).await,
        answer(false, true)
    );
    assert_eq!(
        control(vec![
            ("cookie", owner.clone()),
            ("origin", "http://evil.example".into())
        ])
        .await,
        answer(false, false),
        "a foreign Origin"
    );
    assert_eq!(
        control(vec![
            ("cookie", owner.clone()),
            ("authorization", format!("Bearer {TOKEN}"))
        ])
        .await,
        answer(false, false),
        "a request that carries Authorization is no owner request"
    );
    assert_eq!(
        control(vec![("cookie", "cohost_owner=forged.value".into())]).await,
        answer(false, false)
    );
    let session = w.unlock().await;
    assert_eq!(
        control(vec![("cookie", session)]).await,
        answer(true, false),
        "a browser session is not the owner's"
    );
    // The answer carries nothing else about the owner session.
    let v: serde_json::Value =
        serde_json::from_str(&control(vec![("cookie", both)]).await).unwrap();
    let names: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(names, ["runtime", "advanced", "unlocked", "owner"]);
}

// @spec DASH-SHELL-UNL-006
#[tokio::test]
async fn post_unlock_link_answers_the_time_its_nonce_stops_being_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let now = Arc::new(AtomicI64::new(1_700_000_000_000));
    let clock = now.clone();
    let mut app = build_app(
        open_store(dir.path(), Some(TOKEN)),
        dir.path().join("ui"),
        dir.path().join("docs"),
    );
    app.links =
        UnlockLinks::with_clock(Arc::new(move || clock.load(Ordering::SeqCst)), 600_000, 16);
    let w = world_over(dir, Arc::new(app)).await;
    let r = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        b"",
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(
        v["expiresAt"],
        serde_json::json!(1_700_000_600_000_i64),
        "epoch milliseconds, ten minutes after the nonce was made"
    );
    let path = v["url"]
        .as_str()
        .unwrap()
        .strip_prefix(&format!("http://127.0.0.1:{}", w.port))
        .unwrap()
        .to_string();
    // The nonce is accepted up to that time and not after it.
    now.store(1_700_000_600_001, Ordering::SeqCst);
    assert_eq!(get(w.port, &path).await.status, 400, "past expiresAt");
    let r = raw(
        w.port,
        "POST",
        "/unlock/link",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        b"",
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    let at = v["expiresAt"].as_i64().unwrap();
    assert_eq!(at, 1_700_001_200_001);
    let path = v["url"]
        .as_str()
        .unwrap()
        .strip_prefix(&format!("http://127.0.0.1:{}", w.port))
        .unwrap()
        .to_string();
    now.store(at, Ordering::SeqCst);
    assert_eq!(
        get(w.port, &path).await.status,
        303,
        "still good at expiresAt"
    );
}

// @spec DASH-SHELL-UNL-004
#[test]
fn the_page_for_a_link_that_is_not_valid_names_the_apps_window_and_no_command_that_asks_for_a_link()
{
    assert!(BAD_LINK_PAGE.contains("in the cohost app's window"));
    assert!(BAD_LINK_PAGE.contains("a browser that is already unlocked"));
    assert!(BAD_LINK_PAGE.contains("\"Unlock another browser\""));
    assert!(BAD_LINK_PAGE.contains("start it again"));
    assert!(BAD_LINK_PAGE.contains("<a href=\"/\">"));
    assert!(!BAD_LINK_PAGE.contains("dashboard:unlock"));
}

// @spec DSRV-OWN-002
#[tokio::test]
async fn every_listener_attaches_the_sockets_two_addresses_to_each_request_and_no_header_changes_them()
 {
    use axum::extract::Request;
    let echo = axum::Router::new().fallback(|req: Request| async move {
        let s = req.extensions().get::<PeerSocket>().copied();
        match s {
            Some(s) => format!(
                "{} {} {} {}",
                s.remote.map(|a| a.ip().to_string()).unwrap_or_default(),
                s.local.map(|a| a.to_string()).unwrap_or_default(),
                s.lan,
                s.is_local()
            ),
            None => "none".to_string(),
        }
    });
    let listeners = start_listeners(ListenerOptions {
        router: echo,
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts: Timeouts::default(),
    })
    .await
    .unwrap();
    let (full, lan) = (listeners.full_addr, listeners.lan_addr);
    let r = get(full.port(), "/health").await;
    assert_eq!(r.text(), format!("127.0.0.1 {full} false true"));
    // A header that names another address changes nothing: the addresses are the socket's.
    let r = raw(
        full.port(),
        "GET",
        "/health",
        &[
            ("x-forwarded-for", "203.0.113.9"),
            ("forwarded", "for=203.0.113.9"),
            ("x-real-ip", "203.0.113.9"),
        ],
        b"",
    )
    .await;
    assert_eq!(r.text(), format!("127.0.0.1 {full} false true"));
    let r = raw(
        lan.port(),
        "GET",
        "/health",
        &[("host", &format!("127.0.0.1:{}", lan.port()))],
        b"",
    )
    .await;
    assert_eq!(
        r.text(),
        format!("127.0.0.1 {lan} true false"),
        "the LAN listener marks its requests, which are never the owner's"
    );
    listeners.stop().await;
}
