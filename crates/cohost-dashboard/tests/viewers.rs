//! The `/viewers` routes and the client that waits for memory's reply. Ported from `viewers.test.ts` (DASH-VIEWERS-001 to -009, -018,
//! -019, -024 to -027) with the rules of the crate (DSRV-RTE-007 to -011). Memory is a wrapper over the fake bus that answers each published
//! request through a closure, as the Node test's patched `publish` does.
mod common;
use cohost_bus::BusError;
use cohost_bus::transport::{EntryFields, EventStream, RawEntry};
use cohost_dashboard::access::{SESSION_COOKIE, new_session};
use cohost_dashboard::bus::{BoxFut, BusPort};
use cohost_dashboard::events::{Event, Json};
use cohost_dashboard::feed::{Feed, FeedOptions};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use cohost_dashboard::viewers::{REPLY_TIMEOUT, Viewers};
use common::fake_bus::FakeBus;
use common::*;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tracing::instrument::WithSubscriber;

type Answer = Box<dyn Fn(&Value) -> Option<Value> + Send + Sync>;

/// The fake bus plus a memory that answers each `memory.viewers.request` through `answer` (`None` stays silent).
struct Memory {
    inner: Arc<FakeBus>,
    viewers: OnceLock<Arc<Viewers>>,
    answer: Answer,
    /// How long a publish takes.
    delay: Duration,
}

impl BusPort for Memory {
    fn tail_avatar_frames(
        &self,
        h: cohost_dashboard::bus::FrameHandler,
    ) -> cohost_dashboard::bus::FrameStop {
        self.inner.tail_avatar_frames(h)
    }
    fn recent(&self, s: EventStream, n: usize) -> BoxFut<'_, Result<Vec<RawEntry>, BusError>> {
        self.inner.recent(s, n)
    }
    fn read(
        &self,
        s: EventStream,
        from: String,
        n: usize,
        block: u64,
    ) -> BoxFut<'_, Result<Option<Vec<RawEntry>>, BusError>> {
        self.inner.read(s, from, n, block)
    }
    fn append(&self, s: EventStream, f: EntryFields) -> BoxFut<'_, Result<String, BusError>> {
        Box::pin(async move {
            let sent = f.clone();
            tokio::time::sleep(self.delay).await;
            let id = self.inner.append(s, f).await?;
            if sent.r#type == "memory.viewers.request" {
                let req: Value =
                    serde_json::from_str(&sent.data.replace("\\ud800", "\u{fffd}")).unwrap();
                if let (Some(mut rep), Some(viewers)) = ((self.answer)(&req), self.viewers.get()) {
                    rep["id"] = req["id"].clone();
                    let viewers = viewers.clone();
                    tokio::spawn(async move { viewers.on_reply(&reply_event(&rep)) });
                }
            }
            Ok(id)
        })
    }
    fn put_upload(
        &self,
        id: String,
        bytes: Vec<u8>,
        ttl_ms: u64,
    ) -> BoxFut<'_, Result<(), BusError>> {
        self.inner.put_upload(id, bytes, ttl_ms)
    }
    fn close(&self) -> BoxFut<'_, ()> {
        self.inner.close()
    }
}

fn reply_event(data: &Value) -> Event {
    Event {
        id: "1-0".into(),
        event_type: "memory.viewers.reply".into(),
        ts: 1.0,
        source: "memory".into(),
        data: Json::parse(&data.to_string()).unwrap(),
    }
}

struct Site {
    l: Listeners,
    bus: Arc<FakeBus>,
    viewers: Arc<Viewers>,
    log: Arc<Capture>,
    app: Arc<routes::App>,
    _dir: tempfile::TempDir,
}

async fn site_with(
    timeout: Duration,
    answer: impl Fn(&Value) -> Option<Value> + Send + Sync + 'static,
) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let bus = FakeBus::new();
    let memory = Arc::new(Memory {
        inner: bus.clone(),
        viewers: OnceLock::new(),
        answer: Box::new(answer),
        delay: Duration::ZERO,
    });
    let viewers = Viewers::new(memory.clone(), timeout);
    memory.viewers.set(viewers.clone()).ok().unwrap();
    let mut app = build_app(
        open_store(dir.path(), Some(TOKEN)),
        dir.path().join("ui"),
        dir.path().join("docs"),
    );
    app.viewers = viewers.clone();
    let app = Arc::new(app);
    let (dispatch, log) = logged(dir.path());
    let l = start_listeners(ListenerOptions {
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
    Site {
        l,
        bus,
        viewers,
        log,
        app,
        _dir: dir,
    }
}

async fn site() -> Site {
    site_with(REPLY_TIMEOUT, |_| {
        Some(json!({"ok": true, "data": {"fine": true}}))
    })
    .await
}

impl Site {
    fn port(&self) -> u16 {
        self.l.full_addr.port()
    }

    /// A request with the control token as a bearer.
    async fn call(&self, method: &str, path: &str, body: Option<&str>) -> Resp {
        let auth = format!("Bearer {TOKEN}");
        raw(
            self.port(),
            method,
            path,
            &[("authorization", &auth)],
            body.unwrap_or("").as_bytes(),
        )
        .await
    }

    async fn call_with(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
        headers: &[(&str, &str)],
    ) -> Resp {
        raw(
            self.port(),
            method,
            path,
            headers,
            body.unwrap_or("").as_bytes(),
        )
        .await
    }

    /// The requests memory was sent, with their ids replaced by `"<id>"` after checking each is a non-empty text.
    fn requests(&self) -> Vec<Value> {
        self.bus
            .appended()
            .into_iter()
            .filter(|(_, f)| f.r#type == "memory.viewers.request")
            .map(|(stream, f)| {
                assert_eq!(stream, EventStream::Events);
                assert_eq!(f.source, "dashboard");
                let mut v: Value = serde_json::from_str(&f.data).unwrap();
                assert!(v["id"].as_str().is_some_and(|i| !i.is_empty()));
                v["id"] = json!("<id>");
                v
            })
            .collect()
    }

    fn failed_lines(&self) -> usize {
        self.log
            .entries()
            .iter()
            .filter(|e| e["msg"] == "request failed")
            .count()
    }
}

const TEXT: &str = "text/plain; charset=utf-8";

// @spec DASH-VIEWERS-001
#[tokio::test]
async fn get_viewers_publishes_a_list_request_with_q_and_answers_200_with_the_replys_data() {
    let s = site_with(REPLY_TIMEOUT, |_| {
        Some(json!({"ok": true, "data": {"viewers": [{"key": "1"}]}}))
    })
    .await;
    let r = s.call("GET", "/viewers?q=ali", None).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.text(), r#"{"viewers":[{"key":"1"}]}"#);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    s.call("GET", "/viewers", None).await;
    s.call("GET", "/viewers?q=", None).await;
    s.call("GET", "/viewers/?q=a%20b+c&q=x", None).await;
    s.call("GET", "/viewers?q=%E0%A4%A", None).await;
    assert_eq!(
        s.requests(),
        [
            json!({"id": "<id>", "op": "list", "query": "ali"}),
            json!({"id": "<id>", "op": "list"}),
            json!({"id": "<id>", "op": "list"}),
            json!({"id": "<id>", "op": "list", "query": "a b c"}),
            json!({"id": "<id>", "op": "list", "query": "\u{fffd}%A"}),
        ][..],
        "a trailing slash lists; an empty q is absent; the first q counts and the text decodes as a form does"
    );
}

// @spec DASH-VIEWERS-002, DASH-VIEWERS-024
#[tokio::test]
async fn get_viewers_key_publishes_a_get_with_the_decoded_key_and_a_bad_escape_names_no_viewer() {
    let s = site().await;
    assert_eq!(
        s.call("GET", "/viewers/Al%20ice%2F2", None).await.status,
        200
    );
    assert_eq!(
        s.requests(),
        [json!({"id": "<id>", "op": "get", "key": "Al ice/2"})]
    );
    for p in [
        "/viewers/%E0%A4%A",
        "/viewers/%",
        "/viewers/%FF",
        "/viewers/a%zz",
    ] {
        let r = s.call("GET", p, None).await;
        assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{p}");
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT), "{p}");
    }
    assert_eq!(s.requests().len(), 1);
}

// @spec DASH-VIEWERS-003
#[tokio::test]
async fn delete_note_publishes_the_note_id_and_the_optional_reason() {
    let s = site().await;
    let p = "/viewers/1/notes/42/delete";
    assert_eq!(
        s.call("POST", p, Some(r#"{"reason":"too personal"}"#))
            .await
            .status,
        200
    );
    assert_eq!(
        s.call("POST", "/viewers/1/notes/43/delete", Some(""))
            .await
            .status,
        200
    );
    let bad = s
        .call(
            "POST",
            "/viewers/1/notes/44/delete",
            Some(r#"{"reason":5}"#),
        )
        .await;
    assert_eq!(
        (bad.status, bad.text().as_str()),
        (400, "reason must be a string")
    );
    assert_eq!(bad.header("content-type").as_deref(), Some(TEXT));
    let null = s
        .call(
            "POST",
            "/viewers/1/notes/44/delete",
            Some(r#"{"reason":null}"#),
        )
        .await;
    assert_eq!(null.status, 400);
    assert_eq!(
        s.requests(),
        [
            json!({"id": "<id>", "op": "delete_note", "noteId": "42", "reason": "too personal"}),
            json!({"id": "<id>", "op": "delete_note", "noteId": "43"}),
        ]
    );
}

// @spec DASH-VIEWERS-004, DASH-VIEWERS-024
#[tokio::test]
async fn restore_publishes_the_decoded_id_and_a_malformed_escape_in_it_is_a_404_with_nothing_published()
 {
    let s = site().await;
    assert_eq!(
        s.call("POST", "/viewers/deletions/9/restore", None)
            .await
            .status,
        200
    );
    assert_eq!(
        s.call("POST", "/viewers/deletions/a%20b/restore", None)
            .await
            .status,
        200
    );
    for p in [
        "/viewers/deletions/%E0%A4%A/restore",
        "/viewers/deletions/%/restore",
        "/viewers/deletions/%FF/restore",
    ] {
        let r = s.call("POST", p, None).await;
        assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{p}");
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT), "{p}");
    }
    assert_eq!(
        s.requests(),
        [
            json!({"id": "<id>", "op": "restore", "deletionId": "9"}),
            json!({"id": "<id>", "op": "restore", "deletionId": "a b"}),
        ]
    );
}

// @spec DASH-VIEWERS-026
#[tokio::test]
async fn an_empty_deletion_id_is_published_as_it_is_and_memorys_not_found_is_the_answer() {
    let s = site_with(REPLY_TIMEOUT, |req| {
        Some(if req["deletionId"] == "" {
            json!({"ok": false, "error": "not_found", "detail": "no such deletion"})
        } else {
            json!({"ok": true, "data": {}})
        })
    })
    .await;
    let r = s.call("POST", "/viewers/deletions//restore", None).await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (
            404,
            r#"{"ok":false,"error":"not_found","detail":"no such deletion"}"#
        )
    );
    assert_eq!(
        s.requests(),
        [json!({"id": "<id>", "op": "restore", "deletionId": ""})]
    );
}

// @spec DASH-VIEWERS-005
#[tokio::test]
async fn clear_publishes_the_key_and_the_optional_reason() {
    let s = site().await;
    assert_eq!(
        s.call(
            "POST",
            "/viewers/Al%20ice/clear",
            Some(r#"{"reason":"reset"}"#)
        )
        .await
        .status,
        200
    );
    assert_eq!(
        s.call("POST", "/viewers/bob/clear", Some("{}"))
            .await
            .status,
        200
    );
    assert_eq!(
        s.requests(),
        [
            json!({"id": "<id>", "op": "clear", "key": "Al ice", "reason": "reset"}),
            json!({"id": "<id>", "op": "clear", "key": "bob"}),
        ]
    );
    // A key that does not decode or is empty names nobody.
    for p in ["/viewers/%zz/clear", "/viewers//clear"] {
        assert_eq!(s.call("POST", p, Some("{}")).await.status, 404, "{p}");
    }
    assert_eq!(s.requests().len(), 2);
}

// @spec DASH-VIEWERS-006
#[tokio::test]
async fn set_regular_publishes_for_a_non_blank_key_or_name_and_anything_else_is_a_400() {
    let s = site().await;
    let p = "/viewers/regular";
    assert_eq!(
        s.call("POST", p, Some(r#"{"key":"k1","regular":true}"#))
            .await
            .status,
        200
    );
    assert_eq!(
        s.call("POST", p, Some(r#"{"name":"Pat","regular":false}"#))
            .await
            .status,
        200
    );
    // JavaScript's blank: U+00A0 and U+FEFF are, U+0085 is not; a key wins over a name; a blank key falls back to a name.
    assert_eq!(
        s.call("POST", p, Some(r#"{"key":"\u0085","regular":true}"#))
            .await
            .status,
        200
    );
    assert_eq!(
        s.call("POST", p, Some(r#"{"key":"k","name":"n","regular":true}"#))
            .await
            .status,
        200
    );
    assert_eq!(
        s.call("POST", p, Some(r#"{"key":"  ","name":"n","regular":true}"#))
            .await
            .status,
        200
    );
    let want = [
        json!({"id": "<id>", "op": "set_regular", "key": "k1", "regular": true}),
        json!({"id": "<id>", "op": "set_regular", "name": "Pat", "regular": false}),
        json!({"id": "<id>", "op": "set_regular", "key": "\u{85}", "regular": true}),
        json!({"id": "<id>", "op": "set_regular", "key": "k", "regular": true}),
        json!({"id": "<id>", "op": "set_regular", "name": "n", "regular": true}),
    ];
    assert_eq!(s.requests(), want);
    for bad in [
        r#"{"regular":true}"#,
        r#"{"name":"   ","regular":true}"#,
        r#"{"key":"k","regular":"yes"}"#,
        r#"{"key":"k"}"#,
        r#"{"key":5,"regular":true}"#,
        r#"{"name":"","key":" ","regular":true}"#,
        r#"{"key":" ﻿","regular":true}"#,
    ] {
        let r = s.call("POST", p, Some(bad)).await;
        assert_eq!(r.status, 400, "{bad}");
        assert_eq!(r.text(), "body needs a boolean regular and a key or a name");
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    }
    assert_eq!(s.requests().len(), 5);
    // A lone surrogate in the key stays as JavaScript writes it.
    assert_eq!(
        s.call("POST", p, Some(r#"{"key":"\ud800x","regular":true}"#))
            .await
            .status,
        200
    );
    let sent = s.bus.appended();
    assert!(
        sent.last().unwrap().1.data.contains(r#""key":"\ud800x""#),
        "{}",
        sent.last().unwrap().1.data
    );
}

// @spec DASH-VIEWERS-006, DASH-VIEWERS-018, DSRV-RTE-004
#[tokio::test]
async fn the_published_data_is_the_schemas_text_with_the_id_first() {
    let s = site().await;
    s.call(
        "POST",
        "/viewers/regular",
        Some(r#"{"name":"Pat","key":"","regular":false}"#),
    )
    .await;
    s.call(
        "POST",
        "/viewers/links",
        Some(r#"{"name":"P","key":"k","discordId":"1"}"#),
    )
    .await;
    s.call(
        "POST",
        "/viewers/k/notes/7/delete",
        Some(r#"{"reason":"r"}"#),
    )
    .await;
    let texts: Vec<String> = s.bus.appended().into_iter().map(|(_, f)| f.data).collect();
    let tail = |t: &str| t[t.find(r#","op""#).unwrap()..].to_owned();
    assert!(texts[0].starts_with(r#"{"id":""#));
    assert_eq!(
        tail(&texts[0]),
        r#","op":"set_regular","regular":false,"name":"Pat"}"#
    );
    assert_eq!(
        tail(&texts[1]),
        r#","op":"link_discord","discordId":"1","key":"k"}"#
    );
    assert_eq!(
        tail(&texts[2]),
        r#","op":"delete_note","noteId":"7","reason":"r"}"#
    );
}

// @spec DASH-VIEWERS-018
#[tokio::test]
async fn links_publishes_link_discord_for_an_id_and_a_key_or_a_name() {
    let s = site().await;
    assert_eq!(
        s.call(
            "POST",
            "/viewers/links",
            Some(r#"{"discordId":"123","key":"k1"}"#)
        )
        .await
        .status,
        200
    );
    assert_eq!(
        s.call(
            "POST",
            "/viewers/links",
            Some(r#"{"discordId":"123","name":"Pat"}"#)
        )
        .await
        .status,
        200
    );
    assert_eq!(
        s.requests(),
        [
            json!({"id": "<id>", "op": "link_discord", "discordId": "123", "key": "k1"}),
            json!({"id": "<id>", "op": "link_discord", "discordId": "123", "name": "Pat"}),
        ]
    );
    for bad in [
        r#"{"discordId":"123"}"#,
        r#"{"key":"k"}"#,
        r#"{"discordId":" ","key":"k"}"#,
        r#"{"discordId":5,"key":"k"}"#,
        r#"{"discordId":"1","name":"  ","key":" "}"#,
    ] {
        let r = s.call("POST", "/viewers/links", Some(bad)).await;
        assert_eq!(r.status, 400, "{bad}");
        assert_eq!(r.text(), "body needs a discordId and a key or a name");
    }
    assert_eq!(s.requests().len(), 2);
}

// @spec DASH-VIEWERS-019
#[tokio::test]
async fn unlink_publishes_the_decoded_discord_id() {
    let s = site().await;
    assert_eq!(
        s.call("POST", "/viewers/links/12%2034/delete", None)
            .await
            .status,
        200
    );
    assert_eq!(
        s.requests(),
        [json!({"id": "<id>", "op": "unlink_discord", "discordId": "12 34"})]
    );
    assert_eq!(
        s.call("POST", "/viewers/links/%zz/delete", None)
            .await
            .status,
        404
    );
    assert_eq!(s.requests().len(), 1);
}

// @spec DASH-VIEWERS-007
#[tokio::test]
async fn every_viewers_route_for_any_method_needs_the_token_and_the_refusal_is_text_plain() {
    let s = site().await;
    let routes = [
        ("GET", "/viewers"),
        ("GET", "/viewers/"),
        ("GET", "/viewers/k"),
        ("POST", "/viewers/k/notes/1/delete"),
        ("POST", "/viewers/deletions/1/restore"),
        ("POST", "/viewers/k/clear"),
        ("POST", "/viewers/regular"),
        ("GET", "/viewers/unknown/route/shape"),
        ("DELETE", "/viewers/k"),
        ("PUT", "/viewers"),
        ("HEAD", "/viewers"),
        ("OPTIONS", "/viewers/x"),
    ];
    let wrong = format!("Bearer {TOKEN}x");
    for (m, p) in routes {
        for auth in [
            None,
            Some("Bearer wrong"),
            Some(wrong.as_str()),
            Some(TOKEN),
            Some("Basic abc"),
        ] {
            let h: Vec<(&str, &str)> = auth.map(|a| ("authorization", a)).into_iter().collect();
            let r = s
                .call_with(m, p, Some(r#"{"name":"x","regular":true}"#), &h)
                .await;
            assert_eq!(r.status, 401, "{m} {p} {auth:?}");
            assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
            assert_eq!(r.header("content-type").as_deref(), Some(TEXT), "{m} {p}");
            if m != "HEAD" {
                assert_eq!(r.text(), "unauthorized");
            }
        }
    }
    assert!(s.requests().is_empty());
    assert_eq!(s.call("GET", "/viewers", None).await.status, 200);
    // A path that only starts like /viewers is not this route's.
    let r = s.call_with("GET", "/viewersx", None, &[]).await;
    assert_eq!(
        (r.status, r.text().as_str(), r.header("content-type")),
        (404, "not found", None)
    );
}

// @spec DASH-VIEWERS-007
#[tokio::test]
async fn the_gates_busy_refusal_is_a_429_with_retry_after_as_text_plain() {
    let r = cohost_dashboard::viewers::refusal(true);
    assert_eq!(r.status(), 429);
    assert_eq!(r.headers()["content-type"], TEXT);
    assert_eq!(r.headers()["retry-after"], "1");
    assert!(r.headers().get("www-authenticate").is_none());
    let body = http_body_util::BodyExt::collect(r.into_body())
        .await
        .unwrap()
        .to_bytes();
    assert_eq!(
        &body[..],
        b"too many token checks are waiting; try again in a second"
    );
}

// @spec DASH-VIEWERS-007, DASH-SRV-CTRL-011
#[tokio::test]
async fn an_unlocked_browsers_cookie_opens_a_read_with_no_origin_or_its_own_and_a_write_with_its_own_origin_only()
 {
    let s = site().await;
    let key = s.app.gate.session_key().await.expect("a session key");
    let cookie = format!("{SESSION_COOKIE}={}", new_session(&key).unwrap());
    let origin = format!("http://127.0.0.1:{}", s.port());
    let c = [("cookie", cookie.as_str())];
    let same = [("cookie", cookie.as_str()), ("origin", origin.as_str())];
    let body = Some(r#"{"name":"x","regular":true}"#);
    assert_eq!(
        s.call_with("GET", "/viewers", None, &c).await.status,
        200,
        "a read with no Origin"
    );
    assert_eq!(
        s.call_with("GET", "/viewers/k", None, &same).await.status,
        200,
        "a read with its own Origin"
    );
    assert_eq!(
        s.call_with("POST", "/viewers/regular", body, &same)
            .await
            .status,
        200,
        "a write with its own Origin"
    );
    assert_eq!(s.requests().len(), 3);
    assert_eq!(
        s.call_with("POST", "/viewers/regular", body, &c)
            .await
            .status,
        401,
        "a write with no Origin"
    );
    let foreign = [
        ("cookie", cookie.as_str()),
        ("origin", "http://evil.example"),
    ];
    assert_eq!(
        s.call_with("GET", "/viewers", None, &foreign).await.status,
        401,
        "another origin"
    );
    let other = format!("{SESSION_COOKIE}={}", new_session(&[9u8; 32]).unwrap());
    assert_eq!(
        s.call_with("GET", "/viewers", None, &[("cookie", other.as_str())])
            .await
            .status,
        401,
        "another key"
    );
    let judged = [
        ("cookie", cookie.as_str()),
        ("authorization", "Bearer wrong"),
    ];
    assert_eq!(
        s.call_with("GET", "/viewers", None, &judged).await.status,
        401,
        "Authorization alone judges"
    );
    assert_eq!(s.requests().len(), 3);
}

// @spec DASH-VIEWERS-008
#[tokio::test]
async fn the_reply_maps_to_the_answer_with_the_defaults_of_each_missing_field() {
    let s = site_with(REPLY_TIMEOUT, |req| {
        Some(match (req["op"].as_str().unwrap(), req["key"].as_str()) {
            ("get", Some("zed")) => {
                json!({"ok": false, "error": "not_found", "detail": "no viewer zed"})
            }
            ("get", Some("bare")) => json!({"ok": false, "error": "not_found"}),
            ("get", Some("empty")) => json!({"ok": false, "error": "not_found", "detail": ""}),
            ("get", Some("nulldata")) => json!({"ok": true, "data": null}),
            ("get", _) => json!({"ok": true}),
            ("list", _) => json!({"ok": false, "error": "failed", "detail": "Error: db down"}),
            ("restore", _) => json!({"ok": false, "detail": "odd"}),
            _ => json!({"ok": false}),
        })
    })
    .await;
    let cases = [
        (
            "GET",
            "/viewers/zed",
            404,
            r#"{"ok":false,"error":"not_found","detail":"no viewer zed"}"#,
        ),
        (
            "GET",
            "/viewers/bare",
            404,
            r#"{"ok":false,"error":"not_found","detail":"not found"}"#,
        ),
        (
            "GET",
            "/viewers/empty",
            404,
            r#"{"ok":false,"error":"not_found","detail":""}"#,
        ),
        ("GET", "/viewers/nulldata", 200, "{}"),
        ("GET", "/viewers/nodata", 200, "{}"),
        (
            "GET",
            "/viewers",
            500,
            r#"{"ok":false,"error":"failed","detail":"Error: db down"}"#,
        ),
        (
            "POST",
            "/viewers/deletions/1/restore",
            500,
            r#"{"ok":false,"error":"failed","detail":"odd"}"#,
        ),
        (
            "POST",
            "/viewers/k/clear",
            500,
            r#"{"ok":false,"error":"failed","detail":"memory failed"}"#,
        ),
    ];
    for (m, p, status, body) in cases {
        let r = s.call(m, p, Some("{}")).await;
        assert_eq!((r.status, r.text().as_str()), (status, body), "{m} {p}");
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json"),
            "{p}"
        );
        assert_eq!(
            r.header("cache-control").as_deref(),
            Some("no-store"),
            "{p}"
        );
    }
    assert_eq!(s.viewers.pending(), 0);
}

// @spec DASH-VIEWERS-008, DSRV-RTE-008
#[tokio::test]
async fn no_reply_in_time_answers_504_and_a_late_or_foreign_reply_changes_nothing() {
    // A short wait on the real clock: a paused clock jumps over the gate's blocking store read to the client's own timeout. The exact
    // 3000 ms is held by the paused-clock test of the client below.
    let s = site_with(Duration::from_millis(80), |_| None).await;
    let r = s.call("GET", "/viewers", None).await;
    assert_eq!(r.status, 504);
    assert_eq!(r.text(), r#"{"ok":false,"detail":"memory did not answer"}"#);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(s.viewers.pending(), 0);
    let sent = s.bus.appended().len();
    let id = s.requests().len();
    assert_eq!(id, 1);
    let late = s.bus.appended()[0].1.data.clone();
    let late_id = serde_json::from_str::<Value>(&late).unwrap()["id"].clone();
    // The late reply names the request that timed out; nothing waits for it, so it is dropped: no panic, no entry, nothing sent.
    s.viewers.on_reply(&reply_event(
        &json!({"id": late_id, "ok": true, "data": {"late": true}}),
    ));
    s.viewers
        .on_reply(&reply_event(&json!({"id": "foreign", "ok": true})));
    assert_eq!(s.viewers.pending(), 0);
    assert_eq!(s.bus.appended().len(), sent, "nothing was sent");
}

// @spec DSRV-RTE-008
#[tokio::test(start_paused = true)]
async fn the_wait_is_3000_ms_from_before_the_publish_not_a_millisecond_less_and_not_more() {
    let bus = FakeBus::new();
    let viewers = Viewers::new(bus.clone(), REPLY_TIMEOUT);
    let v = viewers.clone();
    let task =
        tokio::spawn(async move { v.request(Json::parse(r#"{"op":"list"}"#).unwrap()).await });
    tokio::time::sleep(Duration::from_millis(2999)).await;
    assert!(!task.is_finished(), "still waiting at 2999 ms");
    assert_eq!(viewers.pending(), 1);
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert!(task.await.unwrap().unwrap().is_none(), "no reply: None");
    assert_eq!(viewers.pending(), 0);

    // A publish that takes longer than the wait: the time is up when it ends, and the answer is none.
    let slow = Arc::new(Memory {
        inner: FakeBus::new(),
        viewers: OnceLock::new(),
        answer: Box::new(|_| None),
        delay: Duration::from_millis(100),
    });
    let viewers = Viewers::new(slow, Duration::from_millis(50));
    let began = tokio::time::Instant::now();
    let reply = viewers
        .request(Json::parse(r#"{"op":"list"}"#).unwrap())
        .await;
    assert!(reply.unwrap().is_none());
    assert_eq!(began.elapsed(), Duration::from_millis(100));
    assert_eq!(viewers.pending(), 0);
}

// @spec DSRV-RTE-007
#[tokio::test]
async fn a_reply_is_matched_by_id_a_stray_one_is_dropped_and_the_entry_goes_when_the_request_ends()
{
    let bus = FakeBus::new();
    let viewers = Viewers::new(bus.clone(), Duration::from_secs(30));
    let (a, b) = {
        let (va, vb) = (viewers.clone(), viewers.clone());
        (
            tokio::spawn(async move {
                va.request(Json::parse(r#"{"op":"get","key":"a"}"#).unwrap())
                    .await
            }),
            tokio::spawn(async move {
                vb.request(Json::parse(r#"{"op":"get","key":"b"}"#).unwrap())
                    .await
            }),
        )
    };
    for _ in 0..1000 {
        if bus.appended().len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(bus.appended().len(), 2, "both requests were published");
    let id_of = |key: &str| {
        let sent = bus.appended();
        let v = sent
            .iter()
            .map(|(_, f)| serde_json::from_str::<Value>(&f.data).unwrap())
            .find(|v| v["key"] == key)
            .unwrap();
        v["id"].as_str().unwrap().to_owned()
    };
    let (ia, ib) = (id_of("a"), id_of("b"));
    assert_ne!(ia, ib);
    assert_eq!(ia.len(), 36, "a version 4 UUID: {ia}");
    assert_eq!(ia.as_bytes()[14], b'4');
    assert_eq!(viewers.pending(), 2);
    viewers.on_reply(&reply_event(
        &json!({"id": "unknown", "ok": true, "data": "stray"}),
    ));
    viewers.on_reply(&reply_event(
        &json!({"id": ib, "ok": true, "data": "for b"}),
    ));
    viewers.on_reply(&reply_event(
        &json!({"id": ia, "ok": true, "data": "for a"}),
    ));
    viewers.on_reply(&reply_event(
        &json!({"id": ia, "ok": true, "data": "again"}),
    ));
    let (ra, rb) = (
        a.await.unwrap().unwrap().unwrap(),
        b.await.unwrap().unwrap().unwrap(),
    );
    assert_eq!(ra.data.unwrap().stringify(), r#""for a""#);
    assert_eq!(rb.data.unwrap().stringify(), r#""for b""#);
    assert_eq!(viewers.pending(), 0);
    viewers.on_reply(&reply_event(&json!({"id": ia, "ok": true})));
    assert_eq!(
        viewers.pending(),
        0,
        "a reply nobody waits for leaves no entry"
    );
}

// @spec DSRV-RTE-007
#[tokio::test]
async fn a_request_whose_client_goes_away_or_whose_publish_fails_leaves_nothing_pending() {
    let s = site_with(Duration::from_secs(30), |_| None).await;
    // The client gives up while the request waits.
    let port = s.port();
    let auth = format!("Bearer {TOKEN}");
    let mut t = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let head =
        format!("GET /viewers HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: {auth}\r\n\r\n");
    tokio::io::AsyncWriteExt::write_all(&mut t, head.as_bytes())
        .await
        .unwrap();
    for _ in 0..500 {
        if s.viewers.pending() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(s.viewers.pending(), 1, "the request is waiting");
    drop(t);
    for _ in 0..500 {
        if s.viewers.pending() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(s.viewers.pending(), 0, "the entry went with its client");
}

// @spec DASH-VIEWERS-008, DSRV-RTE-007, DSRV-RTE-013
#[tokio::test]
async fn a_publish_failure_is_a_500_with_a_request_failed_line_and_leaves_nothing_pending() {
    let s = site().await;
    s.bus.set_fail_append(true);
    let r = s.call("GET", "/viewers", None).await;
    assert_eq!(r.status, 500);
    assert_eq!(r.text(), "Error: connect ECONNREFUSED 127.0.0.1:1");
    assert_eq!(r.header("content-type"), None);
    assert_eq!(s.failed_lines(), 1, "{}", s.log.text());
    assert_eq!(s.viewers.pending(), 0);
    s.bus.set_fail_append(false);
    assert_eq!(s.call("GET", "/viewers", None).await.status, 200);
}

// @spec DASH-VIEWERS-009, DSRV-RTE-010
#[tokio::test]
async fn a_post_body_over_64_kib_is_413_and_one_that_is_not_a_json_object_is_400_publishing_nothing()
 {
    let s = site().await;
    let big = "x".repeat(65 * 1024);
    let r = s.call("POST", "/viewers/regular", Some(&big)).await;
    assert_eq!((r.status, r.text().as_str()), (413, "body too large"));
    assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    for bad in ["{nope", "[1]", "null", "7", "\"s\"", "\u{feff}{}", "{} x"] {
        let r = s.call("POST", "/viewers/k/clear", Some(bad)).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (400, "body must be a JSON object"),
            "{bad:?}"
        );
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    }
    let deep = format!("{{\"a\":{}{}}}", "[".repeat(600), "]".repeat(600));
    let r = s.call("POST", "/viewers/k/clear", Some(&deep)).await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (400, "body must be a JSON object"),
        "nested past 512 levels"
    );
    assert!(s.requests().is_empty());
    for blank in ["", "  \n", "\u{feff}", "\u{a0}\u{2028}"] {
        assert_eq!(
            s.call("POST", "/viewers/k/clear", Some(blank)).await.status,
            200,
            "{blank:?}"
        );
    }
    assert_eq!(s.requests().len(), 4);
    let not_utf8 = raw(
        s.port(),
        "POST",
        "/viewers/k/clear",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        &[0xff, 0xfe],
    )
    .await;
    assert_eq!(not_utf8.status, 400);
    assert!(not_utf8.text().contains("not valid UTF-8"));
}

// @spec DASH-VIEWERS-009, DASH-VIEWERS-024
#[tokio::test]
async fn the_body_and_its_reason_are_checked_before_the_path_so_an_unknown_post_path_is_400_or_404_by_its_body()
 {
    let s = site().await;
    let r = s.call("POST", "/viewers/a/b/c/d/e", Some("{nope")).await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (400, "body must be a JSON object")
    );
    let r = s
        .call("POST", "/viewers/a/b/c/d/e", Some(r#"{"reason":1}"#))
        .await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (400, "reason must be a string")
    );
    let r = s
        .call("POST", "/viewers", Some(&"x".repeat(65 * 1024)))
        .await;
    assert_eq!(r.status, 413);
    let r = s.call("POST", "/viewers/a/b/c/d/e", Some("{}")).await;
    assert_eq!((r.status, r.text().as_str()), (404, "not found"));
    assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    assert!(s.requests().is_empty());
}

// @spec DASH-VIEWERS-024, DASH-VIEWERS-025
#[tokio::test]
async fn an_unknown_path_or_method_is_404_not_found_after_the_gate_and_the_lan_listener_never_answers()
 {
    let s = site().await;
    for (m, p) in [
        ("DELETE", "/viewers/k"),
        ("PUT", "/viewers/k"),
        ("HEAD", "/viewers"),
        ("OPTIONS", "/viewers"),
        ("GET", "/viewers/a/b/c/d/e"),
        ("GET", "/viewers/a/b"),
        ("POST", "/viewers"),
        ("POST", "/viewers/"),
        ("POST", "/viewers/k"),
        ("POST", "/viewers/k/notes/1"),
        ("POST", "/viewers/links/x"),
        ("POST", "/viewers/deletions/1"),
        ("POST", "/viewers/regular/x"),
        ("POST", "/viewers/k/notes//delete"),
        ("POST", "/viewers/links//delete"),
    ] {
        let r = s.call(m, p, Some("{}")).await;
        assert_eq!(r.status, 404, "{m} {p}");
        if m != "HEAD" {
            assert_eq!(r.text(), "not found", "{m} {p}");
            assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
        }
    }
    assert!(s.requests().is_empty());
    let auth = format!("Bearer {TOKEN}");
    let lan = raw(
        s.l.lan_addr.port(),
        "GET",
        "/viewers",
        &[("authorization", &auth), ("host", "127.0.0.1")],
        b"",
    )
    .await;
    assert_eq!((lan.status, lan.text().as_str()), (404, "not found"));
    assert!(s.requests().is_empty());
}

// @spec DASH-VIEWERS-025
#[tokio::test]
async fn the_lan_listener_answers_404_to_every_viewers_request_that_passes_its_rules_and_refuses_the_rest_first()
 {
    let s = site().await;
    let lan = s.l.lan_addr.port();
    let auth = format!("Bearer {TOKEN}");
    for headers in [vec![], vec![("authorization", auth.as_str())]] {
        for (m, p) in [
            ("GET", "/viewers"),
            ("GET", "/viewers/k"),
            ("POST", "/viewers/regular"),
            ("POST", "/viewers/k/clear"),
            ("DELETE", "/viewers/k"),
        ] {
            let mut h = headers.clone();
            h.push(("host", "127.0.0.1"));
            let r = raw(lan, m, p, &h, b"{}").await;
            assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{m} {p}");
        }
    }
    let r = raw(lan, "GET", "/viewers", &[("host", "evil.example")], b"").await;
    assert_eq!(r.status, 403, "a bad Host is refused before the path");
    let r = raw(
        lan,
        "POST",
        "/viewers/k/clear",
        &[("host", "127.0.0.1"), ("origin", "http://evil.example")],
        b"{}",
    )
    .await;
    assert_eq!(
        r.status, 403,
        "a foreign Origin on a POST is refused before the path"
    );
    assert!(s.requests().is_empty());
}

// @spec DSRV-RTE-009
#[tokio::test(start_paused = true)]
async fn the_feeds_viewers_reply_hook_resolves_a_waiting_request_and_the_reply_stays_off_the_sockets()
 {
    let bus = FakeBus::new();
    let viewers = Viewers::new(bus.clone(), REPLY_TIMEOUT);
    let mut options = FeedOptions::new(bus.clone());
    options.hooks.viewers_reply = Some(viewers.hook());
    let feed = Feed::new(options);
    feed.start().await;
    for _ in 0..1000 {
        if bus.reads().len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let v = viewers.clone();
    let task =
        tokio::spawn(async move { v.request(Json::parse(r#"{"op":"list"}"#).unwrap()).await });
    for _ in 0..1000 {
        if !bus.appended().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(!bus.appended().is_empty(), "the request was published");
    let id = serde_json::from_str::<Value>(&bus.appended()[0].1.data).unwrap()["id"].clone();
    bus.event(
        "memory.viewers.reply",
        &json!({"id": id, "ok": true, "data": {"viewers": []}}).to_string(),
    );
    let reply = task.await.unwrap().unwrap().expect("the reply");
    assert!(reply.ok);
    assert_eq!(reply.data.unwrap().stringify(), r#"{"viewers":[]}"#);
    assert_eq!(viewers.pending(), 0);
    feed.stop();
}

// @spec DASH-VIEWERS-009, DASH-VIEWERS-027
#[tokio::test]
async fn a_body_that_fails_midway_is_400_body_must_be_a_json_object_and_logs_nothing() {
    let s = site().await;
    let port = s.port();
    let mut t = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    // Declares 100 bytes, sends 10 and ends its side: the body stream fails.
    let head = format!(
        "POST /viewers/k/clear HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{{\"reason\":"
    );
    tokio::io::AsyncWriteExt::write_all(&mut t, head.as_bytes())
        .await
        .unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut t).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::io::AsyncReadExt::read_to_end(&mut t, &mut buf),
    )
    .await;
    let r = parse_response(&buf);
    assert_eq!(
        (r.status, r.text().as_str()),
        (400, "body must be a JSON object")
    );
    assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    assert_eq!(s.failed_lines(), 0, "{}", s.log.text());
    assert!(s.requests().is_empty());
}

// @spec DASH-VIEWERS-007
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_wrong_bearers_at_once_on_a_viewers_route_are_answered_401_or_429_as_text_plain_with_retry_after()
 {
    let s = site().await;
    let mut storm = tokio::task::JoinSet::new();
    for i in 0..10 {
        let port = s.port();
        storm.spawn(async move {
            let bearer = format!("Bearer wrong-bearer-{i}");
            raw(port, "GET", "/viewers", &[("authorization", &bearer)], b"").await
        });
    }
    let mut statuses = Vec::new();
    while let Some(r) = storm.join_next().await {
        let r = r.unwrap();
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
        match r.status {
            401 => {
                assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
                assert_eq!(r.text(), "unauthorized");
            }
            429 => {
                assert_eq!(r.header("retry-after").as_deref(), Some("1"));
                assert_eq!(r.header("www-authenticate"), None);
                assert_eq!(
                    r.text(),
                    "too many token checks are waiting; try again in a second"
                );
            }
            other => panic!("a wrong bearer was answered {other}"),
        }
        statuses.push(r.status);
    }
    assert!(statuses.contains(&401), "some checks ran: {statuses:?}");
    assert!(
        statuses.contains(&429),
        "the rest were refused: {statuses:?}"
    );
    assert!(s.requests().is_empty());
}
