//! An in-memory bus for the feed's tests: two streams that read as Redis streams do (ids that grow, `XREAD` from an id or `$`, a
//! blocking read that ends after its block time with nothing), with switches to make every call fail or one call wait.
use cohost_bus::BusError;
use cohost_bus::transport::{EntryFields, EventStream, RawEntry};
use cohost_dashboard::bus::{BoxFut, BusPort, FrameHandler, FrameStop};
use cohost_dashboard::events::Json;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Default)]
struct State {
    events: Vec<RawEntry>,
    health: Vec<RawEntry>,
    next: u64,
    /// Every call fails with a connection error.
    down: bool,
    /// Only `recent` fails.
    recent_fails: bool,
    /// Only `read` fails.
    read_fails: bool,
    /// `recent` of the events stream waits for `release_recent` (a replay that is being read).
    hold_recent: bool,
    reads: Vec<(EventStream, String)>,
    recents: Vec<(EventStream, usize)>,
    appended: Vec<(EventStream, EntryFields)>,
    fail_append: bool,
    hang_append: bool,
    /// Every append waits this long before it takes effect and every upload this long before it is acknowledged (a slow Redis).
    step_delay: Duration,
    /// Only `put_upload` fails.
    fail_upload: bool,
    /// The uploads stored, as `(id, bytes, ttl in ms)`.
    uploads: Vec<(String, Vec<u8>, u64)>,
    closed: bool,
    /// The consumer groups reset, in order.
    resets: Vec<String>,
    /// The avatar-frame read the relay started: its generation and handler; the starts and the stops that ended a running read.
    frames: Option<(u64, FrameHandler)>,
    frame_gen: u64,
    /// The handler of every read ever started, in start order, whether or not it was stopped since.
    frame_handlers: Vec<FrameHandler>,
    frame_starts: usize,
    frame_stops: usize,
}

pub struct FakeBus {
    me: std::sync::Weak<FakeBus>,
    state: Mutex<State>,
    wake: Notify,
    release: Notify,
}

fn number(id: &str) -> u64 {
    id.split('-')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

impl FakeBus {
    pub fn new() -> Arc<FakeBus> {
        Arc::new_cyclic(|me| FakeBus {
            me: me.clone(),
            state: Mutex::new(State::default()),
            wake: Notify::new(),
            release: Notify::new(),
        })
    }

    fn add(&self, stream: EventStream, entry: RawEntry) -> String {
        let mut s = self.state.lock().unwrap();
        s.next += 1;
        let id = format!("{}-0", s.next);
        let mut entry = entry;
        entry.id = id.clone();
        match stream {
            EventStream::Events => s.events.push(entry),
            EventStream::Health => s.health.push(entry),
        }
        drop(s);
        self.wake.notify_waiters();
        id
    }

    /// An entry of the events stream with the given type and data text.
    pub fn event(&self, event_type: &str, data: &str) -> String {
        self.add(
            EventStream::Events,
            RawEntry {
                id: String::new(),
                r#type: Some(event_type.into()),
                ts: Some("1700000000000".into()),
                source: Some("test".into()),
                data: Some(data.into()),
            },
        )
    }

    /// An entry with no type, which the bus drops.
    pub fn undecodable(&self) -> String {
        self.add(
            EventStream::Events,
            RawEntry {
                id: String::new(),
                r#type: None,
                ts: None,
                source: None,
                data: None,
            },
        )
    }

    /// A heartbeat entry stamped `ts` (the wall clock in ms).
    pub fn heartbeat(&self, service: &str, state: &str, started_at: u64, ts: u64) -> String {
        let data = serde_json::json!({
            "service": service, "instance": "i-1", "pid": 7, "version": "1.0.0",
            "startedAt": started_at, "state": state, "deps": {}, "mode": "live", "intervalMs": 5000
        });
        self.add(
            EventStream::Health,
            RawEntry {
                id: String::new(),
                r#type: Some("service.heartbeat".into()),
                ts: Some(ts.to_string()),
                source: Some(service.into()),
                data: Some(data.to_string()),
            },
        )
    }

    /// A `service.heartbeat` entry of the health stream whose `data` is exactly `data`.
    pub fn heartbeat_text(&self, service: &str, data: &str, ts: u64) -> String {
        self.add(
            EventStream::Health,
            RawEntry {
                id: String::new(),
                r#type: Some("service.heartbeat".into()),
                ts: Some(ts.to_string()),
                source: Some(service.into()),
                data: Some(data.into()),
            },
        )
    }

    pub fn set_down(&self, down: bool) {
        self.state.lock().unwrap().down = down;
        self.wake.notify_waiters();
    }

    pub fn set_recent_fails(&self, fails: bool) {
        self.state.lock().unwrap().recent_fails = fails;
    }

    pub fn set_read_fails(&self, fails: bool) {
        self.state.lock().unwrap().read_fails = fails;
        self.wake.notify_waiters();
    }

    pub fn hold_recent(&self) {
        self.state.lock().unwrap().hold_recent = true;
    }

    pub fn release_recent(&self) {
        self.state.lock().unwrap().hold_recent = false;
        self.release.notify_waiters();
    }

    pub fn set_fail_append(&self, fail: bool) {
        self.state.lock().unwrap().fail_append = fail;
    }

    /// An append that never completes (a Redis that accepts the command and never answers).
    pub fn set_hang_append(&self, hang: bool) {
        self.state.lock().unwrap().hang_append = hang;
    }

    /// Every append takes this long before it takes effect and every upload this long to be acknowledged, so a test can drop the client while one is in flight.
    pub fn set_step_delay(&self, delay: Duration) {
        self.state.lock().unwrap().step_delay = delay;
    }

    /// Only `put_upload` fails.
    pub fn set_fail_upload(&self, fail: bool) {
        self.state.lock().unwrap().fail_upload = fail;
    }

    /// The uploads stored through `put_upload`, as `(id, bytes, ttl in ms)`.
    pub fn uploads(&self) -> Vec<(String, Vec<u8>, u64)> {
        self.state.lock().unwrap().uploads.clone()
    }

    /// The `(stream, from id)` of every read so far.
    pub fn reads(&self) -> Vec<(EventStream, String)> {
        self.state.lock().unwrap().reads.clone()
    }

    pub fn recents(&self) -> Vec<(EventStream, usize)> {
        self.state.lock().unwrap().recents.clone()
    }

    /// The entries appended through `append`, as `(stream, fields)`.
    pub fn appended(&self) -> Vec<(EventStream, EntryFields)> {
        self.state.lock().unwrap().appended.clone()
    }

    /// The `data` of each heartbeat appended, parsed.
    pub fn heartbeats(&self) -> Vec<Value> {
        self.appended()
            .into_iter()
            .filter(|(s, _)| *s == EventStream::Health)
            .map(|(_, f)| serde_json::from_str(&f.data).unwrap())
            .collect()
    }

    /// Delivers `batch` to the avatar-frame read as one read's frames; panics when no read runs.
    pub fn deliver_frames(&self, batch: Vec<Json>) {
        let h = self
            .state
            .lock()
            .unwrap()
            .frames
            .as_ref()
            .map(|(_, h)| h.clone())
            .expect("no frame reader is running");
        h(batch);
    }

    /// Delivers `batch` through the handler of the `n`th avatar-frame read started (from 0), as a read that was stopped, or replaced by a
    /// later one, might still do.
    pub fn deliver_frames_of(&self, n: usize, batch: Vec<Json>) {
        let h = self.state.lock().unwrap().frame_handlers[n].clone();
        h(batch);
    }

    /// Whether an avatar-frame read runs.
    pub fn reading(&self) -> bool {
        self.state.lock().unwrap().frames.is_some()
    }

    /// How many avatar-frame reads were started and how many running reads were stopped.
    pub fn frame_reads(&self) -> (usize, usize) {
        let s = self.state.lock().unwrap();
        (s.frame_starts, s.frame_stops)
    }

    /// The `read` calls made on the events stream (the feed's tail; the relay must make none, DASH-AV-AVR-020).
    pub fn event_reads(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .reads
            .iter()
            .filter(|(s, _)| *s == EventStream::Events)
            .count()
    }

    pub fn resets(&self) -> Vec<String> {
        self.state.lock().unwrap().resets.clone()
    }

    pub fn is_closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }
}

fn down() -> BusError {
    BusError::connection("connect ECONNREFUSED 127.0.0.1:1")
}

impl BusPort for FakeBus {
    fn reset_group(&self, group: &str) -> BoxFut<'_, Result<(), BusError>> {
        self.state.lock().unwrap().resets.push(group.to_string());
        Box::pin(async { Ok(()) })
    }

    fn tail_avatar_frames(&self, handler: FrameHandler) -> FrameStop {
        let mut s = self.state.lock().unwrap();
        s.frame_starts += 1;
        s.frame_gen += 1;
        let generation = s.frame_gen;
        s.frame_handlers.push(handler.clone());
        s.frames = Some((generation, handler));
        let me = self.me.clone();
        Arc::new(move || {
            let Some(bus) = me.upgrade() else { return };
            let mut s = bus.state.lock().unwrap();
            if s.frames.as_ref().is_some_and(|(g, _)| *g == generation) {
                s.frames = None;
                s.frame_stops += 1;
            }
        })
    }

    fn recent(
        &self,
        stream: EventStream,
        count: usize,
    ) -> BoxFut<'_, Result<Vec<RawEntry>, BusError>> {
        Box::pin(async move {
            // The answer is what the stream holds when the call is made, even when the call is held back.
            let (answer, held) = {
                let mut s = self.state.lock().unwrap();
                s.recents.push((stream, count));
                if s.down || s.recent_fails {
                    return Err(down());
                }
                let all = match stream {
                    EventStream::Events => &s.events,
                    EventStream::Health => &s.health,
                };
                let from = all.len().saturating_sub(count);
                (
                    all[from..].to_vec(),
                    s.hold_recent && stream == EventStream::Events,
                )
            };
            if held {
                loop {
                    let released = self.release.notified();
                    tokio::pin!(released);
                    released.as_mut().enable();
                    if !self.state.lock().unwrap().hold_recent {
                        break;
                    }
                    released.await;
                }
            }
            Ok(answer)
        })
    }

    fn read(
        &self,
        stream: EventStream,
        from_id: String,
        count: usize,
        block_ms: u64,
    ) -> BoxFut<'_, Result<Option<Vec<RawEntry>>, BusError>> {
        Box::pin(async move {
            // `$` is the stream's newest id at the moment the call begins.
            let after = {
                let mut s = self.state.lock().unwrap();
                s.reads.push((stream, from_id.clone()));
                if s.down || s.read_fails {
                    return Err(down());
                }
                if from_id == "$" {
                    s.next
                } else {
                    number(&from_id)
                }
            };
            let deadline = tokio::time::Instant::now() + Duration::from_millis(block_ms);
            loop {
                let woken = self.wake.notified();
                tokio::pin!(woken);
                woken.as_mut().enable();
                {
                    let s = self.state.lock().unwrap();
                    if s.down || s.read_fails {
                        return Err(down());
                    }
                    let all = match stream {
                        EventStream::Events => &s.events,
                        EventStream::Health => &s.health,
                    };
                    let rows: Vec<RawEntry> = all
                        .iter()
                        .filter(|e| number(&e.id) > after)
                        .take(count)
                        .cloned()
                        .collect();
                    if !rows.is_empty() {
                        return Ok(Some(rows));
                    }
                }
                tokio::select! {
                    _ = &mut woken => {}
                    _ = tokio::time::sleep_until(deadline) => return Ok(None),
                }
            }
        })
    }

    fn append(
        &self,
        stream: EventStream,
        fields: EntryFields,
    ) -> BoxFut<'_, Result<String, BusError>> {
        Box::pin(async move {
            if self.state.lock().unwrap().hang_append {
                std::future::pending::<()>().await;
            }
            let delay = self.state.lock().unwrap().step_delay;
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            {
                let mut s = self.state.lock().unwrap();
                if s.down || s.fail_append {
                    return Err(down());
                }
                s.appended.push((stream, fields.clone()));
            }
            let entry = RawEntry {
                id: String::new(),
                r#type: Some(fields.r#type),
                ts: Some(fields.ts),
                source: Some(fields.source),
                data: Some(fields.data),
            };
            Ok(self.add(stream, entry))
        })
    }

    fn put_upload(
        &self,
        id: String,
        bytes: Vec<u8>,
        ttl_ms: u64,
    ) -> BoxFut<'_, Result<(), BusError>> {
        Box::pin(async move {
            let delay = {
                let mut s = self.state.lock().unwrap();
                if s.down || s.fail_upload {
                    return Err(down());
                }
                s.uploads.push((id, bytes, ttl_ms));
                s.step_delay
            };
            // The upload is held at once and its acknowledgement is slow.
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            Ok(())
        })
    }

    fn close(&self) -> BoxFut<'_, ()> {
        Box::pin(async move {
            self.state.lock().unwrap().closed = true;
            self.wake.notify_waiters();
        })
    }
}
