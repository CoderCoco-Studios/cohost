//! The desktop app's decisions, apart from Tauri and the server (desktop-app design, "Test plan"): the start arguments, the
//! window's address and navigation policy, and the rules for starting, closing and stopping. Each is a pure function over
//! plain data, so the rules run and test anywhere, with no display and no system library. The one-instance rules (the `/app/` handler,
//! the raise nonce, the probe and the raise request) keep their I/O in thin functions that take their dependencies as arguments.

pub mod args;
pub mod instance;
pub mod lifecycle;
pub mod nonce;
pub mod opener;
pub mod policy;
pub mod routes;
pub mod run;
pub mod session;
pub mod shell;
pub mod window;
