//! The stack service: the probe, the snapshot, the derivation, the action slot and the seams it fills (the feed's stack interface,
//! the config host), over scripted statuses and a scripted executor. Ported from `services/dashboard/test/{stack,stack-derived,
//! stack-lock,stack-progress,stack-rebuild,settings}.test.ts` (DASH-HOST-STACK-001, -003, -007, -009, -010, -016, -018,
//! DASH-SRV-FEED-008, DASH-SRV-CTRL-005, DSRV-FEED-004, -005, DSRV-RTE-075, -076, DSRV-STK-001 to -004).
//!
//! No test here runs a program: every status comes from a fake `StackOps` or a scripted `Exec`, the real executor is built only in
//! the refusal's tests and is never given a probe, and no test starts the server with `StackConfig::process`.
mod common;
use cohost_control::compose::{
    OPTIONAL_SERVICES, ServiceDerivation, StackReader, derive_optional_services,
};
use cohost_control::exec::{Exec, ExecError, ExecOptions, ExecOutput};
use cohost_control::lock::{Acquire, LifecycleLock, LockOptions};
use cohost_control::stack::{ContainerStatus, DockerState, StackStatus};
use cohost_dashboard::args::DashboardFlags;
use cohost_dashboard::avatar::{AvatarHost, AvatarModels};
use cohost_dashboard::bus::{BoxFut, BusPort};
use cohost_dashboard::config::{ConfigHost, Outcome};
use cohost_dashboard::feed::{BusReach, FeedConfig, StackSource};
use cohost_dashboard::listeners::Timeouts;
use cohost_dashboard::stack::{
    Derive, NOT_PROBED, StackConfig, StackContext, StackOps, StackService, StackServiceOptions,
    StoreStackReader, derivation_over, process_ops, refuse_outside_temp, settings_from,
};
use cohost_dashboard::{Handle, Log, Options, StartError, start};
use cohost_store::error::StoreError;
use cohost_store::store::{Notice, Store, StoreChange, StoreOptions, WriteOptions, WriteResult};
use common::fake_bus::FakeBus;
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
        ["state", "docker", "bus", "action", "last", "services"],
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

// @spec DASH-HOST-STACK-001
#[tokio::test]
async fn a_one_shot_container_carries_one_shot_and_its_exit_code_once_it_has_exited() {
    let exited = |name: &str, code| ContainerStatus {
        exit_code: Some(code),
        ..container(name, "exited")
    };
    let (svc, _ops, _bus) = service(status(vec![
        exited("models", 0),
        exited("reembed", 3),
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
    svc.stop();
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
    let reader = StoreStackReader {
        store: store.clone(),
    };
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
        dir: Some(dir.to_path_buf()),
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
    assert!(svc.try_acquire("service-stop").is_none());
    assert_eq!(svc.busy_kind().as_deref(), Some("service-start"));
    assert_eq!(
        svc.busy_detail(),
        "busy: service-start held by dashboard (pid 4242)"
    );
    drop(held);
    assert_eq!(svc.busy_kind(), None);
    assert!(svc.try_acquire("service-stop").is_some());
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
fn a_lock_held_by_cohostctl_refuses_the_claim_naming_the_holder_and_takes_no_slot() {
    let dir = tempfile::tempdir().unwrap();
    let other = lock_in(dir.path(), "cohostctl", 777);
    let Ok(Acquire::Acquired(_cohostctl)) = other.try_acquire("launch") else {
        panic!("the first holder takes the lock");
    };
    let svc = with_lock(lock_in(dir.path(), "dashboard", 4242));
    assert!(svc.try_acquire("service-start").is_none());
    assert_eq!(svc.busy_kind(), None, "a refused claim holds no slot");
    assert_eq!(
        svc.busy_detail(),
        "busy: launch held by cohostctl (pid 777)"
    );
}

// ------------------------------------------------------------------------------------------------------------------ the guard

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

fn path_env(dir: &Path) -> BTreeMap<String, String> {
    [("PATH".to_string(), dir.display().to_string())].into()
}

// @spec DSRV-STK-002
#[test]
fn a_test_run_refuses_a_docker_program_outside_the_temporary_directory_and_accepts_one_inside_it() {
    let temp = tempfile::tempdir().unwrap();
    let inside = temp.path().join("bin");
    std::fs::create_dir(&inside).unwrap();
    std::fs::write(inside.join("docker"), "").unwrap();
    std::fs::set_permissions(
        inside.join("docker"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    assert_eq!(refuse_outside_temp(&path_env(&inside), temp.path()), Ok(()));
    // The same program in another directory, not under the one named as the temporary directory.
    let elsewhere = bin_with(&["docker"]);
    let refused = refuse_outside_temp(&path_env(elsewhere.path()), temp.path()).unwrap_err();
    assert!(refused.contains("docker"), "{refused}");
    assert!(
        refused.contains(&elsewhere.path().display().to_string()),
        "{refused}"
    );
    // Each of the four programs is judged, and a program the PATH does not resolve is no refusal.
    for name in ["docker.exe", "nvidia-smi", "nvidia-smi.exe"] {
        let other = bin_with(&[name]);
        assert!(
            refuse_outside_temp(&path_env(other.path()), temp.path()).is_err(),
            "{name}"
        );
    }
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        refuse_outside_temp(&path_env(empty.path()), temp.path()),
        Ok(())
    );
    assert_eq!(
        refuse_outside_temp(&BTreeMap::new(), temp.path()),
        Ok(()),
        "no PATH resolves nothing"
    );
}

// @spec DSRV-STK-002
#[test]
fn a_program_reached_through_a_link_out_of_the_temporary_directory_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let outside = bin_with(&["docker"]);
    let inside = temp.path().join("bin");
    std::fs::create_dir(&inside).unwrap();
    std::os::unix::fs::symlink(outside.path().join("docker"), inside.join("docker")).unwrap();
    assert!(refuse_outside_temp(&path_env(&inside), temp.path()).is_err());
}

fn context(env: BTreeMap<String, String>) -> (tempfile::TempDir, StackContext) {
    let dir = tempfile::tempdir().unwrap();
    let store = open_store(dir.path());
    let root = dir.path().to_path_buf();
    (dir, StackContext { root, store, env })
}

// @spec DSRV-STK-002
#[test]
fn the_real_executor_is_built_only_when_a_test_run_accepts_the_programs_it_would_run_and_building_it_runs_nothing()
 {
    let temp = tempfile::tempdir().unwrap();
    let elsewhere = bin_with(&["docker"]);
    let (_d, refused) = context(path_env(elsewhere.path()));
    let Err(why) = process_ops(&refused, true, temp.path()) else {
        panic!("a test run must refuse a docker outside the temporary directory");
    };
    assert!(why.contains("COHOST_TEST_ENV"), "{why}");
    // Outside a test run nothing is judged; the executor is built and no program is started by building it.
    let (_d2, ok) = context(path_env(elsewhere.path()));
    assert!(process_ops(&ok, false, temp.path()).is_ok());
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

const INSPECT: &str = "cortex 3 [\"A=b\",\"COHOST_ISOLATION=\"]\navatar 0 [\"COHOST_ISOLATION={\\\"AVATAR_DRIVER\\\":\\\"null\\\"}\"]\n";

// ------------------------------------------------------------------------------------------------------------------ the server

struct World {
    _base: tempfile::TempDir,
    data: PathBuf,
    key: PathBuf,
}

const TOKEN: &str = "test-control-token-0123456789abcdef-0123";

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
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
    o.notice = Some(Notice {
        is_tty: false,
        write: Box::new(|_| {}),
        warn: Box::new(|_| {}),
    });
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
    s.set_token(TOKEN).unwrap();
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
            c.env = Some(path_env(bin.path()));
            c
        });
        let options = Options {
            flags: DashboardFlags::default(),
            data_dir: Some(w.data.clone()),
            key_file: Some(w.key.clone()),
            root: Some(w.data.clone()),
            lan_host: Some("127.0.0.1".into()),
            timeouts: Timeouts::default(),
            log: Log::Off,
            ui_dir: None,
            docs_dir: None,
            out: Arc::new(common::Capture::default()),
            open: None,
            feed: FeedConfig {
                bus: Some(FakeBus::new() as Arc<dyn BusPort>),
                ..FeedConfig::default()
            },
            clock: None,
            stack: config,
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

// @spec DASH-HOST-STACK-001, DASH-HOST-STACK-010, DASH-SRV-CTRL-005, DSRV-STK-004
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
