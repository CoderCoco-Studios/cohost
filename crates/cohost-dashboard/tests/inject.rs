//! `POST /inject/text`, `/inject/event`, `/inject/image` and `/inject/audio`, ported from `inject.test.ts`, `inject-event.test.ts`,
//! `inject-connector.test.ts` and `uploads.test.ts` (DASH-SRV-INJ-001 to -006, -008 to -012, DASH-SRV-UPL-001, -003, MOD-TEST-002 to
//! -006) with the rules of the crate (DSRV-RTE-001, -013, -019 to -025, DSRV-EVT-003, DSRV-HTTP-008, DSRV-JS-001, -002). The not-running
//! refusal reads the feed's `services` list, so a site starts its feed over a fake bus that already holds the heartbeats of the units a
//! test needs.
mod common;
use cohost_bus::transport::EventStream;
use cohost_dashboard::bus::BusPort;
use cohost_dashboard::feed::{Feed, FeedOptions};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use cohost_dashboard::uploads::Uploads;
use common::fake_bus::FakeBus;
use common::*;
use serde_json::{Value, json};
use std::sync::Arc;
use tracing::instrument::WithSubscriber;

const TEXT: &str = "text/plain; charset=utf-8";

struct Site {
    l: Listeners,
    bus: Arc<FakeBus>,
    log: Arc<Capture>,
    _dir: tempfile::TempDir,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// Every unit a test posts to, heartbeating `ready`.
const ALL: &[&str] = &[
    "chat",
    "tools",
    "salience",
    "affect",
    "memory",
    "cortex",
    "voice",
    "avatar",
    "eyes",
    "ears",
    "connector-discord",
];

async fn site() -> Site {
    site_with(&ALL.iter().map(|u| (*u, "ready")).collect::<Vec<_>>()).await
}

/// A site whose feed has been seeded with one heartbeat for each `(unit, state)`; a unit not listed has none, so it is `unknown`.
async fn site_with(beats: &[(&str, &str)]) -> Site {
    site_limited(beats, Uploads::default()).await
}

/// `site_with` and the upload limits the app holds.
async fn site_limited(beats: &[(&str, &str)], uploads: Uploads) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let bus = FakeBus::new();
    for (unit, state) in beats {
        bus.heartbeat(unit, state, 1, now_ms());
    }
    let mut app = build_app(
        open_store(dir.path(), Some(TOKEN)),
        dir.path().join("ui"),
        dir.path().join("docs"),
    );
    app.bus = bus.clone();
    app.uploads = uploads;
    app.feed = Feed::new(FeedOptions::new(bus.clone()));
    app.feed.start().await;
    let app = Arc::new(app);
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
    Site {
        l,
        bus,
        log,
        _dir: dir,
    }
}

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

impl Site {
    fn port(&self) -> u16 {
        self.l.full_addr.port()
    }

    fn lan(&self) -> u16 {
        self.l.lan_addr.port()
    }

    async fn post_bytes(&self, path: &str, body: &[u8]) -> Resp {
        let auth = bearer();
        raw(self.port(), "POST", path, &[("authorization", &auth)], body).await
    }

    async fn post(&self, path: &str, body: &str) -> Resp {
        self.post_bytes(path, body.as_bytes()).await
    }

    /// A POST of raw bytes with the bearer token and, when given, a content type.
    async fn bin(&self, path: &str, body: &[u8], content_type: Option<&str>) -> Resp {
        let auth = bearer();
        let mut headers = vec![("authorization", auth.as_str())];
        if let Some(t) = content_type {
            headers.push(("content-type", t));
        }
        raw(self.port(), "POST", path, &headers, body).await
    }

    /// The raw bytes of a request with the bearer token, no `connection` header and whatever `framing` and `body` say, answered by the
    /// bytes the server sends until it closes the connection.
    async fn exchange(&self, path: &str, content_type: &str, framing: &str, body: &[u8]) -> Resp {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nauthorization: {}\r\ncontent-type: {content_type}\r\n{framing}\r\n\r\n",
            self.port(),
            bearer()
        );
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", self.port()))
            .await
            .unwrap();
        s.write_all(head.as_bytes()).await.unwrap();
        s.write_all(body).await.unwrap();
        let mut buf = Vec::new();
        tokio::time::timeout(std::time::Duration::from_secs(20), s.read_to_end(&mut buf))
            .await
            .expect("the server closed the connection")
            .unwrap();
        parse_response(&buf)
    }

    async fn text(&self, body: &Value) -> Resp {
        self.post("/inject/text", &body.to_string()).await
    }

    async fn event(&self, body: &Value) -> Resp {
        self.post("/inject/event", &body.to_string()).await
    }

    /// The `(type, data text)` of every entry appended to the events stream, in order.
    fn entries(&self) -> Vec<(String, String)> {
        self.bus
            .appended()
            .into_iter()
            .filter(|(s, _)| *s == EventStream::Events)
            .map(|(_, f)| {
                assert_eq!(f.source, "dashboard");
                assert!(f.ts.parse::<u64>().is_ok());
                (f.r#type, f.data)
            })
            .collect()
    }

    /// The data of each entry of `event_type`, parsed.
    fn of(&self, event_type: &str) -> Vec<Value> {
        self.entries()
            .into_iter()
            .filter(|(t, _)| t == event_type)
            .map(|(_, d)| serde_json::from_str(&d).unwrap())
            .collect()
    }

    /// The id the bus gave the newest entry of the events stream.
    async fn newest_id(&self) -> String {
        self.bus
            .recent(EventStream::Events, 1)
            .await
            .unwrap()
            .pop()
            .unwrap()
            .id
    }

    fn failed_lines(&self) -> usize {
        self.log
            .entries()
            .iter()
            .filter(|e| e["msg"] == "request failed")
            .count()
    }
}

fn id_of(r: &Resp) -> String {
    let v: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(v.as_object().unwrap().len(), 1, "{v}");
    v["id"].as_str().unwrap().to_string()
}

fn is_uuid_v4(id: &str) -> bool {
    let b = id.as_bytes();
    id.len() == 36
        && [8, 13, 18, 23].iter().all(|i| b[*i] == b'-')
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
        && id.chars().enumerate().all(|(i, c)| {
            [8, 13, 18, 23].contains(&i) || c.is_ascii_hexdigit() && !c.is_uppercase()
        })
}

fn accepted(r: &Resp) {
    assert_eq!(r.status, 202, "{}", r.text());
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
}

// ------------------------------------------------------------------------------------------------------- the gate and the cap

// @spec MOD-TEST-004, DSRV-RTE-019
#[tokio::test]
async fn both_routes_need_the_bearer_token_and_answer_a_plain_401_before_the_body_is_read() {
    let s = site().await;
    for path in ["/inject/text", "/inject/event"] {
        for auth in [
            None,
            Some("Bearer wrong"),
            Some("Basic abc"),
            Some("Bearer "),
        ] {
            let mut headers = vec![];
            if let Some(a) = auth {
                headers.push(("authorization", a));
            }
            let r = raw(s.port(), "POST", path, &headers, b"{nope").await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (401, "unauthorized"),
                "{path} {auth:?}"
            );
            assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
            assert_eq!(r.header("content-type"), None);
        }
    }
    let ok = s
        .event(&json!({"unit": "salience", "type": "chat.message", "data": {"platform": "twitch", "user": "a", "text": "hi"}}))
        .await;
    accepted(&ok);
    assert_eq!(s.entries().len(), 1, "only the accepted request published");
}

// @spec DASH-SRV-INJ-001, MOD-TEST-004, DSRV-RTE-019, DSRV-HTTP-008
#[tokio::test]
async fn a_body_over_64_kib_is_413_as_text_plain_with_the_connection_closed_and_nothing_is_published()
 {
    let s = site().await;
    let big = "x".repeat(64 * 1024 + 1);
    for path in ["/inject/text", "/inject/event"] {
        let r = s.post(path, &big).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (413, "body too large"),
            "{path}"
        );
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT), "{path}");
        assert_eq!(r.header("connection").as_deref(), Some("close"), "{path}");
    }
    let at_the_cap = format!(
        r#"{{"level":"bus","text":"{}"}}"#,
        "x".repeat(64 * 1024 - 25)
    );
    assert_eq!(at_the_cap.len(), 64 * 1024);
    accepted(&s.post("/inject/text", &at_the_cap).await);
    assert_eq!(s.entries().len(), 1);
}

// @spec DSRV-RTE-019
#[tokio::test]
async fn a_body_that_is_not_utf_8_is_the_400_of_the_error_rule_and_a_body_that_is_no_object_is_400_with_its_text()
 {
    let s = site().await;
    for path in ["/inject/text", "/inject/event"] {
        let r = s.post_bytes(path, &[b'{', 0xff, b'}']).await;
        assert_eq!(r.status, 400, "{path}");
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(
            r.text(),
            r#"{"ok":false,"issues":[{"path":"","message":"the body is not valid UTF-8"}]}"#
        );
        for (body, text) in [
            ("not json", "body must be JSON"),
            ("", "body must be JSON"),
            ("\u{feff}{}", "body must be JSON"),
            ("[1]", "body must be a JSON object"),
            ("null", "body must be a JSON object"),
            ("7", "body must be a JSON object"),
            ("\"s\"", "body must be a JSON object"),
        ] {
            let r = s.post(path, body).await;
            assert_eq!((r.status, r.text().as_str()), (400, text), "{path} {body}");
            assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
        }
    }
    assert!(s.entries().is_empty());
}

// -------------------------------------------------------------------------------------------------------------- text, refused

/// Sends each body to `/inject/text` and expects a 400 with the text, as `text/plain; charset=utf-8`, and nothing published.
async fn text_refused(s: &Site, cases: &[(Value, &str)]) {
    for (body, text) in cases {
        let r = s.text(body).await;
        assert_eq!((r.status, r.text().as_str()), (400, *text), "{body}");
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT), "{body}");
    }
    assert!(s.entries().is_empty(), "nothing is published");
}

const LEVEL: &str = "level must be 'service' or 'bus'";
const AS: &str = "as must be chat, speech, vision or tool";
const BLANK: &str = "text must be a non-blank string";
const SOURCE_ONLY: &str = "source is only for level: bus, as: speech";
const SOURCE_TAG: &str = "source must match [a-z][a-z0-9-]{0,31}";

// @spec DASH-SRV-INJ-001, DSRV-RTE-019
#[tokio::test]
async fn the_text_checks_run_in_the_order_inject_ts_makes_them_with_its_texts() {
    let s = site().await;
    text_refused(
        &s,
        &[
            (json!({}), LEVEL),
            (json!({"level": null, "text": "x"}), LEVEL),
            (json!({"level": "nope", "text": "x"}), LEVEL),
            (json!({"level": "Bus", "text": "x"}), LEVEL),
            (json!({"level": "x", "as": "y", "text": " "}), LEVEL),
            (json!({"level": "bus", "as": "weird", "text": "x"}), AS),
            (json!({"level": "bus", "as": 3, "text": "x"}), AS),
            (json!({"level": "bus", "as": "", "text": "x"}), AS),
            (json!({"level": "bus", "as": "weird", "text": " "}), AS),
            (
                json!({"level": "bus", "as": "tool", "text": " "}),
                "as: tool is for level: service only",
            ),
            (json!({"level": "bus"}), BLANK),
            (json!({"level": "bus", "text": 5}), BLANK),
            (json!({"level": "bus", "text": null}), BLANK),
            (json!({"level": "bus", "text": "   "}), BLANK),
            (
                json!({"level": "bus", "text": " \u{a0}\u{feff}\u{2028}\u{3000}\t\n"}),
                BLANK,
            ),
            (json!({"level": "bus", "text": " ", "remember": "x"}), BLANK),
            (
                json!({"level": "bus", "text": "x", "remember": "yes"}),
                "remember must be a boolean",
            ),
            (
                json!({"level": "bus", "text": "x", "remember": null}),
                "remember must be a boolean",
            ),
            (
                json!({"level": "bus", "text": "x", "remember": 1}),
                "remember must be a boolean",
            ),
            (
                json!({"level": "bus", "text": "x", "remember": "x", "user": 5}),
                "remember must be a boolean",
            ),
            (
                json!({"level": "bus", "text": "x", "user": 5}),
                "user must be a string",
            ),
            (
                json!({"level": "bus", "text": "x", "user": null}),
                "user must be a string",
            ),
            (
                json!({"level": "bus", "text": "x", "user": 5, "platform": "irc"}),
                "user must be a string",
            ),
            (
                json!({"level": "bus", "text": "x", "platform": "irc"}),
                "platform must be twitch, youtube or discord",
            ),
            (
                json!({"level": "bus", "text": "x", "platform": null}),
                "platform must be twitch, youtube or discord",
            ),
            (
                json!({"level": "bus", "text": "x", "platform": 3}),
                "platform must be twitch, youtube or discord",
            ),
            (
                json!({"level": "bus", "text": "x", "platform": "Twitch"}),
                "platform must be twitch, youtube or discord",
            ),
            (
                json!({"level": "bus", "text": "x", "isMod": "x", "isSub": 1}),
                "isMod must be a boolean",
            ),
            (
                json!({"level": "bus", "text": "x", "isMod": null}),
                "isMod must be a boolean",
            ),
            (
                json!({"level": "bus", "text": "x", "isSub": 1}),
                "isSub must be a boolean",
            ),
            (
                json!({"level": "service", "as": "speech", "text": "x"}),
                "service-level text injection supports only as: chat or tool; use level: bus for speech/vision",
            ),
            (
                json!({"level": "service", "as": "vision", "text": "x"}),
                "service-level text injection supports only as: chat or tool; use level: bus for speech/vision",
            ),
            (
                json!({"level": "service", "as": "speech", "text": "x", "platform": "irc"}),
                "platform must be twitch, youtube or discord",
            ),
            (
                json!({"level": "service", "as": "speech", "text": "x", "source": "desk"}),
                "service-level text injection supports only as: chat or tool; use level: bus for speech/vision",
            ),
        ],
    )
    .await;
}

// @spec DASH-SRV-INJ-001, DASH-SRV-INJ-009, DSRV-RTE-019
#[tokio::test]
async fn a_source_is_for_bus_level_speech_alone_and_must_be_a_tag() {
    let s = site().await;
    let mut cases = vec![
        (
            json!({"level": "bus", "text": "hi", "source": "desktop"}),
            SOURCE_ONLY,
        ),
        (
            json!({"level": "bus", "as": "vision", "text": "hi", "source": "desktop"}),
            SOURCE_ONLY,
        ),
        (
            json!({"level": "service", "text": "hi", "source": "desktop"}),
            SOURCE_ONLY,
        ),
        (
            json!({"level": "service", "as": "tool", "text": "hi", "source": "desktop"}),
            SOURCE_ONLY,
        ),
        (
            json!({"level": "bus", "text": "hi", "source": null}),
            SOURCE_ONLY,
        ),
        (
            json!({"level": "bus", "as": "speech", "text": "hi", "source": 3}),
            SOURCE_TAG,
        ),
        (
            json!({"level": "bus", "as": "speech", "text": "hi", "source": null}),
            SOURCE_TAG,
        ),
        (
            json!({"level": "bus", "as": "speech", "text": "hi", "source": ["desk"]}),
            SOURCE_TAG,
        ),
    ];
    let long = "a".repeat(33);
    let too_long = json!({"level": "bus", "as": "speech", "text": "hi", "source": long});
    cases.push((too_long, SOURCE_TAG));
    for bad in [
        "Desktop",
        "1abc",
        "has space",
        "",
        "x_y",
        "-x",
        "desk\n",
        "dés",
        "desk\u{0}",
    ] {
        cases.push((
            json!({"level": "bus", "as": "speech", "text": "hi", "source": bad}),
            SOURCE_TAG,
        ));
    }
    text_refused(&s, &cases).await;
    for good in ["desktop", "a", "a-b-9", &"a".repeat(32)] {
        accepted(
            &s.text(&json!({"level": "bus", "as": "speech", "text": "hi", "source": good}))
                .await,
        );
    }
    assert_eq!(s.of("speech.heard").len(), 4);
}

// ------------------------------------------------------------------------------------------------------------- text, accepted

// @spec DASH-SRV-INJ-002
#[tokio::test]
async fn bus_level_chat_publishes_an_injected_chat_message_with_the_collapsed_text_and_answers_with_the_bus_id()
 {
    let s = site().await;
    let r = s
        .text(&json!({"level": "bus", "text": "  hi   there ", "user": "bob", "isMod": true}))
        .await;
    accepted(&r);
    assert_eq!(
        id_of(&r),
        s.newest_id().await,
        "the answer carries the published event's bus id"
    );
    assert_eq!(
        s.entries(),
        vec![(
            "chat.message".to_string(),
            r#"{"platform":"twitch","user":"bob","text":"hi there","isMod":true,"isSub":false,"mentionsCohost":false,"injected":true,"remember":false}"#.to_string()
        )]
    );
    // every default, `as: null` as chat, an empty user as none, JavaScript's whitespace and a text that is not Unicode text
    for body in [
        json!({"level": "bus", "text": "yo", "as": null, "user": ""}),
        json!({"level": "bus", "as": "chat", "text": "yo"}),
    ] {
        accepted(&s.text(&body).await);
    }
    for d in &s.of("chat.message")[1..] {
        assert_eq!(
            *d,
            json!({"platform": "twitch", "user": "injected_viewer", "text": "yo", "isMod": false, "isSub": false, "mentionsCohost": false, "injected": true, "remember": false})
        );
    }
    accepted(
        &s.text(&json!({"level": "bus", "text": "\u{a0}a\u{2003}\u{2003}b\u{feff}\u{85}c\t\n d\u{2028}", "platform": "youtube", "isSub": true, "remember": true, "user": "u"}))
            .await,
    );
    assert_eq!(
        s.of("chat.message").last().unwrap(),
        &json!({"platform": "youtube", "user": "u", "text": "a b \u{85}c d", "isMod": false, "isSub": true, "mentionsCohost": false, "injected": true, "remember": true})
    );
    // a lone surrogate keeps its code unit through the collapse
    accepted(
        &s.post("/inject/text", r#"{"level":"bus","text":" a \ud800  b "}"#)
            .await,
    );
    assert!(
        s.entries()
            .last()
            .unwrap()
            .1
            .contains(r#""text":"a \ud800 b""#),
        "{:?}",
        s.entries().last()
    );
}

// @spec DASH-SRV-INJ-003, DASH-SRV-INJ-009
#[tokio::test]
async fn bus_level_speech_and_vision_publish_their_events_and_answer_with_the_bus_id() {
    let s = site().await;
    for body in [
        json!({"level": "bus", "as": "speech", "text": "hello", "user": "al", "remember": true}),
        json!({"level": "bus", "as": "speech", "text": " anon  y ", "user": ""}),
        json!({"level": "bus", "as": "speech", "text": "src", "source": "desktop"}),
        json!({"level": "bus", "as": "vision", "text": "a  boss fight", "remember": true}),
        json!({"level": "bus", "as": "vision", "text": "calm"}),
    ] {
        let r = s.text(&body).await;
        accepted(&r);
        assert_eq!(id_of(&r), s.newest_id().await);
    }
    assert_eq!(
        s.of("speech.heard"),
        vec![
            json!({"speaker": "al", "text": "hello", "durationMs": 0, "injected": true, "remember": true}),
            json!({"speaker": "injected", "text": "anon y", "durationMs": 0, "injected": true, "remember": false}),
            json!({"speaker": "injected", "text": "src", "durationMs": 0, "source": "desktop", "injected": true, "remember": false}),
        ]
    );
    assert_eq!(
        s.of("vision.summary"),
        vec![
            json!({"text": "a boss fight", "changed": true, "injected": true, "remember": true}),
            json!({"text": "calm", "changed": true, "injected": true, "remember": false}),
        ]
    );
}

// @spec DASH-SRV-INJ-004
#[tokio::test]
async fn service_level_chat_publishes_an_inject_request_with_the_raw_text_and_the_supplied_viewer_fields()
 {
    let s = site().await;
    let r = s
        .text(&json!({"level": "service", "text": " hello  there ", "user": "bob", "platform": "youtube", "isSub": true}))
        .await;
    accepted(&r);
    let id = id_of(&r);
    assert!(is_uuid_v4(&id), "{id}");
    accepted(&s.text(&json!({"level": "service", "text": "plain", "user": "", "isMod": false, "remember": true, "as": null})).await);
    let requests = s.of("inject.request");
    assert_eq!(
        requests[0],
        json!({"id": id, "target": "chat", "kind": "text", "text": " hello  there ", "meta": {"user": "bob", "platform": "youtube", "isSub": true}, "remember": false})
    );
    assert_eq!(requests[1]["meta"], json!({"isMod": false}));
    assert_eq!(requests[1]["remember"], json!(true));
    assert_eq!(requests[1]["target"], json!("chat"));
    assert!(s.of("chat.message").is_empty());
}

// @spec DASH-SRV-INJ-011, DASH-SRV-INJ-012
#[tokio::test]
async fn a_tool_injection_is_gated_goes_to_the_tools_unit_and_ignores_the_viewer_fields() {
    let s = site().await;
    let r = raw(
        s.port(),
        "POST",
        "/inject/text",
        &[],
        br#"{"level":"service","as":"tool","text":"stream_info"}"#,
    )
    .await;
    assert_eq!((r.status, r.text().as_str()), (401, "unauthorized"));
    assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
    assert!(s.entries().is_empty());
    let r = s
        .text(&json!({"level": "service", "as": "tool", "text": " stream_info ", "remember": true, "user": "bob", "platform": "twitch", "isMod": true, "isSub": true}))
        .await;
    accepted(&r);
    let id = id_of(&r);
    assert!(is_uuid_v4(&id));
    assert_eq!(
        s.entries(),
        vec![(
            "inject.request".to_string(),
            format!(
                r#"{{"id":"{id}","target":"tools","kind":"text","text":" stream_info ","remember":false}}"#
            )
        )]
    );
    // the fields it ignores are still checked
    text_refused_after(
        &s,
        json!({"level": "service", "as": "tool", "text": "x", "remember": "yes"}),
        "remember must be a boolean",
    )
    .await;
}

async fn text_refused_after(s: &Site, body: Value, text: &str) {
    let before = s.entries().len();
    let r = s.text(&body).await;
    assert_eq!((r.status, r.text().as_str()), (400, text));
    assert_eq!(s.entries().len(), before);
}

// ------------------------------------------------------------------------------------------------------------ not running

// @spec DSRV-RTE-020, DASH-SRV-INJ-008, MOD-TEST-005
#[tokio::test]
async fn service_level_text_for_a_unit_that_is_down_or_unknown_is_409_and_bus_level_is_never_refused()
 {
    // chat has no heartbeat (unknown), tools has a stopping one (derived down), the other states are accepted
    let s = site_with(&[("tools", "stopping")]).await;
    for body in [
        json!({"level": "service", "text": "hi"}),
        json!({"level": "service", "as": "tool", "text": "hi"}),
    ] {
        let r = s.text(&body).await;
        let unit = if body["as"] == "tool" {
            "tools"
        } else {
            "chat"
        };
        assert_eq!(r.status, 409);
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(
            r.text(),
            format!(r#"{{"ok":false,"detail":"service not running: {unit}"}}"#)
        );
    }
    assert!(s.entries().is_empty());
    for body in [
        json!({"level": "bus", "text": "hi"}),
        json!({"level": "bus", "as": "speech", "text": "hi"}),
        json!({"level": "bus", "as": "vision", "text": "hi"}),
    ] {
        accepted(&s.text(&body).await);
    }
    // a request that fails a check is refused 400 ahead of the not-running refusal
    let r = s.text(&json!({"level": "service", "text": " "})).await;
    assert_eq!((r.status, r.text().as_str()), (400, BLANK));
}

// @spec DSRV-RTE-020
#[tokio::test]
async fn a_unit_that_is_degraded_is_accepted_and_the_other_unit_s_state_does_not_matter() {
    let s = site_with(&[("chat", "degraded"), ("tools", "ready")]).await;
    accepted(&s.text(&json!({"level": "service", "text": "hi"})).await);
    accepted(
        &s.text(&json!({"level": "service", "as": "tool", "text": "hi"}))
            .await,
    );
    let only_tools = site_with(&[("tools", "ready")]).await;
    accepted(
        &only_tools
            .text(&json!({"level": "service", "as": "tool", "text": "hi"}))
            .await,
    );
    let r = only_tools
        .text(&json!({"level": "service", "text": "hi"}))
        .await;
    assert_eq!(r.status, 409);
    assert_eq!(only_tools.of("inject.request").len(), 1);
}

// -------------------------------------------------------------------------------------------------------------- event, refused

/// Sends each body to `/inject/event` and expects a 400 with the text as `text/plain; charset=utf-8` and nothing published.
async fn event_refused(s: &Site, cases: &[(Value, &str)]) {
    for (body, text) in cases {
        let r = s.event(body).await;
        assert_eq!((r.status, r.text().as_str()), (400, *text), "{body}");
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT), "{body}");
    }
    assert!(s.entries().is_empty(), "nothing is published");
}

async fn ev(s: &Site, unit: &str, ty: &str, data: Value) -> Resp {
    s.event(&json!({"unit": unit, "type": ty, "data": data}))
        .await
}

const CHAT: fn() -> Value = || json!({"platform": "twitch", "user": "bob", "text": "hi"});
const UNIT: &str = "unit must be a unit of the stack";

// @spec MOD-TEST-002, DSRV-RTE-019
#[tokio::test]
async fn a_unit_that_is_no_unit_and_a_type_that_is_no_input_of_it_are_400_with_inject_ts_texts() {
    let s = site().await;
    let salience =
        "type must be one of salience's test inputs: chat.message, speech.heard, vision.summary";
    event_refused(
        &s,
        &[
            (json!({"type": "chat.message", "data": CHAT()}), UNIT),
            (
                json!({"unit": "nope", "type": "chat.message", "data": CHAT()}),
                UNIT,
            ),
            (
                json!({"unit": 7, "type": "chat.message", "data": CHAT()}),
                UNIT,
            ),
            (json!({"unit": null, "type": "chat.message"}), UNIT),
            (
                json!({"unit": "redis", "type": "chat.message", "data": CHAT()}),
                UNIT,
            ),
            (
                json!({"unit": "tts-pocket", "type": "chat.message", "data": CHAT()}),
                UNIT,
            ),
            (json!({"unit": "nope"}), UNIT),
            (
                json!({"unit": "cortex", "type": "chat.message", "data": CHAT()}),
                "type must be one of cortex's test inputs: attention.focus",
            ),
            (
                json!({"unit": "chat", "type": "text", "data": {}}),
                "type must be one of chat's test inputs: none",
            ),
            (
                json!({"unit": "eyes", "type": "image", "data": {}}),
                "type must be one of eyes's test inputs: none",
            ),
            (
                json!({"unit": "salience", "type": "no.such", "data": {}}),
                salience,
            ),
            (json!({"unit": "salience", "data": {}}), salience),
            (json!({"unit": "salience", "type": 3}), salience),
            (json!({"unit": "salience", "type": null}), salience),
            (
                json!({"unit": "salience", "type": "brain.say", "data": {}}),
                salience,
            ),
            (
                json!({"unit": "voice", "type": "chat.message", "data": CHAT()}),
                "type must be one of voice's test inputs: brain.say",
            ),
            (
                json!({"unit": "avatar", "type": "memory.recall.request"}),
                "type must be one of avatar's test inputs: brain.say, affect.state",
            ),
        ],
    )
    .await;
}

fn issues(r: &Resp) -> Vec<(String, String)> {
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    let v: Value = serde_json::from_slice(&r.body).unwrap();
    let o = v.as_object().unwrap();
    assert_eq!(o.keys().collect::<Vec<_>>(), ["ok", "issues"]);
    assert_eq!(o["ok"], json!(false));
    o["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            let i = i.as_object().unwrap();
            assert_eq!(i.keys().collect::<Vec<_>>(), ["path", "message"]);
            let message = i["message"].as_str().unwrap().to_string();
            assert!(!message.is_empty());
            (i["path"].as_str().unwrap().to_string(), message)
        })
        .collect()
}

fn paths(r: &Resp) -> Vec<String> {
    issues(r).into_iter().map(|(p, _)| p).collect()
}

// @spec DSRV-EVT-003, MOD-TEST-002, DSRV-RTE-016
#[tokio::test]
async fn data_the_schema_refuses_is_400_with_the_dotted_paths_of_zod_s_issues_in_its_order() {
    let s = site().await;
    let r = ev(
        &s,
        "salience",
        "chat.message",
        json!({"platform": "irc", "user": 7}),
    )
    .await;
    assert_eq!(paths(&r), ["platform", "user", "text"]);
    // the data missing, null, and not an object are one issue at the root: the empty path
    let r = s
        .event(&json!({"unit": "salience", "type": "chat.message"}))
        .await;
    assert_eq!(paths(&r), [""]);
    for data in [json!(null), json!([]), json!("x"), json!(3)] {
        let r = ev(&s, "salience", "chat.message", data.clone()).await;
        assert_eq!(paths(&r), [""], "{data}");
    }
    let say = json!({"id": "s", "text": "hi", "emotion": "neutral"});
    let r = ev(
        &s,
        "voice",
        "brain.say",
        json!({"id": "s", "text": "hi", "emotion": "neutral", "route": "file"}),
    )
    .await;
    assert_eq!(paths(&r), ["route"]);
    let mut with_route = say.clone();
    with_route["route"] = json!(["file", 5]);
    let r = ev(&s, "voice", "brain.say", with_route).await;
    assert_eq!(paths(&r), ["route.1"]);
    // a member the schema refuses on a nested value, the data's other members left alone
    let r = ev(
        &s,
        "cortex",
        "attention.focus",
        json!({"reason": "r", "score": "high", "focus": {"x": 1}}),
    )
    .await;
    assert_eq!(paths(&r), ["score", "focus.kind", "focus.text"]);
    assert!(s.entries().is_empty(), "nothing is published");
    // the schema's refusal comes ahead of the not-running refusal
    let down = site_with(&[]).await;
    let r = down
        .event(&json!({"unit": "salience", "type": "chat.message", "data": {"platform": "irc"}}))
        .await;
    assert_eq!(paths(&r), ["platform", "user", "text"]);
}

// ---------------------------------------------------------------------------------------------------------- event, accepted

// @spec MOD-TEST-003, DSRV-RTE-004
#[tokio::test]
async fn an_accepted_injection_publishes_one_event_with_injected_true_and_answers_with_the_bus_id()
{
    let s = site().await;
    let r = s
        .event(&json!({"unit": "salience", "type": "chat.message", "data": CHAT()}))
        .await;
    accepted(&r);
    assert_eq!(id_of(&r), s.newest_id().await);
    assert_eq!(
        s.entries(),
        vec![(
            "chat.message".to_string(),
            r#"{"platform":"twitch","user":"bob","text":"hi","isMod":false,"isSub":false,"mentionsCohost":false,"injected":true}"#.to_string()
        )]
    );
    // an operator's own `injected: false` is overridden, an unknown member dropped
    let r = s
        .event(&json!({"unit": "salience", "type": "vision.summary", "data": {"text": "boss", "injected": false, "extra": 1}}))
        .await;
    accepted(&r);
    assert_eq!(
        s.entries().last().unwrap().1,
        r#"{"text":"boss","changed":true,"injected":true}"#
    );
}

// @spec MOD-TEST-003
#[tokio::test]
async fn injected_is_left_unset_where_the_event_schema_has_no_injected_member() {
    let s = site().await;
    accepted(&s.event(&json!({"unit": "avatar", "type": "affect.state", "data": {"valence": 0.2, "arousal": 0.3, "mood": "neutral"}})).await);
    accepted(&s.event(&json!({"unit": "memory", "type": "memory.recall.request", "data": {"id": "r1", "query": "q"}})).await);
    assert_eq!(
        s.of("affect.state"),
        vec![json!({"valence": 0.2, "arousal": 0.3, "mood": "neutral"})]
    );
    assert_eq!(
        s.of("memory.recall.request"),
        vec![json!({"id": "r1", "query": "q"})]
    );
    accepted(&s.event(&json!({"unit": "memory", "type": "memory.recall.request", "data": {"id": "r2", "query": "q", "injected": true}})).await);
    assert!(s.of("memory.recall.request")[1].get("injected").is_none());
}

// @spec MOD-TEST-006, DASH-SRV-HTTP-017
#[tokio::test]
async fn an_injected_brain_say_is_published_once_as_injected_and_never_as_a_control_say() {
    let s = site().await;
    let say = json!({"id": "s1", "text": "testing", "emotion": "happy"});
    accepted(
        &s.event(&json!({"unit": "voice", "type": "brain.say", "data": say}))
            .await,
    );
    let mut routed = say.clone();
    routed["route"] = json!(["file"]);
    accepted(
        &s.event(&json!({"unit": "voice", "type": "brain.say", "data": routed}))
            .await,
    );
    let said = s.of("brain.say");
    assert_eq!(said.len(), 2);
    assert!(said.iter().all(|d| d["injected"] == json!(true)));
    assert_eq!(said[1]["route"], json!(["file"]));
    assert!(said[0].get("route").is_none());
    assert!(s.of("control").is_empty());
    for unit in ["cortex", "chat", "salience"] {
        let r = s
            .event(&json!({"unit": unit, "type": "brain.say", "data": say}))
            .await;
        assert_eq!(r.status, 400, "{unit}");
    }
    assert_eq!(s.of("brain.say").len(), 2);
}

// @spec DSRV-RTE-020, DASH-SRV-INJ-008, MOD-TEST-005
#[tokio::test]
async fn an_injection_for_a_unit_that_is_down_or_unknown_is_409_after_the_checks_and_publishes_nothing()
 {
    let s = site_with(&[
        ("salience", "stopping"),
        ("cortex", "degraded"),
        ("memory", "ready"),
    ])
    .await;
    for unit in ["salience", "affect"] {
        let r = s
            .event(&json!({"unit": unit, "type": "chat.message", "data": CHAT()}))
            .await;
        assert_eq!(r.status, 409, "{unit}");
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(
            r.text(),
            format!(r#"{{"ok":false,"detail":"service not running: {unit}"}}"#)
        );
    }
    assert!(s.entries().is_empty());
    accepted(&s.event(&json!({"unit": "cortex", "type": "attention.focus", "data": {"reason": "r", "score": 0.5}})).await);
    accepted(&s.event(&json!({"unit": "memory", "type": "memory.recall.request", "data": {"id": "r", "query": "q"}})).await);
    // a unit the manifest does not hold is refused as such, not as not running
    let r = s
        .event(&json!({"unit": "nope", "type": "chat.message", "data": CHAT()}))
        .await;
    assert_eq!((r.status, r.text().as_str()), (400, UNIT));
}

// ------------------------------------------------------------------------------------------------------ the module contract's inputs

/// One valid payload for each bus event type a unit may be fed; a type with no sample fails the table.
fn sample(event_type: &str) -> Value {
    match event_type {
        "chat.message" => json!({"platform": "twitch", "user": "bob", "text": "hi"}),
        "speech.heard" => json!({"speaker": "chris", "text": "hello", "durationMs": 100}),
        "vision.summary" => json!({"text": "a boss fight", "changed": true}),
        "brain.say" => json!({"id": "s1", "text": "hi", "emotion": "neutral"}),
        "memory.recall.request" => json!({"id": "r1", "query": "q"}),
        "attention.focus" => json!({"reason": "r", "score": 0.5}),
        "affect.state" => json!({"valence": 0.2, "arousal": 0.3, "mood": "neutral"}),
        other => panic!("add a sample payload for {other}"),
    }
}

/// Sends the input `input` of unit `unit` to `s`, as the unit's declaration says it is fed, and names the unit a refusal says is not running.
async fn feed_input(s: &Site, unit: &str, input: &str) -> (Resp, String) {
    match input {
        "text" if unit == "tools" => (
            s.text(&json!({"level": "service", "as": "tool", "text": "stream_info"}))
                .await,
            "tools".into(),
        ),
        "text" => (
            s.text(&json!({"level": "service", "text": "hi"})).await,
            "chat".into(),
        ),
        "image" => (
            s.bin("/inject/image", b"PNG", Some("image/png")).await,
            "eyes".into(),
        ),
        "audio" => (
            s.bin(
                &format!("/inject/audio?target={unit}"),
                b"RIFF",
                Some("audio/wav"),
            )
            .await,
            unit.into(),
        ),
        event_type => (
            s.event(&json!({"unit": unit, "type": event_type, "data": sample(event_type)}))
                .await,
            unit.into(),
        ),
    }
}

// @spec MOD-MAN-010, MOD-TEST-002, MOD-TEST-003, MOD-TEST-005
#[tokio::test]
async fn each_declared_input_of_each_application_unit_is_accepted_while_it_is_up_and_409_while_it_is_down_or_unknown()
 {
    let units: Vec<_> = cohost_control::manifest::service_manifest()
        .iter()
        .filter(|u| u.pnpm_filter.is_some())
        .collect();
    assert_eq!(units.len(), 12, "one row for each application unit");
    let all_ready: Vec<(&str, &str)> = units.iter().map(|u| (u.id, "ready")).collect();
    let up = site_with(&all_ready).await;
    for u in &units {
        assert!(!u.test.inputs.is_empty(), "{} declares test inputs", u.id);
        // "stopping" derives down; no heartbeat at all is unknown.
        for (state, beat) in [("down", Some("stopping")), ("unknown", None)] {
            let beats: Vec<(&str, &str)> = units
                .iter()
                .filter_map(|o| {
                    if o.id == u.id {
                        beat.map(|b| (o.id, b))
                    } else {
                        Some((o.id, "ready"))
                    }
                })
                .collect();
            let down = site_with(&beats).await;
            for input in u.test.inputs {
                let (refused, named) = feed_input(&down, u.id, input).await;
                assert_eq!(
                    refused.status,
                    409,
                    "{}/{input} while {state}: {}",
                    u.id,
                    refused.text()
                );
                assert_eq!(
                    refused.text(),
                    format!(r#"{{"ok":false,"detail":"service not running: {named}"}}"#),
                    "{}/{input} while {state}",
                    u.id
                );
                let (accepted, _) = feed_input(&up, u.id, input).await;
                assert_eq!(
                    accepted.status,
                    202,
                    "{}/{input} while up: {}",
                    u.id,
                    accepted.text()
                );
            }
            assert!(
                down.entries().is_empty(),
                "{}: a refused injection publishes nothing",
                u.id
            );
        }
    }
}

// ----------------------------------------------------------------------------------------------------- publish failure, routing

// @spec DSRV-RTE-013, DSRV-RTE-019
#[tokio::test]
async fn a_publish_that_fails_is_a_500_with_no_content_type_and_error_and_the_message() {
    let s = site().await;
    s.bus.set_fail_append(true);
    for (path, body) in [
        ("/inject/text", json!({"level": "bus", "text": "hi"})),
        ("/inject/text", json!({"level": "service", "text": "hi"})),
        (
            "/inject/text",
            json!({"level": "service", "as": "tool", "text": "hi"}),
        ),
        (
            "/inject/event",
            json!({"unit": "salience", "type": "chat.message", "data": CHAT()}),
        ),
    ] {
        let n = s.failed_lines();
        let r = s.post(path, &body.to_string()).await;
        assert_eq!(r.status, 500, "{body}");
        assert_eq!(r.header("content-type"), None, "{body}");
        assert_eq!(
            r.text(),
            "Error: connect ECONNREFUSED 127.0.0.1:1",
            "{body}"
        );
        assert_eq!(s.failed_lines(), n + 1);
    }
    assert!(s.entries().is_empty());
}

// @spec DSRV-RTE-001, DSRV-RTE-021, DASH-HOST-002
#[tokio::test]
async fn the_routes_are_exact_posts_on_the_full_surface_and_the_lan_listener_answers_404() {
    let s = site().await;
    let auth = bearer();
    for path in ["/inject/text", "/inject/event"] {
        for (method, p) in [
            ("GET", path.to_string()),
            ("HEAD", path.to_string()),
            ("PUT", path.to_string()),
            ("DELETE", path.to_string()),
            ("POST", format!("{path}/")),
            ("POST", format!("{path}x")),
        ] {
            let r = raw(s.port(), method, &p, &[("authorization", &auth)], b"{}").await;
            assert_eq!(r.status, 404, "{method} {p}");
            assert_eq!(r.header("content-type"), None);
        }
        for p in [format!("{path}?x=1"), format!("/a/..{path}")] {
            let r = s.post(&p, "not json").await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (400, "body must be JSON"),
                "{p}"
            );
        }
        for headers in [vec![], vec![("authorization", auth.as_str())]] {
            let r = raw(
                s.lan(),
                "POST",
                path,
                &headers,
                br#"{"level":"bus","text":"hi"}"#,
            )
            .await;
            assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{path}");
            assert_eq!(r.header("content-type"), None);
        }
        for origin in ["http://evil.example", "null"] {
            let r = raw(
                s.port(),
                "POST",
                path,
                &[("authorization", &auth), ("origin", origin)],
                b"{nope",
            )
            .await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (403, "forbidden"),
                "{path} {origin}"
            );
        }
    }
    assert!(s.entries().is_empty());
}

// @spec DSRV-RTE-017
#[tokio::test]
async fn a_body_nested_more_than_512_levels_deep_is_answered_as_a_body_json_parse_refuses() {
    let s = site().await;
    let deep = |n: usize| {
        format!(
            r#"{{"level":"bus","text":"x","extra":{}{}}}"#,
            "[".repeat(n),
            "]".repeat(n)
        )
    };
    for path in ["/inject/text", "/inject/event"] {
        let r = s.post(path, &deep(600)).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (400, "body must be JSON"),
            "{path}"
        );
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    }
    accepted(&s.post("/inject/text", &deep(100)).await);
}

// ---------------------------------------------------------------------------------------------------- the binary routes

const BIN: [(&str, &str); 2] = [
    ("/inject/image", "image/png"),
    ("/inject/audio", "audio/wav"),
];
const TARGETS: &str = "target must be ears or connector-discord";

fn small(image: usize, audio: usize) -> Uploads {
    Uploads {
        max_image_bytes: image,
        max_audio_bytes: audio,
        ttl_ms: 300_000,
    }
}

impl Site {
    /// Nothing was stored and nothing was published.
    fn nothing(&self) {
        assert!(self.bus.uploads().is_empty(), "an upload was stored");
        assert!(self.entries().is_empty(), "an event was published");
    }

    /// The one `inject.request` published, with its upload.
    fn the_request(&self) -> (Value, (String, Vec<u8>, u64)) {
        let mut requests = self.of("inject.request");
        let mut uploads = self.bus.uploads();
        assert_eq!((requests.len(), uploads.len()), (1, 1));
        (requests.remove(0), uploads.remove(0))
    }
}

// @spec DSRV-RTE-042, DSRV-RTE-023
#[tokio::test(flavor = "multi_thread")]
async fn an_image_whose_client_goes_away_after_its_body_is_still_stored_and_then_announced() {
    let s = site().await;
    s.bus.set_step_delay(std::time::Duration::from_millis(400));
    let auth = bearer();
    let client = send_whole(
        s.port(),
        "POST",
        "/inject/image",
        &[("authorization", &auth), ("content-type", "image/png")],
        b"\x89PNG-bytes",
    )
    .await;
    let t = std::time::Instant::now();
    while s.bus.uploads().is_empty() {
        assert!(
            t.elapsed() < std::time::Duration::from_secs(10),
            "the upload was not stored"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // The body was read and the upload is held: the client goes away while the store is still acknowledging.
    drop(client);
    assert!(s.of("inject.request").is_empty());
    while s.of("inject.request").is_empty() {
        assert!(
            t.elapsed() < std::time::Duration::from_secs(10),
            "the request was not published after the upload"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let (request, upload) = s.the_request();
    assert_eq!(request["uploadId"], upload.0);
    assert_eq!(upload.1, b"\x89PNG-bytes");
}

// @spec DSRV-RTE-022, DASH-SRV-CTRL-004
#[tokio::test]
async fn both_binary_routes_need_the_bearer_token_and_answer_a_plain_401_before_anything_else_is_checked()
 {
    let s = site().await;
    for (path, _) in BIN {
        for auth in [
            None,
            Some("Bearer wrong"),
            Some("Basic abc"),
            Some("Bearer "),
        ] {
            let mut headers = vec![("content-type", "text/html")];
            if let Some(a) = auth {
                headers.push(("authorization", a));
            }
            let r = raw(
                s.port(),
                "POST",
                &format!("{path}?level=bus&source=Bad&target=nope"),
                &headers,
                b"",
            )
            .await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (401, "unauthorized"),
                "{path} {auth:?}"
            );
            assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
        }
    }
    s.nothing();
}

// @spec DASH-SRV-INJ-006, DSRV-RTE-022
#[tokio::test]
async fn the_level_is_checked_first_and_its_two_texts_are_node_s() {
    let s = site().await;
    for (path, ty) in BIN {
        let r = s
            .bin(
                &format!("{path}?level=bus&source=Bad"),
                b"x",
                Some("text/html"),
            )
            .await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (
                400,
                "bus-level injection is text only: use POST /inject/text"
            ),
            "{path}"
        );
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
        for level in ["", "x", "Service", "BUS", "service%20", "1"] {
            let r = s
                .bin(&format!("{path}?level={level}"), b"x", Some(ty))
                .await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (400, "level must be 'service' or 'bus'"),
                "{path} {level:?}"
            );
            assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
        }
        // `?level` with no value is an empty one, which is not absent.
        let r = s.bin(&format!("{path}?level"), b"x", Some(ty)).await;
        assert_eq!(r.status, 400, "{path}");
    }
    s.nothing();
}

// @spec DASH-SRV-INJ-006, DASH-SRV-INJ-009, DASH-SRV-INJ-010, DSRV-RTE-022
#[tokio::test]
async fn the_source_and_the_target_are_checked_before_the_content_type_with_node_s_texts() {
    let s = site().await;
    let cases: &[(&str, &str, &str)] = &[
        (
            "/inject/image?source=desktop",
            "text/html",
            "source is only for audio",
        ),
        (
            "/inject/image?source=",
            "text/html",
            "source is only for audio",
        ),
        (
            "/inject/image?source=Bad&target=nope",
            "text/html",
            "source is only for audio",
        ),
        (
            "/inject/image?target=ears",
            "text/html",
            "target is only for audio",
        ),
        (
            "/inject/image?target=",
            "image/png",
            "target is only for audio",
        ),
        ("/inject/audio?source=Desktop", "text/html", SOURCE_TAG),
        ("/inject/audio?source=", "text/html", SOURCE_TAG),
        ("/inject/audio?source=1abc", "audio/wav", SOURCE_TAG),
        ("/inject/audio?source=has%20space", "audio/wav", SOURCE_TAG),
        ("/inject/audio?source=x_y", "audio/wav", SOURCE_TAG),
        ("/inject/audio?source=-x", "audio/wav", SOURCE_TAG),
        ("/inject/audio?source=desk%0A", "audio/wav", SOURCE_TAG),
        ("/inject/audio?source=d%C3%A9s", "audio/wav", SOURCE_TAG),
        (
            &format!("/inject/audio?source={}", "a".repeat(33)),
            "audio/wav",
            SOURCE_TAG,
        ),
        (
            "/inject/audio?source=Bad&target=nope",
            "audio/wav",
            SOURCE_TAG,
        ),
        ("/inject/audio?target=nope", "text/html", TARGETS),
        ("/inject/audio?target=", "audio/wav", TARGETS),
        ("/inject/audio?target=Ears", "audio/wav", TARGETS),
        ("/inject/audio?target=eyes", "audio/wav", TARGETS),
        ("/inject/audio?target=ears%20", "audio/wav", TARGETS),
        (
            "/inject/audio?target=connector-discord&source=desktop",
            "text/html",
            "source is for ears, not connector-discord",
        ),
        (
            "/inject/audio?source=desktop&target=connector-discord",
            "audio/wav",
            "source is for ears, not connector-discord",
        ),
        (
            "/inject/audio?target=connector-discord&source=Bad",
            "audio/wav",
            SOURCE_TAG,
        ),
    ];
    for (path, ty, text) in cases {
        let r = s.bin(path, b"x", Some(ty)).await;
        assert_eq!((r.status, r.text().as_str()), (400, *text), "{path} {ty}");
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT), "{path}");
    }
    s.nothing();
}

// @spec DASH-SRV-INJ-006, DSRV-RTE-022
#[tokio::test]
async fn a_content_type_outside_the_kind_s_list_is_415_and_the_answer_echoes_it_trimmed_and_lower_cased()
 {
    let s = site().await;
    let cases: &[(&str, Option<&str>, &str)] = &[
        ("/inject/image", Some("text/html"), "text/html"),
        ("/inject/image", None, ""),
        ("/inject/image", Some(""), ""),
        ("/inject/image", Some("IMAGE/GIF"), "image/gif"),
        ("/inject/image", Some("image/png2"), "image/png2"),
        (
            "/inject/image",
            Some("image/svg+xml; charset=utf-8"),
            "image/svg+xml",
        ),
        (
            "/inject/image",
            Some("Text/HTML ; charset=UTF-8"),
            "text/html",
        ),
        ("/inject/image", Some("; image/png"), ""),
        ("/inject/image", Some("audio/wav"), "audio/wav"),
        ("/inject/audio", Some("image/png"), "image/png"),
        ("/inject/audio", Some("audio/flac"), "audio/flac"),
        ("/inject/audio", Some("audio"), "audio"),
        (
            "/inject/audio",
            Some("application/octet-stream"),
            "application/octet-stream",
        ),
        // Header bytes are read one to a character, so the two bytes of `é` are two characters.
        ("/inject/audio", Some("audio/é"), "audio/ã©"),
    ];
    for (path, ty, echoed) in cases {
        let r = s.bin(path, b"x", *ty).await;
        assert_eq!(
            (r.status, r.text()),
            (415, format!("unsupported content type '{echoed}'")),
            "{path} {ty:?}"
        );
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT), "{path}");
    }
    s.nothing();
}

// @spec DASH-SRV-INJ-006, DASH-SRV-UPL-001, DSRV-RTE-022, DSRV-HTTP-008
#[tokio::test]
async fn a_body_over_the_cap_of_its_kind_is_413_with_node_s_text_and_nothing_is_stored_or_published()
 {
    let s = site_limited(
        &ALL.iter().map(|u| (*u, "ready")).collect::<Vec<_>>(),
        small(8, 12),
    )
    .await;
    let r = s.bin("/inject/image", &[7; 9], Some("image/png")).await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (413, "image exceeds 8 bytes")
    );
    assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    let r = s.bin("/inject/audio", &[7; 13], Some("audio/wav")).await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (413, "audio exceeds 12 bytes")
    );
    assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    // The caps are the kinds' own, and the content type is judged before the size.
    let r = s.bin("/inject/image", &[7; 9], Some("text/html")).await;
    assert_eq!(r.status, 415);
    s.nothing();
    // A body at the cap is accepted.
    accepted(&s.bin("/inject/image", &[7; 8], Some("image/png")).await);
    accepted(&s.bin("/inject/audio", &[7; 12], Some("audio/wav")).await);
    assert_eq!(s.bus.uploads().len(), 2);
}

// @spec DASH-SRV-INJ-006, DSRV-RTE-022, DSRV-HTTP-008
#[tokio::test]
async fn a_declared_length_over_the_cap_is_answered_at_once_and_a_streamed_body_that_passes_it_too_and_both_close_the_connection()
 {
    let s = site_limited(
        &ALL.iter().map(|u| (*u, "ready")).collect::<Vec<_>>(),
        small(8, 12),
    )
    .await;
    // Declared: 1 MiB announced, 3 bytes sent; the answer cannot wait for the rest.
    let r = s
        .exchange(
            "/inject/image",
            "image/png",
            "Content-Length: 1048576",
            b"abc",
        )
        .await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (413, "image exceeds 8 bytes")
    );
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    assert_eq!(r.header("keep-alive"), None);
    // Streamed with no length: 5 and 4 bytes are within 8, the next 4 are not.
    let chunks = b"5\r\n12345\r\n4\r\n6789\r\n4\r\nabcd\r\n0\r\n\r\n";
    let r = s
        .exchange(
            "/inject/image",
            "image/png",
            "Transfer-Encoding: chunked",
            chunks,
        )
        .await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (413, "image exceeds 8 bytes")
    );
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    let r = s
        .exchange(
            "/inject/audio",
            "audio/wav",
            "Transfer-Encoding: chunked",
            b"7\r\n1234567\r\n6\r\nabcdef\r\n0\r\n\r\n",
        )
        .await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (413, "audio exceeds 12 bytes")
    );
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    // A streamed body that stays within the cap is accepted.
    let r = s
        .exchange(
            "/inject/audio",
            "audio/wav",
            "Transfer-Encoding: chunked\r\nConnection: close",
            b"5\r\n12345\r\n4\r\n6789\r\n0\r\n\r\n",
        )
        .await;
    accepted(&r);
    assert_eq!(
        s.bus.uploads().len(),
        1,
        "only the body within its cap was stored"
    );
    assert_eq!(s.bus.uploads()[0].1, b"123456789");
}

// @spec DSRV-HTTP-009, DSRV-RTE-022
#[tokio::test]
async fn a_refusal_written_before_the_body_has_arrived_whole_says_connection_close_and_ends_the_connection_and_one_with_the_body_in_keeps_it()
 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = site().await;
    let head = |length: usize| {
        format!(
            "POST /inject/audio HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nauthorization: {}\r\ncontent-type: image/png\r\nContent-Length: {length}\r\n\r\n",
            s.port(),
            bearer()
        )
    };
    // The 415 is answered while the body is still to come; the body is sent after the answer is read.
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", s.port()))
        .await
        .unwrap();
    c.write_all(head(1024 * 1024).as_bytes()).await.unwrap();
    let r = read_response(&mut c).await;
    assert_eq!(r.status, 415);
    assert_eq!(r.header("connection").as_deref(), Some("close"));
    assert_eq!(r.header("keep-alive"), None);
    let _ = c.write_all(&vec![b'z'; 64 * 1024]).await;
    let mut rest = Vec::new();
    let end = tokio::time::timeout(std::time::Duration::from_secs(5), c.read_to_end(&mut rest))
        .await
        .expect("the server closed the connection instead of waiting for the body");
    assert!(end.is_ok() && rest.is_empty());
    // The same refusal with the body in with its headers keeps the connection, twice.
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", s.port()))
        .await
        .unwrap();
    for round in 0..2 {
        c.write_all(head(3).as_bytes()).await.unwrap();
        c.write_all(b"abc").await.unwrap();
        let r = read_response(&mut c).await;
        assert_eq!(r.status, 415, "round {round}");
        assert_eq!(r.header("connection"), None, "round {round}");
        assert_eq!(r.header("keep-alive").as_deref(), Some("timeout=5"));
    }
    s.nothing();
}

// @spec DASH-SRV-INJ-006, DSRV-RTE-022
#[tokio::test]
async fn an_empty_body_is_400_empty_body_and_comes_before_the_not_running_refusal() {
    let s = site_with(&[]).await;
    for (path, ty) in BIN {
        let r = s.bin(path, b"", Some(ty)).await;
        assert_eq!((r.status, r.text().as_str()), (400, "empty body"), "{path}");
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
    }
    s.nothing();
}

// @spec DASH-SRV-INJ-008, DASH-SRV-INJ-010, DSRV-RTE-020, DSRV-RTE-022, MOD-TEST-005
#[tokio::test]
async fn a_clip_for_a_unit_that_is_down_or_unknown_is_409_after_the_checks_and_stores_and_publishes_nothing()
 {
    let s = site_with(&[
        ("eyes", "down"),
        ("ears", "ready"),
        ("connector-discord", "stopping"),
    ])
    .await;
    let json_409 = |r: &Resp, unit: &str| {
        assert_eq!(r.status, 409, "{}", r.text());
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(
            v,
            json!({"ok": false, "detail": format!("service not running: {unit}")})
        );
        assert_eq!(
            r.text(),
            format!(r#"{{"ok":false,"detail":"service not running: {unit}"}}"#)
        );
    };
    json_409(
        &s.bin("/inject/image", b"x", Some("image/png")).await,
        "eyes",
    );
    json_409(
        &s.bin(
            "/inject/audio?target=connector-discord",
            b"x",
            Some("audio/wav"),
        )
        .await,
        "connector-discord",
    );
    s.nothing();
    // `ears` is ready: the state of the other units does not matter.
    accepted(&s.bin("/inject/audio", b"x", Some("audio/wav")).await);
    // A unit with no heartbeat is `unknown`.
    let s = site_with(&[("eyes", "ready")]).await;
    json_409(
        &s.bin("/inject/audio", b"x", Some("audio/wav")).await,
        "ears",
    );
    json_409(
        &s.bin("/inject/audio?target=ears", b"x", Some("audio/mpeg"))
            .await,
        "ears",
    );
    s.nothing();
    // A refusal that comes earlier is not the 409.
    assert_eq!(
        s.bin("/inject/audio", b"x", Some("text/html")).await.status,
        415
    );
    assert_eq!(
        s.bin("/inject/audio?source=Bad", b"x", Some("audio/wav"))
            .await
            .status,
        400
    );
    // A unit that is degraded is accepted.
    let s = site_with(&[("eyes", "degraded")]).await;
    accepted(&s.bin("/inject/image", b"x", Some("image/jpeg")).await);
}

// @spec DASH-SRV-INJ-005, DSRV-RTE-022, DSRV-RTE-023, DASH-SRV-UPL-002
#[tokio::test]
async fn an_image_is_stored_under_a_128_bit_id_with_the_ttl_and_the_request_carries_the_id_and_the_type_and_no_url()
 {
    let s = site().await;
    let png = b"\x89PNG\r\n\x1a\nDATA\x00\xff";
    let r = s
        .bin("/inject/image?remember=1", png, Some("image/png"))
        .await;
    accepted(&r);
    let (req, (upload_id, bytes, ttl)) = s.the_request();
    assert_eq!(id_of(&r), req["id"].as_str().unwrap());
    assert!(is_uuid_v4(req["id"].as_str().unwrap()));
    assert_eq!(bytes, png);
    assert_eq!(ttl, 300_000);
    assert_eq!(upload_id.len(), 32);
    assert!(
        upload_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!(req["uploadId"], upload_id);
    let data = &s.entries()[0].1;
    assert_eq!(
        data,
        &format!(
            r#"{{"id":"{}","target":"eyes","kind":"image","uploadId":"{upload_id}","contentType":"image/png","remember":true}}"#,
            req["id"].as_str().unwrap()
        )
    );
    assert!(
        !data.contains("DATA"),
        "the bytes are not on the event stream"
    );
    assert!(!data.contains("url"));
    // Another request, another id.
    accepted(&s.bin("/inject/image", png, Some("image/jpeg")).await);
    let ids: Vec<String> = s.bus.uploads().into_iter().map(|u| u.0).collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
}

// @spec DASH-SRV-INJ-005, DASH-SRV-INJ-009, DASH-SRV-INJ-010, DSRV-RTE-022
#[tokio::test]
async fn audio_of_each_type_goes_to_ears_or_the_connector_with_the_user_and_the_source_in_meta() {
    let s = site().await;
    for ty in [
        "audio/wav",
        "audio/x-wav",
        "audio/mpeg",
        "audio/ogg; codecs=opus",
        "audio/webm",
        "AUDIO/MP4;x=y",
    ] {
        accepted(&s.bin("/inject/audio", b"RIFF", Some(ty)).await);
    }
    for ty in ["image/png", "image/jpeg", "image/webp", "Image/PNG; q=1"] {
        accepted(&s.bin("/inject/image", b"x", Some(ty)).await);
    }
    let types: Vec<String> = s
        .of("inject.request")
        .iter()
        .map(|v| v["contentType"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        types,
        [
            "audio/wav",
            "audio/x-wav",
            "audio/mpeg",
            "audio/ogg",
            "audio/webm",
            "audio/mp4",
            "image/png",
            "image/jpeg",
            "image/webp",
            "image/png"
        ]
    );
    let n = s.entries().len();
    accepted(
        &s.bin(
            "/inject/audio?user=alice&source=desktop",
            b"RIFF",
            Some("audio/wav"),
        )
        .await,
    );
    accepted(
        &s.bin("/inject/audio?user=al", b"RIFF", Some("audio/wav"))
            .await,
    );
    accepted(
        &s.bin("/inject/audio?source=a-1", b"RIFF", Some("audio/wav"))
            .await,
    );
    accepted(
        &s.bin(
            "/inject/audio?target=ears&user=bo",
            b"RIFF",
            Some("audio/wav"),
        )
        .await,
    );
    accepted(
        &s.bin(
            "/inject/audio?target=connector-discord&user=cy",
            b"RIFF",
            Some("audio/wav"),
        )
        .await,
    );
    accepted(
        &s.bin(
            "/inject/audio?target=connector-discord",
            b"RIFF",
            Some("audio/wav"),
        )
        .await,
    );
    accepted(
        &s.bin("/inject/image?user=im", b"x", Some("image/png"))
            .await,
    );
    let rest: Vec<Value> = s.of("inject.request").split_off(n);
    let shape: Vec<(String, Option<Value>, Value)> = rest
        .iter()
        .map(|v| {
            (
                v["target"].as_str().unwrap().to_string(),
                v.get("meta").cloned(),
                v["remember"].clone(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            (
                "ears".into(),
                Some(json!({"user": "alice", "source": "desktop"})),
                json!(false)
            ),
            ("ears".into(), Some(json!({"user": "al"})), json!(false)),
            ("ears".into(), Some(json!({"source": "a-1"})), json!(false)),
            ("ears".into(), Some(json!({"user": "bo"})), json!(false)),
            (
                "connector-discord".into(),
                Some(json!({"user": "cy"})),
                json!(false)
            ),
            ("connector-discord".into(), None, json!(false)),
            ("eyes".into(), Some(json!({"user": "im"})), json!(false)),
        ]
    );
    assert!(rest.iter().all(|v| v["kind"]
        == if v["target"] == "eyes" {
            "image"
        } else {
            "audio"
        }));
    // The member order is the schema's: user before source.
    assert!(
        s.entries()[n]
            .1
            .contains(r#""meta":{"user":"alice","source":"desktop"},"remember":false"#)
    );
}

// @spec DASH-SRV-INJ-005, DSRV-RTE-022
#[tokio::test]
async fn the_query_is_read_as_url_search_params_reads_it() {
    let s = site().await;
    let q = |query: &'static str| {
        let s = &s;
        async move {
            let before = s.of("inject.request").len();
            accepted(
                &s.bin(&format!("/inject/audio?{query}"), b"x", Some("audio/wav"))
                    .await,
            );
            let mut all = s.of("inject.request");
            assert_eq!(all.len(), before + 1, "{query}");
            all.pop().unwrap()
        }
    };
    let user = |v: &Value| v.get("meta").and_then(|m| m.get("user")).cloned();
    // An empty `user` is none, whatever follows it.
    assert_eq!(user(&q("user=").await), None);
    assert_eq!(user(&q("user=&user=a").await), None);
    assert_eq!(user(&q("user=a&user=b").await), Some(json!("a")));
    assert_eq!(user(&q("user=a+b%20c%C3%A9").await), Some(json!("a b cé")));
    assert_eq!(user(&q("x=1&user=%zz").await), Some(json!("%zz")));
    assert_eq!(user(&q("user=%E0%A4%A").await), Some(json!("\u{fffd}%A")));
    assert_eq!(user(&q("%75ser=pct").await), Some(json!("pct")));
    // `remember` is true for `1` and `true` alone, and the first of a repeated parameter counts.
    for (query, want) in [
        ("remember=1", true),
        ("remember=true", true),
        ("remember=TRUE", false),
        ("remember=True", false),
        ("remember=yes", false),
        ("remember=0", false),
        ("remember=", false),
        ("remember", false),
        ("remember=1&remember=0", true),
        ("remember=0&remember=1", false),
        ("remember=%31", true),
        ("remember=tru%65", true),
        ("remember=1%20", false),
    ] {
        assert_eq!(q(query).await["remember"], json!(want), "{query}");
    }
    // The first `level` counts, and a parameter no one reads is ignored.
    assert_eq!(q("level=service&level=bus").await["kind"], "audio");
    q("nothing=at-all&level=service").await;
    let r = s
        .bin(
            "/inject/audio?level=bus&level=service",
            b"x",
            Some("audio/wav"),
        )
        .await;
    assert_eq!(r.status, 400);
}

// @spec DASH-SRV-UPL-003, DSRV-RTE-023
#[tokio::test]
async fn a_store_that_fails_is_503_upload_store_unavailable_and_publishes_nothing() {
    let s = site().await;
    s.bus.set_fail_upload(true);
    for (path, ty) in BIN {
        let n = s.failed_lines();
        let r = s.bin(path, b"RIFF", Some(ty)).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (503, "upload store unavailable"),
            "{path}"
        );
        assert_eq!(r.header("content-type").as_deref(), Some(TEXT));
        assert_eq!(s.failed_lines(), n, "a 503 is not a failed request");
    }
    s.nothing();
    // The store is back: the next request is accepted.
    s.bus.set_fail_upload(false);
    accepted(&s.bin("/inject/image", b"x", Some("image/png")).await);
}

// @spec DSRV-RTE-024, DSRV-RTE-013
#[tokio::test]
async fn a_publish_that_fails_after_the_upload_was_stored_is_a_500_and_the_upload_stays() {
    let s = site().await;
    s.bus.set_fail_append(true);
    for (n, (path, ty)) in BIN.iter().enumerate() {
        let lines = s.failed_lines();
        let r = s.bin(path, b"RIFF", Some(ty)).await;
        assert_eq!(r.status, 500, "{path}");
        assert_eq!(r.header("content-type"), None);
        assert_eq!(r.text(), "Error: connect ECONNREFUSED 127.0.0.1:1");
        assert_eq!(s.failed_lines(), lines + 1);
        assert_eq!(
            s.bus.uploads().len(),
            n + 1,
            "the stored upload is left to its expiry"
        );
    }
    assert!(s.entries().is_empty());
}

// @spec DSRV-RTE-001, DSRV-RTE-021, DASH-HOST-002
#[tokio::test]
async fn the_binary_routes_are_exact_posts_on_the_full_surface_and_the_lan_listener_answers_404() {
    let s = site().await;
    let auth = bearer();
    for (path, ty) in BIN {
        for (method, p) in [
            ("GET", path.to_string()),
            ("HEAD", path.to_string()),
            ("PUT", path.to_string()),
            ("DELETE", path.to_string()),
            ("POST", format!("{path}/")),
            ("POST", format!("{path}x")),
        ] {
            let r = raw(
                s.port(),
                method,
                &p,
                &[("authorization", &auth), ("content-type", ty)],
                b"x",
            )
            .await;
            assert_eq!(r.status, 404, "{method} {p}");
            assert_eq!(r.header("content-type"), None);
        }
        let r = s.bin(&format!("/a/..{path}"), b"x", Some(ty)).await;
        assert_eq!(r.status, 202, "{path}");
        for headers in [
            vec![("content-type", ty)],
            vec![("authorization", auth.as_str()), ("content-type", ty)],
        ] {
            let r = raw(s.lan(), "POST", path, &headers, b"x").await;
            assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{path}");
            assert_eq!(r.header("content-type"), None);
        }
        for origin in ["http://evil.example", "null"] {
            let r = raw(
                s.port(),
                "POST",
                path,
                &[
                    ("authorization", &auth),
                    ("origin", origin),
                    ("content-type", ty),
                ],
                b"x",
            )
            .await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (403, "forbidden"),
                "{path} {origin}"
            );
        }
    }
    assert_eq!(
        s.bus.uploads().len(),
        2,
        "only the two accepted requests stored anything"
    );
}

// @spec DSRV-RTE-025, DASH-SRV-UPL-001, DASH-SRV-UPL-002
#[test]
fn the_limits_are_read_from_dashboard_inject_of_the_config_with_its_defaults_and_nothing_else() {
    use cohost_dashboard::uploads::Uploads;
    let d = Uploads::default();
    assert_eq!(
        (d.max_image_bytes, d.max_audio_bytes, d.ttl_ms),
        (8 * 1024 * 1024, 25 * 1024 * 1024, 300_000)
    );
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_seeded(dir.path(), None, true);
    let cfg = store.lock().unwrap().config().unwrap();
    let u = Uploads::from_config(&cfg).unwrap();
    assert_eq!(
        (u.max_image_bytes, u.max_audio_bytes, u.ttl_ms),
        (8388608, 26214400, 300000)
    );
    let custom = json!({"dashboard": {"inject": {"max_image_bytes": 100, "max_audio_bytes": 200, "ttl_ms": 5000}}});
    let u = Uploads::from_config(&custom).unwrap();
    assert_eq!(
        (u.max_image_bytes, u.max_audio_bytes, u.ttl_ms),
        (100, 200, 5000)
    );
    // The environment is not read.
    // SAFETY: no other test reads these names.
    unsafe {
        std::env::set_var("INJECT_MAX_IMAGE_BYTES", "1");
        std::env::set_var("INJECT_TTL_MS", "3");
    }
    let u = Uploads::from_config(&cfg).unwrap();
    assert_eq!((u.max_image_bytes, u.ttl_ms), (8388608, 300000));
    // zod's `.int()` takes a whole number however it is written (`5.0`, `1e3`) up to the largest safe integer, and refuses the rest.
    let whole = json!({"dashboard": {"inject": {"max_image_bytes": 5.0, "max_audio_bytes": 1e3, "ttl_ms": 9007199254740991u64}}});
    let u = Uploads::from_config(&whole).unwrap();
    assert_eq!(
        (u.max_image_bytes, u.max_audio_bytes, u.ttl_ms),
        (5, 1000, 9007199254740991)
    );
    for bad in [
        json!(0),
        json!(0.0),
        json!(-5),
        json!(1.5),
        json!("8"),
        json!(null),
        json!(9007199254740992u64),
        json!(1e300),
    ] {
        let cfg = json!({"dashboard": {"inject": {"max_image_bytes": bad, "max_audio_bytes": 2, "ttl_ms": 3}}});
        let e = Uploads::from_config(&cfg).unwrap_err();
        assert!(e.contains("max_image_bytes"), "{bad}: {e}");
    }
}
