//! The window trait (DESK-LAY-004, DESK-LAY-005, DESK-LAY-008): the one interface through which the app's rules reach the window, with no
//! Tauri type in it. The Tauri implementation of a later slice is a thin adapter over it: it creates the window, forwards the window's events to
//! the `WindowEvents` it is handed and applies the answers, with no branch of its own on a rule (DESK-LAY-006). Tests implement it with a fake.
//!
//! # Threads and blocking
//!
//! A GUI toolkit's event loop owns one thread (the main thread) and the window's callbacks run on it. The run loop therefore never
//! calls the window from that thread and never waits on it:
//!
//! - Every method of `Window` is called from a thread of the async runtime's blocking pool, never from a runtime worker and never from
//!   the thread that owns the window. An implementation marshals the work onto the window's own thread and returns when the work is done
//!   (or has failed); it may block for as long as the work takes, and `show_close_dialog` blocks until the user has answered. Two methods
//!   may run at once (the dialog is open while a page loads). A method may be called after `WindowEvents::on_ended`, or after `close`: a
//!   fallible one then returns `Err`, the others do nothing (`show_close_dialog` answers `DialogAnswer::Closed`), and none panics.
//!   After the app began to stop, the library calls no method but `close`, and it never waits for a call to return.
//! - Every method of `WindowEvents` is called from whatever thread the window's event arrives on, typically the window's own, and
//!   returns at once: it never blocks and calls no method of `Window`. A decision that needs one (the dialog, opening a link in the
//!   owner's browser) is made later, on the run loop, and the event's answer does not wait for it.
//! - The adapter routes every navigation of the webview through `WindowEvents::on_navigation` (and a page's request for a new window
//!   through `on_new_window`), including a navigation that `open` or `load` causes and each redirect of it. The navigation policy allows
//!   the server's own origin, so the unlock link and the page it redirects to pass.
//! - Dropping the last reference to a `Window` does not have to close it: the library calls `close` on every path that abandons a window
//!   (an attempt that failed after `open` succeeded, a link that was not redeemed, the confirmed close, the stop).

use crate::lifecycle::DialogAnswer;
use std::path::Path;
use std::sync::Arc;

/// Why a window could not be opened or its page not shown: the cause as the warning words it. It holds no unlock link; the run loop also
/// removes the link from a cause that quotes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowError(pub String);

impl std::fmt::Display for WindowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WindowError {}

impl From<&str> for WindowError {
    fn from(cause: &str) -> Self {
        WindowError(cause.to_string())
    }
}

impl From<String> for WindowError {
    fn from(cause: String) -> Self {
        WindowError(cause)
    }
}

/// The library's answer to a request to close the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAnswer {
    /// Close it: the app is stopping.
    Allow,
    /// Keep it open: the app is asking the user first (the dialog), or the close was declined.
    Cancel,
}

/// The library's answer to a request to navigate the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationAnswer {
    Allow,
    /// Stay where the window is. An address of another origin has been handed to the owner's browser by then.
    Deny,
}

/// The library's answer to a page's request for a new window: the app opens no second window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewWindowAnswer {
    /// Open no window and navigate the one window to this address.
    NavigateHere(String),
    /// Open no window and navigate nowhere.
    Deny,
}

/// What the window reports to the library (DESK-LAY-008), and the answers the library gives. See the module for the threads.
pub trait WindowEvents: Send + Sync {
    /// The user asked to close the window.
    fn on_close_requested(&self) -> CloseAnswer;
    /// A link or script would navigate the window to `address`.
    fn on_navigation(&self, address: &str) -> NavigationAnswer;
    /// A page asked for a new window (`window.open`, `target=_blank`) to `address`.
    fn on_new_window(&self, address: &str) -> NewWindowAnswer;
    /// The window ended: it was closed, destroyed or its webview died. Called for a close the library allowed too; the library knows
    /// the difference.
    fn on_ended(&self);
}

/// The close dialog (DESK-WIN-003, DESK-WIN-005): the library words it and names its default; Escape and closing the dialog are the
/// answers `DialogAnswer::Escape` and `DialogAnswer::Closed`, which decline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseDialog {
    pub message: String,
    /// The button that is the dialog's default.
    pub default: DialogAnswer,
}

/// The window. See the module for the threads. `load`, `raise` and `close` post their work to the window's thread: `load` waits for the page
/// it loads, `raise` and `close` do not wait.
pub trait Window: Send + Sync {
    /// Creates the window and its webview, sends their events to `events`, and loads `first_url` in it: the one-time unlock link when
    /// one is to be redeemed (the server answers it with a session cookie and a redirect to the page), else the page's address. It
    /// returns when that load has finished or failed. No blank page is ever loaded. The implementation never writes, logs or prints
    /// the URL; whether the link was redeemed is the server's to say, not read from the webview.
    fn open(&self, first_url: &str, events: Arc<dyn WindowEvents>) -> Result<(), WindowError>;

    /// Loads `address` in the open window and returns when the load has finished or failed: the unlock link of the server's new mode
    /// (DESK-UNL-006) or the page's address.
    fn load(&self, address: &str) -> Result<(), WindowError>;

    /// Brings the window to the front and gives it the keyboard.
    fn raise(&self);

    /// Shows the native close dialog and returns the user's answer.
    fn show_close_dialog(&self, dialog: &CloseDialog) -> DialogAnswer;

    /// Destroys the window. The window then ends like any other: `WindowEvents::on_ended` is called for it (by the window's own thread in the
    /// real window, when the toolkit reports it destroyed), and a method called after that fails or does nothing as the module says. A close
    /// dialog that is open is ended by it and returns `DialogAnswer::Closed`, a decline (DESK-WIN-005), so that the call blocked on it
    /// returns. Calling it again, or after the window ended, does nothing.
    fn close(&self);
}

/// Makes the window object. It is handed the directory the webview keeps its storage in (`window::webview_directory`, DESK-WV-007), and it
/// fails when no window can be made at all; in the windowless build it always does (DESK-HEAD-007). It is called from the blocking pool,
/// once for each attempt.
pub type WindowFactory = Arc<dyn Fn(&Path) -> Result<Arc<dyn Window>, WindowError> + Send + Sync>;

/// The cause of every failure in a build with no window layer.
pub const NO_WINDOW_LAYER: &str = "this build has no window layer";

/// The factory of the windowless build (DESK-HEAD-007): every attempt to open the window fails with the cause that the build has no window
/// layer, so the app takes the headless path.
// @spec DESK-HEAD-007
pub fn no_window_layer() -> WindowFactory {
    Arc::new(|_| Err(WindowError(NO_WINDOW_LAYER.to_string())))
}

/// The windowless build's way to run the app (DESK-HEAD-007): the work runs on the calling thread with the factory that always fails.
/// With the cargo feature `window`, `crate::run_with_window_layer` is the window layer's own function of the same shape, which gives the
/// calling (main) thread to the GUI toolkit and runs the work on another.
// @spec DESK-HEAD-007, DESK-LAY-002
pub fn run_without_window_layer(work: impl FnOnce(WindowFactory) -> i32 + Send + 'static) -> i32 {
    work(no_window_layer())
}
