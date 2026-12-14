//! The credentials re-delivery (settings-store STORE-DLV-005; DSRV-STK-026 to -035). Ported from `services/dashboard/test/deliver.test.ts`
//! and the re-delivery case of `service.test.ts`.
//!
//! No test here runs a program, and no secret is real. A delivery is a fake `Redeliver` or `StackOps::redeliver`, the control crate's
//! provisioner over a fake docker and a fake credential source, or the real controller over a scripted executor
//! (`StackConfig::with_exec`); nothing builds `StackConfig::process`. Every secret value is `test-value-1`, every file is under a
//! temporary directory, and the tests order their tasks with notifications and a bounded wait, never with a sleep.
mod common;
use cohost_control::compose::StackRead;
use cohost_control::controller::{ActionOptions, ControlResult, LifecycleAction, RuntimeResult};
use cohost_control::docker::DOCKER_NOT_FOUND;
use cohost_control::exec::{Exec, ExecError, ExecOptions, ExecOutput};
use cohost_control::health::HeartbeatData;
use cohost_control::lock::{LifecycleLock, LockOptions};
use cohost_control::provision::{
    ComposeProvisioner, CredentialSource, DockerRun, DockerRunOpts, POCKET_SCRIPT,
    ProvisionerOptions, Redelivered,
};
use cohost_control::stack::{DockerState, StackResult, StackStatus};
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::bus::{BoxFut, BusPort};
use cohost_dashboard::deliver::{Acquire, Redeliver, Redeliverer, RedelivererDeps, Sets};
use cohost_dashboard::feed::{BusReach, FeedConfig};
use cohost_dashboard::listeners::Timeouts;
use cohost_dashboard::stack::{Refusal, StackConfig, StackOps, StackService, StackServiceOptions};
use cohost_dashboard::{Handle, Log, Options, StartError, start};
use cohost_store::store::{Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use common::fake_bus::FakeBus;
use common::free_port;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};

const WAITING: &str = "waiting for credentials";
const SECRET: &str = "test-value-1";

fn set(units: &[&str]) -> BTreeSet<String> {
    units.iter().map(|u| u.to_string()).collect()
}

fn sets(waiting: &[&str], ready: &[&str]) -> Sets {
    Sets {
        waiting: set(waiting),
        ready: set(ready),
    }
}

/// Waits, for at most 15 s, until `pred` holds, woken by `wake`.
async fn until(wake: &Notify, pred: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let n = wake.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if pred() {
                return;
            }
            n.await;
        }
    })
    .await
    .expect("what the test waits for never happened");
}

/// Waits, for at most 15 s, until `pred` holds, looking again every millisecond: for what has no signal to wait for (a log line).
async fn poll(pred: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while !pred() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("what the test waits for never happened");
}

/// Lets every task that can run, run: a negative check has no signal to wait for, so it gives the scheduler turns, which on the
/// tests' one-thread runtime run every task the trigger could have spawned.
async fn turns() {
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
}

fn lines(out: &common::Capture, msg: &str) -> Vec<Value> {
    out.entries()
        .into_iter()
        .filter(|e| e["msg"] == msg)
        .collect()
}

// ------------------------------------------------------------------------------------------------------------ the re-deliverer

struct Shared {
    calls: Mutex<Vec<Sets>>,
    acquired: Mutex<Vec<String>>,
    released: AtomicUsize,
    clock: AtomicU64,
    hold: AtomicBool,
    gates: Mutex<Vec<oneshot::Sender<()>>>,
    /// The units each delivery reports delivered to: all of those waiting unless `none`.
    none: AtomicBool,
    failures: Mutex<Vec<String>>,
    throws: Mutex<Option<String>>,
    held: AtomicBool,
    wake: Notify,
}

struct Held(Arc<Shared>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.released.fetch_add(1, Ordering::SeqCst);
        self.0.wake.notify_waiters();
    }
}

struct Rig {
    r: Redeliverer,
    s: Arc<Shared>,
    out: Arc<common::Capture>,
    _dir: tempfile::TempDir,
}

fn rig() -> Rig {
    let s = Arc::new(Shared {
        calls: Default::default(),
        acquired: Default::default(),
        released: AtomicUsize::new(0),
        clock: AtomicU64::new(0),
        hold: AtomicBool::new(false),
        gates: Default::default(),
        none: AtomicBool::new(false),
        failures: Default::default(),
        throws: Default::default(),
        held: AtomicBool::new(false),
        wake: Notify::new(),
    });
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(dir.path());
    let me = s.clone();
    let redeliver: Redeliver = Arc::new(move |given: Sets| {
        let me = me.clone();
        Box::pin(async move {
            me.calls.lock().unwrap().push(given.clone());
            me.wake.notify_waiters();
            if me.hold.load(Ordering::SeqCst) {
                let (tx, rx) = oneshot::channel();
                me.gates.lock().unwrap().push(tx);
                let _ = rx.await;
            }
            if let Some(e) = me.throws.lock().unwrap().clone() {
                return Err(e);
            }
            Ok(Redelivered {
                delivered: if me.none.load(Ordering::SeqCst) {
                    vec![]
                } else {
                    given.waiting.iter().cloned().collect()
                },
                failures: me.failures.lock().unwrap().clone(),
            })
        })
    });
    let me = s.clone();
    let acquire: Acquire = Arc::new(move |kind: &str| {
        if me.held.load(Ordering::SeqCst) {
            return Err(Refusal::Busy);
        }
        me.acquired.lock().unwrap().push(kind.to_string());
        Ok(Box::new(Held(me.clone())))
    });
    let me = s.clone();
    let r = Redeliverer::new(RedelivererDeps {
        redeliver,
        acquire,
        log: dispatch,
        now: Some(Arc::new(move || {
            me.clock.fetch_add(1, Ordering::SeqCst) + 1
        })),
    });
    Rig {
        r,
        s,
        out,
        _dir: dir,
    }
}

impl Rig {
    fn calls(&self) -> Vec<Sets> {
        self.s.calls.lock().unwrap().clone()
    }
    fn released(&self) -> usize {
        self.s.released.load(Ordering::SeqCst)
    }
    fn advance(&self, ms: u64) {
        self.s.clock.fetch_add(ms, Ordering::SeqCst);
    }
    /// Returns once `n` runs have ended and released their claim, which they do after their log lines.
    async fn ended(&self, n: usize) {
        until(&self.s.wake, || self.released() >= n).await;
    }
    async fn called(&self, n: usize) {
        until(&self.s.wake, || self.calls().len() >= n).await;
    }
    fn open_all(&self) {
        self.s.hold.store(false, Ordering::SeqCst);
        for g in self.s.gates.lock().unwrap().drain(..) {
            let _ = g.send(());
        }
    }
    fn delivered_lines(&self, unit: &str) -> usize {
        lines(&self.out, &format!("delivered credentials to {unit}")).len()
    }
    fn waiting(&self, service: &str) {
        self.r
            .observe_beat(service, "starting", Some(WAITING), None);
    }
    fn ready(&self, service: &str) {
        self.r.observe_beat(service, "ready", None, None);
    }
}

// @spec DSRV-STK-027, DSRV-STK-028, DSRV-STK-036, DSRV-STK-037, DSRV-STK-031, DSRV-STK-032
#[tokio::test]
async fn the_first_run_waits_for_start_and_one_delivery_sees_every_units_newest_heartbeat() {
    let t = rig();
    t.waiting("cortex");
    t.ready("voice");
    t.r.observe_beat("memory", "degraded", None, None);
    turns().await;
    assert_eq!(t.calls(), vec![], "nothing runs before start");
    t.r.start().await;
    assert_eq!(t.calls(), vec![sets(&["cortex"], &["memory", "voice"])]);
    assert_eq!(
        *t.s.acquired.lock().unwrap(),
        ["deliver"],
        "the run holds the slot as deliver"
    );
    assert_eq!(t.released(), 1);
    let line = lines(&t.out, "delivered credentials to cortex");
    assert_eq!(line.len(), 1);
    assert_eq!(line[0]["level"], 30, "an info line");
}

// @spec DSRV-STK-028, DSRV-STK-029
#[tokio::test]
async fn a_unit_counts_as_waiting_only_for_a_waiting_heartbeat_received_after_its_last_delivery() {
    let t = rig();
    t.r.start().await;
    t.waiting("cortex");
    t.ended(2).await;
    assert_eq!(t.calls().last(), Some(&sets(&["cortex"], &[])));
    let n = t.calls().len();
    // The heartbeat from before the delivery is not a new wait: a stack change runs with nobody waiting.
    t.r.run().await;
    assert_eq!(t.calls().last(), Some(&sets(&[], &[])));
    assert_eq!(t.calls().len(), n + 1);
    // A new waiting heartbeat a heartbeat interval later (the container restarted) asks for a delivery again.
    t.advance(6000);
    t.waiting("cortex");
    t.ended(n + 2).await;
    assert_eq!(t.calls().last(), Some(&sets(&["cortex"], &[])));
    assert_eq!(t.delivered_lines("cortex"), 2);
}

// @spec DSRV-STK-028, DSRV-STK-029
#[tokio::test]
async fn a_waiting_heartbeat_within_one_interval_of_a_delivery_asks_for_none_and_one_past_it_does()
{
    let t = rig();
    t.r.start().await;
    let beat = |ms: f64| HeartbeatData {
        service: "cortex".into(),
        state: "starting".into(),
        detail: Some(WAITING.into()),
        interval_ms: ms,
        ..Default::default()
    };
    t.r.observe(&beat(2000.0));
    t.ended(2).await;
    let n = t.calls().len();
    assert_eq!(t.delivered_lines("cortex"), 1);
    // The unit sent this one before it took the message: within the interval it is not a new wait.
    t.advance(1500);
    t.r.observe(&beat(2000.0));
    t.r.run().await;
    assert_eq!(t.calls().last(), Some(&sets(&[], &[])));
    assert_eq!(t.calls().len(), n + 1);
    // Still waiting past the interval: it did not get the message, so it is delivered to again.
    t.advance(1000);
    t.r.observe(&beat(2000.0));
    t.ended(n + 2).await;
    assert_eq!(t.calls().last(), Some(&sets(&["cortex"], &[])));
    assert_eq!(t.delivered_lines("cortex"), 2);
}

// @spec DSRV-STK-028
#[tokio::test]
async fn a_heartbeat_that_names_no_interval_is_taken_as_5000_ms() {
    let t = rig();
    t.r.start().await;
    t.waiting("cortex");
    t.ended(2).await;
    let n = t.calls().len();
    t.advance(4000);
    t.waiting("cortex");
    assert_eq!(
        t.r.sets(),
        sets(&[], &[]),
        "4 s after the delivery is within 5 s"
    );
    t.advance(1001);
    t.waiting("cortex");
    t.ended(n + 1).await;
    assert_eq!(t.calls().last(), Some(&sets(&["cortex"], &[])));
}

// @spec DSRV-STK-028, DSRV-STK-036
#[tokio::test]
async fn the_sets_hold_waiting_and_ready_by_the_newest_heartbeats_and_a_stopping_unit_is_neither() {
    let t = rig();
    t.waiting("a");
    t.ready("a");
    t.ready("b");
    t.r.observe_beat("c", "degraded", None, None);
    t.r.observe_beat("d", "starting", None, None);
    t.r.observe_beat("e", "starting", Some("connecting to redis"), None);
    t.r.observe_beat("f", "stopping", None, None);
    assert_eq!(t.r.sets(), sets(&[], &["a", "b", "c"]));
    t.waiting("b");
    assert_eq!(t.r.sets(), sets(&["b"], &["a", "c"]));
}

// @spec DSRV-STK-029
#[tokio::test]
async fn a_heartbeat_that_is_not_a_waiting_one_asks_for_no_run() {
    let t = rig();
    t.r.start().await;
    let n = t.calls().len();
    t.ready("voice");
    t.r.observe_beat("cortex", "starting", Some("connecting to redis"), None);
    t.r.observe_beat("memory", "degraded", None, None);
    turns().await;
    assert_eq!(t.calls().len(), n);
}

// @spec DSRV-STK-028, DSRV-STK-031
#[tokio::test]
async fn a_unit_the_delivery_did_not_reach_keeps_waiting_for_the_next_run() {
    let t = rig();
    t.s.none.store(true, Ordering::SeqCst);
    t.waiting("cortex");
    t.r.start().await;
    t.r.run().await;
    let waiting: Vec<_> = t.calls().into_iter().map(|c| c.waiting).collect();
    assert_eq!(waiting, [set(&["cortex"]), set(&["cortex"])]);
    assert_eq!(t.delivered_lines("cortex"), 0);
}

// @spec DSRV-STK-030
#[tokio::test]
async fn a_run_asked_for_while_one_runs_waits_for_it_and_runs_once_more_however_often_it_was_asked()
{
    let t = rig();
    t.s.hold.store(true, Ordering::SeqCst);
    let first = tokio::spawn({
        let r = t.r.clone();
        async move { r.start().await }
    });
    t.called(1).await;
    let a = tokio::spawn({
        let r = t.r.clone();
        async move { r.run().await }
    });
    let b = tokio::spawn({
        let r = t.r.clone();
        async move { r.run().await }
    });
    t.waiting("voice");
    turns().await;
    assert_eq!(t.calls().len(), 1, "nothing runs beside the running one");
    assert!(
        !first.is_finished() && !a.is_finished() && !b.is_finished(),
        "each asker waits"
    );
    t.open_all();
    // The second run is parked too: it opens as it comes.
    t.called(2).await;
    t.open_all();
    first.await.unwrap();
    a.await.unwrap();
    b.await.unwrap();
    assert_eq!(t.calls().len(), 2, "one more run after the one in progress");
    assert_eq!(t.calls()[1], sets(&["voice"], &[]));
    assert_eq!(t.released(), 2);
}

// @spec DSRV-STK-031
#[tokio::test]
async fn a_run_that_finds_the_slot_held_is_skipped_with_nothing_delivered_and_nothing_released() {
    let t = rig();
    t.s.held.store(true, Ordering::SeqCst);
    t.waiting("cortex");
    t.r.start().await;
    assert_eq!(t.calls(), vec![]);
    assert_eq!(t.released(), 0);
    t.s.held.store(false, Ordering::SeqCst);
    t.r.run().await;
    assert_eq!(
        t.calls(),
        vec![sets(&["cortex"], &[])],
        "the unit still waits once the slot is free"
    );
}

// @spec DSRV-STK-032, DSRV-STK-031
#[tokio::test]
async fn failures_are_logged_as_warnings_and_a_failed_delivery_is_logged_with_the_slot_freed_either_way()
 {
    let t = rig();
    *t.s.failures.lock().unwrap() =
        vec!["the credentials of cortex could not be delivered (docker exec exited 126)".into()];
    t.r.start().await;
    let w = lines(
        &t.out,
        "the credentials of cortex could not be delivered (docker exec exited 126)",
    );
    assert_eq!(w.len(), 1);
    assert_eq!(w[0]["level"], 40, "a warn line");
    *t.s.throws.lock().unwrap() = Some("docker went away".into());
    t.r.run().await;
    let w = lines(&t.out, "the credentials could not be delivered");
    assert_eq!(w.len(), 1);
    assert_eq!(w[0]["level"], 40);
    assert!(w[0].to_string().contains("docker went away"), "{}", w[0]);
    assert_eq!(t.released(), 2);
    // A later run still works.
    *t.s.throws.lock().unwrap() = None;
    t.r.run().await;
    assert_eq!(t.calls().len(), 3);
}

// @spec DSRV-STK-032, DSRV-STK-033
#[tokio::test]
async fn a_delivery_that_panics_is_logged_without_its_payload_and_does_not_stop_the_next_run() {
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged_at(dir.path(), Some("trace"));
    let n = Arc::new(AtomicUsize::new(0));
    let count = n.clone();
    let r = Redeliverer::new(RedelivererDeps {
        redeliver: Arc::new(move |_| {
            let first = count.fetch_add(1, Ordering::SeqCst) == 0;
            Box::pin(async move {
                if first {
                    panic!("the panic's payload holds {SECRET}");
                }
                Ok(Redelivered::default())
            })
        }),
        acquire: Arc::new(|_| Ok(Box::new(()))),
        log: dispatch,
        now: Some(Arc::new(|| 1)),
    });
    r.start().await;
    let warned = lines(&out, "the credentials could not be delivered");
    assert_eq!(warned.len(), 1);
    assert_eq!(warned[0]["err"], "the delivery panicked");
    assert!(
        !out.text().contains(SECRET),
        "the log holds the payload: {}",
        out.text()
    );
    r.run().await;
    assert_eq!(n.load(Ordering::SeqCst), 2);
}

// @spec DSRV-STK-033
#[tokio::test]
async fn a_line_logged_inside_a_delivery_goes_to_the_re_deliverers_log() {
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(dir.path());
    let r = Redeliverer::new(RedelivererDeps {
        redeliver: Arc::new(|_| {
            Box::pin(async {
                tracing::info!("a line from inside the delivery");
                Ok(Redelivered::default())
            })
        }),
        acquire: Arc::new(|_| Ok(Box::new(()))),
        log: dispatch,
        now: Some(Arc::new(|| 1)),
    });
    r.start().await;
    assert_eq!(lines(&out, "a line from inside the delivery").len(), 1);
}

// @spec DSRV-STK-030, DSRV-STK-032
#[tokio::test]
async fn a_panic_in_the_claim_or_the_run_does_not_stop_the_re_delivery_for_the_life_of_the_process()
{
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, _out) = common::logged(dir.path());
    let n = Arc::new(AtomicUsize::new(0));
    let (count, acquires) = (n.clone(), Arc::new(AtomicUsize::new(0)));
    let tried = acquires.clone();
    let r = Redeliverer::new(RedelivererDeps {
        redeliver: Arc::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(Redelivered::default()) })
        }),
        acquire: Arc::new(move |_| {
            if tried.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("the claim panicked");
            }
            Ok(Box::new(()))
        }),
        log: dispatch,
        now: Some(Arc::new(|| 1)),
    });
    // The run that panics answers whoever waits for it.
    r.start().await;
    assert_eq!(n.load(Ordering::SeqCst), 0);
    r.run().await;
    assert_eq!(
        n.load(Ordering::SeqCst),
        1,
        "the next trigger runs a delivery"
    );
    assert_eq!(acquires.load(Ordering::SeqCst), 2);
}

// @spec DSRV-STK-030
#[tokio::test]
async fn idle_waits_for_the_run_in_progress_and_asks_for_no_other() {
    let t = rig();
    t.s.hold.store(true, Ordering::SeqCst);
    let started = tokio::spawn({
        let r = t.r.clone();
        async move { r.start().await }
    });
    t.r.started().await;
    t.called(1).await;
    let idle = tokio::spawn({
        let r = t.r.clone();
        async move { r.idle().await }
    });
    turns().await;
    assert!(!idle.is_finished(), "a run is in progress");
    t.open_all();
    idle.await.unwrap();
    started.await.unwrap();
    assert_eq!(t.calls().len(), 1, "waiting for the run asked for none");
    // With no run in progress it answers at once.
    t.r.idle().await;
    assert_eq!(t.calls().len(), 1);
}

// ------------------------------------------------------------------------------------------ the slot, the lock and the provisioner

#[derive(Default)]
struct FakeOps {
    calls: Mutex<Vec<Sets>>,
    delivered: Mutex<Vec<String>>,
    failures: Mutex<Vec<String>>,
    status: Mutex<Option<StackStatus>>,
    hold: AtomicBool,
    entered: Notify,
    release: Notify,
    finished: AtomicUsize,
    wake: Notify,
}

impl FakeOps {
    fn calls(&self) -> Vec<Sets> {
        self.calls.lock().unwrap().clone()
    }
    async fn called(&self, n: usize) {
        until(&self.wake, || self.calls().len() >= n).await;
    }
    async fn finished(&self, n: usize) {
        until(&self.wake, || self.finished.load(Ordering::SeqCst) >= n).await;
    }
}

impl StackOps for FakeOps {
    fn status(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(async {
            self.status
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| status_of(&[]))
        })
    }
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus> {
        self.status()
    }
    fn launch(&self) -> BoxFut<'_, StackResult> {
        Box::pin(async { StackResult::default() })
    }
    fn rebuild(&self) -> BoxFut<'_, StackResult> {
        Box::pin(async { StackResult::default() })
    }
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(async { StackResult::default() })
    }
    fn restart_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(async { StackResult::default() })
    }
    fn consolidate(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async { RuntimeResult::ok() })
    }
    fn reembed(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async { RuntimeResult::ok() })
    }
    fn reflect(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async { RuntimeResult::ok() })
    }
    fn lifecycle(
        &self,
        _action: LifecycleAction,
        _id: &str,
        _opts: ActionOptions,
    ) -> BoxFut<'_, ControlResult> {
        Box::pin(async {
            ControlResult {
                ok: true,
                detail: None,
                refused: None,
            }
        })
    }
    fn redeliver(
        &self,
        waiting: BTreeSet<String>,
        ready: BTreeSet<String>,
    ) -> BoxFut<'_, Redelivered> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(Sets {
                waiting: waiting.clone(),
                ready,
            });
            self.wake.notify_waiters();
            if self.hold.load(Ordering::SeqCst) {
                self.entered.notify_one();
                self.release.notified().await;
            }
            self.finished.fetch_add(1, Ordering::SeqCst);
            self.wake.notify_waiters();
            Redelivered {
                delivered: self
                    .delivered
                    .lock()
                    .unwrap()
                    .clone()
                    .into_iter()
                    .chain(waiting)
                    .collect(),
                failures: self.failures.lock().unwrap().clone(),
            }
        })
    }
}

fn service(lock: Option<Arc<LifecycleLock>>) -> Arc<StackService> {
    StackService::new(StackServiceOptions {
        bus: Arc::new(|| BusReach::Connected),
        lock,
        pid: Some(4242),
        derive: None,
        probe: Duration::from_secs(3600),
        now: Some(Arc::new(|| 5)),
    })
}

fn lock_in(dir: &Path, by: &str) -> Arc<LifecycleLock> {
    Arc::new(LifecycleLock::new(LockOptions {
        by: by.into(),
        dir: dir.to_path_buf(),
        pid: Some(4242),
        alive: Some(Box::new(|_| true)),
        now: Some(Box::new(|| 1_700_000_000_000)),
    }))
}

fn over(
    svc: &Arc<StackService>,
    ops: &Arc<FakeOps>,
) -> (Redeliverer, Arc<common::Capture>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(dir.path());
    let r = Redeliverer::over_stack(svc, ops.clone(), dispatch);
    (r, out, dir)
}

// @spec DSRV-STK-031, DASH-HOST-STACK-009
#[tokio::test]
async fn a_run_holds_the_stack_slot_as_deliver_while_it_delivers_and_frees_it_after() {
    let svc = service(None);
    let ops = Arc::new(FakeOps::default());
    ops.hold.store(true, Ordering::SeqCst);
    let (r, _out, _dir) = over(&svc, &ops);
    let started = tokio::spawn({
        let r = r.clone();
        async move { r.start().await }
    });
    ops.called(1).await;
    assert_eq!(svc.busy_kind().as_deref(), Some("deliver"));
    ops.release.notify_one();
    started.await.unwrap();
    until(&ops.wake, || svc.busy_kind().is_none()).await;
}

// @spec DSRV-STK-031, DASH-HOST-STACK-009
#[tokio::test]
async fn a_run_is_skipped_while_a_lifecycle_action_or_another_process_holds_the_slot_or_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(Some(lock_in(dir.path(), "dashboard")));
    let ops = Arc::new(FakeOps::default());
    let (r, out, _d) = over(&svc, &ops);
    // A lifecycle request of this process holds the slot.
    let guard = svc
        .try_acquire("service-restart")
        .expect("the slot is free");
    r.start().await;
    assert_eq!(ops.calls(), vec![]);
    drop(guard);
    // Another process holds the lock.
    let other = lock_in(dir.path(), "another");
    let held = other
        .try_acquire_detailed("launch")
        .expect("the lock is free");
    r.run().await;
    assert_eq!(ops.calls(), vec![]);
    assert_eq!(svc.busy_kind(), None, "a refused claim takes no slot");
    assert!(
        out.entries()
            .iter()
            .all(|e| e["level"].as_u64().unwrap_or(0) < 40),
        "a busy slot or lock is skipped without a warning"
    );
    drop(held);
    r.run().await;
    assert_eq!(
        ops.calls().len(),
        1,
        "the free lock lets the next run deliver"
    );
}

// @spec DSRV-STK-031, DSRV-STK-012
#[tokio::test]
async fn a_lock_that_cannot_be_taken_at_all_skips_the_run_takes_no_slot_warns_once_per_run_and_the_next_run_tries_again()
 {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("blocked");
    std::fs::write(&blocked, "not a directory").unwrap();
    let svc = service(Some(lock_in(&blocked, "dashboard")));
    let ops = Arc::new(FakeOps::default());
    let (r, out, _d) = over(&svc, &ops);
    r.start().await;
    assert_eq!(ops.calls(), vec![]);
    assert_eq!(svc.busy_kind(), None);
    let warned = lines(&out, "the credentials could not be delivered");
    assert_eq!(warned.len(), 1, "one warning for the one run: {warned:?}");
    assert_eq!(warned[0]["level"], 40);
    assert_eq!(
        warned[0]["err"],
        format!(
            "Error: EEXIST: file already exists, mkdir '{}'",
            blocked.display()
        ),
        "the text a lifecycle request's refusal carries (DSRV-STK-017)"
    );
    r.run().await;
    assert_eq!(
        lines(&out, "the credentials could not be delivered").len(),
        2
    );
    std::fs::remove_file(&blocked).unwrap();
    r.run().await;
    assert_eq!(ops.calls().len(), 1);
    assert_eq!(
        lines(&out, "the credentials could not be delivered").len(),
        2,
        "a run that can take the lock warns of nothing"
    );
}

// --- the provisioner over a fake docker and a fake credential source

#[derive(Clone)]
struct FakeSource;

impl CredentialSource for FakeSource {
    async fn project(&self) -> Result<StackRead, String> {
        Err("not used".into())
    }
    async fn message(&self, unit: &str) -> Result<Option<String>, String> {
        Ok(Some(format!(
            "{{\"unit\":\"{unit}\",\"credentials\":{{\"llm.openai.api_key\":\"{SECRET}\"}}}}"
        )))
    }
    async fn pocket_token(&self) -> Result<String, String> {
        Ok(SECRET.into())
    }
}

/// How the fake docker's `exec` ends, as the control crate's real executor ends a failed command: the status or the signal, or the timeout.
#[derive(Clone, Copy)]
struct Ends {
    code: Option<i32>,
    why: &'static str,
    killed: bool,
}

impl Ends {
    /// The error the process executor builds for `docker <args>` (`Command failed: <command line> (<why>)`, the program's output and status).
    fn error(self, args: &[String]) -> ExecError {
        ExecError {
            stderr: "sh: 1: cannot create /run/cohost: Permission denied\n".into(),
            code: self.code,
            killed: self.killed,
            ..ExecError::new(format!(
                "Command failed: docker {} ({})",
                args.join(" "),
                self.why
            ))
        }
    }
}

#[derive(Clone, Default)]
struct FakeDocker {
    inputs: Arc<Mutex<Vec<String>>>,
    fail_with: Arc<Mutex<Option<Ends>>>,
}

impl DockerRun for FakeDocker {
    fn run(
        &self,
        args: &[String],
        opts: DockerRunOpts,
    ) -> impl Future<Output = Result<ExecOutput, ExecError>> + Send {
        let this = self.clone();
        let args = args.to_vec();
        async move {
            let out = |s: &str| {
                Ok(ExecOutput {
                    stdout: s.into(),
                    stderr: String::new(),
                })
            };
            match args[0].as_str() {
                "compose" => out("c00000000000\n"),
                "inspect" => {
                    out("c00000000000 /cohost-cortex-1 cortex 2026-01-01T00:00:00Z true\n")
                }
                "exec" => {
                    this.inputs
                        .lock()
                        .unwrap()
                        .push(opts.input.clone().unwrap_or_default());
                    match *this.fail_with.lock().unwrap() {
                        Some(e) => Err(e.error(&args)),
                        None => out(""),
                    }
                }
                _ => out(""),
            }
        }
    }
}

// @spec DSRV-STK-033
#[tokio::test]
async fn no_log_line_holds_a_credential_value_though_the_delivery_wrote_one_and_failed() {
    for failure in [
        Ends {
            code: Some(126),
            why: "exit 126",
            killed: false,
        },
        Ends {
            code: None,
            why: "timed out",
            killed: true,
        },
    ] {
        let root = tempfile::tempdir().unwrap();
        let docker = FakeDocker::default();
        *docker.fail_with.lock().unwrap() = Some(failure);
        let prov = ComposeProvisioner::new(ProvisionerOptions {
            data_dir: root.path().join("data"),
            docker: docker.clone(),
            env: BTreeMap::new(),
            source: FakeSource,
            manifest: None,
        });
        let dir = tempfile::tempdir().unwrap();
        let (dispatch, out) = common::logged_at(dir.path(), Some("trace"));
        let returned: Arc<Mutex<Vec<Redelivered>>> = Arc::default();
        let kept = returned.clone();
        let r = Redeliverer::new(RedelivererDeps {
            redeliver: Arc::new(move |g: Sets| {
                let (prov, kept) = (prov.clone(), kept.clone());
                Box::pin(async move {
                    let r = prov.redeliver(&g.waiting, &g.ready).await;
                    kept.lock().unwrap().push(Redelivered {
                        delivered: r.delivered.clone(),
                        failures: r.failures.clone(),
                    });
                    Ok(r)
                })
            }),
            acquire: Arc::new(|_| Ok(Box::new(()))),
            log: dispatch,
            now: None,
        });
        r.observe_beat("cortex", "starting", Some(WAITING), None);
        r.start().await;
        let written = docker.inputs.lock().unwrap().clone();
        assert!(
            written.len() == 1 && written[0].contains(SECRET),
            "the delivery did write the value to the container's input: {written:?}"
        );
        let text = out.text();
        assert!(
            text.contains("the credentials of cortex could not be delivered"),
            "{text}"
        );
        assert!(text.contains("Command failed: ") || text.contains("docker exec exited"));
        assert!(!text.contains(SECRET), "a log line holds the value: {text}");
        let returned = returned.lock().unwrap();
        assert_eq!(returned.len(), 1);
        assert_eq!(returned[0].failures.len(), 1);
        let shown = format!("{returned:?}");
        assert!(
            !shown.contains(SECRET),
            "a returned value holds it: {shown}"
        );
        assert!(
            !format!("{:?}", failure.error(&["exec".to_string()])).contains(SECRET),
            "the error holds it"
        );
        assert!(
            !everything_under(dir.path()).contains(SECRET),
            "the log file holds it"
        );
        assert!(
            std::fs::read_dir(root.path()).unwrap().count() > 0,
            "the control plane recorded under the temporary root only"
        );
    }
}

/// The text of every file under `dir`.
fn everything_under(dir: &Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.push_str(&everything_under(&path));
        } else {
            all.push_str(&String::from_utf8_lossy(&std::fs::read(&path).unwrap()));
        }
    }
    all
}

// ------------------------------------------------------------------------------------------------------------------ the server

const TOKEN: &str = "test-control-token-0123456789abcdef-0123";

struct World {
    _base: tempfile::TempDir,
    data: PathBuf,
    key: PathBuf,
}

fn world(dashboard: Value, secrets: &[(&str, &str)]) -> World {
    let base = tempfile::tempdir().unwrap();
    let data = base.path().join("data");
    let keys = base.path().join("key");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::set_permissions(&keys, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let key = keys.join("master.key");
    let mut o = StoreOptions::new(&data);
    o.key_file = Some(key.clone());
    o.warn = Some(Box::new(|_| {}));
    o.seed = false;
    let mut s = Store::open(&o).unwrap();
    let sections = json!({
        "cohost": {"name": "Coco", "streamer": "Sam"},
        "llm": {"model": "m", "embed_model": "e"},
        "vision": {"obs": {}},
        "avatar": {"vtube_studio": {}, "vmc": {}},
        "dashboard": dashboard,
        "logging": {"terminal": "json", "file": {"enabled": false}},
    });
    let change = StoreChange {
        sections: sections.as_object().cloned(),
        secrets: (!secrets.is_empty()).then(|| {
            secrets
                .iter()
                .map(|(k, v)| (k.to_string(), Some(v.to_string())))
                .collect()
        }),
        ..StoreChange::default()
    };
    assert!(matches!(
        s.write(&change, &WriteOptions::default()).unwrap(),
        WriteResult::Committed { .. }
    ));
    s.set_token(cohost_store::token::NewToken::Given(TOKEN))
        .unwrap();
    World {
        _base: base,
        data,
        key,
    }
}

fn bin_with(names: &[&str]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for n in names {
        let f = d.path().join(n);
        std::fs::write(&f, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    d
}

struct Up {
    handle: Handle,
    bus: Arc<FakeBus>,
    out: Arc<common::Capture>,
    _world: World,
    _log: tempfile::TempDir,
    _path: tempfile::TempDir,
}

/// A server on two free ports and an in-memory bus, over the given stack config (`None`: no stack); `seed` is called with the bus
/// before the server starts, so its heartbeats are the feed's seed.
async fn server(stack: impl Fn(&Path) -> Option<StackConfig>, seed: impl Fn(&FakeBus)) -> Up {
    server_with(stack, seed, &[]).await
}

/// `server`, with the settings store holding the given secrets (`path`, value).
async fn server_with(
    stack: impl Fn(&Path) -> Option<StackConfig>,
    seed: impl Fn(&FakeBus),
    secrets: &[(&str, &str)],
) -> Up {
    for _ in 0..10 {
        let (port, lan_port) = (free_port(), free_port());
        if port == lan_port {
            continue;
        }
        let w = world(
            json!({"port": port, "lan_port": lan_port, "allowed_hosts": ["streampc"]}),
            secrets,
        );
        let bin = bin_with(&["docker"]);
        let bus = FakeBus::new();
        seed(&bus);
        let log = tempfile::tempdir().unwrap();
        let (dispatch, out) = common::logged_at(log.path(), Some("trace"));
        common::checkout_files(&w.data);
        let options = Options {
            flags: DashboardFlags::default(),
            data_dir: Some(w.data.clone()),
            key_file: Some(w.key.clone()),
            root: Some(w.data.clone()),
            lan_host: Some("127.0.0.1".into()),
            timeouts: Timeouts::default(),
            log: Log::Dispatch(dispatch),
            ui_dir: Some(w.data.join("no-ui")),
            docs_dir: Some(w.data.join("no-docs")),
            out: Arc::new(common::Capture::default()),
            feed: FeedConfig {
                bus: Some(bus.clone() as Arc<dyn BusPort>),
                ..FeedConfig::default()
            },
            clock: None,
            stack: stack(bin.path()),
            withhold_unlock_line: false,
            app_handler: None,
            helpers: None,
        };
        match start(options).await {
            Ok(handle) => {
                return Up {
                    handle,
                    bus,
                    out,
                    _world: w,
                    _log: log,
                    _path: bin,
                };
            }
            Err(StartError::Listen(_)) => continue,
            Err(e) => panic!("{e}"),
        }
    }
    panic!("no free pair of ports in ten tries");
}

fn heartbeat(bus: &FakeBus, service: &str, state: &str, detail: Option<&str>, ts: u64) {
    let mut data = json!({
        "service": service, "instance": "i-1", "pid": 7, "version": "1.0.0",
        "startedAt": 1, "state": state, "deps": {}, "mode": "live", "intervalMs": 5000
    });
    if let Some(d) = detail {
        data["detail"] = d.into();
    }
    bus.heartbeat_text(service, &data.to_string(), ts);
}

/// The sets as the server's re-delivery gave them, without the dashboard's own heartbeat, which the feed may or may not have seeded.
fn norm(mut s: Sets) -> Sets {
    s.ready.remove("dashboard");
    s
}

/// Returns once the server's first status probe has been taken and every run it caused has ended, so that what the test does next is
/// the only thing that asks for a run.
async fn settled(up: &Up, ops: &FakeOps) {
    let svc = up.handle.stack().unwrap().clone();
    let wake = Arc::new(Notify::new());
    let w = wake.clone();
    let id = svc.on_change(Arc::new(move |_| w.notify_one()));
    until(&wake, || svc.snapshot_now()["docker"]["ok"] == true).await;
    svc.off_change(id);
    ops.called(1).await;
    turns().await;
    let n = ops.calls().len();
    ops.finished(n).await;
    turns().await;
    assert_eq!(ops.calls().len(), n, "no run is left to come");
}

fn over_ops(ops: &Arc<FakeOps>) -> impl Fn(&Path) -> Option<StackConfig> + use<> {
    let ops = ops.clone();
    move |_| Some(StackConfig::with_ops(ops.clone()))
}

fn status_of(services: &[&str]) -> StackStatus {
    StackStatus {
        docker: DockerState {
            ok: true,
            detail: None,
        },
        services: services
            .iter()
            .map(|s| cohost_control::stack::ContainerStatus {
                service: s.to_string(),
                status: "running".into(),
                ..Default::default()
            })
            .collect(),
    }
}

// @spec DSRV-STK-026
#[tokio::test]
async fn a_server_without_a_stack_has_no_re_delivery_and_one_with_a_stack_has_one() {
    let none = server(|_| None, |_| {}).await;
    assert!(none.handle.redeliverer().is_none());
    none.handle.stop().await;
    let ops = Arc::new(FakeOps::default());
    let some = server(over_ops(&ops), |_| {}).await;
    assert!(some.handle.redeliverer().is_some());
    some.handle.stop().await;
}

// @spec DSRV-STK-027, DSRV-STK-028, DSRV-STK-037, DSRV-STK-032, STORE-DLV-005, DASH-SRV-HTTP-012
#[tokio::test]
async fn after_the_heartbeat_seed_the_server_re_delivers_to_the_units_waiting_for_credentials_logging_each()
 {
    let ops = Arc::new(FakeOps::default());
    let up = server(over_ops(&ops), |bus| {
        heartbeat(bus, "cortex", "starting", Some(WAITING), 1_700_000_000_000);
        heartbeat(bus, "voice", "ready", None, 1_700_000_000_001);
    })
    .await;
    ops.called(1).await;
    assert_eq!(
        norm(ops.calls()[0].clone()),
        sets(&["cortex"], &["voice"]),
        "one delivery sees the whole seed"
    );
    ops.finished(1).await;
    until(&ops.wake, || {
        !lines(&up.out, "delivered credentials to cortex").is_empty()
    })
    .await;
    up.handle.stop().await;
}

// @spec DSRV-STK-027
#[tokio::test]
async fn a_server_stopped_before_the_heartbeat_seed_made_one_makes_no_run() {
    let ops = Arc::new(FakeOps::default());
    let up = server(over_ops(&ops), |bus| bus.set_recent_fails(true)).await;
    let svc = up.handle.stack().unwrap().clone();
    up.handle.stop().await;
    svc.observe(status_of(&["cortex"])).await;
    turns().await;
    assert_eq!(ops.calls(), vec![]);
}

// @spec DSRV-STK-029
#[tokio::test]
async fn a_live_waiting_heartbeat_and_a_change_of_the_stack_snapshot_each_ask_for_a_run() {
    let ops = Arc::new(FakeOps::default());
    let up = server(over_ops(&ops), |bus| {
        heartbeat(bus, "voice", "ready", None, 1_700_000_000_000);
    })
    .await;
    settled(&up, &ops).await;
    assert_eq!(norm(ops.calls()[0].clone()), sets(&[], &["voice"]));
    // A unit that starts waiting after the seed.
    let n = ops.calls().len();
    heartbeat(
        &up.bus,
        "cortex",
        "starting",
        Some(WAITING),
        1_700_000_000_002,
    );
    until(&ops.wake, || {
        ops.calls()[n..]
            .iter()
            .any(|c| c.waiting == set(&["cortex"]))
    })
    .await;
    ops.finished(ops.calls().len()).await;
    turns().await;
    let n = ops.calls().len();
    // A change of the snapshot: the run has nobody waiting, for cortex was delivered to.
    up.handle
        .stack()
        .unwrap()
        .observe(status_of(&["cortex", "voice"]))
        .await;
    ops.called(n + 1).await;
    assert_eq!(norm(ops.calls()[n].clone()), sets(&[], &["voice"]));
    up.handle.stop().await;
}

// @spec DSRV-STK-034, DSRV-STK-015
#[tokio::test]
async fn stopping_the_server_neither_waits_for_a_run_in_progress_nor_cancels_it_and_asks_for_no_more()
 {
    let ops = Arc::new(FakeOps::default());
    let up = server(over_ops(&ops), |bus| {
        heartbeat(bus, "voice", "ready", None, 1_700_000_000_000);
    })
    .await;
    settled(&up, &ops).await;
    let svc = up.handle.stack().unwrap().clone();
    // A change of the snapshot asks for a run, which parks in the delivery.
    ops.hold.store(true, Ordering::SeqCst);
    let n = ops.calls().len();
    svc.observe(status_of(&["cortex"])).await;
    ops.called(n + 1).await;
    up.handle.stop().await; // returns while the delivery is parked
    ops.hold.store(false, Ordering::SeqCst);
    ops.release.notify_one();
    ops.finished(n + 1).await; // the run was not cancelled
    svc.observe(status_of(&["cortex", "voice"])).await;
    turns().await;
    assert_eq!(
        ops.calls().len(),
        n + 1,
        "a change after the stop asks for no run"
    );
}

// --- the real controller over a scripted executor

/// One program run: its name, its arguments and its standard input.
type Call = (String, Vec<String>, Option<String>);

#[derive(Clone, Default)]
struct Script {
    calls: Arc<Mutex<Vec<Call>>>,
    /// The containers `compose ps` lists, as `inspect` lines.
    containers: Arc<Mutex<Vec<String>>>,
    /// How the `docker exec` of a delivery ends, when it does not succeed.
    exec_fails: Arc<Mutex<Option<Ends>>>,
}

impl Script {
    fn execs(&self) -> Vec<(Vec<String>, Option<String>)> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, a, _)| a.first().map(String::as_str) == Some("exec"))
            .map(|(_, a, i)| (a.clone(), i.clone()))
            .collect()
    }
}

impl Exec for Script {
    async fn exec(
        &self,
        file: &str,
        args: &[String],
        opts: &ExecOptions,
    ) -> Result<ExecOutput, ExecError> {
        self.calls
            .lock()
            .unwrap()
            .push((file.into(), args.to_vec(), opts.input.clone()));
        let out = |s: String| {
            Ok(ExecOutput {
                stdout: s,
                stderr: String::new(),
            })
        };
        let lines = self.containers.lock().unwrap().clone();
        if args.iter().any(|a| a == "ps") && args.iter().any(|a| a == "-q") {
            return out(lines
                .iter()
                .map(|l| l.split(' ').next().unwrap().to_string())
                .collect::<Vec<_>>()
                .join("\n"));
        }
        if args.first().map(String::as_str) == Some("inspect") {
            return out(lines.join("\n"));
        }
        if args.first().map(String::as_str) == Some("exec")
            && let Some(ends) = *self.exec_fails.lock().unwrap()
        {
            return Err(ends.error(args));
        }
        out(String::new())
    }
}

fn with_script(script: &Script, path: Option<&Path>) -> StackConfig {
    let mut c = StackConfig::with_exec(script.clone());
    if let Some(p) = path {
        c.env = Some([("PATH".to_string(), p.to_str().unwrap().to_string())].into());
    } else {
        c.env = Some(BTreeMap::new());
    }
    c
}

// @spec DSRV-STK-035, DSRV-STK-032
#[tokio::test]
async fn the_real_stack_finds_docker_first_and_answers_the_builders_reason_as_the_only_failure() {
    let script = Script::default();
    let s = script.clone();
    let up = server(move |_| Some(with_script(&s, None)), |_| {}).await;
    // The server's own first run, after the feed's seed, finds no Docker.
    poll(|| !lines(&up.out, DOCKER_NOT_FOUND).is_empty()).await;
    turns().await;
    // The probe that finds no Docker changes the snapshot, which asks for another run: each run logs the one failure and no other.
    let w = lines(&up.out, DOCKER_NOT_FOUND);
    assert!(w.iter().all(|l| l["level"] == 40), "{w:?}");
    let others: Vec<_> = up
        .out
        .entries()
        .into_iter()
        .filter(|e| e["level"].as_u64() >= Some(40) && e["msg"] != DOCKER_NOT_FOUND)
        .collect();
    assert_eq!(
        others,
        Vec::<Value>::new(),
        "the builder's reason is the only failure"
    );
    assert!(
        script
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|(_, a, _)| a.first().map(String::as_str) != Some("exec")),
        "nothing was delivered"
    );
    up.handle.stop().await;
}

/// The server over the scripted executor with one `tts-pocket` container and `SECRET` stored where the provisioner reads it.
async fn pocket_server(script: &Script) -> Up {
    script
        .containers
        .lock()
        .unwrap()
        .push("c00000000000 /cohost-tts-pocket-1 tts-pocket 2026-01-01T00:00:00Z true".into());
    let s = script.clone();
    server_with(
        move |bin| Some(with_script(&s, Some(bin))),
        |_| {},
        &[("voice.pocket.hf_token", SECRET)],
    )
    .await
}

/// Asserts that `SECRET` is in none of the server's log lines, none of its log files and not in its deliveries file.
fn assert_secret_nowhere(up: &Up) {
    let text = up.out.text();
    assert!(!text.contains(SECRET), "a log line holds the value: {text}");
    let files = everything_under(up._log.path());
    assert!(!files.contains(SECRET), "a log file holds the value");
    let deliveries = up._world.data.join("control/deliveries.json");
    if let Ok(recorded) = std::fs::read_to_string(&deliveries) {
        assert!(!recorded.contains(SECRET), "the deliveries file holds it");
    }
}

// @spec DSRV-STK-035, DSRV-STK-033, STORE-DLV-005
#[tokio::test]
async fn the_real_stack_delivers_through_the_provisioner_over_the_scripted_executor() {
    let script = Script::default();
    let up = pocket_server(&script).await;
    poll(|| !lines(&up.out, "delivered credentials to tts-pocket").is_empty()).await;
    let execs = script.execs();
    assert_eq!(execs.len(), 1, "{execs:?}");
    assert_eq!(execs[0].0[..3], ["exec", "-i", "c00000000000"]);
    assert_eq!(execs[0].0.last().map(String::as_str), Some(POCKET_SCRIPT));
    assert_eq!(
        execs[0].1.as_deref(),
        Some(SECRET),
        "the stored value reached the container's input"
    );
    assert_eq!(
        lines(&up.out, "delivered credentials to tts-pocket").len(),
        1
    );
    assert_secret_nowhere(&up);
    let deliveries = up._world.data.join("control/deliveries.json");
    assert!(
        std::fs::read_to_string(deliveries)
            .unwrap()
            .contains("tts-pocket"),
        "the delivery was recorded"
    );
    up.handle.stop().await;
}

// @spec DSRV-STK-035, DSRV-STK-033
#[tokio::test]
async fn the_real_stack_keeps_a_stored_value_out_of_the_log_when_the_delivery_fails() {
    let script = Script::default();
    *script.exec_fails.lock().unwrap() = Some(Ends {
        code: Some(1),
        why: "exit 1",
        killed: false,
    });
    let up = pocket_server(&script).await;
    let failure = "the credentials of tts-pocket could not be delivered (docker exec exited 1)";
    poll(|| !lines(&up.out, failure).is_empty()).await;
    let execs = script.execs();
    assert_eq!(
        execs[0].1.as_deref(),
        Some(SECRET),
        "the value was written to the input that failed"
    );
    assert!(lines(&up.out, failure)[0]["level"] == 40);
    assert_secret_nowhere(&up);
    up.handle.stop().await;
}
