//! The pick-list routes and the audio route, over stand-in upstreams on ephemeral ports. Ported from `options.test.ts` and the
//! `/audio` tests of `routes.test.ts` (DASH-SET-OPT-001 to -005, DASH-SRV-SINK-001, DASH-SRV-HTTP-004), with the limits that Node's
//! route does not have (DSRV-UP-001 to DSRV-UP-010).
mod common;
use cohost_config::egress::ServiceUrls;
use cohost_dashboard::listeners::{ListenerOptions, Listeners, Timeouts, start_listeners};
use cohost_dashboard::routes;
use cohost_dashboard::upstream::{Limits, Upstream};
use cohost_store::paths::store_file;
use cohost_store::store::Store;
use common::fake_upstream::*;
use common::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::instrument::WithSubscriber;

struct Site {
    l: Listeners,
    dir: tempfile::TempDir,
    store: Arc<Mutex<Store>>,
    log: Arc<Capture>,
}

/// A site whose app reaches the given upstreams: `tts`, `ollama` and `voice` are base addresses; `limits` replaces the real ones.
#[derive(Default)]
struct Wiring {
    tts: Option<String>,
    ollama: Option<String>,
    voice: Option<String>,
    limits: Option<Limits>,
    engine: Option<&'static str>,
}

const CLOSED: &str = "http://127.0.0.1:1";

async fn site(w: Wiring) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store_seeded(dir.path(), Some(TOKEN), true);
    if let Some(engine) = w.engine {
        let r = store
            .lock()
            .unwrap()
            .set_key(
                "voice.engine",
                &json!(engine),
                &cohost_store::store::WriteOptions::default(),
            )
            .unwrap();
        assert!(
            matches!(r, cohost_store::store::WriteResult::Committed { .. }),
            "{r:?}"
        );
    }
    let mut app = build_app(
        store.clone(),
        dir.path().join("ui"),
        dir.path().join("docs"),
    );
    app.urls = ServiceUrls {
        tts: w.tts.unwrap_or_else(|| CLOSED.into()),
        stt: CLOSED.into(),
        ollama: w.ollama.unwrap_or_else(|| CLOSED.into()),
    };
    app.voice_url = w.voice.unwrap_or_else(|| CLOSED.into());
    app.upstream = Upstream::new(w.limits.unwrap_or_default());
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
    Site { l, dir, store, log }
}

impl Site {
    fn port(&self) -> u16 {
        self.l.full_addr.port()
    }
    fn lan(&self) -> u16 {
        self.l.lan_addr.port()
    }
    fn failed(&self) -> Vec<Value> {
        self.log
            .entries()
            .into_iter()
            .filter(|e| e["msg"] == "request failed")
            .collect()
    }
}

fn json_of(r: &Resp) -> Value {
    serde_json::from_str(&r.text()).unwrap_or_else(|e| panic!("{e}: {}", r.text()))
}

fn detail(r: &Resp) -> String {
    let b = json_of(r);
    assert_eq!(b["ok"], false, "{b}");
    b["detail"].as_str().unwrap().to_string()
}

fn headers_of(r: &Resp) -> Vec<String> {
    let mut n: Vec<String> = r
        .names()
        .into_iter()
        .filter(|h| {
            !matches!(
                h.as_str(),
                "date" | "connection" | "keep-alive" | "content-length" | "transfer-encoding"
            )
        })
        .collect();
    n.sort();
    n
}

fn voices(list: Value) -> Handler {
    json_answer(200, &json!({ "voices": list }).to_string())
}

fn models(names: &[&str]) -> Handler {
    let m: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "size": 1}))
        .collect();
    json_answer(200, &json!({ "models": m }).to_string())
}

fn small(options_ms: u64, options_bytes: usize, audio_ms: u64, audio_bytes: usize) -> Limits {
    Limits {
        options_deadline: Duration::from_millis(options_ms),
        options_max_bytes: options_bytes,
        audio_deadline: Duration::from_millis(audio_ms),
        audio_max_bytes: audio_bytes,
        audio_concurrency: 16,
    }
}

// ----------------------------------------------------------------------------------------------------------- the pick lists

// @spec DASH-SET-OPT-001
#[tokio::test]
async fn voices_are_fetched_from_the_tts_server_and_answered_sorted_without_duplicates_and_uncached()
 {
    let up = fake(voices(json!([
        "bf_emma", "af_bella", "af_bella", "am_adam"
    ])))
    .await;
    let s = site(Wiring {
        tts: Some(up.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(r.text(), r#"{"voices":["af_bella","am_adam","bf_emma"]}"#);
    assert_eq!(up.targets(), ["GET /v1/audio/voices"]);
}

// @spec DASH-SET-OPT-002
#[tokio::test]
async fn models_are_fetched_from_ollama_and_answered_sorted_with_each_name_as_often_as_it_is_listed()
 {
    let up = fake(models(&[
        "qwen3:8b",
        "llama3.2:3b",
        "qwen3:8b",
        "nomic-embed-text:latest",
    ]))
    .await;
    let s = site(Wiring {
        ollama: Some(up.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/options/models").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(
        r.text(),
        r#"{"models":["llama3.2:3b","nomic-embed-text:latest","qwen3:8b","qwen3:8b"]}"#
    );
    assert_eq!(up.targets(), ["GET /api/tags"]);
}

// @spec DASH-SET-OPT-001, DASH-SET-OPT-002
#[tokio::test]
async fn the_lists_are_sorted_by_utf16_code_unit_not_by_code_point() {
    // U+FF5E is one code unit (0xFF5E); U+1F600 is the pair 0xD83D 0xDE00, which sorts before it in JavaScript and after it by code point.
    let up = fake(voices(json!(["\u{ff5e}", "\u{1f600}", "z", "Z", "é"]))).await;
    let ollama = fake(models(&["\u{ff5e}", "\u{1f600}", "z", "Z"])).await;
    let s = site(Wiring {
        tts: Some(up.url.clone()),
        ollama: Some(ollama.url.clone()),
        ..Default::default()
    })
    .await;
    let v = json_of(&get(s.port(), "/options/voices").await);
    assert_eq!(
        v,
        json!({"voices": ["Z", "z", "é", "\u{1f600}", "\u{ff5e}"]})
    );
    let m = json_of(&get(s.port(), "/options/models").await);
    assert_eq!(m, json!({"models": ["Z", "z", "\u{1f600}", "\u{ff5e}"]}));
}

// @spec DASH-SET-OPT-001
#[tokio::test]
async fn a_voice_id_that_is_half_of_a_surrogate_pair_is_listed_as_its_escape() {
    let up = fake(json_answer(
        200,
        r#"{"voices":["b","\ud800","a","\ud800"]}"#,
    ))
    .await;
    let s = site(Wiring {
        tts: Some(up.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.text(), r#"{"voices":["a","b","\ud800"]}"#);
}

// @spec DASH-SET-OPT-001, DASH-SET-OPT-002
#[tokio::test]
async fn the_upstream_address_is_fixed_and_no_header_of_the_request_reaches_it() {
    let evil = fake(voices(json!(["evil"]))).await;
    let tts = fake(voices(json!(["ok"]))).await;
    let ollama = fake(models(&["ok"])).await;
    let s = site(Wiring {
        tts: Some(tts.url.clone()),
        ollama: Some(ollama.url.clone()),
        ..Default::default()
    })
    .await;
    let q = evil.url.replace(':', "%3A").replace('/', "%2F");
    for p in [
        format!("/options/voices?url={q}&host={q}"),
        "/options/voices?../../etc".to_string(),
    ] {
        let r = raw(
            s.port(),
            "GET",
            &p,
            &[
                ("Authorization", "Bearer secret-caller-token"),
                ("Cookie", "a=b"),
                ("X-Forwarded-Host", &evil.url),
            ],
            b"",
        )
        .await;
        assert_eq!(r.text(), r#"{"voices":["ok"]}"#, "{p}");
    }
    assert_eq!(
        get(s.port(), &format!("/options/models?url={q}"))
            .await
            .status,
        200
    );
    assert_eq!(evil.count(), 0, "the caller's address was never contacted");
    assert_eq!(
        tts.targets(),
        ["GET /v1/audio/voices", "GET /v1/audio/voices"]
    );
    assert_eq!(ollama.targets(), ["GET /api/tags"]);
}

// @spec DSRV-UP-001
#[tokio::test]
async fn an_upstream_request_carries_a_host_and_the_json_accept_and_nothing_else() {
    let tts = fake(voices(json!(["ok"]))).await;
    let s = site(Wiring {
        tts: Some(tts.url.clone()),
        ..Default::default()
    })
    .await;
    assert_eq!(get(s.port(), "/options/voices").await.status, 200);
    let mut names = tts.last().names();
    names.sort();
    assert_eq!(names, ["accept", "host"]);
    assert_eq!(tts.last().header("accept"), Some("application/json"));
    assert_eq!(
        tts.last().header("host"),
        Some(tts.url.trim_start_matches("http://"))
    );
}

// @spec DASH-SET-OPT-003, DASH-SET-OPT-001
#[tokio::test]
async fn an_unreachable_backing_server_is_502_naming_the_cause_and_uncached() {
    let s = site(Wiring::default()).await;
    for (route, text) in [
        ("/options/voices", "the voice server is unreachable"),
        ("/options/models", "Ollama is unreachable"),
    ] {
        let r = get(s.port(), route).await;
        assert_eq!(r.status, 502, "{route}");
        assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(detail(&r), text);
        assert_eq!(r.text(), format!(r#"{{"ok":false,"detail":"{text}"}}"#));
    }
}

// @spec DSRV-UP-002
#[tokio::test]
async fn an_address_that_is_not_http_or_holds_credentials_is_unreachable() {
    let tts = fake(voices(json!(["ok"]))).await;
    let with_credentials = tts.url.replace("http://", "http://user:pw@");
    for bad in [
        "https://127.0.0.1:1".to_string(),
        with_credentials,
        "ftp://127.0.0.1:1".into(),
        "not a url".into(),
        String::new(),
    ] {
        let s = site(Wiring {
            tts: Some(bad.clone()),
            ..Default::default()
        })
        .await;
        let r = get(s.port(), "/options/voices").await;
        assert_eq!(
            (r.status, detail(&r).as_str()),
            (502, "the voice server is unreachable"),
            "{bad}"
        );
    }
    assert_eq!(
        tts.count(),
        0,
        "the address with credentials was not requested"
    );
}

// @spec DASH-SET-OPT-003
#[tokio::test]
async fn a_non_2xx_answer_is_502_naming_the_status_not_the_upstreams_text_and_is_not_retried() {
    let leak = "UPSTREAM-STACKTRACE-/srv/kokoro/secret.py";
    let bad = fake(json_answer(503, &format!(r#"{{"error":"{leak}"}}"#))).await;
    let s = site(Wiring {
        tts: Some(bad.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(r.status, 502);
    assert_eq!(detail(&r), "the voice server answered 503");
    assert!(!r.text().contains(leak) && !s.log.text().contains(leak));
    assert_eq!(bad.count(), 1, "not retried");
    let down = fake(json_answer(404, "{}")).await;
    let s = site(Wiring {
        ollama: Some(down.url.clone()),
        ..Default::default()
    })
    .await;
    assert_eq!(
        detail(&get(s.port(), "/options/models").await),
        "Ollama answered 404"
    );
}

// @spec DASH-SET-OPT-003
#[tokio::test]
async fn a_redirect_is_not_followed_and_is_unreachable_with_a_location_or_without() {
    let target = fake(voices(json!(["x"]))).await;
    let location = format!("{}/v1/audio/voices", target.url);
    for status in [301u16, 302, 303, 307, 308] {
        let r = fake(answer(response(status, &[("location", &location)], b""))).await;
        let s = site(Wiring {
            tts: Some(r.url.clone()),
            ollama: Some(r.url.clone()),
            ..Default::default()
        })
        .await;
        let a = get(s.port(), "/options/voices").await;
        assert_eq!(
            (a.status, detail(&a).as_str()),
            (502, "the voice server is unreachable"),
            "{status}"
        );
        let b = get(s.port(), "/options/models").await;
        assert_eq!(
            (b.status, detail(&b).as_str()),
            (502, "Ollama is unreachable"),
            "{status}"
        );
    }
    assert_eq!(target.count(), 0, "the redirect target was never contacted");
    for (status, text) in [
        (302, "the voice server is unreachable"),
        (300, "the voice server answered 300"),
        (304, "the voice server answered 304"),
    ] {
        let bare = fake(answer(response(status, &[], b""))).await;
        let s = site(Wiring {
            tts: Some(bare.url.clone()),
            ..Default::default()
        })
        .await;
        assert_eq!(
            detail(&get(s.port(), "/options/voices").await),
            text,
            "{status} with no location"
        );
    }
}

// @spec DASH-SET-OPT-003
#[tokio::test]
async fn a_body_of_another_shape_is_502_with_its_own_text_and_never_echoes_the_body() {
    let leak = "ECHO-ME-NOT";
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "not json",
            format!("<html>{leak}</html>"),
            "the voice server answered something other than JSON",
        ),
        (
            "empty",
            String::new(),
            "the voice server answered something other than JSON",
        ),
        (
            "bom",
            "\u{feff}{\"voices\":[]}".into(),
            "the voice server answered something other than JSON",
        ),
        (
            "array",
            format!(r#"["{leak}"]"#),
            "the voice server answered a body that is not a voice list",
        ),
        (
            "null",
            "null".into(),
            "the voice server answered a body that is not a voice list",
        ),
        (
            "no voices",
            format!(r#"{{"other":"{leak}"}}"#),
            "the voice server answered a body that is not a voice list",
        ),
        (
            "voices not an array",
            format!(r#"{{"voices":"{leak}"}}"#),
            "the voice server answered a body that is not a voice list",
        ),
        (
            "voice not a string",
            r#"{"voices":["a",5]}"#.into(),
            "the voice server answered a body that is not a voice list",
        ),
        (
            "voice object",
            format!(r#"{{"voices":[{{"id":"{leak}"}}]}}"#),
            "the voice server answered a body that is not a voice list",
        ),
    ];
    for (name, body, text) in cases {
        let up = fake(json_answer(200, &body)).await;
        let s = site(Wiring {
            tts: Some(up.url.clone()),
            ..Default::default()
        })
        .await;
        let r = get(s.port(), "/options/voices").await;
        assert_eq!(r.status, 502, "{name}");
        assert_eq!(detail(&r), text, "{name}");
        assert!(
            !r.text().contains(leak) && !s.log.text().contains(leak),
            "{name}"
        );
    }
    let m: Vec<(&str, &str)> = vec![
        ("no models", r#"{"x":1}"#),
        ("models not an array", r#"{"models":"m"}"#),
        ("entry without name", r#"{"models":[{"model":"m"}]}"#),
        ("name not a string", r#"{"models":[{"name":5}]}"#),
        ("entry a string", r#"{"models":["m"]}"#),
        ("top-level array", r#"[{"name":"m"}]"#),
    ];
    for (name, body) in m {
        let up = fake(json_answer(200, body)).await;
        let s = site(Wiring {
            ollama: Some(up.url.clone()),
            ..Default::default()
        })
        .await;
        let r = get(s.port(), "/options/models").await;
        assert_eq!(
            (r.status, detail(&r).as_str()),
            (502, "Ollama answered a body that is not a model list"),
            "{name}"
        );
    }
}

// @spec DSRV-UP-009
#[tokio::test]
async fn a_body_nested_more_than_512_levels_is_502_as_a_body_that_is_not_json() {
    let deep = format!(r#"{{"voices":{}{}}}"#, "[".repeat(600), "]".repeat(600));
    let up = fake(json_answer(200, &deep)).await;
    let s = site(Wiring {
        tts: Some(up.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(
        (r.status, detail(&r).as_str()),
        (502, "the voice server answered something other than JSON")
    );
}

// @spec DASH-SET-OPT-004
#[tokio::test]
async fn an_answer_over_1_mib_is_502_declared_or_streamed_and_one_just_under_is_served() {
    let big = fake(json_answer(
        200,
        &json!({"voices": ["v".repeat(1024 * 1024 + 10)]}).to_string(),
    ))
    .await;
    let streamed = fake(streamed(
        "content-type: application/json\r\n",
        vec![b'v'; 64 * 1024],
        40,
        false,
    ))
    .await;
    let s = site(Wiring {
        tts: Some(big.url.clone()),
        ollama: Some(streamed.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(
        (r.status, detail(&r).as_str()),
        (502, "the voice server answered more than 1 MiB")
    );
    let r = get(s.port(), "/options/models").await;
    assert_eq!(
        (r.status, detail(&r).as_str()),
        (502, "Ollama answered more than 1 MiB")
    );
    let pad = "v".repeat(1024 * 1024 - 64);
    let fits = fake(json_answer(200, &json!({"voices": [pad]}).to_string())).await;
    let s = site(Wiring {
        tts: Some(fits.url.clone()),
        ..Default::default()
    })
    .await;
    assert_eq!(get(s.port(), "/options/voices").await.status, 200);
}

// @spec DASH-SET-OPT-004
#[tokio::test]
async fn a_body_that_ends_before_its_declared_length_is_502_dropped() {
    let cut = fake(Arc::new(|_, mut s| {
        Box::pin(async move {
            use tokio::io::AsyncWriteExt;
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\nconnection: close\r\n\r\n{\"voices\"")
                .await;
            let _ = s.shutdown().await;
        })
    }))
    .await;
    let s = site(Wiring {
        tts: Some(cut.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(
        (r.status, detail(&r).as_str()),
        (502, "the voice server dropped the answer")
    );
}

// @spec DASH-SET-OPT-003
#[tokio::test]
async fn an_upstream_that_does_not_answer_within_the_deadline_is_502_naming_it_and_a_stalled_body_too()
 {
    let hang = fake(silent()).await;
    let slow = fake(streamed(
        "content-type: application/json\r\n",
        br#"{"voices":["#.to_vec(),
        1,
        true,
    ))
    .await;
    let s = site(Wiring {
        tts: Some(hang.url.clone()),
        ollama: Some(slow.url.clone()),
        limits: Some(small(150, 1024 * 1024, 30_000, 1024)),
        ..Default::default()
    })
    .await;
    let t = Instant::now();
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(
        (r.status, detail(&r).as_str()),
        (502, "the voice server did not answer within 0.15 s")
    );
    let r = get(s.port(), "/options/models").await;
    assert_eq!(
        (r.status, detail(&r).as_str()),
        (502, "Ollama did not answer within 0.15 s")
    );
    assert!(t.elapsed() < Duration::from_secs(3));
}

// @spec DSRV-UP-010
#[test]
fn the_default_limits_are_the_real_ones() {
    let l = Limits::default();
    assert_eq!(l.options_deadline, Duration::from_secs(3));
    assert_eq!(l.options_max_bytes, 1_048_576);
    assert_eq!(l.audio_deadline, Duration::from_secs(30));
    assert_eq!(l.audio_max_bytes, 67_108_864);
    assert_eq!(l.audio_concurrency, 16);
}

// @spec DASH-SET-OPT-004
#[tokio::test]
async fn the_lan_listener_and_other_methods_do_not_reach_the_pick_lists() {
    let up = fake(json_answer(
        200,
        r#"{"voices":["a"],"models":[{"name":"m"}]}"#,
    ))
    .await;
    let s = site(Wiring {
        tts: Some(up.url.clone()),
        ollama: Some(up.url.clone()),
        ..Default::default()
    })
    .await;
    for p in ["/options/voices", "/options/models"] {
        let r = get(s.lan(), p).await;
        assert_eq!((r.status, r.text().as_str()), (404, "not found"), "{p}");
    }
    for m in ["POST", "PUT", "DELETE", "HEAD"] {
        let r = raw(s.port(), m, "/options/voices", &[], b"").await;
        assert_eq!(
            (r.status, r.text().as_str()),
            (404, if m == "HEAD" { "" } else { "not found" }),
            "{m}"
        );
    }
    for p in ["/options/other", "/options/", "/options"] {
        assert_eq!(get(s.port(), p).await.status, 404, "{p}");
    }
    assert_eq!(up.count(), 0);
}

// @spec DASH-SET-OPT-001, DASH-SET-OPT-005
#[tokio::test]
async fn while_the_engine_is_kokoro_the_voice_list_is_fetched_and_with_any_other_it_is_502_with_no_request()
 {
    let up = fake(voices(json!(["b", "a"]))).await;
    let s = site(Wiring {
        tts: Some(up.url.clone()),
        engine: Some("kokoro"),
        ..Default::default()
    })
    .await;
    assert_eq!(
        get(s.port(), "/options/voices").await.text(),
        r#"{"voices":["a","b"]}"#
    );
    assert_eq!(up.count(), 1);
    for engine in ["openai", "pocket", "stub"] {
        let s = site(Wiring {
            tts: Some(up.url.clone()),
            engine: Some(engine),
            ..Default::default()
        })
        .await;
        let r = get(s.port(), "/options/voices").await;
        assert_eq!(r.status, 502, "{engine}");
        assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
        assert_eq!(
            r.text(),
            format!(r#"{{"ok":false,"detail":"no voice list for engine {engine}"}}"#)
        );
    }
    assert_eq!(up.count(), 1, "no request reached the voice server");
}

// @spec DASH-SET-OPT-005, DASH-SET-OPT-001
#[tokio::test]
async fn the_engine_is_read_on_every_request() {
    let up = fake(voices(json!(["a"]))).await;
    let s = site(Wiring {
        tts: Some(up.url.clone()),
        engine: Some("kokoro"),
        ..Default::default()
    })
    .await;
    assert_eq!(get(s.port(), "/options/voices").await.status, 200);
    let r = s
        .store
        .lock()
        .unwrap()
        .set_key(
            "voice.engine",
            &json!("pocket"),
            &cohost_store::store::WriteOptions::default(),
        )
        .unwrap();
    assert!(
        matches!(r, cohost_store::store::WriteResult::Committed { .. }),
        "{r:?}"
    );
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(
        (r.status, detail(&r).as_str()),
        (502, "no voice list for engine pocket")
    );
    assert_eq!(up.count(), 1);
}

// @spec DASH-SET-OPT-001
#[tokio::test]
async fn a_configuration_the_store_refuses_is_a_500_with_its_text_and_no_request_is_made() {
    let up = fake(voices(json!(["a"]))).await;
    let s = site(Wiring {
        tts: Some(up.url.clone()),
        engine: Some("kokoro"),
        ..Default::default()
    })
    .await;
    let config = s.store.lock().unwrap().config().unwrap();
    let mut bad = config["voice"].clone();
    bad["engine"] = json!("nonsense");
    let db = rusqlite::Connection::open(store_file(&s.dir.path().join("data"))).unwrap();
    db.execute(
        "INSERT INTO sections (path, doc, updated_at) VALUES ('voice', ?1, 'now') ON CONFLICT (path) DO UPDATE SET doc = excluded.doc",
        [bad.to_string()],
    )
    .unwrap();
    db.execute(
        "UPDATE meta SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'revision'",
        (),
    )
    .unwrap();
    let r = get(s.port(), "/options/voices").await;
    assert_eq!(r.status, 500);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert!(
        detail(&r).starts_with("the stored settings fail the schema:\n"),
        "{}",
        r.text()
    );
    assert_eq!(up.count(), 0);
}

// ----------------------------------------------------------------------------------------------------------- the audio route

fn wav() -> Handler {
    answer(response(200, &[("content-type", "audio/wav")], b"RIFFDATA"))
}

// @spec DASH-SRV-SINK-001
#[tokio::test]
async fn audio_is_the_voice_services_status_content_type_and_bytes_uncached() {
    let v = fake(Arc::new(|hit: Hit, mut s| {
        Box::pin(async move {
            use tokio::io::AsyncWriteExt;
            let r = match hit.target.as_str() {
                "/audio/a1.wav" => response(200, &[("content-type", "audio/wav")], b"RIFFDATA"),
                "/audio/mp3" => response(200, &[("content-type", "audio/mpeg")], b"ID3"),
                "/audio/none" => response(200, &[], b"raw"),
                "/audio/err.wav" => response(500, &[("content-type", "text/plain")], b"boom"),
                _ => response(404, &[], b"gone"),
            };
            let _ = s.write_all(&r).await;
        })
    }))
    .await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/audio/a1.wav").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type").as_deref(), Some("audio/wav"));
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(r.body, b"RIFFDATA");
    let r = get(s.port(), "/audio/mp3").await;
    assert_eq!(
        (r.status, r.header("content-type").as_deref()),
        (200, Some("audio/mpeg"))
    );
    let r = get(s.port(), "/audio/none").await;
    assert_eq!(
        (
            r.status,
            r.header("content-type").as_deref(),
            r.body.as_slice()
        ),
        (200, Some("audio/wav"), &b"raw"[..]),
        "the default"
    );
    let r = get(s.port(), "/audio/err.wav").await;
    assert_eq!(
        (
            r.status,
            r.header("content-type").as_deref(),
            r.text().as_str()
        ),
        (500, Some("text/plain"), "boom")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let r = get(s.port(), "/audio/missing.wav").await;
    assert_eq!(
        (r.status, r.header("cache-control").as_deref()),
        (404, Some("no-store"))
    );
    assert!(s.failed().is_empty());
}

// @spec DASH-SRV-SINK-001
#[tokio::test]
async fn no_other_header_of_the_voice_service_is_passed_on() {
    let v = fake(answer(response(
        200,
        &[
            ("content-type", "audio/wav"),
            ("x-secret", "1"),
            ("content-disposition", "attachment"),
            ("etag", "\"a\""),
            ("set-cookie", "a=b"),
            ("cache-control", "max-age=99"),
        ],
        b"x",
    )))
    .await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/audio/a.wav").await;
    assert_eq!(headers_of(&r), ["cache-control", "content-type"]);
    assert_eq!(r.all("cache-control"), ["no-store"]);
}

// @spec DASH-SRV-SINK-001
#[tokio::test]
async fn the_query_is_dropped_and_no_header_of_the_request_is_sent_on() {
    let v = fake(wav()).await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        ..Default::default()
    })
    .await;
    let r = raw(
        s.port(),
        "GET",
        "/audio/a.wav?token=SECRET&x=1#frag",
        &[
            ("Authorization", "Bearer secret"),
            ("Cookie", "a=b"),
            ("Range", "bytes=0-1"),
            ("X-Forwarded-For", "9.9.9.9"),
            ("Accept", "text/html"),
        ],
        b"",
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(v.targets(), ["GET /audio/a.wav"]);
    let mut names = v.last().names();
    names.sort();
    assert_eq!(names, ["host"]);
}

// @spec DASH-SRV-SINK-001, DSRV-RTE-001
#[tokio::test]
async fn only_get_is_an_audio_request_head_and_the_other_methods_are_the_404() {
    let v = fake(wav()).await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        ..Default::default()
    })
    .await;
    for m in ["HEAD", "POST", "PUT", "DELETE", "PATCH"] {
        let r = raw(s.port(), m, "/audio/a.wav", &[], b"").await;
        assert_eq!(r.status, 404, "{m}");
        assert_eq!(r.text(), if m == "HEAD" { "" } else { "not found" }, "{m}");
    }
    assert_eq!(v.count(), 0);
}

// @spec DASH-SRV-SINK-001, DASH-HOST-002
#[tokio::test]
async fn both_listeners_serve_audio_and_neither_gates_it() {
    let v = fake(wav()).await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        ..Default::default()
    })
    .await;
    for port in [s.port(), s.lan()] {
        let r = get(port, "/audio/a.wav").await;
        assert_eq!(
            (r.status, r.body.as_slice()),
            (200, &b"RIFFDATA"[..]),
            "{port}"
        );
    }
    assert_eq!(v.count(), 2);
}

/// Each request target with the path the voice service must see, or `None` where the route does not answer it (the 404).
const PATHS: &[(&str, Option<&str>)] = &[
    ("/audio/a.wav", Some("/audio/a.wav")),
    ("/audio/", Some("/audio/")),
    ("/audio/?q", Some("/audio/")),
    ("/audio", None),
    ("/audio?x=1", None),
    ("/AUDIO/x", None),
    ("/audio//x", Some("/audio//x")),
    ("/audio/./x/../y", Some("/audio/y")),
    ("/audio/../health", None),
    ("/audio/%2e%2e/health", None),
    ("/audio/%2E%2E/%2e/y", None),
    ("/audio/..%2fx", Some("/audio/..%2fx")),
    ("/audio%2fx", None),
    ("//audio/x", None),
    ("/audio/..\\..\\x", None),
    ("/audio/a\\b", Some("/audio/a/b")),
    ("/audio/%41%zz", Some("/audio/%41%zz")),
    ("/audio/ü", Some("/audio/%C3%BC")),
    ("/audio/x%00", Some("/audio/x%00")),
];

// @spec DASH-SRV-SINK-001, DSRV-RTE-001
#[tokio::test]
async fn which_paths_are_audio_and_what_the_voice_service_is_sent_follow_new_url_and_reach_nothing_else()
 {
    let v = fake(wav()).await;
    let elsewhere = fake(wav()).await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        ..Default::default()
    })
    .await;
    for (target, want) in PATHS {
        let before = v.count();
        let r = raw(s.port(), "GET", target, &[], b"").await;
        match want {
            Some(path) => {
                assert_eq!(r.status, 200, "{target}: {}", r.text());
                assert_eq!(v.count(), before + 1, "{target}");
                assert_eq!(v.last().target, *path, "{target}");
            }
            None => {
                assert_eq!(v.count(), before, "{target}: reached the voice service");
                assert!(!(r.status == 200 && r.body == b"RIFFDATA"), "{target}");
                // Only a path that resolves to a route of its own (`/health`) is answered; every other one is the 404.
                let own = ["/audio/../health", "/audio/%2e%2e/health"];
                if own.contains(target) {
                    assert_eq!(r.status, 200, "{target}");
                } else {
                    assert_eq!(r.status, 404, "{target}: {}", r.text());
                }
            }
        }
    }
    // A request cannot choose another host or another path prefix, through the target or a header.
    for target in [
        "/audio/@evil.example/x",
        &format!("/audio/..%2f..%2f{}", elsewhere.url.replace("://", "/")),
    ] {
        let r = raw(
            s.port(),
            "GET",
            target,
            &[
                ("X-Forwarded-Host", &elsewhere.url),
                ("Origin", &elsewhere.url),
            ],
            b"",
        )
        .await;
        assert_eq!(r.status, 200, "{target}");
        assert!(
            v.last().target.starts_with("/audio/"),
            "{}",
            v.last().target
        );
    }
    assert_eq!(elsewhere.count(), 0);
    assert!(
        v.hits
            .lock()
            .unwrap()
            .iter()
            .all(|h| h.target.starts_with("/audio/"))
    );
}

// @spec DSRV-UP-007, DASH-SRV-HTTP-004
#[tokio::test]
async fn an_unreachable_voice_service_is_a_500_with_the_fetch_failed_text_and_a_request_failed_line()
 {
    let s = site(Wiring::default()).await;
    let r = get(s.port(), "/audio/a.wav?n=SECRET-NONCE").await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (500, "TypeError: fetch failed")
    );
    assert_eq!(r.header("content-type"), None);
    let failed = s.failed();
    assert_eq!(failed.len(), 1, "{}", s.log.text());
    assert_eq!(failed[0]["path"], "/audio/a.wav");
    assert!(!s.log.text().contains("SECRET-NONCE"));
    assert_eq!(
        get(s.port(), "/health").await.text(),
        "ok",
        "the server keeps serving"
    );
    let https = site(Wiring {
        voice: Some("https://127.0.0.1:1".into()),
        ..Default::default()
    })
    .await;
    assert_eq!(
        get(https.port(), "/audio/a.wav").await.text(),
        "TypeError: fetch failed"
    );
    // An answer that is not HTTP.
    let garbage = fake(answer(b"this is not http\r\n\r\n".to_vec())).await;
    let s = site(Wiring {
        voice: Some(garbage.url.clone()),
        ..Default::default()
    })
    .await;
    assert_eq!(
        get(s.port(), "/audio/a.wav").await.text(),
        "TypeError: fetch failed"
    );
}

// @spec DSRV-UP-007
#[tokio::test]
async fn a_target_that_would_leave_the_services_address_is_never_requested() {
    let elsewhere = fake(wav()).await;
    let up = Upstream::default();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let at = elsewhere.url.trim_start_matches("http://");
    // `<base><path>` where the path does not start with a slash can name another host: the client refuses it.
    for (base, path) in [
        ("http://127.0.0.1:1", format!("@{at}/audio/x")),
        ("http://127.0.0.1:1", format!(".evil.example/{at}")),
        (
            "http://127.0.0.1",
            format!(":{}/audio/x", at.rsplit(':').next().unwrap()),
        ),
    ] {
        let r = up.send(base, &path, None, deadline).await;
        assert!(r.is_err(), "{base}{path}");
    }
    assert_eq!(elsewhere.count(), 0);
}

// @spec DSRV-UP-008, DASH-SRV-HTTP-004
#[tokio::test]
async fn a_body_that_ends_before_its_declared_length_is_a_500_before_any_header_is_sent() {
    let cut = fake(Arc::new(|_, mut s| {
        Box::pin(async move {
            use tokio::io::AsyncWriteExt;
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: audio/wav\r\ncontent-length: 100\r\nconnection: close\r\n\r\nabc")
                .await;
            let _ = s.shutdown().await;
        })
    }))
    .await;
    let s = site(Wiring {
        voice: Some(cut.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/audio/cut.wav").await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (500, "TypeError: terminated")
    );
    assert_eq!(r.header("content-type"), None);
    assert_eq!(s.failed().len(), 1);
}

// @spec DSRV-UP-005
#[tokio::test]
async fn a_reply_over_the_cap_is_a_500_whether_declared_or_streamed_and_one_at_the_cap_is_served() {
    let cap = 64 * 1024;
    let declared = fake(answer(response(
        200,
        &[("content-type", "audio/wav")],
        &vec![b'a'; cap + 1],
    )))
    .await;
    let streamed = fake(streamed(
        "content-type: audio/wav\r\n",
        vec![b'a'; 16 * 1024],
        5,
        false,
    ))
    .await;
    let exact = fake(answer(response(
        200,
        &[("content-type", "audio/wav")],
        &vec![b'a'; cap],
    )))
    .await;
    let limits = small(3000, 1024, 30_000, cap);
    for (name, v) in [("declared", &declared), ("streamed", &streamed)] {
        let s = site(Wiring {
            voice: Some(v.url.clone()),
            limits: Some(limits),
            ..Default::default()
        })
        .await;
        let r = get(s.port(), "/audio/big.wav").await;
        assert_eq!(r.status, 500, "{name}");
        assert_eq!(
            r.text(),
            format!("Error: the voice service's reply is larger than {cap} bytes"),
            "{name}"
        );
        assert_eq!(r.header("content-type"), None, "{name}");
        assert_eq!(s.failed().len(), 1, "{name}: {}", s.log.text());
        assert_eq!(get(s.port(), "/health").await.text(), "ok");
    }
    let s = site(Wiring {
        voice: Some(exact.url.clone()),
        limits: Some(limits),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/audio/ok.wav").await;
    assert_eq!((r.status, r.body.len()), (200, cap));
}

// @spec DSRV-UP-006
#[tokio::test]
async fn a_reply_not_complete_within_the_deadline_is_a_500_whether_it_stalls_before_or_after_its_status()
 {
    let hang = fake(silent()).await;
    let slow = fake(streamed(
        "content-type: audio/wav\r\ncontent-length: 100\r\n",
        b"abc".to_vec(),
        1,
        true,
    ))
    .await;
    // A trickle that never stalls for long but never ends within the deadline.
    let trickle = fake(Arc::new(|_, mut s| {
        Box::pin(async move {
            use tokio::io::AsyncWriteExt;
            let _ = s
                .write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n")
                .await;
            for _ in 0..100 {
                if s.write_all(b"x").await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
    }))
    .await;
    let limits = small(3000, 1024, 400, 1024 * 1024);
    for (name, v) in [
        ("silent", &hang),
        ("stalled body", &slow),
        ("trickle", &trickle),
    ] {
        let s = site(Wiring {
            voice: Some(v.url.clone()),
            limits: Some(limits),
            ..Default::default()
        })
        .await;
        let t = Instant::now();
        let r = get(s.port(), "/audio/slow.wav").await;
        assert_eq!(r.status, 500, "{name}");
        assert_eq!(
            r.text(),
            "Error: the voice service's reply was not complete within 0.4 s",
            "{name}"
        );
        assert!(t.elapsed() < Duration::from_secs(3), "{name}");
        assert_eq!(s.failed().len(), 1, "{name}");
    }
}

// @spec DSRV-UP-003
#[tokio::test]
async fn a_redirect_is_passed_on_with_its_status_and_not_followed() {
    let target = fake(wav()).await;
    let r = fake(answer(response(
        302,
        &[
            ("location", &format!("{}/audio/x", target.url)),
            ("content-type", "text/html"),
        ],
        b"moved",
    )))
    .await;
    let s = site(Wiring {
        voice: Some(r.url.clone()),
        ..Default::default()
    })
    .await;
    let a = get(s.port(), "/audio/a.wav").await;
    assert_eq!(
        (
            a.status,
            a.header("content-type").as_deref(),
            a.header("location")
        ),
        (302, Some("text/html"), None)
    );
    assert_eq!(a.text(), "moved");
    assert_eq!(target.count(), 0);
}

// @spec DSRV-UP-004
#[tokio::test]
async fn no_accept_encoding_is_sent_and_a_content_encoding_is_not_decoded() {
    let gz = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
    let v = fake(answer(response(
        200,
        &[("content-type", "audio/wav"), ("content-encoding", "gzip")],
        &gz,
    )))
    .await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/audio/a.wav").await;
    assert_eq!((r.status, r.body), (200, gz));
    assert_eq!(v.last().header("accept-encoding"), None);
}

// @spec DSRV-UP-001
#[tokio::test]
async fn an_audio_request_is_plain_http_with_a_host_header_only() {
    let v = fake(wav()).await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        ..Default::default()
    })
    .await;
    let _ = get(s.port(), "/audio/a.wav").await;
    let _ = get(s.port(), "/audio/b.wav").await;
    assert_eq!(v.count(), 2);
    assert!(
        v.hits
            .lock()
            .unwrap()
            .iter()
            .all(|h| h.names() == ["host"] && h.method == "GET")
    );
}

// ------------------------------------------------------------------------------------------------- audio fetches at once

/// An upstream that answers `RIFFDATA` to each request once the gate has a permit for it.
fn gated(gate: Arc<tokio::sync::Semaphore>) -> Handler {
    Arc::new(move |_, mut s| {
        let gate = gate.clone();
        Box::pin(async move {
            use tokio::io::AsyncWriteExt;
            gate.acquire().await.unwrap().forget();
            let _ = s
                .write_all(&response(
                    200,
                    &[("content-type", "audio/wav")],
                    b"RIFFDATA",
                ))
                .await;
            let _ = s.shutdown().await;
        })
    })
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..200 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn at_once(n: usize, deadline_ms: u64) -> Limits {
    Limits {
        audio_concurrency: n,
        ..small(3000, 1024, deadline_ms, 1024 * 1024)
    }
}

// @spec DSRV-UP-011
#[tokio::test]
async fn the_request_after_the_bound_waits_for_a_fetch_to_end_and_then_completes_on_either_listener()
 {
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let v = fake(gated(gate.clone())).await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        limits: Some(at_once(2, 30_000)),
        ..Default::default()
    })
    .await;
    let (full, lan) = (s.port(), s.lan());
    let tasks: Vec<_> = [full, lan, full]
        .into_iter()
        .map(|p| tokio::spawn(async move { get(p, "/audio/a.wav").await }))
        .collect();
    until("two fetches started", || v.count() == 2).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(v.count(), 2, "the third request was not sent on");
    gate.add_permits(1);
    until("the waiting request's fetch started", || v.count() == 3).await;
    gate.add_permits(2);
    for t in tasks {
        let r = t.await.unwrap();
        assert_eq!((r.status, r.text().as_str()), (200, "RIFFDATA"));
    }
    assert!(s.failed().is_empty(), "{}", s.log.text());
}

// @spec DSRV-UP-011
#[tokio::test]
async fn a_waiting_request_that_is_dropped_leaves_the_queue_and_frees_no_fetch_it_did_not_hold() {
    use tokio::io::AsyncWriteExt;
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let v = fake(gated(gate.clone())).await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        limits: Some(at_once(1, 30_000)),
        ..Default::default()
    })
    .await;
    let port = s.port();
    let first = tokio::spawn(async move { get(port, "/audio/first.wav").await });
    until("the first fetch started", || v.count() == 1).await;
    // A second request waits, then its client goes away.
    let mut gone = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    gone.write_all(b"GET /audio/gone.wav HTTP/1.1\r\nhost: x\r\n\r\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(gone);
    tokio::time::sleep(Duration::from_millis(100)).await;
    // A third waits behind the first: the dropped one freed nothing.
    let third = tokio::spawn(async move { get(port, "/audio/third.wav").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(v.targets(), ["GET /audio/first.wav"]);
    gate.add_permits(1);
    assert_eq!(first.await.unwrap().status, 200);
    until("the third fetch started", || v.count() == 2).await;
    gate.add_permits(1);
    assert_eq!(third.await.unwrap().status, 200);
    // The dropped request never reached the voice service and left no permit held: a fourth is served at once.
    gate.add_permits(1);
    let fourth = tokio::time::timeout(Duration::from_secs(5), get(port, "/audio/fourth.wav"))
        .await
        .expect("a permit leaked");
    assert_eq!(fourth.status, 200);
    assert_eq!(
        v.targets(),
        [
            "GET /audio/first.wav",
            "GET /audio/third.wav",
            "GET /audio/fourth.wav"
        ]
    );
}

// @spec DSRV-UP-011, DSRV-UP-006
#[tokio::test]
async fn the_deadline_of_a_reply_starts_when_its_fetch_starts_and_not_while_it_waits() {
    let v = fake(Arc::new(|_, mut s| {
        Box::pin(async move {
            use tokio::io::AsyncWriteExt;
            tokio::time::sleep(Duration::from_millis(300)).await;
            let _ = s
                .write_all(&response(
                    200,
                    &[("content-type", "audio/wav")],
                    b"RIFFDATA",
                ))
                .await;
            let _ = s.shutdown().await;
        })
    }))
    .await;
    let s = site(Wiring {
        voice: Some(v.url.clone()),
        limits: Some(at_once(1, 450)),
        ..Default::default()
    })
    .await;
    let port = s.port();
    let t = Instant::now();
    let both =
        futures_util::future::join(get(port, "/audio/a.wav"), get(port, "/audio/b.wav")).await;
    assert!(
        t.elapsed() > Duration::from_millis(550),
        "they ran one after the other"
    );
    assert_eq!(
        (both.0.status, both.1.status),
        (200, 200),
        "{} {}",
        both.0.text(),
        both.1.text()
    );
    assert!(s.failed().is_empty(), "{}", s.log.text());
}

// @spec DSRV-UP-005
#[tokio::test]
async fn a_body_is_buffered_at_its_declared_length_and_never_grown_past_the_cap() {
    use cohost_dashboard::upstream::{declared_length, read_body};
    use tokio::io::AsyncWriteExt;
    // 100-byte chunks with a pause between them, so each is its own frame.
    let chunks = |head: &'static str, n: usize| -> Handler {
        Arc::new(move |_, mut s| {
            Box::pin(async move {
                let _ = s
                    .write_all(
                        format!("HTTP/1.1 200 OK\r\n{head}connection: close\r\n\r\n").as_bytes(),
                    )
                    .await;
                for _ in 0..n {
                    let _ = s.write_all(&[b'a'; 100]).await;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let _ = s.shutdown().await;
            })
        })
    };
    let read = |url: String, max: usize| async move {
        let up = Upstream::default();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let r = up.send(&url, "/x", None, deadline).await.unwrap();
        let declared = declared_length(r.headers());
        read_body(r.into_body(), deadline, max, declared).await
    };
    let declared = fake(chunks("content-length: 900\r\n", 9)).await;
    let body = read(declared.url.clone(), 1000).await.unwrap();
    assert_eq!((body.len(), body.capacity()), (900, 900));
    let undeclared = fake(chunks("", 9)).await;
    let body = read(undeclared.url.clone(), 1000).await.unwrap();
    assert_eq!(body.len(), 900);
    assert!(body.capacity() <= 1000, "{}", body.capacity());
}

// @spec DSRV-UP-013
#[tokio::test]
async fn a_reply_header_block_is_refused_only_at_hyper_s_limit_which_is_above_nodes_16_kib() {
    let with_header = |n: usize| {
        let big = "a".repeat(n);
        fake(answer(response(
            200,
            &[("content-type", "audio/wav"), ("x-padding", &big)],
            b"RIFFDATA",
        )))
    };
    // Past Node's 16 KiB and under hyper's: served.
    let served = with_header(20 * 1024).await;
    let s = site(Wiring {
        voice: Some(served.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/audio/a.wav").await;
    assert_eq!((r.status, r.text().as_str()), (200, "RIFFDATA"));
    // Past hyper's: the failure of a reply with no status line.
    let refused = with_header(1024 * 1024).await;
    let s = site(Wiring {
        voice: Some(refused.url.clone()),
        ..Default::default()
    })
    .await;
    let r = get(s.port(), "/audio/a.wav").await;
    assert_eq!(
        (r.status, r.text().as_str()),
        (500, "TypeError: fetch failed")
    );
    assert_eq!(s.failed().len(), 1);
}
