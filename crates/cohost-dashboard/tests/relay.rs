//! The renderer relay's core without a socket: a fake clock, a frame source the test drives and each socket's end of the writer, so
//! every rule of DASH-AV-AVR-001 to -035 that is not the transport's is judged deterministically. Ported from
//! `services/dashboard/test/{relay-messages,relay-status,relay-hardening,relay-socket}.test.ts`, whose fake clock and bus this follows
//! (DSRV-WS-002, DSRV-WS-009, DSRV-WS-011, DSRV-WS-012, DSRV-WS-014, DSRV-WS-015, DSRV-RTE-108 to -111).
mod common;
use cohost_dashboard::applied::AppliedView;
use cohost_dashboard::config::{Framing, Loadable};
use cohost_dashboard::events::Json;
use cohost_dashboard::relay::{
    Conn, Listener, Out, Refusal, Relay, RelayDeps, Slot, Ticket, address_key,
};
use common::fake_bus::FakeBus;
use common::fake_clock::{FakeClock, START};
use futures_util::FutureExt;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;

struct Rig {
    relay: Relay,
    clock: Arc<FakeClock>,
    bus: Arc<FakeBus>,
    applied: Arc<AppliedView>,
}

fn rig_with(dispatch: Option<&tracing::Dispatch>) -> Rig {
    let bus = FakeBus::new();
    let applied = Arc::new(AppliedView::new());
    let clock = FakeClock::new();
    let make = || {
        Relay::new(RelayDeps {
            bus: bus.clone(),
            applied: applied.clone(),
            clock: clock.clone(),
        })
    };
    let relay = match dispatch {
        Some(d) => tracing::dispatcher::with_default(d, make),
        None => make(),
    };
    Rig {
        relay,
        clock,
        bus,
        applied,
    }
}

fn rig() -> Rig {
    rig_with(None)
}

/// One socket as the relay sees it: the core's handle and the receiving end of what it asks the writer to do.
struct Sock {
    conn: Option<Conn>,
    rx: mpsc::UnboundedReceiver<Out>,
    pings: usize,
    closes: Vec<(u16, &'static str)>,
}

impl Sock {
    /// Completes every send the relay has handed out, one after the other as a writer that keeps up does, and returns the texts in the
    /// order they went out.
    fn pump(&mut self) -> Vec<String> {
        let mut texts = Vec::new();
        while let Ok(out) = self.rx.try_recv() {
            match out {
                Out::Text { msg, slot } => {
                    texts.push(msg);
                    self.conn.as_ref().unwrap().sent(slot, true);
                }
                Out::Ping => self.pings += 1,
                Out::Close { code, reason } => self.closes.push((code, reason)),
            }
        }
        texts
    }

    fn values(&mut self) -> Vec<Value> {
        self.pump()
            .iter()
            .map(|t| serde_json::from_str(t).unwrap())
            .collect()
    }

    /// The message types `pump` completed.
    fn types(&mut self) -> Vec<String> {
        self.values()
            .iter()
            .map(|v| v["type"].as_str().unwrap().to_string())
            .collect()
    }

    fn say(&self, text: &str) {
        self.conn.as_ref().unwrap().message(false, text);
    }

    fn terminated(&self) -> bool {
        self.conn
            .as_ref()
            .unwrap()
            .killed()
            .notified()
            .now_or_never()
            .is_some()
    }

    fn end(&mut self) {
        self.conn.take().unwrap().closed();
    }
}

impl Rig {
    fn try_join(&self, l: Listener, preview: bool, peer: &str) -> Result<Sock, Refusal> {
        let ticket: Ticket = self.relay.admit(l, preview, Some(peer))?;
        let (tx, rx) = mpsc::unbounded_channel();
        Ok(Sock {
            conn: Some(ticket.join(tx).expect("the relay runs")),
            rx,
            pings: 0,
            closes: Vec::new(),
        })
    }

    fn join(&self, l: Listener, preview: bool, peer: &str) -> Sock {
        self.try_join(l, preview, peer).expect("admitted")
    }

    /// A renderer page on the full surface from loopback, which has read its connect pair.
    fn page(&self) -> Sock {
        let mut s = self.join(Listener::Full, false, "127.0.0.1");
        assert_eq!(s.types(), ["view", "status"]);
        s
    }

    fn renderer(&self) -> Value {
        serde_json::from_str(&self.relay.renderer()).unwrap()
    }

    fn frames(&self, batch: Vec<Json>) {
        self.bus.deliver_frames(batch);
    }

    fn zoom(&self, zoom: f64) {
        self.applied.apply(
            &Framing {
                model: String::new(),
                zoom,
                offset_y: 0.0,
                turn: 0.0,
            },
            &[],
        );
    }
}

fn frame(over: Value) -> Json {
    let mut f = json!({
        "mouthOpen": 0, "mouthSmile": 0.15, "headX": 0, "headY": 0, "headZ": 0, "eyeX": 0, "eyeY": 0,
        "blink": 0, "emotion": "neutral", "intensity": 0, "expression": ""
    });
    for (k, v) in over.as_object().unwrap() {
        f[k] = v.clone();
    }
    Json::parse(&f.to_string()).unwrap()
}

fn report(over: Value) -> String {
    let mut m = json!({"type": "model", "version": "v1", "state": "ready", "detail": "ok"});
    for (k, v) in over.as_object().unwrap() {
        m[k] = v.clone();
    }
    m.to_string()
}

// ------------------------------------------------------------------------------------------------------ connect, messages, view

// @spec DASH-AV-AVR-005, DASH-AV-AVR-011
#[tokio::test]
async fn a_connecting_socket_gets_view_then_status_and_no_replayed_frame_and_frames_after_reach_it()
{
    let r = rig();
    let mut a = r.page();
    assert!(r.bus.reading());
    r.frames(vec![frame(json!({"mouthOpen": 0.1}))]);
    assert_eq!(a.types(), ["frame"]);
    let mut b = r.join(Listener::Lan, false, "127.0.0.1");
    assert_eq!(b.types(), ["view", "status"], "no frame is replayed");
    r.frames(vec![frame(json!({"mouthOpen": 0.7}))]);
    let got = b.values();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["frame"]["mouthOpen"], 0.7);
}

// @spec DASH-AV-AVR-006, DASH-AV-AVR-007, DSRV-RTE-109
#[tokio::test]
async fn view_and_status_are_the_documented_text_with_model_null_when_nothing_is_applied() {
    let r = rig();
    r.applied.apply(
        &Framing {
            model: String::new(),
            zoom: 1.25,
            offset_y: -0.1,
            turn: 15.0,
        },
        &[],
    );
    let mut s = r.join(Listener::Lan, false, "127.0.0.1");
    assert_eq!(
        s.pump(),
        [
            r#"{"type":"view","model":null,"framing":{"zoom":1.25,"offsetY":-0.1,"turn":15}}"#,
            r#"{"type":"status","state":"waiting","driver":null}"#
        ]
    );
}

// @spec DASH-AV-AVR-006
#[tokio::test]
async fn view_model_holds_the_version_a_preview_also_holds_the_name_and_a_page_never_does() {
    let r = rig();
    r.applied.apply(
        &Framing {
            model: "Aiko.vrm".into(),
            zoom: 1.0,
            offset_y: 0.0,
            turn: 0.0,
        },
        &[Loadable {
            name: "Aiko.vrm".into(),
            version: "v-1".into(),
        }],
    );
    let page = r.join(Listener::Full, false, "127.0.0.1").values();
    let lan_preview = r.join(Listener::Lan, true, "127.0.0.1").values();
    let preview = r.join(Listener::Full, true, "127.0.0.1").values();
    assert_eq!(page[0]["model"], json!({"version": "v-1"}));
    assert_eq!(
        lan_preview[0]["model"],
        json!({"version": "v-1"}),
        "preview=1 on the LAN listener is a page: no file name"
    );
    assert_eq!(
        preview[0]["model"],
        json!({"version": "v-1", "name": "Aiko.vrm"})
    );
}

// @spec DASH-AV-AVR-021
#[tokio::test]
async fn every_change_of_the_applied_view_pushes_a_view_to_every_open_socket_and_none_after_the_stop()
 {
    let r = rig();
    let mut a = r.page();
    let mut b = r.join(Listener::Lan, false, "127.0.0.1");
    b.pump();
    let mut p = r.join(Listener::Full, true, "127.0.0.1");
    p.pump();
    let list = [
        Loadable {
            name: "Aiko.vrm".into(),
            version: "v-1".into(),
        },
        Loadable {
            name: "Bea.vrm".into(),
            version: "v-2".into(),
        },
    ];
    r.applied.apply(
        &Framing {
            model: "Bea.vrm".into(),
            zoom: 2.0,
            offset_y: 0.0,
            turn: 30.0,
        },
        &list,
    );
    for s in [&mut a, &mut b] {
        assert_eq!(
            s.pump(),
            [
                r#"{"type":"view","model":{"version":"v-2"},"framing":{"zoom":2,"offsetY":0,"turn":30}}"#
            ]
        );
    }
    assert_eq!(
        p.values()[0]["model"],
        json!({"version": "v-2", "name": "Bea.vrm"})
    );
    // A replaced file gives the applied model a new version, which is a change too.
    let mut newer = list.clone();
    newer[1].version = "v-3".into();
    r.applied.refresh(&newer);
    assert_eq!(a.values()[0]["model"], json!({"version": "v-3"}));
    r.relay.stop();
    r.zoom(3.0);
    assert!(
        a.pump().is_empty(),
        "nothing is pushed once the relay has stopped"
    );
}

// ------------------------------------------------------------------------------------------------------------------- the state

// @spec DASH-AV-AVR-008, DASH-AV-AVR-007
#[tokio::test]
async fn state_is_live_while_a_frame_arrived_in_the_last_second_and_waiting_otherwise() {
    let r = rig();
    let mut a = r.page();
    r.clock.to_tick(1000);
    r.clock.advance(300);
    r.frames(vec![frame(json!({"mouthOpen": 0.2}))]);
    a.pump();
    r.clock.advance(700);
    assert_eq!(
        a.pump().last().unwrap(),
        r#"{"type":"status","state":"live","driver":null}"#
    );
    r.clock.advance(1000);
    assert_eq!(
        a.pump().last().unwrap(),
        r#"{"type":"status","state":"waiting","driver":null}"#
    );
}

// @spec DASH-AV-AVR-008, DASH-AV-AVR-020
#[tokio::test]
async fn state_is_off_while_a_driver_other_than_browser_was_seen_within_3_s_by_the_relays_own_clock()
 {
    let r = rig();
    let mut a = r.page();
    r.clock.to_tick(1000);
    r.relay.observe_state("vmc");
    r.clock.advance(1000);
    assert_eq!(
        a.pump(),
        [r#"{"type":"status","state":"off","driver":"vmc"}"#]
    );
    r.clock.advance(3000);
    assert_eq!(
        a.pump().last().unwrap(),
        r#"{"type":"status","state":"waiting","driver":null}"#
    );
    // A browser driver is never off: the state waits and names it.
    r.relay.observe_state("browser");
    r.clock.advance(1000);
    assert_eq!(
        a.pump(),
        [r#"{"type":"status","state":"waiting","driver":"browser"}"#]
    );
}

// @spec DASH-AV-AVR-008
#[tokio::test]
async fn a_frame_wins_over_a_non_browser_driver_and_live_names_that_driver() {
    let r = rig();
    let mut a = r.page();
    r.clock.to_tick(1000);
    r.relay.observe_state("vmc");
    r.clock.advance(300);
    r.frames(vec![frame(json!({}))]);
    a.pump();
    r.clock.advance(700);
    let got = a.pump();
    assert_eq!(
        got.iter().rfind(|t| t.contains("status")).unwrap(),
        r#"{"type":"status","state":"live","driver":"vmc"}"#
    );
}

// @spec DASH-AV-AVR-009
#[tokio::test]
async fn a_status_goes_to_every_socket_when_state_or_driver_changes_and_to_none_while_neither_does()
{
    let r = rig();
    let mut a = r.page();
    let mut b = r.join(Listener::Lan, false, "127.0.0.1");
    b.pump();
    r.clock.to_tick(1000);
    r.relay.observe_state("vmc");
    r.clock.advance(1000);
    for s in [&mut a, &mut b] {
        assert_eq!(
            s.pump(),
            [r#"{"type":"status","state":"off","driver":"vmc"}"#]
        );
    }
    for _ in 0..5 {
        r.relay.observe_state("vmc");
        r.clock.advance(1000);
    }
    for s in [&mut a, &mut b] {
        assert!(
            s.pump().is_empty(),
            "five ticks with no change sent no status"
        );
    }
    r.relay.observe_state("other");
    r.clock.advance(1000);
    for s in [&mut a, &mut b] {
        assert_eq!(
            s.pump(),
            [r#"{"type":"status","state":"off","driver":"other"}"#]
        );
    }
}

// @spec DASH-AV-AVR-014
#[tokio::test]
async fn while_the_reader_delivers_nothing_the_state_is_never_live_and_the_relay_leaves_the_retry_alone()
 {
    let r = rig();
    let mut a = r.page();
    r.relay.observe_state("vmc");
    let mut states: Vec<Value> = Vec::new();
    for _ in 0..30 {
        r.clock.advance(1000);
        states.extend(a.values());
        a.conn.as_ref().unwrap().pong();
    }
    assert!(!states.is_empty());
    assert!(states.iter().all(|m| m["state"] != "live"));
    assert_eq!(
        r.bus.frame_reads(),
        (1, 0),
        "no restart and no stop by the relay"
    );
}

// ------------------------------------------------------------------------------------------------------------------- the frames

// @spec DASH-AV-AVR-010, DSRV-RTE-109
#[tokio::test]
async fn a_frame_message_holds_the_members_of_the_newest_frame_in_the_schemas_order() {
    let r = rig();
    let mut a = r.page();
    // The members arrive in another order than the schema's.
    let shuffled = Json::parse(
        r#"{"expression":"wink","intensity":0.6,"emotion":"happy","blink":0,"eyeY":0,"eyeX":0,"headZ":0,"headY":-12.5,"headX":0,"mouthSmile":0.15,"mouthOpen":0.5}"#,
    )
    .unwrap();
    r.frames(vec![shuffled]);
    assert_eq!(
        a.pump(),
        [
            r#"{"type":"frame","frame":{"mouthOpen":0.5,"mouthSmile":0.15,"headX":0,"headY":-12.5,"headZ":0,"eyeX":0,"eyeY":0,"blink":0,"emotion":"happy","intensity":0.6,"expression":"wink"}}"#
        ]
    );
}

// @spec DASH-AV-AVR-012
#[tokio::test]
async fn of_several_frames_delivered_in_one_batch_only_the_newest_is_sent() {
    let r = rig();
    let mut a = r.page();
    r.frames(vec![
        frame(json!({"mouthOpen": 0.1})),
        frame(json!({"mouthOpen": 0.2})),
        frame(json!({"mouthOpen": 0.3})),
    ]);
    r.frames(vec![frame(json!({"mouthOpen": 0.9}))]);
    let seen: Vec<Value> = a
        .values()
        .iter()
        .map(|v| v["frame"]["mouthOpen"].clone())
        .collect();
    assert_eq!(seen, [json!(0.3), json!(0.9)]);
}

// @spec DASH-AV-AVR-011, DASH-AV-AVR-020
#[tokio::test]
async fn one_reader_runs_while_any_socket_is_open_it_starts_with_the_first_and_stops_with_the_last()
{
    let r = rig();
    assert_eq!(r.bus.frame_reads(), (0, 0), "nobody is watching: no read");
    let mut a = r.page();
    let mut b = r.join(Listener::Lan, false, "127.0.0.1");
    assert_eq!(
        r.bus.frame_reads(),
        (1, 0),
        "a second socket shares the reader"
    );
    a.end();
    assert_eq!(r.bus.frame_reads(), (1, 0), "one socket is still open");
    b.end();
    assert_eq!(r.bus.frame_reads(), (1, 1));
    assert!(!r.bus.reading());
    let _c = r.page();
    assert_eq!(r.bus.frame_reads(), (2, 1));
    assert_eq!(
        r.bus.event_reads(),
        0,
        "the relay opens no read of its own on the event stream"
    );
}

// @spec DASH-AV-AVR-013
#[tokio::test]
async fn a_socket_that_cannot_keep_up_gets_the_newest_frame_and_ahead_of_it_the_newest_view_and_status()
 {
    let r = rig();
    // Nothing the relay hands this socket is completed until the end: its first send is in flight the whole time.
    let mut slow = r.join(Listener::Full, false, "127.0.0.1");
    let mut other = r.join(Listener::Lan, false, "127.0.0.1");
    other.pump();
    r.clock.to_tick(1000);
    r.clock.advance(300);
    for i in 0..50 {
        r.frames(vec![frame(
            json!({"mouthOpen": f64::from(i % 10) / 10.0, "expression": "e"}),
        )]);
    }
    r.clock.advance(700);
    r.relay.observe_state("vmc");
    r.clock.advance(1000);
    r.zoom(2.75);
    r.frames(vec![frame(json!({"headX": 42}))]);
    let got = slow.values();
    let types: Vec<&str> = got.iter().map(|v| v["type"].as_str().unwrap()).collect();
    assert_eq!(
        types,
        ["view", "view", "status", "frame"],
        "one waiting slot of each type, the frame last"
    );
    assert_eq!(got[1]["framing"]["zoom"], 2.75);
    assert_eq!(got[2]["driver"], "vmc");
    assert_eq!(got[3]["frame"]["headX"], 42);
}

// @spec DASH-AV-AVR-013, DSRV-WS-002
#[tokio::test]
async fn a_socket_whose_send_the_connection_has_not_taken_in_5_s_is_terminated_a_merely_slow_one_is_kept()
 {
    let r = rig();
    let stuck = r.join(Listener::Full, false, "127.0.0.1");
    let slow = r.join(Listener::Lan, false, "127.0.0.1");
    // The writer has begun the write and the connection has not taken all of it.
    stuck.conn.as_ref().unwrap().set_buffered(true);
    slow.conn.as_ref().unwrap().set_buffered(true);
    r.clock.advance(4_000);
    assert_eq!(
        r.renderer()["pages"].as_array().unwrap().len(),
        2,
        "not terminated at 4 s"
    );
    slow.conn.as_ref().unwrap().sent(Slot::View, true);
    slow.conn.as_ref().unwrap().set_buffered(false);
    r.clock.advance(1_500);
    assert!(stuck.terminated());
    assert!(!slow.terminated(), "the other socket is untouched");
    assert_eq!(r.renderer()["pages"].as_array().unwrap().len(), 1);
}

// @spec DASH-AV-AVR-035, DSRV-WS-002
#[tokio::test]
async fn a_send_the_connection_has_taken_is_not_stuck_whatever_the_clock_does_before_its_completion_is_reported()
 {
    let r = rig();
    let mut a = r.page();
    r.clock.to_tick(1000);
    r.relay.observe_state("vmc");
    r.clock.advance(1000); // a status goes out; its completion has not been reported
    r.clock.advance(5_000); // past the 5 s limit
    assert_eq!(
        a.pump().first().unwrap(),
        r#"{"type":"status","state":"off","driver":"vmc"}"#
    );
    assert!(
        !a.terminated(),
        "nothing was buffered, so the send was not stuck"
    );
    assert_eq!(r.renderer()["pages"].as_array().unwrap().len(), 1);
}

// @spec DSRV-RTE-111, DASH-AV-AVR-034
#[tokio::test]
async fn a_frame_the_schema_refuses_is_dropped_the_next_valid_one_is_sent_and_the_warning_comes_once_in_10_s()
 {
    let tmp = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(tmp.path());
    let r = rig_with(Some(&dispatch));
    let mut a = r.page();
    r.frames(vec![
        frame(json!({"mouthOpen": 2})),
        frame(json!({"mouthOpen": 3})),
    ]);
    r.frames(vec![frame(json!({"mouthOpen": 0.4}))]);
    let got = a.values();
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0]["frame"]["mouthOpen"], 0.4,
        "the first frame sent is the valid one"
    );
    let warned = || {
        out.entries()
            .iter()
            .filter(|e| {
                e["msg"]
                    .as_str()
                    .is_some_and(|m| m.contains("avatar frame"))
            })
            .count()
    };
    assert_eq!(warned(), 1, "one warning for the batch");
    r.clock.advance(5_000);
    r.frames(vec![frame(json!({"expression": "x".repeat(65)}))]);
    assert_eq!(warned(), 1);
    r.clock.advance(5_000);
    r.frames(vec![frame(json!({"headX": 91}))]);
    assert_eq!(warned(), 2, "a second warning once 10 s have passed");
}

// @spec DSRV-RTE-111
#[tokio::test]
async fn the_schema_table_accepts_the_edges_of_every_range_and_refuses_what_zod_refuses() {
    let r = rig();
    let mut a = r.page();
    let good = [
        json!({"mouthOpen": 1, "headX": 90, "headY": -90, "eyeX": -1, "eyeY": 1, "blink": 1, "intensity": 1}),
        json!({"expression": "e".repeat(64)}),
        json!({"expression": "\u{1F600}".repeat(32)}),
        json!({"emotion": "happy"}),
    ];
    for g in good {
        r.frames(vec![frame(g.clone())]);
        assert_eq!(a.values().len(), 1, "{g}");
    }
    let bad = [
        json!({"mouthOpen": -0.01}),
        json!({"mouthSmile": 1.01}),
        json!({"headZ": 90.5}),
        json!({"eyeY": -1.5}),
        json!({"blink": "0"}),
        json!({"emotion": "bogus"}),
        json!({"emotion": null}),
        json!({"intensity": null}),
        json!({"expression": "e".repeat(65)}),
        json!({"expression": "\u{1F600}".repeat(33)}),
        json!({"expression": 7}),
    ];
    for b in bad {
        r.frames(vec![frame(b.clone())]);
        assert!(a.values().is_empty(), "{b}");
    }
    // A member too many, one missing, a text that is no object and a number no double holds.
    let mut extra = json!({}).as_object().unwrap().clone();
    extra.insert("extra".into(), json!(1));
    r.frames(vec![frame(Value::Object(extra))]);
    r.frames(vec![
        Json::parse(r#"{"mouthOpen":0}"#).unwrap(),
        Json::parse("[]").unwrap(),
        Json::parse("null").unwrap(),
        Json::parse(r#"{"mouthOpen":1e999,"mouthSmile":0,"headX":0,"headY":0,"headZ":0,"eyeX":0,"eyeY":0,"blink":0,"emotion":"neutral","intensity":0,"expression":""}"#).unwrap(),
    ]);
    assert!(a.values().is_empty());
}

// ----------------------------------------------------------------------------------------------------------- who may speak

// @spec DASH-AV-AVR-016, DASH-AV-AVR-017, DSRV-RTE-110
#[tokio::test]
async fn a_loopback_sockets_model_report_is_kept_per_page_and_its_detail_cut_at_200_units() {
    let r = rig();
    let a = r.page();
    assert_eq!(
        r.renderer()["pages"][0]["model"],
        Value::Null,
        "nothing reported yet"
    );
    a.say(&report(
        json!({"state": "loading", "detail": "x".repeat(300)}),
    ));
    assert_eq!(
        r.renderer()["pages"][0]["model"],
        json!({"state": "loading", "detail": "x".repeat(200)})
    );
    a.say(&report(
        json!({"state": "failed", "detail": "y".repeat(200)}),
    ));
    assert_eq!(r.renderer()["pages"][0]["model"]["detail"], "y".repeat(200));
    a.say(&report(json!({"state": "ready", "detail": ""})));
    assert_eq!(
        r.renderer()["pages"][0]["model"],
        json!({"state": "ready", "detail": ""})
    );
}

// @spec DSRV-RTE-110, DASH-AV-AVR-017
#[tokio::test]
async fn a_cut_that_leaves_half_a_surrogate_pair_is_listed_as_the_escape_and_the_last_of_two_equal_members_wins()
 {
    let r = rig();
    let a = r.page();
    // 199 units, then a pair whose high half is unit 200 and low half unit 201: the cut keeps the high half alone.
    let detail = format!("{}\u{1F600}", "a".repeat(199));
    a.say(&report(json!({"detail": detail})));
    let text = r.relay.renderer();
    assert!(
        text.contains(&format!(r#""detail":"{}\ud83d""#, "a".repeat(199))),
        "{text}"
    );
    a.say(r#"{"type":"model","version":"v","state":"failed","detail":"first","detail":"last"}"#);
    assert_eq!(
        r.renderer()["pages"][0]["model"],
        json!({"state": "failed", "detail": "last"})
    );
}

// @spec DASH-AV-AVR-016
#[tokio::test]
async fn a_message_of_any_other_shape_is_ignored_and_keeps_the_socket_open() {
    let r = rig();
    let mut a = r.page();
    a.say(&report(json!({"detail": "kept"})));
    let kept = json!({"state": "ready", "detail": "kept"});
    assert_eq!(r.renderer()["pages"][0]["model"], kept);
    let other = [
        "not json".to_string(),
        "[]".into(),
        "null".into(),
        "42".into(),
        r#"{"type":"view","model":null}"#.into(),
        r#"{"type":"status","state":"live","driver":null}"#.into(),
        report(json!({"state": "bogus", "detail": "bad"})),
        report(json!({"state": 3, "detail": "bad"})),
        report(json!({"version": 7, "detail": "bad"})),
        report(json!({"detail": 7})),
        r#"{"type":"model","state":"failed","detail":"bad"}"#.into(),
        r#"{"type":"model","version":"v","detail":"bad"}"#.into(),
        r#"{"type":"MODEL","version":"v","state":"failed","detail":"bad"}"#.into(),
        format!("[{}]", report(json!({"state": "failed", "detail": "bad"}))),
        r#"{"type":["model"],"version":"v","state":"failed","detail":"bad"}"#.into(),
        r#"{"type":"model","version":"v","state":"failed","detail":"bad","extra":1}"#.into(),
    ];
    for m in &other {
        a.say(m);
        assert_eq!(r.renderer()["pages"][0]["model"], kept, "{m}");
    }
    a.conn
        .as_ref()
        .unwrap()
        .message(true, &report(json!({"state": "failed", "detail": "bad"})));
    assert_eq!(
        r.renderer()["pages"][0]["model"],
        kept,
        "a binary message is ignored"
    );
    a.pump();
    assert!(a.closes.is_empty(), "nothing closes the socket");
}

// @spec DASH-AV-AVR-015
#[tokio::test]
async fn a_socket_not_on_loopback_is_listed_only_as_connected_and_every_message_it_sends_is_ignored()
 {
    let r = rig();
    let local = r.page();
    let far = r.join(Listener::Lan, false, "192.168.1.5");
    local.say(&report(json!({"detail": "local"})));
    far.say(&report(
        json!({"state": "failed", "detail": "from the LAN"}),
    ));
    far.say(r#"{"type":"view","model":null}"#);
    let pages = r.renderer()["pages"].clone();
    assert_eq!(pages.as_array().unwrap().len(), 2);
    assert_eq!(
        pages[0]["model"],
        json!({"state": "ready", "detail": "local"})
    );
    assert_eq!(
        pages[1]["model"],
        Value::Null,
        "the LAN page reports no model"
    );
    assert!(!far.terminated(), "ignoring is not closing");
}

// ---------------------------------------------------------------------------------------------------------------- the route

// @spec DASH-AV-AVR-018, DSRV-RTE-108
#[tokio::test]
async fn the_renderer_snapshot_is_the_text_of_the_documented_members_in_order() {
    let r = rig();
    r.applied.apply(
        &Framing {
            model: "AIKO.vrm".into(),
            zoom: 1.5,
            offset_y: -0.2,
            turn: 10.0,
        },
        &[Loadable {
            name: "Aiko.vrm".into(),
            version: "v".into(),
        }],
    );
    assert_eq!(
        r.relay.renderer(),
        r#"{"state":"waiting","driver":null,"fps":null,"applied":{"model":"Aiko.vrm","configuredModel":"AIKO.vrm","zoom":1.5,"offsetY":-0.2,"turn":10},"pages":[],"previews":0,"maxPages":4,"maxPreviews":2}"#
    );
    let _page = r.page();
    let _preview = r.join(Listener::Full, true, "127.0.0.1");
    assert_eq!(
        r.relay.renderer(),
        format!(
            r#"{{"state":"waiting","driver":null,"fps":null,"applied":{{"model":"Aiko.vrm","configuredModel":"AIKO.vrm","zoom":1.5,"offsetY":-0.2,"turn":10}},"pages":[{{"sentFps":0,"model":null,"since":{}}}],"previews":1,"maxPages":4,"maxPreviews":2}}"#,
            START as u64
        )
    );
}

// @spec DASH-AV-AVR-018
#[tokio::test]
async fn a_configured_model_with_no_stored_file_leaves_applied_model_null_and_configured_model_as_configured()
 {
    let r = rig();
    r.applied.start(
        &Framing {
            model: "Gone.vrm".into(),
            zoom: 1.0,
            offset_y: 0.0,
            turn: 0.0,
        },
        &[],
    );
    assert_eq!(
        r.renderer()["applied"],
        json!({"model": null, "configuredModel": "Gone.vrm", "zoom": 1, "offsetY": 0, "turn": 0})
    );
}

// @spec DASH-AV-AVR-019
#[tokio::test]
async fn fps_is_the_frames_received_in_2_s_over_2_rounded_null_unless_live_and_sent_fps_counts_finished_sends()
 {
    let r = rig();
    let mut a = r.page();
    r.clock.to_tick(1000);
    r.clock.advance(100);
    for i in 0..6 {
        r.frames(vec![frame(json!({"mouthOpen": f64::from(i + 1) / 10.0}))]);
        a.pump();
        r.clock.advance(100);
    }
    r.clock.advance(300); // the tick at 2 s: the frames are live, 6 of them in the last 2 s
    a.pump();
    let s = r.renderer();
    assert_eq!(s["state"], "live");
    assert_eq!(s["fps"], 3);
    assert_eq!(s["pages"][0]["sentFps"], 3);
    r.clock.advance(1000); // 1.9 s since the first frame: still within 2 s
    r.frames(vec![frame(json!({"mouthOpen": 0.99}))]);
    a.pump();
    assert_eq!(r.renderer()["fps"], 4, "7 frames in the window");
    r.clock.advance(2500);
    let s = r.renderer();
    assert_eq!(s["fps"], Value::Null, "not live");
    assert_eq!(s["pages"][0]["sentFps"], 0);
}

// @spec DASH-AV-AVR-019
#[tokio::test]
async fn a_page_slower_than_the_engine_shows_a_lower_sent_fps_than_the_others() {
    let r = rig();
    let mut slow = r.join(Listener::Full, false, "127.0.0.1");
    let mut fast = r.join(Listener::Lan, false, "127.0.0.1");
    fast.pump();
    let _ = &mut slow; // its first send never completes
    r.clock.to_tick(1000);
    r.clock.advance(100);
    for i in 0..10 {
        r.frames(vec![frame(json!({"mouthOpen": f64::from(i) / 10.0}))]);
        fast.pump();
    }
    r.clock.advance(900);
    let rates: Vec<i64> = r.renderer()["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["sentFps"].as_i64().unwrap())
        .collect();
    assert_eq!(rates, [0, 5], "{rates:?}");
}

// ------------------------------------------------------------------------------------------------------------ sockets and caps

// @spec DASH-AV-AVR-004
#[tokio::test]
async fn the_relay_pings_every_10_s_and_terminates_a_socket_that_answers_none_for_20_s() {
    let r = rig();
    let mut quiet = r.page();
    let mut live = r.page();
    assert_eq!(quiet.pings, 0, "no ping before 10 s");
    r.clock.advance(10_000);
    quiet.pump();
    live.pump();
    assert_eq!((quiet.pings, live.pings), (1, 1));
    live.conn.as_ref().unwrap().pong();
    r.clock.advance(5_000);
    assert!(!quiet.terminated(), "not terminated at 15 s");
    r.clock.advance(5_000); // the ping at 20 s: 20 s of silence
    assert!(quiet.terminated());
    assert!(!live.terminated());
    live.pump();
    live.conn.as_ref().unwrap().pong();
    for _ in 0..4 {
        r.clock.advance(10_000);
        live.pump();
        live.conn.as_ref().unwrap().pong();
    }
    assert!(!live.terminated(), "an answering socket stays");
    assert_eq!(r.renderer()["pages"].as_array().unwrap().len(), 1);
}

// @spec DASH-AV-AVR-033, DSRV-WS-001
#[tokio::test]
async fn a_socket_that_sends_more_than_20_messages_in_a_second_is_closed_with_1008_and_terminated_a_second_later()
 {
    let r = rig();
    let mut ok = r.page();
    for _ in 0..20 {
        ok.say("x");
    }
    ok.pump();
    assert!(
        ok.closes.is_empty(),
        "20 messages in a second are within the rate"
    );
    r.clock.advance(1000);
    for _ in 0..21 {
        ok.say("x");
    }
    ok.pump();
    assert_eq!(ok.closes, [(1008, "too many messages")]);
    assert_eq!(
        r.renderer()["pages"].as_array().unwrap().len(),
        0,
        "the closed socket holds no place"
    );
    r.clock.advance(999);
    assert!(!ok.terminated(), "not yet terminated at 999 ms");
    r.clock.advance(1);
    assert!(ok.terminated(), "terminated one second after the close");
}

// @spec DASH-AV-AVR-003
#[tokio::test]
async fn a_fifth_page_on_a_listener_and_a_third_preview_are_refused_the_listeners_count_apart() {
    let r = rig();
    let mut keep = Vec::new();
    for l in [Listener::Full, Listener::Lan] {
        let mut held = Vec::new();
        for _ in 0..4 {
            held.push(r.join(l, false, "127.0.0.1"));
        }
        assert!(
            r.try_join(l, false, "127.0.0.1").is_err(),
            "fifth page on {l:?}"
        );
        held.remove(0).end();
        held.push(
            r.try_join(l, false, "127.0.0.1")
                .expect("a close frees a place"),
        );
        keep.extend(held);
    }
    assert_eq!(r.renderer()["pages"].as_array().unwrap().len(), 8);
    let r = rig();
    let _p1 = r.join(Listener::Full, true, "127.0.0.1");
    let _p2 = r.join(Listener::Full, true, "127.0.0.1");
    assert!(
        r.try_join(Listener::Full, true, "127.0.0.1").is_err(),
        "a third preview"
    );
    let mut pages = Vec::new();
    for _ in 0..4 {
        pages.push(r.join(Listener::Full, false, "127.0.0.1"));
    }
    assert!(
        r.try_join(Listener::Full, false, "127.0.0.1").is_err(),
        "four pages fit beside two previews, a fifth does not"
    );
    // On the LAN listener the query is ignored: four such sockets are four pages and a fifth is refused.
    let mut lan = Vec::new();
    for _ in 0..4 {
        lan.push(r.join(Listener::Lan, true, "127.0.0.1"));
    }
    assert!(r.try_join(Listener::Lan, true, "127.0.0.1").is_err());
    let s = r.renderer();
    assert_eq!(
        (s["previews"].clone(), s["pages"].as_array().unwrap().len()),
        (json!(2), 8)
    );
}

// @spec DASH-AV-AVR-032
#[tokio::test]
async fn a_remote_address_holds_at_most_2_pages_across_both_listeners_and_loopback_is_not_limited_per_address()
 {
    let r = rig();
    let _a = r.join(Listener::Lan, false, "192.168.1.5");
    let _b = r.join(Listener::Full, false, "::ffff:192.168.1.5");
    assert!(
        r.try_join(Listener::Lan, false, "192.168.1.5").is_err(),
        "the mapped form counts as the IPv4 address"
    );
    assert!(
        r.try_join(Listener::Lan, false, "::FFFF:192.168.1.5")
            .is_err()
    );
    assert!(
        r.try_join(Listener::Lan, false, "192.168.1.6").is_ok(),
        "another address has its own places"
    );
    let local: Vec<Sock> = (0..2)
        .map(|_| r.join(Listener::Lan, false, "127.0.0.1"))
        .collect();
    assert_eq!(r.renderer()["pages"].as_array().unwrap().len(), 4);
    drop(local);
}

// @spec DASH-AV-AVR-032
#[test]
fn a_peer_address_is_compared_without_its_ipv4_mapped_prefix_and_without_case() {
    assert_eq!(
        address_key(Some("::ffff:192.168.1.5")).as_deref(),
        Some("192.168.1.5")
    );
    assert_eq!(
        address_key(Some("192.168.1.5")).as_deref(),
        Some("192.168.1.5")
    );
    assert_eq!(
        address_key(Some("::FFFF:192.168.1.5")).as_deref(),
        Some("192.168.1.5")
    );
    assert_eq!(address_key(Some("FE80::1")).as_deref(), Some("fe80::1"));
    assert_eq!(address_key(None), None);
}

// @spec DSRV-WS-009
#[tokio::test]
async fn an_admitted_request_holds_its_place_until_its_socket_ends_or_it_is_dropped() {
    let r = rig();
    let tickets: Vec<Ticket> = (0..4)
        .map(|_| {
            r.relay
                .admit(Listener::Full, false, Some("127.0.0.1"))
                .unwrap()
        })
        .collect();
    assert!(
        r.relay
            .admit(Listener::Full, false, Some("127.0.0.1"))
            .is_err(),
        "the places are taken before any socket has joined"
    );
    assert_eq!(
        r.renderer()["pages"].as_array().unwrap().len(),
        0,
        "a request that has not joined is no page"
    );
    assert_eq!(r.bus.frame_reads(), (0, 0), "and starts no reader");
    drop(tickets);
    assert!(
        r.relay
            .admit(Listener::Full, false, Some("127.0.0.1"))
            .is_ok(),
        "a dropped request leaves no place taken"
    );
}

// @spec DSRV-WS-014, DSRV-WS-011
#[tokio::test]
async fn the_end_of_a_socket_frees_its_place_and_its_timers_and_the_last_one_stops_the_reader() {
    let r = rig();
    let base = r.clock.timers();
    assert_eq!(base, 1, "the state tick");
    let mut a = r.page();
    assert!(r.clock.timers() > base, "the socket's ping interval");
    a.end();
    assert_eq!(r.clock.timers(), base);
    assert_eq!(r.bus.frame_reads(), (1, 1));
    assert_eq!(r.renderer()["pages"].as_array().unwrap().len(), 0);
}

// @spec DSRV-WS-015, DASH-SRV-HTTP-010
#[tokio::test]
async fn a_stop_terminates_every_socket_stops_the_reader_once_and_refuses_every_later_admission() {
    let r = rig();
    let a = r.page();
    let b = r.join(Listener::Lan, false, "127.0.0.1");
    r.relay.stop();
    r.relay.stop();
    assert!(a.terminated() && b.terminated());
    assert_eq!(
        r.bus.frame_reads(),
        (1, 1),
        "the reader is stopped exactly once"
    );
    assert!(
        r.relay
            .admit(Listener::Full, false, Some("127.0.0.1"))
            .is_err()
    );
    assert_eq!(r.clock.timers(), 0, "no timer is left");
    drop((a, b));
    r.relay.drained().await;
    let idle = rig();
    idle.relay.stop();
    assert_eq!(
        idle.bus.frame_reads(),
        (0, 0),
        "with no socket open the reader was never started"
    );
}
