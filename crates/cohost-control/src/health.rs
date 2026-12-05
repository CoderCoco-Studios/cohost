//! Per-service health derived from heartbeats on the tracker's own monotonic receive-time clock, so neither clock skew between
//! containers nor a wall-clock step is relevant (CTRL-HEALTH-001 to 011). Derived states are never published.

use crate::manifest::{ServiceDef, app_service_ids, service_manifest};
use crate::stack::StackStatus;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Instant;

pub const STALE_FACTOR: f64 = 3.0;
pub const DOWN_FACTOR: f64 = 10.0;
pub const CRASH_LOOP_WINDOW_MS: f64 = 60_000.0;
pub const CRASH_LOOP_RESTARTS: usize = 3;

/// The data of a `service.heartbeat` event.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeartbeatData {
    pub service: String,
    pub instance: String,
    pub pid: f64,
    pub version: String,
    pub started_at: f64,
    /// `starting`, `ready`, `degraded` or `stopping`.
    pub state: String,
    /// Each dependency's status (`ok`, `down` or `n/a`), in the order the service published them.
    pub deps: Vec<(String, String)>,
    pub mode: String,
    pub detail: Option<String>,
    pub interval_ms: f64,
}

impl HeartbeatData {
    /// The heartbeat a JSON object holds; `None` when a field the schema requires is missing or has the wrong type.
    pub fn from_json(v: &Value) -> Option<Self> {
        let deps = v["deps"]
            .as_object()?
            .iter()
            .map(|(k, d)| Some((k.clone(), d.as_str()?.to_string())))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            service: v["service"].as_str()?.to_string(),
            instance: v["instance"].as_str()?.to_string(),
            pid: v["pid"].as_f64()?,
            version: v["version"].as_str()?.to_string(),
            started_at: v["startedAt"].as_f64()?,
            state: v["state"].as_str()?.to_string(),
            deps,
            mode: v["mode"].as_str()?.to_string(),
            detail: v["detail"].as_str().map(String::from),
            interval_ms: v["intervalMs"].as_f64()?,
        })
    }

    fn deps_json(&self) -> Value {
        Value::Object(
            self.deps
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect::<Map<_, _>>(),
        )
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("service".into(), self.service.clone().into());
        m.insert("instance".into(), self.instance.clone().into());
        m.insert("pid".into(), num(self.pid));
        m.insert("version".into(), self.version.clone().into());
        m.insert("startedAt".into(), num(self.started_at));
        m.insert("state".into(), self.state.clone().into());
        m.insert("deps".into(), self.deps_json());
        m.insert("mode".into(), self.mode.clone().into());
        if let Some(d) = &self.detail {
            m.insert("detail".into(), d.clone().into());
        }
        m.insert("intervalMs".into(), num(self.interval_ms));
        Value::Object(m)
    }
}

/// A JSON number as JavaScript prints one: a whole number as an integer.
pub(crate) fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthState {
    Up,
    Degraded,
    Stale,
    Down,
    Unknown,
    CrashLooping,
}

impl HealthState {
    pub fn as_str(self) -> &'static str {
        match self {
            HealthState::Up => "up",
            HealthState::Degraded => "degraded",
            HealthState::Stale => "stale",
            HealthState::Down => "down",
            HealthState::Unknown => "unknown",
            HealthState::CrashLooping => "crash-looping",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub service: String,
    pub state: HealthState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServiceHealth {
    pub service: String,
    pub state: HealthState,
    /// Latest heartbeat, if any has ever been seen.
    pub heartbeat: Option<HeartbeatData>,
    /// ms since the latest heartbeat was received (tracker clock).
    pub last_seen_age_ms: Option<f64>,
    /// Distinct `startedAt` values first seen within the last 60 s.
    pub restarts: usize,
    /// The container's Compose restart count, when a stack status supplied one (`with_container_restarts`).
    pub container_restarts: Option<u64>,
    /// Present on a unit that declares `uses`: each used unit whose derived state is `down`, `stale`, `crash-looping` or `unknown` (empty when
    /// every one is fine). An annotation only: the unit's own `state` never changes because of it.
    pub needs: Option<Vec<Need>>,
}

impl ServiceHealth {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("service".into(), self.service.clone().into());
        m.insert("state".into(), self.state.as_str().into());
        if let Some(h) = &self.heartbeat {
            m.insert("heartbeat".into(), h.to_json());
        }
        if let Some(a) = self.last_seen_age_ms {
            m.insert("lastSeenAgeMs".into(), num(a));
        }
        m.insert("restarts".into(), Value::from(self.restarts as u64));
        if let Some(c) = self.container_restarts {
            m.insert("containerRestarts".into(), Value::from(c));
        }
        if let Some(n) = &self.needs {
            m.insert(
                "needs".into(),
                Value::Array(
                    n.iter()
                        .map(|n| json!({"service": n.service, "state": n.state.as_str()}))
                        .collect(),
                ),
            );
        }
        Value::Object(m)
    }
}

fn is_needy(s: HealthState) -> bool {
    matches!(
        s,
        HealthState::Down | HealthState::Stale | HealthState::CrashLooping | HealthState::Unknown
    )
}

/// Adds `needs` to each entry of a snapshot from the states in that same snapshot (a used unit absent from it counts as `unknown`). Pure and
/// idempotent, so a layer that changes states afterwards calls it again.
// @spec MOD-LIFE-001
pub fn with_needs(snapshot: Vec<ServiceHealth>, manifest: &[ServiceDef]) -> Vec<ServiceHealth> {
    let state: HashMap<String, HealthState> = snapshot
        .iter()
        .map(|s| (s.service.clone(), s.state))
        .collect();
    snapshot
        .into_iter()
        .map(|mut entry| {
            entry.needs = None;
            let uses: &[&str] = manifest
                .iter()
                .find(|u| u.id == entry.service)
                .map_or(&[], |u| u.uses);
            if uses.is_empty() {
                return entry;
            }
            let needs = uses
                .iter()
                .map(|s| Need {
                    service: s.to_string(),
                    state: state.get(*s).copied().unwrap_or(HealthState::Unknown),
                })
                .filter(|n| is_needy(n.state))
                .collect();
            entry.needs = Some(needs);
            entry
        })
        .collect()
}

type Clock = Box<dyn Fn() -> f64 + Send + Sync>;

#[derive(Default)]
pub struct HealthTrackerOptions {
    /// Monotonic clock in ms (default: milliseconds since the process first asked); every age is measured on it.
    pub now: Option<Clock>,
    /// Wall clock in ms (default: the system's); read only to age seeded history, whose `ts` is a wall-clock stamp.
    pub wall: Option<Clock>,
    /// Service names always listed in snapshots (default `app_service_ids()`).
    pub known: Option<Vec<String>>,
}

struct Entry {
    hb: HeartbeatData,
    received_at: f64,
    /// First time each distinct startedAt was seen (receive clock).
    starts: Vec<(f64, f64)>,
}

/// The monotonic clock of a process: milliseconds since the first time anything asked, which, as `performance.now()` does, starts near 0.
fn process_monotonic_ms() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

fn system_wall_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

type Listener = Box<dyn FnMut(&[ServiceHealth]) + Send>;

/// Derives per-service health from heartbeats using its own monotonic receive-time clock. Derived states are never published.
// @spec CTRL-HEALTH-008, CTRL-HEALTH-011
pub struct HealthTracker {
    entries: HashMap<String, Entry>,
    /// The services that have sent a heartbeat, in the order they first did.
    order: Vec<String>,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
    last_keys: HashMap<String, String>,
    now: Clock,
    wall: Clock,
    known: Vec<String>,
}

impl HealthTracker {
    pub fn new(o: HealthTrackerOptions) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            listeners: Vec::new(),
            next_listener: 0,
            last_keys: HashMap::new(),
            now: o.now.unwrap_or_else(|| Box::new(process_monotonic_ms)),
            wall: o.wall.unwrap_or_else(|| Box::new(system_wall_ms)),
            known: o
                .known
                .unwrap_or_else(|| app_service_ids().into_iter().map(String::from).collect()),
        }
    }

    /// Record a heartbeat. `at` (on the tracker's monotonic clock) defaults to now; `seed` passes a past time.
    pub fn ingest(&mut self, hb: HeartbeatData, at: Option<f64>) {
        let now = (self.now)();
        let at = at.unwrap_or(now);
        let prev = self.entries.get(&hb.service);
        let mut starts: Vec<(f64, f64)> = prev.map(|p| p.starts.clone()).unwrap_or_default();
        if !starts.iter().any(|(s, _)| *s == hb.started_at) {
            starts.push((hb.started_at, at));
        }
        // Keep a bounded history: starts older than the window can never matter again.
        let cutoff = now - CRASH_LOOP_WINDOW_MS;
        // An older replayed heartbeat must not overwrite a newer one.
        let newer = match prev {
            Some(p) if p.received_at > at => p.hb.clone(),
            _ => hb.clone(),
        };
        // The current process's start is kept even when old, so it is not re-counted as a restart.
        let kept: Vec<(f64, f64)> = starts
            .into_iter()
            .filter(|(started, seen)| *seen >= cutoff || *started == newer.started_at)
            .collect();
        let received_at = prev.map_or(at, |p| at.max(p.received_at));
        if !self.entries.contains_key(&hb.service) {
            self.order.push(hb.service.clone());
        }
        self.entries.insert(
            hb.service,
            Entry {
                hb: newer,
                received_at,
                starts: kept,
            },
        );
        self.notify();
    }

    /// Feed history oldest-first (e.g. `recent_health`). Each record's wall-clock `ts` becomes a monotonic receive time `now - max(0, wall_now - ts)`:
    /// a stamp in the future (a publisher clock ahead of this one) counts as received now. The receive times are kept as they come, negative
    /// for a freshly started process, never floored at zero.
    // @spec CTRL-HEALTH-007, CTRL-HEALTH-009, CTRL-HEALTH-011
    pub fn seed(&mut self, history: Vec<(f64, HeartbeatData)>) {
        let wall_now = (self.wall)();
        let mono_now = (self.now)();
        for (ts, data) in history {
            self.ingest(data, Some(mono_now - (wall_now - ts).max(0.0)));
        }
    }

    /// Re-derive states (staleness is time-based) and notify listeners if anything changed.
    pub fn tick(&mut self) {
        self.notify();
    }

    pub fn on_change(&mut self, listener: Listener) -> u64 {
        self.next_listener += 1;
        self.listeners.push((self.next_listener, listener));
        self.next_listener
    }

    pub fn off_change(&mut self, id: u64) {
        self.listeners.retain(|(i, _)| *i != id);
    }

    pub fn get(&self, service: &str) -> ServiceHealth {
        self.derive(service)
    }

    /// Every known service plus any other that has sent a heartbeat.
    // @spec CTRL-HEALTH-005
    pub fn snapshot(&self) -> Vec<ServiceHealth> {
        let mut names: Vec<&String> = self.known.iter().collect();
        for s in &self.order {
            if !names.contains(&s) {
                names.push(s);
            }
        }
        with_needs(
            names.into_iter().map(|s| self.derive(s)).collect(),
            service_manifest(),
        )
    }

    // @spec CTRL-HEALTH-001, CTRL-HEALTH-002, CTRL-HEALTH-003, CTRL-HEALTH-004
    fn derive(&self, service: &str) -> ServiceHealth {
        let Some(e) = self.entries.get(service) else {
            return ServiceHealth {
                service: service.into(),
                state: HealthState::Unknown,
                heartbeat: None,
                last_seen_age_ms: None,
                restarts: 0,
                container_restarts: None,
                needs: None,
            };
        };
        let now = (self.now)();
        let age = (now - e.received_at).max(0.0);
        let restarts = e
            .starts
            .iter()
            .filter(|(_, seen)| now - seen <= CRASH_LOOP_WINDOW_MS)
            .count();
        let hb = &e.hb;
        let state = if restarts >= CRASH_LOOP_RESTARTS {
            HealthState::CrashLooping
        } else if hb.state == "stopping" || age > DOWN_FACTOR * hb.interval_ms {
            HealthState::Down
        } else if age > STALE_FACTOR * hb.interval_ms {
            HealthState::Stale
        } else if hb.state == "degraded"
            || hb.state == "starting"
            || hb.deps.iter().any(|(_, d)| d == "down")
        {
            HealthState::Degraded
        } else {
            HealthState::Up
        };
        ServiceHealth {
            service: service.into(),
            state,
            heartbeat: Some(hb.clone()),
            last_seen_age_ms: Some(age),
            restarts,
            container_restarts: None,
            needs: None,
        }
    }

    /// The snapshot, when something a listener would see changed since the last call that looked: a state, the restart count, or the
    /// heartbeat's state, mode, detail, dependencies or instance (the age alone is not part of the key).
    // @spec CTRL-HEALTH-006
    pub fn take_change(&mut self) -> Option<Vec<ServiceHealth>> {
        let snap = self.snapshot();
        let mut changed = false;
        for s in &snap {
            let key = match &s.heartbeat {
                Some(h) => format!(
                    "{}|{}|{}|{}|{}|{}|{}",
                    s.state.as_str(),
                    s.restarts,
                    h.state,
                    h.mode,
                    h.detail.as_deref().unwrap_or(""),
                    h.deps_json(),
                    h.instance
                ),
                None => format!("{}|{}|", s.state.as_str(), s.restarts),
            };
            if self.last_keys.get(&s.service) != Some(&key) {
                self.last_keys.insert(s.service.clone(), key);
                changed = true;
            }
        }
        changed.then_some(snap)
    }

    // @spec CTRL-HEALTH-006
    fn notify(&mut self) {
        if self.listeners.is_empty() {
            return;
        }
        if let Some(snap) = self.take_change() {
            for (_, l) in &mut self.listeners {
                l(&snap);
            }
        }
    }
}

/// Overlays Compose container facts on a snapshot: each entry whose container has a restart count gets `container_restarts`, and an entry the
/// heartbeats cannot vouch for (`unknown`, `stale`, `down`) whose container is restarting, or is down after at least `CRASH_LOOP_RESTARTS`
/// restarts, is reported `crash-looping`. This catches a service that dies before its first heartbeat. Pure; a status without Docker changes
/// nothing.
// @spec CTRL-HEALTH-010
pub fn with_container_restarts(
    snapshot: Vec<ServiceHealth>,
    status: &StackStatus,
) -> Vec<ServiceHealth> {
    if !status.docker.ok {
        return snapshot;
    }
    let before: Vec<HealthState> = snapshot.iter().map(|e| e.state).collect();
    let overlaid: Vec<ServiceHealth> = snapshot
        .into_iter()
        .map(|mut entry| {
            let Some(c) = status.services.iter().rfind(|c| c.service == entry.service) else {
                return entry;
            };
            if c.restart_count.is_some() {
                entry.container_restarts = c.restart_count;
            }
            let unvouched = matches!(
                entry.state,
                HealthState::Unknown | HealthState::Stale | HealthState::Down
            );
            let looping = c.status == "restarting"
                || (c.status != "running"
                    && c.restart_count.unwrap_or(0) >= CRASH_LOOP_RESTARTS as u64);
            if unvouched && looping {
                entry.state = HealthState::CrashLooping;
            }
            entry
        })
        .collect();
    // A state the overlay changed can change another unit's needs; recompute only then, so an untouched snapshot stays as it came.
    if overlaid.iter().zip(&before).any(|(e, b)| e.state != *b) {
        with_needs(overlaid, service_manifest())
    } else {
        overlaid
    }
}
