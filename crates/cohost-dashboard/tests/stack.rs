//! The stack service: the probe, the snapshot, the derivation, the action slot and the seams it fills (the feed's stack interface,
//! the config host), over scripted statuses and a scripted executor. Ported from `services/dashboard/test/{stack,stack-derived,
//! stack-lock,stack-progress,stack-rebuild,settings}.test.ts` (DASH-HOST-STACK-001, -003, -007, -009, -010, -016, -018,
//! DASH-SRV-FEED-008, DASH-SRV-CTRL-005, DSRV-FEED-004, -005, DSRV-RTE-075, -076, DSRV-STK-001 to -013).
//!
//! No test here runs a program: every status comes from a fake `StackOps` or a scripted `Exec`, the real executor is built only in
//! the refusal's tests and is never given a probe, and no test starts the server with `StackConfig::process`.
mod common;
use cohost_control::compose::{
    OPTIONAL_SERVICES, ServiceDerivation, StackReader, derive_optional_services,
};
use cohost_control::controller::{ActionOptions, ControlResult, LifecycleAction, RuntimeResult};
use cohost_control::exec::{Exec, ExecError, ExecOptions, ExecOutput};
use cohost_control::lock::{Acquire, LifecycleLock, LockOptions};
use cohost_control::stack::{ContainerStatus, DockerState, StackResult, StackStatus};
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::avatar::{AvatarHost, AvatarModels};
use cohost_dashboard::bus::{BoxFut, BusPort};
use cohost_dashboard::config::{ConfigHost, Outcome};
use cohost_dashboard::feed::{BusReach, FeedConfig, StackSource};
use cohost_dashboard::listeners::Timeouts;
use cohost_dashboard::locations::Surroundings;
use cohost_dashboard::stack::{
    Derive, LoopGuard, NOT_PROBED, Read, Refusal, Sleep, StackConfig, StackOps, StackService,
    StackServiceOptions, StoreStackReader, derivation_over, is_test_harness, lossy_env,
    read_settings, refuse_outside_temp, settings_from, stack_refusal,
};
use cohost_dashboard::{Handle, Log, Options, StartError, start};
use cohost_store::error::StoreError;
use cohost_store::store::{Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use common::fake_bus::FakeBus;
use common::free_port;
use futures_util::FutureExt;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

// ------------------------------------------------------------------------------------------------------------------ fixtures

fn container(service: &str, status: &str) -> ContainerStatus {
    ContainerStatus {
        service: service.into(),
        status: status.into(),
        ..Default::default()
    }
}

fn healthy(service: &str) -> ContainerStatus {
    ContainerStatus {
        health: Some("healthy".into()),
        ..container(service, "running")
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
    status(vec![healthy("redis"), container("cortex", "running")])
}

/// A `StackOps` whose answer the test sets; with `hold`, a read parks until the test releases it.
struct FakeOps {
    answer: Mutex<StackStatus>,
    calls: Mutex<Vec<&'static str>>,
    hold: AtomicBool,
    entered: Notify,
    release: Notify,
}

impl FakeOps {
    fn new(initial: StackStatus) -> Arc<FakeOps> {
        Arc::new(FakeOps {
            answer: Mutex::new(initial),
            calls: Mutex::new(Vec::new()),
            hold: AtomicBool::new(false),
            entered: Notify::new(),
            release: Notify::new(),
        })
    }
    fn set(&self, s: StackStatus) {
        *self.answer.lock().unwrap() = s;
    }
    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }
    async fn read(&self, name: &'static str) -> StackStatus {
        self.calls.lock().unwrap().push(name);
        if self.hold.load(Ordering::SeqCst) {
            self.entered.notify_one();
            self.release.notified().await;
        }
        self.answer.lock().unwrap().clone()
    }
}

impl StackOps for FakeOps {
    fn status(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(self.read("status"))
    }
    fn status_with_restarts(&self) -> BoxFut<'_, StackStatus> {
        Box::pin(self.read("statusWithRestarts"))
    }
    fn launch(&self) -> BoxFut<'_, StackResult> {
        unreachable!("this fake runs no action")
    }
    fn rebuild(&self) -> BoxFut<'_, StackResult> {
        unreachable!("this fake runs no action")
    }
    fn stop_all(&self) -> BoxFut<'_, StackResult> {
        unreachable!("this fake runs no action")
    }
    fn restart_all(&self) -> BoxFut<'_, StackResult> {
        unreachable!("this fake runs no action")
    }
    fn consolidate(&self) -> BoxFut<'_, RuntimeResult> {
        unreachable!("this fake runs no action")
    }
    fn reembed(&self) -> BoxFut<'_, RuntimeResult> {
        unreachable!("this fake runs no action")
    }
    fn reflect(&self) -> BoxFut<'_, RuntimeResult> {
        unreachable!("this fake runs no action")
    }
    fn lifecycle(
        &self,
        _action: LifecycleAction,
        _id: &str,
        _opts: ActionOptions,
    ) -> BoxFut<'_, ControlResult> {
        unreachable!("this fake runs no action")
    }
}

fn bus_cell() -> Arc<Mutex<BusReach>> {
    Arc::new(Mutex::new(BusReach::Connected))
}

fn options(bus: &Arc<Mutex<BusReach>>) -> StackServiceOptions {
    let bus = bus.clone();
    StackServiceOptions {
        bus: Arc::new(move || *bus.lock().unwrap()),
        lock: None,
        pid: Some(4242),
        derive: None,
        probe: Duration::from_millis(5000),
        now: None,
    }
}

fn service(initial: StackStatus) -> (Arc<StackService>, Arc<FakeOps>, Arc<Mutex<BusReach>>) {
    let bus = bus_cell();
    let svc = StackService::new(options(&bus));
    let ops = FakeOps::new(initial);
    svc.attach(ops.clone());
    (svc, ops, bus)
}

fn pushes(svc: &StackService) -> Arc<Mutex<Vec<Value>>> {
    let seen: Arc<Mutex<Vec<Value>>> = Default::default();
    let s = seen.clone();
    svc.on_change(Arc::new(move |v| s.lock().unwrap().push(v.clone())));
    seen
}

async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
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

fn services_of(v: &Value) -> Vec<Value> {
    v["services"].as_array().unwrap().clone()
}

// ------------------------------------------------------------------------------------------------------------------ the snapshot

// @spec DASH-HOST-STACK-001
#[tokio::test]
async fn before_any_probe_the_snapshot_says_docker_is_unavailable_and_nothing_has_run() {
    let (svc, _ops, _bus) = service(up());
    let s = svc.snapshot_now();
    assert_eq!(s["state"], "docker-unavailable");
    assert_eq!(s["docker"], json!({"ok": false, "detail": NOT_PROBED}));
    assert_eq!(
        (&s["bus"], &s["action"], &s["last"], &s["services"]),
        (&json!("connected"), &Value::Null, &Value::Null, &json!([]))
    );
    let names: Vec<&String> = s.as_object().unwrap().keys().collect();
    assert_eq!(
        names,
        [
            "state", "docker", "bus", "action", "last", "services", "version"
        ],
        "no derived member without a derivation, and the members in Node's order"
    );
}

// @spec DASH-HOST-STACK-001
#[tokio::test]
async fn after_a_probe_the_snapshot_carries_the_derived_state_and_each_container_sorted_by_service_with_no_exit_code_on_a_long_running_one()
 {
    let (svc, ops, bus) = service(status(vec![
        ContainerStatus {
            exit_code: Some(1),
            ..container("voice", "exited")
        },
        healthy("cortex"),
    ]));
    *bus.lock().unwrap() = BusReach::Unreachable;
    svc.probe().await;
    let s = svc.snapshot_now();
    assert_eq!(s["state"], "degraded", "voice is long-running and exited");
    assert_eq!(s["bus"], "unreachable");
    assert_eq!(
        s["services"],
        json!([{"service": "cortex", "status": "running", "health": "healthy"}, {"service": "voice", "status": "exited"}])
    );
    assert_eq!(
        ops.calls(),
        ["statusWithRestarts"],
        "the probe reads the restart counts too"
    );
}

// @spec DASH-HOST-STACK-001, DASH-HOST-STACK-027
#[tokio::test]
async fn a_one_shot_container_carries_one_shot_and_its_exit_code_once_it_has_exited() {
    let exited = |name: &str, code| ContainerStatus {
        exit_code: Some(code),
        ..container(name, "exited")
    };
    let (svc, _ops, _bus) = service(status(vec![
        exited("models", 0),
        exited("reembed", 3),
        exited("reflect", 0),
        container("consolidate", "running"),
        container("cortex", "running"),
    ]));
    svc.probe().await;
    assert_eq!(
        svc.snapshot_now()["services"],
        json!([
            {"service": "consolidate", "status": "running", "oneShot": true},
            {"service": "cortex", "status": "running"},
            {"service": "models", "status": "exited", "oneShot": true, "exitCode": 0},
            {"service": "reembed", "status": "exited", "oneShot": true, "exitCode": 3},
            {"service": "reflect", "status": "exited", "oneShot": true, "exitCode": 0},
        ])
    );
}

// @spec DASH-HOST-STACK-010
#[tokio::test]
async fn the_snapshot_carries_each_containers_restart_count_and_isolation_overrides_empty_for_none_and_absent_where_unread()
 {
    let with = |service: &str, overrides: Option<&[(&str, &str)]>| ContainerStatus {
        restart_count: Some(0),
        overrides: overrides.map(|o| {
            o.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        }),
        ..container(service, "running")
    };
    let (svc, _ops, _bus) = service(status(vec![
        with("avatar", Some(&[("AVATAR_DRIVER", "null")])),
        with("cortex", Some(&[])),
        container("redis", "running"),
    ]));
    svc.probe().await;
    let s = services_of(&svc.snapshot_now());
    assert_eq!(s[0]["overrides"], json!({"AVATAR_DRIVER": "null"}));
    assert_eq!(s[1]["overrides"], json!({}));
    assert!(s[2].get("overrides").is_none());
    assert_eq!(
        s[0].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["service", "status", "restartCount", "overrides"]
    );
}

// @spec DASH-SRV-FEED-008
#[tokio::test]
async fn a_change_is_told_when_the_state_a_container_or_the_bus_changes_and_not_for_identical_probes_or_a_reordered_list()
 {
    let (svc, ops, bus) = service(up());
    let seen = pushes(&svc);
    svc.probe().await;
    assert_eq!(seen.lock().unwrap().len(), 1);
    svc.probe().await;
    let mut reversed = up();
    reversed.services.reverse();
    ops.set(reversed);
    svc.probe().await;
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "the same snapshot is told once"
    );
    let mut unhealthy = healthy("redis");
    unhealthy.health = Some("unhealthy".into());
    ops.set(status(vec![unhealthy, container("cortex", "running")]));
    svc.probe().await;
    assert_eq!(seen.lock().unwrap().len(), 2);
    *bus.lock().unwrap() = BusReach::Unreachable;
    svc.refresh();
    assert_eq!(seen.lock().unwrap().len(), 3);
    svc.refresh();
    assert_eq!(seen.lock().unwrap().len(), 3);
}

// @spec DASH-SRV-FEED-008
#[tokio::test]
async fn a_one_shots_new_exit_code_is_told() {
    let exited = |code| {
        status(vec![ContainerStatus {
            exit_code: Some(code),
            ..container("models", "exited")
        }])
    };
    let (svc, ops, _bus) = service(exited(0));
    let seen = pushes(&svc);
    svc.probe().await;
    ops.set(exited(1));
    svc.probe().await;
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1]["services"][0]["exitCode"], 1);
}

// @spec DASH-SRV-FEED-008
#[tokio::test]
async fn a_listener_that_is_removed_hears_nothing_more() {
    let (svc, ops, _bus) = service(up());
    let n = Arc::new(AtomicUsize::new(0));
    let c = n.clone();
    let id = svc.on_change(Arc::new(move |_| {
        c.fetch_add(1, Ordering::SeqCst);
    }));
    svc.probe().await;
    svc.off_change(id);
    ops.set(status(vec![]));
    svc.probe().await;
    assert_eq!(n.load(Ordering::SeqCst), 1);
}

// ------------------------------------------------------------------------------------------------------------------ the probe

// @spec DASH-HOST-STACK-007
#[tokio::test(start_paused = true)]
async fn the_probe_runs_at_startup_and_every_5000_ms_and_never_two_at_once() {
    let (svc, ops, _bus) = service(up());
    ops.hold.store(true, Ordering::SeqCst);
    svc.start();
    ops.entered.notified().await; // the first probe is in flight, parked in the controller
    for _ in 0..2 {
        tokio::time::advance(Duration::from_millis(5000)).await;
        settle().await;
    }
    assert_eq!(
        ops.calls().len(),
        1,
        "a tick while a probe is in flight starts nothing"
    );
    ops.release.notify_one();
    settle().await;
    tokio::time::advance(Duration::from_millis(5000)).await;
    ops.entered.notified().await;
    assert_eq!(
        ops.calls().len(),
        2,
        "the next tick of the 5000 ms grid probes again"
    );
    ops.release.notify_one();
    settle().await;
    svc.stop().await;
    tokio::time::advance(Duration::from_millis(20_000)).await;
    settle().await;
    assert_eq!(ops.calls().len(), 2, "a stopped service probes no more");
}

// @spec DASH-HOST-STACK-007
#[tokio::test]
async fn a_service_with_no_controller_probes_nothing_and_reports_as_before_a_probe() {
    let svc = StackService::new(options(&bus_cell()));
    svc.probe().await;
    assert_eq!(svc.snapshot_now()["docker"]["detail"], NOT_PROBED);
}

// ------------------------------------------------------------------------------------------------------------------ restart counts

fn counted(id: &str, count: Option<u64>) -> StackStatus {
    status(vec![ContainerStatus {
        id: Some(id.into()),
        restart_count: count,
        ..container("memory", "running")
    }])
}

fn count(svc: &StackService) -> Option<u64> {
    svc.snapshot_now()["services"][0]["restartCount"].as_u64()
}

// @spec DASH-HOST-STACK-016
#[tokio::test]
async fn a_status_without_counts_keeps_each_containers_last_count_while_its_id_is_unchanged_a_count_never_drops_and_a_gone_container_leaves_none()
 {
    let (svc, ops, _bus) = service(counted("a1", Some(2)));
    svc.probe().await;
    assert_eq!(count(&svc), Some(2));
    ops.set(counted("a1", None));
    svc.probe().await;
    assert_eq!(count(&svc), Some(2));
    ops.set(counted("a1", Some(1)));
    svc.probe().await;
    assert_eq!(count(&svc), Some(2));
    ops.set(counted("b2", None));
    svc.probe().await;
    assert_eq!(count(&svc), None, "a recreated container starts afresh");
    ops.set(status(vec![]));
    svc.probe().await;
    ops.set(counted("a1", None));
    svc.probe().await;
    assert_eq!(
        count(&svc),
        None,
        "the count of a1 was dropped when a1 was missing from a status"
    );
}

// @spec DASH-HOST-STACK-016
#[tokio::test]
async fn a_failed_status_read_keeps_the_restart_counts() {
    let (svc, ops, _bus) = service(counted("a1", Some(2)));
    svc.probe().await;
    ops.set(StackStatus {
        docker: DockerState {
            ok: false,
            detail: Some("daemon gone".into()),
        },
        services: vec![],
    });
    svc.probe().await;
    assert_eq!(
        svc.snapshot_now()["docker"],
        json!({"ok": false, "detail": "daemon gone"})
    );
    ops.set(counted("a1", None));
    svc.probe().await;
    assert_eq!(count(&svc), Some(2));
}

// ------------------------------------------------------------------------------------------------------------------ the derivation

const ORDER: [&str; 7] = [
    "eyes",
    "ears",
    "mouth",
    "connector-discord",
    "tts-pocket",
    "stt-nemotron",
    "stt-kyutai",
];

fn open_store(dir: &Path) -> Arc<Mutex<Store>> {
    common::open_store_seeded(dir, None, true)
}

fn derive_counting(n: &Arc<AtomicUsize>, on: &Arc<AtomicBool>) -> Derive {
    let (n, on) = (n.clone(), on.clone());
    Arc::new(move || {
        n.fetch_add(1, Ordering::SeqCst);
        let eyes = on.load(Ordering::SeqCst);
        Box::pin(async move {
            Some(vec![ServiceDerivation {
                service: "eyes",
                on: eyes,
                reason: (!eyes).then(|| "vision.enabled is false".to_string()),
            }])
        })
    })
}

// @spec DASH-HOST-STACK-018
#[tokio::test]
async fn the_snapshot_carries_derived_for_the_seven_optional_services_in_order_from_one_store_read_per_probe()
 {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let reads = Arc::new(AtomicUsize::new(0));
    let (r, s) = (reads.clone(), store.clone());
    let derive = derivation_over(Arc::new(move || {
        r.fetch_add(1, Ordering::SeqCst);
        s.lock().unwrap().stack_read()
    }));
    let bus = bus_cell();
    let mut o = options(&bus);
    o.derive = Some(derive);
    let svc = StackService::new(o);
    svc.attach(FakeOps::new(up()));
    svc.probe().await;
    assert_eq!(
        reads.load(Ordering::SeqCst),
        1,
        "one read of the store for the probe"
    );
    let derived = svc.snapshot_now()["derived"].as_array().unwrap().clone();
    assert_eq!(
        derived
            .iter()
            .map(|d| d["service"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ORDER
    );
    let expected: Vec<Value> =
        derive_optional_services(&store.lock().unwrap().stack_read().unwrap())
            .iter()
            .map(|d| match &d.reason {
                Some(r) => json!({"service": d.service, "on": d.on, "reason": r}),
                None => json!({"service": d.service, "on": d.on}),
            })
            .collect();
    assert_eq!(derived, expected);
    for d in &derived {
        assert_eq!(
            d.get("reason").is_some(),
            d["on"] == false,
            "{d}: a reason exactly when off"
        );
    }
    assert_eq!(OPTIONAL_SERVICES.len(), ORDER.len());
    svc.probe().await;
    assert_eq!(
        reads.load(Ordering::SeqCst),
        2,
        "and again after the next probe"
    );
}

// @spec DASH-HOST-STACK-018
#[tokio::test]
async fn while_the_store_cannot_be_read_the_snapshot_carries_no_derived() {
    let bus = bus_cell();
    let mut o = options(&bus);
    o.derive = Some(derivation_over(Arc::new(|| {
        Err(StoreError::new(
            "invalid",
            "the stored settings fail the schema",
        ))
    })));
    let svc = StackService::new(o);
    svc.attach(FakeOps::new(up()));
    svc.probe().await;
    assert!(svc.snapshot_now().get("derived").is_none());
}

// @spec DASH-HOST-STACK-018
#[tokio::test]
async fn a_busy_store_keeps_the_last_derivation_and_a_store_that_cannot_be_used_drops_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let fail: Arc<Mutex<Option<StoreError>>> = Default::default();
    let (f, s) = (fail.clone(), store.clone());
    let bus = bus_cell();
    let mut o = options(&bus);
    o.derive = Some(derivation_over(Arc::new(move || {
        match f.lock().unwrap().clone() {
            Some(e) => Err(e),
            None => s.lock().unwrap().stack_read(),
        }
    })));
    let svc = StackService::new(o);
    svc.attach(FakeOps::new(up()));
    svc.probe().await;
    let good = svc.snapshot_now()["derived"].clone();
    assert!(good.is_array());
    *fail.lock().unwrap() = Some(StoreError::new("busy", "the settings store is busy"));
    svc.probe().await;
    assert_eq!(
        svc.snapshot_now()["derived"],
        good,
        "kept under a busy store"
    );
    let mut locked = StoreError::new("sqlite", "database is locked");
    locked.sqlite_code = Some(5);
    *fail.lock().unwrap() = Some(locked);
    svc.probe().await;
    assert_eq!(
        svc.snapshot_now()["derived"],
        good,
        "kept under SQLite's SQLITE_BUSY"
    );
    *fail.lock().unwrap() = Some(StoreError::new(
        "invalid",
        "the stored settings fail the schema",
    ));
    svc.probe().await;
    assert!(
        svc.snapshot_now().get("derived").is_none(),
        "dropped when the store cannot be used"
    );
    *fail.lock().unwrap() = None;
    svc.probe().await;
    *fail.lock().unwrap() = Some(StoreError::new("io", "disk I/O error"));
    svc.probe().await;
    assert!(
        svc.snapshot_now().get("derived").is_none(),
        "any other failure drops it too"
    );
}

// @spec DASH-HOST-STACK-018, DASH-SRV-FEED-008
#[tokio::test]
async fn a_change_of_the_derivation_is_told_and_the_same_derivation_tells_nothing() {
    let (n, on) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let bus = bus_cell();
    let mut o = options(&bus);
    o.derive = Some(derive_counting(&n, &on));
    let svc = StackService::new(o);
    svc.attach(FakeOps::new(up()));
    svc.probe().await;
    let seen = pushes(&svc);
    svc.rederive().await;
    assert_eq!(
        seen.lock().unwrap().len(),
        0,
        "nothing changed, nothing told"
    );
    on.store(true, Ordering::SeqCst);
    svc.rederive().await;
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0]["derived"][0],
        json!({"service": "eyes", "on": true})
    );
}

// ------------------------------------------------------------------------------------------------------------------ the reads of the store

// @spec DSRV-STK-003
#[test]
fn the_stack_settings_come_from_the_open_store_defaults_when_it_cannot_be_used_and_the_failure_when_it_is_busy()
 {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let read = store.lock().unwrap().stack_read();
    let got = settings_from(read)
        .unwrap()
        .expect("the store's stack section");
    assert_eq!(
        got.docker_bin,
        cohost_control::compose::STACK_DEFAULTS.docker_bin
    );
    assert_eq!(
        settings_from(Err(StoreError::new(
            "invalid",
            "the stored settings fail the schema"
        ))),
        Ok(None),
        "unusable: the defaults apply"
    );
    assert_eq!(
        settings_from(Err(StoreError::new("io", "cannot open"))),
        Ok(None)
    );
    let busy = settings_from(Err(StoreError::new("busy", "the settings store is busy")));
    assert_eq!(busy, Err("the settings store is busy".to_string()));
}

// @spec DSRV-STK-003
#[tokio::test]
async fn the_reader_over_the_open_store_answers_what_the_store_holds() {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let reader = StoreStackReader::new(store.clone());
    let first = reader.read().await.unwrap().unwrap();
    store
        .lock()
        .unwrap()
        .set_key("stack.gpu", &json!("off"), &WriteOptions::default())
        .unwrap();
    let second = reader.read().await.unwrap().unwrap();
    assert_ne!(first.gpu, second.gpu);
    assert_eq!(second.gpu, cohost_control::compose::Gpu::Off);
}

/// A source of reads that answers from a script, and a sleep that records its waits and returns at once.
type Scripted = (Read, Arc<Mutex<usize>>, Sleep, Arc<Mutex<Vec<u64>>>);

fn scripted(answers: Vec<Result<(), StoreError>>) -> Scripted {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let good = store.lock().unwrap().stack_read().unwrap();
    drop(store);
    let script = Arc::new(Mutex::new(answers.into_iter()));
    let reads = Arc::new(Mutex::new(0usize));
    let r = reads.clone();
    let read: Read = Arc::new(move || {
        *r.lock().unwrap() += 1;
        match script
            .lock()
            .unwrap()
            .next()
            .expect("a read the script has no answer for")
        {
            Ok(()) => Ok(good.clone()),
            Err(e) => Err(e),
        }
    });
    let waits: Arc<Mutex<Vec<u64>>> = Default::default();
    let w = waits.clone();
    let sleep: Sleep = Arc::new(move |d| {
        w.lock().unwrap().push(d.as_millis() as u64);
        Box::pin(async {})
    });
    (read, reads, sleep, waits)
}

fn busy_error() -> StoreError {
    StoreError::new("busy", "the settings store is busy")
}

fn sqlite_error(code: i32) -> StoreError {
    let mut e = StoreError::new("sqlite", "database is locked");
    e.sqlite_code = Some(code);
    e
}

// @spec DSRV-STK-008
#[tokio::test]
async fn a_busy_store_is_tried_four_times_with_waits_of_100_200_and_300_ms_and_then_the_failure_is_answered()
 {
    let (read, reads, sleep, waits) = scripted(vec![Err(busy_error()); 4]);
    let got = read_settings(read, &sleep).await;
    assert_eq!(got, Err("the settings store is busy".to_string()));
    assert_eq!(*reads.lock().unwrap(), 4);
    assert_eq!(*waits.lock().unwrap(), vec![100, 200, 300]);
}

// @spec DSRV-STK-008
#[tokio::test]
async fn a_read_that_succeeds_after_a_busy_one_answers_the_settings_and_stops_waiting() {
    let (read, reads, sleep, waits) =
        scripted(vec![Err(busy_error()), Err(sqlite_error(5)), Ok(())]);
    let got = read_settings(read, &sleep).await;
    assert!(matches!(got, Ok(Some(_))), "{got:?}");
    assert_eq!(*reads.lock().unwrap(), 3);
    assert_eq!(*waits.lock().unwrap(), vec![100, 200]);
}

// @spec DSRV-STK-003, DSRV-STK-008
#[tokio::test]
async fn sqlite_locked_and_its_extended_codes_are_transient_like_busy_and_any_other_failure_takes_the_defaults_at_once()
 {
    for code in [5, 6, 261, 262, 517] {
        let (read, reads, sleep, waits) = scripted(vec![Err(sqlite_error(code)), Ok(())]);
        assert!(
            matches!(read_settings(read, &sleep).await, Ok(Some(_))),
            "{code}"
        );
        assert_eq!(
            (*reads.lock().unwrap(), waits.lock().unwrap().clone()),
            (2, vec![100]),
            "{code}"
        );
    }
    assert_eq!(
        settings_from(Err(sqlite_error(6))),
        Err("database is locked".to_string())
    );
    for e in [
        sqlite_error(10),
        StoreError::new("invalid", "bad"),
        StoreError::new("io", "x"),
    ] {
        let (read, reads, sleep, waits) = scripted(vec![Err(e)]);
        assert_eq!(read_settings(read, &sleep).await, Ok(None));
        assert_eq!(
            (*reads.lock().unwrap(), waits.lock().unwrap().len()),
            (1, 0)
        );
    }
}

// ------------------------------------------------------------------------------------------------------------------ the running units

fn running_units_of(svc: &StackService) -> Vec<String> {
    svc.running_units()
}

// @spec DSRV-FEED-005
#[tokio::test]
async fn the_running_units_are_the_services_the_latest_status_shows_running_and_none_when_docker_is_unavailable()
 {
    let (svc, ops, _bus) = service(status(vec![
        container("cortex", "running"),
        container("voice", "exited"),
        healthy("redis"),
    ]));
    assert_eq!(
        running_units_of(&svc),
        Vec::<String>::new(),
        "before a probe"
    );
    svc.probe().await;
    assert_eq!(running_units_of(&svc), ["cortex", "redis"]);
    ops.set(StackStatus {
        docker: DockerState {
            ok: false,
            detail: Some("no docker".into()),
        },
        services: vec![container("cortex", "running")],
    });
    svc.probe().await;
    assert_eq!(running_units_of(&svc), Vec::<String>::new());
}

fn overridden(service: &str, status: &str, overrides: Option<&[(&str, &str)]>) -> ContainerStatus {
    ContainerStatus {
        overrides: overrides.map(|o| {
            o.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        }),
        ..container(service, status)
    }
}

// @spec DSRV-RTE-076
#[tokio::test]
async fn the_running_overrides_of_a_section_are_the_override_names_with_the_running_units_that_declare_it_and_were_started_with_them()
 {
    let (svc, ops, _bus) = service(status(vec![
        overridden("avatar", "running", Some(&[("AVATAR_DRIVER", "null")])),
        overridden("cortex", "running", Some(&[("LLM_PROVIDER", "mock")])),
        overridden("voice", "running", Some(&[])),
        overridden("salience", "running", None),
    ]));
    svc.probe().await;
    assert_eq!(
        Value::Object(svc.running_overrides("avatar")),
        json!({"AVATAR_DRIVER": ["avatar"]})
    );
    assert_eq!(
        Value::Object(svc.running_overrides("llm")),
        json!({"LLM_PROVIDER": ["cortex"]})
    );
    assert_eq!(
        Value::Object(svc.running_overrides("voice")),
        json!({}),
        "an empty object overrides nothing"
    );
    assert_eq!(
        Value::Object(svc.running_overrides("brain")),
        json!({}),
        "a unit that does not declare the section is never listed"
    );
    ops.set(status(vec![overridden(
        "avatar",
        "exited",
        Some(&[("AVATAR_DRIVER", "null")]),
    )]));
    svc.probe().await;
    assert_eq!(
        Value::Object(svc.running_overrides("avatar")),
        json!({}),
        "not running"
    );
    ops.set(StackStatus {
        docker: DockerState {
            ok: false,
            detail: Some("no docker".into()),
        },
        services: vec![overridden(
            "avatar",
            "running",
            Some(&[("AVATAR_DRIVER", "null")]),
        )],
    });
    svc.probe().await;
    assert_eq!(
        Value::Object(svc.running_overrides("avatar")),
        json!({}),
        "Docker unavailable"
    );
}

// ------------------------------------------------------------------------------------------------------------------ the slot

fn lock_in(dir: &Path, by: &str, pid: u32) -> Arc<LifecycleLock> {
    Arc::new(LifecycleLock::new(LockOptions {
        by: by.into(),
        dir: dir.to_path_buf(),
        pid: Some(pid),
        alive: Some(Box::new(|_| true)),
        now: Some(Box::new(|| 1_700_000_000_000)),
    }))
}

fn with_lock(lock: Arc<LifecycleLock>) -> Arc<StackService> {
    let mut o = options(&bus_cell());
    o.lock = Some(lock);
    StackService::new(o)
}

// @spec DASH-HOST-STACK-003
#[test]
fn a_second_claim_is_refused_while_the_slot_is_held_naming_the_holder_and_a_dropped_claim_frees_it()
{
    let svc = StackService::new(options(&bus_cell()));
    assert_eq!(svc.busy_kind(), None);
    let held = svc.try_acquire("service-start").expect("a free slot");
    assert!(svc.try_acquire("service-stop").is_err());
    assert_eq!(svc.busy_kind().as_deref(), Some("service-start"));
    assert_eq!(
        svc.busy_detail(),
        "busy: service-start held by dashboard (pid 4242)"
    );
    drop(held);
    assert_eq!(svc.busy_kind(), None);
    assert!(svc.try_acquire("service-stop").is_ok());
}

// @spec DASH-HOST-STACK-009
#[test]
fn a_claim_takes_the_lifecycle_lock_and_frees_it_with_the_slot() {
    let dir = tempfile::tempdir().unwrap();
    let svc = with_lock(lock_in(dir.path(), "dashboard", 4242));
    let file = dir.path().join("control.lock");
    let held = svc.try_acquire("service-restart").unwrap();
    let text: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(text["action"], "service-restart");
    assert_eq!(text["by"], "dashboard");
    drop(held);
    assert!(!file.exists(), "released with the slot");
}

// @spec DASH-HOST-STACK-009
#[test]
fn a_lock_held_by_another_refuses_the_claim_naming_the_holder_and_takes_no_slot() {
    let dir = tempfile::tempdir().unwrap();
    let other = lock_in(dir.path(), "another", 777);
    let Ok(Acquire::Acquired(_another)) = other.try_acquire("launch") else {
        panic!("the first holder takes the lock");
    };
    let svc = with_lock(lock_in(dir.path(), "dashboard", 4242));
    assert!(svc.try_acquire("service-start").is_err());
    assert_eq!(svc.busy_kind(), None, "a refused claim holds no slot");
    assert_eq!(svc.busy_detail(), "busy: launch held by another (pid 777)");
}

// @spec DSRV-STK-013
#[tokio::test]
async fn two_running_containers_of_one_service_name_answer_with_the_last_as_the_nodes_map_keeps_it()
{
    let (svc, _ops, _bus) = service(status(vec![
        overridden("avatar", "running", Some(&[("AVATAR_DRIVER", "first")])),
        overridden("avatar", "running", Some(&[("LLM_PROVIDER", "last")])),
    ]));
    svc.probe().await;
    assert_eq!(
        Value::Object(svc.running_overrides("avatar")),
        json!({"LLM_PROVIDER": ["avatar"]})
    );
}

// @spec DSRV-STK-012
#[test]
fn a_lifecycle_lock_that_cannot_be_taken_at_all_is_a_failure_apart_from_busy_and_takes_no_slot() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a-file");
    std::fs::write(&file, "").unwrap();
    // The lock's directory would have to be made below a file.
    let svc = with_lock(lock_in(&file.join("sub"), "dashboard", 4242));
    let Err(Refusal::Failed(why)) = svc.try_acquire("service-start") else {
        panic!("a lock that cannot be taken is not a busy answer");
    };
    assert_eq!(
        why,
        format!(
            "Error: ENOTDIR: not a directory, mkdir '{}'",
            file.join("sub").display()
        )
    );
    assert_eq!(svc.busy_kind(), None);
    // A busy slot and a busy lock stay busy.
    let free = with_lock(lock_in(dir.path(), "dashboard", 4242));
    let _held = free.try_acquire("service-start").unwrap();
    assert_eq!(free.try_acquire("service-stop").err(), Some(Refusal::Busy));
}

// ------------------------------------------------------------------------------------------------------------------ the loop's end

// @spec DSRV-STK-011
#[tokio::test(start_paused = true)]
async fn stopping_the_service_waits_until_its_loop_has_ended() {
    let (svc, ops, _bus) = service(up());
    ops.hold.store(true, Ordering::SeqCst);
    svc.start();
    ops.entered.notified().await; // a probe is in flight inside the loop
    assert_eq!(
        Arc::strong_count(&svc),
        2,
        "the loop holds the service while it probes"
    );
    svc.stop().await;
    assert_eq!(
        (Arc::strong_count(&svc), Arc::weak_count(&svc)),
        (1, 1),
        "the loop's task is gone when stop has answered; the one weak count is the service's own handle for its tasks"
    );
}

// @spec DSRV-STK-011
#[tokio::test(start_paused = true)]
async fn a_service_that_is_dropped_leaves_no_loop_running() {
    let (svc, ops, _bus) = service(up());
    let gone = Arc::downgrade(&svc);
    svc.start();
    settle().await;
    assert_eq!(ops.calls().len(), 1);
    drop(svc);
    settle().await;
    assert!(
        gone.upgrade().is_none(),
        "the loop does not keep the service alive"
    );
    tokio::time::advance(Duration::from_millis(20_000)).await;
    settle().await;
    assert_eq!(ops.calls().len(), 1);
}

// @spec DSRV-STK-011
#[tokio::test(start_paused = true)]
async fn a_dropped_guard_ends_the_loop_of_a_service_that_something_else_still_holds() {
    let (svc, ops, _bus) = service(up());
    svc.start();
    settle().await;
    let guard: LoopGuard = svc.guard();
    tokio::time::advance(Duration::from_millis(5000)).await;
    settle().await;
    assert_eq!(ops.calls().len(), 2);
    drop(guard);
    settle().await;
    tokio::time::advance(Duration::from_millis(20_000)).await;
    settle().await;
    assert_eq!(ops.calls().len(), 2, "no probe after the guard went");
}

// @spec DSRV-STK-010
#[tokio::test(start_paused = true)]
async fn a_probe_interval_of_zero_is_one_millisecond_as_a_set_interval_of_zero_is() {
    let bus = bus_cell();
    let mut o = options(&bus);
    o.probe = Duration::ZERO;
    let svc = StackService::new(o);
    let ops = FakeOps::new(up());
    svc.attach(ops.clone());
    svc.start();
    settle().await;
    tokio::time::advance(Duration::from_millis(5)).await;
    settle().await;
    let n = ops.calls().len();
    assert!(
        (2..=7).contains(&n),
        "a bounded number of probes, not a spin: {n}"
    );
    svc.stop().await;
}

// ------------------------------------------------------------------------------------------------------------------ the guard

/// A temporary directory standing for the system's, and its canonical form (the guard compares canonical paths).
fn temp_dir() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(d.path()).unwrap();
    (d, real)
}

/// A directory below `base` holding the named files, each with the given mode; nothing here ever runs one.
fn bin_in(base: &Path, name: &str, files: &[(&str, u32)]) -> PathBuf {
    let dir = base.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    for (f, mode) in files {
        let file = dir.join(f);
        std::fs::write(&file, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(*mode))
            .unwrap();
    }
    dir
}

fn refused(path: &str, temp: &Path) -> String {
    refuse_outside_temp(Some(path), temp, true, &Surroundings::default()).expect_err(path)
}

// @spec DSRV-STK-002
#[test]
fn outside_a_test_run_the_guard_judges_nothing() {
    let (_t, temp) = temp_dir();
    assert_eq!(
        refuse_outside_temp(None, &temp, false, &Surroundings::default()),
        Ok(())
    );
    assert_eq!(
        refuse_outside_temp(Some("/usr/bin:rel"), &temp, false, &Surroundings::default()),
        Ok(())
    );
}

// @spec DSRV-STK-002
#[test]
fn a_test_run_with_no_path_or_an_empty_one_is_refused() {
    let (_t, temp) = temp_dir();
    assert!(
        refuse_outside_temp(None, &temp, true, &Surroundings::default())
            .unwrap_err()
            .contains("PATH")
    );
    assert!(refused("", &temp).contains("PATH"));
}

// @spec DSRV-STK-002
#[test]
fn every_entry_of_the_path_must_be_a_directory_under_the_temporary_directory_whatever_it_holds() {
    let (_t, temp) = temp_dir();
    let inside = bin_in(&temp, "bin", &[("docker", 0o755)]);
    let plain = bin_in(&temp, "plain", &[]);
    assert_eq!(
        refuse_outside_temp(
            Some(inside.to_str().unwrap()),
            &temp,
            true,
            &Surroundings::default()
        ),
        Ok(())
    );
    let two = format!("{}:{}", inside.display(), plain.display());
    assert_eq!(
        refuse_outside_temp(Some(&two), &temp, true, &Surroundings::default()),
        Ok(())
    );
    assert_eq!(
        refuse_outside_temp(
            Some(temp.to_str().unwrap()),
            &temp,
            true,
            &Surroundings::default()
        ),
        Ok(()),
        "the temporary directory itself"
    );
    // A non-executable docker below the temporary directory in front of a real directory after it: the guard does not look at
    // the executable bit, so the real directory is refused whatever the lookup would have done.
    let lead = bin_in(&temp, "lead", &[("docker", 0o644)]);
    let why = refused(&format!("{}:/usr/bin", lead.display()), &temp);
    assert!(why.contains("/usr/bin"), "{why}");
    assert!(why.contains("temporary directory"), "{why}");
    // Another directory that exists, and one that does not.
    let other = tempfile::tempdir().unwrap();
    let other = other.path().to_str().unwrap().to_string();
    assert!(refused(&other, &temp).contains(&other));
    let missing = temp.join("missing");
    let why = refused(missing.to_str().unwrap(), &temp);
    assert!(why.contains(missing.to_str().unwrap()), "{why}");
    // An entry that is a file, not a directory.
    let file = inside.join("docker");
    assert!(refused(file.to_str().unwrap(), &temp).contains(file.to_str().unwrap()));
    // A dot-dot that leaves the temporary directory once resolved.
    let up = format!("{}/..", temp.display());
    assert!(refused(&up, &temp).contains("/.."));
}

// @spec DSRV-STK-002
#[test]
fn a_relative_or_empty_entry_of_the_path_is_refused() {
    let (_t, temp) = temp_dir();
    let inside = bin_in(&temp, "bin", &[]);
    let i = inside.display();
    for bad in [
        "bin".to_string(),
        ".".to_string(),
        "./bin".to_string(),
        format!("{i}:bin"),
        format!("{i}::{i}"),
        format!(":{i}"),
        format!("{i}:"),
    ] {
        let why = refused(&bad, &temp);
        assert!(why.contains("PATH"), "{bad}: {why}");
    }
    let why = refused(&format!("{i}:rel/dir"), &temp);
    assert!(
        why.contains("rel/dir"),
        "the offending entry is named: {why}"
    );
}

// @spec DSRV-STK-002
#[test]
fn an_entry_that_is_a_link_out_of_the_temporary_directory_is_refused_and_one_that_stays_inside_is_not()
 {
    let (_t, temp) = temp_dir();
    let outside = tempfile::tempdir().unwrap();
    let out_link = temp.join("out");
    std::os::unix::fs::symlink(outside.path(), &out_link).unwrap();
    let why = refused(out_link.to_str().unwrap(), &temp);
    assert!(why.contains(out_link.to_str().unwrap()), "{why}");
    let real = bin_in(&temp, "real", &[]);
    let in_link = temp.join("inlink");
    std::os::unix::fs::symlink(&real, &in_link).unwrap();
    assert_eq!(
        refuse_outside_temp(
            Some(in_link.to_str().unwrap()),
            &temp,
            true,
            &Surroundings::default()
        ),
        Ok(())
    );
}

// @spec DSRV-STK-005
#[test]
fn each_docker_program_in_an_entry_must_itself_resolve_under_the_temporary_directory() {
    let (_t, temp) = temp_dir();
    let outside = bin_in(
        &std::fs::canonicalize(tempfile::tempdir().unwrap().keep()).unwrap(),
        "o",
        &[
            ("docker", 0o755),
            ("docker.exe", 0o755),
            ("nvidia-smi", 0o755),
            ("nvidia-smi.exe", 0o755),
        ],
    );
    for name in ["docker", "docker.exe", "nvidia-smi", "nvidia-smi.exe"] {
        let dir = bin_in(&temp, &format!("d-{name}"), &[]);
        std::os::unix::fs::symlink(outside.join(name), dir.join(name)).unwrap();
        let why = refused(dir.to_str().unwrap(), &temp);
        assert!(why.contains(name), "{name}: {why}");
        assert!(why.contains(dir.to_str().unwrap()), "{name}: {why}");
        // The same name as a link that stays inside is accepted.
        let ok = bin_in(&temp, &format!("ok-{name}"), &[("real", 0o755)]);
        std::os::unix::fs::symlink(ok.join("real"), ok.join(name)).unwrap();
        assert_eq!(
            refuse_outside_temp(
                Some(ok.to_str().unwrap()),
                &temp,
                true,
                &Surroundings::default()
            ),
            Ok(()),
            "{name}"
        );
    }
    // A link that points nowhere cannot be shown to stay inside: refused.
    let dangling = bin_in(&temp, "dangling", &[]);
    std::os::unix::fs::symlink(temp.join("nothing-here"), dangling.join("docker")).unwrap();
    assert!(refused(dangling.to_str().unwrap(), &temp).contains("docker"));
    std::fs::remove_dir_all(outside.parent().unwrap()).unwrap();
}

// @spec DSRV-STK-002
#[test]
fn a_temporary_directory_that_is_the_root_or_cannot_be_resolved_refuses_every_path() {
    assert!(refused("/usr/bin", Path::new("/")).contains("temporary directory"));
    let (_t, temp) = temp_dir();
    let inside = bin_in(&temp, "bin", &[]);
    assert!(refused(inside.to_str().unwrap(), Path::new("/")).contains("temporary directory"));
    let gone = temp.join("not-made");
    assert!(refused(inside.to_str().unwrap(), &gone).contains("temporary directory"));
}

/// A directory holding an executable `docker` that nothing here ever runs.
fn bin_with(names: &[&str]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for n in names {
        let f = d.path().join(n);
        std::fs::write(&f, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    d
}

fn path_env(path: &str) -> BTreeMap<String, String> {
    [("PATH".to_string(), path.to_string())].into()
}

const BINARY: &str = "/work/cohost/target/debug/cohost-dashboard";

// @spec DSRV-STK-002, DSRV-STK-007
#[test]
fn an_armed_test_run_accepts_only_a_path_under_the_temporary_directory_and_outside_a_test_run_the_path_is_not_judged()
 {
    let (_t, temp) = temp_dir();
    let inside = bin_in(&temp, "bin", &[]);
    let elsewhere = tempfile::tempdir().unwrap();
    let around = Surroundings::default();
    let bad = elsewhere.path().to_str().unwrap();
    let Err(why) = stack_refusal(true, true, Path::new(BINARY), Some(bad), &temp, &around) else {
        panic!("a test run must refuse a PATH outside the temporary directory");
    };
    assert!(why.contains("COHOST_TEST_ENV"), "{why}");
    assert!(why.contains(bad), "{why}");
    let ok = inside.to_str().unwrap();
    assert!(stack_refusal(true, true, Path::new(BINARY), Some(ok), &temp, &around).is_ok());
    // Outside a test run the PATH is not judged.
    assert!(stack_refusal(true, false, Path::new(BINARY), Some(bad), &temp, &around).is_ok());
}

// @spec DSRV-STK-006
#[test]
fn a_process_that_is_not_armed_is_refused_the_real_executor_whatever_else_holds() {
    let (_t, temp) = temp_dir();
    let inside = bin_in(&temp, "bin", &[]);
    let ok = inside.to_str().unwrap();
    for test_run in [false, true] {
        let Err(why) = stack_refusal(
            false,
            test_run,
            Path::new(BINARY),
            Some(ok),
            &temp,
            &Surroundings::default(),
        ) else {
            panic!("an unarmed process must never get the real executor (test_run={test_run})");
        };
        assert!(why.contains("not armed"), "{why}");
    }
}

// @spec DSRV-STK-038
#[test]
fn a_test_harness_binary_is_recognised_by_its_place_under_a_profiles_deps_directory() {
    for yes in [
        "/work/cohost/target/debug/deps/stack-0123456789abcdef",
        "target/release/deps/stack-1",
        "/work/cohost/target/x86_64-unknown-linux-gnu/debug/deps/cohost_dashboard-9f",
        // A split build directory (cargo's `build-dir`): the harness is not under `deps`, and its name ends in the metadata hash.
        "/work/cohost/target/debug/build/cohost-dashboard/b3ef624ffc290e90/out/start-b3ef624ffc290e90",
    ] {
        assert!(is_test_harness(Path::new(yes)), "{yes}");
    }
    for no in [
        BINARY,
        "/work/cohost/target/release/cohost-dashboard",
        "/usr/local/bin/cohost-dashboard",
        "/deps/cohost-dashboard",
        "/work/cohost/target/debug/cohost-dashboard-0123",
        "cohost-dashboard",
        "/",
        "",
    ] {
        assert!(!is_test_harness(Path::new(no)), "{no}");
    }
}

// @spec DSRV-STK-038
#[test]
fn an_armed_process_that_is_a_test_harness_binary_is_refused_the_real_executor_whatever_the_environment_says()
 {
    let (_t, temp) = temp_dir();
    let inside = bin_in(&temp, "bin", &[]);
    let harness = Path::new("/work/cohost/target/debug/deps/stack-0123456789abcdef");
    for test_run in [false, true] {
        let Err(why) = stack_refusal(
            true,
            test_run,
            harness,
            Some(inside.to_str().unwrap()),
            &temp,
            &Surroundings::default(),
        ) else {
            panic!("a test harness must never get the real executor");
        };
        assert!(why.contains("test harness"), "{why}");
        assert!(why.contains(harness.to_str().unwrap()), "{why}");
    }
}

// @spec DSRV-LOC-008
#[test]
fn a_temporary_directory_that_is_too_broad_refuses_every_path() {
    let (_t, temp) = temp_dir();
    let inside = bin_in(&temp, "bin", &[]);
    // The temporary directory is the home directory: nothing under it is shown to be apart from it.
    let around = Surroundings {
        home: Some(temp.clone()),
        checkout: None,
        ..Surroundings::default()
    };
    let why = refuse_outside_temp(Some(inside.to_str().unwrap()), &temp, true, &around)
        .expect_err("a home directory as the temporary directory");
    assert!(why.contains("temporary directory"), "{why}");
    let around = Surroundings {
        home: Some(temp.join("home")),
        checkout: None,
        ..Surroundings::default()
    };
    assert!(refuse_outside_temp(Some(inside.to_str().unwrap()), &temp, true, &around).is_err());
}

// @spec DSRV-STK-009
#[test]
fn the_process_environment_is_taken_without_panicking_on_a_variable_that_is_not_utf_8() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let env = lossy_env([
        (OsString::from("A"), OsString::from("1")),
        (
            OsString::from("B"),
            OsString::from_vec(vec![b'x', 0xff, b'y']),
        ),
        (OsString::from_vec(vec![b'k', 0xfe]), OsString::from("v")),
    ]);
    assert_eq!(env["A"], "1");
    assert_eq!(env["B"], "x\u{FFFD}y");
    assert_eq!(env["k\u{FFFD}"], "v");
    assert_eq!(env.len(), 3);
}

// ------------------------------------------------------------------------------------------------------------------ a scripted executor

/// An executor that answers from a script and records every argv; nothing is ever spawned.
type Argv = (String, Vec<String>);
type Answer = Arc<dyn Fn(&str, &[String]) -> Result<String, String> + Send + Sync>;

#[derive(Clone)]
struct Script {
    calls: Arc<Mutex<Vec<Argv>>>,
    answer: Answer,
}

impl Script {
    fn new(
        answer: impl Fn(&str, &[String]) -> Result<String, String> + Send + Sync + 'static,
    ) -> Script {
        Script {
            calls: Default::default(),
            answer: Arc::new(answer),
        }
    }
    fn calls(&self) -> Vec<Argv> {
        self.calls.lock().unwrap().clone()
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
        match (self.answer)(file, args) {
            Ok(stdout) => Ok(ExecOutput {
                stdout,
                stderr: String::new(),
            }),
            Err(e) => Err(ExecError {
                stderr: e.clone(),
                code: Some(1),
                ..ExecError::new(e)
            }),
        }
    }
}

const ID_A: &str = "aaaaaaaaaaaa";
const ID_B: &str = "bbbbbbbbbbbb";

/// Answers `docker compose ps` with `rows`, its ids, and `docker inspect` with a line per container.
fn docker(rows: Value, inspect: &'static str) -> Script {
    Script::new(move |_file, args| {
        let has = |s: &str| args.iter().any(|a| a == s);
        if args.first().map(String::as_str) == Some("info") {
            return Ok("{}".into());
        }
        if args.first().map(String::as_str) == Some("inspect") {
            return Ok(inspect.into());
        }
        if has("-q") {
            return Ok(format!("{ID_A}\n{ID_B}\n"));
        }
        if has("ps") {
            return Ok(rows.to_string());
        }
        Ok(String::new())
    })
}

fn ps_rows() -> Value {
    json!([
        {"Service": "cortex", "State": "running", "Health": "", "ExitCode": 0, "ID": ID_A},
        {"Service": "avatar", "State": "running", "Health": "healthy", "ExitCode": 0, "ID": ID_B},
        {"Service": "voice", "State": "exited", "Health": "", "ExitCode": 1, "ID": "cccccccccccc"},
    ])
}

const INSPECT: &str = "cortex 3 \"\" [\"A=b\",\"COHOST_ISOLATION=\"]\navatar 0 \"\" [\"COHOST_ISOLATION={\\\"AVATAR_DRIVER\\\":\\\"null\\\"}\"]\n";

// ------------------------------------------------------------------------------------------------------------------ the server

struct World {
    _base: tempfile::TempDir,
    data: PathBuf,
    key: PathBuf,
}

const TOKEN: &str = "test-control-token-0123456789abcdef-0123";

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

struct Up {
    handle: Handle,
    port: u16,
    _world: World,
    _path: Option<tempfile::TempDir>,
}

/// A server over a scripted executor (or none), on two free ports and an in-memory bus.
async fn server(stack: Option<Script>) -> Up {
    for _ in 0..10 {
        let (port, lan_port) = (free_port(), free_port());
        if port == lan_port {
            continue;
        }
        let w = world(json!({"port": port, "lan_port": lan_port, "allowed_hosts": ["streampc"]}));
        let bin = bin_with(&["docker"]);
        let config = stack.clone().map(|s| {
            let mut c = StackConfig::with_exec(s);
            c.env = Some(path_env(bin.path().to_str().unwrap()));
            c
        });
        common::checkout_files(&w.data);
        let options = Options {
            flags: DashboardFlags::default(),
            data_dir: Some(w.data.clone()),
            key_file: Some(w.key.clone()),
            root: Some(w.data.clone()),
            lan_host: Some("127.0.0.1".into()),
            timeouts: Timeouts::default(),
            log: Log::Off,
            ui_dir: Some(w.data.join("no-ui")),
            docs_dir: Some(w.data.join("no-docs")),
            out: Arc::new(common::Capture::default()),
            feed: FeedConfig {
                bus: Some(FakeBus::new() as Arc<dyn BusPort>),
                ..FeedConfig::default()
            },
            clock: None,
            stack: config,
            withhold_unlock_line: false,
            app_handler: None,
            helpers: None,
        };
        match start(options).await {
            Ok(handle) => {
                return Up {
                    handle,
                    port,
                    _world: w,
                    _path: Some(bin),
                };
            }
            Err(StartError::Listen(_)) => continue,
            Err(e) => panic!("{e}"),
        }
    }
    panic!("no free pair of ports in ten tries");
}

fn authed(extra: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
    let mut h = vec![("Authorization", format!("Bearer {TOKEN}"))];
    h.extend(extra.iter().cloned());
    h
}

async fn put(port: u16, path: &str, body: &Value) -> common::Resp {
    let headers = authed(&[]);
    let refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    common::raw(port, "PUT", path, &refs, body.to_string().as_bytes()).await
}

async fn etag_of(port: u16, section: &str) -> String {
    let r = common::get(port, &format!("/config/{section}")).await;
    serde_json::from_str::<Value>(&r.text()).unwrap()["etag"]
        .as_str()
        .unwrap()
        .to_string()
}

// @spec DSRV-STK-006, DSRV-STK-002
#[tokio::test]
async fn the_stack_the_binary_names_is_refused_in_a_process_that_is_not_armed_and_the_start_ends_with_nothing_bound()
 {
    let (port, lan_port) = (free_port(), free_port());
    let w = world(json!({"port": port, "lan_port": lan_port, "allowed_hosts": ["streampc"]}));
    // A PATH of one temporary directory holding an inert docker: were the refusal not there, nothing real could be reached.
    let bin = bin_with(&["docker"]);
    let mut config = StackConfig::process();
    config.env = Some(path_env(bin.path().to_str().unwrap()));
    common::checkout_files(&w.data);
    let options = Options {
        flags: DashboardFlags::default(),
        data_dir: Some(w.data.clone()),
        key_file: Some(w.key.clone()),
        root: Some(w.data.clone()),
        lan_host: Some("127.0.0.1".into()),
        timeouts: Timeouts::default(),
        log: Log::Off,
        ui_dir: Some(w.data.join("no-ui")),
        docs_dir: Some(w.data.join("no-docs")),
        out: Arc::new(common::Capture::default()),
        feed: FeedConfig {
            bus: Some(FakeBus::new() as Arc<dyn BusPort>),
            ..FeedConfig::default()
        },
        clock: None,
        stack: Some(config),
        withhold_unlock_line: false,
        app_handler: None,
        helpers: None,
    };
    match start(options).await {
        Err(StartError::Stack(why)) => assert!(why.contains("not armed"), "{why}"),
        Err(other) => panic!("another error: {other}"),
        Ok(handle) => {
            handle.stop().await;
            panic!("the real stack was built in a process that is not armed");
        }
    }
    assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
}

const IDLE_BODY: &str = r#"{"state":"docker-unavailable","docker":{"ok":false,"detail":"stack status has not been probed yet"},"bus":"connected","action":null,"last":null,"services":[]}"#;

// @spec DSRV-STK-001, DASH-HOST-STACK-001, DASH-SRV-CTRL-005
#[tokio::test]
async fn a_server_given_no_stack_runs_no_service_and_answers_get_stack_as_an_idle_stack() {
    let up = server(None).await;
    assert!(up.handle.stack().is_none(), "no stack service is built");
    let r = common::get(up.port, "/stack").await;
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/json")
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(r.text(), IDLE_BODY);
    assert!(up.handle.feed().running_units().is_empty());
    up.handle.stop().await;
}

// @spec DASH-HOST-STACK-001, DASH-HOST-STACK-010, DASH-SRV-CTRL-005, DSRV-STK-004, DSRV-LOC-024, DSRV-LOC-026
#[tokio::test]
async fn a_server_given_a_stack_probes_at_start_and_get_stack_answers_the_latest_probe_without_a_token()
 {
    let exec = docker(ps_rows(), INSPECT);
    let up = server(Some(exec.clone())).await;
    let svc = up.handle.stack().expect("the stack service").clone();
    until_snapshot(&svc, |s| s["state"] != "docker-unavailable").await;
    let r = common::get(up.port, "/stack").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let body: Value = serde_json::from_str(&r.text()).unwrap();
    assert_eq!(
        body["state"], "degraded",
        "voice is long-running and exited"
    );
    assert_eq!(body["bus"], "connected");
    assert_eq!(
        body["services"],
        json!([
            {"service": "avatar", "status": "running", "health": "healthy", "restartCount": 0, "overrides": {"AVATAR_DRIVER": "null"}},
            {"service": "cortex", "status": "running", "restartCount": 3, "overrides": {}},
            {"service": "voice", "status": "exited"},
        ])
    );
    assert_eq!(
        r.text(),
        serde_json::to_string(&body).unwrap(),
        "the body is the snapshot's own text"
    );
    // Every call is the `docker` of the environment's PATH (the GPU detection may come first), and the status read is among them.
    let calls = exec.calls();
    assert!(calls.iter().all(|(file, _)| file == "docker"), "{calls:?}");
    assert!(
        calls.iter().any(|(_, a)| a.iter().any(|x| x == "ps")),
        "{calls:?}"
    );
    // The stack runs from the runtime copy the layout's files were copied to, under the data directory (DSRV-LOC-024, DSRV-LOC-026).
    let copy = up._world.data.join("runtime").join("checkout");
    for f in [
        "docker-compose.yml",
        "docker-compose.build.yml",
        "docker/stt-kyutai/Dockerfile",
    ] {
        assert!(copy.join(f).is_file(), "{f} is in the runtime copy");
    }
    up.handle.stop().await;
}

// @spec DSRV-FEED-005, DSRV-RTE-034
#[tokio::test]
async fn a_save_lists_the_running_units_that_read_the_section_from_the_stacks_latest_status() {
    let up = server(Some(docker(ps_rows(), INSPECT))).await;
    let svc = up.handle.stack().unwrap().clone();
    until_snapshot(&svc, |s| s["state"] != "docker-unavailable").await;
    let etag = etag_of(up.port, "logging").await;
    let r = put(
        up.port,
        "/config/logging",
        &json!({"etag": etag, "values": {"level": "debug"}}),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let body: Value = serde_json::from_str(&r.text()).unwrap();
    assert_eq!(
        body["restart"],
        json!(["cortex", "avatar"]),
        "in manifest order, running only"
    );
    up.handle.stop().await;
}

// @spec DSRV-FEED-005
#[tokio::test]
async fn a_save_lists_no_unit_to_restart_while_docker_is_unavailable() {
    let exec = Script::new(|_, _| Err("Cannot connect to the Docker daemon".into()));
    let up = server(Some(exec)).await;
    let svc = up.handle.stack().unwrap().clone();
    until_snapshot(&svc, |s| s["docker"]["detail"] != NOT_PROBED).await;
    assert_eq!(svc.snapshot_now()["docker"]["ok"], false);
    let etag = etag_of(up.port, "logging").await;
    let r = put(
        up.port,
        "/config/logging",
        &json!({"etag": etag, "values": {"level": "debug"}}),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        serde_json::from_str::<Value>(&r.text()).unwrap()["restart"],
        json!([])
    );
    up.handle.stop().await;
}

// @spec DSRV-RTE-076
#[tokio::test]
async fn get_config_reports_the_isolation_overrides_the_running_units_were_started_with() {
    let up = server(Some(docker(ps_rows(), INSPECT))).await;
    let svc = up.handle.stack().unwrap().clone();
    until_snapshot(&svc, |s| s["state"] != "docker-unavailable").await;
    let r = common::get(up.port, "/config/avatar").await;
    let body: Value = serde_json::from_str(&r.text()).unwrap();
    assert_eq!(
        body["keys"]["driver"]["isolation"],
        json!({"name": "AVATAR_DRIVER", "overriddenBy": ["avatar"]})
    );
    up.handle.stop().await;
}

// @spec DASH-HOST-STACK-015, DSRV-STK-020
#[tokio::test]
async fn a_probe_that_reads_restart_counts_changes_the_snapshot_once_and_never_with_the_plain_status_it_reads_first()
 {
    // The container is replaced and turns healthy between two probes, so the plain status read first holds a changed container with no
    // count to keep.
    let id = Arc::new(Mutex::new(String::from(ID_A)));
    let seen_id = id.clone();
    let exec = Script::new(move |_file, args| {
        let has = |s: &str| args.iter().any(|a| a == s);
        let id = seen_id.lock().unwrap().clone();
        if args.first().map(String::as_str) == Some("info") {
            return Ok("{}".into());
        }
        if args.first().map(String::as_str) == Some("inspect") {
            return Ok("cortex 3 \"\" [\"COHOST_ISOLATION=\"]\n".into());
        }
        if has("-q") {
            return Ok(format!("{id}\n"));
        }
        if has("ps") {
            let health = if id == ID_A { "" } else { "healthy" };
            return Ok(json!([{"Service": "cortex", "State": "running", "Health": health, "ExitCode": 0, "ID": id}]).to_string());
        }
        Ok(String::new())
    });
    let up = server(Some(exec)).await;
    let svc = up.handle.stack().unwrap().clone();
    until_snapshot(&svc, |s| s["services"][0]["restartCount"] == json!(3)).await;
    let seen = pushes(&svc);
    *id.lock().unwrap() = "dddddddddddd".into();
    for _ in 0..3 {
        svc.probe().await;
    }
    let seen = seen.lock().unwrap().clone();
    assert_eq!(
        seen.len(),
        1,
        "one change, the probes after it find nothing new"
    );
    assert_eq!(seen[0]["services"][0]["restartCount"], json!(3));
    assert_eq!(seen[0]["services"][0]["health"], json!("healthy"));
    up.handle.stop().await;
}

// @spec DSRV-RTE-075, DASH-HOST-STACK-018, DASH-SRV-FEED-008
#[tokio::test]
async fn a_committed_save_reads_the_derivation_again_and_tells_it_before_it_answers_and_get_stack_reads_no_store()
 {
    let up = server(Some(docker(ps_rows(), INSPECT))).await;
    let svc = up.handle.stack().unwrap().clone();
    until_snapshot(&svc, |s| s["derived"].is_array()).await;
    let seen = pushes(&svc);
    let eyes = |v: &Value| v["derived"][0]["on"].as_bool().unwrap();
    let before = eyes(&svc.snapshot_now());
    let etag = etag_of(up.port, "vision").await;
    let dry = put(
        up.port,
        "/config/vision?dryRun=1",
        &json!({"etag": etag, "values": {"enabled": !before}}),
    )
    .await;
    assert_eq!(dry.status, 200, "{}", dry.text());
    assert_eq!(
        eyes(&svc.snapshot_now()),
        before,
        "a dry run writes nothing and reads nothing again"
    );
    let saved = put(
        up.port,
        "/config/vision",
        &json!({"etag": etag, "values": {"enabled": !before}}),
    )
    .await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(
        eyes(seen.lock().unwrap().last().expect("a push")),
        !before,
        "told before the answer"
    );
    let served: Value = serde_json::from_str(&common::get(up.port, "/stack").await.text()).unwrap();
    assert_eq!(eyes(&served), !before);
    up.handle.stop().await;
}

// @spec DSRV-RTE-075
#[tokio::test]
async fn a_renderer_save_reads_the_derivation_again_before_the_applied_views_lock_is_released() {
    let data = tempfile::tempdir().unwrap();
    let models = Arc::new(AvatarModels::new(data.path(), Default::default()));
    let on = Arc::new(AtomicBool::new(false));
    let held_during_read = Arc::new(Mutex::new(Vec::new()));
    let (h, view, flag) = (held_during_read.clone(), models.applied.clone(), on.clone());
    let derive: Derive = Arc::new(move || {
        // The lock is tried once without waiting: a derivation read inside the host's lock finds it taken.
        h.lock().unwrap().push(view.lock().now_or_never().is_none());
        let eyes = flag.load(Ordering::SeqCst);
        Box::pin(async move {
            Some(vec![ServiceDerivation {
                service: "eyes",
                on: eyes,
                reason: None,
            }])
        })
    });
    let mut o = options(&bus_cell());
    o.derive = Some(derive);
    let svc = StackService::new(o);
    let host = AvatarHost::with_stack(models.clone(), svc.clone());
    let seen = pushes(&svc);
    on.store(true, Ordering::SeqCst);
    host.renderer_save(Box::new(|_| {
        Box::pin(async {
            Ok(Outcome {
                response: axum::response::Response::new(axum::body::Body::empty()),
                committed: Some(cohost_dashboard::config::Committed { framing: None }),
            })
        })
    }))
    .await
    .unwrap();
    assert_eq!(
        *held_during_read.lock().unwrap(),
        [true],
        "read once, inside the lock"
    );
    assert_eq!(seen.lock().unwrap().len(), 1, "and told");
    // A refused save reads nothing.
    host.renderer_save(Box::new(|_| {
        Box::pin(async {
            Ok(Outcome {
                response: axum::response::Response::new(axum::body::Body::empty()),
                committed: None,
            })
        })
    }))
    .await
    .unwrap();
    assert_eq!(held_during_read.lock().unwrap().len(), 1);
    host.saved().await;
    assert_eq!(
        held_during_read.lock().unwrap().len(),
        2,
        "a save of another section reads it again"
    );
}

// @spec DSRV-STK-004, DASH-SRV-FEED-008, DASH-HOST-STACK-001
#[tokio::test]
async fn a_connecting_client_is_sent_the_stack_snapshot_and_each_change_is_pushed_to_it() {
    let exec = docker(ps_rows(), INSPECT);
    let up = server(Some(exec)).await;
    let svc = up.handle.stack().unwrap().clone();
    until_snapshot(&svc, |s| s["state"] != "docker-unavailable").await;
    let out = cohost_dashboard::feed::Outbox::new(cohost_dashboard::feed::QUEUE_CAP);
    up.handle
        .feed()
        .connect(false, out.clone())
        .expect("a running feed");
    let msgs: Vec<Value> = out
        .drain()
        .iter()
        .map(|m| serde_json::from_str(m).unwrap())
        .collect();
    let stack = msgs
        .iter()
        .find(|m| m["type"] == "stack")
        .expect("a stack message");
    assert_eq!(stack["state"], "degraded");
    assert_eq!(stack["services"][0]["service"], "avatar");
    up.handle.stop().await;
}

// @spec DSRV-STK-001
#[tokio::test]
async fn the_stack_interface_of_a_server_with_none_reports_what_an_unprobed_stack_does() {
    let up = server(None).await;
    let out = cohost_dashboard::feed::Outbox::new(cohost_dashboard::feed::QUEUE_CAP);
    up.handle.feed().connect(false, out.clone()).unwrap();
    let msgs: Vec<Value> = out
        .drain()
        .iter()
        .map(|m| serde_json::from_str(m).unwrap())
        .collect();
    let stack = msgs.iter().find(|m| m["type"] == "stack").unwrap();
    assert_eq!(stack["docker"]["detail"], NOT_PROBED);
    assert_eq!(stack["services"], json!([]));
    up.handle.stop().await;
}

/// Compiles only while `StackSource` is what the service implements (DSRV-STK-004).
fn _is_a_stack_source(s: Arc<StackService>) -> Arc<dyn StackSource> {
    s
}

// @spec DASH-HOST-STACK-029
#[tokio::test]
async fn the_snapshot_names_the_apps_version_and_the_stacks_only_when_a_container_carries_another()
{
    let app = env!("CARGO_PKG_VERSION");
    let with = |id: &str, service: &str, v: Option<&str>| ContainerStatus {
        id: Some(id.into()),
        version: v.map(String::from),
        ..container(service, "running")
    };
    let (svc, _ops, _bus) = service(status(vec![
        with("aaaaaaaaaaaa", "chat", Some(app)),
        with("bbbbbbbbbbbb", "redis", None),
    ]));
    svc.probe().await;
    let s = svc.snapshot_now();
    assert_eq!(
        s["version"],
        json!({"app": app}),
        "every labelled container is of the app's version"
    );
    assert_eq!(s["services"][0]["version"], app);
    assert!(
        s["services"][1].get("version").is_none(),
        "redis carries no label"
    );

    svc.observe(status(vec![
        with("aaaaaaaaaaaa", "chat", Some("0.0.1-old")),
        with("bbbbbbbbbbbb", "redis", None),
    ]))
    .await;
    assert_eq!(
        svc.snapshot_now()["version"],
        json!({"app": app, "stack": ["0.0.1-old"]})
    );

    // A plain read lacks the labels: each container keeps the version its last read found.
    svc.observe(status(vec![
        with("aaaaaaaaaaaa", "chat", None),
        with("bbbbbbbbbbbb", "redis", None),
    ]))
    .await;
    let s = svc.snapshot_now();
    assert_eq!(s["services"][0]["version"], "0.0.1-old");
    assert_eq!(s["version"]["stack"], json!(["0.0.1-old"]));
}
