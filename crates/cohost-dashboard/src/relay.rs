//! The renderer relay's core (STUB: behavior lands after its tests).
use crate::applied::AppliedView;
use crate::bus::BusPort;
use crate::events::Json;
use std::sync::Arc;
use tokio::sync::{Notify, mpsc};

/// The time source of the relay (DSRV-WS-011).
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> f64;
    fn set_interval(&self, f: Arc<dyn Fn() + Send + Sync>, ms: u64) -> TimerId;
    fn set_timeout(&self, f: Box<dyn FnOnce() + Send>, ms: u64) -> TimerId;
    fn clear(&self, id: TimerId);
}

pub type TimerId = u64;

/// The system's time, never stepping back.
pub struct SystemClock;

impl SystemClock {
    pub fn new() -> Arc<SystemClock> {
        Arc::new(SystemClock)
    }
}

impl Clock for SystemClock {
    fn now(&self) -> f64 {
        todo!()
    }
    fn set_interval(&self, _f: Arc<dyn Fn() + Send + Sync>, _ms: u64) -> TimerId {
        todo!()
    }
    fn set_timeout(&self, _f: Box<dyn FnOnce() + Send>, _ms: u64) -> TimerId {
        todo!()
    }
    fn clear(&self, _id: TimerId) {
        todo!()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Listener {
    Full,
    Lan,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    View,
    Status,
    Frame,
}

/// What the core asks a socket's writer to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    Text { msg: String, slot: Slot },
    Ping,
    Close { code: u16, reason: &'static str },
}

pub const MAX_PAGES: usize = 4;
pub const MAX_PREVIEWS: usize = 2;
pub const MAX_PAGES_PER_ADDRESS: usize = 2;
pub const MESSAGES_PER_SECOND: usize = 20;
pub const MAX_MESSAGE_BYTES: usize = 4096;

/// A refused admission: answered `503` with `retry-after: 5`.
#[derive(Debug, PartialEq, Eq)]
pub struct Refusal;

pub struct RelayDeps {
    pub bus: Arc<dyn BusPort>,
    pub applied: Arc<AppliedView>,
    pub clock: Arc<dyn Clock>,
}

#[derive(Clone)]
pub struct Relay;

/// A place held for an admitted request.
pub struct Ticket;

/// A joined socket.
pub struct Conn;

/// A peer address as the caps compare it.
pub fn address_key(_addr: Option<&str>) -> Option<String> {
    todo!()
}

/// The `model` report of a loopback socket.
pub fn parse_report(_raw: &Json) -> Option<(String, crate::events::Text)> {
    todo!()
}

impl Relay {
    pub fn new(_d: RelayDeps) -> Relay {
        todo!()
    }
    pub fn admit(&self, _l: Listener, _preview: bool, _peer: Option<&str>) -> Result<Ticket, Refusal> {
        todo!()
    }
    pub fn observe_state(&self, _driver: &str) {
        todo!()
    }
    pub fn renderer(&self) -> String {
        todo!()
    }
    pub fn stop(&self) {
        todo!()
    }
    /// The number of sockets that hold a place, as it changes.
    pub fn places(&self) -> tokio::sync::watch::Receiver<usize> {
        todo!()
    }
    /// Resolves when no socket task of the relay runs.
    pub async fn drained(&self) {
        todo!()
    }
    /// The same wait, for a test that holds the relay while the server runs.
    pub async fn idle(&self) {
        todo!()
    }
}

impl Ticket {
    pub fn join(self, _tx: mpsc::UnboundedSender<Out>) -> Option<Conn> {
        todo!()
    }
}

impl Conn {
    pub fn message(&self, _binary: bool, _text: &str) {
        todo!()
    }
    pub fn pong(&self) {
        todo!()
    }
    pub fn sent(&self, _slot: Slot, _ok: bool) {
        todo!()
    }
    pub fn set_buffered(&self, _on: bool) {
        todo!()
    }
    pub fn killed(&self) -> Arc<Notify> {
        todo!()
    }
    pub fn closed(self) {
        todo!()
    }
}
