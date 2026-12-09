//! The clock of the relay's tests (the port of `FakeClock` in `services/dashboard/test/relay-rig.ts`): timers fire only when a test
//! advances it, each callback runs to its end on the calling thread, in due order, and no test waits on wall time (DSRV-WS-011).
use cohost_dashboard::relay::{Clock, TimerId};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

enum Fire {
    Every(Arc<dyn Fn() + Send + Sync>, u64),
    Once(Option<Box<dyn FnOnce() + Send>>),
}

struct Timer {
    due: f64,
    fire: Fire,
}

struct State {
    t: f64,
    seq: u64,
    timers: BTreeMap<u64, Timer>,
}

pub struct FakeClock(Mutex<State>);

/// A time a test run starts at: epoch milliseconds, whole.
pub const START: f64 = 1_700_000_000_000.0;

impl FakeClock {
    pub fn new() -> Arc<FakeClock> {
        Arc::new(FakeClock(Mutex::new(State {
            t: START,
            seq: 0,
            timers: BTreeMap::new(),
        })))
    }

    /// Moves time forward by `ms`, firing each timer at its due time, the earlier before the later and, at one time, the older first.
    pub fn advance(&self, ms: u64) {
        let target = self.0.lock().unwrap().t + ms as f64;
        loop {
            let call: Option<Box<dyn FnOnce()>> = {
                let mut s = self.0.lock().unwrap();
                let next = s
                    .timers
                    .iter()
                    .filter(|(_, t)| t.due <= target)
                    .min_by(|a, b| a.1.due.total_cmp(&b.1.due).then(a.0.cmp(b.0)))
                    .map(|(id, _)| *id);
                match next {
                    None => {
                        s.t = target;
                        None
                    }
                    Some(id) => {
                        let due = s.timers[&id].due;
                        s.t = s.t.max(due);
                        let timer = s.timers.get_mut(&id).unwrap();
                        match &mut timer.fire {
                            Fire::Every(f, every) => {
                                timer.due += *every as f64;
                                let f = f.clone();
                                Some(Box::new(move || f()))
                            }
                            Fire::Once(f) => {
                                let f = f.take().unwrap();
                                s.timers.remove(&id);
                                Some(f)
                            }
                        }
                    }
                }
            };
            match call {
                Some(f) => f(),
                None => break,
            }
        }
    }

    /// Advances to the next firing of an interval of period `every` (the relay's 1 s state tick); the tick has run when this returns.
    pub fn to_tick(&self, every: u64) {
        let due = {
            let s = self.0.lock().unwrap();
            s.timers
                .values()
                .filter(|t| matches!(t.fire, Fire::Every(_, e) if e == every))
                .map(|t| t.due)
                .min_by(f64::total_cmp)
                .unwrap_or_else(|| panic!("no interval of {every} ms is registered on the clock"))
                - s.t
        };
        self.advance(due.max(0.0) as u64);
    }

    /// The time as whole epoch milliseconds, for the text a snapshot holds.
    pub fn now_ms(&self) -> u64 {
        self.0.lock().unwrap().t as u64
    }

    /// How many timers are registered.
    pub fn timers(&self) -> usize {
        self.0.lock().unwrap().timers.len()
    }
}

impl Clock for FakeClock {
    fn now(&self) -> f64 {
        self.0.lock().unwrap().t
    }

    fn set_interval(&self, f: Arc<dyn Fn() + Send + Sync>, ms: u64) -> TimerId {
        let mut s = self.0.lock().unwrap();
        s.seq += 1;
        let (id, due) = (s.seq, s.t + ms as f64);
        s.timers.insert(
            id,
            Timer {
                due,
                fire: Fire::Every(f, ms),
            },
        );
        id
    }

    fn set_timeout(&self, f: Box<dyn FnOnce() + Send>, ms: u64) -> TimerId {
        let mut s = self.0.lock().unwrap();
        s.seq += 1;
        let (id, due) = (s.seq, s.t + ms as f64);
        s.timers.insert(
            id,
            Timer {
                due,
                fire: Fire::Once(Some(f)),
            },
        );
        id
    }

    fn clear(&self, id: TimerId) {
        self.0.lock().unwrap().timers.remove(&id);
    }
}
