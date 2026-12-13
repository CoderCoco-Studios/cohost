//! The live `/ws` feed: what each socket is sent on connect (the `services` and `stack` snapshots, the progress record, the build log's
//! snapshot, the replay of recent events) and afterwards (bus events, `services`, `stack`, `stack-progress` and `stack-log`), the
//! bus tails that feed it and the per-socket queues it writes through. As DASH-SRV-FEED specifies
//! (DASH-SRV-FEED-001 to -010, DASH-SET-FEED-011, DASH-HOST-FEED-013 to -017, DASH-SRV-HTTP-012).
//!
//! The feed knows its sockets only as queues (`Outbox`) and a redaction flag, so what it decides is tested without a socket.
mod outbox;
mod redact;

pub use outbox::{Frame, Outbox, QUEUE_CAP, run_writer};
pub use redact::redact_event;

use crate::bus::BusPort;
use crate::events::{Event, Json, Text, decode};
use cohost_bus::BusError;
use cohost_bus::transport::{EventStream, RawEntry};
use cohost_control::health::{HealthTracker, HealthTrackerOptions, HeartbeatData, ServiceHealth};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::Dispatch;
use tracing::instrument::WithSubscriber;

/// The queued bytes above which a socket is sent no `stack-log` delta (DASH-HOST-FEED-016).
pub const LOG_BACKLOG_MAX: usize = 1_048_576;
/// How often a socket that missed deltas is checked for a drained queue, in ms (DASH-HOST-FEED-016).
pub const LOG_FLUSH_MS: u64 = 100;

const RETRY_BASE_MS: u64 = 250;
const RETRY_MAX_MS: u64 = 30_000;
/// How many entries of the events stream a connecting client is replayed, and of the health stream the tracker is seeded from.
const REPLAY_COUNT: usize = 60;
const SEED_COUNT: usize = 500;
/// A tail's read: up to this many entries, blocking for up to this long.
const TAIL_COUNT: usize = 100;
const TAIL_BLOCK_MS: u64 = 5000;

/// Events that carry viewer-note text (health and family notes included): never sent to a `/ws` client, live or replayed.
// @spec DASH-SRV-FEED-007
const WITHHELD: [&str; 4] = [
    "memory.notes.request",
    "memory.notes.reply",
    "memory.viewers.request",
    "memory.viewers.reply",
];

fn forwardable(ev: &Event) -> bool {
    ev.event_type != "service.heartbeat" && !WITHHELD.contains(&ev.event_type.as_str())
}

/// Whether the bus answers, as the stack message reports it (DASH-SRV-FEED-009).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusReach {
    Connected,
    Unreachable,
}

impl BusReach {
    pub fn as_str(self) -> &'static str {
        match self {
            BusReach::Connected => "connected",
            BusReach::Unreachable => "unreachable",
        }
    }
}

/// A `stack-log` message's body: a delta, or with `reset` a snapshot of the record's terminal (DASH-HOST-FEED-014, -015).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackLogBody {
    pub run: u64,
    pub seq: u64,
    pub reset: bool,
    pub data: String,
}

/// The stack as the feed reads it (DSRV-FEED-001): the stack controller implements it and tells the feed of each change through
/// `Feed::stack_changed`, `Feed::stack_progress` and `Feed::stack_log`.
///
/// What the controller must honor:
/// - The feed calls the methods below with its own lock held, so they must not call back into the feed, and the controller calls
///   `stack_changed`, `stack_progress` and `stack_log` without holding a lock of its own that these methods take: the feed's lock
///   is taken inside those calls, and a controller lock held across them would be taken in the opposite order by `connect`.
/// - A snapshot taken between the controller's update of its log and its `stack_log` call holds that delta, and the delta then
///   follows it on the same socket, so a delta whose `seq` is at or below its snapshot's can arrive. The page ignores every
///   `stack-log` that is not the next `seq` of its run (DASH-HOST-UI-072), so the repeat is harmless and the feed does not filter it.
///   The Node server does not repeat a delta (it takes the snapshot in order with the write that sends the delta), so this is a
///   difference of the feed's, not a copy.
pub trait StackSource: Send + Sync {
    /// The `GET /stack` body, with the bus's reachability as the feed has it.
    fn snapshot(&self, bus: BusReach) -> Value;
    /// The launch progress record (DASH-HOST-STACK-011); `None` before the first.
    fn progress(&self) -> Option<Value>;
    /// A snapshot of the record's build terminal, in order with the deltas sent so far (DASH-HOST-FEED-014); `None` without one.
    fn log_snapshot(&self) -> Option<StackLogBody>;
    /// The ids of the units the latest stack status shows running: none when Docker is unavailable (DSRV-FEED-005). Read by the routes
    /// that offer a restart (`PUT /avatar/expressions`), never with the feed's lock held.
    fn running_units(&self) -> Vec<String>;
    /// Applied to every `services` snapshot before it is sent (the Compose restart counts, DASH-SRV-FEED-010).
    fn decorate(&self, services: Vec<ServiceHealth>) -> Vec<ServiceHealth> {
        services
    }
    /// Asks the stack to recompute its snapshot, which holds the bus's reachability, and tell its listeners when it differs from the
    /// last one told (a flip of the bus, DASH-SRV-FEED-008). `true` when the stack has listeners that carry the change to the feed; a
    /// stack without any answers `false` and the feed pushes the change itself.
    fn refresh_stack(&self) -> bool {
        false
    }
}

/// The stack before a controller is attached: Docker unreachable because nothing has probed it, no action, no result, no container,
/// no progress record and no build log (DSRV-FEED-001), and no unit running (DSRV-FEED-004).
// @spec DSRV-FEED-001, DSRV-FEED-004
pub struct IdleStack;

impl StackSource for IdleStack {
    fn snapshot(&self, bus: BusReach) -> Value {
        json!({
            "state": "docker-unavailable",
            "docker": {"ok": false, "detail": "stack status has not been probed yet"},
            "bus": bus.as_str(),
            "action": null,
            "last": null,
            "services": [],
        })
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
}

/// A callback the feed runs for each event of one kind.
pub type Hook<T> = Arc<dyn Fn(&T) + Send + Sync>;

/// What the feed hands to the parts of the server that are built later (DSRV-FEED-002); each hook runs for every event of its kind, a
/// withheld one included, and none needs a consumer.
#[derive(Default, Clone)]
pub struct Hooks {
    /// A `memory.viewers.reply` seen on the stream (the Viewers routes wait on these); the feed itself never forwards it.
    pub viewers_reply: Option<Hook<Event>>,
    /// The driver of each `avatar.state` seen on the stream (the renderer relay's state comes from it, DASH-AV-AVR-020).
    pub avatar_state: Option<Hook<str>>,
    /// Every heartbeat, seeded and live (the credentials re-delivery follows them).
    pub heartbeat: Option<Hook<HeartbeatData>>,
}

pub struct FeedOptions {
    pub bus: Arc<dyn BusPort>,
    pub stack: Arc<dyn StackSource>,
    pub tracker: HealthTracker,
    pub hooks: Hooks,
    /// How many recent events a connecting client is replayed.
    pub replay: usize,
    /// How often staleness is re-evaluated and pushed.
    pub tick: Duration,
}

impl FeedOptions {
    pub fn new(bus: Arc<dyn BusPort>) -> FeedOptions {
        FeedOptions {
            bus,
            stack: Arc::new(IdleStack),
            tracker: HealthTracker::new(HealthTrackerOptions::default()),
            hooks: Hooks::default(),
            replay: REPLAY_COUNT,
            tick: Duration::from_millis(1000),
        }
    }
}

/// What the server's start is given to wire the feed: another bus than Redis (a test's), the Redis URL, the stack, the hooks and the
/// cap of a socket's queue. Every field is optional.
#[derive(Default)]
pub struct FeedConfig {
    pub bus: Option<Arc<dyn BusPort>>,
    /// The Redis URL; `REDIS_URL`, or Redis on its default port, when absent. Not read when `bus` is given.
    pub redis_url: Option<String>,
    pub stack: Option<Arc<dyn StackSource>>,
    pub hooks: Hooks,
    /// The bytes that may be queued for one socket (DSRV-WS-004); `QUEUE_CAP` when absent.
    pub queue_cap: Option<usize>,
}

pub type ClientId = u64;

#[derive(PartialEq, Eq)]
enum LogState {
    /// Sent every delta.
    Live,
    /// Over the backlog limit: sent nothing until its queue drains (DASH-HOST-FEED-016).
    Waiting,
}

struct Client {
    out: Arc<Outbox>,
    /// Whether its tool events go redacted and it is sent no progress, build log or host helpers (DASH-SET-FEED-011,
    /// DASH-HOST-HELPER-009).
    redact: bool,
    /// While its replay is read: the live events that landed meanwhile, and the bytes of their text, which the socket's queue counts
    /// toward its cap (`Outbox::hold`) so that a replay read that hangs cannot grow them without end (DSRV-WS-004).
    replaying: Option<Vec<Event>>,
    held_bytes: usize,
    log: LogState,
}

struct Inner {
    clients: HashMap<ClientId, Client>,
    next_id: ClientId,
    tracker: HealthTracker,
    /// Whether changes of the tracker are pushed (after the seed, as the tracker's `onChange` is attached).
    observing: bool,
    bus: BusReach,
    /// The last `stack` message told, so an unchanged state is told once.
    last_stack: Option<String>,
    /// The latest `helpers` message the host helpers told (DASH-HOST-HELPER-009); none before a server tells one.
    helpers: Option<String>,
    flush: Option<JoinHandle<()>>,
    tasks: Vec<JoinHandle<()>>,
    stopped: bool,
}

struct Shared {
    bus: Arc<dyn BusPort>,
    stack: Arc<dyn StackSource>,
    hooks: Hooks,
    replay: usize,
    tick: Duration,
    dispatch: Dispatch,
    inner: Mutex<Inner>,
    stop: watch::Sender<bool>,
    /// How many socket tasks run (`Feed::socket`), so a stop can wait until every one has ended.
    sockets: watch::Sender<usize>,
}

/// One `/ws` socket's task, from the accepted upgrade until the socket is gone; held for as long as it runs.
pub struct Socket(Feed);

impl Drop for Socket {
    fn drop(&mut self) {
        self.0.0.sockets.send_modify(|n| *n -= 1);
    }
}

#[derive(Clone)]
pub struct Feed(Arc<Shared>);

fn services_message(services: &[ServiceHealth]) -> String {
    json!({"type": "services", "services": services.iter().map(ServiceHealth::to_json).collect::<Vec<_>>()}).to_string()
}

/// `{type, ...body}` for a body that is an object.
fn typed(kind: &str, body: &Value) -> String {
    let mut m = Map::new();
    m.insert("type".into(), kind.into());
    if let Some(o) = body.as_object() {
        for (k, v) in o {
            m.insert(k.clone(), v.clone());
        }
    }
    Value::Object(m).to_string()
}

fn log_message(m: &StackLogBody) -> String {
    if m.reset {
        json!({"type": "stack-log", "run": m.run, "seq": m.seq, "reset": true, "data": m.data})
            .to_string()
    } else {
        json!({"type": "stack-log", "run": m.run, "seq": m.seq, "data": m.data}).to_string()
    }
}

/// The text of an event for a socket: redacted for one that redacts, `replay: true` last for a replayed one.
fn event_text(ev: &Event, redact: bool, replay: bool) -> String {
    let ev = if redact {
        redact_event(ev.clone())
    } else {
        ev.clone()
    };
    if !replay {
        return ev.to_json();
    }
    let mut v = ev.into_value();
    if let Json::Obj(m) = &mut v {
        m.push(("replay".into(), Json::Bool(true)));
    }
    v.stringify()
}

/// The heartbeat an event holds, read from the crate's own value, which keeps what a `serde_json` value cannot (text with a lone
/// surrogate). `HeartbeatData` holds Rust strings, so such text reaches the tracker with each lone surrogate as U+FFFD; the
/// heartbeat itself is never dropped for it. `None` when a field the schema requires is missing or has the wrong type.
fn heartbeat_of(ev: &Event) -> Option<HeartbeatData> {
    let text = |key: &str| match ev.data.get(key)? {
        Json::Str(t) => Some(lossy(t)),
        _ => None,
    };
    let number = |key: &str| match ev.data.get(key)? {
        Json::Num(n) => Some(*n),
        _ => None,
    };
    let Json::Obj(members) = ev.data.get("deps")? else {
        return None;
    };
    let deps = members
        .iter()
        .map(|(k, v)| match v {
            Json::Str(t) => Some((lossy(k), lossy(t))),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(HeartbeatData {
        service: text("service")?,
        instance: text("instance")?,
        pid: number("pid")?,
        version: text("version")?,
        started_at: number("startedAt")?,
        state: text("state")?,
        deps,
        mode: text("mode")?,
        detail: text("detail"),
        interval_ms: number("intervalMs")?,
    })
}

fn lossy(t: &Text) -> String {
    match t {
        Text::Utf8(s) => s.clone(),
        Text::Wide(units) => String::from_utf16_lossy(units),
    }
}

fn retry_delay(failures: u32) -> Duration {
    Duration::from_millis(
        RETRY_MAX_MS.min(RETRY_BASE_MS.saturating_mul(1u64 << (failures - 1).min(30))),
    )
}

impl Feed {
    pub fn new(o: FeedOptions) -> Feed {
        let (stop, _) = watch::channel(false);
        Feed(Arc::new(Shared {
            bus: o.bus,
            stack: o.stack,
            hooks: o.hooks,
            replay: o.replay,
            tick: o.tick,
            dispatch: tracing::dispatcher::get_default(Clone::clone),
            inner: Mutex::new(Inner {
                clients: HashMap::new(),
                next_id: 1,
                tracker: o.tracker,
                observing: false,
                bus: BusReach::Connected,
                last_stack: None,
                helpers: None,
                flush: None,
                tasks: Vec::new(),
                stopped: false,
            }),
            stop,
            sockets: watch::channel(0).0,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn spawn(&self, f: impl std::future::Future<Output = ()> + Send + 'static) -> JoinHandle<()> {
        tokio::spawn(f.with_subscriber(self.0.dispatch.clone()))
    }

    /// The ids of the units the stack reports running (DSRV-FEED-005).
    pub fn running_units(&self) -> Vec<String> {
        self.0.stack.running_units()
    }

    /// The stack snapshot `GET /stack` answers, with the bus's reachability as the feed has it.
    pub fn stack_snapshot(&self) -> Value {
        let bus = self.bus_state();
        self.0.stack.snapshot(bus)
    }

    /// The bus's reachability as the stack message reports it (DASH-SRV-FEED-009).
    pub fn bus_state(&self) -> BusReach {
        self.lock().bus
    }

    /// Becomes true when the feed stops: a socket task ends then, dropping its connection (DSRV-WS-008).
    pub fn stopped(&self) -> watch::Receiver<bool> {
        self.0.stop.subscribe()
    }

    pub fn client_count(&self) -> usize {
        self.lock().clients.len()
    }

    /// Counts a socket task from now until the returned guard is dropped (the connection with it).
    pub fn socket(&self) -> Socket {
        self.0.sockets.send_modify(|n| *n += 1);
        Socket(self.clone())
    }

    /// How many socket tasks run.
    pub fn sockets(&self) -> usize {
        *self.0.sockets.borrow()
    }

    /// The `services` list as the feed sends it: every known service with its derived state and the stack's Compose restart counts
    /// applied (DASH-SRV-FEED-006, DASH-SRV-FEED-010).
    // @spec DSRV-RTE-005
    pub fn services(&self) -> Vec<ServiceHealth> {
        self.services_of(&self.lock())
    }

    fn services_of(&self, g: &Inner) -> Vec<ServiceHealth> {
        self.0.stack.decorate(g.tracker.snapshot())
    }

    fn services_text(&self, g: &Inner) -> String {
        services_message(&self.services_of(g))
    }

    fn broadcast(g: &Inner, text: &str) {
        for c in g.clients.values() {
            if c.out.is_open() {
                c.out.send(text.to_owned());
            }
        }
    }

    // ---------------------------------------------------------------------------------------------------------- connect

    /// Registers a socket, or none when the feed has stopped (the socket is then dropped without a close frame, DSRV-WS-008): its
    /// `services` snapshot, then the `stack` snapshot, then the progress record and the build log's snapshot
    /// when it is not redacted, are queued before the call returns, so no broadcast can reach it ahead of them; the socket is left
    /// replaying, which holds live events until `replay` has run (DASH-SRV-FEED-001, DASH-SRV-FEED-008, DASH-HOST-FEED-013,
    /// DASH-HOST-FEED-014).
    // @spec DASH-SRV-FEED-001, DASH-SRV-FEED-008, DASH-SET-FEED-011, DASH-HOST-FEED-013, DASH-HOST-FEED-014
    pub fn connect(&self, redact: bool, out: Arc<Outbox>) -> Option<ClientId> {
        let mut g = self.lock();
        if g.stopped {
            return None;
        }
        out.send(self.services_text(&g));
        out.send(typed("stack", &self.0.stack.snapshot(g.bus)));
        // The host helpers, after the stack, to a socket that is not redacted (DASH-HOST-HELPER-009); a feed no server told of any
        // sends none.
        if !redact && let Some(helpers) = &g.helpers {
            out.send(helpers.clone());
        }
        if !redact && let Some(p) = self.0.stack.progress() {
            out.send(typed("stack-progress", &p));
            if let Some(s) = self.0.stack.log_snapshot() {
                out.send(log_message(&s));
            }
        }
        let id = g.next_id;
        g.next_id += 1;
        g.clients.insert(
            id,
            Client {
                out,
                redact,
                replaying: Some(Vec::new()),
                held_bytes: 0,
                log: LogState::Live,
            },
        );
        Some(id)
    }

    /// The recent events for a socket, oldest first and marked `replay`, then the live events held meanwhile that the replay did not
    /// hold, unmarked; the held ones are sent also when the read failed, which is then the error (DASH-SRV-FEED-001, DASH-SRV-HTTP-012).
    // @spec DASH-SRV-FEED-001, DASH-SRV-FEED-007, DASH-SET-FEED-011, DASH-SRV-HTTP-012
    pub async fn replay(&self, id: ClientId) -> Result<(), BusError> {
        let read = self.0.bus.recent(EventStream::Events, self.0.replay).await;
        let mut g = self.lock();
        let Some(c) = g.clients.get_mut(&id) else {
            return read.map(|_| ());
        };
        let held = c.replaying.take().unwrap_or_default();
        c.out.release(std::mem::take(&mut c.held_bytes));
        let mut sent: HashSet<String> = HashSet::new();
        if let Ok(raw) = &read {
            for ev in raw.iter().filter_map(decode).filter(forwardable) {
                if c.out.is_open() {
                    c.out.send(event_text(&ev, c.redact, true));
                }
                sent.insert(ev.id);
            }
        }
        for ev in held {
            if !sent.contains(&ev.id) && c.out.is_open() {
                c.out.send(event_text(&ev, c.redact, false));
            }
        }
        read.map(|_| ())
    }

    /// Forgets a socket whose task ended.
    pub fn disconnect(&self, id: ClientId) {
        if let Some(c) = self.lock().clients.remove(&id) {
            c.out.close();
        }
    }

    // ------------------------------------------------------------------------------------------------------- the stack

    // @spec DSRV-FEED-006
    fn set_bus(&self, next: BusReach) {
        {
            let mut g = self.lock();
            if g.bus == next {
                return;
            }
            g.bus = next;
        }
        // The snapshot holds the bus: the stack's listeners (the feed's push, the credentials re-delivery) hear the flip as any other
        // change of the snapshot (DASH-SRV-FEED-008).
        if !self.0.stack.refresh_stack() {
            self.stack_changed();
        }
    }

    /// Tells every open client the stack state when it differs from the last one told, and a fresh `services` message with it
    /// (DASH-SRV-FEED-008, DASH-SRV-FEED-010). The stack controller calls it for each change of the state, and the feed for each flip
    /// of the bus.
    // @spec DASH-SRV-FEED-008, DASH-SRV-FEED-010
    pub fn stack_changed(&self) {
        let mut g = self.lock();
        if g.stopped {
            return;
        }
        let text = typed("stack", &self.0.stack.snapshot(g.bus));
        if g.last_stack.as_deref() == Some(text.as_str()) {
            return;
        }
        Self::broadcast(&g, &text);
        g.last_stack = Some(text);
        let services = self.services_text(&g);
        Self::broadcast(&g, &services);
    }

    /// Takes the host helpers' list (the `GET /helpers` body's `helpers`), which a connecting client that is not redacted is sent
    /// after the `stack` snapshot, and pushes it to every open client that is not redacted when it differs from the last one told
    /// (DASH-HOST-HELPER-009): a socket of the LAN listener, where `GET /helpers` is a 404, and one of a full surface bound beyond
    /// loopback are sent none. The helpers call it for each change, without holding a lock of their own that the feed's callers take.
    // @spec DASH-HOST-HELPER-009
    pub fn helpers_changed(&self, helpers: &Value) {
        let mut g = self.lock();
        let text = json!({"type": "helpers", "helpers": helpers}).to_string();
        if g.helpers.as_deref() == Some(text.as_str()) {
            return;
        }
        if !g.stopped {
            for c in g.clients.values() {
                if c.out.is_open() && !c.redact {
                    c.out.send(text.clone());
                }
            }
        }
        g.helpers = Some(text);
    }

    /// Pushes the progress record to every open client that is not redacted (DASH-HOST-FEED-013).
    // @spec DASH-HOST-FEED-013
    pub fn stack_progress(&self, progress: Value) {
        let g = self.lock();
        if g.stopped {
            return;
        }
        let text = typed("stack-progress", &progress);
        for c in g.clients.values() {
            if c.out.is_open() && !c.redact {
                c.out.send(text.clone());
            }
        }
    }

    // @spec DASH-HOST-FEED-014, DASH-HOST-FEED-015, DASH-HOST-FEED-016, DASH-HOST-FEED-017
    /// A `stack-log` delta, or with `reset` a new record's empty snapshot: the deltas go to every open client that is not redacted
    /// and not over the backlog limit; one that is waits until its queue drains and is then sent a snapshot in place of what it
    /// missed; a reset goes to every one of them, the waiting ones too.
    pub fn stack_log(&self, m: StackLogBody) {
        let mut g = self.lock();
        if g.stopped {
            return;
        }
        let text = log_message(&m);
        if m.reset {
            for c in g.clients.values_mut() {
                c.log = LogState::Live;
                if c.out.is_open() && !c.redact {
                    c.out.send(text.clone());
                }
            }
            return;
        }
        let mut waiting = false;
        for c in g.clients.values_mut() {
            if !c.out.is_open() || c.redact {
                continue;
            }
            let drained = c.out.queued_bytes() <= LOG_BACKLOG_MAX;
            match (&c.log, drained) {
                (LogState::Waiting, true) => {
                    c.log = LogState::Live;
                    if let Some(s) = self.0.stack.log_snapshot() {
                        c.out.send(log_message(&s)); // the snapshot holds this delta
                    }
                }
                (LogState::Waiting, false) => waiting = true,
                (LogState::Live, false) => {
                    c.log = LogState::Waiting;
                    waiting = true;
                }
                (LogState::Live, true) => {
                    c.out.send(text.clone());
                }
            }
        }
        if waiting && g.flush.is_none() {
            let me = self.clone();
            g.flush = Some(self.spawn(async move { me.flush_loop().await }));
        }
    }

    /// The 100 ms tick that brings a waiting socket back with a snapshot once its queue drained, kept running while any socket waits.
    async fn flush_loop(&self) {
        let mut interval = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_millis(LOG_FLUSH_MS),
            Duration::from_millis(LOG_FLUSH_MS),
        );
        loop {
            interval.tick().await;
            let mut g = self.lock();
            let mut waiting = false;
            for c in g.clients.values_mut() {
                if c.log != LogState::Waiting {
                    continue;
                }
                if !c.out.is_open() || c.redact {
                    c.log = LogState::Live;
                } else if c.out.queued_bytes() <= LOG_BACKLOG_MAX {
                    c.log = LogState::Live;
                    if let Some(s) = self.0.stack.log_snapshot() {
                        c.out.send(log_message(&s));
                    }
                } else {
                    waiting = true;
                }
            }
            if !waiting {
                g.flush = None;
                return;
            }
        }
    }

    // ------------------------------------------------------------------------------------------------ the bus and health

    /// Seeds the tracker from the recent heartbeats, retrying with the bus's backoff while Redis is unreachable, then follows the
    /// two streams and ticks the tracker. Resolves once the tails run, or when `stop` ends the retry (DASH-SRV-FEED-003 to -005,
    /// DASH-SRV-HTTP-012).
    // @spec DASH-SRV-FEED-002, DASH-SRV-FEED-003, DASH-SRV-FEED-004, DASH-SRV-FEED-005, DASH-SRV-FEED-009, DASH-SRV-HTTP-012
    pub async fn start(&self) {
        let mut stop = self.0.stop.subscribe();
        let mut failures: u32 = 0;
        let history = loop {
            if *stop.borrow() {
                return;
            }
            match self.0.bus.recent(EventStream::Health, SEED_COUNT).await {
                Ok(raw) => {
                    self.set_bus(BusReach::Connected);
                    break raw;
                }
                Err(err) => {
                    self.set_bus(BusReach::Unreachable);
                    failures += 1;
                    let delay = retry_delay(failures);
                    tracing::dispatcher::with_default(&self.0.dispatch, || {
                        tracing::warn!(
                            err = %err,
                            delayMs = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                            failures = u64::from(failures),
                            "feed seed failed: Redis is unreachable; retrying"
                        );
                    });
                    if *stop.borrow() {
                        return;
                    }
                    tokio::select! {
                        () = tokio::time::sleep(delay) => {}
                        _ = stop.changed() => return,
                    }
                }
            }
        };
        let seeded: Vec<(String, f64, HeartbeatData)> = history
            .iter()
            .filter_map(decode)
            .filter(|e| e.event_type == "service.heartbeat")
            .filter_map(|e| Some((e.id.clone(), e.ts, heartbeat_of(&e)?)))
            .collect();
        let from_id = seeded
            .last()
            .map_or_else(|| "$".to_owned(), |(id, _, _)| id.clone());
        {
            let mut g = self.lock();
            if g.stopped {
                return;
            }
            g.tracker
                .seed(seeded.iter().map(|(_, ts, hb)| (*ts, hb.clone())).collect());
        }
        for (_, _, hb) in &seeded {
            if let Some(h) = &self.0.hooks.heartbeat {
                h(hb);
            }
        }
        let health = {
            let me = self.clone();
            self.spawn(async move {
                me.tail(EventStream::Health, from_id, "tailHealth read failed")
                    .await
            })
        };
        let events = {
            let me = self.clone();
            self.spawn(async move {
                me.tail(EventStream::Events, "$".into(), "tail read failed")
                    .await
            })
        };
        let tick = {
            let me = self.clone();
            self.spawn(async move { me.tick_loop().await })
        };
        let mut g = self.lock();
        g.observing = true;
        g.tasks.extend([health, events, tick]);
        if g.stopped {
            for t in g.tasks.drain(..) {
                t.abort();
            }
        }
    }

    /// `XREAD` batches from the last id read, until the feed stops: a failed read marks the bus unreachable and waits the capped
    /// doubling delay of the bus's own retry; a read that completes, empty ones included, marks it connected. The id of an entry that
    /// cannot be decoded is still the position (BUS-TAIL-003).
    // @spec DASH-SRV-FEED-002, DASH-SRV-FEED-003, DASH-SRV-FEED-009
    async fn tail(&self, stream: EventStream, from: String, failed: &'static str) {
        let mut stop = self.0.stop.subscribe();
        let mut last = from;
        let mut failures: u32 = 0;
        loop {
            if *stop.borrow() {
                return;
            }
            let read = tokio::select! {
                r = self.0.bus.read(stream, last.clone(), TAIL_COUNT, TAIL_BLOCK_MS) => r,
                _ = stop.changed() => return,
            };
            match read {
                Err(err) => {
                    self.set_bus(BusReach::Unreachable);
                    failures += 1;
                    let delay = retry_delay(failures);
                    tracing::dispatcher::with_default(&self.0.dispatch, || {
                        tracing::warn!(
                            err = %err,
                            delayMs = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                            failures = u64::from(failures),
                            "{failed}"
                        );
                    });
                    tokio::select! {
                        () = tokio::time::sleep(delay) => {}
                        _ = stop.changed() => return,
                    }
                }
                Ok(rows) => {
                    failures = 0;
                    self.set_bus(BusReach::Connected);
                    for raw in rows.unwrap_or_default() {
                        last.clone_from(&raw.id);
                        self.deliver_entry(stream, &raw);
                    }
                }
            }
        }
    }

    fn deliver_entry(&self, stream: EventStream, raw: &RawEntry) {
        let Some(ev) = decode(raw) else { return };
        if stream == EventStream::Health {
            if ev.event_type == "service.heartbeat"
                && let Some(hb) = heartbeat_of(&ev)
            {
                self.heartbeat(hb);
            }
            return;
        }
        // The side handlers see their events before the filter that withholds them from the page.
        if ev.event_type == "memory.viewers.reply"
            && let Some(h) = &self.0.hooks.viewers_reply
        {
            h(&ev);
        }
        if ev.event_type == "avatar.state"
            && let (Some(h), Some(Json::Str(d))) =
                (&self.0.hooks.avatar_state, ev.data.get("driver"))
            && let Some(driver) = d.as_str()
        {
            h(driver);
        }
        if !forwardable(&ev) {
            return;
        }
        let (mut plain, mut redacted) = (None, None);
        let mut g = self.lock();
        for c in g.clients.values_mut() {
            if !c.out.is_open() {
                continue;
            }
            let text = if c.redact {
                redacted.get_or_insert_with(|| event_text(&ev, true, false))
            } else {
                plain.get_or_insert_with(|| event_text(&ev, false, false))
            };
            if let Some(held) = &mut c.replaying {
                // What is held is what will be queued: it counts toward the cap from now (DSRV-WS-004).
                if c.out.hold(text.len()) {
                    c.held_bytes += text.len();
                    held.push(ev.clone());
                } else {
                    held.clear();
                    c.held_bytes = 0;
                }
            } else {
                c.out.send(text.clone());
            }
        }
    }

    /// A heartbeat from the health stream: into the tracker, to its hook, and a `services` push when a derived state changed.
    fn heartbeat(&self, hb: HeartbeatData) {
        {
            let mut g = self.lock();
            g.tracker.ingest(hb.clone(), None);
            self.push_services_if_changed(&mut g);
        }
        if let Some(h) = &self.0.hooks.heartbeat {
            h(&hb);
        }
    }

    fn push_services_if_changed(&self, g: &mut Inner) {
        if !g.observing {
            return;
        }
        if let Some(snapshot) = g.tracker.take_change() {
            let text = services_message(&self.0.stack.decorate(snapshot));
            Self::broadcast(g, &text);
        }
    }

    /// Re-evaluates staleness every tick and pushes the result when a state changed (DASH-SRV-FEED-005).
    // @spec DASH-SRV-FEED-005
    async fn tick_loop(&self) {
        let mut interval =
            tokio::time::interval_at(tokio::time::Instant::now() + self.0.tick, self.0.tick);
        loop {
            interval.tick().await;
            let mut g = self.lock();
            self.push_services_if_changed(&mut g);
        }
    }

    /// `stop`, then waits (at most 10 s) until every socket task has ended and its connection is gone (DSRV-WS-008).
    pub async fn stop_and_drain(&self) {
        self.stop();
        let mut n = self.0.sockets.subscribe();
        let _ = tokio::time::timeout(Duration::from_secs(10), n.wait_for(|n| *n == 0)).await;
    }

    /// Ends the seed retry, the tails, the tick and the pushes, and signals the sockets to drop (DSRV-WS-008). Idempotent.
    pub fn stop(&self) {
        let mut g = self.lock();
        g.stopped = true;
        for t in g.tasks.drain(..) {
            t.abort();
        }
        if let Some(f) = g.flush.take() {
            f.abort();
        }
        drop(g);
        self.0.stop.send_replace(true);
    }
}
