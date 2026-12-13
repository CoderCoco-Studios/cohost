//! The health tracker, the needs annotation and the container-restart overlay (CTRL-HEALTH-001 to 011, MOD-LIFE-001). Ported from
//! `health.test.ts`, `health-clock.test.ts` and `needs.test.ts`.
use cohost_control::health::{
    CRASH_LOOP_RESTARTS, HealthState, HealthTracker, HealthTrackerOptions, HeartbeatData, Need,
    ServiceHealth, with_container_restarts, with_needs,
};
use cohost_control::manifest::{app_service_ids, service_manifest};
use cohost_control::stack::{ContainerStatus, DockerState, StackStatus};
use std::sync::{Arc, Mutex};

fn hb(service: &str, f: impl FnOnce(&mut HeartbeatData)) -> HeartbeatData {
    let mut h = HeartbeatData {
        service: service.into(),
        instance: "i".into(),
        pid: 1.0,
        version: "0".into(),
        started_at: 1000.0,
        state: "ready".into(),
        deps: vec![],
        mode: "live".into(),
        detail: None,
        interval_ms: 5000.0,
    };
    f(&mut h);
    h
}

fn chat(f: impl FnOnce(&mut HeartbeatData)) -> HeartbeatData {
    hb("chat", f)
}

struct Clocks {
    mono: Arc<Mutex<f64>>,
    wall: Arc<Mutex<f64>>,
}

impl Clocks {
    fn tracker(&self) -> HealthTracker {
        self.tracker_known(None)
    }
    fn tracker_known(&self, known: Option<Vec<String>>) -> HealthTracker {
        let (m, w) = (self.mono.clone(), self.wall.clone());
        HealthTracker::new(HealthTrackerOptions {
            now: Some(Box::new(move || *m.lock().unwrap())),
            wall: Some(Box::new(move || *w.lock().unwrap())),
            known,
        })
    }
    fn advance(&self, ms: f64) {
        *self.mono.lock().unwrap() += ms;
        *self.wall.lock().unwrap() += ms;
    }
}

fn clocks(mono: f64, wall: f64) -> Clocks {
    Clocks {
        mono: Arc::new(Mutex::new(mono)),
        wall: Arc::new(Mutex::new(wall)),
    }
}

fn setup() -> (Clocks, HealthTracker) {
    let c = clocks(1_000_000.0, 1_000_000.0);
    let t = c.tracker();
    (c, t)
}

fn state(t: &HealthTracker, s: &str) -> HealthState {
    t.get(s).state
}

// @spec CTRL-HEALTH-003
#[test]
fn a_fresh_ready_service_is_up() {
    let (c, mut t) = setup();
    t.ingest(chat(|_| {}), None);
    c.advance(1000.0);
    assert_eq!(state(&t, "chat"), HealthState::Up);
}

// @spec CTRL-HEALTH-002
#[test]
fn stale_after_3x_the_interval_and_down_after_10x() {
    let (c, mut t) = setup();
    t.ingest(chat(|_| {}), None);
    c.advance(16_000.0);
    assert_eq!(state(&t, "chat"), HealthState::Stale);
    c.advance(35_000.0);
    assert_eq!(state(&t, "chat"), HealthState::Down);
}

// @spec CTRL-HEALTH-002
#[test]
fn stopping_is_down_immediately() {
    let (_c, mut t) = setup();
    t.ingest(chat(|h| h.state = "stopping".into()), None);
    assert_eq!(state(&t, "chat"), HealthState::Down);
}

// @spec CTRL-HEALTH-001
#[test]
fn never_seen_is_unknown_not_down() {
    let (_c, t) = setup();
    let g = t.get("chat");
    assert_eq!(g.state, HealthState::Unknown);
    assert_eq!(g.heartbeat, None);
    assert_eq!((g.restarts, g.last_seen_age_ms), (0, None));
}

// @spec CTRL-HEALTH-003
#[test]
fn a_dep_down_degrades_a_ready_service_and_so_do_degraded_and_starting() {
    let (_c, mut t) = setup();
    t.ingest(
        hb("memory", |h| {
            h.deps = vec![
                ("postgres".into(), "ok".into()),
                ("ollama".into(), "down".into()),
            ]
        }),
        None,
    );
    assert_eq!(state(&t, "memory"), HealthState::Degraded);
    t.ingest(hb("voice", |h| h.state = "degraded".into()), None);
    assert_eq!(state(&t, "voice"), HealthState::Degraded);
    t.ingest(hb("avatar", |h| h.state = "starting".into()), None);
    assert_eq!(state(&t, "avatar"), HealthState::Degraded);
    t.ingest(hb("avatar", |_| {}), None);
    assert_eq!(state(&t, "avatar"), HealthState::Up);
}

// @spec CTRL-HEALTH-003
#[test]
fn n_a_deps_do_not_degrade() {
    let (_c, mut t) = setup();
    t.ingest(
        chat(|h| h.deps = vec![("twitch".into(), "n/a".into())]),
        None,
    );
    assert_eq!(state(&t, "chat"), HealthState::Up);
}

// @spec CTRL-HEALTH-002
#[test]
fn the_latest_heartbeats_interval_is_used() {
    let (c, mut t) = setup();
    t.ingest(chat(|h| h.interval_ms = 1000.0), None);
    c.advance(4000.0);
    assert_eq!(state(&t, "chat"), HealthState::Stale);
}

// @spec CTRL-HEALTH-004
#[test]
fn three_distinct_start_times_within_60_s_is_crash_looping_and_takes_precedence() {
    let (c, mut t) = setup();
    t.ingest(chat(|h| h.started_at = 1.0), None);
    c.advance(10_000.0);
    t.ingest(chat(|h| h.started_at = 2.0), None);
    c.advance(10_000.0);
    t.ingest(chat(|h| h.started_at = 3.0), None);
    let s = t.get("chat");
    assert_eq!((s.state, s.restarts), (HealthState::CrashLooping, 3));
    c.advance(40_000.0); // silent too: still crash-looping, not stale or down
    assert_eq!(state(&t, "chat"), HealthState::CrashLooping);
}

// @spec CTRL-HEALTH-004
#[test]
fn a_crash_loop_clears_once_fewer_than_3_starts_remain_in_the_window() {
    let (c, mut t) = setup();
    for started in [1.0, 2.0, 3.0] {
        t.ingest(chat(|h| h.started_at = started), None);
        c.advance(5000.0);
    }
    assert_eq!(state(&t, "chat"), HealthState::CrashLooping);
    for _ in 0..13 {
        c.advance(5000.0);
        t.ingest(chat(|h| h.started_at = 3.0), None);
    }
    let s = t.get("chat");
    assert_eq!((s.state, s.restarts), (HealthState::Up, 0));
}

// @spec CTRL-HEALTH-004
#[test]
fn repeated_heartbeats_with_one_start_time_are_not_restarts() {
    let (c, mut t) = setup();
    for _ in 0..12 {
        t.ingest(chat(|_| {}), None);
        c.advance(5000.0);
    }
    assert_eq!(t.get("chat").restarts, 1);
    assert_ne!(state(&t, "chat"), HealthState::CrashLooping);
}

// @spec CTRL-HEALTH-005
#[test]
fn the_snapshot_lists_every_known_service_unseen_ones_as_unknown_and_any_other_that_sent_a_heartbeat()
 {
    let (_c, mut t) = setup();
    t.ingest(
        hb("cortex", |h| h.deps = vec![("llm".into(), "ok".into())]),
        None,
    );
    t.ingest(hb("extra", |_| {}), None);
    let snap = t.snapshot();
    let n = app_service_ids().len();
    assert_eq!(n, 12, "the twelve app services, tools among them");
    assert!(
        snap.iter()
            .any(|s| s.service == "tools" && s.state == HealthState::Unknown)
    );
    assert_eq!(snap.len(), n + 1);
    let unknown: Vec<_> = snap
        .iter()
        .filter(|s| s.state == HealthState::Unknown)
        .collect();
    assert_eq!(unknown.len(), n - 1);
    assert!(
        unknown
            .iter()
            .all(|s| s.heartbeat.is_none() && s.restarts == 0)
    );
    assert_eq!(
        snap.iter().find(|s| s.service == "cortex").unwrap().state,
        HealthState::Up
    );
    assert_eq!(
        snap.last().unwrap().service,
        "extra",
        "a service that is not known comes after the known ones"
    );
}

// @spec CTRL-HEALTH-006
#[test]
fn on_change_fires_on_state_transitions_including_time_based_ones_via_tick_and_not_on_identical_heartbeats()
 {
    let (c, mut t) = setup();
    let calls: Arc<Mutex<Vec<HealthState>>> = Default::default();
    let seen = calls.clone();
    t.on_change(Box::new(move |snap| {
        seen.lock()
            .unwrap()
            .push(snap.iter().find(|s| s.service == "chat").unwrap().state)
    }));
    t.ingest(chat(|_| {}), None);
    t.ingest(chat(|_| {}), None);
    assert_eq!(*calls.lock().unwrap(), [HealthState::Up]);
    c.advance(16_000.0);
    t.tick();
    assert_eq!(
        *calls.lock().unwrap(),
        [HealthState::Up, HealthState::Stale]
    );
}

// @spec CTRL-HEALTH-006
#[test]
fn take_change_returns_the_snapshot_only_when_something_a_listener_would_see_changed() {
    let (c, mut t) = setup();
    assert!(
        t.take_change().is_some(),
        "the first look at the known services is a change"
    );
    assert!(t.take_change().is_none());
    t.ingest(chat(|_| {}), None);
    assert!(t.take_change().is_some());
    t.ingest(chat(|_| {}), None);
    assert!(
        t.take_change().is_none(),
        "an identical heartbeat changes nothing"
    );
    t.ingest(chat(|h| h.detail = Some("x".into())), None);
    assert!(t.take_change().is_some(), "a new detail does");
    c.advance(1000.0);
    assert!(
        t.take_change().is_none(),
        "the age alone is not part of the key"
    );
    c.advance(16_000.0);
    assert!(t.take_change().is_some(), "going stale is");
}

// @spec CTRL-HEALTH-006
#[test]
fn a_listener_can_be_removed() {
    let (_c, mut t) = setup();
    let n: Arc<Mutex<usize>> = Default::default();
    let c = n.clone();
    let id = t.on_change(Box::new(move |_| *c.lock().unwrap() += 1));
    t.ingest(chat(|_| {}), None);
    t.off_change(id);
    t.ingest(hb("voice", |_| {}), None);
    assert_eq!(*n.lock().unwrap(), 1);
}

// @spec CTRL-HEALTH-007
#[test]
fn seed_uses_the_history_timestamps_as_receive_times() {
    let (c, mut t) = setup();
    let wall = *c.wall.lock().unwrap();
    t.seed(vec![(wall - 20_000.0, chat(|_| {}))]);
    assert_eq!(state(&t, "chat"), HealthState::Stale);
}

// @spec CTRL-HEALTH-008
#[test]
fn ages_follow_the_monotonic_clock_a_wall_clock_step_neither_kills_nor_revives_a_service() {
    let c = clocks(50_000.0, 1_700_000_000_000.0);
    let mut t = c.tracker();
    t.ingest(chat(|_| {}), None);
    *c.wall.lock().unwrap() += 3_600_000.0; // the VM clock jumps an hour forward
    assert_eq!(state(&t, "chat"), HealthState::Up);
    assert_eq!(t.get("chat").last_seen_age_ms, Some(0.0));
    *c.mono.lock().unwrap() += 16_000.0;
    assert_eq!(state(&t, "chat"), HealthState::Stale);
    *c.wall.lock().unwrap() -= 7_200_000.0; // and back two hours
    assert_eq!(state(&t, "chat"), HealthState::Stale);
}

// @spec CTRL-HEALTH-008
#[test]
fn the_default_clock_is_monotonic_and_ages_a_heartbeat_from_when_it_was_received() {
    let mut t = HealthTracker::new(HealthTrackerOptions::default());
    t.ingest(chat(|_| {}), None);
    std::thread::sleep(std::time::Duration::from_millis(30));
    let age = t.get("chat").last_seen_age_ms.unwrap();
    assert!((25.0..2000.0).contains(&age), "{age}");
    assert_eq!(state(&t, "chat"), HealthState::Up);
}

// @spec CTRL-HEALTH-009
#[test]
fn seed_a_record_stamped_in_the_future_counts_as_received_now_so_it_goes_stale_on_schedule() {
    let c = clocks(50_000.0, 1_700_000_000_000.0);
    let mut t = c.tracker();
    t.seed(vec![(1_700_000_000_000.0 + 60_000.0, chat(|_| {}))]); // publisher clock one minute ahead
    assert_eq!(state(&t, "chat"), HealthState::Up);
    assert_eq!(t.get("chat").last_seen_age_ms, Some(0.0));
    *c.mono.lock().unwrap() += 16_000.0;
    assert_eq!(
        state(&t, "chat"),
        HealthState::Stale,
        "an unclamped future stamp would still look fresh"
    );
}

// @spec CTRL-HEALTH-009
#[test]
fn seed_a_past_record_is_aged_by_its_wall_clock_age_on_the_monotonic_clock() {
    let c = clocks(50_000.0, 1_700_000_000_000.0);
    let mut t = c.tracker();
    t.seed(vec![(1_700_000_000_000.0 - 20_000.0, chat(|_| {}))]);
    assert_eq!(state(&t, "chat"), HealthState::Stale);
    assert_eq!(t.get("chat").last_seen_age_ms, Some(20_000.0));
    *c.mono.lock().unwrap() += 40_000.0;
    assert_eq!(state(&t, "chat"), HealthState::Down);
}

// @spec CTRL-HEALTH-009
#[test]
fn seed_a_replayed_older_heartbeat_does_not_overwrite_a_newer_one() {
    let c = clocks(50_000.0, 1_700_000_000_000.0);
    let mut t = c.tracker();
    t.seed(vec![
        (
            1_700_000_000_000.0 - 1000.0,
            chat(|h| h.detail = Some("new".into())),
        ),
        (
            1_700_000_000_000.0 - 30_000.0,
            chat(|h| h.detail = Some("old".into())),
        ),
    ]);
    assert_eq!(
        t.get("chat").heartbeat.unwrap().detail.as_deref(),
        Some("new")
    );
}

// @spec CTRL-HEALTH-011
#[test]
fn seed_a_record_older_than_the_monotonic_readings_keeps_its_true_age_and_order_whatever_the_process_uptime()
 {
    let wall = 1_700_000_000_000.0;
    let history = || {
        vec![
            (wall - 1_000.0, chat(|h| h.detail = Some("new".into()))),
            (wall - 30_000.0, chat(|h| h.detail = Some("old".into()))),
            (
                wall - 20_000.0,
                hb("voice", |h| h.detail = Some("tie-a".into())),
            ),
            (
                wall - 20_000.0,
                hb("voice", |h| h.detail = Some("tie-b".into())),
            ),
            (wall - 70_000.0, hb("eyes", |_| {})),
        ]
    };
    let view = |mono: f64| {
        let c = clocks(mono, wall);
        let mut t = c.tracker();
        t.seed(history());
        ["chat", "voice", "eyes"]
            .iter()
            .map(|s| {
                let e = t.get(s);
                (
                    s.to_string(),
                    e.state,
                    e.last_seen_age_ms,
                    e.heartbeat.and_then(|h| h.detail),
                )
            })
            .collect::<Vec<_>>()
    };
    let young = view(5_000.0); // freshly started: every receive time is negative (5000 - 70000 for eyes)
    assert_eq!(
        young,
        vec![
            (
                "chat".to_string(),
                HealthState::Up,
                Some(1_000.0),
                Some("new".to_string())
            ),
            (
                "voice".to_string(),
                HealthState::Stale,
                Some(20_000.0),
                Some("tie-b".to_string())
            ),
            ("eyes".to_string(), HealthState::Down, Some(70_000.0), None),
        ]
    );
    assert_eq!(
        view(1_000_000_000.0),
        young,
        "the same states and ages however long the process has run"
    );
}

// ---- the container-restart overlay

fn entry(service: &str, state: HealthState) -> ServiceHealth {
    ServiceHealth {
        service: service.into(),
        state,
        heartbeat: None,
        last_seen_age_ms: None,
        restarts: 0,
        container_restarts: None,
        needs: None,
    }
}

fn container(service: &str, status: &str, restarts: Option<u64>) -> ContainerStatus {
    ContainerStatus {
        service: service.into(),
        status: status.into(),
        restart_count: restarts,
        ..Default::default()
    }
}

fn stack(services: Vec<ContainerStatus>, ok: bool) -> StackStatus {
    StackStatus {
        docker: DockerState { ok, detail: None },
        services,
    }
}

// @spec CTRL-HEALTH-010
#[test]
fn a_restarting_container_with_no_heartbeat_shows_crash_looping_and_its_count_is_attached() {
    let out = with_container_restarts(
        vec![
            entry("cortex", HealthState::Unknown),
            entry("voice", HealthState::Up),
            entry("chat", HealthState::Down),
        ],
        &stack(
            vec![
                container("cortex", "restarting", Some(4)),
                ContainerStatus {
                    health: Some("healthy".into()),
                    ..container("voice", "running", Some(0))
                },
                ContainerStatus {
                    exit_code: Some(1),
                    ..container("chat", "exited", Some(CRASH_LOOP_RESTARTS as u64))
                },
            ],
            true,
        ),
    );
    assert_eq!(
        out.iter()
            .map(|e| (e.service.as_str(), e.state, e.container_restarts))
            .collect::<Vec<_>>(),
        [
            ("cortex", HealthState::CrashLooping, Some(4)),
            ("voice", HealthState::Up, Some(0)),
            (
                "chat",
                HealthState::CrashLooping,
                Some(CRASH_LOOP_RESTARTS as u64)
            )
        ]
    );
}

// @spec CTRL-HEALTH-010
#[test]
fn a_healthy_or_merely_restarted_service_keeps_its_state_and_counts_below_the_threshold_do_not_loop()
 {
    let out = with_container_restarts(
        vec![
            entry("cortex", HealthState::Up),
            entry("voice", HealthState::Down),
            entry("avatar", HealthState::Degraded),
            entry("eyes", HealthState::Unknown),
        ],
        &stack(
            vec![
                container("cortex", "restarting", Some(9)), // heartbeat says up: the heartbeat wins
                container("voice", "exited", Some(CRASH_LOOP_RESTARTS as u64 - 1)),
                container("avatar", "restarting", Some(9)),
                container("eyes", "running", Some(20)), // running: the count is history, not a loop
            ],
            true,
        ),
    );
    assert_eq!(
        out.iter().map(|e| e.state).collect::<Vec<_>>(),
        [
            HealthState::Up,
            HealthState::Down,
            HealthState::Degraded,
            HealthState::Unknown
        ]
    );
    assert_eq!(
        out.iter().map(|e| e.container_restarts).collect::<Vec<_>>(),
        [Some(9), Some(2), Some(9), Some(20)]
    );
}

// @spec CTRL-HEALTH-010
#[test]
fn no_docker_or_a_service_with_no_container_row_leaves_the_snapshot_unchanged() {
    let snap = vec![entry("cortex", HealthState::Unknown)];
    assert_eq!(
        with_container_restarts(snap.clone(), &stack(vec![], false)),
        snap
    );
    assert_eq!(
        with_container_restarts(
            snap.clone(),
            &stack(vec![container("redis", "running", Some(3))], true)
        ),
        snap
    );
    assert_eq!(
        with_container_restarts(
            snap,
            &stack(vec![container("cortex", "restarting", None)], true)
        )[0]
        .state,
        HealthState::CrashLooping
    );
}

// @spec CTRL-HEALTH-010
#[test]
fn the_connector_unit_is_matched_to_its_compose_service() {
    let c = clocks(1.0, 1.0);
    let snap: Vec<ServiceHealth> = c
        .tracker()
        .snapshot()
        .into_iter()
        .filter(|e| e.service == "connector-discord")
        .collect();
    assert_eq!(
        snap.len(),
        1,
        "the default known list carries the connector under its service name"
    );
    let out = with_container_restarts(
        snap,
        &stack(
            vec![container("connector-discord", "restarting", Some(3))],
            true,
        ),
    );
    assert_eq!(
        out.iter()
            .map(|e| (e.service.as_str(), e.state, e.container_restarts))
            .collect::<Vec<_>>(),
        [("connector-discord", HealthState::CrashLooping, Some(3))]
    );
}

// ---- needs

fn needs_of(t: &HealthTracker, id: &str) -> Option<Vec<Need>> {
    t.snapshot()
        .into_iter()
        .find(|s| s.service == id)
        .unwrap()
        .needs
}

fn need(service: &str, state: HealthState) -> Need {
    Need {
        service: service.into(),
        state,
    }
}

// @spec MOD-LIFE-001
#[test]
fn a_unit_whose_used_unit_was_never_seen_lists_it_in_needs_as_unknown_and_its_own_state_is_untouched()
 {
    let (_c, mut t) = setup();
    t.ingest(hb("salience", |_| {}), None);
    let s = t
        .snapshot()
        .into_iter()
        .find(|s| s.service == "salience")
        .unwrap();
    assert_eq!(s.state, HealthState::Up);
    assert_eq!(
        s.needs,
        Some(vec![
            need("affect", HealthState::Unknown),
            need("cortex", HealthState::Unknown)
        ])
    );
}

// @spec MOD-LIFE-001
#[test]
fn needs_lists_each_used_unit_that_is_down_stale_crash_looping_or_unknown_and_none_that_is_up_or_degraded()
 {
    let (c, mut t) = setup();
    t.ingest(hb("cortex", |_| {}), None);
    t.ingest(hb("affect", |h| h.state = "degraded".into()), None); // degraded does not count
    t.ingest(hb("salience", |_| {}), None);
    assert_eq!(needs_of(&t, "salience"), Some(vec![]));
    c.advance(16_000.0); // past 3x the 5 s interval: cortex is stale
    t.ingest(hb("affect", |h| h.state = "degraded".into()), None);
    t.ingest(hb("salience", |_| {}), None);
    let s = t
        .snapshot()
        .into_iter()
        .find(|s| s.service == "salience")
        .unwrap();
    assert_eq!(s.state, HealthState::Up);
    assert_eq!(s.needs, Some(vec![need("cortex", HealthState::Stale)]));
    c.advance(40_000.0); // past 10x: down
    t.ingest(hb("affect", |_| {}), None);
    t.ingest(hb("salience", |_| {}), None);
    assert_eq!(
        needs_of(&t, "salience"),
        Some(vec![need("cortex", HealthState::Down)])
    );
}

// @spec MOD-LIFE-001
#[test]
fn a_unit_with_nothing_in_uses_carries_no_needs_and_one_with_every_use_up_carries_an_empty_list() {
    let (_c, mut t) = setup();
    for id in ["salience", "affect", "memory", "cortex", "tools"] {
        t.ingest(hb(id, |_| {}), None);
    }
    assert_eq!(needs_of(&t, "chat"), None);
    assert_eq!(needs_of(&t, "cortex"), Some(vec![]));
}

// @spec MOD-LIFE-001
#[test]
fn with_needs_recomputes_from_the_states_in_the_snapshot_it_is_given_so_a_compose_overlays_crash_looping_counts()
 {
    let (_c, mut t) = setup();
    t.ingest(hb("avatar", |_| {}), None);
    let overlaid = with_container_restarts(
        t.snapshot(),
        &stack(vec![container("voice", "restarting", Some(4))], true),
    );
    assert_eq!(
        overlaid
            .iter()
            .find(|s| s.service == "voice")
            .unwrap()
            .state,
        HealthState::CrashLooping
    );
    let after = with_needs(overlaid, service_manifest());
    assert_eq!(
        after.iter().find(|s| s.service == "avatar").unwrap().needs,
        Some(vec![need("voice", HealthState::CrashLooping)])
    );
}

// @spec CTRL-HEALTH-005
#[test]
fn the_json_of_an_entry_has_the_typescript_shape() {
    let (c, mut t) = setup();
    t.ingest(
        chat(|h| h.deps = vec![("twitch".into(), "ok".into())]),
        None,
    );
    c.advance(1000.0);
    let j = t.get("chat").to_json();
    assert_eq!(j["service"], "chat");
    assert_eq!(j["state"], "up");
    assert_eq!(j["restarts"], 1);
    assert_eq!(j["lastSeenAgeMs"], 1000);
    assert_eq!(j["heartbeat"]["startedAt"], 1000);
    assert_eq!(j["heartbeat"]["deps"], serde_json::json!({"twitch": "ok"}));
    assert!(
        j.get("needs").is_none()
            && j.get("containerRestarts").is_none()
            && j["heartbeat"].get("detail").is_none()
    );
    let unknown = t.get("voice").to_json();
    assert_eq!(
        unknown,
        serde_json::json!({"service": "voice", "state": "unknown", "restarts": 0})
    );
}

// @spec MOD-MAN-006
#[test]
fn the_default_known_services_are_the_manifests_application_unit_ids_with_no_list_of_the_trackers_own()
 {
    let c = clocks(0.0, 0.0);
    let t = c.tracker_known(None);
    let known: Vec<String> = t.snapshot().into_iter().map(|s| s.service).collect();
    assert_eq!(known, app_service_ids());
    // The manifest is the source: every unit known by default is one of its units, and none is infrastructure.
    for id in &known {
        let def = service_manifest().iter().find(|d| d.id == id.as_str());
        assert!(def.is_some_and(|d| !d.infra), "{id}");
    }
}
