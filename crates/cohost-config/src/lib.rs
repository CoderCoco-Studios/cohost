//! The configuration loader, schema and helpers as pure Rust (native-core design; no Node dependency, CORE-LAY-001).
//!
//! The napi wrapper `cohost-config-node` only converts between napi values and the functions here (CORE-LAY-003).

pub mod atomic;
pub mod editor;
pub mod egress;
pub mod error;
pub mod json_api;
pub mod json_text;
pub mod models;
pub mod outbox;
pub mod paths;
pub mod pipeline;
pub mod presentation;
pub mod projection;
pub mod schema;
pub mod secrets;
pub mod units;
pub mod yaml;

/// The crate's version, reported by the addon and compared with the one the TypeScript facade was built against (CORE-BND-007).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
