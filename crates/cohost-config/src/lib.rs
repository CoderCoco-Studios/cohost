//! The configuration loader, schema and helpers as pure Rust (native-core design; no Node dependency, CORE-LAY-001).
//!
//! The napi wrapper `cohost-config-node` only converts between napi values and the functions here (CORE-LAY-003).

pub mod atomic;
pub mod error;
pub mod paths;
pub mod schema;

/// The crate's version, reported by the addon and compared with the one the TypeScript facade was built against (CORE-BND-007).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
