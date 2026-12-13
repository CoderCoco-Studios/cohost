//! The settings store (native-core CORE-LAY-001): SQLite, the master key and the encrypted credentials, as one implementation the
//! dashboard server and the TypeScript tasks share. The facade `@cohost/store` is the TypeScript side.

pub mod codec;
pub mod constants;
pub mod db;
pub mod delivery;
pub mod error;
pub mod json_api;
pub mod keys;
pub mod outbox;
pub mod paths;
pub mod projection;
pub mod recovery;
pub mod store;
pub mod token;
pub mod turns;

/// This crate's version, which the facade compares with the one it was built against (CORE-BND-007).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
