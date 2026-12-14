//! The progress record of a launch, rebuild or restart-all, its build terminal, its plain-text log and what the feed is told of them
//! (DASH-HOST-STACK-011 to -013, -017, -019, -020, -023, -024, DASH-HOST-FEED-013 to -018, DSRV-STK-021 to -023), ported from
//! `services/dashboard/test/{stack-progress,stack-log}.test.ts`. Time is the runtime's, paused: the 100 ms frames and the 250 ms throttle
//! move only when a test advances it, and the service's clock is a number the test sets.
//!
//! No test here runs a program: every action is a fake `StackOps` whose long actions park until the test finishes them.
mod common;
use cohost_control::build_events::BuildEvent;
use cohost_control::controller::{ActionOptions, ControlResult, LifecycleAction, RuntimeResult};
use cohost_control::exec::OutputStream;
use cohost_control::stack::{
    ContainerStatus, DockerState, RestartOutcome, StackActionKind, StackResult, StackStatus,
};
use cohost_dashboard::bus::BoxFut;
use cohost_dashboard::feed::{
    BusReach, Feed, FeedOptions, Outbox, QUEUE_CAP, StackLogBody, StackSource,
};
use cohost_dashboard::stack::{StackOps, StackRequest, StackService, StackServiceOptions};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};

use StackActionKind::{Launch, Rebuild, Restart, Stop};

// ------------------------------------------------------------------------------------------------------------------ the rig

struct Ops {
    status: Mutex<StackStatus>,
    parked: Mutex<Option<oneshot::Sender<StackResult>>>,
    entered: Notify,
}

impl Ops {
    fn new(status: StackStatus) -> Arc<Ops> {
        Arc::new(Ops {
            status: Mutex::new(status),
            parked: Default::default(),
            entered: Notify::new(),
        })
    }
    async fn park(&self) -> StackResult {
        let (tx, rx) = oneshot::channel();
        *self.parked.lock().unwrap() = Some(tx);
        self.entered.notify_one();
        rx.await.unwrap_or_default()
    }
    fn finish(&self, r: StackResult) {
        self.parked
            .lock()
            .unwrap()
            .take()
            .expect("parked")
            .send(r)
            .ok();
    }
}

impl StackOps for Ops {
    fn status(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(async { self.status.lock().unwrap().clone() })
    }
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(async { self.status.lock().unwrap().clone() })
    }
    fn launch(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park())
    }
    fn rebuild(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park())
    }
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park())
    }
    fn restart_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park())
    }
    fn consolidate(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async {
            RuntimeResult {
                ok: true,
                detail: None,
            }
        })
    }
    fn reembed(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async { RuntimeResult::ok() })
    }
    fn reflect(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async { RuntimeResult::ok() })
    }
    fn lifecycle(
        &self,
        _: LifecycleAction,
        _: &str,
        _: ActionOptions,
    ) -> BoxFut<'_, ControlResult> {
        Box::pin(async {
            ControlResult {
                ok: true,
                detail: None,
                refused: None,
            }
        })
    }
}

fn container(service: &str, status: &str, health: Option<&str>) -> ContainerStatus {
    ContainerStatus {
        service: service.into(),
        status: status.into(),
        health: health.map(Into::into),
        ..Default::default()
    }
}

fn status(services: Vec<ContainerStatus>) -> StackStatus {
    StackStatus {
        docker: DockerState {
            ok: true,
            detail: None,
        },
        services,
    }
}

fn up() -> StackStatus {
    status(vec![
        container("redis", "running", Some("healthy")),
        container("cortex", "running", None),
    ])
}

fn ok() -> StackResult {
    StackResult {
        ok: true,
        ..Default::default()
    }
}

/// What the feed is told, in order.
#[derive(Debug, Clone, PartialEq)]
enum Told {
    Log(u64, u64, bool, String),
    Progress(Value),
}

struct Rig {
    svc: Arc<StackService>,
    ops: Arc<Ops>,
    clock: Arc<AtomicU64>,
    told: Arc<Mutex<Vec<Told>>>,
    woke: Arc<Notify>,
}

impl Rig {
    async fn new(initial: StackStatus) -> Rig {
        let clock = Arc::new(AtomicU64::new(1_000));
        let c = clock.clone();
        let svc = StackService::new(StackServiceOptions {
            bus: Arc::new(|| BusReach::Connected),
            lock: None,
            pid: Some(1),
            derive: None,
            probe: Duration::from_millis(5000),
            now: Some(Arc::new(move || c.load(Ordering::SeqCst))),
        });
        let ops = Ops::new(initial);
        svc.attach(ops.clone());
        svc.probe().await;
        let told: Arc<Mutex<Vec<Told>>> = Default::default();
        let woke = Arc::new(Notify::new());
        let (t, w) = (told.clone(), woke.clone());
        svc.on_log(Arc::new(move |m: &StackLogBody| {
            t.lock()
                .unwrap()
                .push(Told::Log(m.run, m.seq, m.reset, m.data.clone()));
            w.notify_one();
        }));
        let (t, w) = (told.clone(), woke.clone());
        svc.on_progress(Arc::new(move |p: &Value| {
            t.lock().unwrap().push(Told::Progress(p.clone()));
            w.notify_one();
        }));
        Rig {
            svc,
            ops,
            clock,
            told,
            woke,
        }
    }

    /// Starts `kind` and waits for the fake to park it.
    async fn start(&self, kind: StackActionKind) {
        assert_eq!(self.svc.request(kind).unwrap(), StackRequest::Started(kind));
        tokio::time::timeout(Duration::from_secs(30), self.ops.entered.notified())
            .await
            .unwrap();
    }

    fn told(&self) -> Vec<Told> {
        self.told.lock().unwrap().clone()
    }

    fn deltas(&self) -> Vec<(u64, String)> {
        self.told()
            .into_iter()
            .filter_map(|t| match t {
                Told::Log(_, seq, false, data) => Some((seq, data)),
                _ => None,
            })
            .collect()
    }

    fn progresses(&self) -> Vec<Value> {
        self.told()
            .into_iter()
            .filter_map(|t| {
                if let Told::Progress(p) = t {
                    Some(p)
                } else {
                    None
                }
            })
            .collect()
    }

    /// Returns once `pred` holds of what the feed was told, woken by each message.
    async fn until(&self, pred: impl Fn(&[Told]) -> bool) {
        tokio::time::timeout(Duration::from_secs(30), async {
            while !pred(&self.told()) {
                self.woke.notified().await;
            }
        })
        .await
        .expect("what the test waits for was never told");
    }

    /// Moves the runtime's time on and lets the tasks it wakes run.
    async fn advance(&self, ms: u64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
        tokio::time::advance(Duration::from_millis(ms)).await;
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
    }

    /// Returns once no action runs, woken by the snapshot's changes.
    async fn idle(&self) {
        let wake = Arc::new(Notify::new());
        let w = wake.clone();
        let id = self.svc.on_change(Arc::new(move |_| w.notify_one()));
        while !self.svc.snapshot_now()["action"].is_null() {
            tokio::time::timeout(Duration::from_secs(30), wake.notified())
                .await
                .expect("the action never ended");
        }
        self.svc.off_change(id);
    }

    /// Finishes the parked action and waits until the service is idle.
    async fn end(&self, r: StackResult) {
        self.ops.finish(r);
        self.until(|t| {
            t.iter()
                .any(|m| matches!(m, Told::Progress(p) if p["running"] == false))
        })
        .await;
    }
}

fn text(line: &str) -> BuildEvent {
    BuildEvent::Text {
        stream: OutputStream::Stderr,
        line: line.into(),
    }
}

fn compose(id: &str, status: &str, text: &str) -> BuildEvent {
    BuildEvent::Compose {
        id: id.into(),
        status: status.into(),
        text: text.into(),
        parent: None,
        details: None,
        current: None,
        total: None,
        percent: None,
    }
}

fn log_text(rig: &Rig) -> String {
    rig.svc.log_file().expect("a record").text
}

// ------------------------------------------------------------------------------------------------------------------ the record

// @spec DASH-HOST-STACK-011, DASH-HOST-FEED-017, DSRV-STK-021
#[tokio::test(start_paused = true)]
async fn a_launch_starts_a_record_with_no_rows_and_an_empty_terminal_sent_as_a_reset_before_its_first_progress()
 {
    let rig = Rig::new(up()).await;
    assert!(
        rig.svc.progress().is_none()
            && rig.svc.log_snapshot().is_none()
            && rig.svc.log_file().is_none(),
        "no record before the first action"
    );
    rig.start(Launch).await;
    let p = rig.svc.progress().unwrap();
    assert_eq!(
        p,
        json!({"kind": "launch", "startedAt": 1000, "running": true, "rows": [], "logLines": 0})
    );
    let snap = rig.svc.log_snapshot().unwrap();
    assert_eq!((snap.run, snap.seq, snap.reset), (1000, 0, true));
    let told = rig.told();
    assert!(matches!(&told[0], Told::Log(1000, 0, true, _)), "{told:?}");
    assert!(
        matches!(&told[1], Told::Progress(p) if p["running"] == true),
        "the reset comes before the first stack-progress"
    );
    assert_eq!(rig.svc.log_file().unwrap().name, "cohost-launch-1000.log");
    assert_eq!(rig.svc.log_file().unwrap().text, "");
}

// @spec DASH-HOST-STACK-011
#[tokio::test(start_paused = true)]
async fn a_stop_leaves_the_record_and_the_next_rebuild_replaces_it() {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    rig.svc.build_output(Launch, &text("kept"));
    rig.end(ok()).await;
    rig.start(Stop).await;
    let p = rig.svc.progress().unwrap();
    assert_eq!(
        (p["kind"].clone(), p["running"].clone()),
        (json!("launch"), json!(false)),
        "a stop leaves it"
    );
    assert!(log_text(&rig).contains("kept"));
    rig.ops.finish(ok());
    rig.idle().await;
    rig.clock.store(5_000, Ordering::SeqCst);
    rig.start(Rebuild).await;
    let p = rig.svc.progress().unwrap();
    assert_eq!(
        (
            p["kind"].clone(),
            p["startedAt"].clone(),
            p["logLines"].clone()
        ),
        (json!("rebuild"), json!(5000), json!(0))
    );
    assert_eq!(log_text(&rig), "");
}

// @spec DASH-HOST-STACK-019, DASH-HOST-FEED-015, DSRV-STK-022
#[tokio::test(start_paused = true)]
async fn every_100_ms_a_non_empty_frame_is_written_and_sent_as_a_delta_numbered_from_1_and_an_empty_one_is_not()
 {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    rig.svc.build_output(Launch, &text("first"));
    rig.advance(99).await;
    assert_eq!(rig.deltas().len(), 0);
    rig.advance(1).await;
    rig.until(|t| t.iter().any(|m| matches!(m, Told::Log(_, 1, false, _))))
        .await;
    assert!(rig.deltas()[0].1.contains("first"));
    rig.advance(300).await;
    assert_eq!(rig.deltas().len(), 1, "an empty frame is not written");
    rig.svc.build_output(Launch, &text("second"));
    rig.advance(100).await;
    rig.until(|t| t.iter().any(|m| matches!(m, Told::Log(_, 2, false, _))))
        .await;
    let snap = rig.svc.log_snapshot().unwrap();
    assert_eq!((snap.run, snap.seq, snap.reset), (1000, 2, true));
    assert!(
        snap.data.contains("first") && snap.data.contains("second"),
        "the snapshot holds every delta up to its seq"
    );
}

// @spec DASH-HOST-STACK-019, DASH-HOST-STACK-024, DASH-HOST-FEED-018
#[tokio::test(start_paused = true)]
async fn the_end_writes_the_last_frame_at_once_before_the_final_progress_and_no_frame_follows() {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    rig.end(ok()).await;
    let told = rig.told();
    let last_delta = told
        .iter()
        .rposition(|t| matches!(t, Told::Log(_, _, false, d) if d.contains("FINISHED")))
        .expect("the FINISHED frame");
    let final_progress = told
        .iter()
        .rposition(|t| matches!(t, Told::Progress(p) if p["running"] == false))
        .unwrap();
    assert!(
        last_delta < final_progress,
        "the final delta goes before the final stack-progress: {told:?}"
    );
    let n = rig.deltas().len();
    rig.svc.build_output(Launch, &text("late"));
    rig.advance(1000).await;
    assert_eq!(rig.deltas().len(), n, "no frame after the end");
    assert!(!log_text(&rig).contains("late"));
    let p = rig.svc.progress().unwrap();
    assert_eq!(
        (p["ok"].clone(), p["running"].clone()),
        (json!(true), json!(false))
    );
}

// @spec DASH-HOST-FEED-013
#[tokio::test(start_paused = true)]
async fn progress_is_pushed_at_once_for_a_change_outside_the_window_then_one_push_at_its_end_and_the_end_at_once()
 {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    let base = rig.progresses().len();
    rig.svc.build_output(Launch, &text("one")); // inside the window the start opened
    rig.svc.build_output(Launch, &text("two"));
    assert_eq!(rig.progresses().len(), base, "changes in the window wait");
    rig.advance(249).await;
    assert_eq!(rig.progresses().len(), base);
    rig.advance(1).await;
    assert_eq!(
        rig.progresses().len(),
        base + 1,
        "one push at the window's end"
    );
    assert_eq!(
        rig.progresses().last().unwrap()["logLines"],
        2,
        "carrying the latest record"
    );
    rig.advance(250).await; // the window that push opened ends quiet
    rig.svc.build_output(Launch, &text("three"));
    assert_eq!(
        rig.progresses().len(),
        base + 2,
        "a change with no push in the last 250 ms goes at once"
    );
    rig.svc.build_output(Launch, &text("four"));
    assert_eq!(rig.progresses().len(), base + 2);
    rig.end(ok()).await;
    let last = rig.progresses().pop().unwrap();
    assert_eq!(
        (
            last["running"].clone(),
            last["ok"].clone(),
            last["logLines"].clone()
        ),
        (json!(false), json!(true), json!(5)),
        "the final record, FINISHED counted"
    );
}

// @spec DSRV-STK-025
#[tokio::test(start_paused = true)]
async fn a_window_that_woke_after_a_newer_one_opened_leaves_the_newer_one_open() {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    let stale = rig.svc.progress_window(); // the window the first launch opened
    rig.end(ok()).await; // the end's push closes it: a task of it that woke now would wait for the lock this takes
    rig.start(Rebuild).await; // and the next action's start opens a new one
    assert!(rig.svc.progress_window() > stale);
    let base = rig.progresses().len();
    rig.svc.progress_window_ended(stale); // the late task takes the lock
    rig.svc
        .build_output(Rebuild, &text("inside the new window"));
    assert_eq!(
        rig.progresses().len(),
        base,
        "the change waits for the window's end, as no push was made in the last 250 ms"
    );
    rig.advance(250).await;
    assert_eq!(rig.progresses().len(), base + 1, "and goes out then, once");
}

// @spec DASH-HOST-STACK-011
#[tokio::test(start_paused = true)]
async fn rows_come_from_the_parser_a_started_container_takes_its_health_and_an_ok_end_settles_the_rest()
 {
    let rig = Rig::new(status(vec![container(
        "cortex",
        "running",
        Some("starting"),
    )]))
    .await;
    rig.start(Launch).await;
    rig.svc.build_output(
        Launch,
        &compose("Container cohost-cortex-1", "Working", "Starting"),
    );
    rig.svc.build_output(
        Launch,
        &compose("Container cohost-cortex-1", "Done", "Started"),
    );
    let rows = rig.svc.progress().unwrap()["rows"].clone();
    assert_eq!(rows[0]["service"], "cortex");
    assert_eq!(
        rows[0]["state"], "waiting",
        "a started container whose health is starting waits"
    );
    rig.svc
        .observe(status(vec![container(
            "cortex",
            "running",
            Some("healthy"),
        )]))
        .await;
    assert_eq!(rig.svc.progress().unwrap()["rows"][0]["state"], "healthy");
    rig.svc
        .observe(status(vec![container(
            "cortex",
            "running",
            Some("unhealthy"),
        )]))
        .await;
    let row = rig.svc.progress().unwrap()["rows"][0].clone();
    assert_eq!(
        (row["state"].clone(), row["detail"].clone()),
        (json!("failed"), json!("unhealthy"))
    );
    rig.end(StackResult {
        ok: true,
        services: Some(vec![container("cortex", "running", Some("healthy"))]),
        ..Default::default()
    })
    .await;
    assert_eq!(
        rig.svc.progress().unwrap()["rows"][0]["state"],
        "healthy",
        "the action's result gives the health an ok end settles on"
    );
}

// @spec DASH-HOST-STACK-013, DASH-HOST-STACK-017, DASH-HOST-STACK-024
#[tokio::test(start_paused = true)]
async fn a_restart_all_has_a_row_and_a_plain_line_for_each_phase_and_each_outcome_before_failed() {
    let rig = Rig::new(up()).await;
    rig.start(Restart).await;
    rig.svc.on_phase(Restart, "restarting redis");
    rig.svc.on_phase(Restart, "restarting cortex");
    assert_eq!(
        rig.svc.progress().unwrap()["rows"],
        json!([{"service": "redis", "state": "done"}, {"service": "cortex", "state": "restarting"}])
    );
    let result = StackResult {
        ok: false,
        detail: Some("cortex failed to restart".into()),
        restarts: vec![
            RestartOutcome {
                id: "redis".into(),
                ok: true,
                detail: None,
            },
            RestartOutcome {
                id: "cortex".into(),
                ok: false,
                detail: Some("boom".into()),
            },
        ],
        ..Default::default()
    };
    rig.end(result).await;
    let p = rig.svc.progress().unwrap();
    assert_eq!(
        p["rows"],
        json!([{"service": "redis", "state": "done"}, {"service": "cortex", "state": "failed", "detail": "boom"}])
    );
    assert_eq!(
        p["failure"],
        json!({"service": "cortex", "lines": ["boom"]})
    );
    let log = log_text(&rig);
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(
        lines[..4],
        [
            "restarting redis",
            "restarting cortex",
            "redis restarted",
            "cortex failed: boom"
        ]
    );
    assert!(lines[4].starts_with("FAILED "), "{lines:?}");
}

// @spec DASH-HOST-STACK-017, DASH-HOST-STACK-023, DASH-HOST-STACK-024
#[tokio::test(start_paused = true)]
async fn a_failed_launchs_failure_is_the_last_10_lines_of_the_build_else_the_detail_and_the_detail_and_waiting_are_lines()
 {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    for i in 0..12 {
        rig.svc.build_output(Launch, &text(&format!("line {i}")));
    }
    rig.svc.on_phase(Launch, "waiting");
    rig.end(StackResult {
        ok: false,
        detail: Some("did not become ready".into()),
        ..Default::default()
    })
    .await;
    let p = rig.svc.progress().unwrap();
    let lines: Vec<String> = p["failure"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap().to_string())
        .collect();
    assert_eq!(lines.len(), 10, "{lines:?}");
    assert_eq!(lines[0], "line 3");
    assert_eq!(lines[9], "waiting for the containers to be ready");
    assert!(p["failure"].get("service").is_none());
    let log = log_text(&rig);
    let at = |s: &str| log.find(s).unwrap_or_else(|| panic!("{s} in {log}"));
    assert!(
        at("waiting for the containers") < at("did not become ready")
            && at("did not become ready") < at("FAILED")
    );
    // With no lines at all the failure is the detail.
    let bare = Rig::new(up()).await;
    bare.start(Launch).await;
    bare.end(StackResult {
        ok: false,
        detail: Some("docker is gone".into()),
        ..Default::default()
    })
    .await;
    assert_eq!(
        bare.svc.progress().unwrap()["failure"],
        json!({"lines": ["docker is gone"]})
    );
}

// @spec DASH-HOST-STACK-020
#[tokio::test(start_paused = true)]
async fn the_log_file_is_the_plain_lines_and_counts_every_line_as_log_lines() {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    for i in 0..3 {
        rig.svc
            .build_output(Launch, &text(&format!("\x1b[31mred {i}\x1b[0m")));
    }
    assert_eq!(rig.svc.progress().unwrap()["logLines"], 3);
    assert_eq!(
        log_text(&rig),
        "red 0\nred 1\nred 2\n",
        "the plain text: no escape"
    );
    rig.end(ok()).await;
    assert_eq!(rig.svc.progress().unwrap()["logLines"], 4);
    assert!(
        log_text(&rig).ends_with("s\n")
            && log_text(&rig)
                .lines()
                .last()
                .unwrap()
                .starts_with("FINISHED ")
    );
}

// @spec DASH-HOST-FEED-014, DSRV-STK-021
#[tokio::test(start_paused = true)]
async fn a_snapshot_taken_between_frames_holds_exactly_the_deltas_up_to_its_seq() {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    rig.svc.build_output(Launch, &text("alpha"));
    rig.advance(100).await;
    let early = rig.svc.log_snapshot().unwrap();
    rig.svc.build_output(Launch, &text("beta"));
    rig.advance(100).await;
    rig.until(|t| t.iter().any(|m| matches!(m, Told::Log(_, 2, false, _))))
        .await;
    let late = rig.svc.log_snapshot().unwrap();
    assert_eq!((early.seq, late.seq), (1, 2));
    assert!(early.data.contains("alpha") && !early.data.contains("beta"));
    assert!(late.data.contains("alpha") && late.data.contains("beta"));
    // Written into a fresh terminal, a snapshot holds what the terminal that took it holds.
    let mut fresh = cohost_dashboard::terminal::BuildScreen::new();
    fresh.write(&late.data);
    assert!(fresh.serialise().contains("beta"));
}

// @spec DSRV-TERM-008, DSRV-STK-023
#[tokio::test(start_paused = true)]
async fn the_snapshot_of_a_build_with_a_colour_for_every_character_leaves_the_socket_open_and_is_the_screen_rows()
 {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    for i in 0..5100usize {
        let line: String = (0..119usize)
            .map(|c| format!("\x1b[38;5;{}mx", 16 + (i * 119 + c) % 240))
            .collect();
        rig.svc.build_output(Launch, &text(&line));
    }
    rig.advance(100).await;
    rig.until(|t| t.iter().any(|m| matches!(m, Told::Log(_, 1, false, _))))
        .await;
    let feed = Feed::new({
        let mut o = FeedOptions::new(common::fake_bus::FakeBus::new());
        o.stack = rig.svc.clone();
        o
    });
    let out = Outbox::new(QUEUE_CAP);
    feed.connect(false, out.clone()).expect("the feed runs");
    assert!(
        out.is_open() && !out.is_overflowed(),
        "the socket stays open"
    );
    let sent = out.drain();
    let log = sent
        .iter()
        .find(|m| m.contains("\"type\":\"stack-log\""))
        .expect("the build log's snapshot is sent");
    assert!(log.contains("\"reset\":true"));
    assert!(
        log.len() < QUEUE_CAP / 2,
        "the message is {} bytes",
        log.len()
    );
    let value: Value = serde_json::from_str(log).unwrap();
    assert_eq!(
        value["data"].as_str().unwrap().split("\r\n").count(),
        20,
        "the screen's 20 rows"
    );
}

// @spec DSRV-STK-023
#[tokio::test(start_paused = true)]
async fn a_listener_that_is_dropped_hears_nothing_more_and_the_feed_is_told_with_no_lock_held() {
    let rig = Rig::new(up()).await;
    let heard: Arc<Mutex<usize>> = Default::default();
    let (h, svc) = (heard.clone(), rig.svc.clone());
    let id = rig.svc.on_progress(Arc::new(move |_| {
        // A listener may read the service: no lock of the service's is held while it runs.
        let _ = svc.progress();
        let _ = svc.log_snapshot();
        *h.lock().unwrap() += 1;
    }));
    rig.start(Launch).await;
    let n = *heard.lock().unwrap();
    assert!(n >= 1);
    rig.svc.off_progress(id);
    rig.end(ok()).await;
    assert_eq!(*heard.lock().unwrap(), n);
}

// @spec DASH-HOST-STACK-030
#[tokio::test(start_paused = true)]
async fn an_installed_launchs_pull_is_phase_pulling_and_its_events_become_pulling_rows_and_terminal_lines()
 {
    let rig = Rig::new(up()).await;
    rig.start(Launch).await;
    rig.svc.on_phase(Launch, "pulling");
    assert_eq!(rig.svc.snapshot_now()["action"]["phase"], "pulling");
    let chat = "Image ghcr.io/codercoco-studios/cohost-chat:0.2.0";
    rig.svc.build_output(
        Launch,
        &compose("Image redis:8.10.3-alpine", "Done", "Skipped"),
    );
    rig.svc
        .build_output(Launch, &compose(chat, "Working", "Pulling"));
    let rows = rig.svc.progress().unwrap()["rows"].clone();
    assert_eq!(
        (
            rows.as_array().unwrap().len(),
            rows[0]["service"].clone(),
            rows[0]["state"].clone()
        ),
        (1, json!("chat"), json!("pulling")),
        "a skipped image has no row: {rows}"
    );
    rig.svc
        .build_output(Launch, &compose(chat, "Done", "Pulled"));
    assert_eq!(rig.svc.progress().unwrap()["rows"][0]["state"], "pulled");
    let log = log_text(&rig);
    assert!(
        log.contains("cohost-chat:0.2.0"),
        "the pull reaches the terminal: {log}"
    );
}
