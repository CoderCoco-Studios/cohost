//! The address the window opens on (DESK-WIN-001), the program that opens other addresses (DESK-WV-001) and the directory the webview keeps
//! its storage in (DESK-WV-007).
use std::path::{Path, PathBuf};

/// The one directory the webview stores anything in (cookies, caches, local storage): `app/webview` of the data directory that DESK-PROC-019
/// resolves. The library hands it to the window layer, which reads no location from the environment (DESK-WV-007).
// @spec DESK-WV-007
pub fn webview_directory(data_dir: &Path) -> PathBuf {
    data_dir.join("app").join("webview")
}

/// `http://<address>:<port>/`: the `--host` address the full-surface listener is bound to (`127.0.0.1` when none was given), with
/// `0.0.0.0` shown as `127.0.0.1` and `::` as `[::1]`, and an IPv6 address written in brackets.
// @spec DESK-WIN-001
pub fn window_url(host: Option<&str>, port: u16) -> String {
    format!("http://{}:{port}/", shown_address(host))
}

/// The address the app shows and connects to for a `--host` value: `127.0.0.1` when none was given or for `0.0.0.0`, `[::1]` for `::`,
/// any other IPv6 address in brackets, anything else as it is (DESK-WIN-001, DESK-PROC-009).
// @spec DESK-WIN-001, DESK-PROC-009
pub fn shown_address(host: Option<&str>) -> String {
    match host {
        None | Some("0.0.0.0") => "127.0.0.1".to_string(),
        Some("::") => "[::1]".to_string(),
        Some(h) if h.contains(':') => format!("[{h}]"),
        Some(h) => h.to_string(),
    }
}

/// The program that opens an address in the owner's browser: `wslview` when it exists, else `xdg-open` (DESK-WV-001).
// @spec DESK-WV-001
pub fn opener_command(has_wslview: bool) -> &'static str {
    if has_wslview { "wslview" } else { "xdg-open" }
}
