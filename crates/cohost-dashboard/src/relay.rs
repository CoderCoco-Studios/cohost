//! The renderer relay's core: `/avatar/ws`'s sockets, their caps, the frame reader the sockets share, the per-socket sender with its
//! slots, the state and driver the owner sees and the snapshot of `GET /avatar/renderer`, as `services/dashboard/src/avatar-relay.ts`
//! keeps them (DASH-AV-AVR-001 to DASH-AV-AVR-035).
//!
//! The core is synchronous code over one lock and holds no socket. A socket's task reports what happens to it (a message, a pong, the end
//! of a send, its own end) as calls on its [`Conn`], and what the core wants done to it (send a text, ping, close) is [`Out`], handed to
//! the socket's writer one text at a time. Every time and every timer comes from a [`Clock`] the relay is given (DSRV-WS-011).
use crate::applied::{Applied, AppliedView};
use crate::bus::{BusPort, FrameStop};
use crate::events::{Json, Text};
use cohost_config::schema::sections::EMOTIONS;
use cohost_control::config::is_loopback_peer;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;

/// The one time source of the relay: epoch milliseconds plus timers. A timer's callback runs to its end on the thread that fires it, and
/// must not block (DSRV-WS-011).
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> f64;
    fn set_interval(&self, f: Arc<dyn Fn() + Send + Sync>, ms: u64) -> TimerId;
    fn set_timeout(&self, f: Box<dyn FnOnce() + Send>, ms: u64) -> TimerId;
    fn clear(&self, id: TimerId);
}

pub type TimerId = u64;

/// The system's time: epoch milliseconds taken once at construction plus the monotonic time since, so it never steps back; timers are
/// tasks of the tokio runtime that was current when they were set (`performance.timeOrigin + performance.now()` of the Node relay).
pub struct SystemClock {
    origin_ms: f64,
    start: Instant,
    next: AtomicU64,
    timers: Arc<Mutex<HashMap<u64, JoinHandle<()>>>>,
}

impl SystemClock {
    pub fn new() -> Arc<SystemClock> {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Arc::new(SystemClock {
            origin_ms: since.as_secs_f64() * 1000.0,
            start: Instant::now(),
            next: AtomicU64::new(1),
            timers: Arc::default(),
        })
    }

    fn add(&self, task: impl FnOnce(u64) -> JoinHandle<()>) -> TimerId {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let mut timers = self.timers.lock().unwrap_or_else(|e| e.into_inner());
        timers.insert(id, task(id));
        id
    }
}

// @spec DSRV-WS-011
impl Clock for SystemClock {
    fn now(&self) -> f64 {
        self.origin_ms + self.start.elapsed().as_secs_f64() * 1000.0
    }

    fn set_interval(&self, f: Arc<dyn Fn() + Send + Sync>, ms: u64) -> TimerId {
        self.add(|_| {
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_millis(ms));
                tick.tick().await;
                loop {
                    tick.tick().await;
                    f();
                }
            })
        })
    }

    fn set_timeout(&self, f: Box<dyn FnOnce() + Send>, ms: u64) -> TimerId {
        let timers = self.timers.clone();
        self.add(|id| {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                timers.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                f();
            })
        })
    }

    fn clear(&self, id: TimerId) {
        let task = self
            .timers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        if let Some(t) = task {
            t.abort();
        }
    }
}

/// Which listener a socket came through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Listener {
    Full,
    Lan,
}

/// The three kinds of message a socket waits for, in the order they go out: the view and status before a frame (DASH-AV-AVR-013).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    View,
    Status,
    Frame,
}

const ORDER: [Slot; 3] = [Slot::View, Slot::Status, Slot::Frame];

fn index(slot: Slot) -> usize {
    ORDER.iter().position(|s| *s == slot).unwrap_or(0)
}

/// What the core asks a socket's writer to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    /// Send this text; the writer reports the end of the write with [`Conn::sent`].
    Text {
        msg: String,
        slot: Slot,
    },
    Ping,
    Close {
        code: u16,
        reason: &'static str,
    },
}

pub const MAX_PAGES: usize = 4;
pub const MAX_PREVIEWS: usize = 2;
/// Renderer pages one remote (non-loopback) address may hold across both listeners (DASH-AV-AVR-032).
pub const MAX_PAGES_PER_ADDRESS: usize = 2;
/// A socket that sends more messages than this in one second is closed (DASH-AV-AVR-033).
pub const MESSAGES_PER_SECOND: usize = 20;
/// The largest message a socket may send (DASH-AV-AVR-030).
pub const MAX_MESSAGE_BYTES: usize = 4096;
const PING_MS: u64 = 10_000;
const SILENT_MS: f64 = 20_000.0;
const SEND_TIMEOUT_MS: u64 = 5_000;
const RATE_WINDOW_MS: f64 = 2_000.0;
const INBOUND_WINDOW_MS: f64 = 1_000.0;
const LIVE_MS: f64 = 1_000.0;
const OFF_MS: f64 = 3_000.0;
const TICK_MS: u64 = 1_000;
const TERMINATE_MS: u64 = 1_000;
const DETAIL_MAX: usize = 200;
const WARN_EVERY_MS: f64 = 10_000.0;

/// A refused admission: the caller answers `503` with `retry-after: 5` (DASH-AV-AVR-003).
#[derive(Debug, PartialEq, Eq)]
pub struct Refusal;

pub struct RelayDeps {
    pub bus: Arc<dyn BusPort>,
    pub applied: Arc<AppliedView>,
    pub clock: Arc<dyn Clock>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Flow {
    Live,
    Off,
    Waiting,
}

impl Flow {
    fn text(self) -> &'static str {
        match self {
            Flow::Live => "live",
            Flow::Off => "off",
            Flow::Waiting => "waiting",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Status {
    state: Flow,
    driver: Option<String>,
}

struct Sock {
    listener: Listener,
    preview: bool,
    address: Option<String>,
    loopback: bool,
    /// Whether the socket has joined: before that it is a place held for an admitted request (DSRV-WS-009).
    joined: bool,
    since: f64,
    last_pong: f64,
    /// The last `model` report of a loopback socket (DASH-AV-AVR-016, DASH-AV-AVR-017).
    model: Option<(&'static str, Text)>,
    busy: bool,
    send_timer: Option<TimerId>,
    /// The number of the socket's current send: a timer acts only for the send it was set for, so one that could not be cleared in
    /// time leaves a later send alone (DASH-AV-AVR-013).
    send_seq: u64,
    /// Whether a ping is queued or being written: the next is queued only after the writer reports it, which with one text at a time
    /// (`busy`) and one close bounds the socket's queue at three items (DSRV-WS-002).
    ping_pending: bool,
    /// The order in which sockets completed their handshakes, the order of the renderer snapshot's pages (DASH-AV-AVR-018).
    join_seq: u64,
    ping_timer: Option<TimerId>,
    slots: [Option<String>; 3],
    /// Finish times of this socket's `frame` sends (sentFps, DASH-AV-AVR-019).
    sent: Vec<f64>,
    /// Arrival times of this socket's messages (the rate limit, DASH-AV-AVR-033).
    inbound: Vec<f64>,
    out: Option<mpsc::UnboundedSender<Out>>,
    kill: Arc<Notify>,
    /// Whether the writer has begun a write that the connection has not yet taken (DSRV-WS-002).
    buffered: Arc<AtomicBool>,
}

struct State {
    stopped: bool,
    next_id: u64,
    joins: u64,
    socks: BTreeMap<u64, Sock>,
    reader: Option<FrameStop>,
    /// Counts the readers started and stopped: a batch carries the number of the reader that read it and counts only while that reader
    /// is the current one.
    reader_gen: u64,
    frame_times: Vec<f64>,
    last_frame_at: Option<f64>,
    avatar_state: Option<(String, f64)>,
    last_status: Status,
    last_warn_at: f64,
    /// Timers that terminate an over-rate socket whose close handshake stalls (DASH-AV-AVR-033).
    closing: HashSet<TimerId>,
    tick: Option<TimerId>,
    unsubscribe: Option<u64>,
}

struct Inner {
    me: Weak<Inner>,
    state: Mutex<State>,
    clock: Arc<dyn Clock>,
    bus: Arc<dyn BusPort>,
    applied: Arc<AppliedView>,
    /// The log the relay writes to: a frame is dropped from the reader's own task, which has no `tracing` dispatcher of its own.
    dispatch: tracing::Dispatch,
    places: watch::Sender<usize>,
    live: watch::Sender<usize>,
}

/// The renderer relay.
#[derive(Clone)]
pub struct Relay(Arc<Inner>);

/// Counts a socket's task from its admission until it is dropped (what `drained` waits for).
struct Counted(Arc<Inner>);

impl Counted {
    fn new(i: &Arc<Inner>) -> Counted {
        i.live.send_modify(|n| *n += 1);
        Counted(i.clone())
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.live.send_modify(|n| *n -= 1);
    }
}

/// A place held for an admitted request until its socket joins or the request is dropped (DSRV-WS-009).
pub struct Ticket {
    inner: Arc<Inner>,
    id: u64,
    counted: Option<Counted>,
    joined: bool,
}

/// A joined socket: the calls its task makes. Dropping it ends the socket as far as the relay is concerned.
pub struct Conn {
    inner: Arc<Inner>,
    id: u64,
    kill: Arc<Notify>,
    buffered: Arc<AtomicBool>,
    _counted: Counted,
}

/// A peer address as the caps compare it: lower-cased, with an IPv4-mapped `::ffff:` prefix removed (DASH-AV-AVR-032).
// @spec DASH-AV-AVR-032
pub fn address_key(addr: Option<&str>) -> Option<String> {
    addr.map(|a| {
        let l = a.to_lowercase();
        l.strip_prefix("::ffff:").map(str::to_string).unwrap_or(l)
    })
}

/// The UTF-16 code units of a JavaScript string.
fn units(t: &Text) -> Vec<u16> {
    match t {
        Text::Utf8(s) => s.encode_utf16().collect(),
        Text::Wide(u) => u.clone(),
    }
}

/// The `model` report of a loopback socket: its state and its `detail` cut at 200 UTF-16 code units, or `None` for any other shape. The
/// members must be exactly `type`, `version`, `state` and `detail` (DASH-AV-AVR-016, DASH-AV-AVR-017, DSRV-RTE-110).
// @spec DASH-AV-AVR-016, DASH-AV-AVR-017, DSRV-RTE-110
pub fn parse_report(raw: &Json) -> Option<(&'static str, Text)> {
    let Json::Obj(members) = raw else { return None };
    let keys = ["detail", "state", "type", "version"];
    if members.len() != keys.len() || !keys.iter().all(|k| raw.get(k).is_some()) {
        return None;
    }
    let (
        Some(Json::Str(kind)),
        Some(Json::Str(_)),
        Some(Json::Str(detail)),
        Some(Json::Str(state)),
    ) = (
        raw.get("type"),
        raw.get("version"),
        raw.get("detail"),
        raw.get("state"),
    )
    else {
        return None;
    };
    if !kind.is("model") {
        return None;
    }
    let state = ["loading", "ready", "failed"]
        .into_iter()
        .find(|s| state.is(s))?;
    let detail = if detail.utf16_len() > DETAIL_MAX {
        Text::from_units(units(detail)[..DETAIL_MAX].to_vec())
    } else {
        detail.clone()
    };
    Some((state, detail))
}

fn text(s: &str) -> Json {
    Json::Str(Text::Utf8(s.to_string()))
}

fn obj(members: Vec<(&str, Json)>) -> Json {
    Json::Obj(
        members
            .into_iter()
            .map(|(k, v)| (Text::Utf8(k.to_string()), v))
            .collect(),
    )
}

fn opt_text(s: Option<&str>) -> Json {
    s.map_or(Json::Null, text)
}

/// The members of an avatar frame, in the order of `AvatarFrameSchema`, with the range of each (BUS-AVF-002).
const UNIT: (f64, f64) = (0.0, 1.0);
const SIGNED: (f64, f64) = (-1.0, 1.0);
const DEGREES: (f64, f64) = (-90.0, 90.0);
const FRAME_RANGES: [(&str, (f64, f64)); 8] = [
    ("mouthOpen", UNIT),
    ("mouthSmile", UNIT),
    ("headX", DEGREES),
    ("headY", DEGREES),
    ("headZ", DEGREES),
    ("eyeX", SIGNED),
    ("eyeY", SIGNED),
    ("blink", UNIT),
];

/// `AvatarFrameSchema.safeParse` (BUS-AVF-002): exactly the eleven members, numbers in their ranges, one of the nine emotions and an
/// expression of at most 64 code points; the frame it returns has the members in the schema's order. The `Err` is the reason a
/// warning names (DSRV-RTE-111, DSRV-EVT-012).
// @spec DSRV-RTE-111, DASH-AV-AVR-034
pub fn validate_frame(raw: &Json) -> Result<Json, String> {
    let Json::Obj(members) = raw else {
        return Err("expected an object".into());
    };
    if members.len() != 11 {
        return Err("the frame does not hold exactly its eleven members".into());
    }
    let mut out = Vec::new();
    let number = |name: &str, (lo, hi): (f64, f64)| match raw.get(name) {
        Some(Json::Num(n)) if *n >= lo && *n <= hi => Ok(Json::Num(*n)),
        Some(Json::Num(_)) => Err(format!("{name} is out of range")),
        Some(_) => Err(format!("{name} is not a number")),
        None => Err(format!("{name} is required")),
    };
    for (name, range) in &FRAME_RANGES {
        out.push((*name, number(name, *range)?));
    }
    match raw.get("emotion") {
        Some(Json::Str(e)) if EMOTIONS.iter().any(|x| e.is(x)) => {
            out.push(("emotion", Json::Str(e.clone())))
        }
        Some(_) => return Err("emotion is not one of the emotions".into()),
        None => return Err("emotion is required".into()),
    }
    out.push(("intensity", number("intensity", UNIT)?));
    match raw.get("expression") {
        Some(Json::Str(e)) if e.code_point_len() <= 64 => {
            out.push(("expression", Json::Str(e.clone())))
        }
        Some(Json::Str(_)) => return Err("expression is over 64 characters".into()),
        Some(_) => return Err("expression is not a string".into()),
        None => return Err("expression is required".into()),
    }
    Ok(obj(out))
}

/// The view a socket receives: `model.name` only for a preview (DASH-AV-AVR-006, DSRV-RTE-109).
fn view_message(preview: bool, a: &Applied) -> String {
    let model = match &a.model {
        None => Json::Null,
        Some(m) if preview => obj(vec![("version", text(&m.version)), ("name", text(&m.name))]),
        Some(m) => obj(vec![("version", text(&m.version))]),
    };
    obj(vec![
        ("type", text("view")),
        ("model", model),
        (
            "framing",
            obj(vec![
                ("zoom", Json::Num(a.zoom)),
                ("offsetY", Json::Num(a.offset_y)),
                ("turn", Json::Num(a.turn)),
            ]),
        ),
    ])
    .stringify()
}

fn status_message(s: &Status) -> String {
    obj(vec![
        ("type", text("status")),
        ("state", text(s.state.text())),
        ("driver", opt_text(s.driver.as_deref())),
    ])
    .stringify()
}

/// Drops the timestamps older than the rate window, so a list never grows past the window (DASH-AV-AVR-019).
fn prune(times: &mut Vec<f64>, t: f64) {
    let keep = times
        .iter()
        .position(|x| t - x < RATE_WINDOW_MS)
        .unwrap_or(times.len());
    times.drain(..keep);
}

/// The count of the timestamps in the rate window per second, rounded (DASH-AV-AVR-019).
fn rate_of(times: &mut Vec<f64>, t: f64) -> f64 {
    prune(times, t);
    (times.len() as f64 / (RATE_WINDOW_MS / 1000.0)).round()
}

impl Relay {
    pub fn new(d: RelayDeps) -> Relay {
        let inner = Arc::new_cyclic(|me: &Weak<Inner>| Inner {
            me: me.clone(),
            state: Mutex::new(State {
                stopped: false,
                next_id: 0,
                joins: 0,
                socks: BTreeMap::new(),
                reader: None,
                reader_gen: 0,
                frame_times: Vec::new(),
                last_frame_at: None,
                avatar_state: None,
                last_status: Status {
                    state: Flow::Waiting,
                    driver: None,
                },
                last_warn_at: f64::NEG_INFINITY,
                closing: HashSet::new(),
                tick: None,
                unsubscribe: None,
            }),
            clock: d.clock,
            bus: d.bus,
            applied: d.applied,
            dispatch: tracing::dispatcher::get_default(Clone::clone),
            places: watch::channel(0).0,
            live: watch::channel(0).0,
        });
        // @spec DASH-AV-AVR-021
        let weak = Arc::downgrade(&inner);
        let id = inner.applied.on_change(move |snap| {
            if let Some(i) = weak.upgrade() {
                i.on_view(snap);
            }
        });
        // @spec DASH-AV-AVR-009
        let weak = Arc::downgrade(&inner);
        let tick = inner.clock.set_interval(
            Arc::new(move || {
                if let Some(i) = weak.upgrade() {
                    i.evaluate();
                }
            }),
            TICK_MS,
        );
        {
            let mut st = inner.lock();
            st.unsubscribe = Some(id);
            st.tick = Some(tick);
        }
        Relay(inner)
    }

    /// Judges an upgrade the listener's guards have passed: a place held for it, or the refusal that is answered `503` (DASH-AV-AVR-003,
    /// DASH-AV-AVR-032, DSRV-WS-009). `preview` counts on the full surface alone, the query being ignored on the LAN listener.
    // @spec DASH-AV-AVR-003, DASH-AV-AVR-032, DSRV-WS-009
    pub fn admit(
        &self,
        listener: Listener,
        preview: bool,
        peer: Option<&str>,
    ) -> Result<Ticket, Refusal> {
        let i = &self.0;
        let preview = preview && listener == Listener::Full;
        let address = address_key(peer);
        let loopback = is_loopback_peer(peer);
        let mut st = i.lock();
        let all = || st.socks.values();
        let refused = st.stopped
            || if preview {
                all().filter(|s| s.preview).count() >= MAX_PREVIEWS
            } else {
                let pages = || all().filter(|s| !s.preview);
                pages().filter(|s| s.listener == listener).count() >= MAX_PAGES
                    || (!loopback
                        && pages()
                            .filter(|s| !s.loopback && s.address == address)
                            .count()
                            >= MAX_PAGES_PER_ADDRESS)
            };
        if refused {
            return Err(Refusal);
        }
        st.next_id += 1;
        let id = st.next_id;
        st.socks.insert(
            id,
            Sock {
                listener,
                preview,
                address,
                loopback,
                joined: false,
                since: 0.0,
                last_pong: 0.0,
                model: None,
                busy: false,
                send_timer: None,
                send_seq: 0,
                ping_pending: false,
                join_seq: 0,
                ping_timer: None,
                slots: [None, None, None],
                sent: Vec::new(),
                inbound: Vec::new(),
                out: None,
                kill: Arc::new(Notify::new()),
                buffered: Arc::new(AtomicBool::new(false)),
            },
        );
        drop(st);
        Ok(Ticket {
            inner: i.clone(),
            id,
            counted: Some(Counted::new(i)),
            joined: false,
        })
    }

    /// The feed saw an `avatar.state` naming `driver`: its receive time is this clock's now (DASH-AV-AVR-008, DASH-AV-AVR-020).
    // @spec DASH-AV-AVR-008, DASH-AV-AVR-020
    pub fn observe_state(&self, driver: &str) {
        let mut st = self.0.lock();
        let at = self.0.now();
        st.avatar_state = Some((driver.to_string(), at));
    }

    /// The text of `GET /avatar/renderer` (DASH-AV-AVR-018, DASH-AV-AVR-019, DSRV-RTE-108).
    // @spec DASH-AV-AVR-018, DASH-AV-AVR-019, DSRV-RTE-108
    pub fn renderer(&self) -> String {
        let i = &self.0;
        let mut st = i.lock();
        let t = i.now();
        let status = i.status(&st, t);
        let a = i.applied.get();
        let fps = if status.state == Flow::Live {
            Json::Num(rate_of(&mut st.frame_times, t))
        } else {
            Json::Null
        };
        let mut pages = Vec::new();
        let mut previews = 0;
        // In the order the sockets completed their handshakes, as the Node relay's set holds them.
        let mut joined: Vec<&mut Sock> = st.socks.values_mut().filter(|s| s.joined).collect();
        joined.sort_by_key(|s| s.join_seq);
        for s in joined {
            if s.preview {
                previews += 1;
                continue;
            }
            let model = match &s.model {
                None => Json::Null,
                Some((state, detail)) => obj(vec![
                    ("state", text(state)),
                    ("detail", Json::Str(detail.clone())),
                ]),
            };
            pages.push(obj(vec![
                ("sentFps", Json::Num(rate_of(&mut s.sent, t))),
                ("model", model),
                ("since", Json::Num(s.since)),
            ]));
        }
        obj(vec![
            ("state", text(status.state.text())),
            ("driver", opt_text(status.driver.as_deref())),
            ("fps", fps),
            (
                "applied",
                obj(vec![
                    ("model", opt_text(a.model.as_ref().map(|m| m.name.as_str()))),
                    ("configuredModel", text(&a.configured_model)),
                    ("zoom", Json::Num(a.zoom)),
                    ("offsetY", Json::Num(a.offset_y)),
                    ("turn", Json::Num(a.turn)),
                ]),
            ),
            ("pages", Json::Arr(pages)),
            ("previews", Json::Num(f64::from(previews))),
            ("maxPages", Json::Num(MAX_PAGES as f64)),
            ("maxPreviews", Json::Num(MAX_PREVIEWS as f64)),
        ])
        .stringify()
    }

    /// Stops the relay: later admissions are refused, every socket is terminated, the reader stops and no timer is left (DSRV-WS-015).
    // @spec DSRV-WS-015, DASH-SRV-HTTP-010, DASH-SRV-HTTP-016
    pub fn stop(&self) {
        let i = &self.0;
        let mut st = i.lock();
        if st.stopped {
            return;
        }
        st.stopped = true;
        if let Some(id) = st.unsubscribe.take() {
            i.applied.off(id);
        }
        if let Some(t) = st.tick.take() {
            i.clock.clear(t);
        }
        for h in st.closing.drain() {
            i.clock.clear(h);
        }
        let ids: Vec<u64> = st
            .socks
            .iter()
            .filter(|(_, s)| s.joined)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            i.drop_sock(&mut st, id);
        }
        i.stop_reader(&mut st);
    }

    /// The number of sockets that hold a place, as it changes.
    pub fn places(&self) -> watch::Receiver<usize> {
        self.0.places.subscribe()
    }

    /// Resolves when no socket of the relay is left: every admitted request has joined and ended, or been dropped (DSRV-WS-015); after
    /// 10 s it gives up and logs how many are left (DSRV-WS-019).
    // @spec DSRV-WS-015, DSRV-WS-019
    pub async fn drained(&self) {
        let mut rx = self.0.live.subscribe();
        // Bounded as the feed's wait for its sockets is, so that a request whose upgrade never completes cannot hold a stop.
        let gave_up = tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|n| *n == 0))
            .await
            .is_err();
        if gave_up {
            let left = *rx.borrow();
            tracing::dispatcher::with_default(&self.0.dispatch, || {
                tracing::warn!(
                    sockets = left,
                    "avatar relay sockets still open 10 s after the stop"
                );
            });
        }
    }

    /// The same wait, for a test that holds the relay while the server runs.
    pub async fn idle(&self) {
        self.drained().await;
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn now(&self) -> f64 {
        self.clock.now()
    }

    /// The state of DASH-AV-AVR-008 at `t`.
    fn status(&self, st: &State, t: f64) -> Status {
        let recent = st.avatar_state.as_ref().filter(|(_, at)| t - at <= OFF_MS);
        let driver = recent.map(|(d, _)| d.clone());
        let state = if st.last_frame_at.is_some_and(|f| t - f <= LIVE_MS) {
            Flow::Live
        } else if driver.as_deref().is_some_and(|d| d != "browser") {
            Flow::Off
        } else {
            Flow::Waiting
        };
        Status { state, driver }
    }

    /// Sends a `status` message to every socket when the state or the driver changed since the last evaluation (DASH-AV-AVR-009).
    // @spec DASH-AV-AVR-009
    fn evaluate(&self) {
        let mut st = self.lock();
        if st.stopped {
            return;
        }
        let s = self.status(&st, self.now());
        if s == st.last_status {
            return;
        }
        let msg = status_message(&s);
        st.last_status = s;
        let ids: Vec<u64> = st.socks.keys().copied().collect();
        for id in ids {
            self.offer(&mut st, id, Slot::Status, msg.clone());
        }
    }

    /// Sends a `view` message to every open socket (DASH-AV-AVR-021).
    // @spec DASH-AV-AVR-021
    fn on_view(&self, snap: &Applied) {
        let mut st = self.lock();
        let ids: Vec<(u64, bool)> = st.socks.iter().map(|(id, s)| (*id, s.preview)).collect();
        for (id, preview) in ids {
            self.offer(&mut st, id, Slot::View, view_message(preview, snap));
        }
    }

    /// Puts a message in its slot (the newest wins: a slot holds one) and sends if the socket is free (DASH-AV-AVR-013).
    // @spec DASH-AV-AVR-013
    fn offer(&self, st: &mut State, id: u64, slot: Slot, msg: String) {
        if st.stopped {
            return;
        }
        let Some(s) = st.socks.get_mut(&id).filter(|s| s.joined) else {
            return;
        };
        s.slots[index(slot)] = Some(msg);
        self.pump(st, id);
    }

    fn pump(&self, st: &mut State, id: u64) {
        let Some(s) = st.socks.get_mut(&id).filter(|s| s.joined && !s.busy) else {
            return;
        };
        for slot in ORDER {
            if let Some(msg) = s.slots[index(slot)].take() {
                self.send(s, id, slot, msg);
                return;
            }
        }
    }

    fn send(&self, s: &mut Sock, id: u64, slot: Slot, msg: String) {
        s.busy = true;
        s.send_seq += 1;
        let (weak, seq) = (self.me.clone(), s.send_seq);
        s.send_timer = Some(self.clock.set_timeout(
            Box::new(move || {
                if let Some(i) = weak.upgrade() {
                    i.send_timeout(id, seq);
                }
            }),
            SEND_TIMEOUT_MS,
        ));
        if let Some(out) = &s.out {
            let _ = out.send(Out::Text { msg, slot });
        }
    }

    /// A send still unfinished after 5 s terminates its socket, but only while data of it is buffered: a send whose data has reached the
    /// connection is finished before its completion is reported (DASH-AV-AVR-013, DASH-AV-AVR-035).
    // @spec DASH-AV-AVR-013, DASH-AV-AVR-035, DSRV-WS-018
    fn send_timeout(&self, id: u64, seq: u64) {
        let mut st = self.lock();
        let Some(s) = st.socks.get_mut(&id) else {
            return;
        };
        // A timer of a send that has ended, whose clearing came too late, is not this send's.
        if s.send_seq != seq || s.send_timer.is_none() {
            return;
        }
        s.send_timer = None;
        if s.buffered.load(Ordering::SeqCst) {
            self.drop_sock(&mut st, id);
        }
    }

    /// Forgets a socket and its timers; the reader stops with the last one (DASH-AV-AVR-011, DSRV-WS-014). Returns the socket's kill
    /// signal and its writer's channel when it was a member.
    fn cleanup(
        &self,
        st: &mut State,
        id: u64,
    ) -> Option<(Arc<Notify>, Option<mpsc::UnboundedSender<Out>>)> {
        let s = st.socks.remove(&id)?;
        if let Some(t) = s.ping_timer {
            self.clock.clear(t);
        }
        if let Some(t) = s.send_timer {
            self.clock.clear(t);
        }
        if s.joined {
            let n = st.socks.values().filter(|s| s.joined).count();
            self.places.send_replace(n);
            if n == 0 {
                self.stop_reader(st);
            }
        }
        Some((s.kill, s.out))
    }

    /// Terminates a socket: a stuck send past 5 s, a silent one past 20 s, or a stop.
    fn drop_sock(&self, st: &mut State, id: u64) {
        if let Some((kill, _)) = self.cleanup(st, id) {
            kill.notify_one();
        }
    }

    // @spec DASH-AV-AVR-011, DASH-AV-AVR-020
    fn start_reader(&self, st: &mut State) {
        if st.reader.is_some() || st.stopped {
            return;
        }
        let weak = self.me.clone();
        st.reader_gen += 1;
        let generation = st.reader_gen;
        st.reader = Some(self.bus.tail_avatar_frames(Arc::new(move |batch| {
            if let Some(i) = weak.upgrade() {
                i.on_frames(generation, batch);
            }
        })));
    }

    fn stop_reader(&self, st: &mut State) {
        if let Some(stop) = st.reader.take() {
            st.reader_gen += 1;
            stop();
        }
    }

    /// One read's frames: each is judged (DASH-AV-AVR-034), the newest valid one is sent to every socket (DASH-AV-AVR-012).
    // @spec DASH-AV-AVR-012, DASH-AV-AVR-034, DSRV-RTE-109, DSRV-WS-026
    fn on_frames(&self, generation: u64, batch: Vec<Json>) {
        let mut st = self.lock();
        if st.stopped || st.reader.is_none() || st.reader_gen != generation {
            return;
        }
        let mut newest = None;
        for raw in &batch {
            match validate_frame(raw) {
                Err(reason) => self.warn_frame(&mut st, &reason),
                Ok(frame) => {
                    let t = self.now();
                    st.last_frame_at = Some(t);
                    st.frame_times.push(t);
                    prune(&mut st.frame_times, t);
                    newest = Some(frame);
                }
            }
        }
        let Some(frame) = newest else { return };
        let msg = obj(vec![("type", text("frame")), ("frame", frame)]).stringify();
        let ids: Vec<u64> = st.socks.keys().copied().collect();
        for id in ids {
            self.offer(&mut st, id, Slot::Frame, msg.clone());
        }
    }

    fn warn_frame(&self, st: &mut State, reason: &str) {
        let t = self.now();
        if t - st.last_warn_at < WARN_EVERY_MS {
            return;
        }
        st.last_warn_at = t;
        tracing::dispatcher::with_default(&self.dispatch, || {
            tracing::warn!(reason = %reason, "dropped an avatar frame that fails AvatarFrameSchema");
        });
    }

    // @spec DASH-AV-AVR-004, DSRV-WS-002
    fn ping(&self, id: u64) {
        let mut st = self.lock();
        let Some(s) = st.socks.get(&id).filter(|s| s.joined) else {
            return;
        };
        if self.now() - s.last_pong >= SILENT_MS {
            self.drop_sock(&mut st, id);
        } else if let Some(out) = s.out.clone().filter(|_| !s.ping_pending) {
            if let Some(s) = st.socks.get_mut(&id) {
                s.ping_pending = true;
            }
            let _ = out.send(Out::Ping);
        }
    }

    /// A text or binary message of a socket (DASH-AV-AVR-015, DASH-AV-AVR-016, DASH-AV-AVR-033).
    // @spec DASH-AV-AVR-033, DASH-AV-AVR-015, DASH-AV-AVR-016
    fn message(&self, id: u64, binary: bool, body: &str) {
        let mut st = self.lock();
        let t = self.now();
        let Some(s) = st.socks.get_mut(&id).filter(|s| s.joined) else {
            return;
        };
        let stale = s
            .inbound
            .iter()
            .position(|x| t - x < INBOUND_WINDOW_MS)
            .unwrap_or(s.inbound.len());
        s.inbound.drain(..stale);
        s.inbound.push(t);
        if s.inbound.len() > MESSAGES_PER_SECOND {
            if let Some((kill, Some(out))) = self.cleanup(&mut st, id) {
                let _ = out.send(Out::Close {
                    code: 1008,
                    reason: "too many messages",
                });
                // A close the peer does not complete is ended one second later.
                let weak = self.me.clone();
                let cell = Arc::new(AtomicU64::new(0));
                let mine = cell.clone();
                let h = self.clock.set_timeout(
                    Box::new(move || {
                        if let Some(i) = weak.upgrade() {
                            i.lock().closing.remove(&mine.load(Ordering::SeqCst));
                        }
                        kill.notify_one();
                    }),
                    TERMINATE_MS,
                );
                cell.store(h, Ordering::SeqCst);
                st.closing.insert(h);
            }
            return;
        }
        // Only a loopback socket speaks, and only with a model report (DASH-AV-AVR-015, DASH-AV-AVR-016).
        if binary || !s.loopback {
            return;
        }
        if let Some(report) = Json::parse(body).as_ref().and_then(parse_report) {
            s.model = Some(report);
        }
    }

    /// Joins an admitted request as a socket: the reader runs, the ping starts and the socket gets the connect pair (DASH-AV-AVR-005).
    // @spec DASH-AV-AVR-005, DASH-AV-AVR-011, DASH-AV-AVR-004
    fn join(&self, id: u64, tx: mpsc::UnboundedSender<Out>) -> bool {
        let mut st = self.lock();
        if st.stopped || !st.socks.contains_key(&id) {
            return false;
        }
        let t = self.now();
        st.joins += 1;
        let joins = st.joins;
        let weak = self.me.clone();
        let ping_timer = self.clock.set_interval(
            Arc::new(move || {
                if let Some(i) = weak.upgrade() {
                    i.ping(id);
                }
            }),
            PING_MS,
        );
        let Some(s) = st.socks.get_mut(&id) else {
            return false;
        };
        s.joined = true;
        s.join_seq = joins;
        s.since = t;
        s.last_pong = t;
        s.out = Some(tx);
        s.ping_timer = Some(ping_timer);
        let (preview, n) = (s.preview, st.socks.values().filter(|s| s.joined).count());
        self.places.send_replace(n);
        self.start_reader(&mut st);
        let view = view_message(preview, &self.applied.get());
        self.offer(&mut st, id, Slot::View, view);
        let status = status_message(&self.status(&st, t));
        self.offer(&mut st, id, Slot::Status, status);
        true
    }

    fn sent(&self, id: u64, slot: Slot, ok: bool) {
        let mut st = self.lock();
        let t = self.now();
        let Some(s) = st.socks.get_mut(&id) else {
            return;
        };
        if let Some(h) = s.send_timer.take() {
            self.clock.clear(h);
        }
        s.busy = false;
        if ok && slot == Slot::Frame {
            s.sent.push(t);
            prune(&mut s.sent, t);
        }
        self.pump(&mut st, id);
    }
}

impl Ticket {
    /// Joins the admitted request as a socket whose writer takes what the core sends on `tx`; `None` when the relay has stopped.
    pub fn join(mut self, tx: mpsc::UnboundedSender<Out>) -> Option<Conn> {
        if !self.inner.join(self.id, tx) {
            return None;
        }
        self.joined = true;
        let kill = self.inner.lock().socks.get(&self.id)?.kill.clone();
        let buffered = self.inner.lock().socks.get(&self.id)?.buffered.clone();
        Some(Conn {
            inner: self.inner.clone(),
            id: self.id,
            kill,
            buffered,
            _counted: self.counted.take()?,
        })
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.joined {
            let mut st = self.inner.lock();
            // A place that was never joined leaves nothing behind (DSRV-WS-009).
            if st.socks.get(&self.id).is_some_and(|s| !s.joined) {
                st.socks.remove(&self.id);
            }
        }
    }
}

impl Conn {
    /// A data message of the socket: `binary` or the text of a text message.
    pub fn message(&self, binary: bool, body: &str) {
        self.inner.message(self.id, binary, body);
    }

    /// The socket answered a ping (or sent a pong of its own).
    pub fn pong(&self) {
        let mut st = self.inner.lock();
        let t = self.inner.now();
        if let Some(s) = st.socks.get_mut(&self.id) {
            s.last_pong = t;
        }
    }

    /// The writer finished the write of a text: the next waiting message goes out (DASH-AV-AVR-013).
    pub fn sent(&self, slot: Slot, ok: bool) {
        self.buffered.store(false, Ordering::SeqCst);
        self.inner.sent(self.id, slot, ok);
    }

    /// The writer has begun a write the connection has not yet taken, or has taken it all (DSRV-WS-002).
    pub fn set_buffered(&self, on: bool) {
        self.buffered.store(on, Ordering::SeqCst);
    }

    /// The writer finished the write of a ping: the connection has taken it all, and the next ping may be queued (DSRV-WS-002).
    pub fn ping_sent(&self) {
        self.buffered.store(false, Ordering::SeqCst);
        let mut st = self.inner.lock();
        if let Some(s) = st.socks.get_mut(&self.id) {
            s.ping_pending = false;
        }
    }

    /// Signals when the relay terminates the socket: the task drops the connection at once, with no close frame.
    pub fn killed(&self) -> Arc<Notify> {
        self.kill.clone()
    }

    /// Asks the writer to send a close frame (the library refused a message, DSRV-WS-010).
    pub fn close_with(&self, code: u16, reason: &'static str) {
        let st = self.inner.lock();
        if let Some(out) = st.socks.get(&self.id).and_then(|s| s.out.as_ref()) {
            let _ = out.send(Out::Close { code, reason });
        }
    }

    /// The socket has ended.
    pub fn closed(self) {}
}

impl Drop for Conn {
    fn drop(&mut self) {
        let mut st = self.inner.lock();
        self.inner.cleanup(&mut st, self.id);
    }
}
