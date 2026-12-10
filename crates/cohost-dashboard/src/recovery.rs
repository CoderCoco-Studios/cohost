//! Config recovery mode's request handler (dashboard-server slice 7a, DSRV-RCV-001 to -009): what the server answers when the
//! settings store cannot be used. Stub: the types the tests build against.
use crate::bus::BoxFut;
use crate::access::UnlockLinks;
use axum::Router;
use axum::http::StatusCode;
use cohost_control::lock::LifecycleLock;
use cohost_control::stack::StackResult;
use cohost_store::store::StorePeek;
use std::path::PathBuf;
use std::sync::Arc;

/// The recovery listener's port and allowed host names (DASH-HOST-RCV-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryAddress {
    pub port: u16,
    pub allowed_hosts: Vec<String>,
    pub from_store: bool,
}

pub fn recovery_address(_peek: Option<&StorePeek>) -> RecoveryAddress {
    RecoveryAddress { port: 0, allowed_hosts: vec![], from_store: false }
}

/// Where a recovery key made by discarding the credentials goes.
#[derive(Clone)]
pub struct NoticeSink {
    pub is_tty: bool,
    pub write: Arc<dyn Fn(&str) + Send + Sync>,
    pub warn: Arc<dyn Fn(&str) + Send + Sync>,
}

/// What the Stop runs.
pub trait StopAll: Send + Sync {
    fn stop_all(&self) -> BoxFut<'_, StackResult>;
}

/// The leave hook's signal.
#[derive(Clone, Default)]
pub struct Valid;

impl Valid {
    pub fn new() -> Valid {
        Valid
    }
    pub fn count(&self) -> usize {
        0
    }
    pub async fn wait(&self) {
        std::future::pending::<()>().await
    }
    pub fn hook(&self) -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| {})
    }
}

pub struct RecoveryDeps {
    pub data_dir: PathBuf,
    pub key_file: PathBuf,
    pub ui_dir: PathBuf,
    pub advanced: bool,
    pub bound_port: Option<u16>,
    pub links: Arc<UnlockLinks>,
    pub lock: Arc<LifecycleLock>,
    pub stack: Arc<dyn StopAll>,
    pub notice: NoticeSink,
    pub on_valid: Arc<dyn Fn() + Send + Sync>,
}

pub struct Recovery;

impl Recovery {
    pub fn new(_d: RecoveryDeps) -> Arc<Recovery> {
        Arc::new(Recovery)
    }

    pub fn router(self: &Arc<Self>) -> Router {
        Router::new().fallback(|| async { StatusCode::NOT_IMPLEMENTED })
    }
}

pub const HOST_COMMANDS: &str = "mise run config:restore -- <backup>, mise run config:import -- <export file>, or mise run config:key -- --restore";
pub const IMPORT_LIMIT: usize = 1024 * 1024;
pub const DISCARD_CONFIRMATION: &str = "delete credentials";
