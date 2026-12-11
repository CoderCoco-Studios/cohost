//! Opening an address in the owner's default browser (DESK-WV-001, DESK-WV-005): the program is injected, so the library reads no
//! environment variable and starts no process of its own.

use crate::window::opener_command;
use url::Url;

/// The two things the library asks of the machine: whether a program exists, and to start one with an address.
pub trait Opener: Send + Sync {
    /// Whether `program` is on the machine.
    fn exists(&self, program: &str) -> bool;
    /// Starts `program` with `address` as its one argument and does not wait for it to finish.
    fn spawn(&self, program: &str, address: &str) -> std::io::Result<()>;
}

/// The origin of an address for a warning: never the whole address, which may carry a path or a query.
pub fn origin_of(address: &str) -> String {
    Url::parse(address)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_else(|_| "an address that is not valid".to_string())
}

/// Opens `address` (an http or https address of another origin, `Navigation::Browser`) through `wslview` when it exists and otherwise
/// `xdg-open`; when neither exists or the one the app runs fails, `warn` gets one line naming the cause and the address's origin.
// @spec DESK-WV-001, DESK-WV-005
pub fn open_in_browser(opener: &dyn Opener, address: &str, warn: &dyn Fn(&str)) {
    let program = opener_command(opener.exists("wslview"));
    let origin = origin_of(address);
    if program == "xdg-open" && !opener.exists("xdg-open") {
        warn(&format!(
            "cannot open a link to {origin} in the browser: neither wslview nor xdg-open exists"
        ));
        return;
    }
    if let Err(e) = opener.spawn(program, address) {
        warn(&format!(
            "cannot open a link to {origin} in the browser: {program} failed: {e}"
        ));
    }
}
