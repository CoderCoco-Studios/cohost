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

// The window layer (DESK-LAY-006): the one module that names the windowing toolkit, behind the cargo feature `window` (DESK-LAY-002).
// `run_with_window_layer(work)` runs `work` with the factory of the window and returns its status: with the feature, the toolkit owns the
// calling thread (the process's main thread) and `work` runs on another; without it, `work` runs on the calling thread with the factory
// that always fails. It is the one function `main` calls to choose between the two builds, so `main` holds no attribute.
#[cfg(feature = "window")]
pub mod window_layer;
#[cfg(not(feature = "window"))]
pub use shell::run_without_window_layer as run_with_window_layer;
#[cfg(feature = "window")]
pub use window_layer::run_with_window_layer;
