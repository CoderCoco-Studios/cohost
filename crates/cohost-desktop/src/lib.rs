//! The desktop app's decisions, apart from Tauri and the server (desktop-app design, "Test plan"): the start arguments, the
//! window's address and navigation policy, and the rules for starting, closing and stopping. Each is a pure function over
//! plain data, so the rules run and test anywhere, with no display and no system library.

pub mod args;
pub mod lifecycle;
pub mod policy;
pub mod window;
