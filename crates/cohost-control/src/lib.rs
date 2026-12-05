//! The control plane (native-core CORE-LAY-001): the service manifest, the controller and, in later slices, the Compose runtime and
//! the stack control, as one implementation the dashboard server and the TypeScript tools share. The facade `@cohost/control` is the
//! TypeScript side.

pub mod build_events;
pub mod build_progress;
pub mod build_terminal;
pub mod bus;
pub mod compose;
pub mod config;
pub mod controller;
pub mod deliveries;
pub mod docker;
pub mod exec;
pub mod gate;
pub mod health;
pub mod healthcheck;
pub mod latency;
pub mod lines;
pub mod lock;
pub mod logs_dir;
pub mod manifest;
pub mod process;
pub mod provision;
pub mod runtime;
pub mod stack;
pub mod store_source;
pub mod timestamp;
pub mod util;

/// This crate's version, which the facade compares with the one it was built against (CORE-BND-007).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
