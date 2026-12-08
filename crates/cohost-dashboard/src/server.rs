//! The library's entry point (DSRV-LAY-002).
use crate::args::DashboardFlags;
use crate::listeners::Timeouts;
use std::net::SocketAddr;
use std::path::PathBuf;

pub enum Log {
    Process,
    Dispatch(tracing::Dispatch),
    Off,
}

pub struct Options {
    pub flags: DashboardFlags,
    pub data_dir: Option<PathBuf>,
    pub key_file: Option<PathBuf>,
    pub lan_host: Option<String>,
    pub timeouts: Timeouts,
    pub log: Log,
}

#[derive(Debug)]
pub struct StartError(pub String);

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StartError {}

pub struct Handle;

impl Handle {
    pub fn full_addr(&self) -> SocketAddr {
        todo!()
    }
    pub fn lan_addr(&self) -> SocketAddr {
        todo!()
    }
    pub fn lan_pages(&self) -> usize {
        todo!()
    }
    pub async fn stop(self) {
        todo!()
    }
}

pub async fn start(_options: Options) -> Result<Handle, StartError> {
    todo!()
}
