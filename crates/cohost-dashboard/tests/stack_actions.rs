//! The stack actions: `POST /stack/(launch|rebuild|stop|restart|consolidate|reembed|reflect)`, `POST /services/:id/(start|stop|restart)` and the stack
//! service's action side (the slot, the phases, the stale marks, `last`, the lifecycle lock). Ported from `services/dashboard/test/
//! {stack,stack-lock,stack-rebuild,stack-progress,control}.test.ts` (DASH-HOST-STACK-001 to -009, -014, DASH-SRV-CTRL-001, -004,
//! DASH-SRV-SVC-001 to -004, DSRV-STK-014 to -020).
//!
//! No test here runs a program. Every action is driven through a fake `StackOps` (`StackConfig::with_ops`) or the real controller over a
//! scripted `Exec` (`StackConfig::with_exec`): nothing builds `StackConfig::process`, nothing here starts a process, and no test names
//! `docker` to anything but the scripted executor's answer.
mod common;
use cohost_control::build_events::BuildEvent;
use cohost_control::controller::{ActionOptions, ControlResult, LifecycleAction, RuntimeResult};
use cohost_control::exec::{Exec, ExecError, ExecOptions, ExecOutput};
use cohost_control::lock::{Acquire, LifecycleLock, LockOptions};
use cohost_control::manifest::StartMode;
use cohost_control::provision::BoxFuture;
use cohost_control::stack::{
    ContainerStatus, DockerState, StackActionKind, StackResult, StackStatus,
};
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::bus::{BoxFut, BusPort};
use cohost_dashboard::feed::{BusReach, FeedConfig};
use cohost_dashboard::listeners::Timeouts;
use cohost_dashboard::stack::{
    NOT_PROBED, Personality, StackConfig, StackOps, StackRequest, StackService, StackServiceOptions,
};
use cohost_dashboard::{Handle, Log, Options, StartError, start};
use cohost_store::store::{Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use common::fake_bus::FakeBus;
use common::free_port;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};

// ------------------------------------------------------------------------------------------------------------------ fixtures

fn container(service: &str, status: &str) -> ContainerStatus {
    ContainerStatus {
        service: service.into(),
        status: status.into(),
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
        ContainerStatus {
            health: Some("healthy".into()),
            ..container("redis", "running")
        },
        container("cortex", "running"),
    ])
}

fn down() -> StackStatus {
    status(vec![])
}

fn no_docker() -> StackStatus {
    StackStatus {
        docker: DockerState {
            ok: false,
            detail: Some("docker: command not found".into()),
        },
        services: vec![],
    }
}

/// A `StackOps` whose status the test sets and whose long actions park until the test finishes them.
struct ActionOps {
    status: Mutex<StackStatus>,
    calls: Mutex<Vec<String>>,
    action: Mutex<Option<oneshot::Sender<StackResult>>>,
    entered: Notify,
    panics: AtomicBool,
    hold_life: AtomicBool,
    life: Mutex<Option<oneshot::Sender<ControlResult>>>,
    life_entered: Notify,
    life_result: Mutex<ControlResult>,
    /// Whether the lifecycle verbs panic.
    life_panics: AtomicBool,
    /// Woken by each call the fake records, so a test waits for a call instead of for a number of scheduler turns.
    called: Notify,
}

impl ActionOps {
    fn new(initial: StackStatus) -> Arc<ActionOps> {
        Arc::new(ActionOps {
            status: Mutex::new(initial),
            calls: Default::default(),
            action: Default::default(),
            entered: Notify::new(),
            panics: AtomicBool::new(false),
            hold_life: AtomicBool::new(false),
            life: Default::default(),
            life_entered: Notify::new(),
            life_panics: AtomicBool::new(false),
            called: Notify::new(),
            life_result: Mutex::new(ControlResult {
                ok: true,
                detail: None,
                refused: None,
            }),
        })
    }
    fn set(&self, s: StackStatus) {
        *self.status.lock().unwrap() = s;
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn record(&self, line: String) {
        self.calls.lock().unwrap().push(line);
        self.called.notify_one();
    }
    /// Returns once the calls recorded since the last `clear` satisfy `pred`, woken by each call.
    async fn until_calls(&self, pred: impl Fn(&[String]) -> bool) {
        tokio::time::timeout(Duration::from_secs(30), async {
            while !pred(&self.calls()) {
                self.called.notified().await;
            }
        })
        .await
        .expect("the calls the test waits for never came");
    }
    /// The calls that are not status reads.
    fn ran(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|c| !c.starts_with("status"))
            .collect()
    }
    fn clear(&self) {
        self.calls.lock().unwrap().clear();
    }
    fn finish(&self, r: StackResult) {
        self.action
            .lock()
            .unwrap()
            .take()
            .expect("an action is parked")
            .send(r)
            .ok();
    }
    fn release_life(&self, r: ControlResult) {
        self.life
            .lock()
            .unwrap()
            .take()
            .expect("a lifecycle request is parked")
            .send(r)
            .ok();
    }
    async fn park(&self, name: &str) -> StackResult {
        self.record(name.into());
        if self.panics.load(Ordering::SeqCst) {
            panic!("spawn EACCES");
        }
        let (tx, rx) = oneshot::channel();
        *self.action.lock().unwrap() = Some(tx);
        self.entered.notify_one();
        rx.await.unwrap_or_default()
    }
    async fn read(&self, name: &str) -> StackStatus {
        self.record(name.into());
        self.status.lock().unwrap().clone()
    }
}

fn ok() -> StackResult {
    StackResult {
        ok: true,
        ..Default::default()
    }
}

impl StackOps for ActionOps {
    fn status(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(self.read("status"))
    }
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(self.read("statusWithRestarts"))
    }
    fn launch(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park("launch"))
    }
    fn rebuild(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park("rebuild"))
    }
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park("stop"))
    }
    fn restart_all(&self) -> BoxFut<'_, StackResult> {
        Box::pin(self.park("restart"))
    }
    fn consolidate(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async {
            let r = self.park("consolidate").await;
            RuntimeResult {
                ok: r.ok,
                detail: r.detail,
            }
        })
    }
    fn reembed(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async {
            let r = self.park("reembed").await;
            RuntimeResult {
                ok: r.ok,
                detail: r.detail,
            }
        })
    }
    fn reflect(&self) -> BoxFut<'_, RuntimeResult> {
        Box::pin(async {
            let r = self.park("reflect").await;
            RuntimeResult {
                ok: r.ok,
                detail: r.detail,
            }
        })
    }
    fn lifecycle(
        &self,
        action: LifecycleAction,
        id: &str,
        opts: ActionOptions,
    ) -> BoxFut<'_, ControlResult> {
        let line = format!(
            "{} {id} {} {}",
            action.as_str(),
            opts.mode.map_or("-", StartMode::as_str),
            opts.isolated
        );
        Box::pin(async move {
            self.record(line);
            if self.life_panics.load(Ordering::SeqCst) {
                panic!("spawn EACCES");
            }
            if self.hold_life.load(Ordering::SeqCst) {
                let (tx, rx) = oneshot::channel();
                *self.life.lock().unwrap() = Some(tx);
                self.life_entered.notify_one();
                return rx.await.unwrap_or_else(|_| ControlResult {
                    ok: false,
                    detail: Some("dropped".into()),
                    refused: None,
                });
            }
            self.life_result.lock().unwrap().clone()
        })
    }
}

fn options() -> StackServiceOptions {
    StackServiceOptions {
        bus: Arc::new(|| BusReach::Connected),
        lock: None,
        pid: Some(4242),
        derive: None,
        probe: Duration::from_millis(5000),
        now: Some(Arc::new(|| 5)),
    }
}

/// A service over a fake whose status has been probed once.
async fn probed(initial: StackStatus) -> (Arc<StackService>, Arc<ActionOps>) {
    let svc = StackService::new(options());
    let ops = ActionOps::new(initial);
    svc.attach(ops.clone());
    svc.probe().await;
    ops.clear();
    (svc, ops)
}

/// Returns once `pred` holds of the service's snapshot, woken by the changes the service reports.
async fn until_snapshot(svc: &Arc<StackService>, pred: impl Fn(&Value) -> bool) {
    let wake = Arc::new(Notify::new());
    let w = wake.clone();
    let id = svc.on_change(Arc::new(move |_| w.notify_one()));
    while !pred(&svc.snapshot_now()) {
        tokio::time::timeout(Duration::from_secs(30), wake.notified())
            .await
            .expect("the snapshot never became what the test waits for");
    }
    svc.off_change(id);
}

async fn idle(svc: &Arc<StackService>) {
    until_snapshot(svc, |s| s["action"].is_null()).await;
}

use StackActionKind::{Consolidate, Launch, Rebuild, Reembed, Reflect, Restart, Stop};

fn started(kind: StackActionKind) -> StackRequest {
    StackRequest::Started(kind)
}

fn refused(status: u16, detail: &str) -> StackRequest {
    StackRequest::Refused {
        status,
        detail: detail.into(),
    }
}

// ------------------------------------------------------------------------------------------------------------------ the service

// @spec DASH-HOST-STACK-002, DASH-HOST-STACK-006
#[tokio::test]
async fn an_accepted_action_runs_in_the_background_with_its_kind_as_the_action_and_ends_with_the_slot_free()
 {
    let (svc, ops) = probed(up()).await;
    assert_eq!(svc.request(Restart).unwrap(), started(Restart));
    assert_eq!(
        svc.snapshot_now()["action"],
        json!({"kind": "restart", "phase": "starting", "startedAt": 5})
    );
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .expect("restart-all ran");
    svc.on_phase(Restart, "restarting cortex");
    assert_eq!(svc.snapshot_now()["action"]["phase"], "restarting cortex");
    assert_eq!(
        svc.snapshot_now()["state"],
        "up",
        "restart-all is not starting or stopping"
    );
    ops.finish(ok());
    idle(&svc).await;
    assert_eq!(svc.busy_kind(), None);
    assert_eq!(ops.ran(), ["restart"]);
}

// @spec DASH-HOST-STACK-008, DASH-HOST-STACK-001
#[tokio::test]
async fn a_launch_or_rebuild_reads_as_starting_and_a_stop_as_stopping_while_it_runs_and_the_member_order_is_nodes()
 {
    for (kind, state) in [
        (Launch, "starting"),
        (Rebuild, "starting"),
        (Stop, "stopping"),
    ] {
        let (svc, ops) = probed(up()).await;
        assert_eq!(svc.request(kind).unwrap(), started(kind));
        let s = svc.snapshot_now();
        assert_eq!(s["state"], state, "{kind:?}");
        let names: Vec<&String> = s.as_object().unwrap().keys().collect();
        assert_eq!(
            names,
            [
                "state", "docker", "bus", "action", "last", "services", "version"
            ]
        );
        tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
            .await
            .unwrap();
        ops.finish(ok());
        idle(&svc).await;
        assert_eq!(svc.snapshot_now()["state"], "up");
    }
}

/// The application units the manifest holds, which the contract of the module manifest binds one row each (MOD-MAN-010).
fn application_units() -> Vec<&'static cohost_control::manifest::ServiceDef> {
    let units: Vec<_> = cohost_control::manifest::service_manifest()
        .iter()
        .filter(|u| u.pnpm_filter.is_some())
        .collect();
    assert_eq!(units.len(), 12, "one row for each application unit");
    assert!(
        units.iter().any(|u| u.id == "tools"),
        "the tools unit has a row"
    );
    for u in &units {
        assert!(
            !u.config.is_empty() && !u.test.inputs.is_empty(),
            "{} declares config and test inputs",
            u.id
        );
    }
    units
}

// @spec MOD-MAN-010, DASH-SRV-SVC-001
#[tokio::test]
async fn a_restart_of_each_application_unit_reaches_the_lifecycle_controller_for_that_unit_alone() {
    for u in application_units() {
        let ops = ActionOps::new(up());
        let s = over_ops(&ops, Setup::default()).await;
        let r = post(s.port, &format!("/services/{}/restart", u.id), true, "").await;
        assert_eq!(r.status, 200, "{}: {}", u.id, r.text());
        assert_eq!(
            ops.ran(),
            [format!("restart {} - false", u.id)],
            "{}: the controller is asked for that unit alone",
            u.id
        );
    }
}

// @spec DASH-HOST-STACK-003
#[tokio::test]
async fn a_request_while_another_action_runs_is_refused_409_busy_and_runs_nothing() {
    let (svc, ops) = probed(up()).await;
    assert_eq!(svc.request(Launch).unwrap(), started(Launch));
    let busy = refused(409, "busy: launch held by dashboard (pid 4242)");
    assert_eq!(svc.request(Stop).unwrap(), busy);
    assert_eq!(svc.request(Launch).unwrap(), busy);
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    assert_eq!(ops.ran(), ["launch"]);
}

// @spec DASH-HOST-STACK-003
#[tokio::test]
async fn a_lifecycle_claim_holds_the_same_slot_and_is_not_a_stack_action() {
    let (svc, _ops) = probed(up()).await;
    let claim = svc.try_acquire("service-restart").ok().unwrap();
    assert!(svc.try_acquire("service-stop").is_err());
    assert_eq!(
        svc.request(Stop).unwrap(),
        refused(409, "busy: service-restart held by dashboard (pid 4242)")
    );
    assert!(
        svc.snapshot_now()["action"].is_null(),
        "the page keeps its buttons"
    );
    drop(claim);
    assert_eq!(svc.request(Stop).unwrap(), started(Stop));
    assert!(
        svc.try_acquire("service-start").is_err(),
        "a stack action holds it now"
    );
}

// @spec DASH-HOST-STACK-004
#[tokio::test]
async fn no_probe_yet_or_docker_unavailable_is_503_with_the_probes_detail_and_nothing_runs() {
    let svc = StackService::new(options());
    let ops = ActionOps::new(up());
    svc.attach(ops.clone());
    assert_eq!(svc.request(Launch).unwrap(), refused(503, NOT_PROBED));
    ops.set(no_docker());
    svc.probe().await;
    assert_eq!(
        svc.request(Launch).unwrap(),
        refused(503, "docker: command not found")
    );
    ops.set(StackStatus {
        docker: DockerState {
            ok: false,
            detail: None,
        },
        services: vec![],
    });
    svc.probe().await;
    assert_eq!(svc.request(Launch).unwrap(), refused(503, NOT_PROBED));
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// @spec DASH-HOST-STACK-005
#[tokio::test]
async fn restart_while_the_stack_is_down_and_consolidate_while_memory_runs_are_409_and_name_the_reason()
 {
    let (svc, ops) = probed(down()).await;
    assert_eq!(
        svc.request(Restart).unwrap(),
        refused(
            409,
            "the stack is down: nothing to restart; launch it first"
        )
    );
    ops.set(status(vec![
        container("cortex", "running"),
        container("memory", "running"),
    ]));
    svc.probe().await;
    assert_eq!(
        svc.request(Consolidate).unwrap(),
        refused(
            409,
            "the memory service is running and consolidates on its own; stop the stack (or memory) first"
        )
    );
    ops.set(status(vec![
        container("cortex", "running"),
        container("memory", "exited"),
    ]));
    svc.probe().await;
    assert_eq!(svc.request(Consolidate).unwrap(), started(Consolidate));
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    assert_eq!(ops.ran(), ["consolidate"]);
}

// @spec DASH-HOST-STACK-025, DASH-HOST-STACK-026
#[tokio::test]
async fn a_reembed_and_a_reflect_are_409_while_memory_runs_and_otherwise_run_their_one_shot_under_their_own_kind()
 {
    for (kind, name, why) in [
        (
            Reembed,
            "reembed",
            "the memory service is running and reads the vectors a re-embed rewrites; stop the stack (or memory) first",
        ),
        (
            Reflect,
            "reflect",
            "the memory service is running and writes the memories the reflection pass reads; stop the stack (or memory) first",
        ),
    ] {
        let (svc, ops) = probed(status(vec![
            container("cortex", "running"),
            container("memory", "running"),
        ]))
        .await;
        assert_eq!(svc.request(kind).unwrap(), refused(409, why));
        assert_eq!(ops.ran(), Vec::<String>::new(), "nothing runs");
        assert_eq!(svc.busy_kind(), None);
        ops.set(status(vec![
            container("cortex", "running"),
            container("memory", "exited"),
        ]));
        svc.probe().await;
        ops.clear();
        assert_eq!(svc.request(kind).unwrap(), started(kind));
        assert_eq!(
            svc.snapshot_now()["action"],
            json!({"kind": name, "phase": "starting", "startedAt": 5})
        );
        tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
            .await
            .unwrap();
        svc.on_phase(kind, "running");
        assert_eq!(
            svc.snapshot_now()["action"],
            json!({"kind": name, "phase": "running", "startedAt": 5})
        );
        // The slot is the one every stack action shares.
        assert_eq!(
            svc.request(Launch).unwrap(),
            refused(409, &format!("busy: {name} held by dashboard (pid 4242)"))
        );
        assert_eq!(ops.ran(), [name]);
        ops.finish(ok());
        idle(&svc).await;
    }
    // The slot comes before Docker, and Docker before the memory check, as for a consolidate.
    let (svc, ops) = probed(no_docker()).await;
    assert_eq!(
        svc.request(Reflect).unwrap(),
        refused(503, "docker: command not found")
    );
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// @spec DASH-HOST-STACK-027, DASH-HOST-STACK-028
#[tokio::test]
async fn a_finished_reembed_or_failed_reflect_sets_last_from_the_one_shots_result_with_no_personality_and_reads_no_outbox()
 {
    let (svc, ops) = probed(down()).await;
    let asked = Arc::new(AtomicUsize::new(0));
    let a = asked.clone();
    svc.apply_outbox_with(Arc::new(move || {
        a.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Personality::Applied })
    }));
    svc.request(Reembed).unwrap();
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    ops.finish(StackResult {
        ok: true,
        detail: Some("reembed: 12 rows embedded again".into()),
        ..Default::default()
    });
    idle(&svc).await;
    assert_eq!(
        svc.snapshot_now()["last"],
        json!({"kind": "reembed", "ok": true, "detail": "reembed: 12 rows embedded again", "finishedAt": 5})
    );
    assert!(svc.snapshot_now().get("progress").is_none());
    svc.request(Reflect).unwrap();
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    ops.finish(StackResult {
        ok: false,
        detail: Some("exit 1".into()),
        ..Default::default()
    });
    idle(&svc).await;
    assert_eq!(
        svc.snapshot_now()["last"],
        json!({"kind": "reflect", "ok": false, "detail": "exit 1", "finishedAt": 5})
    );
    assert_eq!(asked.load(Ordering::SeqCst), 0, "no outbox was read");
    assert_eq!(svc.busy_kind(), None);
}

// @spec DASH-HOST-STACK-028, DSRV-STK-040
#[tokio::test]
async fn a_reflect_that_exited_0_has_its_outbox_applied_before_the_slot_is_freed_and_last_carries_the_outcome_before_finished_at()
 {
    for (outcome, word) in [
        (Personality::Applied, "applied"),
        (Personality::Kept, "kept"),
        (Personality::None, "none"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut o = options();
        o.lock = Some(lock_in(dir.path(), "dashboard", 4242));
        let svc = StackService::new(o);
        let ops = ActionOps::new(down());
        svc.attach(ops.clone());
        svc.probe().await;
        // What the service looked like while the outbox was being applied: the slot, the lock file and `last`.
        type Seen = (Option<String>, bool, Value);
        let seen: Arc<Mutex<Vec<Seen>>> = Default::default();
        let other = lock_in(dir.path(), "another", 4321);
        let (s, weak, held) = (seen.clone(), Arc::downgrade(&svc), other.clone());
        svc.apply_outbox_with(Arc::new(move || {
            let svc = weak.upgrade().unwrap();
            s.lock().unwrap().push((
                svc.busy_kind(),
                matches!(held.try_acquire("x"), Ok(Acquire::Busy { .. })),
                svc.snapshot_now()["last"].clone(),
            ));
            Box::pin(async move { outcome })
        }));
        svc.request(Reflect).unwrap();
        tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
            .await
            .unwrap();
        ops.finish(StackResult {
            ok: true,
            detail: Some("reflect: wrote a block of 3 bullets for the app to apply".into()),
            ..Default::default()
        });
        idle(&svc).await;
        assert_eq!(
            *seen.lock().unwrap(),
            [(Some("reflect".to_string()), true, Value::Null)],
            "{word}: applied once, with the slot and the lock held and `last` not yet set"
        );
        let last = svc.snapshot_now()["last"].clone();
        assert_eq!(
            last,
            json!({"kind": "reflect", "ok": true, "detail": "reflect: wrote a block of 3 bullets for the app to apply",
                   "personality": word, "finishedAt": 5})
        );
        let members: Vec<&String> = last.as_object().unwrap().keys().collect();
        assert_eq!(
            members,
            ["kind", "ok", "detail", "personality", "finishedAt"]
        );
        assert_eq!(svc.busy_kind(), None);
        let Ok(Acquire::Acquired(free)) = other.try_acquire("x") else {
            panic!("the lock is freed")
        };
        free.release();
        // No other kind's `last` carries the member.
        svc.request(Consolidate).unwrap();
        tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
            .await
            .unwrap();
        ops.finish(ok());
        idle(&svc).await;
        assert_eq!(
            svc.snapshot_now()["last"],
            json!({"kind": "consolidate", "ok": true, "finishedAt": 5})
        );
    }
}

// @spec DASH-HOST-STACK-006
#[tokio::test]
async fn a_finished_action_sets_last_with_only_the_services_that_are_not_ready_and_frees_the_slot()
{
    let svc = StackService::new(StackServiceOptions {
        now: Some(Arc::new(|| 99)),
        ..options()
    });
    let ops = ActionOps::new(up());
    svc.attach(ops.clone());
    svc.probe().await;
    svc.request(Launch).unwrap();
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    ops.finish(StackResult {
        ok: false,
        detail: Some("not ready after 180s: voice (running, starting)".into()),
        services: Some(vec![
            container("cortex", "running"),
            ContainerStatus {
                health: Some("starting".into()),
                ..container("voice", "running")
            },
            ContainerStatus {
                exit_code: Some(0),
                ..container("models", "exited")
            },
        ]),
        restarts: vec![],
    });
    idle(&svc).await;
    let s = svc.snapshot_now();
    assert_eq!(
        s["last"],
        json!({"kind": "launch", "ok": false, "detail": "not ready after 180s: voice (running, starting)",
               "services": [{"service": "voice", "status": "running", "health": "starting"}], "finishedAt": 99})
    );
    let members: Vec<&String> = s["last"].as_object().unwrap().keys().collect();
    assert_eq!(members, ["kind", "ok", "detail", "services", "finishedAt"]);
    assert_eq!(
        svc.request(Stop).unwrap(),
        started(Stop),
        "the slot is free again"
    );
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    ops.finish(ok());
    idle(&svc).await;
    assert_eq!(
        svc.snapshot_now()["last"],
        json!({"kind": "stop", "ok": true, "finishedAt": 99})
    );
}

// @spec DSRV-STK-016, DASH-HOST-STACK-006, DASH-HOST-STACK-009
#[tokio::test]
async fn an_action_that_panics_ends_as_a_failed_result_with_the_panics_message_and_frees_the_slot_and_the_lock()
 {
    let dir = tempfile::tempdir().unwrap();
    let mut o = options();
    o.lock = Some(lock_in(dir.path(), "dashboard", 4242));
    let svc = StackService::new(o);
    let ops = ActionOps::new(up());
    ops.panics.store(true, Ordering::SeqCst);
    svc.attach(ops.clone());
    svc.probe().await;
    assert_eq!(svc.request(Stop).unwrap(), started(Stop));
    idle(&svc).await;
    let last = svc.snapshot_now()["last"].clone();
    assert_eq!(last["ok"], false);
    assert!(
        last["detail"].as_str().unwrap().contains("spawn EACCES"),
        "{last}"
    );
    assert_eq!(svc.busy_kind(), None);
    assert!(
        matches!(
            lock_in(dir.path(), "another", 4321).try_acquire("launch"),
            Ok(Acquire::Acquired(_))
        ),
        "the lock file is gone"
    );
}

fn lock_in(dir: &Path, by: &str, pid: u32) -> Arc<LifecycleLock> {
    Arc::new(LifecycleLock::new(LockOptions {
        by: by.into(),
        dir: dir.to_path_buf(),
        pid: Some(pid),
        alive: Some(Box::new(|_| true)),
        now: Some(Box::new(|| 1_700_000_000_000)),
    }))
}

// @spec DASH-HOST-STACK-009
#[tokio::test]
async fn a_stack_action_holds_the_lifecycle_lock_until_it_ends_and_a_lock_another_holds_refuses_it_naming_the_holder()
 {
    let dir = tempfile::tempdir().unwrap();
    let mut o = options();
    o.lock = Some(lock_in(dir.path(), "dashboard", 4242));
    let svc = StackService::new(o);
    let ops = ActionOps::new(up());
    svc.attach(ops.clone());
    svc.probe().await;
    let other = lock_in(dir.path(), "another", 4321);
    let Ok(Acquire::Acquired(held)) = other.try_acquire("stop-all") else {
        panic!("the lock was free")
    };
    assert_eq!(
        svc.request(Stop).unwrap(),
        refused(409, "busy: stop-all held by another (pid 4321)")
    );
    assert!(svc.snapshot_now()["action"].is_null());
    assert_eq!(
        svc.busy_kind(),
        None,
        "nothing was left claimed in this process"
    );
    held.release();
    assert_eq!(svc.request(Launch).unwrap(), started(Launch));
    assert!(
        matches!(other.try_acquire("x"), Ok(Acquire::Busy { .. })),
        "the action holds the lock"
    );
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    ops.finish(ok());
    idle(&svc).await;
    assert!(matches!(other.try_acquire("x"), Ok(Acquire::Acquired(_))));
}

// @spec DASH-HOST-STACK-009
#[tokio::test]
async fn a_request_that_the_docker_or_precondition_checks_refuse_takes_no_lock() {
    let dir = tempfile::tempdir().unwrap();
    let mut o = options();
    o.lock = Some(lock_in(dir.path(), "dashboard", 4242));
    let svc = StackService::new(o);
    let ops = ActionOps::new(down());
    svc.attach(ops.clone());
    svc.probe().await;
    assert!(matches!(
        svc.request(Restart).unwrap(),
        StackRequest::Refused { status: 409, .. }
    ));
    assert!(!dir.path().join("control.lock").exists(), "no lock file");
}

// @spec DSRV-STK-017
#[tokio::test]
async fn a_lifecycle_lock_that_cannot_be_taken_at_all_is_an_error_and_takes_no_slot() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a-file");
    std::fs::write(&file, "x").unwrap();
    let mut o = options();
    o.lock = Some(lock_in(&file.join("under"), "dashboard", 4242));
    let svc = StackService::new(o);
    let ops = ActionOps::new(up());
    svc.attach(ops.clone());
    svc.probe().await;
    let err = svc.request(Stop).unwrap_err();
    assert_eq!(
        err,
        format!(
            "Error: ENOTDIR: not a directory, mkdir '{}'",
            file.join("under").display()
        )
    );
    assert_eq!(svc.busy_kind(), None);
    assert!(svc.snapshot_now()["action"].is_null());
}

/// A directory the test cannot write into, whatever the lock's own steps are; `None` (and a note) when running as root, which a mode
/// does not stop.
fn unwritable(dir: &Path) -> Option<()> {
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: the effective uid is 0, which a 0555 directory does not stop");
        return None;
    }
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
    Some(())
}

fn writable(dir: &Path) {
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

// @spec DSRV-STK-017
#[tokio::test]
async fn a_lock_directory_that_cannot_be_made_or_a_lock_file_that_cannot_be_created_is_the_raw_errno_error_of_the_failing_call()
 {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("r");
    std::fs::create_dir(&parent).unwrap();
    if unwritable(&parent).is_none() {
        return;
    }
    // The directory is missing and cannot be made: `mkdir '<dir>'`.
    let dir = parent.join("data");
    let mut o = options();
    o.lock = Some(lock_in(&dir, "dashboard", 4242));
    let svc = StackService::new(o);
    svc.attach(ActionOps::new(up()));
    svc.probe().await;
    let made = svc.request(Stop).unwrap_err();
    // The directory is there and cannot be written to: `open '<dir>/control.lock'`.
    writable(&parent);
    std::fs::create_dir(&dir).unwrap();
    unwritable(&dir).unwrap();
    let created = svc.request(Stop).unwrap_err();
    writable(&dir);
    assert_eq!(
        made,
        format!(
            "Error: EACCES: permission denied, mkdir '{}'",
            dir.display()
        )
    );
    assert_eq!(
        created,
        format!(
            "Error: EACCES: permission denied, open '{}'",
            dir.join("control.lock").display()
        )
    );
    assert_eq!(svc.busy_kind(), None);
}

// @spec DASH-HOST-STACK-006
#[tokio::test]
async fn an_action_that_finishes_logs_its_result_as_info_when_ok_and_as_a_warning_when_not() {
    let log_dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(log_dir.path());
    let (svc, ops) = probed(up()).await;
    for (result, level, msg, detail) in [
        (ok(), 30, "stack restart finished", None),
        (
            StackResult {
                ok: false,
                detail: Some("cortex did not restart".into()),
                ..Default::default()
            },
            40,
            "stack restart failed",
            Some("cortex did not restart"),
        ),
    ] {
        ops.clear();
        // The action's task logs to the subscriber the request was made under.
        let requested = tracing::dispatcher::with_default(&dispatch, || svc.request(Restart));
        assert_eq!(requested.unwrap(), started(Restart));
        ops.until_calls(|c| c.iter().any(|x| x == "restart")).await;
        ops.clear();
        ops.finish(result);
        // The result's log line comes before the probe that follows the action.
        ops.until_calls(|c| c.iter().any(|x| x == "statusWithRestarts"))
            .await;
        let lines: Vec<Value> = out
            .entries()
            .into_iter()
            .filter(|e| e["msg"] == msg)
            .collect();
        assert_eq!(lines.len(), 1, "{msg}: {lines:?}");
        assert_eq!(lines[0]["level"], level, "{msg}");
        assert_eq!(lines[0]["kind"], "restart", "{msg}");
        assert_eq!(
            lines[0].get("detail").and_then(Value::as_str),
            detail,
            "{msg}"
        );
    }
}

// @spec DASH-HOST-STACK-007
#[tokio::test]
async fn a_phase_change_of_a_running_action_probes_and_the_launch_readiness_wait_suppresses_the_timer_probe_and_its_statuses_are_used()
 {
    let (svc, ops) = probed(down()).await;
    ops.set(up());
    assert_eq!(svc.request(Launch).unwrap(), started(Launch));
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    ops.clear();
    svc.on_phase(Launch, "compose-up");
    ops.until_calls(|c| !c.is_empty()).await;
    assert_eq!(
        ops.calls(),
        ["statusWithRestarts"],
        "the phase change probed"
    );
    ops.clear();
    svc.on_phase(Launch, "waiting");
    svc.probe().await; // the timer's probe: skipped during the wait
    assert_eq!(ops.calls(), Vec::<String>::new());
    svc.observe(status(vec![ContainerStatus {
        health: Some("starting".into()),
        ..container("cortex", "running")
    }]))
    .await;
    assert_eq!(
        svc.snapshot_now()["services"],
        json!([{"service": "cortex", "status": "running", "health": "starting"}]),
        "the wait's status is the current one"
    );
    ops.finish(ok());
    idle(&svc).await;
    ops.clear();
    svc.probe().await;
    assert_eq!(
        ops.calls(),
        ["statusWithRestarts"],
        "the wait is over: probing resumes"
    );
}

// @spec DASH-HOST-STACK-007, DSRV-STK-020
#[tokio::test]
async fn reads_made_through_the_exclusive_queue_never_overlap_and_an_observed_read_is_taken_as_the_current_status()
 {
    let (svc, _ops) = probed(down()).await;
    let (active, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let job = |svc: Arc<StackService>, kind: u8| {
        let (active, most) = (active.clone(), most.clone());
        async move {
            let read: BoxFuture<'static, StackStatus> = Box::pin(async move {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                for _ in 0..5 {
                    tokio::task::yield_now().await;
                }
                active.fetch_sub(1, Ordering::SeqCst);
                up()
            });
            if kind == 0 {
                svc.exclusive(read).await
            } else {
                svc.observed(read).await
            }
        }
    };
    let (a, b, c) = tokio::join!(
        job(svc.clone(), 0),
        job(svc.clone(), 1),
        job(svc.clone(), 0)
    );
    assert_eq!((a, b, c), (up(), up(), up()));
    assert_eq!(most.load(Ordering::SeqCst), 1, "never two at once");
    assert_eq!(
        svc.snapshot_now()["services"].as_array().unwrap().len(),
        2,
        "the observed read is the current status; the exclusive reads are not taken"
    );
}

// @spec DASH-HOST-STACK-014
#[tokio::test]
async fn while_a_launch_builds_a_container_that_is_not_running_and_that_compose_has_not_touched_is_stale_touched_or_waiting_it_is_not()
 {
    let stale = |s: &Value| -> Vec<String> {
        s["services"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c.get("stale").is_some())
            .map(|c| c["service"].as_str().unwrap().to_string())
            .collect()
    };
    let touched = |name: &str| BuildEvent::Compose {
        id: format!("Container {name}"),
        status: "Done".into(),
        text: "Recreated".into(),
        parent: None,
        details: None,
        current: None,
        total: None,
        percent: None,
    };
    let initial = status(vec![
        container("redis", "exited"),
        container("cortex", "running"),
    ]);
    let (svc, _ops) = probed(initial.clone()).await;
    assert_eq!(svc.request(Launch).unwrap(), started(Launch));
    assert_eq!(stale(&svc.snapshot_now()), ["redis"]);
    svc.build_output(Launch, &touched("cohost-redis-1"));
    assert_eq!(stale(&svc.snapshot_now()), Vec::<String>::new());
    let (again, _ops) = probed(initial.clone()).await;
    assert_eq!(again.request(Rebuild).unwrap(), started(Rebuild));
    assert_eq!(stale(&again.snapshot_now()), ["redis"]);
    again.on_phase(Rebuild, "waiting");
    assert_eq!(stale(&again.snapshot_now()), Vec::<String>::new());
    let (quiet, _ops) = probed(initial).await;
    assert!(
        quiet.snapshot_now()["services"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c.get("stale").is_none())
    );
}

// @spec DASH-SRV-FEED-008
#[tokio::test]
async fn a_started_action_and_each_new_phase_are_told_and_the_same_phase_again_is_not() {
    let (svc, _ops) = probed(up()).await;
    let seen: Arc<Mutex<Vec<Value>>> = Default::default();
    let s = seen.clone();
    svc.on_change(Arc::new(move |v| s.lock().unwrap().push(v.clone())));
    svc.request(Launch).unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1);
    svc.on_phase(Launch, "waiting");
    assert_eq!(seen.lock().unwrap().len(), 2);
    svc.on_phase(Launch, "waiting");
    assert_eq!(seen.lock().unwrap().len(), 2);
    svc.on_phase(Stop, "stopping");
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "a phase of another kind is not this action's"
    );
}

// ------------------------------------------------------------------------------------------------------------------ the server

const TOKEN: &str = "test-control-token-0123456789abcdef-0123";

struct World {
    _base: tempfile::TempDir,
    data: PathBuf,
    key: PathBuf,
}

fn world(dashboard: Value) -> World {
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

/// A directory holding an executable `docker` that nothing here ever runs: the scripted executor answers, and the controller only checks
/// that a program of that name is on the `PATH` it is given.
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
    port: u16,
    bus: Arc<FakeBus>,
    root: PathBuf,
    _world: World,
    _path: tempfile::TempDir,
}

#[derive(Default)]
struct Setup {
    advanced: bool,
    /// A regular file where the lifecycle lock's directory would be, so the lock cannot be taken at all.
    lock_blocked: bool,
    /// Where the server's log goes; nowhere by default.
    log: Option<tracing::Dispatch>,
    /// The host helpers; none by default.
    helpers: Option<cohost_dashboard::helpers::HelpersConfig>,
}

/// A server on two free ports and an in-memory bus, over the given stack (`None`: no stack).
async fn server(plan: Option<Plan>, setup: Setup) -> Up {
    for _ in 0..10 {
        let (port, lan_port) = (free_port(), free_port());
        if port == lan_port {
            continue;
        }
        let w = world(json!({"port": port, "lan_port": lan_port, "allowed_hosts": ["streampc"]}));
        let bin = bin_with(&["docker"]);
        if setup.lock_blocked {
            // A directory where the lock file belongs: it can be neither created nor read, so the lock cannot be taken.
            std::fs::create_dir_all(w.data.join("control.lock")).unwrap();
        }
        let bus = FakeBus::new();
        let config = plan.clone().map(|p| stack_config(p, bin.path()));
        common::checkout_files(&w.data);
        let options = Options {
            flags: DashboardFlags {
                advanced: setup.advanced,
                ..DashboardFlags::default()
            },
            data_dir: Some(w.data.clone()),
            key_file: Some(w.key.clone()),
            root: Some(w.data.clone()),
            lan_host: Some("127.0.0.1".into()),
            timeouts: Timeouts::default(),
            log: setup.log.clone().map_or(Log::Off, Log::Dispatch),
            ui_dir: Some(w.data.join("no-ui")),
            docs_dir: Some(w.data.join("no-docs")),
            out: Arc::new(common::Capture::default()),
            feed: FeedConfig {
                bus: Some(bus.clone() as Arc<dyn BusPort>),
                ..FeedConfig::default()
            },
            clock: None,
            stack: config,
            withhold_unlock_line: false,
            app_handler: None,
            helpers: setup.helpers.clone(),
        };
        match start(options).await {
            Ok(handle) => {
                return Up {
                    handle,
                    port,
                    bus,
                    root: w.data.clone(),
                    _world: w,
                    _path: bin,
                };
            }
            Err(StartError::Listen(_)) => continue,
            Err(e) => panic!("{e}"),
        }
    }
    panic!("no free pair of ports in ten tries");
}

#[derive(Clone)]
enum Plan {
    Ops(Arc<dyn StackOps>),
    Script(Script),
}

/// The stack config of a plan: the fake operations, or the real controller over the scripted executor with a `PATH` that holds one
/// temporary directory.
fn stack_config(plan: Plan, bin: &Path) -> StackConfig {
    match plan {
        Plan::Ops(ops) => StackConfig::with_ops(ops),
        Plan::Script(s) => {
            let mut c = StackConfig::with_exec(s);
            c.env = Some([("PATH".to_string(), bin.to_str().unwrap().to_string())].into());
            c
        }
    }
}

/// A server whose stack is driven by `ops`.
async fn over_ops(ops: &Arc<ActionOps>, setup: Setup) -> Up {
    let up = server(Some(Plan::Ops(ops.clone())), setup).await;
    probe_now(&up).await;
    up
}

async fn probe_now(up: &Up) {
    let svc = up.handle.stack().expect("a stack").clone();
    svc.probe().await;
}

fn authed() -> Vec<(&'static str, String)> {
    vec![("Authorization", format!("Bearer {TOKEN}"))]
}

async fn post(port: u16, path: &str, token: bool, body: &str) -> common::Resp {
    let headers = if token { authed() } else { vec![] };
    let refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    common::raw(port, "POST", path, &refs, body.as_bytes()).await
}

fn json_of(r: &common::Resp) -> Value {
    serde_json::from_str(&r.text()).unwrap()
}

// @spec DASH-HOST-STACK-002, DASH-HOST-STACK-025, DASH-SRV-CTRL-001, DASH-SRV-CTRL-004
#[tokio::test]
async fn every_stack_post_needs_the_bearer_token_401_with_www_authenticate_nothing_runs_and_a_token_in_the_query_or_body_does_not_count()
 {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    for k in [
        "launch",
        "rebuild",
        "stop",
        "restart",
        "consolidate",
        "reembed",
        "reflect",
    ] {
        let r = post(s.port, &format!("/stack/{k}"), false, "").await;
        assert_eq!(r.status, 401, "{k}");
        assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
    }
    let wrong = common::raw(
        s.port,
        "POST",
        "/stack/launch",
        &[("Authorization", "Bearer wrong")],
        b"",
    )
    .await;
    assert_eq!(wrong.status, 401);
    assert_eq!(
        post(s.port, &format!("/stack/launch?token={TOKEN}"), false, "")
            .await
            .status,
        401
    );
    assert_eq!(
        post(
            s.port,
            "/stack/launch",
            false,
            &json!({"token": TOKEN}).to_string()
        )
        .await
        .status,
        401
    );
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// @spec DASH-HOST-STACK-002, DASH-HOST-STACK-008, DASH-HOST-STACK-025, DSRV-STK-039
#[tokio::test]
async fn an_authorized_stack_post_answers_202_at_once_ignores_any_body_and_the_action_keeps_running()
 {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    let r = post(
        s.port,
        "/stack/launch",
        true,
        &json!({"argv": ["rm", "-rf", "/"], "kind": "stop"}).to_string(),
    )
    .await;
    assert_eq!(r.status, 202);
    assert_eq!(r.text(), r#"{"ok":true,"action":"launch"}"#);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control"), None);
    let svc = s.handle.stack().unwrap().clone();
    assert_eq!(svc.snapshot_now()["action"]["kind"], "launch");
    for (route, kind) in [
        ("rebuild", "rebuild"),
        ("stop", "stop"),
        ("restart", "restart"),
        ("consolidate", "consolidate"),
        ("reembed", "reembed"),
        ("reflect", "reflect"),
    ] {
        ops.finish(ok());
        idle(&svc).await;
        let x = post(s.port, &format!("/stack/{route}"), true, "").await;
        assert_eq!(x.status, 202, "{route}");
        assert_eq!(x.text(), format!(r#"{{"ok":true,"action":"{kind}"}}"#));
    }
    assert_eq!(
        ops.ran(),
        [
            "launch",
            "rebuild",
            "stop",
            "restart",
            "consolidate",
            "reembed",
            "reflect"
        ]
    );
}

// @spec DASH-HOST-STACK-003
#[tokio::test]
async fn a_second_stack_post_and_a_lifecycle_post_are_409_busy_and_a_lifecycle_post_blocks_a_stack_post()
 {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    let svc = s.handle.stack().unwrap().clone();
    post(s.port, "/stack/launch", true, "").await;
    let again = post(s.port, "/stack/launch", true, "").await;
    assert_eq!(again.status, 409);
    assert_eq!(
        again.text(),
        r#"{"ok":false,"detail":"busy: launch held by dashboard (pid 4242)"}"#
            .replace("4242", &std::process::id().to_string())
    );
    let life = post(s.port, "/services/cortex/restart", true, "").await;
    assert_eq!(life.status, 409);
    assert_eq!(json_of(&life)["detail"], json_of(&again)["detail"]);
    assert_eq!(ops.ran(), ["launch"], "the lifecycle request ran nothing");
    ops.finish(ok());
    idle(&svc).await;
    ops.hold_life.store(true, Ordering::SeqCst);
    let port = s.port;
    let pending =
        tokio::spawn(async move { post(port, "/services/cortex/restart", true, "").await });
    tokio::time::timeout(Duration::from_secs(30), ops.life_entered.notified())
        .await
        .unwrap();
    let blocked = post(s.port, "/stack/stop", true, "").await;
    assert_eq!(blocked.status, 409);
    assert_eq!(
        json_of(&blocked)["detail"],
        format!(
            "busy: service-restart held by dashboard (pid {})",
            std::process::id()
        )
    );
    ops.release_life(ControlResult {
        ok: true,
        detail: None,
        refused: None,
    });
    assert_eq!(pending.await.unwrap().status, 200);
    assert_eq!(
        post(s.port, "/stack/stop", true, "").await.status,
        202,
        "the lifecycle request freed the slot"
    );
}

// @spec DASH-HOST-STACK-004, DASH-HOST-STACK-005
#[tokio::test]
async fn a_stack_post_is_503_when_docker_is_unavailable_and_409_for_a_failed_precondition() {
    let ops = ActionOps::new(no_docker());
    let s = over_ops(&ops, Setup::default()).await;
    let r = post(s.port, "/stack/stop", true, "").await;
    assert_eq!(r.status, 503);
    assert_eq!(
        r.text(),
        r#"{"ok":false,"detail":"docker: command not found"}"#
    );
    ops.set(down());
    probe_now(&s).await;
    let c = post(s.port, "/stack/restart", true, "").await;
    assert_eq!(c.status, 409);
    assert_eq!(json_of(&c)["ok"], false);
}

// @spec DASH-HOST-STACK-002
#[tokio::test]
async fn refusals_are_checked_in_order_401_before_409_busy_before_503_before_409_precondition() {
    let ops = ActionOps::new(no_docker());
    let s = over_ops(&ops, Setup::default()).await;
    assert_eq!(
        post(s.port, "/stack/restart", false, "").await.status,
        401,
        "no token beats docker unavailable"
    );
    let busy_ops = ActionOps::new(up());
    let b = over_ops(&busy_ops, Setup::default()).await;
    post(b.port, "/stack/launch", true, "").await;
    busy_ops.set(no_docker());
    probe_now(&b).await;
    assert_eq!(
        post(b.port, "/stack/stop", true, "").await.status,
        409,
        "busy beats docker unavailable"
    );
    let down_ops = ActionOps::new(down());
    let d = over_ops(&down_ops, Setup::default()).await;
    down_ops.set(down());
    assert_eq!(post(d.port, "/stack/restart", true, "").await.status, 409);
}

// @spec DASH-HOST-STACK-002
#[tokio::test]
async fn unknown_stack_routes_and_a_get_on_a_stack_action_are_404() {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    assert_eq!(post(s.port, "/stack/explode", true, "").await.status, 404);
    assert_eq!(common::get(s.port, "/stack/launch").await.status, 404);
    assert_eq!(post(s.port, "/stack/launch/", true, "").await.status, 404);
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// @spec DSRV-STK-014, DSRV-STK-039
#[tokio::test]
async fn a_server_with_no_stack_answers_503_to_a_stack_post_and_a_lifecycle_post_that_pass_their_checks()
 {
    let s = server(None, Setup::default()).await;
    let body = r#"{"ok":false,"detail":"stack status has not been probed yet"}"#;
    for path in [
        "/stack/launch",
        "/stack/stop",
        "/stack/reembed",
        "/stack/reflect",
        "/services/cortex/restart",
    ] {
        let r = post(s.port, path, true, "").await;
        assert_eq!(r.status, 503, "{path}");
        assert_eq!(r.text(), body);
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
    }
    assert_eq!(
        post(s.port, "/stack/launch", false, "").await.status,
        401,
        "the gate comes first"
    );
    assert_eq!(
        post(s.port, "/services/cortex/restart", true, "{nope")
            .await
            .status,
        400,
        "the body check comes first"
    );
}

// @spec DSRV-STK-015
#[tokio::test]
async fn stopping_the_server_does_not_wait_for_a_running_action() {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    assert_eq!(post(s.port, "/stack/launch", true, "").await.status, 202);
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    let svc = s.handle.stack().unwrap().clone();
    let Up { handle, .. } = s;
    tokio::time::timeout(Duration::from_secs(30), handle.stop())
        .await
        .expect("the stop returned with the action still running");
    assert_eq!(ops.ran(), ["launch"]);
    assert_eq!(svc.busy_kind().as_deref(), Some("launch"));
    // The action is not cut short: it finishes, sets `last` and frees the slot.
    ops.finish(ok());
    until_snapshot(&svc, |v| v["action"].is_null() && v["last"]["ok"] == true).await;
    assert_eq!(svc.busy_kind(), None);
}

// @spec DSRV-STK-017, DASH-SRV-HTTP-004
#[tokio::test]
async fn a_lock_that_cannot_be_taken_at_all_is_a_500_with_the_errors_text_for_a_stack_post_and_a_lifecycle_post()
 {
    let ops = ActionOps::new(up());
    let s = over_ops(
        &ops,
        Setup {
            lock_blocked: true,
            ..Setup::default()
        },
    )
    .await;
    for path in ["/stack/stop", "/services/cortex/stop"] {
        let r = post(s.port, path, true, "").await;
        assert_eq!(r.status, 500, "{path}");
        assert!(
            r.text()
                .starts_with("Error: cannot take the lifecycle lock ")
                && r.text().contains("control.lock"),
            "{}",
            r.text()
        );
    }
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// ------------------------------------------------------------------------------------------------------------------ the lifecycle routes

// @spec DSRV-STK-016, DASH-SRV-HTTP-004
#[tokio::test]
async fn a_lifecycle_action_that_panics_is_a_500_with_the_error_text_node_prints_and_frees_the_slot()
 {
    let ops = ActionOps::new(up());
    ops.life_panics.store(true, Ordering::SeqCst);
    let s = over_ops(&ops, Setup::default()).await;
    let r = post(s.port, "/services/cortex/restart", true, "").await;
    assert_eq!(
        (r.status, r.text()),
        (500, "Error: spawn EACCES".to_string())
    );
    assert_eq!(s.handle.stack().unwrap().busy_kind(), None);
}

// @spec DASH-SRV-SVC-001, DASH-SRV-SVC-002
#[tokio::test]
async fn a_lifecycle_post_hands_the_id_the_mode_and_the_isolation_to_the_controller_and_answers_its_result()
 {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    let r = post(s.port, "/services/cortex/restart", true, "").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.text(), r#"{"ok":true}"#);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    post(
        s.port,
        "/services/memory/restart",
        true,
        r#"{"mode":"fresh"}"#,
    )
    .await;
    post(
        s.port,
        "/services/salience/start",
        true,
        r#"{"isolated":true,"other":1}"#,
    )
    .await;
    post(s.port, "/services/voice/stop", true, "   ").await;
    assert_eq!(
        ops.ran(),
        [
            "restart cortex - false",
            "restart memory fresh false",
            "start salience - true",
            "stop voice - false"
        ]
    );
    *ops.life_result.lock().unwrap() = ControlResult {
        ok: false,
        detail: Some("boom".into()),
        refused: None,
    };
    let f = post(s.port, "/services/cortex/start", true, "").await;
    assert_eq!(
        (f.status, f.text()),
        (200, r#"{"ok":false,"detail":"boom"}"#.to_string())
    );
    assert_eq!(
        s.handle.stack().unwrap().busy_kind(),
        None,
        "the slot is free after each"
    );
}

// @spec DASH-SRV-SVC-002
#[tokio::test]
async fn a_lifecycle_body_that_is_not_a_json_object_or_has_a_bad_mode_or_isolated_is_a_400_text_and_runs_nothing()
 {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    for body in [
        "{nope",
        r#"{"mode":"sideways"}"#,
        r#"{"isolated":"yes"}"#,
        "[1]",
        "null",
        "7",
    ] {
        let r = post(s.port, "/services/memory/start", true, body).await;
        assert_eq!(r.status, 400, "{body}");
        assert_eq!(r.text(), "bad request body");
        assert_eq!(r.header("content-type"), None);
    }
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// @spec DASH-SRV-HTTP-011
#[tokio::test]
async fn a_lifecycle_body_over_64_kib_is_a_413_and_runs_nothing() {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    let big = json!({"mode": "resume", "pad": "x".repeat(64 * 1024)}).to_string();
    for act in ["start", "stop", "restart"] {
        let r = post(s.port, &format!("/services/cortex/{act}"), true, &big).await;
        assert_eq!(r.status, 413, "{act}");
        assert_eq!(r.text(), "body too large");
    }
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// @spec DASH-SRV-HTTP-018
#[tokio::test]
async fn a_lifecycle_body_that_is_not_utf_8_is_the_400_of_the_one_body_rule() {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    let headers = authed();
    let refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let r = common::raw(
        s.port,
        "POST",
        "/services/cortex/stop",
        &refs,
        &[0xff, 0xfe],
    )
    .await;
    assert_eq!(r.status, 400);
    assert!(r.text().contains("the body is not valid UTF-8"));
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// @spec DASH-SRV-HTTP-013, DASH-SRV-CTRL-004
#[tokio::test]
async fn a_lifecycle_id_with_a_malformed_escape_is_a_404_like_an_unknown_service_after_the_gate_and_before_the_body()
 {
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    for id in ["%E0%A4%A", "%", "cortex%zz"] {
        let r = post(s.port, &format!("/services/{id}/stop"), true, "{nope").await;
        assert_eq!(r.status, 404, "{id}");
        assert_eq!(r.text(), r#"{"ok":false,"detail":"unknown service"}"#);
        assert_eq!(
            r.header("content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(
            r.header("connection").as_deref(),
            Some("close"),
            "answered before the body arrived whole"
        );
    }
    assert_eq!(
        post(s.port, "/services/%E0%A4%A/stop", false, "")
            .await
            .status,
        401
    );
    for path in [
        "/services/cortex/pause",
        "/services/cortex/",
        "/services//start",
        "/services/a/b/start",
    ] {
        assert_eq!(post(s.port, path, true, "").await.status, 404, "{path}");
    }
    assert_eq!(
        common::get(s.port, "/services/cortex/start").await.status,
        404
    );
    assert_eq!(ops.ran(), Vec::<String>::new());
}

// @spec DASH-SRV-CTRL-001, DASH-SRV-CTRL-004
#[tokio::test]
async fn a_lifecycle_post_needs_the_gate_whatever_the_flags() {
    for advanced in [false, true] {
        let ops = ActionOps::new(up());
        let s = over_ops(
            &ops,
            Setup {
                advanced,
                ..Setup::default()
            },
        )
        .await;
        for act in ["start", "stop", "restart"] {
            let r = post(s.port, &format!("/services/cortex/{act}"), false, "").await;
            assert_eq!(r.status, 401, "{act}");
            assert_eq!(r.header("www-authenticate").as_deref(), Some("Bearer"));
        }
        assert_eq!(ops.ran(), Vec::<String>::new());
    }
}

// @spec DSRV-RTE-042
#[tokio::test]
async fn a_lifecycle_request_runs_to_its_end_and_frees_its_slot_when_the_client_leaves_before_the_answer()
 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let ops = ActionOps::new(up());
    ops.hold_life.store(true, Ordering::SeqCst);
    let s = over_ops(&ops, Setup::default()).await;
    let mut conn = tokio::net::TcpStream::connect(("127.0.0.1", s.port))
        .await
        .unwrap();
    let req = format!(
        "POST /services/cortex/restart HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 0\r\n\r\n",
        s.port
    );
    conn.write_all(req.as_bytes()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(30), ops.life_entered.notified())
        .await
        .unwrap();
    // The client leaves its sending half and waits for the server to close the connection: the server has then seen it go, and wrote
    // no answer, while the request's work is still parked.
    conn.shutdown().await.unwrap();
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), conn.read_to_end(&mut rest))
        .await
        .expect("the server closed the connection")
        .ok();
    assert!(rest.is_empty(), "no answer was written: {rest:?}");
    let svc = s.handle.stack().unwrap().clone();
    assert_eq!(
        svc.busy_kind().as_deref(),
        Some("service-restart"),
        "the request is still running"
    );
    ops.release_life(ControlResult {
        ok: true,
        detail: None,
        refused: None,
    });
    tokio::time::timeout(Duration::from_secs(30), async {
        while svc.busy_kind().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the slot was freed");
}

// ------------------------------------------------------------------------------------------------------------------ the real controller over a scripted executor

type Argv = (String, Vec<String>);

/// An executor that answers from a script and records every argv; nothing is ever spawned.
#[derive(Clone)]
struct Script {
    calls: Arc<Mutex<Vec<Argv>>>,
    rows: Arc<Mutex<Value>>,
}

impl Script {
    fn new(rows: Value) -> Script {
        Script {
            calls: Default::default(),
            rows: Arc::new(Mutex::new(rows)),
        }
    }
    fn calls(&self) -> Vec<Argv> {
        self.calls.lock().unwrap().clone()
    }
    /// The argv of every Compose command that has `verb` and ends with `unit`.
    fn compose(&self, verb: &str, unit: &str) -> usize {
        self.calls()
            .iter()
            .filter(|(_, a)| {
                a.iter().any(|x| x == verb) && a.last().map(String::as_str) == Some(unit)
            })
            .count()
    }
}

impl Exec for Script {
    async fn exec(
        &self,
        file: &str,
        args: &[String],
        _opts: &ExecOptions,
    ) -> Result<ExecOutput, ExecError> {
        self.calls
            .lock()
            .unwrap()
            .push((file.to_string(), args.to_vec()));
        let has = |s: &str| args.iter().any(|a| a == s);
        let out = |s: String| {
            Ok(ExecOutput {
                stdout: s,
                stderr: String::new(),
            })
        };
        if has("-q") {
            return out(String::new()); // no container: nothing to read counts of, nothing to deliver to
        }
        if has("ps") {
            return out(self.rows.lock().unwrap().to_string());
        }
        out(String::new())
    }
}

fn ps_rows() -> Value {
    json!([
        {"Service": "cortex", "State": "running", "Health": "", "ExitCode": 0, "ID": "aaaaaaaaaaaa"},
        {"Service": "redis", "State": "running", "Health": "healthy", "ExitCode": 0, "ID": "bbbbbbbbbbbb"},
    ])
}

async fn over_script(script: &Script, setup: Setup) -> Up {
    let up = server(Some(Plan::Script(script.clone())), setup).await;
    probe_now(&up).await;
    // The server's own credentials re-delivery (DSRV-STK-026) runs after the feed's seed over the same scripted executor: let it end
    // before the test counts what the executor was asked.
    let redeliverer = up.handle.redeliverer().expect("a stack").clone();
    tokio::time::timeout(Duration::from_secs(30), async {
        redeliverer.started().await;
        redeliverer.idle().await;
    })
    .await
    .expect("the re-delivery started and ended its run");
    up
}

fn lifecycle_events(bus: &FakeBus) -> Vec<Value> {
    bus.appended()
        .iter()
        .filter(|(_, f)| f.r#type == "service.lifecycle")
        .map(|(_, f)| serde_json::from_str(&f.data).unwrap())
        .collect()
}

// @spec DASH-SRV-SVC-001, DSRV-STK-018, DSRV-STK-019
#[tokio::test]
async fn a_restart_of_a_fresh_unit_stops_resets_its_group_through_the_bus_starts_with_projections_and_is_audited_as_the_dashboard()
 {
    let script = Script::new(ps_rows());
    let s = over_script(&script, Setup::default()).await;
    let r = post(s.port, "/services/cortex/restart", true, "").await;
    assert_eq!((r.status, r.text()), (200, r#"{"ok":true}"#.to_string()));
    assert_eq!(script.compose("stop", "cortex"), 1);
    assert_eq!(script.compose("up", "cortex"), 1);
    assert_eq!(s.bus.resets(), ["cortex"]);
    assert_eq!(
        lifecycle_events(&s.bus),
        [json!({"service": "cortex", "action": "restart", "by": "dashboard", "ok": true})]
    );
    let projections = s._world.data.join("projections");
    assert!(
        std::fs::read_dir(&projections).is_ok_and(|mut d| d.next().is_some()),
        "a start writes the projections under the data folder's projections"
    );
    let source = s
        .bus
        .appended()
        .iter()
        .find(|(_, f)| f.r#type == "service.lifecycle")
        .unwrap()
        .1
        .source
        .clone();
    assert_eq!(source, "dashboard");
}

// @spec DASH-SRV-SVC-002
#[tokio::test]
async fn a_fresh_mode_in_the_body_resets_every_group_of_the_unit_and_a_resume_start_resets_none() {
    let script = Script::new(ps_rows());
    let s = over_script(&script, Setup::default()).await;
    post(
        s.port,
        "/services/memory/restart",
        true,
        r#"{"mode":"fresh"}"#,
    )
    .await;
    assert_eq!(s.bus.resets(), ["memory", "memory-recall", "memory-notes"]);
    let n = s.bus.resets().len();
    post(
        s.port,
        "/services/memory/start",
        true,
        r#"{"mode":"resume"}"#,
    )
    .await;
    assert_eq!(s.bus.resets().len(), n);
}

// @spec DASH-SRV-SVC-003, DASH-SRV-CTRL-008
#[tokio::test]
async fn an_unknown_id_is_404_the_dashboard_is_no_unit_infrastructure_is_403_unless_advanced_and_nothing_is_run_or_audited()
 {
    let script = Script::new(ps_rows());
    let s = over_script(&script, Setup::default()).await;
    let before = script.calls().len();
    for path in [
        "/services/nope/start".to_string(),
        format!("/services/{}/stop", "cortex%3B%20rm%20-rf%20%2F"),
        "/services/dashboard/stop".to_string(),
        "/services/dashboard/restart".to_string(),
    ] {
        let r = post(s.port, &path, true, "").await;
        assert_eq!(r.status, 404, "{path}");
        assert_eq!(r.text(), r#"{"ok":false,"detail":"unknown service"}"#);
    }
    let infra = post(s.port, "/services/redis/stop", true, "").await;
    assert_eq!(infra.status, 403);
    let body = json_of(&infra);
    assert_eq!(body["ok"], false);
    assert!(body["detail"].as_str().unwrap().contains("--advanced"));
    assert_eq!(script.calls().len(), before, "nothing was run");
    assert_eq!(lifecycle_events(&s.bus), Vec::<Value>::new());
    let adv = Script::new(ps_rows());
    let a = over_script(
        &adv,
        Setup {
            advanced: true,
            ..Setup::default()
        },
    )
    .await;
    assert_eq!(
        post(a.port, "/services/postgres/stop", true, "")
            .await
            .status,
        200
    );
    assert_eq!(adv.compose("stop", "postgres"), 1);
}

// @spec DASH-SRV-SVC-004
#[tokio::test]
async fn a_failed_audit_publish_does_not_fail_the_request() {
    let script = Script::new(ps_rows());
    let s = over_script(&script, Setup::default()).await;
    s.bus.set_fail_append(true);
    let r = post(s.port, "/services/voice/stop", true, "").await;
    assert_eq!((r.status, r.text()), (200, r#"{"ok":true}"#.to_string()));
    assert_eq!(script.compose("stop", "voice"), 1);
}

// @spec DASH-SRV-SVC-004
#[tokio::test]
async fn a_failed_audit_publish_is_logged_as_a_warning_with_the_error_and_the_record() {
    let log_dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(log_dir.path());
    let script = Script::new(ps_rows());
    let s = over_script(
        &script,
        Setup {
            log: Some(dispatch),
            ..Setup::default()
        },
    )
    .await;
    s.bus.set_fail_append(true);
    let r = post(s.port, "/services/voice/stop", true, "").await;
    assert_eq!(r.status, 200);
    // Node awaits the audit before it answers, and so does this server: the line is written before the answer is sent.
    let warned: Vec<Value> = out
        .entries()
        .into_iter()
        .filter(|e| e["msg"] == "could not publish service.lifecycle")
        .collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert_eq!(warned[0]["level"], 40, "a warning");
    assert!(
        warned[0]["err"].as_str().is_some_and(|e| !e.is_empty()),
        "{}",
        warned[0]
    );
    assert_eq!(
        serde_json::from_str::<Value>(warned[0]["rec"].as_str().unwrap()).unwrap(),
        json!({"service": "voice", "action": "stop", "by": "dashboard", "ok": true})
    );
}

/// The stored personality, as `GET /personality` answers it.
async fn stored_personality(port: u16) -> String {
    let headers = authed();
    let refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let r = common::raw(port, "GET", "/personality", &refs, b"").await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.text()
}

fn control_events(bus: &FakeBus) -> Vec<Value> {
    bus.appended()
        .iter()
        .filter(|(_, f)| f.r#type == "control")
        .map(|(_, f)| serde_json::from_str(&f.data).unwrap())
        .collect()
}

/// Runs `POST /stack/reflect` over the fake operations to its end with `result`, and gives `last`.
async fn reflect_to_its_end(s: &Up, ops: &Arc<ActionOps>, result: StackResult) -> Value {
    let svc = s.handle.stack().unwrap().clone();
    let r = post(s.port, "/stack/reflect", true, "").await;
    assert_eq!(
        (r.status, r.text()),
        (202, r#"{"ok":true,"action":"reflect"}"#.to_string())
    );
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .expect("the reflect ran");
    ops.finish(result);
    idle(&svc).await;
    svc.snapshot_now()["last"].clone()
}

// @spec DSRV-STK-040, DASH-HOST-STACK-028, STORE-OUT-002, STORE-PROJ-006
#[tokio::test]
async fn a_reflect_that_exited_0_applies_the_outbox_on_the_servers_store_rewrites_the_projections_and_tells_cortex_to_reload()
 {
    let log_dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(log_dir.path());
    let ops = ActionOps::new(down());
    let s = over_ops(
        &ops,
        Setup {
            log: Some(dispatch),
            ..Setup::default()
        },
    )
    .await;
    let current = stored_personality(s.port).await;
    let new = format!("{current}\n## Learned\n- likes tea\n");
    let outbox = cohost_config::outbox::outbox_path(&s.root);
    cohost_config::outbox::write_personality_outbox(&current, &new, &s.root).unwrap();
    let last = reflect_to_its_end(&s, &ops, ok()).await;
    assert_eq!(last["ok"], true);
    assert_eq!(last["personality"], "applied", "{last}");
    assert_eq!(stored_personality(s.port).await, new);
    assert!(!outbox.exists(), "the outbox is gone");
    assert_eq!(
        control_events(&s.bus),
        [json!({"cmd": "reload_personality"})]
    );
    let projections = s._world.data.join("projections");
    let found: Vec<_> = std::fs::read_dir(&projections)
        .expect("the personality projections were rewritten under the data folder's projections")
        .map(Result::unwrap)
        .collect();
    assert!(!found.is_empty());
    for d in found {
        let text = std::fs::read_to_string(d.path().join("settings.json")).unwrap();
        assert!(text.contains("likes tea"), "{}", d.path().display());
    }
    let messages: Vec<String> = out
        .entries()
        .iter()
        .filter_map(|e| e["msg"].as_str().map(String::from))
        .collect();
    assert!(
        messages.contains(&"applied the reflection pass's personality block".to_string()),
        "{messages:?}"
    );

    // No outbox: nothing changes, nothing is published, nothing is logged about it.
    let before = out.entries().len();
    let last = reflect_to_its_end(&s, &ops, ok()).await;
    assert_eq!(
        (&last["ok"], &last["personality"]),
        (&json!(true), &json!("none"))
    );
    assert_eq!(stored_personality(s.port).await, new);
    assert_eq!(control_events(&s.bus).len(), 1);
    assert!(
        out.entries()[before..]
            .iter()
            .all(|e| e["level"].as_u64().is_some_and(|l| l < 40)),
        "{:?}",
        &out.entries()[before..]
    );

    // An outbox written against another personality is kept, with its message at `warn`; `ok` stays true.
    cohost_config::outbox::write_personality_outbox("not what is stored", "other text", &s.root)
        .unwrap();
    let before = out.entries().len();
    let last = reflect_to_its_end(&s, &ops, ok()).await;
    assert_eq!(
        (&last["ok"], &last["personality"]),
        (&json!(true), &json!("kept"))
    );
    assert_eq!(stored_personality(s.port).await, new);
    assert!(outbox.exists(), "the outbox is kept");
    assert_eq!(control_events(&s.bus).len(), 1, "nothing is published");
    let warns: Vec<Value> = out.entries()[before..]
        .iter()
        .filter(|e| e["level"] == 40)
        .cloned()
        .collect();
    assert_eq!(warns.len(), 1, "{warns:?}");

    // A reflect that fails reads and changes no outbox.
    let last = reflect_to_its_end(
        &s,
        &ops,
        StackResult {
            ok: false,
            detail: Some("exit 1".into()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(
        last,
        json!({"kind": "reflect", "ok": false, "detail": "exit 1", "finishedAt": last["finishedAt"]})
    );
    assert!(outbox.exists());
}

// @spec DSRV-STK-040
#[tokio::test]
async fn a_failed_reload_publish_after_an_applied_block_is_a_warning_and_the_block_stays_applied() {
    let log_dir = tempfile::tempdir().unwrap();
    let (dispatch, out) = common::logged(log_dir.path());
    let ops = ActionOps::new(down());
    let s = over_ops(
        &ops,
        Setup {
            log: Some(dispatch),
            ..Setup::default()
        },
    )
    .await;
    let current = stored_personality(s.port).await;
    cohost_config::outbox::write_personality_outbox(&current, "a new personality", &s.root)
        .unwrap();
    s.bus.set_fail_append(true);
    let last = reflect_to_its_end(&s, &ops, ok()).await;
    assert_eq!(
        (&last["ok"], &last["personality"]),
        (&json!(true), &json!("applied"))
    );
    assert_eq!(stored_personality(s.port).await, "a new personality");
    let warned: Vec<Value> = out
        .entries()
        .into_iter()
        .filter(|e| {
            e["msg"] == "could not publish control reload_personality after the reflection pass"
        })
        .collect();
    assert_eq!(warned.len(), 1, "{:?}", out.entries());
    assert_eq!(warned[0]["level"], 40);
    assert!(warned[0]["err"].as_str().is_some_and(|e| !e.is_empty()));
}

// @spec DSRV-STK-039, CTRL-STACK-061
#[tokio::test]
async fn a_reembed_and_a_reflect_over_the_real_controller_run_the_one_shot_of_their_name_after_the_projections()
 {
    let script = Script::new(ps_rows());
    let s = over_script(&script, Setup::default()).await;
    let svc = s.handle.stack().unwrap().clone();
    for kind in ["reembed", "reflect"] {
        // The credentials re-delivery that follows an action's end holds the slot for a moment: the request is sent once it is free.
        let r = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let r = post(s.port, &format!("/stack/{kind}"), true, "").await;
                if r.status != 409 {
                    return r;
                }
                assert!(r.text().contains("busy: deliver"), "{}", r.text());
                s.handle.redeliverer().expect("a stack").idle().await;
            }
        })
        .await
        .expect("the slot was freed");
        assert_eq!(
            (r.status, r.text()),
            (202, format!(r#"{{"ok":true,"action":"{kind}"}}"#))
        );
        until_snapshot(&svc, |v| v["last"]["kind"] == kind).await;
        let last = svc.snapshot_now()["last"].clone();
        assert_eq!(last["ok"], true, "{last}");
        let runs: Vec<Argv> = script
            .calls()
            .into_iter()
            .filter(|(_, a)| {
                a.iter().any(|x| x == "run") && a.last().map(String::as_str) == Some(kind)
            })
            .collect();
        assert_eq!(runs.len(), 1, "{kind}: {:?}", script.calls());
        let args = &runs[0].1;
        let at = args.iter().position(|x| x == "run").unwrap();
        assert_eq!(args[at..at + 4], ["run", "-d", "--rm", "--name"]);
        assert!(
            args.windows(2).any(|w| w == ["--profile", "maintenance"]),
            "{args:?}"
        );
        assert_eq!(
            last.get("personality").cloned(),
            (kind == "reflect").then(|| json!("none")),
            "{last}"
        );
    }
    assert!(
        std::fs::read_dir(s._world.data.join("projections")).is_ok_and(|mut d| d.next().is_some()),
        "a one-shot writes the projections under the data folder's projections"
    );
    assert!(
        s._world.data.join("memory").is_dir(),
        "created before the reflect"
    );
    assert_eq!(
        control_events(&s.bus),
        Vec::<Value>::new(),
        "neither publishes a bus event"
    );
}

// @spec DASH-HOST-STACK-002, DASH-HOST-STACK-006, DASH-HOST-STACK-007
#[tokio::test]
async fn a_stop_all_over_the_real_controller_runs_compose_stop_and_ends_with_last_and_the_status_it_reads_is_the_current_one()
 {
    let script = Script::new(ps_rows());
    let s = over_script(&script, Setup::default()).await;
    let svc = s.handle.stack().unwrap().clone();
    let r = post(s.port, "/stack/stop", true, "").await;
    assert_eq!(
        (r.status, r.text()),
        (202, r#"{"ok":true,"action":"stop"}"#.to_string())
    );
    until_snapshot(&svc, |v| v["last"]["kind"] == "stop").await;
    let last = svc.snapshot_now()["last"].clone();
    assert_eq!(last["ok"], true, "{last}");
    assert!(
        script
            .calls()
            .iter()
            .any(|(_, a)| a.iter().any(|x| x == "stop")
                && a.len() > 3
                && a.iter().any(|x| x == "compose"))
    );
}

// @spec DASH-HOST-STACK-006, DSRV-STK-018, DSRV-STK-020
#[tokio::test]
async fn a_restart_all_over_the_real_controller_restarts_each_running_application_unit_through_the_service_controller_and_audits_each()
 {
    let script = Script::new(ps_rows());
    let s = over_script(&script, Setup::default()).await;
    let svc = s.handle.stack().unwrap().clone();
    let r = post(s.port, "/stack/restart", true, "").await;
    assert_eq!(r.status, 202);
    until_snapshot(&svc, |v| v["last"]["kind"] == "restart").await;
    let last = svc.snapshot_now()["last"].clone();
    assert_eq!(last["ok"], true, "{last}");
    assert!(
        script.compose("up", "cortex") + script.compose("restart", "cortex") >= 1,
        "{:?}",
        script.calls()
    );
    let events = lifecycle_events(&s.bus);
    assert!(
        events
            .iter()
            .any(|e| e["service"] == "cortex" && e["by"] == "dashboard"),
        "{events:?}"
    );
    assert!(events.iter().all(|e| e["action"] == "restart"));
}

// @spec DSRV-STK-023, DASH-HOST-FEED-013, DASH-HOST-FEED-014, DASH-HOST-FEED-017, DASH-HOST-HELPER-009
#[tokio::test]
async fn a_launch_on_a_started_server_reaches_a_page_as_an_empty_reset_then_stack_progress_and_a_page_that_joins_gets_both_after_the_stack()
 {
    use cohost_dashboard::feed::{Outbox, QUEUE_CAP};
    let ops = ActionOps::new(up());
    let s = over_ops(&ops, Setup::default()).await;
    let feed = s.handle.feed();
    let first = Outbox::new(QUEUE_CAP);
    feed.connect(false, first.clone()).expect("the feed runs");
    let kinds = |texts: Vec<String>| -> Vec<String> {
        texts
            .iter()
            .map(|t| {
                let v: Value = serde_json::from_str(t).unwrap();
                match v["type"].as_str().unwrap() {
                    "stack-log" if v["reset"] == true => format!("reset {}", v["seq"]),
                    k => k.to_string(),
                }
            })
            .collect()
    };
    assert_eq!(
        kinds(first.drain()),
        ["services", "stack", "helpers"],
        "no record, no progress and no log"
    );
    let r = post(s.port, "/stack/launch", true, "").await;
    assert_eq!(r.status, 202);
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .unwrap();
    let sent = kinds(first.drain());
    let at = |k: &str| {
        sent.iter()
            .position(|x| x == k)
            .unwrap_or_else(|| panic!("{k} in {sent:?}"))
    };
    assert!(
        at("reset 0") < at("stack-progress"),
        "the empty snapshot comes before the first stack-progress: {sent:?}"
    );
    let late = Outbox::new(QUEUE_CAP);
    feed.connect(false, late.clone()).expect("the feed runs");
    assert_eq!(
        kinds(late.drain()),
        ["services", "stack", "helpers", "stack-progress", "reset 0"]
    );
    let lan = Outbox::new(QUEUE_CAP);
    feed.connect(true, lan.clone()).expect("the feed runs");
    assert_eq!(
        kinds(lan.drain()),
        ["services", "stack"],
        "a redacted page gets neither, and no host helpers (DASH-HOST-HELPER-009)"
    );
    ops.finish(ok());
    let svc = s.handle.stack().unwrap().clone();
    idle(&svc).await;
}

// @spec DASH-HOST-HELPER-003
#[tokio::test]
async fn a_helper_start_takes_neither_the_action_slot_nor_the_lifecycle_lock_and_runs_while_a_stack_action_runs()
 {
    let ops = ActionOps::new(up());
    let runner = common::fake_helper::FakeRunner::new();
    let bin = bin_with(&["cohost-desktop-audio"]);
    let helpers = cohost_dashboard::helpers::HelpersConfig::with_runner(Arc::new(
        common::fake_helper::Runner(runner.clone()),
    ))
    .at(Some(bin.path().join("cohost-desktop-audio")));
    let s = over_ops(
        &ops,
        Setup {
            helpers: Some(helpers),
            ..Setup::default()
        },
    )
    .await;
    // A launch that holds the slot and the lifecycle lock until the test ends it.
    assert_eq!(post(s.port, "/stack/launch", true, "").await.status, 202);
    tokio::time::timeout(Duration::from_secs(30), ops.entered.notified())
        .await
        .expect("the launch runs");
    let svc = s.handle.stack().unwrap().clone();
    assert_eq!(svc.busy_kind().as_deref(), Some("launch"));
    let started = post(s.port, "/helpers/desktop-audio/start", true, "").await;
    assert_eq!(started.status, 200, "{}", started.text());
    assert_eq!(runner.starts(), 1);
    assert_eq!(
        svc.busy_kind().as_deref(),
        Some("launch"),
        "the slot is the launch's still"
    );
    assert_eq!(svc.snapshot_now()["action"]["kind"], "launch");
    let stopped = post(s.port, "/helpers/desktop-audio/stop", true, "").await;
    assert_eq!(stopped.status, 200, "{}", stopped.text());
    // And a stack action is not refused for a running helper.
    assert_eq!(
        post(s.port, "/helpers/desktop-audio/start", true, "")
            .await
            .status,
        200
    );
    ops.finish(ok());
    idle(&svc).await;
    assert_eq!(post(s.port, "/stack/restart", true, "").await.status, 202);
}
