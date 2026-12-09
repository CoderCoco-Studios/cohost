//! `POST /inject/text` and `POST /inject/event`, ported from `inject.test.ts`, `inject-event.test.ts` and the text and event cases of
//! `inject-connector.test.ts` (DASH-SRV-INJ-001 to -004, -008, -009, -011, -012, MOD-TEST-002 to -006) with the rules of the crate
//! (DSRV-RTE-001, -013, -019, -020, DSRV-EVT-003, DSRV-HTTP-008, DSRV-JS-001, -002). The not-running refusal reads the feed's `services`
//! list, so a site starts its feed over a fake bus that already holds the heartbeats of the units a test needs. The binary routes
//! (`/inject/image`, `/inject/audio`) are a later slice.
mod common;
use cohost_bus::transport::EventStream;
use cohost_dashboard::bus::BusPort;
use cohost_dashboard::feed::{Feed, FeedOptions};
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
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
    "chat", "tools", "salience", "affect", "memory", "cortex", "voice", "avatar",
];

async fn site() -> Site {
    site_with(&ALL.iter().map(|u| (*u, "ready")).collect::<Vec<_>>()).await
}

/// A site whose feed has been seeded with one heartbeat for each `(unit, state)`; a unit not listed has none, so it is `unknown`.
async fn site_with(beats: &[(&str, &str)]) -> Site {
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

// @spec DASH-SRV-INJ-001, DSRV-RTE-019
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

// @spec DASH-SRV-INJ-003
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

// @spec MOD-TEST-005, DSRV-RTE-020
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

// @spec MOD-TEST-005, DSRV-RTE-020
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
    let found = paths(&r);
    assert!(found.starts_with(&["score".to_string()]), "{found:?}");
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

// @spec MOD-TEST-005, DSRV-RTE-020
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

// @spec DSRV-RTE-001, DSRV-RTE-019, DASH-HOST-002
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
