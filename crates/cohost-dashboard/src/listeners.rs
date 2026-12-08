//! The two listeners, their guards and their timers (DASH-HOST-001 to -010, DSRV-HTTP-002, -004, -005, DSRV-WS-003).
use axum::Router;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    pub header: Duration,
    pub request: Duration,
    pub idle: Duration,
    pub tick: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        todo!()
    }
}

pub struct ListenerOptions {
    pub router: Router,
    pub bind: String,
    pub port: u16,
    pub lan_port: u16,
    pub lan_host: Option<String>,
    pub allowed_hosts: Vec<String>,
    pub timeouts: Timeouts,
}

#[derive(Debug)]
pub struct ListenError {
    pub address: String,
    pub label: &'static str,
    pub message: String,
}

impl std::fmt::Display for ListenError {
    fn fmt(&self, _f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        todo!()
    }
}

impl std::error::Error for ListenError {}

/// The count of LAN pages (open `/ws` and `/avatar/ws` sockets through the LAN listener).
#[derive(Clone, Default)]
pub struct LanPages(pub Arc<AtomicUsize>);

pub struct LanPage(LanPages);

impl LanPages {
    pub fn enter(&self) -> LanPage {
        todo!()
    }
    pub fn count(&self) -> usize {
        todo!()
    }
}

impl Drop for LanPage {
    fn drop(&mut self) {}
}

pub struct Listeners {
    pub full_addr: SocketAddr,
    pub lan_addr: SocketAddr,
    pub lan_pages: LanPages,
}

impl Listeners {
    pub async fn stop(self) {
        todo!()
    }
}

pub async fn start_listeners(_o: ListenerOptions) -> Result<Listeners, ListenError> {
    todo!()
}
