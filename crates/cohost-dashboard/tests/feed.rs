//! The live feed: what a `/ws` client is sent and when, over an in-memory bus and in-memory outgoing queues. Ported from
//! `services/dashboard/test/{feed,stack-log}.test.ts` (DASH-SRV-FEED-001 to -010, DASH-SET-FEED-011, -012, DASH-HOST-FEED-013 to -017,
//! DASH-SRV-HTTP-012, DSRV-FEED-001, -002, DSRV-WS-004, -005). Time is the runtime's paused clock.
mod common;
use cohost_bus::transport::EventStream;
use cohost_control::health::{HealthTracker, HealthTrackerOptions, HeartbeatData};
use cohost_control::provision::Redelivered;
use cohost_dashboard::deliver::{Claim, Redeliver, Redeliverer, RedelivererDeps};
use cohost_dashboard::events::{Event, Json};
use cohost_dashboard::feed::{
    BusReach, ClientId, Feed, FeedOptions, IdleStack, LOG_BACKLOG_MAX, LOG_FLUSH_MS, Outbox,
    QUEUE_CAP, StackLogBody, StackSource, redact_event,
};
use cohost_dashboard::stack::{StackService, StackServiceOptions};
use common::fake_bus::FakeBus;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

// ----------------------------------------------------------------------------------------------------------------- fixtures

/// A stack the test drives: the body it reports, a progress record and a build log.
struct FakeStack {
    state: Mutex<String>,
    progress: Mutex<Option<Value>>,
    log: Mutex<Option<StackLogBody>>,
}

impl FakeStack {
    fn new() -> Arc<FakeStack> {
        Arc::new(FakeStack {
            state: Mutex::new("running".into()),
            progress: Mutex::new(None),
            log: Mutex::new(None),
        })
    }
}

impl StackSource for FakeStack {
    fn snapshot(&self, bus: BusReach) -> Value {
        json!({"state": *self.state.lock().unwrap(), "docker": {"ok": true}, "bus": bus.as_str(),
            "action": null, "last": null, "services": []})
    }
    fn progress(&self) -> Option<Value> {
        self.progress.lock().unwrap().clone()
    }
    fn log_snapshot(&self) -> Option<StackLogBody> {
        self.log.lock().unwrap().clone()
    }
    fn running_units(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Rig {
    bus: Arc<FakeBus>,
    stack: Arc<FakeStack>,
    feed: Feed,
}

fn rig_with(change: impl FnOnce(&mut FeedOptions)) -> Rig {
    let bus = FakeBus::new();
    let stack = FakeStack::new();
    let mut o = FeedOptions::new(bus.clone());
    o.stack = stack.clone();
    change(&mut o);
    Rig {
        bus,
        stack,
        feed: Feed::new(o),
    }
}

fn rig() -> Rig {
    rig_with(|_| {})
}

impl Rig {
    fn client(&self, redact: bool) -> (ClientId, Arc<Outbox>) {
        let out = Outbox::new(QUEUE_CAP);
        (
            self.feed
                .connect(redact, out.clone())
                .expect("the feed is running"),
            out,
        )
    }
}

fn msgs(o: &Outbox) -> Vec<Value> {
    o.drain()
        .iter()
        .map(|m| serde_json::from_str(m).unwrap())
        .collect()
}

/// What a client got that is not a snapshot: a `services` push (the first tick tells what is known) or a `stack` one comes when it comes.
fn events(o: &Outbox) -> Vec<Value> {
    msgs(o)
        .into_iter()
        .filter(|v| v["type"] != "services" && v["type"] != "stack")
        .collect()
}

/// Waits until `n` events have reached the client, and returns them.
async fn next_events(o: &Outbox, n: usize) -> Vec<Value> {
    let mut got = Vec::new();
    for _ in 0..2000 {
        got.extend(events(o));
        if got.len() >= n {
            return got;
        }
        advance(10).await;
    }
    panic!("only {} of {n} events arrived", got.len());
}

fn kinds(m: &[Value]) -> Vec<String> {
    m.iter()
        .map(|v| v["type"].as_str().unwrap().to_owned())
        .collect()
}

/// Lets every ready task run, as often as it takes for a chain of them to settle.
async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

async fn advance(ms: u64) {
    settle().await;
    tokio::time::advance(Duration::from_millis(ms)).await;
    settle().await;
}

async fn until(what: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..2000 {
        if cond() {
            return;
        }
        advance(10).await;
    }
    panic!("never happened: {what}");
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

const CHAT: &str = r#"{"platform":"twitch","user":"a","text":"hi"}"#;

fn tool_request(args: &str) -> String {
    format!(
        r#"{{"id":"c1","tool":"search","arguments":{args},"origin":"chat","round":1,"listed":true}}"#
    )
}

fn event(event_type: &str, data: &str) -> Event {
    Event {
        id: "1-0".into(),
        event_type: event_type.into(),
        ts: 1.0,
        source: "s".into(),
        data: Json::parse(data).unwrap(),
    }
}

fn redacted(event_type: &str, data: &str) -> String {
    redact_event(event(event_type, data)).to_json()
}

fn whole(event_type: &str, data: &str) -> String {
    format!(
        r#"{{"id":"1-0","type":"{event_type}","ts":1,"source":"s","data":{}}}"#,
        data
    )
}

fn body(run: u64, seq: u64, reset: bool, data: &str) -> StackLogBody {
    StackLogBody {
        run,
        seq,
        reset,
        data: data.into(),
    }
}

// ------------------------------------------------------------------------------------------------------------- connect

// @spec DASH-SRV-FEED-001, DASH-SRV-FEED-008, DASH-SRV-FEED-010
#[tokio::test(start_paused = true)]
async fn a_new_client_gets_services_then_the_stack_then_the_replay() {
    let r = rig();
    r.bus.event("chat.message", CHAT);
    let (id, out) = r.client(false);
    let first = msgs(&out);
    assert_eq!(
        kinds(&first),
        ["services", "stack"],
        "both snapshots are queued before any read"
    );
    assert!(
        first[0]["services"]
            .as_array()
            .is_some_and(|s| !s.is_empty())
    );
    assert_eq!(first[1]["state"], "running");
    assert_eq!(first[1]["bus"], "connected", "the bus starts as connected");
    r.feed.replay(id).await.unwrap();
    let replay = msgs(&out);
    assert_eq!(kinds(&replay), ["chat.message"]);
    assert_eq!(replay[0]["replay"], true);
    assert_eq!(replay[0]["data"]["text"], "hi");
}

// @spec DASH-SRV-FEED-001
#[tokio::test(start_paused = true)]
async fn the_replay_is_the_60_most_recent_events_oldest_first_each_marked_replay() {
    let r = rig();
    for i in 0..70 {
        r.bus.event(
            "chat.message",
            &format!(r#"{{"platform":"twitch","user":"a","text":"m{i}"}}"#),
        );
    }
    let (id, out) = r.client(false);
    r.feed.replay(id).await.unwrap();
    let m = msgs(&out);
    let events = &m[2..];
    assert_eq!(events.len(), 60);
    assert_eq!(events[0]["data"]["text"], "m10");
    assert_eq!(events[59]["data"]["text"], "m69");
    assert!(events.iter().all(|e| e["replay"] == true));
    assert!(r.bus.recents().contains(&(EventStream::Events, 60)));
}

// @spec DASH-SRV-FEED-001, DASH-SRV-FEED-007
#[tokio::test(start_paused = true)]
async fn the_replay_leaves_out_heartbeats_and_viewer_notes_so_fewer_than_60_may_be_sent() {
    let r = rig();
    r.bus.event("chat.message", CHAT);
    r.bus.event(
        "memory.notes.request",
        r#"{"id":"n","viewers":[{"user":"a"}]}"#,
    );
    r.bus
        .event("memory.notes.reply", r#"{"id":"n","viewers":[]}"#);
    r.bus
        .event("memory.viewers.request", r#"{"id":"v","action":"list"}"#);
    r.bus
        .event("memory.viewers.reply", r#"{"id":"v","ok":true}"#);
    r.bus.event("service.heartbeat", r#"{"service":"x","instance":"i","pid":1,"version":"1","startedAt":1,"state":"ready","deps":{},"mode":"live","intervalMs":5000}"#);
    let (id, out) = r.client(false);
    r.feed.replay(id).await.unwrap();
    assert_eq!(kinds(&msgs(&out)[2..]), ["chat.message"]);
}

// @spec DASH-SRV-FEED-001
#[tokio::test(start_paused = true)]
async fn a_live_event_that_lands_during_the_replay_reaches_the_client_once_after_it_and_without_a_marker()
 {
    let r = rig();
    r.bus.event("chat.message", &CHAT.replace("hi", "old"));
    r.feed.start().await;
    let (other, other_out) = r.client(false); // a client that is not replaying
    r.feed.replay(other).await.unwrap();
    msgs(&other_out);
    let (id, out) = r.client(false);
    msgs(&out);
    // The new socket is replaying: a live event waits for it, and one the replay also holds is not sent twice.
    r.bus.event("chat.message", &CHAT.replace("hi", "dup"));
    until("the other client hears dup", || {
        other_out.queued_bytes() > 0
    })
    .await;
    r.bus.hold_recent();
    let replay = {
        let feed = r.feed.clone();
        tokio::spawn(async move { feed.replay(id).await })
    };
    until("the replay read began", || {
        r.bus
            .recents()
            .iter()
            .filter(|(s, _)| *s == EventStream::Events)
            .count()
            >= 2
    })
    .await;
    r.bus.event("chat.message", &CHAT.replace("hi", "late"));
    until("the other client hears late", || {
        other_out.queued_bytes() > 100
    })
    .await;
    assert!(
        events(&out).is_empty(),
        "no event reaches the replaying client before its replay is out"
    );
    r.bus.release_recent();
    replay.await.unwrap().unwrap();
    let m = events(&out);
    let texts: Vec<_> = m
        .iter()
        .map(|v| {
            (
                v["data"]["text"].as_str().unwrap(),
                v.get("replay").is_some(),
            )
        })
        .collect();
    assert_eq!(
        texts,
        [("old", true), ("dup", true), ("late", false)],
        "the replay, then the held event once, unmarked"
    );
}

// @spec DASH-SRV-HTTP-012, DASH-SRV-FEED-008
#[tokio::test(start_paused = true)]
async fn a_failed_replay_is_an_error_for_the_caller_the_snapshots_stand_and_held_and_later_events_still_arrive()
 {
    let r = rig();
    r.feed.start().await;
    r.bus.set_recent_fails(true);
    let (id, out) = r.client(false);
    assert_eq!(kinds(&msgs(&out)), ["services", "stack"]);
    assert!(r.feed.replay(id).await.is_err());
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus.event("chat.message", CHAT);
    until("the live event", || out.queued_bytes() > 0).await;
    assert_eq!(kinds(&events(&out)), ["chat.message"]);
    r.stack.state.lock().unwrap().replace_range(.., "stopped");
    r.feed.stack_changed();
    assert_eq!(kinds(&msgs(&out)), ["stack", "services"]);
}

// ------------------------------------------------------------------------------------------------------ the tails and the seed

// @spec DASH-SRV-FEED-003, DASH-SRV-FEED-002
#[tokio::test(start_paused = true)]
async fn the_tracker_is_seeded_from_the_last_500_heartbeats_and_the_health_tail_follows_the_last_seeded_id()
 {
    let r = rig();
    r.bus.heartbeat("brain", "ready", 1, now_ms());
    let last = r.bus.heartbeat("brain", "ready", 1, now_ms());
    r.feed.start().await;
    assert!(r.bus.recents().contains(&(EventStream::Health, 500)));
    until("both tails read", || r.bus.reads().len() >= 2).await;
    let reads = r.bus.reads();
    assert!(reads.contains(&(EventStream::Health, last)));
    assert!(reads.contains(&(EventStream::Events, "$".into())));
    let (_, out) = r.client(false);
    let services = msgs(&out)[0]["services"].clone();
    let brain = services
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["service"] == "brain")
        .unwrap();
    assert_eq!(brain["state"], "up");
}

// @spec DASH-SRV-FEED-003
#[tokio::test(start_paused = true)]
async fn the_health_tail_starts_at_the_end_when_no_heartbeat_was_seeded() {
    let r = rig();
    r.feed.start().await;
    until("both tails read", || r.bus.reads().len() >= 2).await;
    assert!(r.bus.reads().contains(&(EventStream::Health, "$".into())));
}

// @spec DASH-SRV-FEED-002
#[tokio::test(start_paused = true)]
async fn heartbeats_never_reach_the_event_feed_while_other_events_do() {
    let r = rig();
    r.feed.start().await;
    let (id, out) = r.client(false);
    r.feed.replay(id).await.unwrap();
    msgs(&out);
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus.event("service.heartbeat", r#"{"service":"x","instance":"i","pid":1,"version":"1","startedAt":1,"state":"ready","deps":{},"mode":"live","intervalMs":5000}"#);
    r.bus.event("chat.message", CHAT);
    let mut m = next_events(&out, 1).await;
    advance(10).await;
    m.extend(events(&out));
    assert_eq!(kinds(&m), ["chat.message"]);
    assert!(m[0].get("replay").is_none());
}

// @spec DASH-SRV-FEED-002, DASH-SRV-FEED-007
#[tokio::test(start_paused = true)]
async fn viewer_notes_events_never_reach_a_client_live_and_the_viewers_reply_goes_to_its_hook() {
    let replies = Arc::new(Mutex::new(Vec::new()));
    let r = rig_with(|o| {
        let seen = replies.clone();
        o.hooks.viewers_reply = Some(Arc::new(move |e: &Event| {
            seen.lock().unwrap().push(e.id.clone())
        }));
    });
    r.feed.start().await;
    let (id, out) = r.client(false);
    r.feed.replay(id).await.unwrap();
    msgs(&out);
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus
        .event("memory.notes.reply", r#"{"id":"n","viewers":[]}"#);
    let reply = r
        .bus
        .event("memory.viewers.reply", r#"{"id":"v","ok":true}"#);
    r.bus.event("chat.message", CHAT);
    let mut m = next_events(&out, 1).await;
    advance(10).await;
    m.extend(events(&out));
    assert_eq!(kinds(&m), ["chat.message"]);
    assert_eq!(*replies.lock().unwrap(), [reply]);
}

// @spec DSRV-FEED-002
#[tokio::test(start_paused = true)]
async fn the_hooks_for_the_viewers_reply_and_avatar_state_run_before_the_filter_and_need_no_consumer()
 {
    let drivers = Arc::new(Mutex::new(Vec::new()));
    let r = rig_with(|o| {
        let seen = drivers.clone();
        o.hooks.avatar_state = Some(Arc::new(move |d: &str| {
            seen.lock().unwrap().push(d.to_owned())
        }));
    });
    r.feed.start().await;
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus
        .event("memory.viewers.reply", r#"{"id":"v","ok":true}"#); // no consumer: nothing breaks
    r.bus.event("avatar.state", r#"{"emotion":"neutral","intensity":0.5,"mouthOpen":0,"mouthSmile":0,"headX":0,"headY":0,"headZ":0,"eyeX":0,"eyeY":0,"blink":0,"driver":"vts","connected":true}"#);
    until("the avatar hook", || !drivers.lock().unwrap().is_empty()).await;
    assert_eq!(*drivers.lock().unwrap(), ["vts"]);
}

// @spec DASH-SRV-FEED-003
#[tokio::test(start_paused = true)]
async fn every_heartbeat_seeded_and_live_reaches_the_heartbeat_hook() {
    let seen: Arc<Mutex<Vec<HeartbeatData>>> = Arc::default();
    let r = rig_with(|o| {
        let s = seen.clone();
        o.hooks.heartbeat = Some(Arc::new(move |h: &HeartbeatData| {
            s.lock().unwrap().push(h.clone())
        }));
    });
    r.bus.heartbeat("brain", "starting", 1, now_ms());
    r.bus.heartbeat("brain", "ready", 1, now_ms());
    r.feed.start().await;
    assert_eq!(seen.lock().unwrap().len(), 2, "the seeded ones");
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus.heartbeat("voice", "ready", 2, now_ms());
    until("the live one", || seen.lock().unwrap().len() == 3).await;
    assert_eq!(seen.lock().unwrap()[2].service, "voice");
}

// @spec DASH-SRV-FEED-003, DASH-SRV-FEED-006, DSRV-FEED-003
#[tokio::test(start_paused = true)]
async fn a_heartbeat_whose_text_holds_a_lone_surrogate_escape_still_reaches_the_tracker_and_the_list()
 {
    let seen: Arc<Mutex<Vec<HeartbeatData>>> = Arc::default();
    let r = rig_with(|o| {
        let s = seen.clone();
        o.hooks.heartbeat = Some(Arc::new(move |h: &HeartbeatData| {
            s.lock().unwrap().push(h.clone())
        }));
    });
    let data = |service: &str| {
        format!(
            r#"{{"service":"{service}","instance":"i-1","pid":7,"version":"1.0.0","startedAt":1,"state":"ready","deps":{{}},"mode":"live","detail":"half \ud800 of a pair","intervalMs":5000}}"#
        )
    };
    r.bus.heartbeat_text("brain", &data("brain"), now_ms());
    r.feed.start().await;
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus.heartbeat_text("voice", &data("voice"), now_ms());
    until("the live one", || seen.lock().unwrap().len() == 2).await;
    let state = |service: &str| {
        r.feed
            .services()
            .into_iter()
            .find(|s| s.service == service)
            .map(|s| s.state.as_str())
    };
    assert_eq!(state("brain"), Some("up"), "the seeded one");
    assert_eq!(state("voice"), Some("up"), "the live one");
    // The tracker holds Rust strings, so half of a pair reaches it as U+FFFD where Node keeps the code unit (DSRV-FEED-003).
    for h in seen.lock().unwrap().iter() {
        assert_eq!(h.detail.as_deref(), Some("half \u{fffd} of a pair"));
    }
}

// @spec DASH-SRV-FEED-003, DASH-SRV-HTTP-012
#[tokio::test(start_paused = true)]
async fn nothing_starts_until_the_seed_succeeds_and_the_retry_waits_250_ms_doubling_to_a_30_s_cap()
{
    let r = rig();
    r.bus.set_down(true);
    let feed = r.feed.clone();
    let started = tokio::spawn(async move { feed.start().await });
    let attempts = |bus: &FakeBus| bus.recents().len();
    settle().await;
    assert_eq!(attempts(&r.bus), 1);
    advance(249).await;
    assert_eq!(attempts(&r.bus), 1);
    advance(1).await;
    assert_eq!(attempts(&r.bus), 2); // after 250 ms
    advance(499).await;
    assert_eq!(attempts(&r.bus), 2);
    advance(1).await;
    assert_eq!(attempts(&r.bus), 3); // 500 ms later: at 750
    advance(999).await;
    assert_eq!(attempts(&r.bus), 3);
    advance(1).await;
    assert_eq!(attempts(&r.bus), 4); // 1000 ms later: at 1750
    // Attempts at 3750, 7750, 15750 and 31750; then every 30 s (the cap).
    for ms in [2000, 4000, 8000, 16000] {
        advance(ms).await; // one wait at a time: a wait is counted from when it begins
    }
    assert_eq!(attempts(&r.bus), 8);
    advance(29_999).await;
    assert_eq!(attempts(&r.bus), 8);
    advance(1).await;
    assert_eq!(attempts(&r.bus), 9);
    assert!(
        r.bus.reads().is_empty(),
        "no tail starts while the seed fails"
    );
    r.bus.set_down(false);
    advance(30_000).await;
    started.await.unwrap();
    until("the tails", || r.bus.reads().len() >= 2).await;
}

// @spec DASH-SRV-HTTP-012
#[tokio::test(start_paused = true)]
async fn stopping_the_feed_ends_the_seed_retry() {
    let r = rig();
    r.bus.set_down(true);
    let feed = r.feed.clone();
    let started = tokio::spawn(async move { feed.start().await });
    settle().await;
    r.feed.stop();
    started.await.unwrap();
    let n = r.bus.recents().len();
    advance(120_000).await;
    assert_eq!(r.bus.recents().len(), n, "no further attempt");
}

// @spec DASH-SRV-FEED-009, DASH-SRV-FEED-008
#[tokio::test(start_paused = true)]
async fn the_bus_is_unreachable_from_a_failed_read_until_the_next_one_that_completes_empty_ones_count()
 {
    let r = rig();
    r.feed.start().await;
    assert_eq!(r.feed.bus_state(), BusReach::Connected);
    let (_, out) = r.client(false);
    msgs(&out);
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus.set_read_fails(true);
    until("unreachable", || {
        r.feed.bus_state() == BusReach::Unreachable
    })
    .await;
    let m = msgs(&out);
    assert!(
        m.iter()
            .any(|v| v["type"] == "stack" && v["bus"] == "unreachable"),
        "a stack push: {m:?}"
    );
    r.bus.set_read_fails(false);
    until("connected", || r.feed.bus_state() == BusReach::Connected).await;
    assert!(
        msgs(&out)
            .iter()
            .any(|v| v["type"] == "stack" && v["bus"] == "connected")
    );
}

// @spec DASH-SRV-FEED-009, DASH-SRV-HTTP-012
#[tokio::test(start_paused = true)]
async fn a_failed_seed_marks_the_bus_unreachable_and_a_later_one_connected_again() {
    let r = rig();
    r.bus.set_down(true);
    let feed = r.feed.clone();
    tokio::spawn(async move { feed.start().await });
    let (_, out) = r.client(false);
    msgs(&out);
    until("unreachable", || {
        r.feed.bus_state() == BusReach::Unreachable
    })
    .await;
    assert!(
        msgs(&out)
            .iter()
            .any(|v| v["type"] == "stack" && v["bus"] == "unreachable")
    );
    r.bus.set_down(false);
    until("connected", || r.feed.bus_state() == BusReach::Connected).await;
    assert!(
        msgs(&out)
            .iter()
            .any(|v| v["type"] == "stack" && v["bus"] == "connected")
    );
}

// @spec DASH-SRV-FEED-002
// BUS-TAIL-003: the tail resumes from the last id it read, and keeps the id of an entry it could not decode.
#[tokio::test(start_paused = true)]
async fn the_events_tail_resumes_from_the_last_id_read_after_redis_drops_and_returns() {
    let r = rig();
    r.feed.start().await;
    let (id, out) = r.client(false);
    r.feed.replay(id).await.unwrap();
    msgs(&out);
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    let first = r.bus.event("chat.message", &CHAT.replace("hi", "one"));
    assert_eq!(next_events(&out, 1).await[0]["data"]["text"], "one");
    r.bus.set_read_fails(true);
    until("unreachable", || {
        r.feed.bus_state() == BusReach::Unreachable
    })
    .await;
    let second = r.bus.event("chat.message", &CHAT.replace("hi", "two"));
    r.bus.set_read_fails(false);
    let mut texts = Vec::new();
    until("two", || {
        texts.extend(
            events(&out)
                .iter()
                .map(|v| v["data"]["text"].as_str().unwrap().to_owned()),
        );
        texts.iter().any(|t| t == "two")
    })
    .await;
    advance(10_000).await;
    texts.extend(
        events(&out)
            .iter()
            .map(|v| v["data"]["text"].as_str().unwrap().to_owned()),
    );
    assert_eq!(
        texts,
        ["two"],
        "one was delivered before the drop; two once after, none twice"
    );
    let from_first = r
        .bus
        .reads()
        .iter()
        .filter(|(s, id)| *s == EventStream::Events && *id == first)
        .count();
    assert!(
        from_first >= 1,
        "the first read after the drop starts from the last id: {:?}",
        r.bus.reads()
    );
    assert!(second != first);
}

// @spec DASH-SRV-FEED-002
// BUS-TAIL-003
#[tokio::test(start_paused = true)]
async fn the_id_of_an_entry_that_cannot_be_decoded_is_kept_as_the_tails_position() {
    let r = rig();
    r.feed.start().await;
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    let bad = r.bus.undecodable();
    until("a read from the undecodable entry's id", || {
        r.bus.reads().contains(&(EventStream::Events, bad.clone()))
    })
    .await;
}

// ---------------------------------------------------------------------------------------------------------------- services

fn clocked_tracker(mono: &Arc<AtomicU64>) -> HealthTracker {
    let m = mono.clone();
    HealthTracker::new(HealthTrackerOptions {
        now: Some(Box::new(move || m.load(Ordering::SeqCst) as f64)),
        wall: Some(Box::new(|| 1_000_000.0)),
        known: Some(vec![]),
    })
}

// @spec DASH-SRV-FEED-004
#[tokio::test(start_paused = true)]
async fn services_is_pushed_when_a_derived_state_changes_and_not_for_identical_heartbeats() {
    let mono = Arc::new(AtomicU64::new(100_000));
    let r = rig_with(|o| o.tracker = clocked_tracker(&mono));
    r.feed.start().await;
    let (_, out) = r.client(false);
    msgs(&out);
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    advance(1000).await; // the first tick establishes what is known
    msgs(&out);
    r.bus.heartbeat("brain", "ready", 1, 1_000_000);
    until("a push", || out.queued_bytes() > 0).await;
    let pushed = msgs(&out);
    assert_eq!(kinds(&pushed), ["services"]);
    r.bus.heartbeat("brain", "ready", 1, 1_000_000);
    advance(1000).await;
    assert!(
        msgs(&out).is_empty(),
        "an identical heartbeat pushes nothing"
    );
    r.bus.heartbeat("brain", "degraded", 1, 1_000_000);
    until("a push", || out.queued_bytes() > 0).await;
    let m = msgs(&out);
    assert_eq!(kinds(&m), ["services"]);
    assert_eq!(m[0]["services"][0]["state"], "degraded");
}

// @spec DASH-SRV-FEED-005
#[tokio::test(start_paused = true)]
async fn the_one_second_tick_pushes_a_staleness_transition_without_a_new_heartbeat() {
    let mono = Arc::new(AtomicU64::new(100_000));
    let r = rig_with(|o| o.tracker = clocked_tracker(&mono));
    r.bus.heartbeat("brain", "ready", 1, 1_000_000);
    r.feed.start().await;
    let (_, out) = r.client(false);
    msgs(&out);
    advance(1000).await;
    assert_eq!(msgs(&out)[0]["services"][0]["state"], "up");
    advance(1000).await;
    assert!(msgs(&out).is_empty(), "no change, no push");
    mono.store(100_000 + 16_000, Ordering::SeqCst); // past 3 intervals of 5 s
    advance(1000).await;
    let m = msgs(&out);
    assert_eq!(kinds(&m), ["services"]);
    assert_eq!(m[0]["services"][0]["state"], "stale");
}

// ------------------------------------------------------------------------------------------------------------------ stack

// @spec DASH-SRV-FEED-008, DASH-SRV-FEED-010
#[tokio::test(start_paused = true)]
async fn a_change_of_the_stack_sends_the_stack_message_and_a_fresh_services_message_to_open_clients_only()
 {
    let r = rig();
    let (_, a) = r.client(false);
    let (_, b) = r.client(true);
    let (gone, c) = r.client(false);
    msgs(&a);
    msgs(&b);
    msgs(&c);
    r.feed.disconnect(gone);
    assert!(!c.is_open());
    r.stack.state.lock().unwrap().replace_range(.., "stopped");
    r.feed.stack_changed();
    for o in [&a, &b] {
        let m = msgs(o);
        assert_eq!(kinds(&m), ["stack", "services"]);
        assert_eq!(m[0]["state"], "stopped");
    }
    assert!(msgs(&c).is_empty());
    r.feed.stack_changed();
    assert!(msgs(&a).is_empty(), "an unchanged stack is told once");
    r.feed.stop();
    r.stack.state.lock().unwrap().replace_range(.., "up");
    r.feed.stack_changed();
    assert!(msgs(&a).is_empty(), "after stop nothing is pushed");
}

// @spec DSRV-FEED-001
#[tokio::test(start_paused = true)]
async fn without_a_controller_the_stack_is_docker_unavailable_and_not_probed() {
    let bus = FakeBus::new();
    let feed = Feed::new(FeedOptions::new(bus));
    let out = Outbox::new(QUEUE_CAP);
    feed.connect(false, out.clone());
    let m = msgs(&out);
    assert_eq!(
        m[1],
        json!({"type": "stack", "state": "docker-unavailable",
            "docker": {"ok": false, "detail": "stack status has not been probed yet"},
            "bus": "connected", "action": null, "last": null, "services": []})
    );
    assert_eq!(IdleStack.progress(), None);
    assert_eq!(IdleStack.log_snapshot(), None);
    assert_eq!(
        serde_json::to_string(&IdleStack.snapshot(BusReach::Unreachable)).unwrap(),
        r#"{"state":"docker-unavailable","docker":{"ok":false,"detail":"stack status has not been probed yet"},"bus":"unreachable","action":null,"last":null,"services":[]}"#
    );
}

// @spec DSRV-FEED-004
#[test]
fn the_idle_stack_reports_no_unit_running_and_the_feed_reads_it_from_the_stack() {
    assert!(IdleStack.running_units().is_empty());
    let feed = Feed::new(FeedOptions::new(FakeBus::new()));
    assert!(feed.running_units().is_empty());
}

// ------------------------------------------------------------------------------------------------------------- redaction

// @spec DASH-SET-FEED-011
#[test]
fn a_tool_request_or_confirm_is_sent_with_empty_arguments_and_a_redacted_marker_when_it_held_any() {
    for t in ["tool.request", "tool.confirm"] {
        let data = if t == "tool.request" {
            tool_request(r#"{"q":"secret"}"#)
        } else {
            r#"{"id":"c1","tool":"search","arguments":{"q":"secret"},"origin":"chat","expiresAt":5}"#.into()
        };
        let got: Value = serde_json::from_str(&redacted(t, &data)).unwrap();
        assert_eq!(got["data"]["arguments"], json!({}), "{t}");
        assert_eq!(got["data"]["redacted"], true);
        assert_eq!(
            got["data"].as_object().unwrap().keys().next_back().unwrap(),
            "redacted",
            "the marker is the last member"
        );
    }
    let empty = redacted("tool.request", &tool_request("{}"));
    assert!(!empty.contains("redacted"), "nothing was held: {empty}");
}

// @spec DASH-SET-FEED-011
#[test]
fn arguments_that_are_not_a_plain_object_are_held_and_the_redaction_fails_closed() {
    for args in ["[]", "[1]", "\"x\"", "5", "null", "true"] {
        let got = redacted("tool.request", &tool_request(args));
        assert!(
            got.contains(
                r#""arguments":{},"origin":"chat","round":1,"listed":true,"redacted":true}"#
            ),
            "{args}: {got}"
        );
    }
    // A tool.request with no `arguments` at all.
    let got = redacted(
        "tool.request",
        r#"{"id":"c1","tool":"s","origin":"chat","round":1,"listed":true}"#,
    );
    assert!(
        got.contains(r#""arguments":{}"#) && got.contains(r#""redacted":true"#),
        "{got}"
    );
}

// @spec DASH-SET-FEED-011
#[test]
fn a_tool_result_loses_its_content_and_truncated_and_marks_redacted_only_when_content_was_held() {
    let r = redacted(
        "tool.result",
        r#"{"id":"c1","tool":"s","status":"ok","content":"text","durationMs":3,"truncated":true}"#,
    );
    assert_eq!(
        r,
        r#"{"id":"1-0","type":"tool.result","ts":1,"source":"s","data":{"id":"c1","tool":"s","status":"ok","content":"","durationMs":3,"redacted":true}}"#
    );
    let e = redacted(
        "tool.result",
        r#"{"id":"c1","tool":"s","status":"ok","content":"","durationMs":3}"#,
    );
    assert!(!e.contains("redacted"), "{e}");
    let missing = redacted(
        "tool.result",
        r#"{"id":"c1","tool":"s","status":"ok","durationMs":3}"#,
    );
    assert!(
        missing.contains(r#""content":"""#) && missing.contains(r#""redacted":true"#),
        "{missing}"
    );
}

// @spec DASH-SET-FEED-011
#[test]
fn inject_request_for_the_tools_unit_and_tool_timer_are_emptied_with_no_marker_and_other_targets_stay()
 {
    let tools = redacted(
        "inject.request",
        r#"{"id":"i","target":"tools","kind":"text","text":"private"}"#,
    );
    assert_eq!(
        tools,
        r#"{"id":"1-0","type":"inject.request","ts":1,"source":"s","data":{"id":"i","target":"tools","kind":"text","text":""}}"#
    );
    let chat = r#"{"id":"i","target":"chat","kind":"text","text":"hello"}"#;
    assert_eq!(
        redacted("inject.request", chat),
        whole("inject.request", chat)
    );
    let timer = redacted(
        "tool.timer",
        r#"{"id":"t","note":"call mum","setAt":1,"dueAt":2}"#,
    );
    assert_eq!(
        timer,
        r#"{"id":"1-0","type":"tool.timer","ts":1,"source":"s","data":{"id":"t","note":"","setAt":1,"dueAt":2}}"#
    );
}

// @spec DASH-SET-FEED-011
#[test]
fn recall_text_is_emptied_and_a_memory_that_is_not_an_object_becomes_an_empty_text() {
    let q = redacted(
        "memory.recall.request",
        r#"{"id":"r","query":"what did Sam say"}"#,
    );
    assert_eq!(
        q,
        r#"{"id":"1-0","type":"memory.recall.request","ts":1,"source":"s","data":{"id":"r","query":"","redacted":true}}"#
    );
    let q_empty = redacted("memory.recall.request", r#"{"id":"r","query":""}"#);
    assert!(!q_empty.contains("redacted"));
    let reply = redacted(
        "memory.recall.reply",
        r#"{"id":"r","memories":[{"ts":1,"kind":"chat","who":"a","text":"secret"},{"ts":2,"kind":"note","who":"b","text":""}]}"#,
    );
    assert_eq!(
        reply,
        r#"{"id":"1-0","type":"memory.recall.reply","ts":1,"source":"s","data":{"id":"r","memories":[{"ts":1,"kind":"chat","who":"a","text":""},{"ts":2,"kind":"note","who":"b","text":""}],"redacted":true}}"#
    );
    let all_empty = redacted(
        "memory.recall.reply",
        r#"{"id":"r","memories":[{"ts":2,"kind":"note","who":"b","text":""}]}"#,
    );
    assert!(!all_empty.contains("redacted"));
    let odd = redacted(
        "memory.recall.reply",
        r#"{"id":"r","memories":[5,null,{"text":"x"}]}"#,
    );
    assert!(
        odd.contains(r#""memories":[{"text":""},{"text":""},{"text":""}],"redacted":true"#),
        "{odd}"
    );
    let none = redacted("memory.recall.reply", r#"{"id":"r"}"#);
    assert!(
        none.contains(r#""memories":[]"#) && !none.contains("redacted"),
        "nothing was held: {none}"
    );
}

// @spec DASH-SET-FEED-011
#[test]
fn every_other_event_is_unchanged_by_the_redaction() {
    let chat = whole("chat.message", CHAT);
    assert_eq!(redacted("chat.message", CHAT), chat);
    let other = r#"{"id":"i","target":"tools","kind":"image"}"#;
    assert!(
        redacted("inject.request", other).ends_with(r#""kind":"image","text":""}}"#),
        "a missing text becomes an empty one, as the spread adds it"
    );
}

// @spec DASH-SET-FEED-011, DASH-SET-FEED-012, DASH-SRV-FEED-002
#[tokio::test(start_paused = true)]
async fn a_redacted_socket_is_sent_redacted_events_live_and_in_the_replay_and_a_loopback_one_whole()
{
    let r = rig();
    r.bus
        .event("tool.request", &tool_request(r#"{"q":"secret"}"#));
    r.feed.start().await;
    let (lan, lan_out) = r.client(true);
    let (full, full_out) = r.client(false);
    r.feed.replay(lan).await.unwrap();
    r.feed.replay(full).await.unwrap();
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus
        .event("tool.request", &tool_request(r#"{"q":"live"}"#));
    let lan_m = next_events(&lan_out, 2).await;
    let full_m = next_events(&full_out, 2).await;
    assert_eq!(kinds(&lan_m), ["tool.request", "tool.request"]);
    for m in &lan_m {
        assert_eq!(m["data"]["arguments"], json!({}));
        assert_eq!(m["data"]["redacted"], true);
    }
    assert_eq!(full_m[0]["data"]["arguments"]["q"], "secret");
    assert_eq!(full_m[1]["data"]["arguments"]["q"], "live");
    assert!(full_m[1]["data"].get("redacted").is_none());
}

// -------------------------------------------------------------------------------------------------- progress and the build log

fn progress() -> Value {
    json!({"kind": "launch", "startedAt": 5, "running": true, "rows": [], "logLines": 0})
}

// @spec DASH-HOST-FEED-013, DASH-HOST-FEED-014
#[tokio::test(start_paused = true)]
async fn a_client_is_sent_the_progress_record_then_the_build_log_snapshot_after_the_stack_and_a_redacted_one_neither()
 {
    let r = rig();
    *r.stack.progress.lock().unwrap() = Some(progress());
    *r.stack.log.lock().unwrap() = Some(body(5, 3, true, "screen"));
    let (_, open) = r.client(false);
    let (_, lan) = r.client(true);
    let m = msgs(&open);
    assert_eq!(
        kinds(&m),
        ["services", "stack", "stack-progress", "stack-log"]
    );
    assert_eq!(m[2]["kind"], "launch");
    assert_eq!(
        m[3],
        json!({"type": "stack-log", "run": 5, "seq": 3, "reset": true, "data": "screen"})
    );
    assert_eq!(kinds(&msgs(&lan)), ["services", "stack"]);
}

// @spec DASH-HOST-FEED-013
#[tokio::test(start_paused = true)]
async fn a_progress_push_goes_to_every_open_client_that_is_not_redacted() {
    let r = rig();
    let (_, open) = r.client(false);
    let (_, lan) = r.client(true);
    msgs(&open);
    msgs(&lan);
    r.feed.stack_progress(progress());
    assert_eq!(kinds(&msgs(&open)), ["stack-progress"]);
    assert!(msgs(&lan).is_empty());
}

// @spec DASH-HOST-FEED-015
#[tokio::test(start_paused = true)]
async fn a_delta_goes_to_every_open_client_that_is_not_redacted_in_order() {
    let r = rig();
    let (_, open) = r.client(false);
    let (_, lan) = r.client(true);
    msgs(&open);
    msgs(&lan);
    r.feed.stack_log(body(5, 1, false, "a"));
    r.feed.stack_log(body(5, 2, false, "b"));
    let m = msgs(&open);
    assert_eq!(
        m[0],
        json!({"type": "stack-log", "run": 5, "seq": 1, "data": "a"})
    );
    assert_eq!(m[1]["seq"], 2);
    assert!(msgs(&lan).is_empty());
}

fn big(n: usize) -> String {
    "x".repeat(n)
}

// @spec DASH-HOST-FEED-016
#[tokio::test(start_paused = true)]
async fn a_socket_over_the_backlog_limit_gets_no_delta_until_it_drains_and_then_a_snapshot_at_the_next_delta()
 {
    let r = rig();
    *r.stack.log.lock().unwrap() = Some(body(5, 9, true, "snapshot"));
    let (_, slow) = r.client(false);
    let (_, quick) = r.client(false);
    msgs(&slow);
    msgs(&quick);
    r.feed
        .stack_log(body(5, 1, false, &big(LOG_BACKLOG_MAX + 1))); // sent: nothing was queued
    assert!(slow.queued_bytes() > LOG_BACKLOG_MAX);
    msgs(&quick);
    r.feed.stack_log(body(5, 2, false, "skipped"));
    r.feed.stack_log(body(5, 3, false, "skipped"));
    assert!(
        msgs(&quick).len() == 2,
        "a drained socket keeps getting deltas"
    );
    assert_eq!(
        slow.drain().len(),
        1,
        "only the first reached the slow socket"
    );
    // Drained now: the next delta is replaced by the snapshot, then deltas follow.
    r.feed.stack_log(body(5, 4, false, "d4"));
    let m = msgs(&slow);
    assert_eq!(
        m[0],
        json!({"type": "stack-log", "run": 5, "seq": 9, "reset": true, "data": "snapshot"})
    );
    r.feed.stack_log(body(5, 10, false, "d10"));
    assert_eq!(msgs(&slow)[0]["seq"], 10);
}

// @spec DASH-HOST-FEED-016
#[tokio::test(start_paused = true)]
async fn a_waiting_socket_is_brought_back_with_a_snapshot_by_the_100_ms_tick_even_after_the_action_ended()
 {
    let r = rig();
    *r.stack.log.lock().unwrap() = Some(body(5, 9, true, "snapshot"));
    let (_, slow) = r.client(false);
    msgs(&slow);
    r.feed
        .stack_log(body(5, 1, false, &big(LOG_BACKLOG_MAX + 1)));
    r.feed.stack_log(body(5, 2, false, "skipped")); // over the limit: the socket waits
    slow.drain(); // the peer reads what was queued
    advance(LOG_FLUSH_MS - 1).await;
    assert!(msgs(&slow).is_empty());
    advance(1).await;
    let m = msgs(&slow);
    assert_eq!(kinds(&m), ["stack-log"]);
    assert_eq!(m[0]["reset"], true);
    advance(1000).await;
    assert!(
        msgs(&slow).is_empty(),
        "the tick stops once no socket waits"
    );
}

// @spec DASH-HOST-FEED-016
#[tokio::test(start_paused = true)]
async fn a_waiting_socket_that_has_not_drained_gets_nothing_at_the_tick() {
    let r = rig();
    *r.stack.log.lock().unwrap() = Some(body(5, 9, true, "snapshot"));
    let (_, slow) = r.client(false);
    msgs(&slow);
    r.feed
        .stack_log(body(5, 1, false, &big(LOG_BACKLOG_MAX + 1)));
    r.feed.stack_log(body(5, 2, false, "skipped"));
    advance(500).await;
    assert_eq!(slow.drain().len(), 1, "still only the first");
}

// @spec DASH-HOST-FEED-017
#[tokio::test(start_paused = true)]
async fn a_new_records_reset_goes_to_every_open_non_redacted_socket_the_waiting_ones_too() {
    let r = rig();
    *r.stack.log.lock().unwrap() = Some(body(5, 9, true, "snapshot"));
    let (_, slow) = r.client(false);
    let (_, lan) = r.client(true);
    msgs(&slow);
    msgs(&lan);
    r.feed
        .stack_log(body(5, 1, false, &big(LOG_BACKLOG_MAX + 1)));
    r.feed.stack_log(body(5, 2, false, "skipped")); // now waiting
    r.feed.stack_log(body(6, 0, true, ""));
    let m = msgs(&slow);
    assert_eq!(
        m.last().unwrap(),
        &json!({"type": "stack-log", "run": 6, "seq": 0, "reset": true, "data": ""})
    );
    assert!(msgs(&lan).is_empty());
    advance(1000).await;
    assert!(
        msgs(&slow).is_empty(),
        "the reset ended its wait: no snapshot follows"
    );
    r.feed.stack_log(body(6, 1, false, "x"));
    assert_eq!(msgs(&slow)[0]["seq"], 1, "deltas follow the reset");
}

// ----------------------------------------------------------------------------------------------------------------- queues

// @spec DSRV-WS-002, DSRV-WS-004
#[test]
fn the_queue_counts_bytes_of_message_text_and_closes_past_its_cap_freeing_what_it_held() {
    let o = Outbox::new(10);
    assert!(o.send("12345".into()));
    assert!(o.send("12é4".into()), "é is 2 bytes: 5 in all");
    assert_eq!(o.queued_bytes(), 10, "up to the cap is allowed");
    assert!(o.is_open());
    assert!(!o.send("x".into()), "one byte more is past it");
    assert!(!o.is_open());
    assert!(o.is_overflowed());
    assert_eq!(o.queued_bytes(), 0, "the queue is freed");
    assert!(o.drain().is_empty());
    assert!(!o.send("y".into()), "a closed queue takes nothing");
}

// @spec DSRV-WS-004
#[test]
fn the_default_cap_is_16_mib_and_one_message_over_it_closes_the_socket() {
    assert_eq!(QUEUE_CAP, 16_777_216);
    let o = Outbox::new(QUEUE_CAP);
    assert!(o.send("x".repeat(QUEUE_CAP)));
    assert!(!o.send("y".into()));
    assert!(o.is_overflowed());
    let o = Outbox::new(QUEUE_CAP);
    assert!(!o.send("x".repeat(QUEUE_CAP + 1)));
    assert!(o.is_overflowed());
}

// @spec DSRV-WS-005
#[tokio::test(start_paused = true)]
async fn the_feed_drops_no_message_for_a_socket_below_the_cap() {
    let r = rig();
    let (id, out) = r.client(false);
    r.feed.replay(id).await.unwrap();
    msgs(&out);
    for i in 0..1000 {
        r.feed.stack_log(body(1, i, false, "x"));
    }
    assert_eq!(msgs(&out).len(), 1000);
}

// @spec DSRV-WS-004, DSRV-WS-005
#[tokio::test(start_paused = true)]
async fn a_socket_the_feed_overflows_is_closed_and_the_others_are_unaffected() {
    let r = rig();
    let tiny = Outbox::new(2000);
    r.feed.connect(false, tiny.clone());
    let (_, ok) = r.client(false);
    msgs(&ok);
    r.feed.stack_changed();
    assert!(
        !tiny.is_open(),
        "the snapshot and the stack message did not fit"
    );
    assert!(tiny.is_overflowed());
    assert!(ok.is_open());
}

// @spec DSRV-WS-008
#[tokio::test(start_paused = true)]
async fn a_stopped_feed_registers_no_socket_and_a_late_subscriber_sees_the_stop() {
    let r = rig();
    r.feed.stop();
    let out = Outbox::new(QUEUE_CAP);
    assert!(r.feed.connect(false, out.clone()).is_none());
    assert_eq!(r.feed.client_count(), 0);
    assert!(msgs(&out).is_empty(), "a refused socket is sent nothing");
    let mut late = r.feed.stopped();
    tokio::time::timeout(Duration::from_secs(1), late.wait_for(|s| *s))
        .await
        .expect("the stop is seen by a subscriber that came after it")
        .unwrap();
}

// @spec DSRV-WS-004
#[test]
fn bytes_held_for_a_socket_count_toward_its_cap_until_released() {
    let o = Outbox::new(10);
    assert!(o.hold(6));
    assert_eq!(o.queued_bytes(), 6);
    assert!(!o.send("12345".into()), "6 held and 5 queued pass the cap");
    assert!(o.is_overflowed());
    let o = Outbox::new(10);
    assert!(o.hold(6));
    o.release(6);
    assert!(
        o.send("1234567890".into()),
        "a released hold counts no more"
    );
    assert!(!o.hold(1));
}

// @spec DSRV-WS-004
#[tokio::test(start_paused = true)]
async fn the_events_held_while_a_replay_is_read_count_toward_the_socket_cap() {
    let r = rig();
    r.feed.start().await;
    let tiny = Outbox::new(3000);
    let id = r.feed.connect(false, tiny.clone()).unwrap();
    until("tails waiting", || r.bus.reads().len() >= 2).await;
    r.bus.hold_recent();
    let replay = {
        let feed = r.feed.clone();
        tokio::spawn(async move { feed.replay(id).await })
    };
    until("the replay read began", || {
        r.bus
            .recents()
            .iter()
            .filter(|(s, _)| *s == EventStream::Events)
            .count()
            >= 1
    })
    .await;
    let big = CHAT.replace("hi", &"x".repeat(400));
    for _ in 0..20 {
        r.bus.event("chat.message", &big);
    }
    until("the socket is closed by the cap", || !tiny.is_open()).await;
    assert!(tiny.is_overflowed());
    assert_eq!(tiny.queued_bytes(), 0, "the queue and the hold are freed");
    r.bus.release_recent();
    replay.await.unwrap().unwrap();
    assert!(msgs(&tiny).is_empty());
}

// ------------------------------------------------------------------------------------------------------ the services snapshot

/// A stack whose decoration gives every service the Compose restart count 2.
struct Restarting(FakeStack);

impl StackSource for Restarting {
    fn snapshot(&self, bus: BusReach) -> Value {
        self.0.snapshot(bus)
    }
    fn progress(&self) -> Option<Value> {
        None
    }
    fn log_snapshot(&self) -> Option<StackLogBody> {
        None
    }
    fn running_units(&self) -> Vec<String> {
        Vec::new()
    }
    fn decorate(
        &self,
        mut services: Vec<cohost_control::health::ServiceHealth>,
    ) -> Vec<cohost_control::health::ServiceHealth> {
        for s in &mut services {
            s.container_restarts = Some(2);
        }
        services
    }
}

// @spec DSRV-RTE-005, DASH-SRV-FEED-010
#[tokio::test]
async fn the_services_snapshot_is_the_list_a_socket_is_sent_with_the_stacks_restart_counts_applied()
{
    let plain = rig();
    let list = plain.feed.services();
    assert!(!list.is_empty() && list.iter().all(|s| s.container_restarts.is_none()));
    let (_, out) = plain.client(false);
    let first = msgs(&out).remove(0);
    let want: Vec<Value> = list.iter().map(|s| s.to_json()).collect();
    assert_eq!(first, json!({"type": "services", "services": want}));

    let stack = Arc::new(Restarting(FakeStack {
        state: Mutex::new("running".into()),
        progress: Mutex::new(None),
        log: Mutex::new(None),
    }));
    let decorated = rig_with(|o| o.stack = stack.clone());
    let list = decorated.feed.services();
    assert!(list.iter().all(|s| s.container_restarts == Some(2)));
    let (_, out) = decorated.client(false);
    let first = msgs(&out).remove(0);
    let want: Vec<Value> = list.iter().map(|s| s.to_json()).collect();
    assert_eq!(first, json!({"type": "services", "services": want}));
    assert_eq!(first["services"][0]["containerRestarts"], 2);
}

// @spec DSRV-FEED-006, DASH-SRV-FEED-008, DSRV-STK-029
#[tokio::test(start_paused = true)]
async fn a_bus_flip_refreshes_the_stack_service_so_its_listeners_fire_once_each_a_push_and_a_re_delivery_run()
 {
    let bus = FakeBus::new();
    let cell: Arc<OnceLock<Feed>> = Arc::default();
    let reach = cell.clone();
    let svc = StackService::new(StackServiceOptions {
        bus: Arc::new(move || reach.get().map_or(BusReach::Connected, Feed::bus_state)),
        lock: None,
        pid: Some(4242),
        derive: None,
        probe: Duration::from_secs(3600),
        now: Some(Arc::new(|| 5)),
    });
    let mut o = FeedOptions::new(bus.clone());
    o.stack = svc.clone();
    let feed = Feed::new(o);
    let _ = cell.set(feed.clone());
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = runs.clone();
    let redeliver: Redeliver = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(Redelivered {
                delivered: vec![],
                failures: vec![],
            })
        })
    });
    let redeliverer = Redeliverer::new(RedelivererDeps {
        redeliver,
        acquire: Arc::new(|_| Ok(Box::new(()) as Claim)),
        log: tracing::Dispatch::none(),
        now: None,
    });
    feed.start().await;
    redeliverer.start().await;
    let told = feed.clone();
    let _push = svc.on_change(Arc::new(move |_| told.stack_changed()));
    let asked = redeliverer.clone();
    let _ask = svc.on_change(Arc::new(move |_| asked.ask()));
    let (_, out) = {
        let o = Outbox::new(QUEUE_CAP);
        (feed.connect(false, o.clone()).expect("the feed runs"), o)
    };
    until("tails waiting", || bus.reads().len() >= 2).await;
    let base = runs.load(Ordering::SeqCst);
    msgs(&out);
    let pushes = |bus_is: &str, seen: &mut usize| {
        *seen += msgs(&out)
            .iter()
            .filter(|v| v["type"] == "stack" && v["bus"] == bus_is)
            .count();
        *seen
    };
    let mut unreachable = 0;
    bus.set_read_fails(true);
    until("unreachable", || feed.bus_state() == BusReach::Unreachable).await;
    until("one run", || runs.load(Ordering::SeqCst) > base).await;
    settle().await;
    assert_eq!(runs.load(Ordering::SeqCst), base + 1, "one run request");
    assert_eq!(pushes("unreachable", &mut unreachable), 1, "one stack push");
    let mut connected = 0;
    bus.set_read_fails(false);
    until("connected", || feed.bus_state() == BusReach::Connected).await;
    until("a second run", || runs.load(Ordering::SeqCst) > base + 1).await;
    settle().await;
    assert_eq!(runs.load(Ordering::SeqCst), base + 2, "one run request");
    assert_eq!(pushes("connected", &mut connected), 1, "one stack push");
}
