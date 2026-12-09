//! The client of the services' own HTTP servers and the limits of what it reads (DSRV-UP-001 to DSRV-UP-010).
use std::time::Duration;

/// How long each kind of upstream request may take and how much of its reply the server reads (DSRV-UP-010).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub options_deadline: Duration,
    pub options_max_bytes: usize,
    pub audio_deadline: Duration,
    pub audio_max_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            options_deadline: Duration::from_secs(3),
            options_max_bytes: 1024 * 1024,
            audio_deadline: Duration::from_secs(30),
            audio_max_bytes: 64 * 1024 * 1024,
        }
    }
}

/// The client of the upstream services.
#[derive(Debug, Clone, Default)]
pub struct Upstream {
    pub limits: Limits,
}

impl Upstream {
    pub fn new(limits: Limits) -> Self {
        Upstream { limits }
    }
}
