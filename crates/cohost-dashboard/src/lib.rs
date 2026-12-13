//! The dashboard's HTTP server as a library and a headless binary (dashboard-server design, "The crate"). Slice 1a holds the
//! arguments, the logging sink, the Host and Origin guards and the two listeners with their timers; routes land in later slices.

pub mod access;
pub mod applied;
pub mod args;
pub mod avatar;
pub mod avatar_frames;
pub mod body;
pub mod build_log;
pub mod bus;
pub mod config;
pub mod deliver;
pub mod embed;
pub mod events;
pub mod feed;
pub mod files;
pub mod guards;
pub mod heartbeat;
pub mod helpers;
pub mod inject;
pub mod js;
pub mod listeners;
pub mod locations;
pub mod logging;
pub mod model_routes;
pub mod models;
pub mod programs;
pub mod proxy;
pub mod publish;
pub mod reads;
pub mod recovery;
pub mod recovery_routes;
pub mod relay;
pub mod relay_ws;
pub mod routes;
pub mod secrets;
pub mod server;
pub mod settings;
pub mod setup;
pub mod stack;
pub mod stack_record;
pub mod stack_routes;
pub mod start;
pub mod store_routes;
pub mod storewrite;
pub mod terminal;
pub mod uploads;
pub mod upstream;
pub mod urls;
pub mod viewers;
pub mod writes;
pub mod ws;

pub use server::{Handle, Log, Options, StartError, start};

/// Logs at `fatal`, the one level `tracing` has no macro for: an `error` event of the target the sink reads as level 60.
#[macro_export]
macro_rules! fatal {
    ($($t:tt)*) => { ::tracing::error!(target: $crate::logging::FATAL_TARGET, $($t)*) };
}
