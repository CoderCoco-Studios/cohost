//! `POST /sink`, `POST /control`, `POST /mouth/routing` and `POST /tools/answer`, the routes that read a body and publish. Ported from the
//! sink, control and 413 cases of `routes.test.ts`, `say-body.test.ts`, `routing.test.ts` and `tools.test.ts` (DASH-SRV-HTTP-004, -007,
//! -008, -011, -017, DASH-SAY-001 to -009, -024, DASH-SAY-SINK-005 to -008, DASH-SRV-SINK-002, -003, DASH-SRV-ROUTE-001 to -003,
//! DASH-SET-TOOL-001, -002) with the rules of the crate (DSRV-RTE-001, -012, -013, DSRV-HTTP-008). Where Node's text comes from the
//! JavaScript engine or zod the tests compare the status, the content type and the prefix Node builds, not the engine's text.
mod common;
use cohost_bus::transport::EventStream;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use common::fake_bus::FakeBus;
use common::*;
use serde_json::{Value, json};
use std::sync::Arc;
use tracing::instrument::WithSubscriber;

/// A valid line id: a say needs one (DASH-SAY-002).
const ID: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

struct Site {
    l: Listeners,
    bus: Arc<FakeBus>,
    log: Arc<Capture>,
    _dir: tempfile::TempDir,
}

async fn site() -> Site {
    site_with(Timeouts::default()).await
}

async fn site_with(timeouts: Timeouts) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let bus = FakeBus::new();
    let mut app = build_app(
        open_store(dir.path(), Some(TOKEN)),
        dir.path().join("ui"),
        dir.path().join("docs"),
    );
    app.bus = bus.clone();
    let app = Arc::new(app);
    let (dispatch, log) = logged(dir.path());
    let l = start_listeners(ListenerOptions {
        router: routes::router(app),
        bind: "127.0.0.1".into(),
        port: 0,
        lan_port: 0,
        lan_host: Some("127.0.0.1".into()),
        allowed_hosts: vec![],
        timeouts,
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

    /// `POST path` with the token and the body as text.
    async fn post(&self, path: &str, body: &str) -> Resp {
        let auth = bearer();
        raw(
            self.port(),
            "POST",
            path,
            &[("authorization", &auth)],
            body.as_bytes(),
        )
        .await
    }

    async fn post_json(&self, path: &str, body: &Value) -> Resp {
        self.post(path, &body.to_string()).await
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

    fn failed_lines(&self) -> usize {
        self.log
            .entries()
            .iter()
            .filter(|e| e["msg"] == "request failed")
            .count()
    }
}

/// Sends each body to `path` and expects a 400 with the text and nothing published.
async fn refused(s: &Site, path: &str, content_type: Option<&str>, bodies: &[(Value, &str)]) {
    for (body, text) in bodies {
        let r = s.post_json(path, body).await;
        assert_eq!((r.status, r.text().as_str()), (400, *text), "{body}");
        assert_eq!(r.header("content-type").as_deref(), content_type, "{body}");
    }
    assert!(s.entries().is_empty(), "nothing is published");
}

// ------------------------------------------------------------------------------------------------------------------- /sink

// @spec DASH-SRV-SINK-002
#[tokio::test]
async fn a_sink_report_publishes_voice_playing_or_voice_done_and_answers_204_without_a_token_on_both_listeners()
 {
    let s = site().await;
    for port in [s.port(), s.lan()] {
        let a = raw(
            port,
            "POST",
            "/sink",
            &[],
            br#"{"event":"playing","id":"a1","seq":0,"extra":1}"#,
        )
        .await;
        let b = raw(
            port,
            "POST",
            "/sink",
            &[],
            br#"{"event":"done","id":"a1","seq":2}"#,
        )
        .await;
        for r in [&a, &b] {
            assert_eq!((r.status, r.text().as_str()), (204, ""));
            assert_eq!(r.header("content-type"), None);
        }
    }
    let one = [
        ("voice.playing", r#"{"id":"a1","seq":0,"sink":"dashboard"}"#),
        ("voice.done", r#"{"id":"a1","seq":2,"sink":"dashboard"}"#),
    ];
    let expected: Vec<(String, String)> = one
        .iter()
        .chain(one.iter())
        .map(|(t, d)| (t.to_string(), d.to_string()))
        .collect();
    assert_eq!(s.entries(), expected);
}

// @spec DASH-SRV-SINK-003
#[tokio::test]
async fn a_sink_event_other_than_playing_or_done_is_400_with_its_text_and_publishes_nothing() {
    let s = site().await;
    let text = "event must be 'playing' or 'done'";
    for b in [
        json!({"event": "pause", "id": "a", "seq": 0}),
        json!({"id": "a", "seq": 0}),
        json!({"event": null}),
        json!({"event": ["playing"]}),
        json!([]),
        json!(7),
        json!("playing"),
    ] {
        let r = s.post_json("/sink", &b).await;
        assert_eq!((r.status, r.text().as_str()), (400, text), "{b}");
        assert_eq!(r.header("content-type"), None, "{b}");
    }
    assert!(s.entries().is_empty());
}

// @spec DASH-SAY-SINK-005
#[tokio::test]
async fn a_sink_report_with_no_seq_or_a_bad_one_is_400_ahead_of_any_500_and_publishes_nothing() {
    let s = site().await;
    let text = "seq must be a non-negative integer";
    for seq in [
        None,
        Some(json!(-1)),
        Some(json!(1.5)),
        Some(json!("1")),
        Some(json!(null)),
        Some(json!(true)),
        Some(json!([0])),
    ] {
        for event in ["playing", "done"] {
            let mut b = json!({"event": event, "id": "a1", "preview": false});
            if let Some(q) = &seq {
                b["seq"] = q.clone();
            }
            let r = s.post_json("/sink", &b).await;
            assert_eq!((r.status, r.text().as_str()), (400, text), "{b}");
            assert_eq!(r.header("content-type"), None);
        }
    }
    // The event is judged first.
    let r = s.post("/sink", r#"{"event":"x"}"#).await;
    assert_eq!(r.text(), "event must be 'playing' or 'done'");
    assert!(s.entries().is_empty());
    // A whole number written with a fraction or an exponent is a whole number to JavaScript.
    for seq in ["2.0", "1e2", "-0", "0"] {
        let r = s
            .post(
                "/sink",
                &format!(r#"{{"event":"playing","id":"a","seq":{seq}}}"#),
            )
            .await;
        assert_eq!(r.status, 204, "{seq}");
    }
}

// @spec DASH-SAY-SINK-006, DASH-SAY-SINK-007, DASH-SAY-SINK-008
#[tokio::test]
async fn a_sink_done_forwards_interrupted_texts_final_and_a_previews_flag() {
    let s = site().await;
    let post = |b: Value| {
        let s = &s;
        async move { s.post_json("/sink", &b).await.status }
    };
    assert_eq!(
        post(json!({"event":"done","id":"a1","seq":1,"interrupted":true,"spokenText":"one two","unsaidText":"three"})).await,
        204
    );
    assert_eq!(
        post(json!({"event":"done","id":"a2","seq":0,"interrupted":true})).await,
        204
    );
    assert_eq!(
        post(json!({"event":"done","id":"a3","seq":3,"final":true})).await,
        204
    );
    assert_eq!(
        post(json!({"event":"playing","id":"p1","seq":0,"preview":true})).await,
        204
    );
    assert_eq!(
        post(json!({"event":"done","id":"p1","seq":0,"preview":true})).await,
        204
    );
    assert_eq!(
        s.of("voice.done"),
        vec![
            json!({"id":"a1","seq":1,"sink":"dashboard","interrupted":true,"spokenText":"one two","unsaidText":"three"}),
            json!({"id":"a2","seq":0,"sink":"dashboard","interrupted":true}),
            json!({"id":"a3","seq":3,"sink":"dashboard","final":true}),
            json!({"id":"p1","seq":0,"sink":"dashboard","preview":true}),
        ]
    );
    assert_eq!(
        s.of("voice.playing"),
        vec![json!({"id":"p1","seq":0,"sink":"dashboard","preview":true})]
    );
}

// @spec DASH-SRV-HTTP-004, DSRV-RTE-012, DSRV-RTE-014, DSRV-RTE-015
#[tokio::test]
async fn a_sink_body_that_is_no_json_or_that_its_schema_refuses_is_a_500_with_a_request_failed_line_and_publishes_nothing()
 {
    let s = site().await;
    let mut bad: Vec<(String, &str)> = vec![
        ("{nope".into(), "SyntaxError"),
        ("".into(), "SyntaxError"),
        ("null".into(), "TypeError"),
    ];
    for b in [
        json!({"event":"playing","seq":0}),
        json!({"event":"playing","id":7,"seq":0}),
        json!({"event":"playing","id":"a","seq":0,"preview":false}),
        json!({"event":"playing","id":"a","seq":0,"preview":null}),
        json!({"event":"done","id":"a","seq":0,"final":"yes"}),
        json!({"event":"done","id":"a","seq":0,"spokenText":"x"}),
        json!({"event":"done","id":"a","seq":0,"interrupted":null}),
    ] {
        bad.push((b.to_string(), "["));
    }
    for (n, (body, prefix)) in bad.iter().enumerate() {
        let r = s.post("/sink", body).await;
        assert_eq!(r.status, 500, "{body}");
        assert_eq!(r.header("content-type"), None, "{body}");
        assert!(r.text().starts_with(prefix), "{body}: {}", r.text());
        assert_eq!(s.failed_lines(), n + 1, "{body}");
    }
    assert!(s.entries().is_empty());
}

// @spec DASH-SRV-HTTP-011, DASH-SRV-HTTP-018
#[tokio::test]
async fn a_body_over_64_kib_is_413_and_one_that_is_not_utf8_is_400_on_every_one_of_the_four_routes()
{
    let s = site().await;
    let big = format!(r#"{{"event":"playing","id":"{}"}}"#, "a".repeat(64 * 1024));
    for path in ["/sink", "/control", "/mouth/routing", "/tools/answer"] {
        let r = s.post(path, &big).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (413, "body too large"),
            "{path}"
        );
        assert_eq!(r.header("content-type"), None, "{path}");
        assert_eq!(r.header("connection").as_deref(), Some("close"), "{path}");
        let auth = bearer();
        let r = raw(
            s.port(),
            "POST",
            path,
            &[("authorization", &auth)],
            &[b'{', 0xff, b'}'],
        )
        .await;
        assert_eq!(r.status, 400, "{path}");
        assert!(r.text().contains("not valid UTF-8"), "{path}");
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
    }
    assert!(s.entries().is_empty());
}

// ----------------------------------------------------------------------------------------------------------------- /control

// @spec DASH-SRV-HTTP-007, DASH-SRV-HTTP-008, DASH-SRV-HTTP-017
#[tokio::test]
async fn control_publishes_the_command_with_its_members_and_answers_204_except_for_a_say() {
    let s = site().await;
    for b in [
        json!({"cmd": "mute"}),
        json!({"cmd": "pause", "target": "cortex"}),
        json!({"cmd": "resume", "target": "mouth", "ignored": 1}),
        json!({"cmd": "forget_context"}),
        json!({"cmd": "reload_personality"}),
    ] {
        let r = s.post_json("/control", &b).await;
        assert_eq!((r.status, r.text().as_str()), (204, ""), "{b}");
        assert_eq!(r.header("content-type"), None);
    }
    assert_eq!(
        s.entries(),
        vec![
            ("control".to_string(), r#"{"cmd":"mute"}"#.to_string()),
            (
                "control".to_string(),
                r#"{"cmd":"pause","target":"cortex"}"#.to_string()
            ),
            (
                "control".to_string(),
                r#"{"cmd":"resume","target":"mouth"}"#.to_string()
            ),
            (
                "control".to_string(),
                r#"{"cmd":"forget_context"}"#.to_string()
            ),
            (
                "control".to_string(),
                r#"{"cmd":"reload_personality"}"#.to_string()
            ),
        ]
    );
}

// @spec DASH-SAY-001, DASH-SRV-HTTP-017
#[tokio::test]
async fn a_say_with_a_uuid_v4_id_publishes_it_unchanged_and_answers_202_with_the_id_and_its_route_stays()
 {
    let s = site().await;
    for id in [ID.to_string(), ID.to_uppercase()] {
        let r = s
            .post_json(
                "/control",
                &json!({"cmd":"say","id":id,"text":"hello","route":["discord"]}),
            )
            .await;
        assert_eq!(r.status, 202);
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(r.header("cache-control"), None);
        assert_eq!(r.text(), json!({"id": id}).to_string());
    }
    assert_eq!(
        s.entries()[0].1,
        format!(r#"{{"cmd":"say","text":"hello","route":["discord"],"id":"{ID}"}}"#)
    );
    let r = s
        .post_json(
            "/control",
            &json!({"cmd":"say","id":ID,"text":"x","route":null}),
        )
        .await;
    assert_eq!(r.status, 202, "a null route is no route");
    assert_eq!(s.of("control").last().unwrap().get("route"), None);
    let r = s.post_json("/control", &json!({"cmd":"mute"})).await;
    assert_eq!(r.status, 204);
}

// @spec DASH-SAY-002
#[tokio::test]
async fn a_say_with_no_id_or_an_id_that_is_not_a_uuid_v4_is_400_and_publishes_nothing() {
    let s = site().await;
    let t = "a say needs an id that is a UUID version 4";
    let bodies: Vec<(Value, &str)> = vec![
        json!({"cmd":"say","text":"hi"}),
        json!({"cmd":"say","text":"hi","id":""}),
        json!({"cmd":"say","text":"hi","id":"line-1"}),
        json!({"cmd":"say","text":"hi","id":"1b4e28ba-2fa1-11d2-883f-0016d3cca427"}),
        json!({"cmd":"say","text":"hi","id":"1b4e28ba-2fa1-41d2-c83f-0016d3cca427"}),
        json!({"cmd":"say","text":"hi","id":format!("{{{ID}}}")}),
        json!({"cmd":"say","text":"hi","id":7}),
        json!({"cmd":"say","text":"hi","id":null}),
    ]
    .into_iter()
    .map(|b| (b, t))
    .collect();
    refused(&s, "/control", Some("text/plain"), &bodies).await;
}

// @spec DASH-SAY-003
#[tokio::test]
async fn a_say_with_no_text_or_a_blank_one_is_400_and_blank_is_what_javascripts_trim_removes() {
    let s = site().await;
    let t = "a say needs a non-blank text";
    let mut bodies: Vec<(Value, &str)> = vec![
        (json!({"cmd":"say","id":ID}), t),
        (json!({"cmd":"say","id":ID,"text":""}), t),
        (json!({"cmd":"say","id":ID,"text":"   "}), t),
        (json!({"cmd":"say","id":ID,"text":"\n\t "}), t),
        (json!({"cmd":"say","id":ID,"text":null}), t),
        (json!({"cmd":"say","id":ID,"text":5}), t),
        (
            json!({"cmd":"say","id":ID,"text":"\u{a0}\u{feff}\u{2028}\u{3000}"}),
            t,
        ),
    ];
    // The id is judged first.
    bodies.push((
        json!({"cmd":"say","text":""}),
        "a say needs an id that is a UUID version 4",
    ));
    refused(&s, "/control", Some("text/plain"), &bodies).await;
    // U+0085 is not whitespace to JavaScript: that text is not blank.
    let r = s
        .post_json("/control", &json!({"cmd":"say","id":ID,"text":"\u{85}"}))
        .await;
    assert_eq!(r.status, 202);
}

// @spec DASH-SAY-004
#[tokio::test]
async fn a_say_addressed_to_a_target_other_than_cortex_is_400_and_one_to_cortex_or_none_is_accepted()
 {
    let s = site().await;
    let t = "a say's target can only be cortex";
    let bad: Vec<(Value, &str)> = ["voice", "mouth", ""]
        .iter()
        .map(|x| (json!({"cmd":"say","id":ID,"text":"hi","target":x}), t))
        .chain([(json!({"cmd":"say","id":ID,"text":"hi","target":null}), t)])
        .collect();
    refused(&s, "/control", Some("text/plain"), &bad).await;
    for b in [
        json!({"cmd":"say","id":ID,"text":"hi","target":"cortex"}),
        json!({"cmd":"say","id":ID,"text":"hi"}),
    ] {
        assert_eq!(s.post_json("/control", &b).await.status, 202);
    }
    assert_eq!(s.of("control").len(), 2);
}

// @spec DASH-SAY-005
#[tokio::test]
async fn a_preview_not_routed_to_the_dashboard_alone_or_a_dashboard_route_without_a_preview_is_400()
{
    let s = site().await;
    let preview = "a preview's route can only be [\"dashboard\"]";
    let only = "the route [\"dashboard\"] is only for a preview";
    let bodies: Vec<(Value, &str)> = vec![
        (
            json!({"cmd":"say","id":ID,"text":"hi","preview":true,"route":["discord"]}),
            preview,
        ),
        (
            json!({"cmd":"say","id":ID,"text":"hi","preview":true,"route":["dashboard","discord"]}),
            preview,
        ),
        (
            json!({"cmd":"say","id":ID,"text":"hi","preview":true,"route":[]}),
            preview,
        ),
        (
            json!({"cmd":"say","id":ID,"text":"hi","preview":true,"route":null}),
            preview,
        ),
        (
            json!({"cmd":"say","id":ID,"text":"hi","route":["dashboard"]}),
            only,
        ),
        (
            json!({"cmd":"say","id":ID,"text":"hi","preview":false,"route":["dashboard"]}),
            only,
        ),
        (json!({"cmd":"mute","route":["dashboard"]}), only),
    ];
    refused(&s, "/control", Some("text/plain"), &bodies).await;
}

// @spec DASH-SAY-006
#[tokio::test]
async fn voice_speed_preview_or_id_on_a_cmd_other_than_say_is_400_with_the_members_named_in_order()
{
    let s = site().await;
    let bodies: Vec<(Value, &str)> = vec![
        (
            json!({"cmd":"mute","voice":"af_heart"}),
            "voice is only for cmd \"say\"",
        ),
        (
            json!({"cmd":"unmute","speed":1.2}),
            "speed is only for cmd \"say\"",
        ),
        (
            json!({"cmd":"forget_context","preview":true}),
            "preview is only for cmd \"say\"",
        ),
        (
            json!({"cmd":"reload_personality","id":ID}),
            "id is only for cmd \"say\"",
        ),
        (
            json!({"id":ID,"speed":2,"cmd":"pause","voice":"x"}),
            "voice, speed, id are only for cmd \"say\"",
        ),
        (json!({"voice":null}), "voice is only for cmd \"say\""),
    ];
    refused(&s, "/control", Some("text/plain"), &bodies).await;
    assert_eq!(
        s.post_json("/control", &json!({"cmd":"mute"})).await.status,
        204
    );
}

// @spec DASH-SAY-007, DASH-SAY-024
#[tokio::test]
async fn a_preview_is_published_with_its_flag_routed_to_the_dashboard_alone_setting_that_route_when_there_is_none()
 {
    let s = site().await;
    for b in [
        json!({"cmd":"say","id":ID,"text":"hi","preview":true}),
        json!({"cmd":"say","id":ID,"text":"hi","preview":true,"route":["dashboard"]}),
    ] {
        let mut b = b;
        b["voice"] = json!("am_adam");
        b["speed"] = json!(1.5);
        let r = s.post_json("/control", &b).await;
        assert_eq!((r.status, r.text()), (202, json!({"id":ID}).to_string()));
    }
    assert_eq!(
        s.entries()[1].1,
        format!(
            r#"{{"cmd":"say","text":"hi","route":["dashboard"],"id":"{ID}","voice":"am_adam","speed":1.5,"preview":true}}"#
        )
    );
    assert_eq!(s.entries()[0].1, s.entries()[1].1);
}

// @spec DASH-SAY-008, DASH-SAY-009, DASH-SAY-024, DASH-SRV-HTTP-004, DSRV-RTE-012, DSRV-RTE-014, DSRV-RTE-015
#[tokio::test]
async fn what_the_event_schema_refuses_stays_a_500_with_a_request_failed_line_and_publishes_nothing()
 {
    let s = site().await;
    let mut bad = vec![
        json!({"cmd":"shout","text":"hi"}),
        json!({}),
        json!({"cmd":"say","id":ID,"text":"hi","route":"discord"}),
        json!({"cmd":"say","id":ID,"text":"hi","preview":false}),
        json!({"cmd":"say","id":ID,"text":"hi","voice":""}),
        json!({"cmd":"say","id":ID,"text":"hi","speed":4.5}),
        json!({"cmd":"say","id":ID,"text":"hi","speed":0.2}),
        json!({"cmd":"say","id":ID,"text":"hi","speed":"fast"}),
        json!({"cmd":"mute","text":3}),
        json!({"cmd":"mute","target":null}),
    ];
    bad.extend([json!([]), json!(7), json!("mute")]);
    for (n, b) in bad.iter().enumerate() {
        let r = s.post_json("/control", b).await;
        assert_eq!(r.status, 500, "{b}");
        assert_eq!(r.header("content-type"), None);
        assert!(r.text().starts_with("["), "{b}: {}", r.text());
        assert_eq!(s.failed_lines(), n + 1);
    }
    let r = s.post("/control", "null").await;
    assert_eq!(r.status, 500);
    assert!(r.text().starts_with("TypeError"), "{}", r.text());
    let r = s.post("/control", "{not json").await;
    assert_eq!(r.status, 500);
    assert!(r.text().starts_with("SyntaxError"), "{}", r.text());
    assert_eq!(s.failed_lines(), bad.len() + 2);
    assert!(s.entries().is_empty());
    // A say's voice and speed, unchanged, at the ends of their ranges.
    for extra in [
        json!({"voice":"af_bella(2)+af_sky","speed":0.25}),
        json!({"speed":4}),
    ] {
        let mut b = json!({"cmd":"say","id":ID,"text":"hi"});
        for (k, v) in extra.as_object().unwrap() {
            b[k] = v.clone();
        }
        assert_eq!(s.post_json("/control", &b).await.status, 202);
    }
    assert_eq!(s.of("control")[0]["voice"], "af_bella(2)+af_sky");
    assert_eq!(s.of("control")[1]["speed"], 4.0);
}

// @spec DASH-SRV-CTRL-011, DASH-SRV-CTRL-004
#[tokio::test]
async fn control_and_mouth_routing_answer_a_plain_401_and_the_tool_answer_a_json_401_before_the_body_is_read()
 {
    let s = site().await;
    for (path, json_401) in [
        ("/control", false),
        ("/mouth/routing", false),
        ("/tools/answer", true),
    ] {
        for auth in [
            None,
            Some("Bearer wrong"),
            Some(TOKEN),
            Some("Basic abc"),
            Some("Bearer "),
        ] {
            let headers: Vec<(&str, &str)> =
                auth.map(|a| ("authorization", a)).into_iter().collect();
            let r = raw(s.port(), "POST", path, &headers, b"{nope").await;
            assert_eq!(r.status, 401, "{path} {auth:?}");
            assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
            if json_401 {
                assert_eq!(r.text(), r#"{"ok":false,"detail":"unauthorized"}"#);
                assert_eq!(
                    r.header("content-type").as_deref(),
                    Some("application/json")
                );
                assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
            } else {
                assert_eq!(r.text(), "unauthorized");
                assert_eq!(r.header("content-type"), None);
            }
        }
        let big = vec![b'x'; 70 * 1024];
        let r = raw(s.port(), "POST", path, &[], &big).await;
        assert_eq!(r.status, 401, "{path}: the token is judged before the body");
    }
    // The token is judged before the body: an invalid body with it is a 400 or a 500.
    assert_eq!(s.post("/tools/answer", "not json").await.status, 400);
    assert_eq!(s.post("/mouth/routing", "not json").await.status, 400);
    assert_eq!(s.post("/control", "not json").await.status, 500);
    assert!(s.entries().is_empty());
}

// ------------------------------------------------------------------------------------------------------------ /mouth/routing

// @spec DASH-SRV-ROUTE-001
#[tokio::test]
async fn mouth_routing_publishes_set_routing_addressed_to_mouth_and_answers_204() {
    let s = site().await;
    let r = s
        .post_json(
            "/mouth/routing",
            &json!({"outputs":{"discord":{"enabled":false,"gain_db":-6},"dryrun":{"enabled":true}}}),
        )
        .await;
    assert_eq!((r.status, r.text().as_str()), (204, ""));
    assert_eq!(r.header("content-type"), None);
    assert_eq!(
        s.entries(),
        vec![(
            "control".to_string(),
            r#"{"cmd":"set_routing","target":"mouth","routing":{"discord":{"enabled":false,"gain_db":-6},"dryrun":{"enabled":true}}}"#
                .to_string()
        )]
    );
    // An unknown output id is mouth's to reject (MOUTH-LIVE-003); integer-like ids come first in JavaScript's order.
    let r = s
        .post_json(
            "/mouth/routing",
            &json!({"outputs":{"b":{},"2":{},"a":{"gain_db":12}}}),
        )
        .await;
    assert_eq!(r.status, 204);
    assert!(
        s.entries()[1]
            .1
            .ends_with(r#""routing":{"2":{},"b":{},"a":{"gain_db":12}}}"#)
    );
}

// @spec DASH-SRV-ROUTE-002, DSRV-RTE-018
#[tokio::test]
async fn a_routing_body_that_is_no_json_has_no_outputs_or_a_bad_entry_is_400_with_its_text_and_publishes_nothing()
 {
    let s = site().await;
    let r = s.post("/mouth/routing", "not json").await;
    assert_eq!((r.status, r.text().as_str()), (400, "body must be JSON"));
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    let r = s.post("/mouth/routing", "").await;
    assert_eq!((r.status, r.text().as_str()), (400, "body must be JSON"));
    let empty = ["outputs must name at least one output"];
    let r = s.post_json("/mouth/routing", &json!({"outputs": {}})).await;
    assert_eq!((r.status, r.text().as_str()), (400, empty[0]));
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    for b in [
        json!([]),
        json!({}),
        json!(null),
        json!(7),
        json!({"outputs": []}),
        json!({"outputs": null}),
        json!({"outputs": {"discord": {"enabled": "yes"}}}),
        json!({"outputs": {"discord": {"gain_db": "loud"}}}),
        json!({"outputs": {"discord": {"gain_db": 13}}}),
        json!({"outputs": {"discord": {"gain_db": -41}}}),
        json!({"outputs": {"discord": {"volume": 1}}}),
        json!({"outputs": {"discord": 5}}),
    ] {
        let r = s.post_json("/mouth/routing", &b).await;
        assert_eq!(r.status, 400, "{b}");
        assert!(r.text().starts_with("bad outputs: "), "{b}: {}", r.text());
        assert!(r.text().len() > "bad outputs: ".len());
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("text/plain; charset=utf-8"),
            "{b}"
        );
    }
    assert!(s.entries().is_empty());
}

// @spec DASH-SRV-ROUTE-003
#[tokio::test]
async fn the_dashboard_keeps_no_routing_state_get_mouth_routing_is_a_404() {
    let s = site().await;
    for method in ["GET", "HEAD", "PUT", "DELETE"] {
        let r = raw(s.port(), method, "/mouth/routing", &[], b"").await;
        assert_eq!(r.status, 404, "{method}");
    }
    assert_eq!(get(s.port(), "/services").await.status, 200);
}

// ------------------------------------------------------------------------------------------------------------ /tools/answer

// @spec DASH-SET-TOOL-001
#[tokio::test]
async fn a_tool_answer_publishes_exactly_id_and_allow_and_answers_202_with_an_empty_body() {
    let s = site().await;
    for allow in [true, false] {
        let r = s
            .post_json(
                "/tools/answer",
                &json!({"id": format!("call-{allow}"), "allow": allow}),
            )
            .await;
        assert_eq!((r.status, r.text().as_str()), (202, ""));
        assert_eq!(r.header("content-type"), None);
    }
    let r = s
        .post_json(
            "/tools/answer",
            &json!({"id":"x","allow":true,"injected":true,"origin":"dashboard"}),
        )
        .await;
    assert_eq!(r.status, 202);
    assert_eq!(
        s.entries(),
        vec![
            (
                "tool.answer".to_string(),
                r#"{"id":"call-true","allow":true}"#.to_string()
            ),
            (
                "tool.answer".to_string(),
                r#"{"id":"call-false","allow":false}"#.to_string()
            ),
            (
                "tool.answer".to_string(),
                r#"{"id":"x","allow":true}"#.to_string()
            ),
        ]
    );
    // No record is kept: a repeated answer is published again.
    for _ in 0..2 {
        assert_eq!(
            s.post_json("/tools/answer", &json!({"id":"gone","allow":true}))
                .await
                .status,
            202
        );
    }
    assert_eq!(s.of("tool.answer").len(), 5);
}

// @spec DASH-SET-TOOL-001
#[tokio::test]
async fn a_tool_answer_body_that_is_not_an_id_and_an_allow_is_400_with_its_text_and_publishes_nothing()
 {
    let s = site().await;
    let json_text = "body must be JSON";
    let obj_text = "body must be a JSON object";
    let shape = "body must be { id: string of 1 to 256 characters, allow: boolean }";
    for (body, text) in [
        ("not json", json_text),
        ("", json_text),
        ("[]", obj_text),
        ("null", obj_text),
        ("7", obj_text),
        ("\"s\"", obj_text),
        ("{}", shape),
        (r#"{"id":"a"}"#, shape),
        (r#"{"allow":true}"#, shape),
        (r#"{"id":7,"allow":true}"#, shape),
        (r#"{"id":null,"allow":true}"#, shape),
        (r#"{"id":"a","allow":"true"}"#, shape),
        (r#"{"id":"a","allow":1}"#, shape),
        (r#"{"id":"a","allow":null}"#, shape),
        (r#"{"id":["a"],"allow":true}"#, shape),
        (r#"{"id":"","allow":true}"#, shape),
    ] {
        let r = s.post("/tools/answer", body).await;
        assert_eq!((r.status, r.text().as_str()), (400, text), "{body}");
        assert_eq!(r.header("content-type"), None, "{body}");
    }
    assert!(s.entries().is_empty());
}

// @spec DASH-SET-TOOL-001
#[tokio::test]
async fn a_tool_answer_id_is_1_to_256_utf16_code_units() {
    let s = site().await;
    let answer = |id: String| {
        let s = &s;
        async move {
            s.post_json("/tools/answer", &json!({"id": id, "allow": true}))
                .await
                .status
        }
    };
    assert_eq!(answer("".into()).await, 400);
    assert_eq!(answer("a".repeat(256)).await, 202);
    assert_eq!(answer("a".repeat(257)).await, 400);
    // Two characters outside the basic plane are four code units: 128 of them are 256, and 129 are 258.
    assert_eq!(answer("\u{1f600}".repeat(128)).await, 202);
    assert_eq!(answer("\u{1f600}".repeat(129)).await, 400);
    // A lone surrogate is one code unit.
    let lone = format!(r#"{{"id":"{}\ud800","allow":false}}"#, "a".repeat(255));
    assert_eq!(s.post("/tools/answer", &lone).await.status, 202);
    let published = s
        .entries()
        .iter()
        .filter(|(t, _)| t == "tool.answer")
        .count();
    assert_eq!(published, 3);
}

// -------------------------------------------------------------------------------------------------------------------- surface

// @spec DSRV-RTE-001, DASH-HOST-002
#[tokio::test]
async fn the_routes_answer_their_method_and_exact_path_only_and_the_lan_listener_serves_the_sink_alone()
 {
    let s = site().await;
    let auth = bearer();
    for path in ["/sink", "/control", "/mouth/routing", "/tools/answer"] {
        let body: &[u8] = br#"{"event":"playing","id":"a","seq":0}"#;
        for (method, p) in [
            ("GET", path.to_string()),
            ("HEAD", path.to_string()),
            ("PUT", path.to_string()),
            ("PATCH", path.to_string()),
            ("POST", format!("{path}/")),
            ("POST", format!("{path}x")),
        ] {
            let r = raw(s.port(), method, &p, &[("authorization", &auth)], body).await;
            assert_eq!(r.status, 404, "{method} {p}");
            if method != "HEAD" {
                assert_eq!(r.text(), "not found");
            }
            assert_eq!(r.header("content-type"), None);
        }
        // The query is ignored; the path is the pathname of the URL.
        let r = raw(
            s.port(),
            "POST",
            &format!("{path}?x=1"),
            &[("authorization", &auth)],
            body,
        )
        .await;
        assert_ne!(r.status, 404, "{path} with a query");
        let r = raw(
            s.port(),
            "POST",
            &format!("/a/..{path}"),
            &[("authorization", &auth)],
            body,
        )
        .await;
        assert_ne!(r.status, 404, "{path} after a dot segment");
    }
    for path in ["/control", "/mouth/routing", "/tools/answer"] {
        let r = raw(s.lan(), "POST", path, &[("authorization", &auth)], b"{}").await;
        assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{path}");
    }
    let r = raw(
        s.lan(),
        "POST",
        "/sink?x=1",
        &[],
        br#"{"event":"playing","id":"a","seq":0}"#,
    )
    .await;
    assert_eq!(r.status, 204);
}

// @spec DASH-HOST-005, DASH-SET-TOOL-002
#[tokio::test]
async fn a_foreign_origin_is_403_on_all_four_routes_even_with_the_token_and_the_pages_own_origin_is_served()
 {
    let s = site().await;
    let auth = bearer();
    let own = format!("http://127.0.0.1:{}", s.port());
    let sink = br#"{"event":"playing","id":"a","seq":0}"#;
    for path in ["/sink", "/control", "/mouth/routing", "/tools/answer"] {
        for origin in ["http://evil.example", "null", "https://127.0.0.1"] {
            let r = raw(
                s.port(),
                "POST",
                path,
                &[("authorization", &auth), ("origin", origin)],
                sink,
            )
            .await;
            assert_eq!(
                (r.status, r.text().as_str()),
                (403, "forbidden"),
                "{path} {origin}"
            );
        }
    }
    let r = raw(
        s.lan(),
        "POST",
        "/sink",
        &[("origin", "http://evil.example")],
        sink,
    )
    .await;
    assert_eq!(r.status, 403);
    assert!(s.entries().is_empty());
    let r = raw(
        s.port(),
        "POST",
        "/tools/answer",
        &[("authorization", &auth), ("origin", &own)],
        br#"{"id":"own","allow":true}"#,
    )
    .await;
    assert_eq!(r.status, 202);
}

// ------------------------------------------------------------------------------------------------------------------- bus down

// @spec DSRV-RTE-013, DASH-SRV-HTTP-004
#[tokio::test]
async fn a_publish_that_fails_is_a_500_with_the_error_text_of_the_bus_and_a_request_failed_line() {
    let s = site().await;
    s.bus.set_fail_append(true);
    let bodies = [
        ("/sink", r#"{"event":"playing","id":"a","seq":0}"#),
        ("/control", r#"{"cmd":"mute"}"#),
        (
            "/control",
            &format!(r#"{{"cmd":"say","id":"{ID}","text":"hi"}}"#),
        ),
        (
            "/mouth/routing",
            r#"{"outputs":{"discord":{"enabled":true}}}"#,
        ),
        ("/tools/answer", r#"{"id":"a","allow":true}"#),
    ];
    for (n, (path, body)) in bodies.iter().enumerate() {
        let r = s.post(path, body).await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (500, "Error: connect ECONNREFUSED 127.0.0.1:1"),
            "{path}"
        );
        assert_eq!(r.header("content-type"), None);
        assert_eq!(s.failed_lines(), n + 1);
    }
    s.bus.set_fail_append(false);
    assert_eq!(s.post("/control", r#"{"cmd":"mute"}"#).await.status, 204);
}

/// A raw connection to the site's full surface, to send requests on one connection and read each answer.
async fn connect(s: &Site) -> tokio::net::TcpStream {
    tokio::net::TcpStream::connect(("127.0.0.1", s.port()))
        .await
        .unwrap()
}

fn post_head(s: &Site, path: &str, length: usize) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {length}\r\n\r\n",
        s.port()
    )
}

// @spec DASH-SRV-CTRL-011, DSRV-HTTP-009
#[tokio::test]
async fn the_gates_refusal_of_a_request_that_is_still_sending_a_large_body_is_answered_with_connection_close_and_ends_with_the_connection_closed()
 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let s = site_with(Timeouts {
        linger: std::time::Duration::from_millis(300),
        ..Timeouts::default()
    })
    .await;
    for path in ["/control", "/mouth/routing", "/tools/answer"] {
        let mut c = connect(&s).await;
        c.write_all(post_head(&s, path, 10 * 1024 * 1024).as_bytes())
            .await
            .unwrap();
        // The listener discards what it can and then drops the connection, so a late write may be refused.
        let _ = c.write_all(&vec![b'z'; 100 * 1024]).await;
        let r = read_response(&mut c).await;
        assert_eq!(r.status, 401, "{path}");
        assert_eq!(r.header("connection").as_deref(), Some("close"), "{path}");
        assert_eq!(r.header("keep-alive"), None, "{path}");
        let mut rest = Vec::new();
        let end = tokio::time::timeout(std::time::Duration::from_secs(5), c.read_to_end(&mut rest))
            .await
            .expect("the server closed the connection instead of reading the body to its end");
        assert!(end.is_ok(), "{path}: the connection ends cleanly");
        assert!(rest.is_empty(), "{path}");
    }
}

// @spec DSRV-HTTP-009
#[tokio::test]
async fn the_gates_refusal_of_a_request_with_no_body_or_a_complete_one_keeps_the_connection_and_advertises_it()
 {
    use tokio::io::AsyncWriteExt;
    let s = site().await;
    for (path, body) in [
        ("/control", ""),
        ("/control", r#"{"cmd":"mute"}"#),
        ("/tools/answer", r#"{"id":"a","allow":true}"#),
    ] {
        let mut c = connect(&s).await;
        for round in 0..2 {
            c.write_all(post_head(&s, path, body.len()).as_bytes())
                .await
                .unwrap();
            c.write_all(body.as_bytes()).await.unwrap();
            let r = read_response(&mut c).await;
            assert_eq!(r.status, 401, "{path} {body} round {round}");
            assert_eq!(r.header("connection"), None, "{path} {body}");
            assert_eq!(r.header("keep-alive").as_deref(), Some("timeout=5"));
        }
    }
    assert!(s.entries().is_empty());
}

// @spec DSRV-RTE-015, DSRV-RTE-016
#[tokio::test]
async fn the_issues_a_refused_payload_is_answered_with_hold_a_path_and_a_message_and_no_zod_code() {
    let s = site().await;
    for (path, body, issue_path) in [
        ("/sink", json!({"event":"playing","seq":0}), json!(["id"])),
        ("/control", json!({"cmd":"mute","text":3}), json!(["text"])),
    ] {
        let r = s.post_json(path, &body).await;
        assert_eq!(r.status, 500, "{path}");
        assert!(r.text().starts_with('['), "{path}: {}", r.text());
        let issues: Value = serde_json::from_str(&r.text()).unwrap();
        let first = &issues.as_array().unwrap()[0];
        assert_eq!(first["path"], issue_path, "{path}");
        assert!(first["message"].as_str().is_some_and(|m| !m.is_empty()));
        let mut keys: Vec<&String> = first.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["message", "path"],
            "{path}: no code of zod's is written"
        );
    }
}

/// `levels` arrays inside one another.
fn nested(levels: usize) -> String {
    format!("{}{}", "[".repeat(levels), "]".repeat(levels))
}

// @spec DSRV-RTE-017
#[tokio::test]
async fn a_body_nested_past_the_limit_is_answered_as_a_body_json_refuses_on_each_route() {
    let s = site().await;
    let deep = nested(600);
    for (path, body) in [
        (
            "/sink",
            format!(r#"{{"event":"playing","id":"a","seq":0,"x":{deep}}}"#),
        ),
        ("/control", format!(r#"{{"cmd":"mute","x":{deep}}}"#)),
    ] {
        let r = s.post(path, &body).await;
        assert_eq!(r.status, 500, "{path}");
        assert_eq!(r.header("content-type"), None, "{path}");
        assert!(r.text().starts_with("SyntaxError: "), "{path}");
    }
    let r = s
        .post(
            "/mouth/routing",
            &format!(r#"{{"outputs":{{"discord":{{"enabled":true}}}},"x":{deep}}}"#),
        )
        .await;
    assert_eq!((r.status, r.text().as_str()), (400, "body must be JSON"));
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    let r = s
        .post(
            "/tools/answer",
            &format!(r#"{{"id":"a","allow":true,"x":{deep}}}"#),
        )
        .await;
    assert_eq!((r.status, r.text().as_str()), (400, "body must be JSON"));
    assert_eq!(s.failed_lines(), 2);
    assert!(s.entries().is_empty(), "nothing is published");
}
